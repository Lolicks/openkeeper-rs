//! Бой существ, которые не рабочие: из `CreatureController` — замечание
//! врага (`getNearestEnemy`, `isNoticed`, `hasLineOfSight` из
//! `PositionSystem`), выбор между боем и бегством (`shouldFleeOrAttack`,
//! `isThreatTooHigh`), цель атаки (`getAttackTarget`), страх в бою
//! (`isScared`, `getFightThreat`), отход (`startBackOff`, `backOff`) и бегство
//! (`flee`, `FleeDestinationFinder`), удар ближнего боя (`executeAttack`,
//! `releaseMeleeHit`, `getMeleeDamageTaken`, `CombatRules`), а также
//! состояния `FIGHT`, `FLEE`, `BACK_OFF` и `MELEE_ATTACK` (OpenKeeper,
//! GPL-3.0-or-later). Цель-Сердце — `getTargetWhileAttackingHeart` и
//! `DungeonHeartTarget` (атака вражеского Сердца с тайлов его комнаты).
//!
//! Заклинания по трупам (`castCorpseSpell`) и поддержке — в
//! `creature_spells.rs`, дальние атакующие учтены в `hasRoomForAttacker`.
//! Пленники, пытаемые, бойцы Арены и курицы-заклинания угрозой не считаются
//! (`isThreat`/`isCaptive`/`isChicken`), а поправки урона Арены применяются
//! в `releaseMeleeHit` (`getCombatPitDamage`). Не перенесены: невидимость,
//! Призыв к оружию (без флага существо всегда «рядом» с ним), отступление
//! героя в Логово героев, бегство рабочих, удар вселённым существом и
//! неуязвимость (`Invulnerable`). Событие `MELEE_HIT` публикуется в
//! `releaseMeleeHit`.
//!
//! Набор `getSensedEntities` в Java — `HashSet` по `EntityId`; здесь
//! сущности идут по порядку индекса `PositionSystem` (существа по номеру,
//! затем объекты, затем двери, затем ловушки). От порядка зависят только
//! равные расстояния в `findThreatLocation`, сценарии их избегают. Набор не
//! кэшируется на такт, как в Java: позиции внутри логического такта не
//! меняются.

use ok_assets::kwd::art::{art_resource_flag, ArtResourceData};
use ok_assets::kwd::catalog2::creature_spell_flag;
use ok_assets::kwd::creatures::{animation_type, creature_flag, Creature};
use ok_assets::kwd::variables::MiscType;
use ok_assets::kwd::KwdFile;

use super::pay::misc_value;
use super::research_work::AiState;
use super::surroundings::Sensed;
use super::{
    GameEvent, GameEventType, World, WorldCreature, WorldCreatureId, WorldDoorId, WorldObjectId,
    NEUTRAL_PLAYER_ID, OBJECT_HEART_ID,
};
use crate::movement::{position_tile, PlanePoint, Route, RouteRequest};
use crate::navigation::{JavaRandom, PathFinder, Point};

/// `CombatRules.MAX_MELEE_ATTACKERS`.
const MAX_MELEE_ATTACKERS: i32 = 8;
/// `CombatRules.MAX_RANGED_ATTACKERS`.
const MAX_RANGED_ATTACKERS: i32 = 8;
/// Значение по умолчанию `COMBAT_PIT_MELEE_DAMAGE_MODIFIER_PERCENTAGE`
/// (`Variable.java:503`): обычный урон бойца Арены.
const DEFAULT_COMBAT_PIT_MELEE_DAMAGE_PERCENTAGE: i32 = 100;
/// Значение по умолчанию `PIT_PERCENTAGE_DAMAGE_TAKEN_OF_NORMAL_COMBAT`
/// (`Variable.java:516`): боец Арены берёт лишь эту долю урона.
const DEFAULT_PIT_PERCENTAGE_DAMAGE_TAKEN: i32 = 20;
/// `SCARED_OVER_THREAT_CHECKS`.
const SCARED_OVER_THREAT_CHECKS: i32 = 3;
/// `BACK_OFF_RANGE`.
const BACK_OFF_RANGE: f32 = 2.0;
/// `FLEE_DISTANCE`.
const FLEE_DISTANCE: i32 = 7;
/// `KwdFile.ROOM_DUNGEON_HEART_ID`.
const ROOM_DUNGEON_HEART_ID: u8 = 5;
/// `HEART_THREAT_DISTANCE`: рядом с Сердцем угроза падает не более чем в 10 раз.
const HEART_THREAT_DISTANCE: i32 = 10;
/// `DungeonHeartTarget.PILLARS`: смещения Arch Pillars от центра Сердца.
const HEART_PILLARS: [(f32, f32); 3] = [(0.0, -1.2), (-1.1, 0.6), (1.1, 0.6)];
/// `DungeonHeartTarget.OBJECT_REACH`.
const HEART_OBJECT_REACH: f32 = 0.5;
/// `DungeonHeartTarget.RING_DISTANCE`.
const HEART_RING_DISTANCE: i32 = 2;
/// `NEAR_OWN_HEART_DISTANCE_SQUARED = 13 * WorldUtils.TILE_WIDTH²`; `TILE_WIDTH`
/// равен 1 тайлу.
const NEAR_OWN_HEART_DISTANCE_SQUARED: f32 = 13.0 * 13.0;
/// `FastMath.QUARTER_PI` (из `float` PI).
const QUARTER_PI: f32 = 0.25 * std::f32::consts::PI;

/// `OTHER_ALIGNMENT_DISTANCE_FACTOR = (float) Math.sqrt(7 / 8f)`.
fn other_alignment_distance_factor() -> f32 {
    f64::from(7.0f32 / 8.0).sqrt() as f32
}

/// Порт компонента `Senses`; есть только у существ, созданных со здоровьем.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Senses {
    /// `distanceCanHear` с поправкой на уровень.
    pub hear: f32,
    /// `distanceCanSee`, без поправки, как в оригинале.
    pub see: f32,
}

/// Порт компонента `CreatureMeleeAttack`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MeleeAttack {
    /// Урон с поправкой на уровень.
    pub damage: i32,
    /// Перезарядка в секундах с поправкой на уровень.
    pub recharge: f32,
    pub range: f32,
    /// `attackStartTime` последнего удара.
    pub started_at: Option<f64>,
    /// Замах играет анимацию `SWIPE` вместо `MELEE_ATTACK`.
    pub swipe: bool,
}

/// Порт компонента `MeleeHit`: удар, который достигнет цели в `hit_time`.
/// One target kind is set: creature, Dungeon Heart, or trap.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MeleeHit {
    pub target: Option<WorldCreatureId>,
    pub heart_target: Option<WorldObjectId>,
    trap_target: Option<usize>,
    pub hit_time: f64,
}

impl MeleeHit {
    /// Удар по существу.
    pub fn creature(target: WorldCreatureId, hit_time: f64) -> Self {
        Self { target: Some(target), heart_target: None, trap_target: None, hit_time }
    }

    /// Удар по Сердцу Подземелья.
    pub fn heart(heart_target: WorldObjectId, hit_time: f64) -> Self {
        Self { target: None, heart_target: Some(heart_target), trap_target: None, hit_time }
    }

    fn trap(trap_target: usize, hit_time: f64) -> Self {
        Self { target: None, heart_target: None, trap_target: Some(trap_target), hit_time }
    }
}

/// Цель боя из `CreatureController.getAttackTarget`: существо или Сердце.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum FightTarget {
    Creature(WorldCreatureId),
    Heart(WorldObjectId),
}

/// Порт компонента `BackOff`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BackOff {
    /// Сколько проверок подряд угроза в бою выше страха (до трёх).
    pub over_threat_checks: i32,
    /// Когда отход кончается.
    pub end_time: f64,
}

/// `ATTACK_WORK_MODIFIER`.
const ATTACK_WORK_MODIFIER: f32 = 0.8;
/// `CombatRules.HALF_CIRCLE_STEPS`.
const HALF_CIRCLE_STEPS: i32 = 1024;
/// `CombatRules.STEPS_PER_BONUS_PERCENT`.
const STEPS_PER_BONUS_PERCENT: i32 = 20;
/// `CombatRules.MIN_REAR_ATTACK_BONUS_PERCENT`.
const MIN_REAR_ATTACK_BONUS_PERCENT: i32 = 16;

/// `isAttackRecharged`: перезарядка делится на 0.8, и удар готов, только
/// когда она целиком прошла.
fn is_attack_recharged(attack: &MeleeAttack, time: f64) -> bool {
    attack.started_at.is_none_or(|started| started + f64::from(attack.recharge / ATTACK_WORK_MODIFIER) < time)
}

/// `CombatRules.canBeHurtBy`: Рогатого жнеца не ранить, а существо с
/// `ONLY_ATTACKABLE_BY_HORNY` ранит только он.
fn can_be_hurt_by(attacker: &Creature, target: &Creature) -> bool {
    if target.has_flag(creature_flag::IS_HORNY) {
        return false;
    }
    !target.has_flag(creature_flag::ONLY_ATTACKABLE_BY_HORNY) || attacker.has_flag(creature_flag::IS_HORNY)
}

/// `isCaptive`: в тюрьме, на пытках или боец Арены («своего рода плен»).
fn is_captive_creature(creature: &WorldCreature) -> bool {
    creature.imprisoned || creature.tortured_info.is_some() || creature.is_combat_pit_fighter()
}

/// Курица-заклинание: срок `chicken_end` ещё не истёк.
fn is_chicken_creature(creature: &WorldCreature, time: f64) -> bool {
    creature.chicken_end.is_some_and(|end| time < end)
}

/// Переменная уровня в целых процентах или значение по умолчанию, когда её
/// нет в KWD (`pay::misc_value` для отсутствующей переменной даёт 0).
fn misc_percentage(kwd: &KwdFile, kind: MiscType, default: i32) -> i32 {
    kwd.vars.variables.get(&kind.value()).map_or(default, |variable| variable.value as i32)
}

/// `FastMath.acos` для `float`.
fn fast_acos(value: f32) -> f32 {
    if -1.0 < value {
        if value < 1.0 {
            return f64::from(value).acos() as f32;
        }
        return 0.0;
    }
    std::f32::consts::PI
}

/// `CombatRules.addRearAttackBonus`: угол между взглядом цели и
/// направлением на атакующего, в 1024 долях полуокружности, по 20 долей на
/// процент; меньше 16 % бонуса не бывает.
fn add_rear_attack_bonus(damage: i32, attacker: PlanePoint, target: PlanePoint, target_rotation: f32) -> i32 {
    let dx = attacker[0] - target[0];
    let dz = attacker[1] - target[1];
    let length = f64::from(dx * dx + dz * dz).sqrt() as f32;
    if length == 0.0 {
        return damage;
    }
    let facing_x = f64::from(target_rotation).sin() as f32;
    let facing_z = f64::from(target_rotation).cos() as f32;
    let cos = ((facing_x * dx + facing_z * dz) / length).clamp(-1.0, 1.0);
    let steps = (HALF_CIRCLE_STEPS - 1).min((fast_acos(cos) / std::f32::consts::PI * HALF_CIRCLE_STEPS as f32) as i32);
    let bonus_percent = steps / STEPS_PER_BONUS_PERCENT;
    if bonus_percent < MIN_REAR_ATTACK_BONUS_PERCENT {
        return damage;
    }
    damage.wrapping_add(damage.wrapping_mul(bonus_percent) / 100)
}

/// Время состояния `MELEE_ATTACK`: начало, замах и конец анимации подряд,
/// в тактах с округлением вверх плюс такт; состояние кончается на такт
/// раньше последнего такта замаха. Без анимации — ноль. Анимацию не
/// `ANIMATING_MESH` (в Java — исключение) здесь тоже считаем нулём.
fn swing_seconds(def: &Creature, swipe: bool, ticks_per_sec: i32) -> f64 {
    let kind = if swipe { animation_type::SWIPE } else { animation_type::MELEE_ATTACK };
    let Some(swing) = def.animation(kind) else { return 0.0 };
    let ArtResourceData::AnimatingMesh { frames, fps, .. } = swing.data else { return 0.0 };
    let fps = fps as i32;
    if fps == 0 {
        return 0.0;
    }
    let mut frames = frames as i32;
    if swing.flags & art_resource_flag::HAS_START_ANIMATION != 0 {
        frames += i32::from(swing.start_af.unwrap_or(0));
    }
    if swing.flags & art_resource_flag::HAS_END_ANIMATION != 0 {
        frames += i32::from(swing.end_af.unwrap_or(0));
    }
    let turns = (frames * ticks_per_sec + fps - 1) / fps + 1;
    f64::from(turns - 2) / f64::from(ticks_per_sec)
}

/// `Vector3f.distance`: разности во `float`, сумма квадратов и корень в `double`.
pub(super) fn java_distance(a: PlanePoint, b: PlanePoint) -> f32 {
    let dx = f64::from(a[0] - b[0]);
    let dz = f64::from(a[1] - b[1]);
    (dx * dx + dz * dz).sqrt() as f32
}

/// `DungeonHeartTarget.isInReach`: стоящий здесь в пределах дальности
/// ближнего боя плюс полтайла от любой Arch Pillar Сердца. Арифметика
/// `Vector2f.distanceSquared` — во `float`, как в Java.
fn heart_is_in_reach(position: PlanePoint, heart_tile: Point, melee_range: f32) -> bool {
    let reach = melee_range + HEART_OBJECT_REACH;
    HEART_PILLARS.iter().any(|&(dx, dz)| {
        let offset_x = position[0] - (f32::from(heart_tile.0) + dx);
        let offset_z = position[1] - (f32::from(heart_tile.1) + dz);
        offset_x * offset_x + offset_z * offset_z <= reach * reach
    })
}

impl WorldCreature {
    /// `AttackTarget`: кого существо атакует.
    pub fn attack_target(&self) -> Option<WorldCreatureId> {
        self.attack_target
    }

    /// Сердце Подземелья как цель атаки (`AttackTarget` на объект Сердца).
    pub fn heart_attack_target(&self) -> Option<WorldObjectId> {
        self.heart_attack_target
    }

    /// `BackOff`, если существо уже боялось в бою.
    pub fn back_off(&self) -> Option<&BackOff> {
        self.back_off.as_ref()
    }

    /// `CreatureMeleeAttack`.
    pub fn melee(&self) -> &MeleeAttack {
        &self.melee
    }

    /// `MeleeHit`, пока удар не достиг цели.
    pub fn melee_hit(&self) -> Option<&MeleeHit> {
        self.melee_hit.as_ref()
    }
}

/// `FleeDestinationFinder`: куда бежать от угрозы, как в DKII.EXE.
struct FleeDestinationFinder<'a, T: Fn(i32, i32) -> bool, O: Fn(i32, i32) -> bool> {
    width: i32,
    height: i32,
    tile_check: T,
    own_floor: O,
    random: &'a mut JavaRandom,
}

impl<T: Fn(i32, i32) -> bool, O: Fn(i32, i32) -> bool> FleeDestinationFinder<'_, T, O> {
    const AREA_SIZE: i32 = 5;
    const AROUND_TRIES: u32 = 10;
    const AWAY_TRIES: u32 = 25;

    fn find_away_from(&mut self, creature: (i32, i32), threat: (i32, i32), distance: i32) -> Option<(i32, i32)> {
        let dx = creature.0 - threat.0;
        let dy = creature.1 - threat.1;
        let mut length = f64::from(dx).hypot(f64::from(dy));
        if length == 0.0 {
            length = 1.0;
        }
        let round = |v: f64| (v + 0.5).floor() as i32;
        let min_x = clamp(threat.0 + round(f64::from(dx) / length * f64::from(distance)) - Self::AREA_SIZE / 2, self.width);
        let min_y = clamp(threat.1 + round(f64::from(dy) / length * f64::from(distance)) - Self::AREA_SIZE / 2, self.height);
        let max_x = clamp(min_x + Self::AREA_SIZE - 1, self.width);
        let max_y = clamp(min_y + Self::AREA_SIZE - 1, self.height);

        let mut candidates = Vec::new();
        let mut own_floor_found = false;
        for y in min_y..=max_y {
            for x in min_x..=max_x {
                let own = (self.own_floor)(x, y);
                if own && !own_floor_found {
                    own_floor_found = true;
                    candidates.clear();
                }
                if (own || !own_floor_found) && (self.tile_check)(x, y) && (x, y) != creature {
                    candidates.push((x, y));
                }
            }
        }
        if !candidates.is_empty() {
            return Some(candidates[self.random.next_int(candidates.len() as u32) as usize]);
        }
        if own_floor_found {
            None
        } else {
            self.find_away_from_corner(creature, max_x, max_y)
        }
    }

    fn find_away_from_corner(&mut self, creature: (i32, i32), corner_x: i32, corner_y: i32) -> Option<(i32, i32)> {
        let dx = self.non_zero(corner_x - creature.0);
        let dy = self.non_zero(corner_y - creature.1);
        for _ in 0..Self::AWAY_TRIES {
            let x = creature.0 - dx.signum() * self.random.next_int(dx.unsigned_abs() * 4) as i32;
            let y = creature.1 - dy.signum() * self.random.next_int(dy.unsigned_abs() * 4) as i32;
            if self.is_reachable(x, y) {
                return Some((x, y));
            }
        }
        None
    }

    fn non_zero(&mut self, value: i32) -> i32 {
        if value != 0 {
            value
        } else if self.random.next_boolean() {
            1
        } else {
            -1
        }
    }

    fn is_reachable(&self, x: i32, y: i32) -> bool {
        x >= 0 && y >= 0 && x < self.width && y < self.height && (self.tile_check)(x, y)
    }

    fn find_around(&mut self, creature: (i32, i32)) -> Option<(i32, i32)> {
        for _ in 0..Self::AROUND_TRIES {
            let x = creature.0 + self.random.next_int(Self::AREA_SIZE as u32) as i32 - Self::AREA_SIZE / 2;
            let y = creature.1 + self.random.next_int(Self::AREA_SIZE as u32) as i32 - Self::AREA_SIZE / 2;
            if self.is_reachable(x, y) {
                return Some((x, y));
            }
        }
        None
    }
}

fn clamp(value: i32, size: i32) -> i32 {
    value.min(size - 1).max(0)
}

impl World {
    /// `PositionSystem.getSensedEntities`: всё на тайлах в пределах чувств, кроме самого существа.
    pub(super) fn sensed_entities(&self, kwd: &KwdFile, id: WorldCreatureId) -> Vec<Sensed> {
        let creature = &self.creatures[id.0];
        let Some(senses) = creature.senses else { return Vec::new() };
        let Some(start) = position_tile(creature.pose.position) else { return Vec::new() };
        let range = senses.hear.max(senses.see) as i32;
        let mut sensed = self.entities_on(&self.sensed_tiles(kwd, start, range, creature.owner_id, true));
        sensed.retain(|&entity| entity != Sensed::Creature(id.0));
        sensed
    }

    /// Initial KWD alliances are already seeded in each keeper. Read only
    /// the live relationship here: SET_ALLIANCE may have removed that seed.
    pub(crate) fn is_enemy_owner(&self, ours: u8, theirs: u8) -> bool {
        self.keeper(ours)
            .is_some_and(|keeper| keeper.is_enemy(i16::from(theirs)))
    }

    fn is_ally_owner(&self, ours: u8, theirs: u8) -> bool {
        self.keeper(ours)
            .is_some_and(|keeper| keeper.is_ally(i16::from(theirs)))
    }

    /// Владелец для не-существа; существа с `Turncoat` сражаются за сторону
    /// заклинания (`CreatureController.getSideId`).
    fn sensed_side(&self, entity: Sensed) -> Option<u8> {
        match entity {
            Sensed::Creature(index) => Some(self.creature_side_id(WorldCreatureId(index))),
            _ => self.sensed_owner(entity),
        }
    }

    fn is_enemy(&self, id: WorldCreatureId, entity: Sensed) -> bool {
        let ours = self.creature_side_id(id);
        self.sensed_side(entity)
            .is_some_and(|theirs| self.is_enemy_owner(ours, theirs))
    }

    fn is_ally(&self, id: WorldCreatureId, entity: Sensed) -> bool {
        let ours = self.creature_side_id(id);
        self.sensed_side(entity)
            .is_some_and(|theirs| self.is_ally_owner(ours, theirs))
    }

    /// `isIncapacitated` для любой сущности: без `Health` — недееспособна.
    /// `Health` у объекта есть при здоровье в каталоге больше нуля, у двери —
    /// когда она построена, а не чертёж.
    fn is_entity_incapacitated(&self, kwd: &KwdFile, entity: Sensed) -> bool {
        match entity {
            Sensed::Creature(index) => self.creatures[index].is_incapacitated(),
            Sensed::Object(index) => !self.objects[index].as_ref().is_some_and(|object| {
                kwd.objects.as_ref().and_then(|defs| defs.get(&object.object_id)).is_some_and(|def| def.hp > 0)
            }),
            Sensed::Door(door) => self.door(door).is_none_or(|door| door.health.is_none()),
            // `TrapSystem.fire` ставит `Threat` только живой ловушке
            // (`Health` есть, когда `numberOfShots != 0` и она взведена).
            Sensed::Trap(index) => self.traps[index].health <= 0,
        }
    }

    /// `isThreat`: не недееспособна, не пленник/боец Арены и не курица.
    /// У не-существа `isCaptive`/`isChicken` в Java всегда ложны.
    fn is_threat(&self, kwd: &KwdFile, entity: Sensed) -> bool {
        if self.is_entity_incapacitated(kwd, entity) {
            return false;
        }
        match entity {
            Sensed::Creature(index) => {
                let creature = &self.creatures[index];
                !is_captive_creature(creature) && !is_chicken_creature(creature, self.game_time)
            }
            _ => true,
        }
    }

    /// `getThreat`: компонент `Threat` у существ и ловушек. У ловушки он
    /// равен `Trap.threat` с момента выстрела до `threatEndTime`
    /// (`TrapSystem.processTrap` снимает его в `tick_traps`).
    fn entity_threat(&self, entity: Sensed) -> i32 {
        match entity {
            Sensed::Creature(index) => self.creatures[index].threat,
            Sensed::Trap(index) => self.traps[index].threat,
            _ => 0,
        }
    }

    /// `ThreatSource.isThreateningUs`: не-существо угрожает всегда, существо —
    /// если атакует нас.
    fn is_threatening_us(&self, entity: Sensed, us: WorldCreatureId) -> bool {
        match entity {
            Sensed::Creature(index) => self.creatures[index].attack_target == Some(us),
            _ => true,
        }
    }

    /// `getFellowFighters`. Ошибка оригинала: у не-существа нет стиля боя
    /// (`null` не равен `NON_FIGHTER`), поэтому своя построенная дверь или
    /// объект со здоровьем тоже считаются бойцом рядом.
    fn fellow_fighters(&self, kwd: &KwdFile, id: WorldCreatureId, sensed: &[Sensed]) -> i32 {
        sensed
            .iter()
            .filter(|&&entity| {
                self.is_ally(id, entity)
                    && !self.is_entity_incapacitated(kwd, entity)
                    && match entity {
                        Sensed::Creature(index) => self.creatures[index].fighter,
                        _ => true,
                    }
            })
            .count() as i32
    }

    /// `getEnemyThreat`.
    fn enemy_threat(&self, kwd: &KwdFile, id: WorldCreatureId, sensed: &[Sensed]) -> i32 {
        sensed
            .iter()
            .filter(|&&entity| {
                self.is_enemy(id, entity) && self.is_threat(kwd, entity) && self.is_threatening_us(entity, id)
            })
            .map(|&entity| self.entity_threat(entity))
            .sum()
    }

    /// `getOurThreat`.
    fn our_threat(&self, kwd: &KwdFile, id: WorldCreatureId, sensed: &[Sensed]) -> i32 {
        sensed
            .iter()
            .filter(|&&entity| self.is_ally(id, entity) && self.is_threat(kwd, entity))
            .map(|&entity| self.entity_threat(entity))
            .sum()
    }

    /// `isHealthAtCriticalLevel`: `getHealthPercentage` во `float`.
    fn is_health_at_critical_level(&self, kwd: &KwdFile, id: WorldCreatureId) -> bool {
        let Some(health) = self.creatures[id.0].health else { return false };
        let percentage = ((health.current as f32 * 100.0) / health.maximum as f32) as i32;
        misc_value(kwd, MiscType::CreatureCriticalHealthPercentageOfMax) as f32 > percentage as f32
    }

    /// `isThreatTooHigh`.
    fn is_threat_too_high(&self, kwd: &KwdFile, id: WorldCreatureId, def: &Creature) -> bool {
        let sensed = self.sensed_entities(kwd, id);
        let creature = &self.creatures[id.0];
        let always_flee = def.has_flag(creature_flag::ALWAYS_FLEE);
        let threat_to_us = self.enemy_threat(kwd, id, &sensed);
        let threat_caused = if always_flee || self.is_health_at_critical_level(kwd, id) {
            creature.threat
        } else {
            self.our_threat(kwd, id, &sensed)
        };
        threat_to_us - threat_caused > creature.fear && (self.fellow_fighters(kwd, id, &sensed) == 0 || always_flee)
    }

    /// Своё целое Сердце подземелья под существом.
    fn in_own_dungeon_heart(&self, id: WorldCreatureId) -> bool {
        let creature = &self.creatures[id.0];
        position_tile(creature.pose.position)
            .and_then(|(x, y)| self.tile(x, y))
            .and_then(|tile| tile.room_id)
            .map(|room| &self.rooms[room as usize])
            .is_some_and(|room| room.room_id == ROOM_DUNGEON_HEART_ID && room.owner_id == creature.owner_id && !room.destroyed)
    }

    /// `isNearOwnHeart`: живое Сердце своего хранителя в 13² тайлах от
    /// центра. Локация Сердца — `Keeper.dungeonHeartLocation`; комната на её
    /// тайле должна существовать и не быть разрушенной. Именно так не-боец
    /// у своего Сердца «стоит на месте», а не только на тайле комнаты.
    fn is_near_own_heart(&self, id: WorldCreatureId) -> bool {
        let creature = &self.creatures[id.0];
        let Some((heart_x, heart_y)) = self
            .keeper(creature.owner_id)
            .and_then(|keeper| keeper.dungeon_heart_location())
        else {
            return false;
        };
        let (Ok(heart_x), Ok(heart_y)) = (u16::try_from(heart_x), u16::try_from(heart_y)) else {
            return false;
        };
        let room = self
            .tile(heart_x, heart_y)
            .and_then(|tile| tile.room_id)
            .and_then(|room| self.rooms.get(room as usize));
        if room.is_none_or(|room| room.destroyed) {
            return false;
        }
        // `Vector2.distanceSquared` во float от координат тайлов.
        let dx = creature.pose.position[0] - f32::from(heart_x);
        let dz = creature.pose.position[1] - f32::from(heart_y);
        dx * dx + dz * dz < NEAR_OWN_HEART_DISTANCE_SQUARED
    }

    /// `shouldFleeOrAttack` без Призыва к оружию. Обращение нейтральной
    /// сущности (`checkSurroundings`)
    /// сбрасывает автомат самого существа в `IDLE`, но решение о бое и
    /// бегстве всё равно принимается.
    pub(super) fn should_flee_or_attack(
        &mut self,
        kwd: &KwdFile,
        id: WorldCreatureId,
        def: &Creature,
        time: f64,
        rng: &mut JavaRandom,
    ) -> bool {
        if self.check_surroundings(kwd, id) {
            self.change_state(kwd, id, def, AiState::Idle, time, rng);
        }
        let fighter = self.creatures[id.0].fighter;
        let mut in_heart = false;
        if !self.creatures[id.0].fearless
            && !self.creatures[id.0].is_combat_pit_fighter()
            && self.is_threat_too_high(kwd, id, def)
        {
            // Боец не бежит со своего целого Сердца; не-боец стоит на месте
            // у своего Сердца (`isNearOwnHeart`, радиус 13² тайлов).
            let near_heart = if fighter {
                self.in_own_dungeon_heart(id)
            } else {
                self.is_near_own_heart(id)
            };
            if !near_heart {
                if self.creatures[id.0].ai_state != Some(AiState::Flee) {
                    self.change_state(kwd, id, def, AiState::Flee, time, rng);
                }
                return true;
            }
            in_heart = true;
        }
        let target = if fighter || in_heart { self.get_attack_target(kwd, id, def) } else { None };
        if let Some(target) = target {
            // `isInRange(TILE_WIDTH, target)` для не-бойца у своего Сердца;
            // для Сердца-цели расстояние — до его центра.
            let in_one_tile = match target {
                FightTarget::Creature(enemy) => self.is_in_range(id, 1.0, enemy),
                FightTarget::Heart(heart) => self.is_heart_in_range(id, heart, 1.0),
            };
            // `stateMachine.isInState(FIGHT) || isNearCallToArms` (C21):
            // уже начатый бой не прерывается отсутствием знамени.
            if (fighter || in_one_tile)
                && (self.creatures[id.0].ai_state == Some(AiState::Fight)
                    || self.is_near_call_to_arms(kwd, id))
            {
                if self.creatures[id.0].ai_state != Some(AiState::Fight) {
                    self.change_state(kwd, id, def, AiState::Fight, time, rng);
                }
                return true;
            }
        }
        // С бояться некого: заклинание по ближайшему трупу в дальности.
        self.creature_cast_corpse_spell(kwd, id, def, time, rng)
    }

    /// `getDistanceToCreature`.
    fn distance_to(&self, id: WorldCreatureId, other: WorldCreatureId) -> f32 {
        java_distance(self.creatures[id.0].pose.position, self.creatures[other.0].pose.position)
    }

    /// `isInRange`: в пределах дальности или стоим на одном тайле с целью.
    fn is_in_range(&self, id: WorldCreatureId, range: f32, target: WorldCreatureId) -> bool {
        let creature = &self.creatures[id.0];
        range >= self.distance_to(id, target)
            || (creature.navigation().is_none()
                && position_tile(creature.pose.position) == position_tile(self.creatures[target.0].pose.position))
    }

    /// `isWithinAttackDistance`: с заклинаниями дальность считается по
    /// готовым атакующим заклинаниям (`creature_spells.rs`).
    pub(super) fn is_within_attack_distance(&self, kwd: &KwdFile, id: WorldCreatureId, def: &Creature, target: WorldCreatureId, time: f64) -> bool {
        self.is_within_attack_distance_with_spells(kwd, id, def, target, time)
    }

    /// `hasPathToEntity`.
    fn has_path_to(&self, kwd: &KwdFile, id: WorldCreatureId, target: WorldCreatureId) -> bool {
        let creature = &self.creatures[id.0];
        let (Some(ours), Some(theirs)) =
            (position_tile(creature.pose.position), position_tile(self.creatures[target.0].pose.position))
        else {
            return false;
        };
        PathFinder::new(self, kwd, self.creature_agent(kwd, creature)).is_reachable(ours, theirs)
    }

    /// `isFleeing`: состояние в `CreatureAi`, то есть на конец прошлого такта
    /// или на момент своего обновления в этом.
    fn is_fleeing(&self, target: WorldCreatureId) -> bool {
        self.creatures[target.0].recorded_state == Some(AiState::Flee)
    }

    /// `getAttackTarget` без Арены: годная цель-существо сохраняется,
    /// цель-Сердце пересматривается через `getTargetWhileAttackingHeart`,
    /// новая цель — ближайший враг, а если бойцов среди замеченных врагов
    /// нет — Сердце врага ближе этой цели (или любое достижимое без неё).
    pub(super) fn get_attack_target(&mut self, kwd: &KwdFile, id: WorldCreatureId, def: &Creature) -> Option<FightTarget> {
        if self.creatures[id.0].is_combat_pit_fighter() {
            return self.combat_pit_opponent(kwd, id).map(FightTarget::Creature);
        }
        let peaceful = self.creatures[id.0].peaceful;
        let heart_target = self.creatures[id.0].heart_attack_target;
        let current_target = self.creatures[id.0].attack_target;
        if peaceful {
            self.creatures[id.0].attack_target = None;
            self.creatures[id.0].heart_attack_target = None;
            return None;
        }
        // Java сначала разбирает уже выбранное Сердце.
        if let Some(heart) = heart_target {
            if self.is_heart_to_attack(id, def, heart) {
                return Some(self.get_target_while_attacking_heart(kwd, id, def, heart));
            }
            self.creatures[id.0].heart_attack_target = None;
        }
        let horny = def.has_flag(creature_flag::IS_HORNY);
        let keep = current_target.filter(|&target| {
            let enemy = Sensed::Creature(target.0);
            !(self.creatures[target.0].is_incapacitated()
                || (self.is_fleeing(target) && !horny)
                || is_captive_creature(&self.creatures[target.0])
                || self.creatures[target.0].invisible.is_some()
                || !self.is_enemy(id, enemy)
                || self.is_unreachable(kwd, id, def, target))
        });
        if let Some(target) = keep {
            self.creatures[id.0].heart_attack_target = None;
            return Some(FightTarget::Creature(target));
        }
        let nearest = self.nearest_enemy(kwd, id, def, false);
        // `getNearestEnemy(true)` нужен только для поиска сердца врага:
        // Сердце берётся лишь когда замеченных врагов-бойцов нет вовсе.
        let heart = if self.nearest_enemy(kwd, id, def, true).is_none() {
            let max_distance = nearest.map_or(f32::MAX, |enemy| self.distance_to(id, enemy));
            self.nearest_enemy_heart(kwd, id, def, max_distance)
        } else {
            None
        };
        if let Some(heart) = heart {
            self.creatures[id.0].attack_target = None;
            self.creatures[id.0].heart_attack_target = Some(heart);
            return Some(FightTarget::Heart(heart));
        }
        self.creatures[id.0].attack_target = nearest;
        self.creatures[id.0].heart_attack_target = None;
        nearest.map(FightTarget::Creature)
    }

    /// `isHeartToAttack`: живое (есть `Health` больше нуля) Сердце врага,
    /// а существо — боец по стилю боя (`NON_FIGHTER` Сердца не атакует).
    fn is_heart_to_attack(&self, id: WorldCreatureId, def: &Creature, heart: WorldObjectId) -> bool {
        if def.fight_style == 0 {
            return false;
        }
        let Some(object) = self.object(heart) else { return false };
        object.object_id == OBJECT_HEART_ID
            && object.health.is_some_and(|health| health.current > 0)
            && self.is_enemy_owner(self.creature_side_id(id), object.owner_id)
    }

    /// `getTargetWhileAttackingHeart`: боец врага прерывает атаку Сердца
    /// всегда, рабочий — только если он ближе Сердца; иначе бьём дальше.
    fn get_target_while_attacking_heart(&mut self, kwd: &KwdFile, id: WorldCreatureId, def: &Creature, heart: WorldObjectId) -> FightTarget {
        let enemy = match self.nearest_enemy(kwd, id, def, true) {
            Some(enemy) => Some(enemy),
            None => match self.nearest_enemy(kwd, id, def, false) {
                Some(enemy) if self.distance_to(id, enemy) < self.distance_to_heart(id, heart) => Some(enemy),
                _ => None,
            },
        };
        if let Some(enemy) = enemy {
            self.creatures[id.0].attack_target = Some(enemy);
            self.creatures[id.0].heart_attack_target = None;
            return FightTarget::Creature(enemy);
        }
        FightTarget::Heart(heart)
    }

    /// `getNearestEnemyHeart`: ближайший ощущаемый вражеский Сердце с
    /// достижимым тайлом атаки, ближе `max_distance` от существа.
    fn nearest_enemy_heart(&self, kwd: &KwdFile, id: WorldCreatureId, def: &Creature, max_distance: f32) -> Option<WorldObjectId> {
        let mut nearest = None;
        let mut nearest_distance = max_distance;
        for entity in self.sensed_entities(kwd, id) {
            let Sensed::Object(index) = entity else { continue };
            let heart = WorldObjectId(index);
            if !self.is_heart_to_attack(id, def, heart) || self.heart_attack_tile(kwd, id, heart).is_none() {
                continue;
            }
            let distance = self.distance_to_heart(id, heart);
            if distance < nearest_distance {
                nearest_distance = distance;
                nearest = Some(heart);
            }
        }
        nearest
    }

    /// Тайл центра Сердца (`getHeartTile`).
    fn heart_tile(&self, heart: WorldObjectId) -> Option<Point> {
        self.object(heart)
            .and_then(|object| position_tile([object.position[0], object.position[2]]))
    }

    /// `getDistanceToCreature` для Сердца.
    fn distance_to_heart(&self, id: WorldCreatureId, heart: WorldObjectId) -> f32 {
        let Some(object) = self.object(heart) else { return f32::MAX };
        java_distance(self.creatures[id.0].pose.position, [object.position[0], object.position[2]])
    }

    /// `isWithinAttackDistance` для Сердца.
    fn is_within_heart_attack_distance(&self, id: WorldCreatureId, heart: WorldObjectId) -> bool {
        let Some(heart_tile) = self.heart_tile(heart) else { return false };
        let creature = &self.creatures[id.0];
        heart_is_in_reach(creature.pose.position, heart_tile, creature.melee.range)
    }

    /// `isInRange(range, heart)`: в пределах дальности от центра Сердца
    /// или стоим на его тайле, как `isInRange` для существа.
    fn is_heart_in_range(&self, id: WorldCreatureId, heart: WorldObjectId, range: f32) -> bool {
        range >= self.distance_to_heart(id, heart)
            || (self.creatures[id.0].navigation().is_none()
                && position_tile(self.creatures[id.0].pose.position) == self.heart_tile(heart))
    }

    /// `getHeartAttackTile`: ближайший к существу тайл кольца вокруг
    /// Сердца (манхэттенское расстояние не меньше `RING_DISTANCE`), откуда
    /// Столб уже в досягаемости и куда есть путь. Как в Java, сплошные
    /// тайлы отсекаются без поиска пути.
    fn heart_attack_tile(&self, kwd: &KwdFile, id: WorldCreatureId, heart: WorldObjectId) -> Option<Point> {
        let creature = &self.creatures[id.0];
        let our_tile = position_tile(creature.pose.position)?;
        let heart_tile = self.heart_tile(heart)?;
        let melee_range = creature.melee.range;
        let mut ring = Vec::new();
        for dx in -HEART_RING_DISTANCE..=HEART_RING_DISTANCE {
            for dz in -HEART_RING_DISTANCE..=HEART_RING_DISTANCE {
                if dx.abs() + dz.abs() < HEART_RING_DISTANCE {
                    continue;
                }
                let (Ok(x), Ok(z)) = (
                    u16::try_from(i32::from(heart_tile.0) + dx),
                    u16::try_from(i32::from(heart_tile.1) + dz),
                ) else {
                    continue;
                };
                if heart_is_in_reach([f32::from(x), f32::from(z)], heart_tile, melee_range) {
                    ring.push((x, z));
                }
            }
        }
        let distance = |tile: Point| {
            java_distance(
                [f32::from(tile.0), f32::from(tile.1)],
                [f32::from(our_tile.0), f32::from(our_tile.1)],
            )
        };
        ring.sort_by(|&a, &b| distance(a).partial_cmp(&distance(b)).unwrap_or(std::cmp::Ordering::Equal));
        ring.into_iter().find(|&tile| tile == our_tile
                || (self.is_walkable(kwd, tile)
                    && PathFinder::new(self, kwd, self.creature_agent(kwd, &self.creatures[id.0])).is_reachable(our_tile, tile)))
    }

    /// `isWalkable`: тайл есть на карте и местность не сплошная.
    fn is_walkable(&self, kwd: &KwdFile, tile: Point) -> bool {
        self.tile(tile.0, tile.1).is_some_and(|tile| {
            self.terrain(kwd, tile)
                .is_none_or(|terrain| !terrain.has_flag(ok_assets::kwd::terrain::terrain_flag::SOLID))
        })
    }

    /// `isUnreachable`.
    fn is_unreachable(&self, kwd: &KwdFile, id: WorldCreatureId, def: &Creature, target: WorldCreatureId) -> bool {
        self.creatures[id.0].navigation().is_none()
            && !self.is_within_attack_distance(kwd, id, def, target, self.game_time)
            && !self.has_path_to(kwd, id, target)
    }

    /// `getEntitiesInNoticeRange`: существа на квадрате тайлов вокруг нас,
    /// x во внешнем цикле. Без `Senses` — ощущаемые (у живых существ Rust
    /// `Senses` есть всегда, а без них набор пуст).
    fn creatures_in_notice_range(&self, id: WorldCreatureId) -> Vec<WorldCreatureId> {
        let creature = &self.creatures[id.0];
        let (Some(senses), Some((tx, ty))) = (creature.senses, position_tile(creature.pose.position)) else {
            return Vec::new();
        };
        let range = (f64::from(senses.see.max(senses.hear) / other_alignment_distance_factor())).ceil() as f32 as i32;
        let mut found = Vec::new();
        for x in i32::from(tx) - range..=i32::from(tx) + range {
            for y in i32::from(ty) - range..=i32::from(ty) + range {
                let (Ok(x), Ok(y)) = (u16::try_from(x), u16::try_from(y)) else { continue };
                if self.tile(x, y).is_none() {
                    continue;
                }
                found.extend(
                    self.creatures
                        .iter()
                        .enumerate()
                        .filter(|&(index, other)| {
                            index != id.0
                                && !other.removed
                                && position_tile(other.pose.position) == Some((x, y))
                        })
                        .map(|(index, _)| WorldCreatureId(index)),
                );
            }
        }
        found
    }

    /// `getNearestEnemy`: ближайший замеченный враг, но прежде ближайший
    /// из тех, кто атакует нас; с `fighters_only` рабочие исключены.
    /// Удалённые (`removed`) существа в перечни целей не попадают.
    fn nearest_enemy(&self, kwd: &KwdFile, id: WorldCreatureId, def: &Creature, fighters_only: bool) -> Option<WorldCreatureId> {
        let mut nearest = None;
        let mut nearest_distance = f32::MAX;
        let mut attacker = None;
        let mut attacker_distance = f32::MAX;
        for other in self.creatures_in_notice_range(id) {
            if !(self.is_enemy(id, Sensed::Creature(other.0))
                && !(self.creatures[other.0].is_incapacitated()
                    || self.is_fleeing(other)
                    || is_captive_creature(&self.creatures[other.0])
                    || self.creatures[other.0].invisible.is_some()
                    || (fighters_only && self.creatures[other.0].worker))
                && self.is_noticed(kwd, id, def, other)
                && self.has_room_for_attacker(kwd, id, other)
                && (self.has_path_to(kwd, id, other) || self.is_within_attack_distance(kwd, id, def, other, self.game_time)))
            {
                continue;
            }
            let distance = self.distance_to(id, other);
            if distance < nearest_distance {
                nearest_distance = distance;
                nearest = Some(other);
            }
            if distance < attacker_distance && self.creatures[other.0].attack_target == Some(id) {
                attacker_distance = distance;
                attacker = Some(other);
            }
        }
        attacker.or(nearest)
    }

    /// `isNoticed`: видно ближе дальности зрения по прямой без скалы, слышно
    /// ближе дальности слуха, если и путь туда (диагональ — полтора шага) короче.
    fn is_noticed(&self, kwd: &KwdFile, id: WorldCreatureId, def: &Creature, other: WorldCreatureId) -> bool {
        let creature = &self.creatures[id.0];
        let Some(senses) = creature.senses else { return true };
        let ours = creature.pose.position;
        let theirs = self.creatures[other.0].pose.position;
        let mut distance = java_distance(ours, theirs);
        let other_alignment = if def.has_flag(creature_flag::IS_GOOD) {
            creature_flag::IS_EVIL
        } else {
            creature_flag::IS_GOOD
        };
        let other_def = kwd.creatures.as_ref().and_then(|defs| defs.get(&self.creatures[other.0].creature_id));
        if other_def.is_some_and(|d| d.has_flag(other_alignment)) {
            distance *= other_alignment_distance_factor();
        }
        if distance < senses.see && self.has_line_of_sight(kwd, ours, theirs) {
            return true;
        }
        if distance >= senses.hear {
            return false;
        }
        let (Some(our_tile), Some(their_tile)) = (position_tile(ours), position_tile(theirs)) else { return false };
        if our_tile == their_tile {
            return true;
        }
        let Some(path) = PathFinder::new(self, kwd, self.creature_agent(kwd, creature)).find_path(our_tile, their_tile)
        else {
            return false;
        };
        let mut walk = 0.0f32;
        let mut previous = our_tile;
        for &tile in &path.points {
            let dx = tile.0.abs_diff(previous.0);
            let dy = tile.1.abs_diff(previous.1);
            walk += f32::from(dx.max(dy)) + f32::from(dx.min(dy)) / 2.0;
            previous = tile;
        }
        walk < senses.hear
    }

    /// `PositionSystem.blocksSenses`.
    fn blocks_senses(&self, kwd: &KwdFile, x: i32, y: i32) -> bool {
        let (Ok(x), Ok(y)) = (u16::try_from(x), u16::try_from(y)) else { return true };
        self.tile(x, y).is_none_or(|tile| {
            self.terrain(kwd, tile)
                .is_some_and(|t| t.has_flag(ok_assets::kwd::terrain::terrain_flag::SOLID))
        })
    }

    /// `PositionSystem.hasLineOfSight`: по линии от тайла к тайлу; через угол
    /// линию закрывает и любой из двух тайлов возле него (DKII.EXE 0x4512F0).
    pub(super) fn has_line_of_sight(&self, kwd: &KwdFile, from: PlanePoint, to: PlanePoint) -> bool {
        let Some(start) = position_tile(from) else { return false };
        let (mut x, mut y) = (i32::from(start.0), i32::from(start.1));
        let dx = to[0] - from[0];
        let dz = to[1] - from[1];
        let step_x = if dx > 0.0 { 1 } else { -1 };
        let step_y = if dz > 0.0 { 1 } else { -1 };
        let mut edge_x = if dx == 0.0 { f32::MAX } else { ((x as f32 + step_x as f32 * 0.5) - from[0]) / dx };
        let mut edge_y = if dz == 0.0 { f32::MAX } else { ((y as f32 + step_y as f32 * 0.5) - from[1]) / dz };
        while edge_x < 1.0 || edge_y < 1.0 {
            let crosses_x = edge_x <= edge_y;
            let crosses_y = edge_y <= edge_x;
            if crosses_x
                && crosses_y
                && (self.blocks_senses(kwd, x + step_x, y) || self.blocks_senses(kwd, x, y + step_y))
            {
                return false;
            }
            if crosses_x {
                x += step_x;
                edge_x += 1.0 / dx.abs();
            }
            if crosses_y {
                y += step_y;
                edge_y += 1.0 / dz.abs();
            }
            if self.blocks_senses(kwd, x, y) {
                return false;
            }
        }
        true
    }

    /// `hasAttackSpell`: в книге существа есть атакующее заклинание
    /// (готовность не важна, смотрим только каталог по id слота).
    fn creature_has_attack_spell(&self, kwd: &KwdFile, creature: WorldCreatureId) -> bool {
        let Some(catalog) = kwd.creature_spells.as_ref() else { return false };
        self.creatures[creature.0].spellbook().iter().any(|slot| {
            catalog
                .get(&slot.spell_id)
                .is_some_and(|spell| spell.flags & creature_spell_flag::IS_ATTACKING != 0)
        })
    }

    /// `hasRoomForAttacker`: у цели по восемь мест ближним и дальним
    /// атакующим; дальние сверх восьми занимают места ближних, а маг без
    /// места среди дальних может биться в ближнем бою. Удалённые (`removed`)
    /// существа слотов не занимают, как после `removeEntity`.
    fn has_room_for_attacker(&self, kwd: &KwdFile, id: WorldCreatureId, target: WorldCreatureId) -> bool {
        let mut melee_attackers = 0;
        let mut ranged_attackers = 0;
        for (index, attacker) in self.creatures.iter().enumerate() {
            if attacker.removed || attacker.attack_target != Some(target) {
                continue;
            }
            if index == id.0 {
                return true;
            }
            if self.creature_has_attack_spell(kwd, WorldCreatureId(index)) {
                ranged_attackers += 1;
            } else {
                melee_attackers += 1;
            }
        }
        melee_attackers += (ranged_attackers - MAX_RANGED_ATTACKERS).max(0);
        melee_attackers < MAX_MELEE_ATTACKERS
            || (ranged_attackers < MAX_RANGED_ATTACKERS && self.creature_has_attack_spell(kwd, id))
    }

    /// `isScared`: три проверки подряд с угрозой в бою выше страха.
    pub(super) fn is_scared(&mut self, kwd: &KwdFile, id: WorldCreatureId) -> bool {
        let creature = &self.creatures[id.0];
        let back_off = creature.back_off;
        let mut checks = 0;
        if !creature.fearless && !creature.is_combat_pit_fighter() && self.fight_threat(kwd, id) > creature.fear {
            checks = back_off.map_or(1, |b| b.over_threat_checks + 1).min(SCARED_OVER_THREAT_CHECKS);
        }
        if back_off.is_none_or(|b| b.over_threat_checks != checks) {
            self.creatures[id.0].back_off =
                Some(BackOff { over_threat_checks: checks, end_time: back_off.map_or(0.0, |b| b.end_time) });
        }
        checks >= SCARED_OVER_THREAT_CHECKS
    }

    /// `getFightThreat`: враг делит свою угрозу поровну между своей целью и
    /// теми, кто атакует его. Рядом со своим Сердцем угроза умножается на
    /// `min(chebyshev_to_heart, 10)/10` (DK II 0x45E4F0).
    /// Удалённые (`removed`) существа угрозы не создают. Соперник же
    /// засчитывается, если у врага есть `AttackTarget` — в Rust это либо
    /// существо, либо Сердце, — даже когда цель уже удалена: поле атаки
    /// при удалении цели не сбрасывается, как в Java.
    fn fight_threat(&self, kwd: &KwdFile, id: WorldCreatureId) -> i32 {
        // Цель-Сердце здесь не участвует: у объекта нет `Threat`, и в Java
        // его вклад в `getFightThreat` — ноль (`heart_attack_target` отдельно).
        let our_target = self.creatures[id.0].attack_target;
        let mut enemies: Vec<WorldCreatureId> = self
            .creatures
            .iter()
            .enumerate()
            .filter(|(_, c)| !c.removed && c.attack_target == Some(id))
            .map(|(index, _)| WorldCreatureId(index))
            .collect();
        if let Some(target) = our_target {
            if !self.creatures[target.0].removed && !enemies.contains(&target) {
                enemies.push(target);
            }
        }
        let mut threat = 0;
        for enemy in enemies {
            let enemy_target = self.creatures[enemy.0].attack_target;
            let shares = i32::from(enemy_target == Some(id)) + i32::from(our_target == Some(enemy));
            let entity = Sensed::Creature(enemy.0);
            if shares > 0 && self.is_enemy(id, entity) && self.is_threat(kwd, entity) {
                let opponents = self
                    .creatures
                    .iter()
                    .filter(|c| !c.removed && c.attack_target == Some(enemy))
                    .count() as i32
                    + i32::from(
                        enemy_target.is_some() || self.creatures[enemy.0].heart_attack_target.is_some(),
                    );
                threat += shares * (self.creatures[enemy.0].threat / opponents);
            }
        }
        if let Some((heart_x, heart_y)) = self
            .keeper(self.creatures[id.0].owner_id)
            .and_then(|keeper| keeper.dungeon_heart_location())
        {
            if let Some((tile_x, tile_y)) = position_tile(self.creatures[id.0].pose.position) {
                let distance = (i32::from(tile_x) - heart_x)
                    .abs()
                    .max((i32::from(tile_y) - heart_y).abs());
                threat = threat * distance.min(HEART_THREAT_DISTANCE) / HEART_THREAT_DISTANCE;
            }
        }
        threat
    }

    /// `startBackOff`: чем сильнее страх, тем раньше конец отхода; от того,
    /// кто догонит, не отходят. Длительности в тактах, хоть и названы секундами.
    pub(super) fn start_back_off(&mut self, kwd: &KwdFile, id: WorldCreatureId, time: f64) {
        let creature = &self.creatures[id.0];
        let fear = creature.fear;
        let mut turns = 0;
        // У Сердца нет скорости бега: в Java от цели без `CreatureComponent`
        // отходят всегда (`targetCreature == null` в `startBackOff`).
        let can_outrun = match creature.attack_target {
            Some(target) => self.creatures[target.0].run_speed <= creature.run_speed,
            None => creature.heart_attack_target.is_some(),
        };
        if fear > 0 && creature.fighter && can_outrun {
            let minimum = misc_value(kwd, MiscType::BackOffMinimumDurationSeconds) as f32 as i32;
            let maximum = misc_value(kwd, MiscType::BackOffMaximumDurationSeconds) as f32 as i32;
            turns = minimum + (maximum - minimum) * (4 - (self.fight_threat(kwd, id) / fear).min(4));
        }
        let checks = creature.back_off.map_or(0, |b| b.over_threat_checks);
        let tps = f64::from(self.logic_ticks_per_second());
        self.creatures[id.0].back_off = Some(BackOff { over_threat_checks: checks, end_time: time + f64::from(turns) / tps });
    }

    /// `isBackOffOver`.
    fn is_back_off_over(&self, id: WorldCreatureId, time: f64) -> bool {
        self.creatures[id.0].back_off.is_none_or(|b| b.end_time <= time)
    }

    /// `backOff`: вне досягаемости цели существо стоит, иначе отступает на
    /// тайл прямо от неё или вдоль стены за спиной (DK II 0x4602E0).
    fn back_off_step(&mut self, kwd: &KwdFile, id: WorldCreatureId) -> bool {
        let creature = &self.creatures[id.0];
        // У Сердца нет `CreatureMeleeAttack`: Java берёт дальность цели 0.
        let (target_position, target_range) = match creature.attack_target {
            Some(target) => (self.creatures[target.0].pose.position, self.creatures[target.0].melee.range),
            None => {
                let Some(object) = creature.heart_attack_target.and_then(|heart| self.object(heart)) else {
                    return false;
                };
                ([object.position[0], object.position[2]], 0.0)
            }
        };
        let position = creature.pose.position;
        let range = BACK_OFF_RANGE.max(target_range);
        let dx = position[0] - target_position[0];
        let dz = position[1] - target_position[1];
        if dx * dx + dz * dz > range * range * 5.0 / 4.0 {
            self.creatures[id.0].stop_navigation();
            return true;
        }
        if creature.navigation().is_some() {
            return true;
        }
        let Some(tile) = position_tile(position) else { return false };
        let face = position_tile(target_position);
        let round = |v: f32| (v + 0.5).floor() as i32;
        let direction = round((f64::from(dz).atan2(f64::from(dx)) as f32) / QUARTER_PI);
        let pathfinder = PathFinder::new(self, kwd, self.creature_agent(kwd, creature));
        for turn in [0, 1, -1, 2, -2] {
            let angle = (direction + turn) as f32 * QUARTER_PI;
            let step_x = i32::from(tile.0) + round(f64::from(angle).cos() as f32);
            let step_y = i32::from(tile.1) + round(f64::from(angle).sin() as f32);
            let (Ok(step_x), Ok(step_y)) = (u16::try_from(step_x), u16::try_from(step_y)) else { continue };
            let step = (step_x, step_y);
            if let Some(path) = pathfinder.find_path(tile, step) {
                let waypoints = path.points.iter().map(|&(x, y)| [f32::from(x), f32::from(y)]).collect();
                self.creatures[id.0].navigation = Some(Route { target: step, face, waypoints });
                return true;
            }
        }
        false
    }

    /// `navigateToAttackTarget`: туда, где цель сейчас.
    fn navigate_to_attack_target(&mut self, kwd: &KwdFile, id: WorldCreatureId, target: WorldCreatureId, time: f64) {
        let Some(destination) = position_tile(self.creatures[target.0].pose.position) else { return };
        let creature = &self.creatures[id.0];
        if creature.navigation().is_some_and(|nav| nav.target == destination) {
            return;
        }
        if Some(destination) != position_tile(creature.pose.position) {
            let request = RouteRequest { target: destination, face: None, work_position: None };
            self.navigate_creature(kwd, id, request, time);
        }
    }

    /// `navigateToHeart`: уже выбранный навигацией тайл в досягаемости
    /// Столба не трогаем; иначе идти на тайл атаки лицом к Сердцу.
    /// Достижимого тайла нет — цель снять (`setAttackTarget(null)` в Java).
    fn navigate_to_heart(&mut self, kwd: &KwdFile, id: WorldCreatureId, heart: WorldObjectId, time: f64) {
        let Some(heart_tile) = self.heart_tile(heart) else {
            self.creatures[id.0].heart_attack_target = None;
            return;
        };
        let (navigation_target, melee_range) = {
            let creature = &self.creatures[id.0];
            (creature.navigation().map(|navigation| navigation.target), creature.melee.range)
        };
        if let Some(target) = navigation_target {
            if heart_is_in_reach([f32::from(target.0), f32::from(target.1)], heart_tile, melee_range) {
                return;
            }
        }
        let Some(attack_tile) = self.heart_attack_tile(kwd, id, heart) else {
            self.creatures[id.0].heart_attack_target = None;
            return;
        };
        if Some(attack_tile) != position_tile(self.creatures[id.0].pose.position) {
            let request = RouteRequest { target: attack_tile, face: Some(heart_tile), work_position: None };
            self.navigate_creature(kwd, id, request, time);
        }
    }

    /// `flee`: от ближайшей угрозы, а без неё — к `heart.x-2, heart.y-2`
    /// своего хранителя; случайная точка — только если Сердца нет.
    pub(super) fn flee(&mut self, kwd: &KwdFile, id: WorldCreatureId, time: f64, rng: &mut JavaRandom) {
        match self.find_threat_location(kwd, id) {
            Some(threat) => self.flee_from(kwd, id, threat, time),
            None => {
                let heart = self
                    .keeper(self.creatures[id.0].owner_id)
                    .and_then(|keeper| keeper.dungeon_heart_location());
                let Some((heart_x, heart_y)) = heart else {
                    self.navigate_to_random_point(kwd, id, time, rng);
                    return;
                };
                // Отрицательная цель в Java не имеет пути; в Rust тайл —
                // u16, поэтому просто не создаём навигацию.
                let (Ok(target_x), Ok(target_y)) =
                    (u16::try_from(heart_x - 2), u16::try_from(heart_y - 2))
                else {
                    return;
                };
                let request = RouteRequest { target: (target_x, target_y), face: None, work_position: None };
                self.navigate_creature(kwd, id, request, time);
            }
        }
    }

    /// `findThreatLocation`: тайл ближайшей ощущаемой угрозы нам.
    fn find_threat_location(&self, kwd: &KwdFile, id: WorldCreatureId) -> Option<Point> {
        let ours = position_tile(self.creatures[id.0].pose.position)?;
        let distance = |p: Point| {
            let dx = f64::from(p.0) - f64::from(ours.0);
            let dy = f64::from(p.1) - f64::from(ours.1);
            (dx * dx + dy * dy).sqrt()
        };
        let mut nearest: Option<Point> = None;
        for entity in self.sensed_entities(kwd, id) {
            if !(self.is_enemy(id, entity)
                && self.is_threat(kwd, entity)
                && self.entity_threat(entity) > 0
                && self.is_threatening_us(entity, id))
            {
                continue;
            }
            let Some(tile) = self.sensed_tile(entity) else { continue };
            if nearest.is_none_or(|n| distance(tile) < distance(n)) {
                nearest = Some(tile);
            }
        }
        nearest
    }

    fn sensed_tile(&self, entity: Sensed) -> Option<Point> {
        match entity {
            Sensed::Creature(index) => position_tile(self.creatures[index].pose.position),
            Sensed::Object(index) => {
                let object = self.objects[index].as_ref()?;
                position_tile([object.position[0], object.position[2]])
            }
            Sensed::Door(door) => Some(self.door(door)?.point),
            Sensed::Trap(index) => self.traps[index].point,
        }
    }

    /// `fleeFrom`. В Java `FleeDestinationFinder` берёт незасеянный
    /// `ThreadLocalRandom`; здесь его заменяет отдельный `flee_random`, не
    /// трогающий общие генераторы. Сценарии оставляют один вариант.
    fn flee_from(&mut self, kwd: &KwdFile, id: WorldCreatureId, threat: Point, time: f64) {
        let Some(ours) = position_tile(self.creatures[id.0].pose.position) else { return };
        let owner = self.creatures[id.0].owner_id;
        let mut random = std::mem::replace(&mut self.flee_random, JavaRandom::new(0));
        let creature = &self.creatures[id.0];
        let pathfinder = PathFinder::new(self, kwd, self.creature_agent(kwd, creature));
        let destination = {
            let mut finder = FleeDestinationFinder {
                width: i32::from(self.width),
                height: i32::from(self.height),
                tile_check: |x: i32, y: i32| pathfinder.is_reachable(ours, (x as u16, y as u16)),
                own_floor: |x: i32, y: i32| {
                    self.tile(x as u16, y as u16).is_some_and(|tile| {
                        tile.owner_id == owner
                            && !self
                                .terrain(kwd, tile)
                                .is_some_and(|t| t.has_flag(ok_assets::kwd::terrain::terrain_flag::SOLID))
                    })
                },
                random: &mut random,
            };
            let ours = (i32::from(ours.0), i32::from(ours.1));
            finder
                .find_away_from(ours, (i32::from(threat.0), i32::from(threat.1)), FLEE_DISTANCE)
                .or_else(|| finder.find_around(ours))
        };
        self.flee_random = random;
        if let Some((x, y)) = destination {
            let request = RouteRequest { target: (x as u16, y as u16), face: None, work_position: None };
            self.navigate_creature(kwd, id, request, time);
        }
    }

    /// `FIGHT.update`: без цели — `IDLE`, напуганный отходит (`BACK_OFF`),
    /// в досягаемости останавливается и бьёт, иначе идёт к цели.
    pub(super) fn fight_update(&mut self, kwd: &KwdFile, id: WorldCreatureId, def: &Creature, time: f64, rng: &mut JavaRandom) {
        let Some(target) = self.get_attack_target(kwd, id, def) else {
            self.change_state(kwd, id, def, AiState::Idle, time, rng);
            return;
        };
        if self.withdraw_to_hero_lair(kwd, id, def) {
            return;
        }
        if self.is_scared(kwd, id) {
            self.change_state(kwd, id, def, AiState::BackOff, time, rng);
            return;
        }
        if self.creature_cast_support_spell(kwd, id, def, time, rng) {
            return;
        }
        match target {
            FightTarget::Creature(enemy) => {
                if self.is_within_attack_distance(kwd, id, def, enemy, time) {
                    self.creatures[id.0].stop_navigation();
                    self.execute_attack(kwd, id, def, target, time, rng);
                } else {
                    self.navigate_to_attack_target(kwd, id, enemy, time);
                }
            }
            FightTarget::Heart(heart) => {
                if self.is_within_heart_attack_distance(id, heart) {
                    self.creatures[id.0].stop_navigation();
                    self.execute_attack(kwd, id, def, target, time, rng);
                } else {
                    self.navigate_to_heart(kwd, id, heart, time);
                }
            }
        }
    }

    /// `CreatureController.attackAdjacentDoor` / `DoorAttackTarget`: IDLE
    /// существа хранителя (не героя) ищет вражескую дверь на четырёх
    /// соседних тайлах и бьёт её ближним ударом (C18). Ловушки Rust пока не
    /// размечает, поэтому `attackVisibleTrap` не перенесён.
    pub(super) fn attack_adjacent_door(
        &mut self,
        _kwd: &KwdFile,
        id: WorldCreatureId,
        def: &Creature,
        time: f64,
    ) -> bool {
        let creature = &self.creatures[id.0];
        // Готовность: `Peaceful` и `DoorAttackTarget.attacksAdjacentWhenIdle`
        // (только существа хранителей, не герои и не нейтральные).
        if creature.peaceful
            || creature.worker
            || i16::from(creature.owner_id) <= i16::from(NEUTRAL_PLAYER_ID)
            // `DoorAttackTarget.canBreak`: не-боец двери не ломает.
            || def.fight_style == 0
        {
            return false;
        }
        let Some((x, z)) = position_tile(creature.pose.position) else {
            return false;
        };
        let side = self.creature_side_id(id);
        // `NEIGHBOURS = {{0,-1},{1,0},{0,1},{-1,0}}`.
        for (dx, dz) in [(0i32, -1i32), (1, 0), (0, 1), (-1, 0)] {
            let (Ok(nx), Ok(nz)) = (u16::try_from(i32::from(x) + dx), u16::try_from(i32::from(z) + dz))
            else {
                continue;
            };
            // `getBlockingDoor(tile)`: своя незапертая дверь не мешает.
            let Some(door_id) = self.blocking_door((nx, nz), creature.owner_id) else {
                continue;
            };
            let Some(door) = self.door(door_id) else {
                continue;
            };
            if door.blueprint
                || !door.is_breakable()
                || !self.is_enemy_owner(side, door.owner_id)
            {
                continue;
            }
            // `attackDoor`: удар по перезарядке, состояние `MELEE_ATTACK`;
            // `update_door_attack` продолжить бой, пока дверь рядом.
            self.creatures[id.0].attack_door = Some(door_id);
            self.attack_door_now(id, door_id, time);
            return true;
        }
        false
    }

    /// `CreatureController.attackDoor`: удар по соседней двери тем же уроном
    /// и с той же перезарядкой, что и ближний удар по существу. Как и в Java,
    /// существо переходит в `MELEE_ATTACK` (анимация замаха), после которого
    /// `MELEE_ATTACK.update` возвращает его в `FIGHT`/`IDLE`. Урон копится
    /// в `Damage` двери и применяется в `HealthSystem`.
    pub(super) fn attack_door_now(&mut self, id: WorldCreatureId, door_id: WorldDoorId, time: f64) {
        let melee = self.creatures[id.0].melee;
        let Some(door) = self.door(door_id) else {
            self.creatures[id.0].attack_door = None;
            return;
        };
        if door.blueprint || !door.is_breakable() {
            self.creatures[id.0].attack_door = None;
            return;
        }
        if !is_attack_recharged(&melee, time) {
            return;
        }
        // Новый `CreatureMeleeAttack` в Java замах не переносит (`swipe` —
        // поле свежего компонента), поэтому удар по двери всегда обычным замахом.
        self.creatures[id.0].melee = MeleeAttack { started_at: Some(time), swipe: false, ..melee };
        // `stateMachine.changeState(MELEE_ATTACK)`: enter пуст, но `exit`
        // прежнего состояния нужен. Как `DefaultStateMachine`, повторный вход
        // в то же состояние — no-op. Время входа ставим сразу, иначе
        // `melee_attack_update` в этом же такте увидит старый
        // `state_started_at` и сбросит замах в `FIGHT` до его начала.
        if self.creatures[id.0].ai_state != Some(AiState::MeleeAttack) {
            self.creatures[id.0].exit_state();
            let creature = &mut self.creatures[id.0];
            creature.ai_state = Some(AiState::MeleeAttack);
            creature.state_started_at = time;
        }
        self.damage_door(door_id, melee.damage);
    }

    /// Удар по двери повторяется, пока она рядом и жива; перезарядка — из
    /// тех же полей `MeleeAttack`, что и у боя с существом.
    pub(super) fn update_door_attack(&mut self, id: WorldCreatureId, time: f64) {
        // Замах уже играет: повторный удар — только после возврата в
        // `FIGHT`/`IDLE`, как в Java (`attackDoor` из этих состояний).
        if self.creatures[id.0].ai_state == Some(AiState::MeleeAttack) {
            return;
        }
        let Some(door_id) = self.creatures[id.0].attack_door else { return };
        let Some(door) = self.door(door_id) else {
            self.creatures[id.0].attack_door = None;
            return;
        };
        if door.blueprint || !door.is_breakable() {
            self.creatures[id.0].attack_door = None;
            return;
        }
        let point = door.point;
        let Some(ours) = position_tile(self.creatures[id.0].pose.position) else { return };
        let dx = i32::from(ours.0).abs_diff(i32::from(point.0));
        let dy = i32::from(ours.1).abs_diff(i32::from(point.1));
        if dx + dy > 1 {
            return;
        }
        self.attack_door_now(id, door_id, time);
    }

    /// `executeAttack`: в дальности ближнего боя (для Сердца — в
    /// досягаемости Столба) и с готовым ударом существо замахивается
    /// (`MELEE_ATTACK`), половина замахов при флаге `RANDOM_SWIPE` и
    /// анимации `SWIPE` — по `FastMath.rand`. Удар (`MeleeHit`) достигает
    /// цели через задержку выстрела, округлённую вниз до целых тактов.
    /// Вне дальности оригинал выбирает атакующее заклинание
    /// (`creature_spells.rs`).
    fn execute_attack(
        &mut self,
        kwd: &KwdFile,
        id: WorldCreatureId,
        def: &Creature,
        target: FightTarget,
        time: f64,
        rng: &mut JavaRandom,
    ) {
        let melee = self.creatures[id.0].melee;
        let in_reach = match target {
            FightTarget::Creature(enemy) => self.is_in_range(id, melee.range, enemy),
            FightTarget::Heart(heart) => self.is_within_heart_attack_distance(id, heart),
        };
        if !in_reach {
            if let FightTarget::Creature(enemy) = target {
                self.creature_cast_attack_spell(kwd, id, def, enemy, time, rng);
            }
            return;
        }
        let Some(hit_time) = self.start_melee_windup(kwd, id, def, time, rng) else {
            return;
        };
        self.creatures[id.0].melee_hit = Some(match target {
            FightTarget::Creature(enemy) => MeleeHit::creature(enemy, hit_time),
            FightTarget::Heart(heart) => MeleeHit::heart(heart, hit_time),
        });
        self.release_melee_hit(kwd, id, time);
    }

    fn start_melee_windup(
        &mut self,
        kwd: &KwdFile,
        id: WorldCreatureId,
        def: &Creature,
        time: f64,
        rng: &mut JavaRandom,
    ) -> Option<f64> {
        let melee = self.creatures[id.0].melee;
        if !is_attack_recharged(&melee, time) {
            return None;
        }
        let random_swipe = def.animation(animation_type::MELEE_ATTACK).is_some_and(|melee| melee.flags & art_resource_flag::RANDOM_SWIPE != 0)
            && def.animation(animation_type::SWIPE).is_some();
        let swipe = random_swipe && self.fast_math.next_boolean();
        self.creatures[id.0].melee = MeleeAttack { started_at: Some(time), swipe, ..melee };
        self.change_state(kwd, id, def, AiState::MeleeAttack, time, rng);
        let ticks_per_sec = i32::from(self.logic_ticks_per_second());
        let hit_delay = f64::from((def.shot_delay * ticks_per_sec as f32) as i32) / f64::from(ticks_per_sec);
        Some(time + hit_delay)
    }

    pub(super) fn trap_attack_in_range(&self, id: WorldCreatureId, point: Point, range: f32) -> bool {
        let creature = &self.creatures[id.0];
        let position = [f32::from(point.0), f32::from(point.1)];
        range >= java_distance(creature.pose.position, position)
            || (creature.navigation().is_none() && position_tile(creature.pose.position) == Some(point))
    }

    pub(super) fn execute_trap_attack(
        &mut self,
        kwd: &KwdFile,
        id: WorldCreatureId,
        def: &Creature,
        trap: usize,
        time: f64,
        rng: &mut JavaRandom,
    ) {
        let Some(point) = self.trap_position_tile(trap) else {
            return;
        };
        if self.trap_attack_in_range(id, point, self.creatures[id.0].melee.range) {
            if let Some(hit_time) = self.start_melee_windup(kwd, id, def, time, rng) {
                self.creatures[id.0].melee_hit = Some(MeleeHit::trap(trap, hit_time));
                self.release_melee_hit(kwd, id, time);
            }
        } else {
            self.creature_cast_attack_spell_at_trap(kwd, id, def, trap, time, rng);
        }
    }

    /// `releaseMeleeHit`: удар достигает отошедшей цели, но не цели
    /// без Position (например, поднятой рукой за время замаха).
    fn release_melee_hit(&mut self, kwd: &KwdFile, id: WorldCreatureId, time: f64) {
        let Some(hit) = self.creatures[id.0].melee_hit else { return };
        if time < hit.hit_time {
            return;
        }
        self.creatures[id.0].melee_hit = None;
        let melee_damage = self.creatures[id.0].melee.damage;
        if let Some(heart) = hit.heart_target {
            // Сердце ещё на карте — иначе в Java удар не долетает (`Position`
            // цели). Урон объекта идёт как есть (`getMeleeDamageTaken` без
            // проверки `canBeHurtBy` и бонуса за спину), владелец атакующего
            // запоминается для `KeeperDefeatSystem.getKiller`.
            let Some((target_type_id, target_material)) = self.object(heart).map(|object| {
                (
                    i32::from(object.object_id),
                    kwd.objects
                        .as_ref()
                        .and_then(|defs| defs.get(&object.object_id))
                        .map(|definition| definition.material),
                )
            }) else {
                return;
            };
            if melee_damage > 0 {
                let attacker_id = self.creatures[id.0].owner_id;
                self.damage_object_by(heart, melee_damage, attacker_id);
            }
            let attacker = &self.creatures[id.0];
            let mut event = GameEvent::new(GameEventType::MeleeHit)
                .about_creature(id, attacker.creature_id, attacker.pose.position);
            event.target_kind = Some(super::ThingFlag::Object);
            event.target_id = target_type_id;
            event.target_material = target_material;
            self.emit_game_event(event);
            return;
        }
        if let Some(trap) = hit.trap_target {
            if self.trap_position_tile(trap).is_none() {
                return;
            }
            let target_type_id = self.traps[trap].trap_id;
            let damage = self.pit_attacker_melee_damage(kwd, id, melee_damage);
            if damage > 0 {
                self.damage_positioned_trap(trap, damage);
            }
            let attacker = &self.creatures[id.0];
            let mut event = GameEvent::new(GameEventType::MeleeHit)
                .about_creature(id, attacker.creature_id, attacker.pose.position);
            event.target_kind = Some(super::ThingFlag::Trap);
            event.target_id = i32::from(target_type_id);
            event.target_material = kwd.traps.as_ref()
                .and_then(|defs| defs.get(&target_type_id))
                .map(|definition| definition.material);
            self.emit_game_event(event);
            return;
        }
        let Some(target) = hit.target else { return };
        if !self.creatures[target.0].has_map_position() {
            return;
        }
        // `getCombatPitDamage`: сначала поправка атакующего-бойца Арены,
        // затем — получающего удар; каждая применяется в целых процентах
        // последовательно (как в Java `damage * pct / 100`), до бонуса за спину.
        let mut pit_damage = self.pit_attacker_melee_damage(kwd, id, melee_damage);
        if self.creatures[target.0].is_combat_pit_fighter() {
            let percentage = misc_percentage(
                kwd,
                MiscType::PitPercentageDamageTakenOfNormalCombat,
                DEFAULT_PIT_PERCENTAGE_DAMAGE_TAKEN,
            );
            pit_damage = pit_damage.wrapping_mul(percentage) / 100;
        }
        let damage = self.melee_damage_taken(kwd, id, target, pit_damage);
        // `dealMeleeDamage`: урон цели и `MELEE_HIT` об атакующем.
        if damage > 0 {
            if self.creatures[target.0].invulnerable.is_none() {
                self.creature_attackers.insert(target, self.creatures[id.0].side_id());
            }
            self.set_damage(target, damage);
        }
        let attacker = &self.creatures[id.0];
        let mut event = GameEvent::new(GameEventType::MeleeHit)
            .about_creature(id, attacker.creature_id, attacker.pose.position);
        // Java `emitAt` кладёт в `targetId` тип жертвы (`CreatureComponent.creatureId`),
        // а не номер экземпляра.
        let target_type_id = self.creature_type_id(target).unwrap_or(0);
        event.target_material = kwd
            .creatures
            .as_ref()
            .and_then(|defs| defs.get(&target_type_id))
            .map(|definition| definition.material);
        event.target_kind = Some(super::ThingFlag::Creature);
        event.target_id = i32::from(target_type_id);
        self.emit_game_event(event);
    }

    fn pit_attacker_melee_damage(&self, kwd: &KwdFile, id: WorldCreatureId, damage: i32) -> i32 {
        if !self.creatures[id.0].is_combat_pit_fighter() {
            return damage;
        }
        let percentage = misc_percentage(
            kwd,
            MiscType::CombatPitMeleeDamageModifierPercentage,
            DEFAULT_COMBAT_PIT_MELEE_DAMAGE_PERCENTAGE,
        );
        damage.wrapping_mul(percentage) / 100
    }

    /// `getMeleeDamageTaken`: неуязвимые по `canBeHurtBy` не ранятся, удар
    /// со спины добавляет урон.
    fn melee_damage_taken(&self, kwd: &KwdFile, id: WorldCreatureId, target: WorldCreatureId, damage: i32) -> i32 {
        let defs = kwd.creatures.as_ref();
        let ours = defs.and_then(|defs| defs.get(&self.creatures[id.0].creature_id));
        let theirs = defs.and_then(|defs| defs.get(&self.creatures[target.0].creature_id));
        if let (Some(ours), Some(theirs)) = (ours, theirs) {
            if !can_be_hurt_by(ours, theirs) {
                return 0;
            }
        }
        let target = &self.creatures[target.0];
        add_rear_attack_bonus(damage, self.creatures[id.0].pose.position, target.pose.position, target.pose.rotation)
    }

    /// `MELEE_ATTACK.update`: замах длится, пока не кончится анимация и не
    /// достигнет цели удар.
    pub(super) fn melee_attack_update(
        &mut self,
        kwd: &KwdFile,
        id: WorldCreatureId,
        def: &Creature,
        time: f64,
        rng: &mut JavaRandom,
    ) {
        self.release_melee_hit(kwd, id, time);
        let creature = &self.creatures[id.0];
        let target_time = swing_seconds(def, creature.melee.swipe, i32::from(self.logic_ticks_per_second()));
        if target_time < time - creature.state_started_at && creature.melee_hit.is_none() {
            self.change_state(kwd, id, def, AiState::Fight, time, rng);
        }
    }

    /// `FLEE.update`: по истечении времени состояния существо пересматривает
    /// бой и бегство.
    pub(super) fn flee_update(&mut self, kwd: &KwdFile, id: WorldCreatureId, def: &Creature, time: f64, rng: &mut JavaRandom) {
        let delay = misc_value(kwd, MiscType::ImpIdleDelayBeforeReevaluationSeconds);
        if delay < time - self.creatures[id.0].state_started_at && !self.should_flee_or_attack(kwd, id, def, time, rng) {
            self.change_state(kwd, id, def, AiState::Idle, time, rng);
        }
    }

    /// `BACK_OFF.update`: время вышло или отступать некуда — бегство,
    /// страх прошёл или цели нет — снова бой.
    pub(super) fn back_off_update(&mut self, kwd: &KwdFile, id: WorldCreatureId, def: &Creature, time: f64, rng: &mut JavaRandom) {
        if self.is_back_off_over(id, time) {
            self.change_state(kwd, id, def, AiState::Flee, time, rng);
        } else if !self.is_scared(kwd, id) || self.get_attack_target(kwd, id, def).is_none() {
            self.change_state(kwd, id, def, AiState::Fight, time, rng);
        } else if !self.back_off_step(kwd, id) {
            self.change_state(kwd, id, def, AiState::Flee, time, rng);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::world::research_work::AiState;
    use crate::world::RoomInstance;
    use ok_assets::kwd::catalog2::Door as DoorDef;
    use ok_assets::kwd::creatures::{Creature, CreatureAttributes};
    use ok_assets::kwd::terrain::terrain_flag;
    use ok_assets::kwd::things::{
        thing_creature_flag, CreatureThing, DoorThing, KeeperCreature, Thing,
    };
    use ok_assets::kwd::{BridgeTerrainType, GameMap, KwdFile, LevelInfo, Tile};

    const WIDTH: u16 = 14;
    const HEIGHT: u16 = 8;

    /// Карта 14×8 из пола; `starts` — (владелец, x, z). Все существа одного
    /// вида, поэтому стороны различаются только владельцем.
    fn fixture(starts: &[(u8, u16, u16)]) -> (KwdFile, World) {
        fixture_with_door(starts, None)
    }

    /// Как [`fixture`], но с построенной дверью на тайле `door`.
    fn fixture_with_door(
        starts: &[(u8, u16, u16)],
        door: Option<(u16, u16)>,
    ) -> (KwdFile, World) {
        let mut things: Vec<Thing> = starts
            .iter()
            .map(|&(owner, x, z)| {
                Thing::KeeperCreature(KeeperCreature {
                    player_id: owner,
                    base: CreatureThing {
                        creature_id: 1,
                        pos_x: i32::from(x),
                        pos_y: i32::from(z),
                        level: 1,
                        initial_health: 100,
                        flags: thing_creature_flag::WILL_FIGHT,
                        ..CreatureThing::default()
                    },
                    ..KeeperCreature::default()
                })
            })
            .collect();
        if let Some((x, y)) = door {
            things.push(Thing::Door(DoorThing {
                pos_x: i32::from(x),
                pos_y: i32::from(y),
                door_id: 1,
                player_id: 3,
                flag: 0,
                ..DoorThing::default()
            }));
        }
        let kwd = KwdFile {
            level: Some(LevelInfo { ticks_per_sec: 30, ..LevelInfo::default() }),
            map: Some(GameMap {
                width: u32::from(WIDTH),
                height: u32::from(HEIGHT),
                tiles: (0..HEIGHT)
                    .flat_map(|_| {
                        (0..WIDTH).map(|_| Tile {
                            terrain_id: 1,
                            player_id: 3,
                            bridge: BridgeTerrainType::None,
                            unknown: 0,
                        })
                    })
                    .collect(),
            }),
            terrain_tiles: Some(
                [(
                    1,
                    ok_assets::kwd::terrain::Terrain {
                        terrain_id: 1,
                        flags: terrain_flag::OWNABLE,
                        ..ok_assets::kwd::terrain::Terrain::default()
                    },
                )]
                .into(),
            ),
            // Баррикада (`IS_BARRICADE`): не требует стен, чтобы дверь стояла.
            doors: door.map(|_| {
                [(
                    1,
                    DoorDef {
                        door_id: 1,
                        health: 100,
                        flags: 0x0040,
                        ..DoorDef::default()
                    },
                )]
                .into()
            }),
            creatures: Some(
                [(
                    1,
                    Creature {
                        creature_id: 1,
                        attributes: CreatureAttributes {
                            width: 0.75,
                            height: 0.75,
                            hp: 100,
                            speed: 2.0,
                            run_speed: 3.0,
                            distance_can_see: 10.0,
                            distance_can_hear: 10.0,
                            ..CreatureAttributes::default()
                        },
                        ..Creature::default()
                    },
                )]
                .into(),
            ),
            things: Some(things),
            ..KwdFile::default()
        };
        let world = World::new(&kwd, &[3, 4]).expect("world");
        (kwd, world)
    }

    /// Живая комната на тайле: `isNearOwnHeart` требует неразрушенную комнату
    /// в точке Сердца.
    fn add_room(world: &mut World, point: (u16, u16), owner_id: u8) {
        let index = world.rooms.len() as u32;
        world.rooms.push(RoomInstance {
            room_id: 5,
            terrain_id: 1,
            has_thing: false,
            direction: None,
            initial_health: 100,
            coordinates: vec![point],
            owner_id,
            health: 100,
            max_health: 100,
            destroyed: false,
            wall_sections: Vec::new(),
        });
        world.tile_mut(point.0, point.1).unwrap().room_id = Some(index);
    }

    fn set_heart(world: &mut World, owner_id: u8, point: (i32, i32)) {
        world
            .research
            .keeper_mut(owner_id)
            .expect("keeper")
            .set_dungeon_heart_location(Some(point));
    }

    /// Сердце Подземелья как объект карты (`OBJECT_HEART_ID`) в точке `tile`.
    fn add_heart_object(world: &mut World, owner_id: u8, tile: (u16, u16), health: i32) -> WorldObjectId {
        let id = WorldObjectId(world.objects.len());
        world.objects.push(Some(crate::world::WorldObject {
            object_id: crate::world::OBJECT_HEART_ID,
            owner_id,
            position: [f32::from(tile.0), crate::world::FLOOR_HEIGHT, f32::from(tile.1)],
            rotation: 0.0,
            additional_mesh: None,
            library_item: None,
            loose_gold: None,
            loose_gold_max: None,
            health: Some(crate::movement::Health { current: health, maximum: health }),
            damage: 0,
            regeneration: 0,
            regeneration_time: None,
            decay: None,
        }));
        // Индекс ощущаемого перестраивается в начале такта.
        world.begin_gold_lookup_tick();
        id
    }

    /// Существо fixture становится бойцом с ударом как в `DungeonHeartAttackTest`:
    /// урон 10, дальность 0.5.
    fn make_fighter(kwd: &mut KwdFile, world: &mut World, id: WorldCreatureId) {
        world.creatures[id.0].fighter = true;
        world.creatures[id.0].melee.damage = 10;
        world.creatures[id.0].melee.range = 0.5;
        let def = kwd.creatures.as_mut().and_then(|defs| defs.get_mut(&1)).expect("creature def");
        def.fight_style = 1;
    }

    #[test]
    fn melee_windup_misses_target_picked_up_before_impact() {
        let (kwd, mut world) = fixture(&[(3, 2, 2)]);
        let attacker = WorldCreatureId(0);
        let target = world.push_test_creature([3.0, 2.0], 4, false, true);
        world.creatures[attacker.0].melee.damage = 5;
        world.creatures[attacker.0].melee_hit = Some(MeleeHit::creature(target, 1.0));
        assert_eq!(world.take_hand_creature_by_id(4, target), Some(target));
        world.take_game_events();

        world.release_melee_hit(&kwd, attacker, 1.0);

        assert!(world.creatures[attacker.0].melee_hit.is_none());
        assert_eq!(world.creatures[target.0].damage(), None);
        assert!(world.take_game_events().is_empty());
    }

    /// U34: `releaseMeleeHit`/`dealMeleeDamage` публикует `MELEE_HIT`:
    /// субъект — атакующий, цель — пострадавший.
    #[test]
    fn releasing_melee_hit_emits_event() {
        use crate::world::{GameEventEntity, ThingFlag};

        let (kwd, mut world) = fixture(&[(3, 2, 2), (4, 3, 2)]);
        let attacker = WorldCreatureId(0);
        let target = WorldCreatureId(1);
        // java: targetId — тип жертвы, а не номер экземпляра.
        world.creatures[target.0].creature_id = 4;
        world.creatures[attacker.0].melee.damage = 5;
        world.creatures[attacker.0].melee_hit = Some(MeleeHit::creature(target, 0.0));
        world.take_game_events();

        world.release_melee_hit(&kwd, attacker, 1.0);

        let events = world.take_game_events();
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].event_type, GameEventType::MeleeHit);
        assert_eq!(
            events[0].entity,
            Some(GameEventEntity::Creature(attacker))
        );
        assert_eq!(events[0].subject_id, 1);
        assert_eq!(events[0].target_kind, Some(ThingFlag::Creature));
        assert_eq!(events[0].target_id, 4);
        assert_ne!(events[0].target_id, target.0 as i32);
        assert_eq!(events[0].tile, Some((2, 2)));
    }

    /// C4: удалённый (`removed`) труп не занимает слот ближнего боя.
    #[test]
    fn removed_corpse_does_not_occupy_melee_slot() {
        let mut starts = vec![(3u8, 2u16, 2u16)];
        for i in 0..8u16 {
            starts.push((4, 3 + i, 3));
        }
        starts.push((3, 1, 1));
        let (kwd, mut world) = fixture(&starts);
        for creature in &mut world.creatures[1..=8] {
            creature.attack_target = Some(WorldCreatureId(0));
        }

        assert!(!world.has_room_for_attacker(&kwd, WorldCreatureId(9), WorldCreatureId(0)));
        world.creatures[1].removed = true;
        assert!(world.has_room_for_attacker(&kwd, WorldCreatureId(9), WorldCreatureId(0)));
    }

    /// C4: удалённый враг не создаёт угрозы в `fightThreat`.
    #[test]
    fn removed_enemy_adds_no_fight_threat() {
        let (kwd, mut world) = fixture(&[(3, 2, 2), (4, 3, 2), (4, 4, 2)]);
        let us = WorldCreatureId(0);
        for (index, threat) in [(1usize, 10i32), (2, 20)] {
            let enemy = &mut world.creatures[index];
            enemy.attack_target = Some(us);
            enemy.threat = threat;
        }
        assert_eq!(world.fight_threat(&kwd, us), 30);

        world.creatures[1].removed = true;
        assert_eq!(world.fight_threat(&kwd, us), 20);
    }

    /// C12: существо в руке (`InHand`) недееспособно — не угроза и не
    /// союзник в бою; C4: удалённое тоже недееспособно.
    #[test]
    fn hand_carried_and_removed_are_incapacitated() {
        let (kwd, mut world) = fixture(&[(3, 2, 2), (3, 3, 2), (4, 4, 2)]);
        let us = WorldCreatureId(0);
        let ally = WorldCreatureId(1);
        let sensed = [Sensed::Creature(ally.0)];
        world.creatures[ally.0].fighter = true;

        assert!(!world.is_entity_incapacitated(&kwd, Sensed::Creature(ally.0)));
        assert_eq!(world.fellow_fighters(&kwd, us, &sensed), 1);

        world.creatures[ally.0].hand_carried = true;
        assert!(world.is_entity_incapacitated(&kwd, Sensed::Creature(ally.0)));
        assert!(!world.is_threat(&kwd, Sensed::Creature(ally.0)));
        assert_eq!(world.fellow_fighters(&kwd, us, &sensed), 0);

        world.creatures[ally.0].hand_carried = false;
        world.creatures[ally.0].removed = true;
        assert!(world.is_entity_incapacitated(&kwd, Sensed::Creature(ally.0)));
        assert_eq!(world.fellow_fighters(&kwd, us, &sensed), 0);
    }

    /// C4: удалённое существо не попадает в перечень замеченных целей.
    #[test]
    fn removed_creature_is_not_in_notice_range() {
        let (_kwd, mut world) = fixture(&[(3, 2, 2), (4, 3, 2)]);
        let us = WorldCreatureId(0);
        let other = WorldCreatureId(1);

        assert!(world.creatures_in_notice_range(us).contains(&other));
        world.creatures[other.0].removed = true;
        assert!(!world.creatures_in_notice_range(us).contains(&other));
    }

    /// C9: не-боец в 10 тайлах от своего живого Сердца при угрозе выше
    /// страха не бежит (радиус 13²), а после разрушения комнаты — бежит.
    #[test]
    fn non_fighter_stands_ground_near_own_heart() {
        let (kwd, mut world) = fixture(&[(3, 12, 2), (4, 12, 4)]);
        let us = WorldCreatureId(0);
        let enemy = WorldCreatureId(1);
        let def = kwd.creatures.as_ref().and_then(|defs| defs.get(&1)).unwrap();
        world.creatures[enemy.0].threat = 100;
        world.creatures[enemy.0].attack_target = Some(us);
        set_heart(&mut world, 3, (2, 2));
        add_room(&mut world, (2, 2), 3);
        let mut rng = JavaRandom::new(0);

        // 10 тайлов по Чебышёву: 10² < 13², Сердце живо.
        assert!(!world.should_flee_or_attack(&kwd, us, def, 1.0, &mut rng));
        assert_ne!(world.creatures[us.0].ai_state, Some(AiState::Flee));

        // Разрушенная комната Сердца — не укрытие.
        let room = world.tile(2, 2).unwrap().room_id.unwrap();
        world.rooms[room as usize].destroyed = true;
        assert!(world.should_flee_or_attack(&kwd, us, def, 2.0, &mut rng));
        assert_eq!(world.creatures[us.0].ai_state, Some(AiState::Flee));
    }

    /// C10: `fightThreat` умножается на `min(chebyshev_to_heart, 10)/10`.
    #[test]
    fn fight_threat_is_lighter_near_own_heart() {
        let (kwd, mut world) = fixture(&[(3, 2, 2), (4, 3, 2)]);
        let us = WorldCreatureId(0);
        world.creatures[1].threat = 30;
        world.creatures[1].attack_target = Some(us);

        set_heart(&mut world, 3, (13, 7));
        assert_eq!(world.fight_threat(&kwd, us), 30);

        // На тайле Сердца угроза умножается на 0.
        set_heart(&mut world, 3, (2, 2));
        assert_eq!(world.fight_threat(&kwd, us), 0);
    }

    /// C11: без угрозы бегство целится в `heart.x-2, heart.y-2`.
    #[test]
    fn flee_without_threat_heads_to_heart_offset() {
        let (kwd, mut world) = fixture(&[(3, 7, 4)]);
        set_heart(&mut world, 3, (5, 4));
        let mut rng = JavaRandom::new(0);

        world.flee(&kwd, WorldCreatureId(0), 1.0, &mut rng);

        let navigation = world.creatures[0].navigation().expect("path to heart");
        assert_eq!(navigation.target, (3, 2));
    }

    /// C19: удар по двери переводит в `MELEE_ATTACK`, а после замаха —
    /// в `FIGHT`, как у удара по существу.
    #[test]
    fn attack_door_enters_melee_attack_and_resets_to_fight() {
        let (kwd, mut world) = fixture_with_door(&[(3, 2, 2)], Some((5, 5)));
        let id = WorldCreatureId(0);
        let door = world.doors_at((5, 5)).next().expect("door").0;
        let def = kwd.creatures.as_ref().and_then(|defs| defs.get(&1)).unwrap();

        world.attack_door_now(id, door, 1.0);
        assert_eq!(world.creatures[id.0].ai_state, Some(AiState::MeleeAttack));

        let mut rng = JavaRandom::new(0);
        world.melee_attack_update(&kwd, id, def, 100.0, &mut rng);
        assert_eq!(world.creatures[id.0].ai_state, Some(AiState::Fight));
    }

    /// C16: `Turncoat` переключает сторону существа в `is_enemy`/`is_ally`;
    /// по истечении срока и при нокауте возвращается своя сторона.
    #[test]
    fn turncoat_switches_side_and_expires() {
        let (_kwd, mut world) = fixture(&[(3, 2, 2), (4, 3, 2)]);
        let us = WorldCreatureId(0);
        let other = WorldCreatureId(1);
        let sensed = Sensed::Creature(other.0);

        assert_eq!(world.creature_side_id(us), 3);
        assert!(world.is_enemy(us, sensed));
        assert!(!world.is_ally(us, sensed));

        // Сторона существа — игрок 4, теперь он союзник существу 4.
        assert!(world.turncoat_creature(us, 4, 10.0));
        assert_eq!(world.creature_side_id(us), 4);
        assert!(!world.is_enemy(us, sensed));
        assert!(world.is_ally(us, sensed));
        // Существо 4 тоже считает нас своим.
        assert!(!world.is_enemy(other, Sensed::Creature(us.0)));
        assert!(world.is_ally(other, Sensed::Creature(us.0)));

        // Через 10 секунд заклинание кончается (время такта растёт до систем).
        world.advance_logic_time(10.0);
        world.tick_turncoat();
        assert!(world.creature(us).unwrap().turncoat().is_none());
        assert!(world.is_enemy(us, sensed));
    }

    /// C16: потеря сознания снимает `Turncoat` (как `TurncoatSystem`).
    #[test]
    fn turncoat_removed_on_unconscious() {
        let (_, mut world) = fixture(&[(3, 2, 2), (4, 3, 2)]);
        let us = WorldCreatureId(0);
        assert!(world.turncoat_creature(us, 4, 100.0));

        world.creatures[us.0].condition = crate::world::CreatureCondition::Unconscious;
        world.tick_turncoat();

        assert!(world.creature(us).unwrap().turncoat().is_none());
        assert_eq!(world.creature_side_id(us), 3);
    }

    /// C21: `shouldFleeOrAttack` пускает в бой и из состояния `FIGHT`, даже
    /// когда знамени Призыва к оружию рядом нет.
    #[test]
    fn fight_state_allows_attack_without_call_to_arms() {
        let (mut kwd, mut world) = fixture(&[(3, 2, 2), (4, 3, 2)]);
        // `CallToArmsFightDistanceTiles` в тестовых переменных нет — 0,
        // поэтому далёкое знамя гарантированно «не рядом».
        let us = WorldCreatureId(0);
        let enemy = WorldCreatureId(1);
        world.creatures[us.0].fighter = true;
        world.creatures[us.0].attack_target = Some(enemy);
        world.banners.push(Some(crate::world::WorldBanner {
            owner_id: 3,
            position: (12, 7),
            wave_time: 0.0,
            upkeep_time: 0.0,
            call_time: 0.0,
            calls: 0,
            remove_time: -1.0,
            mana_generation: 0,
        }));
        let def = kwd.creatures.as_mut().and_then(|defs| defs.get_mut(&1)).unwrap();
        def.fight_style = 1;
        let def = kwd.creatures.as_ref().and_then(|defs| defs.get(&1)).unwrap();
        let mut rng = JavaRandom::new(0);

        assert!(!world.is_near_call_to_arms(&kwd, us));
        // Не в `FIGHT` и не у знамени — боя нет.
        assert!(!world.should_flee_or_attack(&kwd, us, def, 1.0, &mut rng));

        world.creatures[us.0].ai_state = Some(AiState::Fight);
        assert!(world.should_flee_or_attack(&kwd, us, def, 1.0, &mut rng));
    }

    /// C18: IDLE-существо хранителя бьёт соседнюю вражескую дверь через
    /// существующий `attackDoor`.
    #[test]
    fn idle_attacks_adjacent_enemy_door() {
        let (mut kwd, mut world) = fixture_with_door(&[(3, 2, 2)], Some((3, 2)));
        let id = WorldCreatureId(0);
        let door = world.doors_at((3, 2)).next().expect("door").0;
        // Дверь врага: владелец и тайл принадлежат игроку 4.
        world.door_mut(door).unwrap().owner_id = 4;
        world.tile_mut(3, 2).unwrap().set_owner_id(4);
        let def = kwd.creatures.as_mut().and_then(|defs| defs.get_mut(&1)).unwrap();
        def.fight_style = 1;
        let def = kwd.creatures.as_ref().and_then(|defs| defs.get(&1)).unwrap();

        assert!(world.attack_adjacent_door(&kwd, id, def, 1.0));
        assert_eq!(world.creatures[id.0].attack_door, Some(door));
        assert_eq!(world.creatures[id.0].ai_state, Some(AiState::MeleeAttack));
    }

    /// C18: своя дверь и отсутствие двери рядом не запускают удар; герой
    /// двери не ломает (`attacksAdjacentWhenIdle`).
    #[test]
    fn idle_ignores_own_door_and_heroes() {
        let (mut kwd, mut world) = fixture_with_door(&[(3, 2, 2)], Some((3, 2)));
        let id = WorldCreatureId(0);
        let def = kwd.creatures.as_mut().and_then(|defs| defs.get_mut(&1)).unwrap();
        def.fight_style = 1;
        let def = kwd.creatures.as_ref().and_then(|defs| defs.get(&1)).unwrap();
        // Своя дверь на соседнем тайле.
        assert!(!world.attack_adjacent_door(&kwd, id, def, 1.0));

        // Герой (`GOOD_PLAYER_ID` = 1, не выше нейтрального) двери не ищет.
        world.creatures[id.0].owner_id = 1;
        assert!(!world.attack_adjacent_door(&kwd, id, def, 1.0));

        // Двери нет вовсе.
        let (_kwd, mut empty) = fixture(&[(3, 2, 2)]);
        let empty_id = WorldCreatureId(0);
        let empty_def = _kwd.creatures.as_ref().and_then(|defs| defs.get(&1)).unwrap();
        assert!(!empty.attack_adjacent_door(&_kwd, empty_id, empty_def, 1.0));
        assert_eq!(empty.creatures[empty_id.0].ai_state, None);
    }

    /// Ловушка, которая только что выстрелила: `TrapSystem.fire` кладёт
    /// `Threat(threat)` и `threatEndTime`.
    fn add_threat_trap(world: &mut World, owner: u8, point: (u16, u16), threat: i32, end_time: f64) {
        world.traps.push(crate::world::WorldTrap {
            trap_id: 1,
            owner_id: owner,
            armed: true,
            mana_generation: 0,
            point: Some(point),
            blueprint: false,
            hidden: false,
            health: 100,
            max_health: 100,
            health_gain: 0,
            health_gain_time: None,
            built_at: 0.0,
            recharged_time: 0.0,
            charge_start_time: None,
            threat,
            threat_end_time: end_time,
            removed: false,
        });
    }

    /// Ловушка врага после выстрела ощущается как угроза, и существо бежит
    /// от её тайла через обычный путь `findThreatLocation`/`flee`.
    #[test]
    fn trap_threat_is_sensed_and_makes_creature_flee() {
        let (kwd, mut world) = fixture(&[(3, 2, 2)]);
        add_threat_trap(&mut world, 4, (3, 2), 100, 5.0);
        let us = WorldCreatureId(0);
        let def = kwd.creatures.as_ref().and_then(|defs| defs.get(&1)).unwrap();
        let mut rng = JavaRandom::new(0);

        assert!(world.sensed_entities(&kwd, us).contains(&Sensed::Trap(0)));
        assert!(world.should_flee_or_attack(&kwd, us, def, 1.0, &mut rng));
        assert_eq!(world.creatures[us.0].ai_state, Some(AiState::Flee));
        assert_eq!(world.find_threat_location(&kwd, us), Some((3, 2)));
    }

    /// `TrapSystem.processTrap`: по `threatEndTime` `Threat` снимается, и
    /// ловушка перестаёт пугать.
    #[test]
    fn trap_threat_expires_with_end_time() {
        let (kwd, mut world) = fixture(&[(3, 2, 2)]);
        add_threat_trap(&mut world, 4, (3, 2), 100, 1.0);
        let us = WorldCreatureId(0);
        let def = kwd.creatures.as_ref().and_then(|defs| defs.get(&1)).unwrap();
        let mut rng = JavaRandom::new(0);

        assert!(world.should_flee_or_attack(&kwd, us, def, 0.9, &mut rng));
        world.tick_traps(&kwd, 1.0);
        assert_eq!(world.traps()[0].threat, 0);
        assert!(!world.should_flee_or_attack(&kwd, us, def, 1.0, &mut rng));
    }

    /// `DungeonHeartTarget.isInReach`: Столбы в пределах дальности 0.5 + 0.5.
    #[test]
    fn heart_reach_matches_pillars() {
        let heart_tile = (10, 10);
        assert!(heart_is_in_reach([10.0, 7.9], heart_tile, 0.5));
        assert!(heart_is_in_reach([8.4, 10.8], heart_tile, 0.5));
        assert!(heart_is_in_reach([11.9, 11.0], heart_tile, 0.5));
        assert!(!heart_is_in_reach([10.0, 7.7], heart_tile, 0.5));
        assert!(!heart_is_in_reach([9.0, 8.0], heart_tile, 0.5));
        assert!(!heart_is_in_reach([10.0, 12.0], heart_tile, 0.5));
    }

    /// Нет врагов-существ: боец входит в `FIGHT` с Сердцем, бьёт его за
    /// здоровьем по тикам, а уничтожение Сердца побеждает его хранителя
    /// с убийцей — атакующим (`damage_object_by` + `tick_health`).
    #[test]
    fn fighter_attacks_enemy_heart_and_destroys_it() {
        use crate::world::ThingFlag;

        let (mut kwd, mut world) = fixture(&[(3, 7, 2)]);
        let id = WorldCreatureId(0);
        make_fighter(&mut kwd, &mut world, id);
        let heart = add_heart_object(&mut world, 4, (7, 4), 15);
        let def = kwd.creatures.as_ref().and_then(|defs| defs.get(&1)).unwrap();
        let mut rng = JavaRandom::new(0);

        assert!(world.should_flee_or_attack(&kwd, id, def, 1.0, &mut rng));
        assert_eq!(world.creatures[id.0].ai_state, Some(AiState::Fight));
        assert_eq!(world.creatures[id.0].heart_attack_target, Some(heart));
        assert_eq!(world.creatures[id.0].attack_target, None);
        world.take_game_events();

        // Тайл (7, 2) — кольцо Сердца: Столб (7, 2.8) в пределах 0.5 + 0.5.
        world.fight_update(&kwd, id, def, 1.0, &mut rng);
        let events = world.take_game_events();
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].event_type, GameEventType::MeleeHit);
        assert_eq!(events[0].target_kind, Some(ThingFlag::Object));
        assert_eq!(events[0].target_id, i32::from(crate::world::OBJECT_HEART_ID));
        assert_eq!(world.creatures[id.0].melee_hit, None);
        world.tick_health(&kwd, 1.0, 0.0);
        assert_eq!(world.object(heart).expect("heart").health.expect("health").current, 5);
        assert!(!world.player_is_destroyed(4));

        // После замаха — снова `FIGHT`, второй удар добивает Сердце.
        world.melee_attack_update(&kwd, id, def, 2.0, &mut rng);
        assert_eq!(world.creatures[id.0].ai_state, Some(AiState::Fight));
        world.fight_update(&kwd, id, def, 3.0, &mut rng);
        world.tick_health(&kwd, 3.0, 0.0);

        assert!(world.object(heart).is_none());
        assert!(world.player_is_destroyed(4));
        assert_eq!(world.keeper(4).expect("keeper").killer_id(), 3);
        // Следующий выбор цели мёртвое Сердце уже не держит.
        assert_eq!(world.get_attack_target(&kwd, id, def), None);
        assert_eq!(world.creatures[id.0].heart_attack_target, None);
    }

    /// Своё и союзное Сердце целью не становится (`isHeartToAttack`).
    #[test]
    fn own_and_allied_hearts_are_never_targets() {
        let (mut kwd, mut world) = fixture(&[(3, 7, 2)]);
        let id = WorldCreatureId(0);
        make_fighter(&mut kwd, &mut world, id);
        let heart = add_heart_object(&mut world, 3, (7, 4), 100);
        let def = kwd.creatures.as_ref().and_then(|defs| defs.get(&1)).unwrap();
        let mut rng = JavaRandom::new(0);

        assert!(!world.should_flee_or_attack(&kwd, id, def, 1.0, &mut rng));
        assert_ne!(world.creatures[id.0].ai_state, Some(AiState::Fight));
        assert_eq!(world.creatures[id.0].heart_attack_target, None);
        assert_eq!(world.creatures[id.0].attack_target, None);
        assert_eq!(world.get_attack_target(&kwd, id, def), None);
        assert_eq!(world.object(heart).expect("heart").health.expect("health").current, 100);

        let (mut kwd, mut world) = fixture(&[(3, 7, 2)]);
        make_fighter(&mut kwd, &mut world, id);
        let heart = add_heart_object(&mut world, 4, (7, 4), 100);
        world
            .research
            .keeper_mut(3)
            .expect("keeper")
            .create_alliance(4);
        let def = kwd.creatures.as_ref().and_then(|defs| defs.get(&1)).unwrap();

        assert!(!world.should_flee_or_attack(&kwd, id, def, 1.0, &mut rng));
        assert_eq!(world.creatures[id.0].heart_attack_target, None);
        assert_eq!(world.get_attack_target(&kwd, id, def), None);
        assert_eq!(world.object(heart).expect("heart").health.expect("health").current, 100);
    }

    /// Не-боец (`NON_FIGHTER`) Сердце не атакует (`isHeartToAttack`).
    #[test]
    fn non_fighter_does_not_target_heart() {
        let (_kwd, mut world) = fixture(&[(3, 7, 2)]);
        let id = WorldCreatureId(0);
        let heart = add_heart_object(&mut world, 4, (7, 4), 100);
        let def = _kwd.creatures.as_ref().and_then(|defs| defs.get(&1)).unwrap();

        assert_eq!(world.get_attack_target(&_kwd, id, def), None);
        assert_eq!(world.creatures[id.0].heart_attack_target, None);
        assert!(world.object(heart).is_some());
    }

    /// `getTargetWhileAttackingHeart`: боец прерывает атаку всегда,
    /// рабочий — только ближе Сердца; дальний рабочий Сердце не уводит.
    #[test]
    fn attacking_heart_retargets_to_closer_or_fighter_enemy() {
        let (mut kwd, mut world) = fixture(&[(3, 7, 2), (4, 7, 6)]);
        let id = WorldCreatureId(0);
        let enemy = WorldCreatureId(1);
        make_fighter(&mut kwd, &mut world, id);
        let heart = add_heart_object(&mut world, 4, (7, 4), 100);
        let def = kwd.creatures.as_ref().and_then(|defs| defs.get(&1)).unwrap();

        // Рабочий в 4 тайлах при Сердце в 2: остаёмся на Сердце.
        world.creatures[enemy.0].worker = true;
        world.creatures[id.0].heart_attack_target = Some(heart);
        assert_eq!(world.get_attack_target(&kwd, id, def), Some(FightTarget::Heart(heart)));
        assert_eq!(world.creatures[id.0].attack_target, None);

        // Рабочий в 1 тайле — ближе Сердца: переключаемся на него.
        world.creatures[enemy.0].pose.position = [8.0, 2.0];
        assert_eq!(world.get_attack_target(&kwd, id, def), Some(FightTarget::Creature(enemy)));
        assert_eq!(world.creatures[id.0].attack_target, Some(enemy));
        assert_eq!(world.creatures[id.0].heart_attack_target, None);

        // Боец в 4 тайлах прерывает атаку Сердца независимо от расстояния.
        world.creatures[enemy.0].worker = false;
        world.creatures[enemy.0].pose.position = [7.0, 6.0];
        world.creatures[id.0].attack_target = None;
        world.creatures[id.0].heart_attack_target = Some(heart);
        assert_eq!(world.get_attack_target(&kwd, id, def), Some(FightTarget::Creature(enemy)));
        assert_eq!(world.creatures[id.0].heart_attack_target, None);
    }

    /// Вне досягаемости Столба `FIGHT` ведёт существо на ближайший тайл
    /// кольца Сердца, откуда Столб в пределах дальности (`navigateToHeart`).
    #[test]
    fn fighter_walks_to_nearest_heart_attack_tile() {
        let (mut kwd, mut world) = fixture(&[(3, 8, 7)]);
        let id = WorldCreatureId(0);
        make_fighter(&mut kwd, &mut world, id);
        let heart = add_heart_object(&mut world, 4, (7, 3), 100);
        world.creatures[id.0].ai_state = Some(AiState::Fight);
        let def = kwd.creatures.as_ref().and_then(|defs| defs.get(&1)).unwrap();
        let mut rng = JavaRandom::new(0);

        world.fight_update(&kwd, id, def, 1.0, &mut rng);

        assert_eq!(world.creatures[id.0].heart_attack_target, Some(heart));
        assert_eq!(world.creatures[id.0].melee_hit, None);
        let navigation = world.creatures[id.0].navigation().expect("route to heart");
        assert_eq!(navigation.target, (8, 4));
        assert_eq!(navigation.face, Some((7, 3)));
    }

    /// Боец Арены не бежит и не отходит (`isCombatPitFighter` в
    /// `shouldFleeOrAttack`/`isScared`), хотя без флага угроза выше страха
    /// гонит его в `FLEE` и даёт страх после трёх проверок.
    #[test]
    fn pit_fighter_never_flees_or_backs_off() {
        let (kwd, mut world) = fixture(&[(3, 2, 2), (4, 3, 2)]);
        let us = WorldCreatureId(0);
        let enemy = WorldCreatureId(1);
        let def = kwd.creatures.as_ref().and_then(|defs| defs.get(&1)).unwrap();
        world.creatures[us.0].fighter = true;
        world.creatures[us.0].fear = 1;
        world.creatures[enemy.0].threat = 100;
        world.creatures[enemy.0].attack_target = Some(us);
        let mut rng = JavaRandom::new(0);

        assert!(world.should_flee_or_attack(&kwd, us, def, 1.0, &mut rng));
        assert_eq!(world.creatures[us.0].ai_state, Some(AiState::Flee));
        for _ in 0..3 {
            world.is_scared(&kwd, us);
        }
        assert!(world.is_scared(&kwd, us));

        world.creatures[us.0].ai_state = None;
        world.creatures[us.0].back_off = None;
        world.creatures[us.0].combat_pit_room = Some(0);
        assert!(!world.should_flee_or_attack(&kwd, us, def, 2.0, &mut rng));
        assert_ne!(world.creatures[us.0].ai_state, Some(AiState::Flee));
        for _ in 0..3 {
            assert!(!world.is_scared(&kwd, us));
        }
        assert_eq!(world.creatures[us.0].back_off.map(|b| b.over_threat_checks), Some(0));
    }

    /// `getCombatPitDamage`: без переменных уровня получающий берёт 20 %
    /// урона, атакующий-modified — 100 %; заданные проценты применяются
    /// последовательно. Цель повёрнута к атакующему: бонуса за спину нет.
    #[test]
    fn pit_damage_uses_default_and_level_percentages() {
        use ok_assets::kwd::variables::MiscVariable;

        // Только получающий в Арене: 100 * 20 / 100 = 20 (значение по умолчанию).
        let (kwd, mut world) = fixture(&[(3, 2, 2), (4, 3, 2)]);
        let attacker = WorldCreatureId(0);
        let target = WorldCreatureId(1);
        world.creatures[target.0].combat_pit_room = Some(0);
        world.creatures[target.0].pose.rotation = -std::f32::consts::FRAC_PI_2;
        world.creatures[attacker.0].melee.damage = 100;
        world.creatures[attacker.0].melee_hit = Some(MeleeHit::creature(target, 0.0));
        world.release_melee_hit(&kwd, attacker, 1.0);
        assert_eq!(world.creatures[target.0].damage, Some(20));

        // Оба в Арене с заданными процентами: 100 * 50 / 100 * 20 / 100 = 10.
        let (mut kwd, mut world) = fixture(&[(3, 2, 2), (4, 3, 2)]);
        for kind in [
            MiscType::CombatPitMeleeDamageModifierPercentage,
            MiscType::PitPercentageDamageTakenOfNormalCombat,
        ] {
            let value = if kind == MiscType::CombatPitMeleeDamageModifierPercentage { 50.0 } else { 20.0 };
            kwd.vars.variables.insert(
                kind.value(),
                MiscVariable { variable_id: kind.value(), value, ..MiscVariable::default() },
            );
        }
        world.creatures[attacker.0].combat_pit_room = Some(0);
        world.creatures[target.0].combat_pit_room = Some(0);
        world.creatures[target.0].pose.rotation = -std::f32::consts::FRAC_PI_2;
        world.creatures[attacker.0].melee.damage = 100;
        world.creatures[attacker.0].melee_hit = Some(MeleeHit::creature(target, 0.0));
        world.release_melee_hit(&kwd, attacker, 1.0);
        assert_eq!(world.creatures[target.0].damage, Some(10));

        // Никто в Арене: полный урон.
        let (kwd, mut world) = fixture(&[(3, 2, 2), (4, 3, 2)]);
        world.creatures[target.0].pose.rotation = -std::f32::consts::FRAC_PI_2;
        world.creatures[attacker.0].melee.damage = 100;
        world.creatures[attacker.0].melee_hit = Some(MeleeHit::creature(target, 0.0));
        world.release_melee_hit(&kwd, attacker, 1.0);
        assert_eq!(world.creatures[target.0].damage, Some(100));
    }

    /// Пленник и боец Арены (`isCaptive`) не угроза и не цель; курица
    /// (`chicken_end` в будущем) не угроза, по истечении срока — снова угроза.
    #[test]
    fn captive_and_chicken_are_excluded_from_threat_and_targets() {
        let (kwd, mut world) = fixture(&[(3, 2, 2), (4, 3, 2)]);
        let us = WorldCreatureId(0);
        let enemy = WorldCreatureId(1);
        let def = kwd.creatures.as_ref().and_then(|defs| defs.get(&1)).unwrap();
        world.creatures[us.0].fighter = true;
        assert_eq!(world.nearest_enemy(&kwd, us, def, false), Some(enemy));

        world.creatures[enemy.0].imprisoned = true;
        assert!(!world.is_threat(&kwd, Sensed::Creature(enemy.0)));
        assert_eq!(world.nearest_enemy(&kwd, us, def, false), None);
        world.creatures[us.0].attack_target = Some(enemy);
        assert_eq!(world.get_attack_target(&kwd, us, def), None);
        assert_eq!(world.creatures[us.0].attack_target, None);

        world.creatures[enemy.0].imprisoned = false;
        world.creatures[enemy.0].chicken_end = Some(world.game_time() + 10.0);
        assert!(!world.is_threat(&kwd, Sensed::Creature(enemy.0)));
        world.creatures[enemy.0].chicken_end = Some(world.game_time() - 1.0);
        assert!(world.is_threat(&kwd, Sensed::Creature(enemy.0)));

        world.creatures[enemy.0].chicken_end = None;
        world.creatures[enemy.0].combat_pit_room = Some(0);
        assert!(!world.is_threat(&kwd, Sensed::Creature(enemy.0)));
        assert_eq!(world.nearest_enemy(&kwd, us, def, false), None);
    }

    /// `hasRoomForAttacker`: кастер с атакующим заклинанием получает место
    /// среди дальних, даже когда ближних уже восемь; восемь дальних не
    /// закрывают место ближнему (spillover в обе стороны по Java).
    #[test]
    fn ranged_attacker_gets_room_with_eight_melee_attackers() {
        use ok_assets::kwd::catalog2::{creature_spell_flag, CreatureSpell as CatalogSpell};
        use ok_assets::kwd::creatures::CreatureSpellSlot as DefSpellSlot;

        let mut starts = vec![(4u8, 2u16, 2u16)];
        for i in 0..8u16 {
            starts.push((3, 3 + i, 3));
        }
        starts.push((3, 1, 1));
        starts.push((3, 1, 2));
        let (mut kwd, mut world) = fixture(&starts);
        kwd.creature_spells = Some(
            [(
                10,
                CatalogSpell {
                    creature_spell_id: 10,
                    flags: creature_spell_flag::IS_ATTACKING,
                    ..CatalogSpell::default()
                },
            )]
            .into(),
        );
        kwd.creatures.as_mut().unwrap().get_mut(&1).unwrap().spells =
            vec![DefSpellSlot { creature_spell_id: 10, level_available: 1, ..DefSpellSlot::default() }];
        let target = WorldCreatureId(0);
        let caster = WorldCreatureId(9);
        let melee_candidate = WorldCreatureId(10);
        for creature in &mut world.creatures[1..=8] {
            creature.attack_target = Some(target);
        }

        assert!(!world.has_room_for_attacker(&kwd, melee_candidate, target));
        world.set_spells(&kwd, caster);
        assert!(world.has_room_for_attacker(&kwd, caster, target));

        for index in 1..=8 {
            let attacker = WorldCreatureId(index);
            world.set_spells(&kwd, attacker);
        }
        assert!(world.has_room_for_attacker(&kwd, melee_candidate, target));
    }

    /// `getFightThreat`: враг в свой `AttackTarget` (цель-существо, в том
    /// числе уже удалённое, и цель-Сердце) считается соперником.
    #[test]
    fn fight_threat_counts_heart_and_removed_targets_as_opponents() {
        let (kwd, mut world) = fixture(&[(3, 2, 2), (4, 3, 2), (4, 4, 2)]);
        let us = WorldCreatureId(0);
        let enemy = WorldCreatureId(1);
        let removed_target = WorldCreatureId(2);
        world.creatures[us.0].attack_target = Some(enemy);
        world.creatures[enemy.0].threat = 100;
        world.creatures[enemy.0].attack_target = Some(us);
        assert_eq!(world.fight_threat(&kwd, us), 100);

        world.creatures[enemy.0].attack_target = Some(removed_target);
        world.creatures[removed_target.0].removed = true;
        assert_eq!(world.fight_threat(&kwd, us), 50);

        let heart = add_heart_object(&mut world, 4, (6, 2), 100);
        world.creatures[enemy.0].attack_target = None;
        world.creatures[enemy.0].heart_attack_target = Some(heart);
        assert_eq!(world.fight_threat(&kwd, us), 50);
    }

    /// Удар по двери — свежий `CreatureMeleeAttack`: замах (`swipe`) не переносится.
    #[test]
    fn attack_door_resets_swipe() {
        let (_kwd, mut world) = fixture_with_door(&[(3, 2, 2)], Some((5, 5)));
        let id = WorldCreatureId(0);
        let door = world.doors_at((5, 5)).next().expect("door").0;
        world.creatures[id.0].melee.swipe = true;

        world.attack_door_now(id, door, 1.0);

        assert!(!world.creatures[id.0].melee.swipe);
        assert_eq!(world.creatures[id.0].melee.started_at, Some(1.0));
    }
}
