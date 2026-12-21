//! Порт `PossessedMovementSystem`, компонента `PossessedMovement` и
//! логической части `PossessedSystem` (`toniarts.openkeeper.game.logic`,
//! `game.component`).
//!
//! Вселённое существо рулится не `MovementSystem`, а намерением хранителя:
//! каждый кадр приходят направление, поворот и скорость. Система двигает
//! существо на `direction * speed * tpf` и не даёт войти в непроходимый
//! тайл: если впереди скала, запертая или чужая дверь, существо
//! останавливается за `TILE_WIDTH / 6` до грани тайла (в центре своего).
//! Оси двигаются отдельно, поэтому вдоль препятствия существо скользит.
//!
//! `tick_possessed_logic` — порт `PossessedSystem.processTick`: раз в
//! секунду игрового времени проверка маны хранителя (`hasEnoughMana`), а
//! при нехватке или отсутствии контроллера маны — `endPossession`; в том
//! же такте исполняется намерение атаки хранителя
//! (`CreatureController.executePossessedAttack`). В Java обе части живут
//! в компоненте `Possessed` рядом с `PossessedMovement`; в Rust вселение
//! представлено одним `possessed_movement`, поэтому поля `Possessed`
//! (удержание атаки, время нажатия, счётчик проверки маны) лежат в
//! `PossessedMovement`, а цена содержания — как раньше, в
//! `WorldMana.possession_drains` (см. `mana.rs`).
//!
//! Оригинал: Copyright (C) 2014-2026 OpenKeeper, GPL-3.0-or-later.

use ok_assets::kwd::terrain::terrain_flag;
use ok_assets::kwd::variables::{creature_stat_type, MiscType};
use ok_assets::kwd::KwdFile;

use super::super::combat::java_distance;
use super::super::ThingFlag;
use super::{CreatureAgent, GameEvent, GameEventType, World, WorldCreatureId};
use crate::movement::PlanePoint;
use crate::navigation::{get_cost, JavaRandom};

/// `CreatureController.ATTACK_WORK_MODIFIER`: перезарядка делится на него.
const ATTACK_WORK_MODIFIER: f32 = 0.8;

/// `WorldUtils.TILE_WIDTH`.
pub const TILE_WIDTH: f32 = 1.0;
/// `PossessedMovementSystem.WALL_APPROACH_GAP`: на сколько существо
/// останавливается раньше грани непроходимого тайла.
pub const WALL_APPROACH_GAP: f32 = TILE_WIDTH / 6.0;

/// Порт компонента `PossessedMovement`: намерение движения вселённого
/// существа, как его задаёт хранитель.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct PossessedMovement {
    /// Нормализованное направление на плоскости карты (x, z); ноль — стоять.
    pub direction: PlanePoint,
    pub rotation: f32,
    /// Мировых единиц в секунду.
    pub speed: f32,
    /// `Possessed.attackHeld`: кнопка атаки ещё удерживается. Ставит
    /// `World::set_possessed_attack` (поток сессии в Java); взмах делает
    /// только логический такт.
    pub attack_held: bool,
    /// `Possessed.attackPressTime`: игровое время нажатия атаки; `None` —
    /// ожидающего взмаха нет (Java `NaN`). Отпущенная кнопка с ещё не
    /// сделанным взмахом даёт ровно один взмах.
    pub attack_press_time: Option<f64>,
    /// Секунды с последней проверки маны вселения: аналог пары
    /// (`Possessed.manaCheckTime`, `GameTimeCounter.timeElapsed`) из
    /// `PossessedSystem`. Проверка — после целой секунды, как там.
    pub mana_check_elapsed: f64,
}

impl PossessedMovement {
    pub fn new(direction: PlanePoint, rotation: f32, speed: f32) -> Self {
        Self {
            direction,
            rotation,
            speed,
            attack_held: false,
            attack_press_time: None,
            mana_check_elapsed: 0.0,
        }
    }

    /// `Possessed.isAttackPending`.
    pub fn is_attack_pending(&self) -> bool {
        self.attack_held || self.attack_press_time.is_some()
    }
}

impl World {
    /// This is a check of an existing possession, not a way to initiate
    /// one. Normal possession casts are restricted to the player's units.
    pub(crate) fn can_control_possessed(&self, id: WorldCreatureId, player: u8) -> bool {
        self.keeper(player).is_some_and(|keeper| keeper.is_possession())
            && self.creatures.get(id.0).is_some_and(|creature| {
                !creature.removed && creature.owner_id == player
                    && creature.condition != super::CreatureCondition::Dead
                    && creature.possessed_movement.is_some()
            })
    }

    pub(crate) fn cancel_possessed_input(&mut self, id: WorldCreatureId, player: u8) {
        if !self.can_control_possessed(id, player) {
            return;
        }
        if let Some(movement) = &mut self.creatures[id.0].possessed_movement {
            movement.direction = [0.0, 0.0];
            movement.attack_held = false;
            movement.attack_press_time = None;
        }
    }

    /// Порт `CreatureController.setPossessedMovement`: установить намерение
    /// движения. Как `startPossession`, вселение снимает старый маршрут —
    /// `MovementSystem` вселённым существом не управляет (N1).
    pub fn set_possessed_movement(
        &mut self,
        id: WorldCreatureId,
        direction: PlanePoint,
        rotation: f32,
        speed: f32,
    ) -> bool {
        let Some(creature) = self.creatures.get_mut(id.0) else {
            return false;
        };
        creature.stop_navigation();
        // Java `setPossessedMovement` пишет только компонент движения и не
        // трогает `Possessed`: намерение атаки и счётчик проверки маны из
        // прошлого кадра сохраняются.
        let mut movement = PossessedMovement::new(direction, rotation, speed);
        if let Some(previous) = creature.possessed_movement {
            movement.attack_held = previous.attack_held;
            movement.attack_press_time = previous.attack_press_time;
            movement.mana_check_elapsed = previous.mana_check_elapsed;
        }
        creature.possessed_movement = Some(movement);
        true
    }

    /// `CreatureController.endPossession` / `setPossessedMovement`: снять
    /// намерение движения. `false` — существа нет или вселения не было.
    pub fn clear_possessed_movement(&mut self, id: WorldCreatureId) -> bool {
        self.creatures
            .get_mut(id.0)
            .is_some_and(|creature| creature.possessed_movement.take().is_some())
    }

    /// Текущее намерение движения вселённого существа.
    pub fn possessed_movement(&self, id: WorldCreatureId) -> Option<PossessedMovement> {
        self.creatures
            .get(id.0)
            .and_then(|creature| creature.possessed_movement)
    }

    /// Порт `CreatureController.setPossessedAttack`: только записывает
    /// намерение атаки; взмах исполняет логический `tick_possessed_logic`.
    /// `false` — существа нет, оно удалено или не вселено (`Possessed`
    /// отсутствует). Нажатие запоминает время; отпускание после уже
    /// сделанного взмаха снимает ожидание, а до взмаха оставляет его —
    /// короткий клик всё равно получит свой удар.
    pub fn set_possessed_attack(&mut self, id: WorldCreatureId, attacking: bool) -> bool {
        let now = self.game_time;
        let Some(creature) = self.creatures.get_mut(id.0) else {
            return false;
        };
        if creature.removed {
            return false;
        }
        let Some(current) = creature.possessed_movement else {
            return false;
        };
        // `hasSwungSince`: взмах с момента нажатия уже был? Читаем до
        // заимствования компонента движением, чтобы не держать два доступа.
        let swung = current.attack_press_time.is_some_and(|press| {
            creature.melee.started_at.is_some_and(|started| started >= press)
        });
        let movement = creature.possessed_movement.as_mut().expect("checked above");
        if attacking {
            movement.attack_held = true;
            movement.attack_press_time = Some(now);
        } else if current.is_attack_pending() {
            if swung {
                movement.attack_press_time = None;
            }
            movement.attack_held = false;
        }
        true
    }

    /// Порт `CreatureController.endPossession` (через `setPossession(false)`):
    /// вернуть поток маны, снять вселение с задачами и маршрутизацией и
    /// вернуть существо в `IDLE` (здесь — отложенный вход по
    /// `landed_pending_idle` в такте ИИ, как у оттаивания `FreezeSystem`).
    /// Флаг вселения хранителя
    /// (`GameController.setPossession(null, owner)`) гасится здесь;
    /// взводится на старте вселения (выстрел `PossessCreature` в
    /// `shots.rs`). `false` — существа нет или вселения не было.
    pub fn end_possession(&mut self, id: WorldCreatureId) -> bool {
        if !self.creature(id).is_some_and(|creature|
            !creature.removed && creature.possessed_movement.is_some()
        ) {
            return false;
        }
        self.release_creature_possession(id);
        let creature = &mut self.creatures[id.0];
        creature.stop_navigation();
        creature.clear_tasks();
        // A still-living creature returns to IDLE on its AI tick.
        creature.landed_pending_idle = true;
        self.gold_work.remove(&id);
        true
    }

    /// PossessedSystem.processDeletedEntities releases the player's camera
    /// and mana even if the controlled entity disappeared. Unlike the normal
    /// end_possession path, deletion must not enqueue a new idle state.
    pub(crate) fn release_creature_possession(&mut self, id: WorldCreatureId) {
        let creature = &mut self.creatures[id.0];
        let owner_id = creature.owner_id;
        let was_controlled = creature.possessed_movement.take().is_some();
        let had_drain = self.end_possession_mana(id);
        if was_controlled || had_drain {
            if let Some(keeper) = self.keeper_mut(owner_id) {
                keeper.set_possession(false);
            }
        }
    }

    /// `Party` component для правил партии (N14): `party_id` = `None` —
    /// вне партии; `is_leader` учитывается только внутри партии.
    pub fn set_creature_party(
        &mut self,
        id: WorldCreatureId,
        party_id: Option<u32>,
        is_leader: bool,
    ) -> bool {
        let Some(creature) = self.creatures.get_mut(id.0) else {
            return false;
        };
        creature.party_id = party_id;
        creature.is_leader = is_leader && party_id.is_some();
        true
    }

    /// Порт `PossessedMovementSystem.processTick`. Вызывается из
    /// `LevelSimulation` в фазе `Steering` сразу после
    /// `tick_creature_steering` — в Java `MovementSystem` и
    /// `PossessedMovementSystem` идут подряд в одном `GameLogicManager` с
    /// частотой 60 Гц.
    pub fn tick_possessed(&mut self, kwd: &KwdFile, tpf: f32) {
        for index in 0..self.creatures.len() {
            let Some(movement) = self.creatures[index].possessed_movement else {
                continue;
            };
            // Java удаляет сущность из `EntitySet` при смерти.
            if self.creatures[index].removed {
                continue;
            }
            let agent = self.creature_agent(kwd, &self.creatures[index]);
            let mut position = self.creatures[index].pose.position;
            if movement.direction != [0.0, 0.0] {
                let x = position[0] + movement.direction[0] * movement.speed * tpf;
                let z = position[1] + movement.direction[1] * movement.speed * tpf;
                // `newPosition.x` ограничивается первым, второй вызов видит
                // уже ограниченный x — так существо скользит вдоль стены.
                position[0] = limit_approach(self, kwd, &agent, position[0], position[1], x, true);
                position[1] = limit_approach(self, kwd, &agent, position[0], position[1], z, false);
            }
            if position != self.creatures[index].pose.position
                || movement.rotation != self.creatures[index].pose.rotation
            {
                let creature = &mut self.creatures[index];
                creature.pose.position = position;
                creature.pose.rotation = movement.rotation;
            }
        }
    }

    /// Порт `PossessedSystem.processTick`: проверка маны раз в секунду
    /// игрового времени и взмахи вселённых существ.
    ///
    /// Вызывается сразу после `ManaCalculatorLogic`, независимо от частоты руления.
    #[cfg(test)]
    pub(crate) fn tick_possessed_logic(&mut self, kwd: &KwdFile, tpf: f32) {
        self.tick_possessed_logic_with_triggers(kwd, tpf, &mut JavaRandom::new(0), None);
    }

    pub(in crate::world) fn tick_possessed_logic_with_triggers(
        &mut self,
        kwd: &KwdFile,
        tpf: f32,
        rng: &mut JavaRandom,
        mut triggers: Option<&mut crate::TriggerSystem>,
    ) {
        // Проверка маны: `timeElapsed - manaCheckTime >= 1`. Успешная
        // проверка ставит `manaCheckTime = timeElapsed` — остаток секунды
        // не переносится, счётчик здесь просто сбрасывается.
        let mut due: Vec<WorldCreatureId> = Vec::new();
        for index in 0..self.creatures.len() {
            let creature = &mut self.creatures[index];
            if creature.removed {
                continue;
            }
            let Some(movement) = creature.possessed_movement.as_mut() else {
                continue;
            };
            movement.mana_check_elapsed += f64::from(tpf);
            if movement.mana_check_elapsed >= 1.0 {
                movement.mana_check_elapsed = 0.0;
                due.push(WorldCreatureId(index));
            }
        }
        for id in due {
            // Без записи о цене содержания (`start_possession_mana` не
            // вызывался) цена — ноль, как `Possessed.manaDrain` по умолчанию;
            // контроллера маны нет — вселение всё равно кончается.
            let mana_drain = self.possession_drain(id).unwrap_or(0);
            let owner_id = self.creatures[id.0].owner_id;
            if !self.has_enough_possession_mana(owner_id, mana_drain) {
                self.end_possession(id);
            }
        }

        // `processAttacks`: у каждого вселённого с ожидающей атакой —
        // один `executePossessedAttack` за такт, пока кнопка удерживается.
        for index in 0..self.creatures.len() {
            let id = WorldCreatureId(index);
            let Some(movement) = self.creatures[index].possessed_movement else {
                continue;
            };
            if self.creatures[index].removed || !movement.is_attack_pending() {
                continue;
            }
            let held = movement.attack_held;
            let press_time = movement.attack_press_time;
            self.execute_possessed_attack(kwd, id, rng, triggers.as_deref_mut());
            // Отпущенная атака расходует своё единственное нажатие, даже
            // если перезарядка взмах не пустила; новое нажатие за время
            // взмаха не затираем.
            if !held {
                if let Some(live) = self.creatures[index].possessed_movement.as_mut() {
                    if live.attack_press_time == press_time && !live.attack_held {
                        live.attack_press_time = None;
                    }
                }
            }
        }
    }

    /// Порт `CreatureController.executePossessedAttack`: удар с поправками
    /// первого лица; цель — ближайшее существо-конус перед собой на
    /// окружающих тайлах, рабочий без цели копает впереди. Дальность
    /// ближнего боя не учитывается.
    fn execute_possessed_attack(
        &mut self, kwd: &KwdFile, id: WorldCreatureId, rng: &mut JavaRandom,
        triggers: Option<&mut crate::TriggerSystem>,
    ) {
        let (melee, position, rotation, owner_id, worker) = {
            let creature = &self.creatures[id.0];
            (
                creature.melee,
                creature.pose.position,
                creature.pose.rotation,
                creature.owner_id,
                creature.worker,
            )
        };
        let time = self.game_time;
        // Статы первого лица: урон и перезарядка — проценты от обычных,
        // перезарядка ещё умножается на `FIRST_PERSON_RECHARGE_MODIFY_PERCENTAGE`
        // (в Java переменной нет — 100).
        let damage_percent = first_person_percentage(kwd, creature_stat_type::MELEE_DAMAGE);
        let recharge_percent =
            first_person_percentage(kwd, creature_stat_type::MELEE_RECHARGE_TIME_SECONDS);
        let recharge_modify = kwd
            .vars
            .misc(MiscType::FirstPersonRechargeModifyPercentage)
            .map_or(100.0, |variable| variable.get_value());
        let first_person_recharge =
            melee.recharge * recharge_percent as f32 / 100.0 * recharge_modify / 100.0;
        if !attack_recharged(melee.started_at, first_person_recharge, time) {
            return;
        }

        if let Some(target) = self.possessed_attack_target(id, position, rotation, owner_id) {
            // `hitWithMelee`: перезарядка идёт от исходного удара, урон —
            // от первого лица, без бонуса за спину и `canBeHurtBy`, как в
            // `dealMeleeDamage`.
            self.creatures[id.0].melee.started_at = Some(time);
            let damage = melee.damage.wrapping_mul(damage_percent) / 100;
            if damage > 0 {
                self.set_damage(target, damage);
            }
            let attacker = &self.creatures[id.0];
            let mut event = GameEvent::new(GameEventType::MeleeHit)
                .about_creature(id, attacker.creature_id, attacker.pose.position);
            let target_type_id = self.creature_type_id(target).unwrap_or(0);
            event.target_material = kwd
                .creatures
                .as_ref()
                .and_then(|definitions| definitions.get(&target_type_id))
                .map(|definition| definition.material);
            event.target_kind = Some(ThingFlag::Creature);
            event.target_id = i32::from(target_type_id);
            self.emit_game_event(event);
        } else if worker {
            self.dig_tile_in_front_with_triggers(kwd, id, rng, triggers);
        }
    }

    /// `getPossessedAttackTarget`: ближайшее существо на тайлах 3×3 вокруг
    /// (центр включён, как `getSurroundingTiles(..., true)`), не своё и не
    /// недееспособное, в конусе перед собой.
    fn possessed_attack_target(
        &self,
        id: WorldCreatureId,
        position: PlanePoint,
        rotation: f32,
        owner_id: u8,
    ) -> Option<WorldCreatureId> {
        let center = (tile_coord(position[0]), tile_coord(position[1]));
        let mut nearest: Option<(f32, WorldCreatureId)> = None;
        for (index, other) in self.creatures.iter().enumerate() {
            if index == id.0 || other.removed || other.owner_id == owner_id {
                continue;
            }
            if other.is_incapacitated() {
                continue;
            }
            let tile = (
                tile_coord(other.pose.position[0]),
                tile_coord(other.pose.position[1]),
            );
            if (tile.0 - center.0).abs() > 1 || (tile.1 - center.1).abs() > 1 {
                continue;
            }
            // Тайл обязан существовать на карте.
            let (Ok(x), Ok(y)) = (u16::try_from(tile.0), u16::try_from(tile.1)) else {
                continue;
            };
            if self.tile(x, y).is_none() {
                continue;
            }
            if !is_in_front(position, rotation, other.pose.position) {
                continue;
            }
            let distance = java_distance(position, other.pose.position);
            if nearest.is_none_or(|(best, _)| distance < best) {
                nearest = Some((distance, WorldCreatureId(index)));
            }
        }
        nearest.map(|(_, target)| target)
    }

    /// digTileInFront passes the actual worker to damageTile, then invokes
    /// CreatureController.addGold just like a normal mining task.
    fn dig_tile_in_front_with_triggers(
        &mut self,
        kwd: &KwdFile,
        id: WorldCreatureId,
        rng: &mut JavaRandom,
        triggers: Option<&mut crate::TriggerSystem>,
    ) -> bool {
        let creature = &self.creatures[id.0];
        let (position, rotation, owner_id) = (creature.pose.position, creature.pose.rotation, creature.owner_id);
        let facing_x = rotation.sin();
        let facing_z = rotation.cos();
        let (mut tile_x, mut tile_y) = (tile_coord(position[0]), tile_coord(position[1]));
        if facing_x.abs() >= facing_z.abs() {
            tile_x += if facing_x > 0.0 { 1 } else { -1 };
        } else {
            tile_y += if facing_z > 0.0 { 1 } else { -1 };
        }
        let (Ok(x), Ok(y)) = (u16::try_from(tile_x), u16::try_from(tile_y)) else {
            return false;
        };
        let (gold_on_tile, solid, impenetrable) = {
            let Some(tile) = self.tile(x, y) else { return false };
            let Some(terrain) = self.terrain(kwd, tile) else {
                return false;
            };
            (
                tile.gold,
                terrain.has_flag(terrain_flag::SOLID),
                terrain.has_flag(terrain_flag::IMPENETRABLE),
            )
        };
        if !solid || (impenetrable && gold_on_tile <= 0) {
            return false;
        }
        let gold = self.damage_tile_with_worker(kwd, (x, y), owner_id, Some(id), triggers);
        self.creatures[id.0].melee.started_at = Some(self.game_time);
        if gold > 0 {
            self.give_mined_gold(kwd, id, gold, rng);
        }
        true
    }
}

/// `CreatureController.getFirstPersonPercentage`: 100 плюс прирост стата.
fn first_person_percentage(kwd: &KwdFile, stat_type: i32) -> i32 {
    100 + kwd
        .vars
        .creature_first_person_statistics
        .get(&stat_type)
        .map_or(0, |stats| stats.value)
}

/// `CreatureController.isAttackRecharged` для взмаха вселённого существа:
/// перезарядка первого лица делится на `ATTACK_WORK_MODIFIER`, и удар
/// готов, только когда она целиком прошла.
fn attack_recharged(started_at: Option<f64>, recharge: f32, time: f64) -> bool {
    started_at.is_none_or(|started| started + f64::from(recharge / ATTACK_WORK_MODIFIER) < time)
}

/// `CreatureController.isInFront` и `POSSESSED_ATTACK_MIN_FACING`:
/// конус ±60° перед взглядом; совпадение позиций считается «впереди».
fn is_in_front(position: PlanePoint, rotation: f32, target: PlanePoint) -> bool {
    let dx = target[0] - position[0];
    let dz = target[1] - position[1];
    let length = (dx * dx + dz * dz).sqrt();
    if length == 0.0 {
        return true;
    }
    let facing = (rotation.sin() * dx + rotation.cos() * dz) / length;
    facing >= (341.0 / 2048.0 * std::f32::consts::TAU).cos()
}

/// `Math.round` одного `f32`, как `WorldUtils.vectorToPoint`.
fn tile_coord(value: f32) -> i32 {
    (f64::from(value) + 0.5).floor() as i32
}

/// `PossessedMovementSystem.limitApproach`: ограничить движение по одной оси.
///
/// Если тайл впереди непроходим по тем же правилам, что и при поиске пути
/// (`getCost`: твёрдый тайл, двери, вода/лава), возвращается значение,
/// при котором существо останавливается `WALL_APPROACH_GAP` раньше грани
/// тайла. Иначе возвращается `to_value` без изменений.
fn limit_approach(
    world: &World,
    kwd: &KwdFile,
    agent: &CreatureAgent,
    from_x: f32,
    from_z: f32,
    to_value: f32,
    is_x: bool,
) -> f32 {
    let from_value = if is_x { from_x } else { from_z };
    if to_value == from_value {
        return to_value;
    }

    let from_point = (tile_coord(from_x), tile_coord(from_z));
    let direction: i32 = if to_value > from_value { 1 } else { -1 };
    let ahead_point = if is_x {
        (from_point.0 + direction, from_point.1)
    } else {
        (from_point.0, from_point.1 + direction)
    };
    // Порт `IMapController.getMapData().getTile(Point)`: вне карты — `None`.
    let from_tile = u16::try_from(from_point.0)
        .ok()
        .zip(u16::try_from(from_point.1).ok());
    let ahead_tile = u16::try_from(ahead_point.0)
        .ok()
        .zip(u16::try_from(ahead_point.1).ok());
    let blocked = ahead_tile
        .is_none_or(|ahead| get_cost(world, kwd, agent, from_tile, ahead, true).is_none());
    if !blocked {
        return to_value;
    }

    let from_tile_coord = if is_x { from_point.0 } else { from_point.1 };
    let direction = direction as f32;
    let wall_face =
        from_tile_coord as f32 * TILE_WIDTH + direction * (TILE_WIDTH / 2.0);
    let limit = wall_face - direction * WALL_APPROACH_GAP;
    if direction > 0.0 {
        to_value.min(limit)
    } else {
        to_value.max(limit)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ok_assets::kwd::catalog2::Door;
    use ok_assets::kwd::creatures::{Creature, CreatureAttributes};
    use ok_assets::kwd::terrain::{terrain_flag, Terrain};
    use ok_assets::kwd::things::{CreatureThing, DoorThing, KeeperCreature, Thing};
    use ok_assets::kwd::variables::{MiscType, MiscVariable};
    use ok_assets::kwd::{BridgeTerrainType, GameMap, KwdFile, LevelInfo, Tile};

    use crate::navigation::{NavigationAgent, PathFinder};

    const OWNER: u8 = 3;
    const ENEMY: u8 = 4;
    const LAND: u8 = 1;
    const ROCK: u8 = 2;

    /// Ровная карта; `rock` — непроходимые тайлы.
    fn flat_world(width: u16, height: u16, rock: &[(u16, u16)]) -> (KwdFile, World) {
        let tiles = (0..height)
            .flat_map(|y| {
                (0..width).map(move |x| Tile {
                    terrain_id: if rock.contains(&(x, y)) { ROCK } else { LAND },
                    player_id: OWNER,
                    bridge: BridgeTerrainType::None,
                    unknown: 0,
                })
            })
            .collect();
        let terrains = [
            (
                LAND,
                Terrain {
                    terrain_id: LAND,
                    flags: terrain_flag::OWNABLE,
                    ..Terrain::default()
                },
            ),
            (
                ROCK,
                Terrain {
                    terrain_id: ROCK,
                    flags: terrain_flag::SOLID,
                    ..Terrain::default()
                },
            ),
        ]
        .into_iter()
        .collect();
        let kwd = KwdFile {
            map: Some(GameMap {
                width: u32::from(width),
                height: u32::from(height),
                tiles,
            }),
            terrain_tiles: Some(terrains),
            ..KwdFile::default()
        };
        let world = World::new(&kwd, &[OWNER]).expect("world");
        (kwd, world)
    }

    /// N1: `direction * speed * tpf`; поворот берётся из компонента.
    #[test]
    fn possessed_moves_direction_times_speed_and_rotation() {
        let (kwd, mut world) = flat_world(4, 3, &[]);
        let id = world.push_test_creature([1.0, 1.0], OWNER, false, true);
        assert!(world.set_possessed_movement(id, [1.0, 0.0], 0.5, 2.0));

        world.tick_possessed(&kwd, 0.25);

        let creature = world.creature(id).expect("creature");
        assert!((creature.pose.position[0] - 1.5).abs() < 1e-6);
        assert_eq!(creature.pose.position[1], 1.0);
        assert_eq!(creature.pose.rotation, 0.5);
    }

    /// N1: `limitApproach` не пускает в скалу и останавливает за
    /// `TILE_WIDTH / 6` до её грани, а не вплотную.
    #[test]
    fn possessed_stops_short_of_wall() {
        let (kwd, mut world) = flat_world(4, 3, &[(2, 1)]);
        let id = world.push_test_creature([1.0, 1.0], OWNER, false, true);
        assert!(world.set_possessed_movement(id, [1.0, 0.0], 0.0, 10.0));

        world.tick_possessed(&kwd, 0.5);

        let creature = world.creature(id).expect("creature");
        let expected = 1.5 - WALL_APPROACH_GAP;
        assert!(
            (creature.pose.position[0] - expected).abs() < 1e-6,
            "x={}",
            creature.pose.position[0]
        );
        assert_eq!(creature.pose.position[1], 1.0);
    }

    /// N1: при диагональном движении заблокированная ось ограничивается,
    /// а вторая продолжает движение — существо скользит вдоль стены.
    #[test]
    fn possessed_slides_along_wall() {
        let (kwd, mut world) = flat_world(4, 4, &[(2, 1)]);
        let id = world.push_test_creature([1.0, 1.0], OWNER, false, true);
        assert!(world.set_possessed_movement(id, [1.0, 1.0], 0.0, 2.0));

        world.tick_possessed(&kwd, 0.5);

        let creature = world.creature(id).expect("creature");
        let expected_x = 1.5 - WALL_APPROACH_GAP;
        assert!(
            (creature.pose.position[0] - expected_x).abs() < 1e-6,
            "x={}",
            creature.pose.position[0]
        );
        assert!(
            (creature.pose.position[1] - 2.0).abs() < 1e-6,
            "z={}",
            creature.pose.position[1]
        );
    }

    /// Запертая чужая дверь впереди тоже непроходима для обычного существа.
    #[test]
    fn possessed_stops_short_of_blocking_door() {
        let kwd = KwdFile {
            map: Some(GameMap {
                width: 4,
                height: 1,
                tiles: (0..4)
                    .map(|x| Tile {
                        terrain_id: LAND,
                        // Дверь стоит на своей земле, но принадлежит врагу.
                        player_id: if x == 2 { ENEMY } else { OWNER },
                        bridge: BridgeTerrainType::None,
                        unknown: 0,
                    })
                    .collect(),
            }),
            terrain_tiles: Some(
                [(
                    LAND,
                    Terrain {
                        terrain_id: LAND,
                        flags: terrain_flag::OWNABLE,
                        ..Terrain::default()
                    },
                )]
                .into(),
            ),
            doors: Some(
                [(
                    1,
                    Door {
                        // IS_BARRICADE: стены не нужны.
                        flags: 0x0040,
                        health: 100,
                        ..Door::default()
                    },
                )]
                .into(),
            ),
            things: Some(vec![Thing::Door(DoorThing {
                pos_x: 2,
                pos_y: 0,
                door_id: 1,
                player_id: ENEMY,
                flag: 1, // LOCKED
                ..DoorThing::default()
            })]),
            ..KwdFile::default()
        };
        let mut world = World::new(&kwd, &[OWNER, ENEMY]).expect("world");
        let id = world.push_test_creature([1.0, 0.0], OWNER, false, true);
        assert!(world.set_possessed_movement(id, [1.0, 0.0], 0.0, 10.0));

        world.tick_possessed(&kwd, 0.5);

        let creature = world.creature(id).expect("creature");
        let expected = 1.5 - WALL_APPROACH_GAP;
        assert!(
            (creature.pose.position[0] - expected).abs() < 1e-6,
            "x={}",
            creature.pose.position[0]
        );
    }

    /// Нулевое направление не двигает существо, но обновляет поворот.
    #[test]
    fn possessed_zero_direction_only_rotates() {
        let (kwd, mut world) = flat_world(3, 3, &[]);
        let id = world.push_test_creature([1.0, 1.0], OWNER, false, true);
        assert!(world.set_possessed_movement(id, [0.0, 0.0], 1.25, 4.0));

        world.tick_possessed(&kwd, 0.5);

        let creature = world.creature(id).expect("creature");
        assert_eq!(creature.pose.position, [1.0, 1.0]);
        assert_eq!(creature.pose.rotation, 1.25);
    }

    /// `clear_possessed_movement` снимает компонент, движение прекращается.
    #[test]
    fn clear_possessed_movement_stops_steering() {
        let (kwd, mut world) = flat_world(4, 3, &[]);
        let id = world.push_test_creature([1.0, 1.0], OWNER, false, true);
        assert!(world.set_possessed_movement(id, [1.0, 0.0], 0.0, 2.0));
        assert!(world.possessed_movement(id).is_some());
        assert!(world.clear_possessed_movement(id));
        assert!(world.possessed_movement(id).is_none());
        assert!(!world.clear_possessed_movement(id));

        world.tick_possessed(&kwd, 0.5);

        assert_eq!(
            world.creature(id).expect("creature").pose.position,
            [1.0, 1.0]
        );
    }

    /// N14: ведомый в партии не ломает вражескую дверь — ни в стоимости
    /// пути, ни напрямую; лидер ломает.
    #[test]
    fn party_follower_cannot_break_door_but_leader_can() {
        let kwd = KwdFile {
            map: Some(GameMap {
                width: 5,
                height: 1,
                tiles: (0..5)
                    .map(|x| Tile {
                        terrain_id: LAND,
                        player_id: if x == 2 { ENEMY } else { OWNER },
                        bridge: BridgeTerrainType::None,
                        unknown: 0,
                    })
                    .collect(),
            }),
            terrain_tiles: Some(
                [(
                    LAND,
                    Terrain {
                        terrain_id: LAND,
                        flags: terrain_flag::OWNABLE,
                        ..Terrain::default()
                    },
                )]
                .into(),
            ),
            doors: Some(
                [(
                    1,
                    Door {
                        flags: 0x0040,
                        health: 100,
                        ..Door::default()
                    },
                )]
                .into(),
            ),
            things: Some(vec![Thing::Door(DoorThing {
                pos_x: 2,
                pos_y: 0,
                door_id: 1,
                player_id: ENEMY,
                flag: 1,
                ..DoorThing::default()
            })]),
            ..KwdFile::default()
        };
        let mut world = World::new(&kwd, &[OWNER, ENEMY]).expect("world");
        let id = world.push_test_creature([0.0, 0.0], OWNER, false, false);
        world.creatures[id.0].fighter = true;
        let door = world.doors_at((2, 0)).next().expect("door").0;

        // Вне партии существо ломает вражескую дверь.
        let solo = world.creature_agent(&kwd, world.creature(id).expect("creature"));
        assert!(solo.can_break_door(&world, door));

        // Ведомый — нет, и путь через дверь недостижим.
        assert!(world.set_creature_party(id, Some(7), false));
        let follower = world.creature_agent(&kwd, world.creature(id).expect("creature"));
        assert!(follower.is_party_follower());
        assert!(!follower.can_break_door(&world, door));
        assert!(PathFinder::new(&world, &kwd, follower)
            .find_path((0, 0), (4, 0))
            .is_none());

        // Лидер ломает дверь и проходит.
        assert!(world.set_creature_party(id, Some(7), true));
        let leader = world.creature_agent(&kwd, world.creature(id).expect("creature"));
        assert!(!leader.is_party_follower());
        assert!(leader.can_break_door(&world, door));
        assert!(PathFinder::new(&world, &kwd, leader)
            .find_path((0, 0), (4, 0))
            .is_some());
    }

    /// Мир с контроллером маны и ценой вселения 20/с, как фикстура маны.
    fn possession_mana_world() -> (KwdFile, World, WorldCreatureId) {
        let mut kwd = KwdFile {
            level: Some(LevelInfo {
                ticks_per_sec: 30,
                ..LevelInfo::default()
            }),
            map: Some(GameMap {
                width: 3,
                height: 3,
                tiles: (0..9)
                    .map(|_| Tile {
                        terrain_id: LAND,
                        player_id: OWNER,
                        bridge: BridgeTerrainType::None,
                        unknown: 0,
                    })
                    .collect(),
            }),
            terrain_tiles: Some(
                [(
                    LAND,
                    Terrain {
                        terrain_id: LAND,
                        flags: terrain_flag::OWNABLE,
                        ..Terrain::default()
                    },
                )]
                .into(),
            ),
            creatures: Some(
                [(
                    1,
                    Creature {
                        creature_id: 1,
                        attributes: CreatureAttributes {
                            possession_mana_cost: 20,
                            ..CreatureAttributes::default()
                        },
                        ..Creature::default()
                    },
                )]
                .into(),
            ),
            things: Some(vec![Thing::KeeperCreature(KeeperCreature {
                player_id: OWNER,
                base: CreatureThing {
                    creature_id: 1,
                    pos_x: 1,
                    pos_y: 1,
                    level: 1,
                    initial_health: 100,
                    ..CreatureThing::default()
                },
                ..KeeperCreature::default()
            })]),
            ..KwdFile::default()
        };
        let variable_id = MiscType::MaximumManaThreshold.value();
        kwd.vars.variables.insert(
            variable_id,
            MiscVariable {
                variable_id,
                value: 1000.0,
                ..MiscVariable::default()
            },
        );
        let world = World::new(&kwd, &[OWNER]).expect("world");
        let id = world.creatures().next().expect("creature").0;
        (kwd, world, id)
    }

    /// `PossessedSystem`: до секунды мана не проверяется; на границе
    /// секунды без маны вселение кончается и существо уходит в `IDLE`.
    #[test]
    fn mana_out_ends_possession_after_one_second_and_restores_idle() {
        use crate::world::AiState;

        let (kwd, mut world, id) = possession_mana_world();
        let drain = world.possession_mana_drain(&kwd, id);
        assert_eq!(drain, 20);
        assert!(world.start_possession_mana(id, drain));
        // Сторона старта вселения (`shots.rs`): движение и флаг хранителя.
        assert!(world.set_possessed_movement(id, [0.0, 0.0], 0.0, 0.0));
        world.creatures[id.0].ai_state = Some(AiState::Work);
        world.keeper_mut(OWNER).expect("keeper").set_possession(true);
        assert_eq!(world.creatures[id.0].mana_generation, -20);

        // Полсекунды: проверки ещё нет, вселение живёт при нулевой мане.
        world.tick_possessed_logic(&kwd, 0.5);
        assert!(world.possessed_movement(id).is_some());

        // Целая секунда: маны на содержание нет — конец вселения.
        world.tick_possessed_logic(&kwd, 0.5);
        assert!(world.possessed_movement(id).is_none());
        // Конец вселения ставит отложенный `IDLE.enter` в такте ИИ; автомат
        // на месте ещё прежний (`Work`, выставленный выше).
        assert!(world.creatures[id.0].landed_pending_idle);
        assert_eq!(world.creatures[id.0].ai_state, Some(AiState::Work));
        assert!(!world.keeper(OWNER).expect("keeper").is_possession());
        // Поток маны возвращён ровно один раз.
        assert_eq!(world.creatures[id.0].mana_generation, 0);
        assert!(!world.end_possession_mana(id));
    }

    /// `PossessedSystem`: при достаточной мане (`mana - drain + gain -
    /// loose > 0`) вселение продолжается и после секундной проверки.
    #[test]
    fn possession_continues_with_enough_mana() {
        let (kwd, mut world, id) = possession_mana_world();
        let drain = world.possession_mana_drain(&kwd, id);
        assert!(world.start_possession_mana(id, drain));
        assert!(world.set_possessed_movement(id, [0.0, 0.0], 0.0, 0.0));
        world.keeper_mut(OWNER).expect("keeper").set_mana(50);

        world.tick_possessed_logic(&kwd, 1.0);
        assert!(world.possessed_movement(id).is_some());
        // Следующая проверка — ещё через секунду, не раньше.
        world.keeper_mut(OWNER).expect("keeper").set_mana(10);
        world.tick_possessed_logic(&kwd, 0.5);
        assert!(world.possessed_movement(id).is_some());
        world.tick_possessed_logic(&kwd, 0.5);
        assert!(world.possessed_movement(id).is_none());
    }

    /// `executePossessedAttack`: взмах — в конусе перед собой и раз за
    /// перезарядку; удерживаемая кнопка бьёт снова после перезарядки,
    /// отпущенная до взмаха — ровно один раз.
    #[test]
    fn possessed_attack_swings_in_cone_once_per_recharge() {
        let (kwd, mut world) = flat_world(5, 5, &[]);
        let attacker = world.push_test_creature([2.0, 2.0], OWNER, false, true);
        let front = world.push_test_creature([2.0, 3.0], ENEMY, false, true);
        let behind = world.push_test_creature([2.0, 1.0], ENEMY, false, true);
        let own = world.push_test_creature([2.0, 3.0], OWNER, false, true);
        assert!(world.set_possessed_movement(attacker, [0.0, 0.0], 0.0, 0.0));
        world.creatures[attacker.0].melee.damage = 10;
        world.creatures[attacker.0].melee.recharge = 1.0;

        assert!(world.set_possessed_attack(attacker, true));
        world.tick_possessed_logic(&kwd, 1.0 / 60.0);
        // Урон первого лица без статов в KWD — обычный; цель одна, спереди.
        assert_eq!(world.creature(front).expect("front").damage(), Some(10));
        assert_eq!(world.creature(behind).expect("behind").damage(), None);
        assert_eq!(world.creature(own).expect("own").damage(), None);
        assert_eq!(
            world.creatures[attacker.0].melee.started_at,
            Some(0.0)
        );

        // Тот же момент: перезарядка ещё не прошла — второго взмаха нет.
        world.tick_possessed_logic(&kwd, 1.0 / 60.0);
        assert_eq!(world.creature(front).expect("front").damage(), Some(10));

        // Перезарядка первого лица: 1.0 / 0.8 = 1.25 с; кнопка удержана.
        world.game_time = 1.26;
        world.tick_possessed_logic(&kwd, 1.0 / 60.0);
        assert_eq!(world.creature(front).expect("front").damage(), Some(20));
        assert_eq!(
            world.creatures[attacker.0].melee.started_at,
            Some(1.26)
        );

        // Отпускание после взмаха снимает ожидание: дальше тишина.
        assert!(world.set_possessed_attack(attacker, false));
        let movement = world.possessed_movement(attacker).expect("movement");
        assert!(!movement.attack_held);
        assert_eq!(movement.attack_press_time, None);
        world.game_time = 3.0;
        world.tick_possessed_logic(&kwd, 1.0 / 60.0);
        assert_eq!(world.creature(front).expect("front").damage(), Some(20));

        // Клик короче такта: отпустили до взмаха — один взмах всё же будет.
        assert!(world.set_possessed_attack(attacker, true));
        assert!(world.set_possessed_attack(attacker, false));
        world.tick_possessed_logic(&kwd, 1.0 / 60.0);
        assert_eq!(world.creature(front).expect("front").damage(), Some(30));
        let movement = world.possessed_movement(attacker).expect("movement");
        assert!(!movement.is_attack_pending());
    }

    /// `executePossessedAttack` без цели: рабочий вселённое копает тайл
    /// перед собой, и взмах уходит в перезарядку.
    #[test]
    fn possessed_worker_digs_tile_in_front_without_target() {
        let (kwd, mut world) = flat_world(5, 5, &[(2, 3)]);
        let worker = world.push_test_creature([2.0, 2.0], OWNER, true, true);
        assert!(world.set_possessed_movement(worker, [0.0, 0.0], 0.0, 0.0));
        world.creatures[worker.0].melee.recharge = 1.0;

        assert!(world.set_possessed_attack(worker, true));
        world.tick_possessed_logic(&kwd, 1.0 / 60.0);

        assert_eq!(world.creatures[worker.0].melee.started_at, Some(0.0));
    }

    #[test]
    fn possessed_worker_mines_at_own_efficiency_and_keeps_all_released_gold() {
        use crate::level_simulation::{LevelSimulation, PlayerWorldAction};
        use std::time::Duration;

        // A real possession attack from the session queue, aimed north at
        // a neutral gold seam. At 80% efficiency the 80 HP hit takes 64 HP,
        // releasing 640 gold. Only 100 of that fits in the worker's bag.
        for (carrying, existing, expected_pile) in [(900, 0, 540), (1000, 40, 680)] {
            let (mut kwd, _) = flat_world(5, 5, &[(2, 3)]);
            let terrain = kwd.terrain_tiles.as_mut().unwrap().get_mut(&ROCK).unwrap();
            terrain.starting_health = 100;
            terrain.max_health = 100;
            terrain.gold_value = 1000;
            terrain.destroyed_type_terrain_id = LAND;
            kwd.map.as_mut().unwrap().tiles[3 * 5 + 2].player_id = 0;
            kwd.level = Some(LevelInfo { ticks_per_sec: 30, ..LevelInfo::default() });
            for (kind, value) in [
                (MiscType::MineGoldHealth, -2400.0),
                (MiscType::MaxGoldPileOutsideTreasury, 2000.0),
            ] {
                let variable_id = kind.value();
                kwd.vars.variables.insert(variable_id, MiscVariable {
                    variable_id, value, ..MiscVariable::default()
                });
            }
            let mut world = World::new(&kwd, &[OWNER]).unwrap();
            let worker = world.push_test_creature([2.1, 2.2], OWNER, true, true);
            world.creatures[worker.0].gold = carrying;
            world.creatures[worker.0].max_gold = 1000;
            world.creatures[worker.0].efficiency = 80;
            if existing > 0 {
                world.give_mined_gold(&kwd, worker, existing, &mut crate::navigation::JavaRandom::new(7));
            }
            world.keeper_mut(OWNER).unwrap().set_possession(true);
            assert!(world.set_possessed_movement(worker, [0.0, 0.0], 0.0, 0.0));
            let mut simulation = LevelSimulation::local_session(&world, 42, OWNER);
            simulation.queue_player_action(PlayerWorldAction::PossessionAttack {
                player: OWNER, id: worker, pressed: true,
            });
            simulation.advance_to(&mut world, &kwd, Duration::from_millis(34), |_, _| {});

            assert_eq!(world.creature(worker).unwrap().gold, 1000);
            let piles: Vec<_> = world.objects().filter_map(|(_, o)| {
                Some((crate::movement::position_tile([o.position[0], o.position[2]]), o.loose_gold?, o.loose_gold_max))
            }).collect();
            assert_eq!(piles, vec![(Some((2, 2)), expected_pile, Some(2000))], "excess joins the one pile at the worker's feet");
            assert_eq!(world.tile(2, 3).unwrap().gold, 360);
            assert_eq!(1000 + carrying + existing, world.tile(2, 3).unwrap().gold + world.creature(worker).unwrap().gold + expected_pile);
        }
    }

    #[test]
    fn removing_possessed_creature_releases_mana_and_a_scripted_camera_action() {
        use crate::level_simulation::LevelSimulation;
        use crate::TriggerEvent;
        use ok_assets::kwd::catalog::Player;
        use ok_assets::kwd::things::ActionPoint;
        use ok_assets::kwd::triggers::{action_type, Trigger, TriggerAction, TriggerCommon};
        use std::time::Duration;

        let (mut kwd, _, id) = possession_mana_world();
        // This definition has no GENERATE_DEAD_BODY: a lethal hit deletes
        // the entity through HealthSystem rather than waiting for corpse decay.
        kwd.players = Some([(OWNER, Player { player_id: OWNER, trigger_id: 1, ..Player::default() })].into());
        // World reads the AP at construction; preserve the actual authored keeper creature.
        kwd.things.as_mut().unwrap().push(Thing::ActionPoint(ActionPoint {
            id: 7, start_x: 1, end_x: 1, start_y: 1, end_y: 1, ..ActionPoint::default()
        }));
        kwd.triggers = Some(vec![Trigger::Action(TriggerAction {
            common: TriggerCommon {
                id: 1, data: [("pathId".to_owned(), 5), ("actionPointId".to_owned(), 7)].into(),
                ..TriggerCommon::default()
            },
            action_type: action_type::FOLLOW_CAMERA_PATH,
        })]);
        let mut world = World::new(&kwd, &[OWNER]).unwrap();
        world.creatures[id.0].health = Some(crate::movement::Health { current: 10, maximum: 10 });
        assert!(world.set_possessed_movement(id, [0., 0.], 0., 0.));
        assert!(world.start_possession_mana(id, 20));
        world.keeper_mut(OWNER).unwrap().set_possession(true);
        world.set_damage(id, 24); // Possession halves the incoming hit.
        let mut simulation = LevelSimulation::local_session(&world, 7, OWNER);
        simulation.advance_to(&mut world, &kwd, Duration::from_millis(100), |_, _| {});

        assert!(!world.creatures().any(|(live, _)| live == id));
        assert!(!world.keeper(OWNER).unwrap().is_possession());
        assert!(world.possession_drain(id).is_none());
        assert!(world.possessed_movement(id).is_none());
        assert_eq!(world.creatures[id.0].mana_generation, 0, "removed units cannot emit mana");
        assert!(simulation.take_trigger_events().iter().any(|event| matches!(event,
            TriggerEvent::FollowCameraPath { player_id: OWNER, path_id: 5, action_point_id: 7, .. })));
    }

}
