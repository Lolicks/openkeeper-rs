//! Порт `ShotSystem` и `ShotsController` (OpenKeeper, GPL-3.0-or-later).
//!
//! Летящий выстрел — сущность с `Position` и `ShotFlight` (id, владелец,
//! стрелок, цель, скорость, начало, дальность, запас хода в тактах).
//! Каждый такт логики (`ShotSystem.processTick`) выстрел делает один ход:
//! проверяет дальность, перемещается шагами не больше четверти тайла, ищет
//! существо на пути, наносит урон по `DamageType`, оставляет дочерние
//! выстрелы (`shot_data`) при попадании в существо/стену, смерти или
//! истечении и исчезает по флагам `DIE_WHEN_HIT_*`/`DIE_OVER_TIME`. Урон
//! копится в `Damage` и применяется ближайшим `HealthSystem`, как в Java.
//!
//! Эффекты (`GameEventService.emitEffect`) не перенесены (U34). Обработка
//! по `ShotProcessType` (`ShotsController.process`) подключена для
//! `CREATE_CREATURE`, `CREATE_OBJECT`, `MODIFY_HEALTH`, `MODIFY_ARMOUR`,
//! `TURNCOAT`, `DRAIN`, `INSTANTANEOUS_HIT`, `SUMMON_REAPER`, `RAISE_DEAD`,
//! `POSSESS_CREATURE`, `FREEZE`, `POISON_SPIT`, `INVISIBLE`,
//! `INVUNERABLE`, `ALARM`, `TREMOR`, `INFERNO`, `WIND`, `LIGHTNING`,
//! `CHICKEN`, `SIGHT_OF_EVIL` и пустого `FEAR` — все процессоры Java
//! подключены; неописанные типы остаются no-op, как у Java (warning в лог).
//! Дочерние выстрелы поддерживаются, если id есть в каталоге `Shots.kwd`.
//! Вода/лава: Java `ShotSystem` их в логике не обрабатывает — флаги
//! `HIT_WATER`/`HIT_LAVA` только для вида (`ShotFlightControl`), выстрел
//! летит над водой/лавой дальше и не умирает на таком тайле.

use ok_assets::kwd::catalog::object_flag;
use ok_assets::kwd::catalog2::{
    shot_flag, shot_process_flag, Shot, ShotAttackCategory, ShotCollideType,
    ShotDamageType, ShotProcessType,
};
use ok_assets::kwd::creatures::{creature_flag, creature_flag3};
use ok_assets::kwd::variables::MiscType;
use ok_assets::kwd::terrain::terrain_flag;
use ok_assets::kwd::KwdFile;

use super::{
    GameEvent, GameEventEntity, GameEventType, ThingFlag, World, WorldCreatureId, WorldDoorId,
    WorldObjectId, NEUTRAL_PLAYER_ID,
};
use crate::movement::position_tile;

/// `ShotFlightRules.MAX_STEP`: шаг не больше четверти тайла.
const MAX_STEP: f32 = 0.25;
/// `ShotFlightRules.MAX_STEPS`.
const MAX_STEPS: i32 = 16;

/// Порт `ShotFlight.shooter`: выстрел выпущен существом или ловушкой.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShotSource {
    Creature(WorldCreatureId),
    Trap(usize),
    Door(super::WorldDoorId),
}

/// Порт `Position` + `ShotFlight` летящего выстрела.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct WorldShot {
    /// Identity and spawn time for the rendered model/trail only.
    pub render_id: u64,
    pub rendered_since: f64,
    pub shot_id: u8,
    pub owner_id: u8,
    /// `ShotFlight.shooter`; `None` — выстрел без стрелка (заклинание).
    pub shooter: Option<ShotSource>,
    /// `ShotFlight.target`: существо, в которое целились.
    pub target: Option<WorldCreatureId>,
    pub(super) target_trap: Option<usize>,
    pub shot_data1: i32,
    pub shot_data2: i32,
    /// `ShotFlight.velocity`: тайлов за ход.
    pub velocity: [f32; 3],
    /// `ShotFlight.start`.
    pub start: [f32; 3],
    /// `ShotFlight.maxRange`: 0 — без ограничения.
    pub max_range: f32,
    /// `ShotFlight.health`: сколько ходов осталось.
    pub health: i32,
    /// `Position.position`.
    pub position: [f32; 3],
    /// `Position.rotation` (`FastMath.atan2(velocity.x, velocity.z)`).
    pub rotation: f32,
}

/// Short-lived view-only entity, as in Java ShotEntityFactory. This never
/// enters flight, hit detection, damage, or tracking a target.
#[derive(Debug, Clone, Copy)]
pub struct WorldShotVisual {
    pub shot_id: u8,
    pub position: [f32; 3],
    pub rendered_since: f64,
    expires: f64,
}

/// Порт сущности `Alarm`: тревога хранителя на `ALARM_DURATION` секунд
/// (`DecaySystem` снимает по сроку).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct WorldAlarm {
    pub player_id: u8,
    pub position: [f32; 3],
    pub expires_at: f64,
}

/// Порт компонента `Tremor`: дрожание земли с `start_time` до `end_time`
/// в радиусе `radius` тайлов от `centre` (`TremorSystem`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct WorldTremor {
    pub centre: (u16, u16),
    pub radius: i32,
    pub start_time: f64,
    pub end_time: f64,
}

/// Порт сущности с `InfernoArea`: горящая зона Инферно (`InfernoSystem`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct WorldInferno {
    pub position: [f32; 3],
    pub damage: i32,
    pub radius: i32,
    pub burns: u32,
    pub expires_at: f64,
}

/// `ShotsController.ALARM_DURATION`: срок жизни тревоги в секундах.
const ALARM_DURATION: f64 = 50.0;
/// `ShotsController.ON_FIRE_TICKS`: срок горения существа в игровых тиках.
const ON_FIRE_TICKS: f64 = 10.0;
/// `TremorSystem.MAX_RADIUS` в тайлах.
const TREMOR_MAX_RADIUS: i32 = 5;
/// `TremorSystem.MAX_TREMORS`: одновременных дрожаний не больше восьми.
const TREMOR_MAX: usize = 8;
/// `TremorSystem.AROUND`: тайлы вокруг, по часовой от севера, свой — последним.
const TREMOR_AROUND: [(i32, i32); 9] = [
    (0, -1), (1, -1), (1, 0), (1, 1), (0, 1), (-1, 1), (-1, 0), (-1, -1), (0, 0),
];
/// `WindShotProcessor.SPIN`: оборот существа в центре ветра за ход.
const WIND_SPIN: f32 = core::f32::consts::TAU * 0.75;

/// `ShotsController.RAISE_DEAD_EFFECT_ID`: эффект «Prisoner to Skel Effect».
const RAISE_DEAD_EFFECT_ID: u16 = 324;

/// Вещь, которую выстрел коснулся в полёте (`ShotSystem.findThingHit`):
/// существо или ловушка врага. Объекты и двери `isHit` в Java не берёт:
/// не-существо без `TrapViewState` отбрасывается в `isTrapHit`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ShotHitThing {
    Creature(WorldCreatureId),
    Trap(usize),
}

/// Точка попадания площадного урона (`EntityId` в Java).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum AreaTarget {
    Creature(WorldCreatureId),
    Object(WorldObjectId),
    Door(WorldDoorId),
    Trap(usize),
}

use super::SpellEntity;

impl World {
    /// Порт `ShotSystem.processTick`: один ход каждого выстрела. Новые
    /// дочерние выстрелы вступают в игру со следующего такта, как
    /// `EntitySet.applyChanges()` в Java.
    pub fn tick_shots(&mut self, kwd: &KwdFile, _tpf: f32) {
        let now = self.game_time();
        self.shot_visuals.retain(|visual| visual.expires > now);
        let shots = std::mem::take(&mut self.shots);
        for shot in shots {
            if let Some(shot) = self.process_shot(kwd, shot) {
                self.shots.push(shot);
            }
        }
    }

    /// Порт `ShotsController.addShot`.
    pub fn add_shot(&mut self, mut shot: WorldShot) {
        self.next_shot_render_id = self.next_shot_render_id.wrapping_add(1);
        shot.render_id = self.next_shot_render_id;
        shot.rendered_since = self.game_time();
        self.shots.push(shot);
    }

    pub fn shot_visuals(&self) -> &[WorldShotVisual] {
        &self.shot_visuals
    }

    /// Порт `ShotsController.fireShot`: летящий выстрел к цели. `false`, если
    /// выстрел не летает или у цели нет позиции — тогда вызывающий делает
    /// мгновенный выстрел. Условие полёта зависит от стрелка (Java
    /// `fireShot` + `ShotFlightRules.isFlying`): выстрел существа летит при
    /// скорости > 0 или процессе `INSTANTANEOUS_HIT` (без требования
    /// `MOVE_TOWARDS_TARGET`); выстрел ловушки/прочего — только с
    /// `MOVE_TOWARDS_TARGET` и скоростью > 0.
    #[allow(clippy::too_many_arguments)]
    pub fn fire_shot(
        &mut self,
        kwd: &KwdFile,
        shot_id: u8,
        shot_data1: i32,
        shot_data2: i32,
        owner_id: u8,
        position: [f32; 3],
        target: Option<WorldCreatureId>,
        shooter: Option<ShotSource>,
        max_range: f32,
    ) -> bool {
        self.fire_shot_at(kwd, shot_id, shot_data1, shot_data2, owner_id, position, target, None, shooter, max_range)
    }

    pub(super) fn trap_shot_position(&self, index: usize) -> Option<[f32; 3]> {
        let point = self.trap_position_tile(index)?;
        Some([f32::from(point.0), super::FLOOR_HEIGHT, f32::from(point.1)])
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn fire_shot_at(
        &mut self,
        kwd: &KwdFile,
        shot_id: u8,
        shot_data1: i32,
        shot_data2: i32,
        owner_id: u8,
        position: [f32; 3],
        target: Option<WorldCreatureId>,
        target_trap: Option<usize>,
        shooter: Option<ShotSource>,
        max_range: f32,
    ) -> bool {
        let Some(definition) = kwd.shots.as_ref().and_then(|shots| shots.get(&shot_id)) else {
            return false;
        };
        let target_position = if let Some(trap) = target_trap {
            self.trap_shot_position(trap)
        } else {
            self.shot_aim_point(target)
        };
        // `creatureShot`: стрелок — живое существо мира (`CreatureComponent`
        // на сущности стрелка в Java).
        let creature_shooter = matches!(shooter, Some(ShotSource::Creature(id))
            if self.creature(id).is_some_and(|creature| !creature.removed));
        let flying = if creature_shooter {
            definition.speed > 0.0
                || definition.parsed_process_type() == Some(ShotProcessType::InstantaneousHit)
        } else {
            definition.flags & shot_flag::MOVE_TOWARDS_TARGET != 0 && definition.speed > 0.0
        };
        if !flying || target_position.is_none() {
            return false;
        }
        let velocity = shot_aim(position, target_position.unwrap(), definition.speed);
        self.add_shot(WorldShot {
            render_id: 0,
            rendered_since: 0.0,
            shot_id,
            owner_id,
            shooter,
            target,
            target_trap,
            shot_data1,
            shot_data2,
            velocity,
            start: position,
            max_range,
            health: i32::from(definition.health),
            position,
            rotation: velocity[0].atan2(velocity[2]),
        });
        true
    }

    /// Порт `ShotsController.createShot`: мгновенный выстрел (`Pressure`/
    /// `Trigger` ловушки, заклинания хранителя) — урон и `process` сразу,
    /// без летящей сущности.
    #[allow(clippy::too_many_arguments)]
    pub fn create_shot(
        &mut self,
        kwd: &KwdFile,
        shot_id: u8,
        shot_data1: i32,
        shot_data2: i32,
        owner_id: u8,
        position: [f32; 3],
        target: Option<WorldCreatureId>,
        shooter: Option<ShotSource>,
    ) -> bool {
        self.create_shot_at(kwd, shot_id, shot_data1, shot_data2, owner_id, position, target, None, shooter)
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn create_shot_at(
        &mut self,
        kwd: &KwdFile,
        shot_id: u8,
        shot_data1: i32,
        shot_data2: i32,
        owner_id: u8,
        position: [f32; 3],
        target: Option<WorldCreatureId>,
        target_trap: Option<usize>,
        shooter: Option<ShotSource>,
    ) -> bool {
        let entity = target.map(SpellEntity::Creature).or_else(|| target_trap.map(SpellEntity::Trap));
        self.create_addressed_shot(kwd, shot_id, shot_data1, shot_data2, owner_id, position, entity, shooter)
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn create_addressed_shot(
        &mut self, kwd: &KwdFile, shot_id: u8, shot_data1: i32, shot_data2: i32, owner_id: u8,
        position: [f32; 3], entity: Option<SpellEntity>, shooter: Option<ShotSource>,
    ) -> bool {
        let target = match entity { Some(SpellEntity::Creature(id)) => Some(id), _ => None };
        let target_trap = match entity { Some(SpellEntity::Trap(id)) => Some(id), _ => None };
        let Some(definition) = kwd.shots.as_ref().and_then(|shots| shots.get(&shot_id)) else {
            return false;
        };
        // Выстрел существа по цели не обрабатывается здесь: ближний бой
        // наносит урон сам, иначе он был бы двойным.
        if matches!(shooter, Some(ShotSource::Creature(_)))
            && definition.collide_type != ShotCollideType::OwnCreatures.value()
        {
            return false;
        }
        let shot = WorldShot {
            render_id: 0,
            rendered_since: 0.0,
            shot_id,
            owner_id,
            shooter,
            target,
            target_trap,
            shot_data1,
            shot_data2,
            velocity: [0.0; 3],
            start: position,
            max_range: 0.0,
            health: i32::from(definition.health),
            position,
            rotation: 0.0,
        };
        // `ShotsController.createShot`: `notifyShotHit` до урона.
        if let Some(id) = target {
            self.notify_shot_hit(kwd, shot_id, id);
        } else if let Some(entity) = entity {
            self.notify_noncreature_shot_hit(kwd, shot_id, entity);
        }
        if let Some(entity) = entity.filter(|e| !matches!(e, SpellEntity::Creature(_))) {
            if definition.parsed_damage_type() == Some(ShotDamageType::HitThing) {
                self.damage_spell_entity(entity, shot_data1);
            }
        } else {
            self.shot_hit_thing_damage(kwd, definition, &shot, target.map(ShotHitThing::Creature), false);
        }
        self.shot_damage_area(kwd, definition, &shot);
        self.shot_process_addressed(kwd, &shot, entity);
        true
    }

    fn damage_spell_entity(&mut self, entity: SpellEntity, amount: i32) {
        match entity {
            SpellEntity::Creature(id) => self.set_damage(id, amount),
            SpellEntity::Object(id) => { self.damage_object(id, amount); }
            SpellEntity::Door(id) => { self.damage_door(id, amount); }
            SpellEntity::Trap(index) => self.damage_positioned_trap(index, amount),
            // The visual pile has no Health component.
            SpellEntity::StoredGold { .. } => {}
        }
    }

    fn notify_noncreature_shot_hit(&mut self, kwd: &KwdFile, shot_id: u8, entity: SpellEntity) {
        let Some(pos) = self.spell_entity_position(entity) else { return };
        let (kind, id, attached, mat) = match entity {
            SpellEntity::Object(id) => {
                let t = self.object(id).unwrap().object_id;
                (ThingFlag::Object, t, Some(GameEventEntity::Object(id)), kwd.objects.as_ref().and_then(|defs| defs.get(&t)).map(|def| def.material))
            }
            SpellEntity::Door(id) => {
                let t = self.door(id).unwrap().door_id;
                (ThingFlag::Door, t, Some(GameEventEntity::Door(id)), kwd.doors.as_ref().and_then(|defs| defs.get(&t)).map(|def| def.material))
            }
            SpellEntity::Trap(index) => {
                let t = self.traps[index].trap_id;
                (ThingFlag::Trap, t, None, kwd.traps.as_ref().and_then(|defs| defs.get(&t)).map(|def| def.material))
            }
            SpellEntity::StoredGold { .. } => {
                let t = super::STORED_GOLD_OBJECT_ID;
                (ThingFlag::Object, t, None, kwd.objects.as_ref().and_then(|defs| defs.get(&t)).map(|def| def.material))
            }
            SpellEntity::Creature(_) => return,
        };
        let mut e = GameEvent::new(GameEventType::ShotHit).at_position(pos);
        e.subject_kind = Some(ThingFlag::Shot);
        e.subject_id = i32::from(shot_id);
        e.target_kind = Some(kind);
        e.target_id = i32::from(id);
        e.entity = attached;
        e.target_material = mat;
        self.emit_game_event(e);
    }

    /// The wall furniture can be a training spell's direct target. Just
    /// like createShot, reject creature casts with a non-friendly collide
    /// type; this path does not start projectile flight.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn create_training_shot_on_object(
        &mut self,
        kwd: &KwdFile,
        shot_id: u8,
        shot_data1: i32,
        shot_data2: i32,
        owner_id: u8,
        position: [f32; 3],
        caster: WorldCreatureId,
        target: WorldObjectId,
    ) {
        let Some(definition) = kwd.shots.as_ref().and_then(|shots| shots.get(&shot_id)) else {
            return;
        };
        if definition.collide_type != ShotCollideType::OwnCreatures.value() {
            return;
        }
        let Some(object) = self.object(target) else { return };
        let mut event = GameEvent::new(GameEventType::ShotHit);
        event.subject_kind = Some(ThingFlag::Shot);
        event.subject_id = i32::from(shot_id);
        event.target_kind = Some(ThingFlag::Object);
        event.target_id = i32::from(object.object_id);
        event.target_material = kwd.objects.as_ref()
            .and_then(|objects| objects.get(&object.object_id)).map(|object| object.material);
        event.entity = Some(GameEventEntity::Object(target));
        let event = event.at_position(object.position);
        self.emit_game_event(event);

        if definition.parsed_damage_type() == Some(ShotDamageType::HitThing) {
            self.damage_object(target, shot_data1);
        }
        let shot = WorldShot {
            render_id: 0,
            rendered_since: 0.0,
            shot_id,
            owner_id,
            shooter: Some(ShotSource::Creature(caster)),
            target: None,
            target_trap: None,
            shot_data1,
            shot_data2,
            velocity: [0.0; 3],
            start: position,
            max_range: 0.0,
            health: i32::from(definition.health),
            position,
            rotation: 0.0,
        };
        self.shot_damage_area(kwd, definition, &shot);
        self.shot_process(kwd, &shot, None);
    }

    /// Порт `ShotsController.process` (процессоры `Shot.ProcessType`):
    /// параллельно с Java подключены процессоры, опирающиеся на
    /// существующие системы мира; остальные — no-op (см. заголовок).
    fn shot_process(&mut self, kwd: &KwdFile, shot: &WorldShot, target: Option<WorldCreatureId>) {
        self.shot_process_addressed(kwd, shot, target.map(SpellEntity::Creature));
    }

    fn shot_process_addressed(&mut self, kwd: &KwdFile, shot: &WorldShot, entity: Option<SpellEntity>) {
        let target = match entity { Some(SpellEntity::Creature(id)) => Some(id), _ => None };
        let Some(definition) = kwd.shots.as_ref().and_then(|shots| shots.get(&shot.shot_id)) else {
            return;
        };
        match definition.parsed_process_type() {
            Some(ShotProcessType::CreateCreature) => {
                // `spawnCreature(..., CONJURE)`: падение с `DROP_HEIGHT`.
                for _ in 0..shot.shot_data2 {
                    if let Some(id) = self.spawn_creature(
                        kwd,
                        shot.shot_data1 as i16,
                        shot.owner_id,
                        [shot.position[0], shot.position[2]],
                        1,
                        super::creatures::SpawnKind::Conjure,
                    ) {
                        let creature = &mut self.creatures[id.0];
                        creature.fall = Some(super::creatures::CreatureFall {
                            fall_type: super::creatures::FallType::Conjured,
                            height: super::creatures::DROP_HEIGHT,
                        });
                        creature.falling = true;
                    }
                }
            }
            Some(ShotProcessType::CreateObject) => {
                if Self::is_call_to_arms_shot(kwd, shot.shot_id, shot.shot_data1) {
                    self.raise_call_to_arms(kwd, shot.owner_id,
                        [shot.position[0], shot.position[2]], self.game_time);
                    return;
                }
                let object_id = shot.shot_data1 as u8;
                let gold = kwd
                    .objects
                    .as_ref()
                    .and_then(|objects| objects.get(&object_id))
                    .is_some_and(|object| object.flags & object_flag::OBJECT_TYPE_GOLD != 0);
                if kwd
                    .objects
                    .as_ref()
                    .is_some_and(|objects| objects.contains_key(&object_id))
                {
                    // Java `CREATE_OBJECT` золото: `vectorToPoint(позиция)`
                    // (`Math.round`) — куча ставится на целые координаты
                    // тайла, а не на дробную точку выстрела.
                    let (object_x, object_z) = if gold {
                        position_tile([shot.position[0], shot.position[2]]).map_or(
                            (shot.position[0], shot.position[2]),
                            |(x, z)| (f32::from(x), f32::from(z)),
                        )
                    } else {
                        (shot.position[0], shot.position[2])
                    };
                    self.push_object(super::WorldObject {
                        object_id,
                        owner_id: shot.owner_id,
                        position: [
                            object_x,
                            super::object_position_y(object_id),
                            object_z,
                        ],
                        rotation: 0.0,
                        additional_mesh: None,
                        // Java generic-ветка: `Spellbook(null, null)` —
                        // инертна; Rust-библиотечной сущности не создаём.
                        library_item: None,
                        loose_gold: gold.then_some(shot.shot_data2),
                        loose_gold_max: None,
                        health: super::object_health(kwd, object_id),
                        damage: 0,
                        regeneration: super::object_regeneration(kwd, object_id),
                        regeneration_time: None,
                        decay: None,
                    });
                }
            }
            Some(ShotProcessType::ModifyHealth) => {
                if let Some(entity) = entity {
                    self.damage_spell_entity(entity, shot.shot_data1.wrapping_neg());
                }
            }
            Some(ShotProcessType::Turncoat) => {
                if let Some(target) = target {
                    self.turncoat_creature(target, shot.owner_id, f64::from(shot.shot_data1));
                }
            }
            Some(ShotProcessType::Drain) => {
                if let (Some(target), Some(ShotSource::Creature(shooter))) = (target, shot.shooter) {
                    let amounts = (
                        self.creature(target).and_then(|creature| creature.health),
                        self.creature(shooter).and_then(|creature| creature.health),
                    );
                    if let (Some(target_health), Some(shooter_health)) = amounts {
                        let amount = (shooter_health.maximum.wrapping_mul(shot.shot_data1) / 100)
                            .min(target_health.current);
                        // Статический `setDamage` в Java: неуязвимость не спасает.
                        self.creatures[target.0].add_damage(amount);
                        self.creatures[shooter.0].add_damage(-amount);
                    }
                }
            }
            Some(ShotProcessType::Freeze) => {
                // Порт `ShotsController.freeze` + `FreezeSystem` при добавлении:
                // уже замороженного и Рогатого жнеца не берём; задача снята,
                // существо остановлено и оглушено до оттаивания.
                if let Some(target) = target {
                    let horny = self.creature(target).is_some_and(|creature| {
                        kwd.creatures
                            .as_ref()
                            .and_then(|defs| defs.get(&creature.creature_id))
                            .is_some_and(|def| def.has_flag(creature_flag::IS_HORNY))
                    });
                    // Java creates Frozen even while CreatureAi is absent.
                    // Only the state transition waits for that component.
                    let valid = !horny && self.creature(target)
                        .is_some_and(|creature| !creature.removed && creature.frozen.is_none());
                    if valid {
                        self.creatures[target.0].frozen = Some(super::creatures::Frozen {
                            start_time: self.game_time,
                            duration: f64::from(shot.shot_data1),
                            applied_to_ai: false,
                        });
                        self.apply_frozen_to_ai(target, self.game_time);
                    }
                }
            }
            Some(ShotProcessType::PoisonSpit) => {
                // Порт `ShotsController.poison`: умирающее (без сознания)
                // существо не отравляется, новое отравление начинает заново.
                if let Some(target) = target {
                    let valid = self.creature(target).is_some_and(|creature| {
                        !creature.removed && creature.condition == super::CreatureCondition::Mobile
                    });
                    if valid {
                        self.creatures[target.0].poisoned = Some(super::creatures::Poisoned {
                            ticks_left: shot.shot_data1,
                            damage: shot.shot_data2,
                        });
                    }
                }
            }
            Some(ShotProcessType::ModifyArmour) => {
                // `Armour(gameTime + shotData1 / ticksPerSec)` — data1 в игровых тиках.
                if let Some(target) = target {
                    if self.creature(target).is_some() {
                        let ticks_per_second =
                            f64::from(kwd.level.as_ref().map_or(0, |level| level.ticks_per_sec));
                        self.creatures[target.0].armour =
                            Some(self.game_time + f64::from(shot.shot_data1) / ticks_per_second);
                    }
                }
            }
            Some(ShotProcessType::Invisible) => {
                if let Some(target) = target {
                    if self.creature(target).is_some() {
                        self.creatures[target.0].invisible =
                            Some(self.game_time + f64::from(shot.shot_data1));
                    }
                }
            }
            Some(ShotProcessType::Invunerable) => {
                if let Some(target) = target {
                    if self.creature(target).is_some() {
                        self.creatures[target.0].invulnerable =
                            Some(self.game_time + f64::from(shot.shot_data1));
                    }
                }
            }
            Some(ShotProcessType::InstantaneousHit) => {
                if definition.death_shot_id != 0 {
                    self.create_addressed_shot(
                        kwd,
                        definition.death_shot_id,
                        shot.shot_data1,
                        shot.shot_data2,
                        shot.owner_id,
                        shot.position,
                        entity,
                        None,
                    );
                }
            }
            Some(ShotProcessType::SummonReaper) => {
                // Порт `ReaperSummoner.summon`.
                let reaper_id = kwd.creatures.as_ref().and_then(|defs| {
                    defs.iter()
                        .find(|(_, def)| def.has_flag(creature_flag::IS_HORNY))
                        .map(|(&id, _)| id)
                });
                if let Some(reaper_id) = reaper_id {
                    let timed = shot.shot_data1 > 0;
                    let level = if timed {
                        kwd.level
                            .as_ref()
                            .and_then(|level| level.one_shot_horny_lev)
                            .unwrap_or(0)
                            .max(1)
                    } else {
                        10 // `ReaperSummoner.SPELL_REAPER_LEVEL`
                    };
                    let mana_drain = if timed {
                        0
                    } else {
                        kwd.get_keeper_spells()
                            .into_iter()
                            .find(|spell| spell.shot_type_id == shot.shot_id && spell.shot_data1 == 0)
                            .map_or(0, |spell| i32::from(spell.mana_drain))
                    };
                    if let Some(id) = self.spawn_creature(
                        kwd,
                        reaper_id,
                        shot.owner_id,
                        [shot.position[0], shot.position[2]],
                        level,
                        super::creatures::SpawnKind::Conjure,
                    ) {
                        let creature = &mut self.creatures[id.0];
                        creature.fall = Some(super::creatures::CreatureFall {
                            fall_type: super::creatures::FallType::Conjured,
                            height: super::creatures::DROP_HEIGHT,
                        });
                        creature.falling = true;
                        let now = self.game_time;
                        self.summon_reaper(
                            id,
                            now,
                            if timed { f64::from(shot.shot_data1) } else { 0.0 },
                            mana_drain,
                        );
                    }
                }
            }
            Some(ShotProcessType::RaiseDead) => {
                // Порт `raiseDead` + `turnCreatureIntoAnother`: трупы на
                // тайле цели заменяются новым существом у того же места,
                // эффект 324 эмитится у каждого тела, а триггер и
                // идентичность прежнего существа переходят к новому.
                if let Some(pos) = entity.and_then(|target| self.spell_entity_position(target)) {
                    if let Some(tile) = position_tile([pos[0], pos[2]])
                    {
                        let bodies: Vec<WorldCreatureId> = self
                            .creatures()
                            .filter(|(_, creature)| {
                                creature.condition == super::CreatureCondition::Dead
                                    && position_tile(creature.pose.position) == Some(tile)
                            })
                            .map(|(id, _)| id)
                            .collect();
                        for id in bodies {
                            let [x, z] = self.creatures[id.0].pose.position;
                            // `emitEffect(RAISE_DEAD_EFFECT_ID, позиция тела, 0)`.
                            self.emit_shot_effect(
                                RAISE_DEAD_EFFECT_ID,
                                [x, super::FLOOR_HEIGHT, z],
                            );
                            self.turn_creature_into_another(
                                kwd, id, shot.owner_id, shot.shot_data1 as i16,
                            );
                        }
                    }
                }
            }
            Some(ShotProcessType::PossessCreature) => {
                // Порт `startPossession`: цена маны, снятие маршрута и
                // задач, `CreatureAi` отсутствует (`ai_state = None`).
                if let Some(target) = target {
                    let valid = self.creature(target).is_some_and(|creature| {
                        !creature.removed && creature.possessed_movement.is_none()
                    });
                    if valid {
                        let drain = self.possession_mana_drain(kwd, target);
                        if self.start_possession_mana(target, drain) {
                            if let Some(keeper) = self.keeper_mut(shot.owner_id) {
                                keeper.set_possession(true);
                            }
                            self.gold_work.remove(&target);
                            let creature = &mut self.creatures[target.0];
                            creature.stop_navigation();
                            creature.research_work = None;
                            creature.train_work = None;
                            creature.manufacture_work = None;
                            creature.haul_work = None;
                            creature.gamble_work = None;
                            creature.collect_work = None;
                            creature.torture_work = None;
                            creature.training_task = false;
                            creature.training_started = false;
                            creature.eat_work = None;
                            creature.lair_work = None;
                            creature.mood_work = None;
                            creature.pay_work = None;
                            // Молитва и ответ на Призыв к оружию вселением
                            // снимаются, как и остальные задачи/цели.
                            creature.pray_work = None;
                            creature.call_to_arms = None;
                            creature.dig_work = None;
                            creature.ai_state = None;
                            creature.possessed_movement = Some(
                                super::creatures::PossessedMovement::new(
                                    [0.0, 0.0],
                                    creature.pose.rotation,
                                    0.0,
                                ),
                            );
                        }
                    }
                }
            }
            Some(ShotProcessType::Alarm) => {
                // Порт `ShotsController.raiseAlarm`: одна тревога на хранителя.
                if !self.alarms.iter().any(|alarm| alarm.player_id == shot.owner_id) {
                    self.alarms.push(WorldAlarm {
                        player_id: shot.owner_id,
                        position: shot.position,
                        expires_at: self.game_time + ALARM_DURATION,
                    });
                    self.emit_game_event(
                        GameEvent::new(GameEventType::AlarmRaised).to_player(shot.owner_id),
                    );
                }
            }
            Some(ShotProcessType::Tremor) => {
                // Порт процессора `TREMOR`: сущность дрожания на shotData1 секунд.
                if let Some(tile) = position_tile([shot.position[0], shot.position[2]]) {
                    self.tremors.push(WorldTremor {
                        centre: tile,
                        radius: shot.shot_data2,
                        start_time: self.game_time,
                        end_time: self.game_time + f64::from(shot.shot_data1),
                    });
                }
            }
            Some(ShotProcessType::Inferno) => {
                // Порт `InfernoShotProcessor`: огонь на `health` тиков выстрела.
                let ticks_per_second =
                    f64::from(kwd.level.as_ref().map_or(0, |level| level.ticks_per_sec));
                self.infernos.push(WorldInferno {
                    position: shot.position,
                    damage: shot.shot_data1,
                    radius: shot.shot_data2,
                    burns: 0,
                    expires_at: self.game_time + f64::from(definition.health) / ticks_per_second,
                });
                // Видимая сущность `ShotEntityFactory` в порте — эмит её
                // эффектов создания в точке выстрела.
                self.emit_shot_visual_effects(definition, shot.position);
            }
            Some(ShotProcessType::Wind) => {
                // Порт `WindShotProcessor`: крутит существ в радиусе
                // `shotData1`, сбивает с ног, чужим наносит процент урона.
                let radius = shot.shot_data1;
                if radius > 0 {
                    if let Some((cx, cy)) = position_tile([shot.position[0], shot.position[2]]) {
                        let x0 = (i32::from(cx) - radius).max(0);
                        let x1 = (i32::from(cx) + radius).min(i32::from(self.width));
                        let y0 = (i32::from(cy) - radius).max(0);
                        let y1 = (i32::from(cy) + radius).min(i32::from(self.height));
                        let shooter = match shot.shooter {
                            Some(ShotSource::Creature(id)) => Some(id),
                            _ => None,
                        };
                        let mut blown = Vec::new();
                        for (id, creature) in self.creatures() {
                            let Some(tile) = position_tile(creature.pose.position) else {
                                continue;
                            };
                            if Some(id) == shooter
                                || creature.hand_carried()
                                || !(x0..x1).contains(&i32::from(tile.0))
                                || !(y0..y1).contains(&i32::from(tile.1))
                                || creature.health.is_none()
                            {
                                continue;
                            }
                            let dx = creature.pose.position[0] - shot.position[0];
                            let dz = creature.pose.position[1] - shot.position[2];
                            let distance = (dx * dx + dz * dz).sqrt();
                            if distance < radius as f32 {
                                blown.push((id, distance));
                            }
                        }
                        for (id, distance) in blown {
                            let spin = WIND_SPIN * radius as f32 / (distance + radius as f32);
                            self.creatures[id.0].pose.rotation -= spin;
                            if shot.shot_data2 > 0
                                && self.creatures[id.0].owner_id != shot.owner_id
                            {
                                let hp = kwd
                                    .creatures
                                    .as_ref()
                                    .and_then(|defs| {
                                        defs.get(&self.creatures[id.0].creature_id)
                                    })
                                    .map_or(0, |def| def.attributes.hp);
                                let damage = ((hp as f32 * (distance + radius as f32)
                                    / (radius * 2) as f32)
                                    as i32)
                                    * shot.shot_data2
                                    / 100;
                                self.creatures[id.0].add_damage(damage);
                            }
                            self.knock_down(kwd, id);
                        }
                    }
                }
            }
            Some(ShotProcessType::Lightning) => {
                // Порт `LightningShotProcessor`: урон как есть (вдвое на
                // воде), иммунных не трогает, сбивает с ног не вселённых,
                // не пленников и не Рогатого жнеца. Болт для вида — эмит
                // эффектов сущности `ShotEntityFactory` у цели.
                if let Some(target) = target {
                    let strike = self.creature(target).map(|creature| {
                        let def = kwd
                            .creatures
                            .as_ref()
                            .and_then(|defs| defs.get(&creature.creature_id));
                        let immune = def.is_some_and(|def| {
                            def.flags3 & creature_flag3::IS_IMMUNE_TO_LIGHTNING != 0
                        });
                        let horny = def.is_some_and(|def| def.has_flag(creature_flag::IS_HORNY));
                        let on_water = position_tile(creature.pose.position).is_some_and(|tile| {
                            self.tile(tile.0, tile.1)
                                .and_then(|tile| self.terrain(kwd, tile))
                                .is_some_and(|terrain| terrain.has_flag(terrain_flag::WATER))
                        });
                        let possessed = creature.possessed_movement.is_some();
                        let imprisoned = creature.imprisoned;
                        (immune, horny, on_water, possessed, imprisoned)
                    });
                    if let Some((immune, horny, on_water, possessed, imprisoned)) = strike {
                        if !immune {
                            let damage = if on_water {
                                shot.shot_data1.wrapping_mul(2)
                            } else {
                                shot.shot_data1
                            };
                            self.creatures[target.0].add_damage(damage);
                            if !possessed && !imprisoned && !horny {
                                self.knock_down(kwd, target);
                            }
                        }
                    }
                    // Видимая сущность `ShotEntityFactory` в порте — эмит её
                    // эффектов в точке, где стоит цель.
                    if let Some(position) = self.creature(target).map(|creature| creature.position()) {
                        self.emit_shot_visual_effects(definition, position);
                    }
                } else if let Some(entity) = entity {
                    if let Some(pos) = self.spell_entity_position(entity) {
                        let water = position_tile([pos[0], pos[2]]).and_then(|p| self.tile(p.0, p.1))
                            .and_then(|tile| self.terrain(kwd, tile))
                            .is_some_and(|t| t.has_flag(terrain_flag::WATER));
                        self.damage_spell_entity(entity, if water { shot.shot_data1.wrapping_mul(2) } else { shot.shot_data1 });
                        self.emit_shot_visual_effects(definition, pos);
                    }
                }
            }
            Some(ShotProcessType::Chicken) => {
                // Порт `CreatureController.turnIntoChicken(shotData1)`:
                // иммунных и занятых непрерываемыми состояниями не трогает.
                // Прерываемые состояния — `CHICKEN_INTERRUPTIBLE_STATES`
                // Java: IDLE, WANDER (в порте — `Idle` с навигацией), WORK,
                // FIGHT, FOLLOW, FLEE, SLEEPING, MELEE_ATTACK, CAST_SPELL,
                // EATING, CHICKEN; `None` порта — доинициализированный
                // автомат, как IDLE после спавна.
                if let Some(target) = target {
                    let turn = self.creature(target).is_some_and(|creature| {
                        !creature.removed
                            && creature.possessed_movement.is_none()
                            && !kwd.creatures
                                .as_ref()
                                .and_then(|defs| defs.get(&creature.creature_id))
                                .is_some_and(|def| def.has_flag(creature_flag::IS_IMMUNE_TO_CHICKEN))
                            && matches!(
                                creature.ai_state,
                                None | Some(
                                    super::AiState::Idle
                                        | super::AiState::Work
                                        | super::AiState::Eating
                                        | super::AiState::Sleeping
                                        | super::AiState::Fight
                                        | super::AiState::Follow
                                        | super::AiState::Flee
                                        | super::AiState::MeleeAttack
                                        | super::AiState::CastSpell
                                        | super::AiState::Chicken
                                )
                            )
                    });
                    if turn {
                        self.gold_work.remove(&target);
                        let creature = &mut self.creatures[target.0];
                        creature.exit_state();
                        // Ветка `CAST_SPELL.exit` в `health.rs` не чистит
                        // отложенный каст: курица его отменяет здесь, иначе
                        // устаревшее ожидание выстрелит уже из курицы.
                        creature.cast_pending = None;
                        creature.clear_tasks();
                        creature.stop_navigation();
                        creature.ai_state = Some(super::AiState::Chicken);
                        creature.state_started_at = self.game_time;
                        creature.chicken_end =
                            Some(self.game_time + f64::from(shot.shot_data1));
                    }
                }
            }
            Some(ShotProcessType::SightOfEvil) => {
                // Порт процессора `SIGHT_OF_EVIL`: радиус — shotData1,
                // длительность — здоровье выстрела в игровых тиках.
                if shot.shot_data1 > 0 {
                    if let Some(tile) = position_tile([shot.position[0], shot.position[2]]) {
                        self.reveal_sight_of_evil(
                            tile,
                            shot.shot_data1,
                            i32::from(definition.health),
                            shot.owner_id,
                        );
                    }
                }
            }
            // `FEAR` у Java пуст; остальные процессоры — см. заголовок.
            _ => {}
        }
    }

    /// `DecaySystem`: тревоги с истёкшим `Decay` уходят из мира.
    pub(super) fn tick_alarms(&mut self) {
        self.alarms.retain(|alarm| alarm.expires_at > self.game_time);
    }

    /// Порт `TremorSystem.processTick`: истёкшие дрожания снимаются,
    /// одновременно — не больше `MAX_TREMORS` (новейшие побеждают).
    pub(super) fn tick_tremors(
        &mut self,
        kwd: &KwdFile,
        rng: &mut crate::navigation::JavaRandom,
    ) {
        self.tremors.retain(|tremor| tremor.end_time > self.game_time);
        if self.tremors.len() > TREMOR_MAX {
            self.tremors
                .sort_by(|a, b| a.start_time.total_cmp(&b.start_time));
            let excess = self.tremors.len() - TREMOR_MAX;
            self.tremors.drain(..excess);
        }
        let tremors = self.tremors.clone();
        for tremor in &tremors {
            self.shake_tremor(kwd, tremor, rng);
        }
    }

    fn shake_tremor(
        &mut self,
        kwd: &KwdFile,
        tremor: &WorldTremor,
        rng: &mut crate::navigation::JavaRandom,
    ) {
        let radius = tremor.radius.min(TREMOR_MAX_RADIUS);
        if radius < 0 {
            return;
        }
        let size = radius * 2 + 1;
        let pick = rng.next_int((size * size) as u32) as i32;
        let x = i32::from(tremor.centre.0) + pick % size - size / 2;
        let y = i32::from(tremor.centre.1) + pick / size - size / 2;
        let mut epicentre = None;
        for &(dx, dy) in &TREMOR_AROUND {
            if let (Ok(px), Ok(py)) = (u16::try_from(x + dx), u16::try_from(y + dy)) {
                if self.tile(px, py).is_some_and(|tile| {
                    !self
                        .terrain(kwd, tile)
                        .is_some_and(|terrain| terrain.has_flag(terrain_flag::SOLID))
                }) {
                    epicentre = Some((px, py));
                    break;
                }
            }
        }
        let Some(epicentre) = epicentre else { return };
        let damage_per_tile =
            self.level_variable(MiscType::TremorDamagePerTerrainTilePerSecond.value());
        for &(dx, dy) in &TREMOR_AROUND {
            let (Ok(px), Ok(py)) = (
                u16::try_from(i32::from(epicentre.0) + dx),
                u16::try_from(i32::from(epicentre.1) + dy),
            ) else {
                continue;
            };
            let Some(tile) = self.tile(px, py).cloned() else { continue };
            let Some(terrain) = self.terrain(kwd, &tile).cloned() else { continue };
            let is_wall = terrain.has_flag(terrain_flag::SOLID)
                && terrain.has_flag(terrain_flag::OWNABLE);
            if is_wall && tile.owner_id != NEUTRAL_PLAYER_ID {
                let half = damage_per_tile / 2;
                let amount = if half <= 0 {
                    half
                } else {
                    half + rng.next_int(half as u32) as i32
                };
                self.apply_terrain_damage(kwd, px, py, amount);
            }
        }
    }

    /// Порт `InfernoSystem.processTick`: каждый такт жжёт всех существ
    /// в радиусе (первый ожог — только половина площади); срок — `Decay`.
    pub(super) fn tick_infernos(&mut self, kwd: &KwdFile) {
        self.infernos.retain(|fire| fire.expires_at > self.game_time);
        for index in 0..self.infernos.len() {
            let fire = self.infernos[index];
            let mut reach_squared = (fire.radius * fire.radius) as f32;
            if fire.burns == 0 {
                reach_squared /= 2.0;
            }
            if let Some(centre) = position_tile([fire.position[0], fire.position[2]]) {
                let mut victims = Vec::new();
                for (id, creature) in self.creatures() {
                    if !creature.has_map_position() || creature.health.is_none() {
                        continue;
                    }
                    let Some(tile) = position_tile(creature.pose.position) else {
                        continue;
                    };
                    if (i32::from(tile.0) - i32::from(centre.0)).abs() > fire.radius
                        || (i32::from(tile.1) - i32::from(centre.1)).abs() > fire.radius
                    {
                        continue;
                    }
                    let fireproof = kwd
                        .creatures
                        .as_ref()
                        .and_then(|defs| defs.get(&creature.creature_id))
                        .is_some_and(|def| {
                            (def.has_flag(creature_flag::CAN_WALK_ON_LAVA)
                                && !def.has_flag(creature_flag::CAN_FLY))
                                || def.has_flag(creature_flag::IS_HORNY)
                                || def.has_flag(creature_flag::ONLY_ATTACKABLE_BY_HORNY)
                        });
                    if fireproof {
                        continue;
                    }
                    let dx = creature.pose.position[0] - fire.position[0];
                    let dz = creature.pose.position[1] - fire.position[2];
                    if dx * dx + dz * dz < reach_squared {
                        victims.push(id);
                    }
                }
                for id in victims {
                    self.creatures[id.0].add_damage(fire.damage);
                }
            }
            self.infernos[index].burns += 1;
        }
    }

    /// `ShotsController.notifyShotHit`: `SHOT_HIT` о типе выстрела и типе
    /// цели; в Java `emitAt` кладёт в `targetKind`/`targetId` вид цели
    /// (здесь — существо и его `creatureId`), позиция — цель.
    fn notify_shot_hit(&mut self, kwd: &KwdFile, shot_id: u8, target: WorldCreatureId) {
        let Some(target_type_id) = self.creature_type_id(target) else {
            return;
        };
        let Some(position) = self.creature(target).map(|creature| creature.position()) else {
            return;
        };
        let material = kwd
            .creatures
            .as_ref()
            .and_then(|defs| defs.get(&target_type_id))
            .map(|definition| definition.material);
        let mut event = GameEvent::new(GameEventType::ShotHit);
        event.subject_kind = Some(ThingFlag::Shot);
        event.subject_id = i32::from(shot_id);
        event.target_kind = Some(ThingFlag::Creature);
        event.target_id = i32::from(target_type_id);
        event.target_material = material;
        event.entity = Some(GameEventEntity::Creature(target));
        event = event.at_position(position);
        self.emit_game_event(event);
    }

    /// `ShotSystem.triggerEffect` / `emitEffect`: эффект в очередь мира,
    /// если id не нулевой (0 — эффекта нет).
    fn emit_shot_effect(&mut self, effect_id: u16, position: [f32; 3]) {
        if effect_id != 0 {
            self.emit_generated_effect(effect_id, position, 0.0);
        }
    }

    /// Порт `PlayerEntityViewState.playShotEffects` для видимых сущностей
    /// `ShotEntityFactory` (Lightning/Inferno): эффект создания всегда,
    /// `hitThing`-эффект — при флаге `AT_START` (выстрел бьёт в месте старта).
    fn emit_shot_visual_effects(&mut self, definition: &Shot, position: [f32; 3]) {
        if definition.mesh_resource.is_some() {
            let rendered_since = self.game_time();
            self.shot_visuals.push(WorldShotVisual {
                shot_id: definition.shot_id,
                position,
                rendered_since,
                expires: rendered_since + (f64::from(definition.health) * 0.1)
                    .max(1.0 / f64::from(self.logic_ticks_per_second())),
            });
        }
        self.emit_shot_effect(definition.creation_effect_id, position);
        if definition.shot_process_flags & shot_process_flag::AT_START != 0 {
            self.emit_shot_effect(definition.hit_thing_effect_id, position);
        }
    }

    /// `ShotsController.getAimPoint`: середина существа по высоте. Удалённое
    /// существо (`Position` в Java снята) цели не даёт — выстрел отменяется.
    fn shot_aim_point(&self, target: Option<WorldCreatureId>) -> Option<[f32; 3]> {
        let target = target?;
        let creature = self.creature(target).filter(|creature| creature.has_map_position())?;
        let position = creature.position();
        Some([
            position[0],
            position[1] + creature.height / 2.0,
            position[2],
        ])
    }

    fn process_shot(&mut self, kwd: &KwdFile, mut shot: WorldShot) -> Option<WorldShot> {
        let definition = kwd.shots.as_ref().and_then(|shots| shots.get(&shot.shot_id))?;
        let mut health = shot.health;
        if shot_is_out_of_range(shot.start, shot.position, shot.max_range) {
            health = 0;
        }
        // `ShotSystem`: `CONSTANT` вызывает `process` каждый ход
        // (`fly`, цель — никто, стрелок — стрелок выстрела).
        if definition.shot_process_flags & shot_process_flag::CONSTANT != 0 {
            self.shot_process(kwd, &shot, None);
        }

        // `ShotSystem.processShot`: локальная позиция хода. Мгновенный
        // выстрел встаёт на цель локально, но `Position` сущности выстрела
        // не двигается до конца хода: `hit`-процессор и `damageArea`
        // (`ShotsController.hit`/`damageArea`) видят старую позицию
        // выстрела, а эффект/дочерний выстрел попадания и сам ход идут
        // от цели. Поэтому `shot.position` здесь не трогаем.
        let mut hit_position = shot.position;
        let mut thing = None;
        if definition.parsed_process_type() == Some(ShotProcessType::InstantaneousHit) {
            if let Some((position, trap)) = shot.target_trap.and_then(|trap| {
                self.trap_shot_position(trap).map(|position| (position, trap))
            }) {
                hit_position = position;
                thing = Some(ShotHitThing::Trap(trap));
            } else if let Some((position, creature)) = shot.target.and_then(|target| {
                self.creature(target).filter(|creature| creature.has_map_position())
                    .map(|creature| (creature.position(), target))
            }) {
                hit_position = position;
                thing = Some(ShotHitThing::Creature(creature));
            } else {
                health = 0;
            }
        }
        if thing.is_none() {
            thing = self.find_thing_hit(kwd, definition, &shot, hit_position);
        }
        if let Some(hit) = thing {
            self.emit_shot_effect(definition.hit_thing_effect_id, hit_position);
            self.create_child_shot(kwd, &shot, definition.hit_thing_shot_id, hit_position);
            self.shot_hit_thing_damage(kwd, definition, &shot, Some(hit), true);
            // `ShotsController.hit`: `process` только с флагом
            // `HIT_COLLIDE_THING` у выстрела; у ловушки-цели процессоры
            // существам не достаются (цель — никто, как безцельный fly).
            if definition.shot_process_flags & shot_process_flag::HIT_COLLIDE_THING != 0 {
                let process_target = match hit {
                    ShotHitThing::Creature(target) => Some(target),
                    ShotHitThing::Trap(_) => None,
                };
                self.shot_process(kwd, &shot, process_target);
            }
            if definition.flags & shot_flag::DIE_WHEN_HIT_THING != 0 {
                health = 0;
            }
        }
        // Центр площади — позиция сущности выстрела (для мгновенного
        // выстрела — до-телепортная), как `damageArea` в Java.
        self.shot_damage_area(kwd, definition, &shot);

        let mut velocity = shot.velocity;
        if thing.is_none() {
            let halfway = [
                hit_position[0] + velocity[0] * 0.5,
                hit_position[1] + velocity[1] * 0.5,
                hit_position[2] + velocity[2] * 0.5,
            ];
            if self.find_thing_hit(kwd, definition, &shot, halfway).is_some() {
                velocity = [velocity[0] * 0.5, velocity[1] * 0.5, velocity[2] * 0.5];
            }
        }
        let (move_position, hit_wall) = self.shot_move(kwd, hit_position, velocity);
        if hit_wall {
            self.emit_shot_effect(definition.hit_solid_effect_id, move_position);
            self.create_child_shot(kwd, &shot, definition.hit_solid_shot_id, move_position);
            if definition.flags & shot_flag::DIE_WHEN_HIT_SOLID != 0 {
                return None;
            }
        }
        // Вода/лава в Java-логике выстрел не останавливают и не убивают
        // (`HIT_WATER`/`HIT_LAVA` — только эффекты вида).

        if definition.flags & shot_flag::DIE_OVER_TIME != 0 {
            health -= 1;
        }
        if health < 1 {
            self.emit_shot_effect(definition.death_effect_id, move_position);
            self.create_child_shot(kwd, &shot, definition.death_shot_id, move_position);
            return None;
        }
        shot.health = health;
        if !hit_wall {
            shot.position = move_position;
        }
        Some(shot)
    }

    /// `ShotsController.createChildShot`: новый выстрел сохраняет данные,
    /// стрелка и цель старого, летит с нулевой скоростью.
    fn create_child_shot(&mut self, kwd: &KwdFile, shot: &WorldShot, child_id: u8, position: [f32; 3]) {
        if child_id == 0 {
            return;
        }
        let Some(child) = kwd.shots.as_ref().and_then(|shots| shots.get(&child_id)) else {
            return;
        };
        self.add_shot(WorldShot {
            render_id: 0,
            rendered_since: 0.0,
            shot_id: child_id,
            owner_id: shot.owner_id,
            shooter: shot.shooter,
            target: shot.target,
            target_trap: shot.target_trap,
            shot_data1: shot.shot_data1,
            shot_data2: shot.shot_data2,
            velocity: [0.0; 3],
            start: position,
            max_range: 0.0,
            health: i32::from(child.health),
            position,
            rotation: 0.0,
        });
    }

    /// `ShotSystem.findThingHit`: первая вещь, которую касается выстрел.
    /// Префильтр Java: тайлы в рамке `position ± radius` (`vectorToPoint`:
    /// `Math.round`), обход x — внешний, y — внутренний; на каждом тайле —
    /// сущности по порядку lookup (в порте: существа тайла по индексу,
    /// затем ловушки тайла по индексу; объекты/двери `isHit` не берёт —
    /// не-существо без `TrapViewState` отсекается в `isTrapHit`).
    fn find_thing_hit(
        &self,
        kwd: &KwdFile,
        shot: &Shot,
        flight: &WorldShot,
        position: [f32; 3],
    ) -> Option<ShotHitThing> {
        let collide = shot.parsed_collide_type()?;
        if collide == ShotCollideType::None {
            return None;
        }
        // Выстрел не ранит своего стрелка; выстрел в самого стрелка ранит
        // только его (лечение самого себя).
        let cast_on_shooter = matches!(
            (flight.shooter, flight.target),
            (Some(ShotSource::Creature(shooter)), Some(target)) if shooter == target
        );
        let radius = shot.radius;
        let min_x = shot_tile_round(position[0] - radius);
        let max_x = shot_tile_round(position[0] + radius);
        let min_y = shot_tile_round(position[2] - radius);
        let max_y = shot_tile_round(position[2] + radius);
        for x in min_x..=max_x {
            for y in min_y..=max_y {
                let (Ok(x), Ok(y)) = (u16::try_from(x), u16::try_from(y)) else {
                    continue;
                };
                let point = (x, y);
                for (id, creature) in self.creatures() {
                    if position_tile(creature.pose.position) != Some(point) {
                        continue;
                    }
                    let is_shooter = flight.shooter == Some(ShotSource::Creature(id));
                    if is_shooter != cast_on_shooter {
                        continue;
                    }
                    if self.shot_is_hit(kwd, shot, flight, position, creature) {
                        return Some(ShotHitThing::Creature(id));
                    }
                }
                for (index, trap) in self.traps.iter().enumerate() {
                    if trap.removed || trap.point != Some(point) {
                        continue;
                    }
                    // Ловушка-стрелок сама себя не ловит, как существо-стрелок.
                    let is_shooter = flight.shooter == Some(ShotSource::Trap(index));
                    if is_shooter != cast_on_shooter {
                        continue;
                    }
                    if self.shot_trap_is_hit(shot, collide, flight, position, trap) {
                        return Some(ShotHitThing::Trap(index));
                    }
                }
            }
        }
        None
    }

    /// `ShotSystem.isTrapHit`: вооружённая (не blueprint) невидимая-не-
    /// скрытая ловушка врага под выстрелами по врагам/всем; касание —
    /// коробка без размеров (`Trap` без ширины и высоты в Java).
    fn shot_trap_is_hit(
        &self,
        shot: &Shot,
        collide: ShotCollideType,
        flight: &WorldShot,
        position: [f32; 3],
        trap: &super::WorldTrap,
    ) -> bool {
        let hits_enemies = matches!(
            collide,
            ShotCollideType::EnemyCreatures | ShotCollideType::AllCreatures
        );
        if !trap.armed
            || trap.blueprint
            || trap.hidden
            || trap.health <= 0
            || !hits_enemies
            || !self.shot_is_enemy(flight.owner_id, trap.owner_id)
        {
            return false;
        }
        let Some(point) = trap.point else {
            return false;
        };
        shot_touches(
            position,
            shot.radius,
            [f32::from(point.0), super::FLOOR_HEIGHT, f32::from(point.1)],
            0.0,
            0.0,
        )
    }

    fn shot_is_hit(
        &self,
        kwd: &KwdFile,
        shot: &Shot,
        flight: &WorldShot,
        position: [f32; 3],
        creature: &super::WorldCreature,
    ) -> bool {
        if !self.shot_collides_with(shot, flight.owner_id, creature) {
            return false;
        }
        let thing = creature.position();
        let width = kwd
            .creatures
            .as_ref()
            .and_then(|creatures| creatures.get(&creature.creature_id))
            .map_or(0.0, |definition| definition.attributes.width);
        shot_touches(position, shot.radius, thing, width, creature.height)
    }

    /// `ShotSystem.collidesWith` по `CollideType`.
    fn shot_collides_with(
        &self,
        shot: &Shot,
        shot_owner: u8,
        creature: &super::WorldCreature,
    ) -> bool {
        if !creature.has_map_position() {
            return false;
        }
        let Some(collide) = shot.parsed_collide_type() else {
            return false;
        };
        if collide == ShotCollideType::DeadBodies {
            return creature.condition == super::CreatureCondition::Dead;
        }
        if creature.health.is_none_or(|health| health.current <= 0) {
            return false;
        }
        match collide {
            ShotCollideType::OwnCreatures => creature.owner_id == shot_owner,
            ShotCollideType::EnemyCreatures => {
                self.shot_is_enemy(shot_owner, creature.owner_id)
            }
            ShotCollideType::AllCreatures => {
                creature.owner_id == shot_owner
                    || self.shot_is_enemy(shot_owner, creature.owner_id)
            }
            _ => false,
        }
    }

    /// `isEnemy` выстрела через хранителя владельца.
    fn shot_is_enemy(&self, owner_id: u8, other_id: u8) -> bool {
        self.keeper(owner_id)
            .map_or(other_id != owner_id && other_id != NEUTRAL_PLAYER_ID, |keeper| {
                keeper.is_enemy(i16::from(other_id))
            })
    }

    /// `ShotSystem.move`: шаги не больше четверти тайла; стена — шаг назад.
    fn shot_move(
        &self,
        kwd: &KwdFile,
        position: [f32; 3],
        velocity: [f32; 3],
    ) -> ([f32; 3], bool) {
        let steps = shot_get_steps(velocity);
        let step = [
            velocity[0] / steps as f32,
            velocity[1] / steps as f32,
            velocity[2] / steps as f32,
        ];
        let mut result = position;
        for _ in 0..steps {
            result = [
                result[0] + step[0],
                result[1] + step[1],
                result[2] + step[2],
            ];
            if self.shot_is_solid(kwd, result) {
                return (
                    [result[0] - step[0], result[1] - step[1], result[2] - step[2]],
                    true,
                );
            }
        }
        (result, false)
    }

    /// `ShotSystem.isSolid`: вне карты или `TerrainFlag.SOLID`.
    fn shot_is_solid(&self, kwd: &KwdFile, position: [f32; 3]) -> bool {
        let Some(point) = position_tile([position[0], position[2]]) else {
            return true;
        };
        self.tile(point.0, point.1).is_none_or(|tile| {
            self.terrain(kwd, tile).is_some_and(|terrain| {
                terrain.has_flag(terrain_flag::SOLID)
            })
        })
    }

    /// `ShotsController.hit` / `damage` (`HIT_THING`): урон `shot_data1`
    /// цели статическим `setDamage` (неуязвимость не спасает от
    /// мгновенного выстрела). Летящий выстрел неуязвимого не ранит и не
    /// поджигает (`hit`, урон только при `shot_data1 > 0`), мгновенный
    /// (`damage`) применяет `setDamage` как есть — в том числе
    /// неположительный, т.е. лечение. Ловушка-цель получает урон в свой
    /// `health`, как площадной путь.
    fn shot_hit_thing_damage(
        &mut self,
        kwd: &KwdFile,
        shot: &Shot,
        flight: &WorldShot,
        target: Option<ShotHitThing>,
        flying: bool,
    ) {
        if shot.parsed_damage_type() != Some(ShotDamageType::HitThing) {
            return;
        }
        if flying && flight.shot_data1 <= 0 {
            return;
        }
        match target {
            Some(ShotHitThing::Creature(target)) => {
                if flying {
                    if self.creatures[target.0].invulnerable.is_some() {
                        return;
                    }
                    self.shot_set_alight(kwd, shot, target);
                }
                if flight.shot_data1 > 0 {
                    self.creature_attackers.insert(target, flight.owner_id);
                }
                self.creatures[target.0].add_damage(flight.shot_data1);
            }
            Some(ShotHitThing::Trap(index)) => {
                let trap = &mut self.traps[index];
                trap.health = (trap.health - flight.shot_data1).max(0);
            }
            None => {}
        }
    }

    /// Порт `ShotsController.setAlight`: огненный летящий выстрел
    /// поджигает существо с меньше чем 21 % здоровья, стоящее не на воде;
    /// повторное попадание обновляет срок (`ON_FIRE_TICKS`).
    fn shot_set_alight(&mut self, kwd: &KwdFile, shot: &Shot, target: WorldCreatureId) {
        if shot.parsed_attack_category() != Some(ShotAttackCategory::Fire) {
            return;
        }
        let Some(creature) = self.creature(target) else { return };
        let Some(health) = creature.health else { return };
        if health.maximum <= 0 || i64::from(health.current) * 100 / i64::from(health.maximum) >= 21 {
            return;
        }
        let Some(tile) = position_tile(creature.pose.position) else { return };
        let on_water = self
            .tile(tile.0, tile.1)
            .and_then(|tile| self.terrain(kwd, tile))
            .is_some_and(|terrain| terrain.has_flag(terrain_flag::WATER));
        if on_water {
            return;
        }
        let ticks_per_second =
            f64::from(kwd.level.as_ref().map_or(0, |level| level.ticks_per_sec));
        self.creatures[target.0].on_fire =
            Some(self.game_time + ON_FIRE_TICKS / ticks_per_second);
    }

    /// `ShotsController.damageArea` по `DamageType`.
    fn shot_damage_area(&mut self, kwd: &KwdFile, shot: &Shot, flight: &WorldShot) {
        match shot.parsed_damage_type() {
            Some(ShotDamageType::Constant) => {
                self.shot_damage_creatures(flight);
            }
            Some(ShotDamageType::RangeFromOrigin) if flight.shot_data2 > 0 => {
                self.shot_damage_from_origin(kwd, shot, flight);
            }
            _ => {}
        }
    }

    /// `damageCreatures`: полный урон всем чужим существам в квадрате
    /// `x-r .. x+r-1`, `y-r .. y+r-1`.
    fn shot_damage_creatures(&mut self, flight: &WorldShot) {
        let Some(tile) = position_tile([flight.position[0], flight.position[2]]) else {
            return;
        };
        let radius = flight.shot_data2;
        if radius < 0 {
            return;
        }
        let (x0, x1) = (i32::from(tile.0) - radius, i32::from(tile.0) + radius);
        let (y0, y1) = (i32::from(tile.1) - radius, i32::from(tile.1) + radius);
        let mut hits = Vec::new();
        for (id, creature) in self.creatures() {
            if !creature.has_map_position() {
                continue;
            }
            let Some(creature_tile) = position_tile(creature.pose.position) else {
                continue;
            };
            if (x0..x1).contains(&i32::from(creature_tile.0))
                && (y0..y1).contains(&i32::from(creature_tile.1))
                && creature.owner_id != flight.owner_id
                && creature.health.is_some()
            {
                hits.push(id);
            }
        }
        for id in hits {
            // `damageArea` в Java — статический `setDamage`.
            if flight.shot_data1 > 0 {
                self.creature_attackers.insert(id, flight.owner_id);
            }
            self.creatures[id.0].add_damage(flight.shot_data1);
        }
    }

    /// `damageFromOrigin`: урон убывает по мере расстояния от выстрела,
    /// обходя тайлы построчно; объекты/двери/ловушки тоже, кроме газов.
    /// Порядок тайлов — Java `damageFromOrigin` (y внешний, x внутренний);
    /// внутри тайла Java идёт одним lookup-списком, в порте коллекции
    /// раздельные, поэтому порядок внутри тайла — creatures→objects→
    /// doors→traps (порядок тайлов одинаков; смешанный порядок внутри тайла отличается).
    fn shot_damage_from_origin(&mut self, kwd: &KwdFile, shot: &Shot, flight: &WorldShot) {
        let Some(tile) = position_tile([flight.position[0], flight.position[2]]) else {
            return;
        };
        let radius = flight.shot_data2;
        let gas = shot.parsed_attack_category() == Some(ShotAttackCategory::Gas);
        let mut hits = Vec::new();
        for y in (i32::from(tile.1) - radius)..=(i32::from(tile.1) + radius) {
            for x in (i32::from(tile.0) - radius)..=(i32::from(tile.0) + radius) {
                let (Ok(x), Ok(y)) = (u16::try_from(x), u16::try_from(y)) else {
                    continue;
                };
                hits.extend(self.shot_area_targets_at(kwd, (x, y), flight.owner_id, gas));
            }
        }
        // The Java shot carries its remaining damage from one target to the next.
        let mut damage = flight.shot_data1;
        for (target, position) in hits {
            // Java: `float distance = FastMath.sqrt(sqr(dx) + sqr(dz))`
            // сравнивается с `radius` (int) и идёт в целочисленное
            // `damage = damage * (radius - distance) / radius`.
            let dx = position[0] - flight.position[0];
            let dz = position[2] - flight.position[2];
            let distance = (dx * dx + dz * dz).sqrt();
            if distance >= radius as f32 {
                continue;
            }
            // `(int)`-арифметика: приведение float к int в Java усекает.
            damage = ((damage as f32) * (radius as f32 - distance) / radius as f32) as i32;
            if damage == 0 {
                return;
            }
            match target {
                // `damageFromOrigin` в Java — статический `setDamage`.
                AreaTarget::Creature(id) => {
                    if damage > 0 {
                        self.creature_attackers.insert(id, flight.owner_id);
                    }
                    self.creatures[id.0].add_damage(damage);
                }
                AreaTarget::Object(id) => {
                    self.damage_object(id, damage);
                }
                AreaTarget::Door(id) => {
                    self.damage_door(id, damage);
                }
                AreaTarget::Trap(index) => {
                    let trap = &mut self.traps[index];
                    trap.health = (trap.health - damage).max(0);
                }
            }
        }
    }

    /// Всё, что стоит на тайле и может получить урон от источника.
    fn shot_area_targets_at(
        &self,
        kwd: &KwdFile,
        point: (u16, u16),
        owner_id: u8,
        gas: bool,
    ) -> Vec<(AreaTarget, [f32; 3])> {
        let mut targets = Vec::new();
        for (id, creature) in self.creatures() {
            if creature.has_map_position()
                && position_tile(creature.pose.position) == Some(point)
                && creature.owner_id != owner_id
                && creature.health.is_some()
            {
                targets.push((AreaTarget::Creature(id), creature.position()));
            }
        }
        for (id, object) in self.objects() {
            if object.owner_id == owner_id || object.health.is_none() {
                continue;
            }
            let damageable = kwd
                .objects
                .as_ref()
                .and_then(|objects| objects.get(&object.object_id))
                .is_some_and(|definition| definition.flags & object_flag::DAMAGEABLE != 0);
            if damageable
                && position_tile([object.position[0], object.position[2]]) == Some(point)
            {
                targets.push((AreaTarget::Object(id), object.position));
            }
        }
        if !gas {
            for (id, door) in self.doors_at(point) {
                if door.owner_id != owner_id
                    && door.health.is_some()
                {
                    targets.push((
                        AreaTarget::Door(id),
                        [f32::from(point.0), super::FLOOR_HEIGHT, f32::from(point.1)],
                    ));
                }
            }
            for (index, trap) in self.traps.iter().enumerate() {
                if !trap.removed
                    && trap.point == Some(point)
                    && trap.owner_id != owner_id
                    && !trap.blueprint
                {
                    targets.push((
                        AreaTarget::Trap(index),
                        [f32::from(point.0), super::FLOOR_HEIGHT, f32::from(point.1)],
                    ));
                }
            }
        }
        targets
    }
}

/// `WorldUtils.vectorToPoint` по одной координате: `Math.round`
/// (половины — к `+∞`), как `movement::position_tile`, но знаковый
/// результат для рамки `findThingHit` за пределами карты.
fn shot_tile_round(value: f32) -> i32 {
    (f64::from(value) + 0.5).floor() as i32
}

/// `ShotFlightRules.getSteps`: `min(16, (int)(length / 0.25) + 1)`, минимум 1.
fn shot_get_steps(velocity: [f32; 3]) -> i32 {
    let length = (velocity[0] * velocity[0]
        + velocity[1] * velocity[1]
        + velocity[2] * velocity[2])
        .sqrt();
    (((length / MAX_STEP) as i32) + 1).clamp(1, MAX_STEPS)
}

/// `ShotFlightRules.aim`: единичное направление, умноженное на скорость.
fn shot_aim(from: [f32; 3], to: [f32; 3], speed: f32) -> [f32; 3] {
    let direction = [to[0] - from[0], to[1] - from[1], to[2] - from[2]];
    let length_squared =
        direction[0] * direction[0] + direction[1] * direction[1] + direction[2] * direction[2];
    if length_squared == 0.0 {
        return direction;
    }
    let length = length_squared.sqrt();
    [
        direction[0] / length * speed,
        direction[1] / length * speed,
        direction[2] / length * speed,
    ]
}

/// `ShotFlightRules.touches`: выстрел и вещь — коробки.
fn shot_touches(
    shot_position: [f32; 3],
    shot_radius: f32,
    thing_position: [f32; 3],
    thing_width: f32,
    thing_height: f32,
) -> bool {
    let shot_size = shot_radius * 2.0;
    let reach = (shot_size + thing_width) / 2.0;
    (shot_position[0] - thing_position[0]).abs() < reach
        && (shot_position[2] - thing_position[2]).abs() < reach
        && (shot_position[1] - thing_position[1]).abs() < shot_size + thing_height
}

/// `ShotFlightRules.isOutOfRange`: только расстояние по полу.
fn shot_is_out_of_range(start: [f32; 3], position: [f32; 3], max_range: f32) -> bool {
    if max_range <= 0.0 {
        return false;
    }
    let dx = position[0] - start[0];
    let dz = position[2] - start[2];
    dx * dx + dz * dz > max_range * max_range
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use ok_assets::kwd::catalog2::{
        shot_flag, shot_process_flag, Shot, ShotCollideType, ShotDamageType,
    };
    use ok_assets::kwd::creatures::{Creature, CreatureAttributes};
    use ok_assets::kwd::terrain::{terrain_flag, Terrain};
    use ok_assets::kwd::{BridgeTerrainType, GameMap, KwdFile, LevelInfo, Tile};

    use super::*;
    use crate::world::World;

    const PLAYER: u8 = 3;
    const ENEMY: u8 = 4;

    fn terrain(id: u8, flags: u32) -> Terrain {
        Terrain {
            terrain_id: id,
            flags,
            ..Default::default()
        }
    }

    fn shot_definition(
        shot_id: u8,
        flags: u32,
        process_flags: u32,
        health: u16,
        damage_type: ShotDamageType,
        collide_type: ShotCollideType,
    ) -> Shot {
        Shot {
            shot_id,
            flags,
            shot_process_flags: process_flags,
            health,
            radius: 0.5,
            damage_type: damage_type.value(),
            collide_type: collide_type.value(),
            speed: 1.0,
            ..Default::default()
        }
    }

    fn world_with(width: u16, tile_terrains: Vec<u8>, shots: Vec<Shot>) -> (KwdFile, World) {
        let kwd = KwdFile {
            level: Some(LevelInfo {
                ticks_per_sec: 30,
                ..Default::default()
            }),
            map: Some(GameMap {
                width: u32::from(width),
                height: 1,
                tiles: tile_terrains
                    .into_iter()
                    .map(|terrain_id| Tile {
                        terrain_id,
                        player_id: PLAYER,
                        bridge: BridgeTerrainType::None,
                        unknown: 0,
                    })
                    .collect(),
            }),
            terrain_tiles: Some(BTreeMap::from([
                (1, terrain(1, terrain_flag::OWNABLE)),
                (2, terrain(2, terrain_flag::SOLID)),
                (3, terrain(3, terrain_flag::WATER)),
                (4, terrain(4, terrain_flag::LAVA)),
            ])),
            shots: Some(
                shots
                    .into_iter()
                    .map(|shot| (shot.shot_id, shot))
                    .collect(),
            ),
            creatures: Some(BTreeMap::from([(
                1,
                Creature {
                    creature_id: 1,
                    attributes: CreatureAttributes {
                        width: 1.0,
                        height: 1.0,
                        ..Default::default()
                    },
                    ..Default::default()
                },
            )])),
            ..Default::default()
        };
        let world = World::new(&kwd, &[PLAYER]).unwrap();
        (kwd, world)
    }

    fn shot_at(position: [f32; 3], velocity: [f32; 3], health: i32) -> WorldShot {
        WorldShot {
            render_id: 0,
            rendered_since: 0.0,
            shot_id: 1,
            owner_id: PLAYER,
            shooter: None,
            target: None,
            target_trap: None,
            shot_data1: 10,
            shot_data2: 0,
            velocity,
            start: position,
            max_range: 0.0,
            health,
            position,
            rotation: 0.0,
        }
    }

    #[test]
    fn transient_projectile_art_has_a_view_lifetime_but_never_flies() {
        use ok_assets::kwd::art::{ArtResource, ArtResourceData, ArtResourceType};
        let definition = Shot {
            shot_id: 1, health: 5,
            mesh_resource: Some(ArtResource {
                name: "Lightning".into(), flags: 0, type_raw: 7,
                r#type: Some(ArtResourceType::ProceduralMesh), sometimes_one: 0,
                start_af: None, end_af: None, unknown_n: None,
                data: ArtResourceData::ProceduralMesh { id: 2, unknown: [0; 2] },
            }),
            ..Shot::default()
        };
        let (kwd, mut world) = world_with(2, vec![1; 2], vec![definition.clone()]);
        world.emit_shot_visual_effects(&definition, [1.0, 2.0, 3.0]);
        assert!(world.shots().is_empty());
        assert_eq!(world.shot_visuals()[0].position, [1.0, 2.0, 3.0]);
        world.advance_logic_time(0.49);
        world.tick_shots(&kwd, 0.49);
        assert_eq!(world.shot_visuals().len(), 1);
        world.advance_logic_time(0.02);
        world.tick_shots(&kwd, 0.02);
        assert!(world.shots().is_empty());
        assert!(world.shot_visuals().is_empty());
    }

    /// U28: полёт, попадание в существо и урон через `Damage`/`Health`.
    #[test]
    fn shot_flies_and_damages_enemy_creature() {
        let (kwd, mut world) = world_with(
            5,
            vec![1; 5],
            vec![shot_definition(
                1,
                shot_flag::DIE_WHEN_HIT_THING,
                0,
                5,
                ShotDamageType::HitThing,
                ShotCollideType::EnemyCreatures,
            )],
        );
        let enemy = world.push_test_creature([2.0, 0.0], ENEMY, false, false);
        world.add_shot(shot_at([0.0, 1.0, 0.0], [0.5, 0.0, 0.0], 5));
        for _ in 0..12 {
            world.tick_shots(&kwd, 1.0 / 30.0);
        }

        assert_eq!(world.creature(enemy).unwrap().damage(), Some(10));
        assert!(world.shots().is_empty());
        world.tick_health(&kwd, 0.0, 0.0);
        assert_eq!(world.creature(enemy).unwrap().health.unwrap().current, 90);
    }

    /// `ShotsController.notifyShotHit`: мгновенный выстрел публикует
    /// `SHOT_HIT` с типом цели (creatureId), а не номером экземпляра.
    #[test]
    fn instant_shot_publishes_shot_hit_event() {
        use crate::world::{GameEventEntity, GameEventType, ThingFlag};

        let (kwd, mut world) = world_with(
            5,
            vec![1; 5],
            vec![shot_definition(
                1,
                0,
                0,
                5,
                ShotDamageType::HitThing,
                ShotCollideType::EnemyCreatures,
            )],
        );
        let enemy = world.push_test_creature([2.0, 0.0], ENEMY, false, false);
        world.creatures[enemy.0].creature_id = 7;
        world.take_game_events();

        assert!(world.create_shot(
            &kwd,
            1,
            10,
            0,
            ENEMY,
            [0.0, 1.0, 0.0],
            Some(enemy),
            None,
        ));

        let events = world.take_game_events();
        assert_eq!(events.len(), 1);
        let event = &events[0];
        assert_eq!(event.event_type, GameEventType::ShotHit);
        assert_eq!(event.subject_kind, Some(ThingFlag::Shot));
        assert_eq!(event.subject_id, 1);
        assert_eq!(event.target_kind, Some(ThingFlag::Creature));
        assert_eq!(event.target_id, 7);
        assert_eq!(event.entity, Some(GameEventEntity::Creature(enemy)));
        assert_eq!(event.tile, Some((2, 0)));
    }

    /// `ShotsController.process` (`MODIFY_HEALTH`): выстрел лечит цель
    /// на `shotData1` через `Damage` с обратным знаком.
    #[test]
    fn modify_health_process_heals_target() {
        let mut shot = shot_definition(
            1,
            0,
            0,
            5,
            ShotDamageType::None,
            ShotCollideType::AllCreatures,
        );
        shot.process_type = ShotProcessType::ModifyHealth.value();
        let (kwd, mut world) = world_with(5, vec![1; 5], vec![shot]);
        let friend = world.push_test_creature([2.0, 0.0], PLAYER, false, false);
        world.creatures[friend.0]
            .health
            .as_mut()
            .expect("health")
            .current = 50;

        assert!(world.create_shot(
            &kwd,
            1,
            30,
            0,
            PLAYER,
            [0.0, 1.0, 0.0],
            Some(friend),
            None,
        ));
        world.tick_health(&kwd, 0.0, 0.0);
        assert_eq!(world.creature(friend).unwrap().health.unwrap().current, 80);
    }

    /// `CREATE_CREATURE`: `shotData2` существ уровня 1 в точке выстрела,
    /// каждое — в `CreatureFall(CONJURED)`.
    #[test]
    fn create_creature_process_spawns_conjured_creatures() {
        let mut shot = shot_definition(
            1,
            0,
            0,
            5,
            ShotDamageType::None,
            ShotCollideType::AllCreatures,
        );
        shot.process_type = ShotProcessType::CreateCreature.value();
        let (kwd, mut world) = world_with(5, vec![1; 5], vec![shot]);
        assert_eq!(world.creatures().count(), 0);

        assert!(world.create_shot(
            &kwd,
            1,
            1,
            2,
            PLAYER,
            [1.0, 1.0, 1.0],
            None,
            None,
        ));
        let spawned: Vec<_> = world.creatures().collect();
        assert_eq!(spawned.len(), 2);
        for (_, creature) in spawned {
            assert!(creature.falling);
            assert_eq!(creature.pose.position, [1.0, 1.0]);
        }
    }

    /// `TURNCOAT`: цель переходит на сторону выстрела на `shotData1` секунд.
    #[test]
    fn turncoat_process_turns_target() {
        let mut shot = shot_definition(
            1,
            0,
            0,
            5,
            ShotDamageType::None,
            ShotCollideType::AllCreatures,
        );
        shot.process_type = ShotProcessType::Turncoat.value();
        let (kwd, mut world) = world_with(5, vec![1; 5], vec![shot]);
        let enemy = world.push_test_creature([2.0, 0.0], ENEMY, false, false);

        assert!(world.create_shot(
            &kwd,
            1,
            30,
            0,
            PLAYER,
            [0.0, 1.0, 0.0],
            Some(enemy),
            None,
        ));
        let turncoat = world.creature(enemy).unwrap().turncoat().expect("turncoat");
        assert_eq!(turncoat.player_id, PLAYER);
        assert_eq!(turncoat.end_time, 30.0);
    }

    fn process_shot(process_type: ShotProcessType) -> Shot {
        let mut shot = shot_definition(
            1,
            0,
            0,
            5,
            ShotDamageType::None,
            ShotCollideType::AllCreatures,
        );
        shot.process_type = process_type.value();
        shot
    }

    /// `FREEZE`: цель оглушена до оттаивания (`FreezeSystem`).
    #[test]
    fn freeze_process_stuns_and_thaws() {
        let (kwd, mut world) = world_with(5, vec![1; 5], vec![process_shot(ShotProcessType::Freeze)]);
        let enemy = world.push_test_creature([2.0, 0.0], ENEMY, false, false);

        assert!(world.create_shot(&kwd, 1, 5, 0, PLAYER, [0.0, 1.0, 0.0], Some(enemy), None));
        let creature = world.creature(enemy).unwrap();
        assert!(creature.frozen.is_some());
        assert_eq!(creature.ai_state, Some(crate::world::AiState::Stunned));

        world.tick_freeze(4.9);
        assert!(world.creature(enemy).unwrap().frozen.is_some());
        world.tick_freeze(5.0);
        let creature = world.creature(enemy).unwrap();
        assert!(creature.frozen.is_none());
        // Оттаивание ставит отложенный `IDLE.enter` (`changeState` в Java):
        // до такта ИИ существо ещё в `STUNNED`.
        assert_eq!(creature.ai_state, Some(crate::world::AiState::Stunned));
        assert!(creature.landed_pending_idle);
    }

    /// `POISON_SPIT`: яд наносит урон каждый такт `shotData1` раз.
    #[test]
    fn poison_process_ticks_damage() {
        let (kwd, mut world) = world_with(
            5,
            vec![1; 5],
            vec![process_shot(ShotProcessType::PoisonSpit)],
        );
        let enemy = world.push_test_creature([2.0, 0.0], ENEMY, false, false);

        assert!(world.create_shot(&kwd, 1, 3, 7, PLAYER, [0.0, 1.0, 0.0], Some(enemy), None));
        for _ in 0..3 {
            world.tick_health(&kwd, 0.0, 0.0);
        }
        let creature = world.creature(enemy).unwrap();
        assert_eq!(creature.health.unwrap().current, 79);
        assert!(creature.poisoned.is_none());
    }

    /// `MODIFY_ARMOUR`: урон вдвое на срок `shotData1` тиков.
    #[test]
    fn armour_process_halves_damage_until_expiry() {
        let (kwd, mut world) = world_with(
            5,
            vec![1; 5],
            vec![process_shot(ShotProcessType::ModifyArmour)],
        );
        let friend = world.push_test_creature([2.0, 0.0], PLAYER, false, false);

        assert!(world.create_shot(&kwd, 1, 60, 0, PLAYER, [0.0, 1.0, 0.0], Some(friend), None));
        world.set_damage(friend, 100);
        assert_eq!(world.creature(friend).unwrap().damage(), Some(50));

        world.tick_health(&kwd, 3.0, 0.0);
        let creature = world.creature(friend).unwrap();
        // Снятие брони — `CreatureController.processTick` (такт ИИ, после
        // `HealthSystem`/`InfernoSystem`): в самом `tick_health` броня
        // ещё на месте, а урон уже прошёл вдвое.
        assert!(creature.armour.is_some());
        assert_eq!(creature.health.unwrap().current, 50);
        let mut rng = crate::navigation::JavaRandom::new(0);
        world.tick_researcher(&kwd, friend, 3.0, 1.0 / 30.0, &mut rng);
        assert!(world.creature(friend).unwrap().armour.is_none());
    }

    /// `INVUNERABLE`: положительный урон не проходит, лечение — проходит.
    #[test]
    fn invulnerable_blocks_damage_but_not_healing() {
        let (_kwd, mut world) = world_with(5, vec![1; 5], vec![]);
        let friend = world.push_test_creature([2.0, 0.0], PLAYER, false, false);
        world.creatures[friend.0].invulnerable = Some(100.0);

        world.set_damage(friend, 50);
        assert_eq!(world.creature(friend).unwrap().damage(), None);
        world.set_damage(friend, -20);
        assert_eq!(world.creature(friend).unwrap().damage(), Some(-20));
    }

    /// `ALARM`: тревога одна на хранителя, событие — одно, снимается по сроку.
    #[test]
    fn alarm_raises_once_and_expires() {
        use crate::world::{GameEventType, ThingFlag};

        let (kwd, mut world) = world_with(5, vec![1; 5], vec![process_shot(ShotProcessType::Alarm)]);
        world.take_game_events();
        assert!(world.create_shot(&kwd, 1, 0, 0, PLAYER, [1.0, 1.0, 1.0], None, None));
        assert!(world.create_shot(&kwd, 1, 0, 0, PLAYER, [2.0, 1.0, 1.0], None, None));
        assert_eq!(world.alarms().len(), 1);
        let events = world.take_game_events();
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].event_type, GameEventType::AlarmRaised);
        let _ = ThingFlag::KeeperSpell;

        world.game_time = 51.0;
        world.tick_alarms();
        assert!(world.alarms().is_empty());
    }

    #[test]
    fn freeze_is_retained_until_possession_releases_the_creature() {
        let (kwd, mut world) = world_with(5, vec![1; 5], vec![process_shot(ShotProcessType::Freeze)]);
        let enemy = world.push_test_creature([2.0, 0.0], ENEMY, false, true);
        world.set_possessed_movement(enemy, [0.0, 0.0], 0.0, 0.0);
        assert!(world.create_shot(&kwd, 1, 5, 0, PLAYER, [2.0, 1.0, 0.0], Some(enemy), None));
        assert!(world.creatures[enemy.0].frozen.is_some());
        assert_ne!(world.creatures[enemy.0].ai_state(), Some(super::super::AiState::Stunned));
        world.end_possession(enemy);
        world.tick_freeze(2.0);
        assert_eq!(world.creatures[enemy.0].ai_state(), Some(super::super::AiState::Stunned));
        world.tick_freeze(5.0);
        assert!(world.creatures[enemy.0].frozen.is_none());
        assert!(world.creatures[enemy.0].landed_pending_idle);
    }

    #[test]
    fn damage_from_origin_carries_remaining_damage_in_tile_order() {
        let definition = shot_definition(1, 0, 0, 100, ShotDamageType::RangeFromOrigin, ShotCollideType::None);
        let (kwd, mut world) = world_with(5, vec![1; 5], vec![definition.clone()]);
        // Spawn in the opposite order: tiles still determine which one is hit first.
        let right = world.push_test_creature([3.0, 0.0], ENEMY, false, false);
        let left = world.push_test_creature([1.0, 0.0], ENEMY, false, false);
        let mut flight = shot_at([2.0, 1.0, 0.0], [0.0; 3], 100);
        flight.shot_data1 = 100;
        flight.shot_data2 = 2;
        world.shot_damage_area(&kwd, &definition, &flight);
        assert_eq!(world.creatures[left.0].damage(), Some(50));
        assert_eq!(world.creatures[right.0].damage(), Some(25));

        world.creatures[left.0].damage = None;
        world.creatures[right.0].damage = None;
        world.creatures[right.0].pose.position[0] = 2.0;
        flight.shot_data1 = 1;
        world.shot_damage_area(&kwd, &definition, &flight);
        assert_eq!(world.creatures[left.0].damage(), None);
        assert_eq!(world.creatures[right.0].damage(), None, "zero terminates before the center tile");
    }

    #[test]
    fn area_damage_requires_health_component_not_positive_hit_points() {
        let ranged = shot_definition(1, 0, 0, 100, ShotDamageType::RangeFromOrigin, ShotCollideType::None);
        let constant = shot_definition(2, 0, 0, 100, ShotDamageType::Constant, ShotCollideType::None);
        let (kwd, mut world) = world_with(5, vec![1; 5], vec![ranged.clone(), constant.clone()]);
        let down = world.push_test_creature([1.0, 0.0], ENEMY, false, false);
        let standing = world.push_test_creature([3.0, 0.0], ENEMY, false, false);
        world.creatures[down.0].condition = crate::world::CreatureCondition::Unconscious;
        world.creatures[down.0].health.as_mut().unwrap().current = 0;
        let mut flight = shot_at([2.0, 1.0, 0.0], [0.0; 3], 100);
        flight.shot_data1 = 100;
        flight.shot_data2 = 2;

        world.shot_damage_area(&kwd, &ranged, &flight);
        assert_eq!(world.creatures[down.0].damage(), Some(50));
        assert_eq!(world.creatures[standing.0].damage(), Some(25));
        world.shot_damage_area(&kwd, &constant, &flight);
        assert_eq!(world.creatures[down.0].damage(), Some(150));

        // The dead body still has Position, but no Health component.
        world.creatures[down.0].condition = crate::world::CreatureCondition::Dead;
        world.creatures[down.0].health = None;
        world.creatures[down.0].damage = None;
        world.creatures[standing.0].damage = None;
        world.shot_damage_area(&kwd, &ranged, &flight);
        assert_eq!(world.creatures[down.0].damage(), None);
        assert_eq!(world.creatures[standing.0].damage(), Some(50));
    }

    #[test]
    fn held_creature_has_no_spatial_projectile_or_inferno_target() {
        let area = shot_definition(1, 0, 0, 100, ShotDamageType::RangeFromOrigin, ShotCollideType::EnemyCreatures);
        let constant = shot_definition(2, 0, 0, 100, ShotDamageType::Constant, ShotCollideType::EnemyCreatures);
        let mut inferno = process_shot(ShotProcessType::Inferno);
        inferno.shot_id = 3;
        inferno.health = 300;
        let (kwd, mut world) = world_with(5, vec![1; 5], vec![area.clone(), constant.clone(), inferno]);
        let held = world.push_test_creature([1.0, 0.0], ENEMY, false, true);
        let standing = world.push_test_creature([2.0, 0.0], ENEMY, false, false);
        assert_eq!(world.take_hand_creature_by_id(ENEMY, held), Some(held));
        assert_eq!(world.shot_aim_point(Some(held)), None);
        let mut flight = shot_at([2.0, 1.0, 0.0], [0.0; 3], 100);
        flight.shot_data1 = 10;
        flight.shot_data2 = 2;
        assert!(world.find_thing_hit(&kwd, &area, &flight, [1.0, 1.0, 0.0]).is_none());
        world.shot_damage_area(&kwd, &area, &flight);
        assert_eq!(world.creatures[held.0].damage(), None);
        assert_eq!(world.creatures[standing.0].damage(), Some(10), "held target does not consume falloff");
        world.shot_damage_area(&kwd, &constant, &flight);
        assert_eq!(world.creatures[held.0].damage(), None);
        assert_eq!(world.creatures[standing.0].damage(), Some(20));
        assert!(world.create_shot(&kwd, 3, 10, 2, PLAYER, [2.0, 1.0, 0.0], None, None));
        world.tick_infernos(&kwd);
        assert_eq!(world.creatures[held.0].damage(), None);
        assert_eq!(world.creatures[standing.0].damage(), Some(30));
    }

    /// `INFERNO`: каждый такт жжёт в радиусе, первый ожог — полрадиуса.
    #[test]
    fn inferno_burns_creatures_in_radius() {
        let mut shot = process_shot(ShotProcessType::Inferno);
        shot.health = 300;
        let (kwd, mut world) = world_with(5, vec![1; 5], vec![shot]);
        let enemy = world.push_test_creature([2.0, 0.0], ENEMY, false, false);

        assert!(world.create_shot(&kwd, 1, 10, 2, PLAYER, [2.0, 1.0, 0.0], None, None));
        // Первый ожог: reach² = 4/2 = 2, дистанция 1 — жжёт.
        world.tick_infernos(&kwd);
        world.tick_health(&kwd, 0.0, 0.0);
        assert_eq!(world.creature(enemy).unwrap().health.unwrap().current, 90);
        world.tick_infernos(&kwd);
        world.tick_health(&kwd, 0.0, 0.0);
        assert_eq!(world.creature(enemy).unwrap().health.unwrap().current, 80);
    }

    /// `WIND`: крутит, сбивает с ног и наносит процентный урон врагам.
    #[test]
    fn wind_spins_knocks_down_and_damages() {
        let (mut kwd, mut world) = world_with(5, vec![1; 5], vec![process_shot(ShotProcessType::Wind)]);
        kwd.creatures.as_mut().unwrap().get_mut(&1).unwrap().attributes.hp = 100;
        let enemy = world.push_test_creature([2.0, 0.0], ENEMY, false, false);
        let carried = world.push_test_creature([2.0, 0.0], ENEMY, false, true);
        world.creatures[carried.0].hand_carried = true;
        let carried_rotation = world.creatures[carried.0].pose.rotation;
        let rotation_before = world.creature(enemy).unwrap().pose.rotation;

        assert!(world.create_shot(&kwd, 1, 3, 10, PLAYER, [2.0, 1.0, 0.0], None, None));
        let creature = world.creature(enemy).unwrap();
        assert_ne!(creature.pose.rotation, rotation_before);
        assert!(creature.fall_recovery.is_some());
        world.tick_health(&kwd, 0.0, 0.0);
        assert_eq!(world.creatures[carried.0].pose.rotation, carried_rotation);
        assert_eq!(world.creatures[carried.0].health.unwrap().current, 100);
        assert!(world.creatures[carried.0].fall_recovery.is_none());
        // Дистанция 0: 100 * (0+3)/(2*3) = 50; 50*10/100 = 5.
        assert_eq!(world.creature(enemy).unwrap().health.unwrap().current, 95);
    }

    /// `LIGHTNING`: урон как есть, на воде вдвое, сбивание с ног.
    #[test]
    fn lightning_damages_and_knocks_down() {
        let (kwd, mut world) = world_with(
            5,
            vec![1, 3, 1, 1, 1],
            vec![process_shot(ShotProcessType::Lightning)],
        );
        let dry = world.push_test_creature([2.0, 0.0], ENEMY, false, false);
        let wet = world.push_test_creature([1.0, 0.0], ENEMY, false, false);

        assert!(world.create_shot(&kwd, 1, 20, 0, PLAYER, [2.0, 1.0, 0.0], Some(dry), None));
        assert!(world.create_shot(&kwd, 1, 20, 0, PLAYER, [1.0, 1.0, 0.0], Some(wet), None));
        assert!(world.creature(dry).unwrap().fall_recovery.is_some());
        world.tick_health(&kwd, 0.0, 0.0);
        assert_eq!(world.creature(dry).unwrap().health.unwrap().current, 80);
        assert_eq!(world.creature(wet).unwrap().health.unwrap().current, 60);
    }

    /// Огненный летящий выстрел поджигает существо ниже 21 % здоровья.
    #[test]
    fn fire_shot_sets_creature_alight() {
        let mut shot = shot_definition(
            1,
            shot_flag::DIE_WHEN_HIT_THING,
            0,
            5,
            ShotDamageType::HitThing,
            ShotCollideType::EnemyCreatures,
        );
        shot.attack_category = ShotAttackCategory::Fire.value();
        let (kwd, mut world) = world_with(5, vec![1; 5], vec![shot]);
        let enemy = world.push_test_creature([2.0, 0.0], ENEMY, false, false);
        world.creatures[enemy.0].health.as_mut().unwrap().current = 15;
        world.add_shot(shot_at([0.0, 1.0, 0.0], [0.5, 0.0, 0.0], 5));
        for _ in 0..12 {
            world.tick_shots(&kwd, 1.0 / 30.0);
        }
        let creature = world.creature(enemy).unwrap();
        assert_eq!(creature.damage(), Some(10));
        assert!(creature.on_fire.is_some());

        world.tick_health(&kwd, 1.0, 0.0);
        assert!(world.creature(enemy).unwrap().on_fire.is_none());
    }

    /// `TREMOR`: стены в радиусе эпицентра получают урон.
    #[test]
    fn tremor_damages_walls() {
        use ok_assets::kwd::terrain::terrain_flag as tf;
        use ok_assets::kwd::variables::MiscVariable;

        let (mut kwd, _) = world_with(
            5,
            vec![1, 2, 1, 1, 1],
            vec![process_shot(ShotProcessType::Tremor)],
        );
        // Тайл 2 — укреплённая стена владельца 3 (не нейтральная) с запасом здоровья.
        {
            let wall = kwd.terrain_tiles.as_mut().unwrap().get_mut(&2).unwrap();
            wall.flags = tf::SOLID | tf::OWNABLE;
            wall.starting_health = 20;
            wall.max_health = 20;
        }
        let tremor_var = MiscType::TremorDamagePerTerrainTilePerSecond.value();
        kwd.vars.variables.insert(
            tremor_var,
            MiscVariable::with_raw(tremor_var, 20, 0, 0),
        );
        let mut world = World::new(&kwd, &[PLAYER]).unwrap();
        world.tile_mut(1, 0).unwrap().owner_id = PLAYER;
        assert!(world.create_shot(&kwd, 1, 30, 2, PLAYER, [2.0, 1.0, 0.0], None, None));
        let mut rng = crate::navigation::JavaRandom::new(0);
        let health_before = world.tile(1, 0).unwrap().health;
        for _ in 0..100 {
            world.tick_tremors(&kwd, &mut rng);
        }
        assert!(world.tile(1, 0).unwrap().health < health_before);
    }

    /// `CHICKEN`: прерываемое существо клюёт до конца срока, затем `IDLE`.
    #[test]
    fn chicken_process_turns_and_expires() {
        let (kwd, mut world) = world_with(
            5,
            vec![1; 5],
            vec![process_shot(ShotProcessType::Chicken)],
        );
        let enemy = world.push_test_creature([2.0, 0.0], ENEMY, false, false);

        assert!(world.create_shot(&kwd, 1, 5, 0, PLAYER, [0.0, 1.0, 0.0], Some(enemy), None));
        assert_eq!(
            world.creature(enemy).unwrap().ai_state,
            Some(crate::world::AiState::Chicken)
        );

        let mut rng = crate::navigation::JavaRandom::new(0);
        world.tick_researcher(&kwd, enemy, 4.9, 0.25, &mut rng);
        assert_eq!(
            world.creature(enemy).unwrap().ai_state,
            Some(crate::world::AiState::Chicken)
        );
        // Ровно в срок курица ещё стоит: истечение строго после конца.
        world.tick_researcher(&kwd, enemy, 5.0, 0.25, &mut rng);
        assert_eq!(
            world.creature(enemy).unwrap().ai_state,
            Some(crate::world::AiState::Chicken)
        );
        world.tick_researcher(&kwd, enemy, 5.25, 0.25, &mut rng);
        assert_eq!(
            world.creature(enemy).unwrap().ai_state,
            Some(crate::world::AiState::Idle)
        );
    }

    /// `SIGHT_OF_EVIL`: тайлы под окном видны хранителю без исследования.
    #[test]
    fn sight_of_evil_reveals_temporarily() {
        let mut shot = process_shot(ShotProcessType::SightOfEvil);
        shot.health = 30;
        let (kwd, mut world) = world_with(9, vec![1; 9], vec![shot]);
        world.enable_fog_of_war(&kwd, PLAYER);

        assert!(world.create_shot(&kwd, 1, 3, 0, PLAYER, [4.0, 1.0, 0.0], None, None));
        world.update_fog_of_war(&kwd, 0.25);
        let fog = world.fog_of_war().expect("fog");
        assert!(fog.is_visible((4, 0), false));
        assert!(!fog.is_explored((4, 0)));
    }

    /// U28: стена останавливает выстрел; `DIE_WHEN_HIT_SOLID` удаляет его.
    #[test]
    fn shot_dies_on_solid_wall() {
        let (kwd, mut world) = world_with(
            4,
            vec![1, 1, 2, 1],
            vec![shot_definition(
                1,
                shot_flag::DIE_WHEN_HIT_SOLID,
                0,
                5,
                ShotDamageType::None,
                ShotCollideType::None,
            )],
        );
        world.add_shot(shot_at([0.5, 1.0, 0.0], [2.0, 0.0, 0.0], 5));
        world.tick_shots(&kwd, 1.0 / 30.0);
        assert!(world.shots().is_empty());
    }

    /// Вода и лава выстрел не убивают: `HIT_WATER`/`HIT_LAVA` в Java —
    /// только эффекты вида, летящий выстрел пересекает такой тайл дальше.
    #[test]
    fn shot_survives_water_and_lava_crossing() {
        let mut water = shot_definition(
            1,
            0,
            shot_process_flag::HIT_WATER,
            5,
            ShotDamageType::None,
            ShotCollideType::None,
        );
        water.hit_water_shot_id = 3;
        let (kwd, mut world) = world_with(
            3,
            vec![1, 3, 1],
            vec![
                water,
                shot_definition(
                    3,
                    0,
                    0,
                    2,
                    ShotDamageType::None,
                    ShotCollideType::None,
                ),
            ],
        );
        world.add_shot(shot_at([0.1, 1.0, 0.0], [1.0, 0.0, 0.0], 5));
        // Ход на тайл воды (террейн 3): выстрел жив и тот же.
        world.tick_shots(&kwd, 1.0 / 30.0);
        assert_eq!(world.shots().len(), 1);
        assert_eq!(world.shots()[0].shot_id, 1);
        assert_eq!(world.shots()[0].health, 5);
        // И дальше, за воду.
        world.tick_shots(&kwd, 1.0 / 30.0);
        assert_eq!(world.shots()[0].shot_id, 1);

        let mut lava = shot_definition(
            1,
            0,
            shot_process_flag::HIT_LAVA,
            5,
            ShotDamageType::None,
            ShotCollideType::None,
        );
        lava.hit_lava_shot_id = 4;
        let (kwd, mut world) = world_with(
            3,
            vec![1, 4, 1],
            vec![
                lava,
                shot_definition(
                    4,
                    0,
                    0,
                    2,
                    ShotDamageType::None,
                    ShotCollideType::None,
                ),
            ],
        );
        world.add_shot(shot_at([0.1, 1.0, 0.0], [1.0, 0.0, 0.0], 5));
        world.tick_shots(&kwd, 1.0 / 30.0);
        assert_eq!(world.shots().len(), 1);
        assert_eq!(world.shots()[0].shot_id, 1);
    }

    /// `fireShot`: выстрел существа летит при скорости > 0 без
    /// `MOVE_TOWARDS_TARGET`, а выстрел ловушки тем же выстрелом — нет.
    #[test]
    fn creature_shot_flies_without_move_towards_target() {
        let (kwd, mut world) = world_with(
            5,
            vec![1; 5],
            vec![shot_definition(
                1,
                0,
                0,
                5,
                ShotDamageType::HitThing,
                ShotCollideType::EnemyCreatures,
            )],
        );
        let shooter = world.push_test_creature([0.0, 0.0], PLAYER, false, false);
        let enemy = world.push_test_creature([2.0, 0.0], ENEMY, false, false);
        assert!(world.fire_shot(
            &kwd,
            1,
            10,
            0,
            PLAYER,
            [0.0, 1.0, 0.0],
            Some(enemy),
            Some(ShotSource::Creature(shooter)),
            0.0,
        ));
        assert_eq!(world.shots().len(), 1);

        // Тот же выстрел от ловушки без MOVE_TOWARDS_TARGET не летит.
        let (kwd, mut world) = world_with(
            5,
            vec![1; 5],
            vec![shot_definition(
                1,
                0,
                0,
                5,
                ShotDamageType::HitThing,
                ShotCollideType::EnemyCreatures,
            )],
        );
        let enemy = world.push_test_creature([2.0, 0.0], ENEMY, false, false);
        assert!(!world.fire_shot(
            &kwd,
            1,
            10,
            0,
            PLAYER,
            [0.0, 1.0, 0.0],
            Some(enemy),
            Some(ShotSource::Trap(0)),
            0.0,
        ));
        assert!(world.shots().is_empty());
    }

    /// `ShotSystem.isTrapHit`: летящий выстрел по врагам бьёт вооружённую
    /// не-blueprint не-скрытую ловушку врага и эмитит `hitThing`-эффект.
    #[test]
    fn flying_shot_hits_armed_enemy_trap() {
        let mut shot = shot_definition(
            1,
            shot_flag::DIE_WHEN_HIT_THING,
            0,
            5,
            ShotDamageType::HitThing,
            ShotCollideType::EnemyCreatures,
        );
        shot.hit_thing_effect_id = 42;
        let (kwd, mut world) = world_with(5, vec![1; 5], vec![shot]);
        world.traps.push(crate::world::WorldTrap {
            trap_id: 1,
            owner_id: ENEMY,
            armed: true,
            mana_generation: 0,
            point: Some((2, 0)),
            blueprint: false,
            hidden: false,
            health: 50,
            max_health: 50,
            health_gain: 0,
            health_gain_time: None,
            built_at: 0.0,
            recharged_time: 0.0,
            charge_start_time: None,
            threat: 0,
            threat_end_time: 0.0,
            removed: false,
        });

        world.add_shot(shot_at([0.0, 1.0, 0.0], [0.5, 0.0, 0.0], 5));
        for _ in 0..12 {
            world.tick_shots(&kwd, 1.0 / 30.0);
        }

        assert_eq!(world.traps()[0].health, 40);
        assert!(world.shots().is_empty());
        let effects = world.take_generated_effects();
        assert!(effects.iter().any(|effect| effect.effect_id == 42));
    }

    /// `CHICKEN` прерывает `CAST_SPELL` (и снимает отложенный каст):
    /// курица не должна выстрелить уже превращённой.
    #[test]
    fn chicken_interrupts_caster_and_clears_pending_cast() {
        let (kwd, mut world) = world_with(
            5,
            vec![1; 5],
            vec![process_shot(ShotProcessType::Chicken)],
        );
        let enemy = world.push_test_creature([2.0, 0.0], ENEMY, false, false);
        world.creatures[enemy.0].ai_state = Some(crate::world::AiState::CastSpell);
        world.creatures[enemy.0].cast_pending = Some((9, super::super::creatures::CreatureCastTarget::Creature(enemy)));

        assert!(world.create_shot(&kwd, 1, 5, 0, PLAYER, [0.0, 1.0, 0.0], Some(enemy), None));
        let creature = world.creature(enemy).unwrap();
        assert_eq!(creature.ai_state, Some(crate::world::AiState::Chicken));
        assert_eq!(creature.cast_pending, None);
    }

    /// FreezeSystem needs CreatureAi: possession defers thaw without restarting the timer.
    #[test]
    fn expired_freeze_waits_for_possession_to_end() {
        let (kwd, mut world) = world_with(5, vec![1; 5], vec![process_shot(ShotProcessType::Freeze)]);
        let enemy = world.push_test_creature([2.0, 0.0], ENEMY, false, false);
        world.creatures[enemy.0].possessed_movement =
            Some(super::super::creatures::PossessedMovement::new([0.0, 0.0], 0.0, 0.0));

        assert!(world.create_shot(&kwd, 1, 5, 0, PLAYER, [0.0, 1.0, 0.0], Some(enemy), None));
        assert!(!world.creatures[enemy.0].frozen.unwrap().applied_to_ai);
        world.tick_freeze(5.0);
        assert!(world.creatures[enemy.0].frozen.is_some());
        assert!(world.creatures[enemy.0].possessed_movement.is_some());
        assert_ne!(world.creatures[enemy.0].ai_state(), Some(super::super::AiState::Stunned));

        assert!(world.end_possession(enemy));
        world.tick_freeze(5.0);
        assert!(world.creatures[enemy.0].frozen.is_none());
        assert!(world.creatures[enemy.0].landed_pending_idle);
    }

    /// Мгновенный `HIT_THING` с неположительным уроном применяет
    /// `setDamage` как есть — лечение проходит (летящий путь — нет).
    #[test]
    fn instant_negative_damage_heals_target() {
        let (kwd, mut world) = world_with(
            5,
            vec![1; 5],
            vec![shot_definition(
                1,
                0,
                0,
                5,
                ShotDamageType::HitThing,
                ShotCollideType::AllCreatures,
            )],
        );
        let friend = world.push_test_creature([2.0, 0.0], PLAYER, false, false);
        world.creatures[friend.0].health.as_mut().unwrap().current = 50;

        assert!(world.create_shot(
            &kwd,
            1,
            -20,
            0,
            PLAYER,
            [0.0, 1.0, 0.0],
            Some(friend),
            None,
        ));
        world.tick_health(&kwd, 0.0, 0.0);
        assert_eq!(world.creature(friend).unwrap().health.unwrap().current, 70);
    }

    /// `RAISE_DEAD`: новое существо наследует триггер и идентичность прежнего тела.
    #[test]
    fn raise_dead_preserves_trigger_and_identity() {
        let (kwd, mut world) = world_with(
            5,
            vec![1; 5],
            vec![process_shot(ShotProcessType::RaiseDead)],
        );
        let body = world.push_test_creature([2.0, 0.0], ENEMY, false, false);
        world.creatures[body.0].condition = crate::world::CreatureCondition::Dead;
        world.creatures[body.0].trigger_id = Some(7);
        world.creatures[body.0].name = "Skeleton's former name".into();
        world.creatures[body.0].blood_type = "AB+".into();

        assert!(world.create_shot(&kwd, 1, 1, 0, PLAYER, [0.0, 1.0, 0.0], Some(body), None));
        let raised: Vec<_> = world
            .creatures()
            .filter(|&(id, _)| id != body)
            .collect();
        assert_eq!(raised.len(), 1);
        assert_eq!(raised[0].1.trigger_id, Some(7));
        assert_eq!(raised[0].1.name(), "Skeleton's former name");
        assert_eq!(raised[0].1.blood_type(), "AB+");
    }

    /// U28: `DIE_OVER_TIME` — истечение по тактам; на смерти остаётся
    /// дочерний `death_shot_id` с данными и целью родителя.
    #[test]
    fn shot_expires_and_leaves_child_shot() {
        let mut parent = shot_definition(
            1,
            shot_flag::DIE_OVER_TIME,
            0,
            2,
            ShotDamageType::None,
            ShotCollideType::None,
        );
        parent.death_shot_id = 2;
        let child = shot_definition(
            2,
            0,
            0,
            3,
            ShotDamageType::None,
            ShotCollideType::None,
        );
        let (kwd, mut world) = world_with(3, vec![1; 3], vec![parent, child]);
        world.add_shot(shot_at([1.0, 1.0, 0.0], [0.0; 3], 2));

        world.tick_shots(&kwd, 1.0 / 30.0);
        assert_eq!(world.shots().len(), 1);
        assert_eq!(world.shots()[0].health, 1);

        world.tick_shots(&kwd, 1.0 / 30.0);
        assert_eq!(world.shots().len(), 1);
        let child = &world.shots()[0];
        assert_eq!(child.shot_id, 2);
        assert_eq!(child.health, 3);
        assert_eq!(child.owner_id, PLAYER);
        assert_eq!(child.velocity, [0.0; 3]);
    }
}
