//! Порт пыток: `CreatureTorturingSystem`, `RoomTortureeControl`,
//! задача `Torture` (работа палача) — OpenKeeper, GPL-3.0-or-later.
//!
//! Жертва на устройстве раз в `(tps+1)/tps` секунд получает
//! `tortureHpChange` здоровья (в `HealthSystem`) и секунду пыток;
//! по накоплении `tortureTimeToConvert` чужой становится своим
//! (или умирает с шансом `TORTURE_CHANCE_OF_DYING_WHEN_CONVERTED` и
//! пытка начинается заново). Своя жертва получает настроение
//! `tortureMoodChange` в секунду. Палач с работой TORTURE бьёт
//! жертву на устройстве, а без жертвы сам ложится на устройство —
//! устройство при этом занято и жертву на него не кладут.
//!
//! Событие шока электростула (`CreatureTorturingSystem.playTortureSounds`
//! + `CreatureViewSystem.isShockDue`): первый шок при посадке, затем каждые
//! 6 с (3 с электрошока + 3 с сидения), без кадров анимации скелета.
//!
//! Не перенесено: укладка жертв при перестройке комнаты
//! (`refreshDevices` — при потере устройств жертвы освобождаются только
//! при снятии комнаты).

use std::collections::{BTreeMap, HashSet};

use ok_assets::kwd::creatures::{animation_type, creature_flag2, Creature};
use ok_assets::kwd::variables::MiscType;
use ok_assets::kwd::KwdFile;

use crate::movement::{position_tile, PlanePoint};
use crate::navigation::{offset, room_accessible, JavaRandom, PathFinder, Point};

use super::events::{GameEvent, GameEventType, ThingFlag};
use super::mood::REASON_OTHER;
use super::pay::misc_value;
use super::research_work::AiState;
use super::{World, WorldCreatureId, WorldObjectId};

#[cfg(test)]
mod tests {
    use super::*;
    use ok_assets::kwd::catalog::{room_flag, Room};
    use ok_assets::kwd::creatures::{job_type, CreatureAttributes, JobPreference};
    use ok_assets::kwd::terrain::{terrain_flag, Terrain};
    use ok_assets::kwd::things::{thing_creature_flag, CreatureThing, KeeperCreature, Thing};
    use ok_assets::kwd::variables::{MiscVariable, Variables};
    use ok_assets::kwd::{BridgeTerrainType, GameMap, KwdFile, LevelInfo, Tile};

    const OWNER: u8 = 3;
    const ENEMY: u8 = 4;

    fn fixture() -> (KwdFile, World) {
        fixture_with(8, false, 3.0)
    }

    fn fixture_with(
        device_object: u8,
        electrocutable: bool,
        time_to_convert: f32,
    ) -> (KwdFile, World) {
        let kwd = KwdFile {
            level: Some(LevelInfo { ticks_per_sec: 30, ..LevelInfo::default() }),
            map: Some(GameMap {
                width: 12,
                height: 8,
                tiles: (0..8)
                    .flat_map(|y| {
                        (0..12).map(move |x| Tile {
                            terrain_id: if (1..=3).contains(&x) && (1..=3).contains(&y) {
                                12
                            } else {
                                1
                            },
                            player_id: OWNER,
                            bridge: BridgeTerrainType::None,
                            unknown: 0,
                        })
                    })
                    .collect(),
            }),
            terrain_tiles: Some(
                [
                    (1, terrain_flag::OWNABLE),
                    (12, terrain_flag::ROOM | terrain_flag::OWNABLE),
                ]
                .into_iter()
                .map(|(id, flags)| {
                    (
                        id,
                        Terrain { terrain_id: id, flags, ..Terrain::default() },
                    )
                })
                .collect(),
            ),
            rooms_by_terrain_id: Some(
                [Room {
                    room_id: 12,
                    terrain_id: 12,
                    name: "Torture Chamber".to_string(),
                    flags: room_flag::SPECIAL_TILES,
                    objects: [device_object, 0, 0, 0, 0, 0, 0, 0],
                    ..Room::default()
                }]
                .into_iter()
                .map(|room| (room.terrain_id, room))
                .collect(),
            ),
            creatures: Some(
                [
                    (
                        2,
                        Creature {
                            creature_id: 2,
                            flags: if electrocutable {
                                ok_assets::kwd::creatures::creature_flag::CAN_BE_ELECTROCUTED
                            } else {
                                0
                            },
                            attributes: CreatureAttributes {
                                width: 0.75,
                                hp: 100,
                                speed: 2.0,
                                torture_hp_change: -5,
                                torture_mood_change: 100,
                                torture_time_to_convert: time_to_convert,
                                ..CreatureAttributes::default()
                            },
                            ..Creature::default()
                        },
                    ),
                    (
                        3,
                        Creature {
                            creature_id: 3,
                            happy_jobs: [
                                JobPreference {
                                    job_type: job_type::TORTURE,
                                    chance: 100,
                                    ..JobPreference::default()
                                },
                                JobPreference::default(),
                                JobPreference::default(),
                            ],
                            attributes: CreatureAttributes {
                                width: 0.75,
                                hp: 100,
                                speed: 2.0,
                                ..CreatureAttributes::default()
                            },
                            ..Creature::default()
                        },
                    ),
                ]
                .into(),
            ),
            vars: Variables {
                variables: [(
                    MiscType::TortureChanceOfDyingWhenConverted.value(),
                    MiscVariable { variable_id: 234, value: 0.0, unknown1: 0, unknown2: 0 },
                )]
                .into_iter()
                .collect(),
                ..Variables::default()
            },
            things: Some(vec![
                Thing::KeeperCreature(KeeperCreature {
                    player_id: ENEMY,
                    base: CreatureThing {
                        creature_id: 2,
                        pos_x: 2,
                        pos_y: 2,
                        level: 1,
                        initial_health: 100,
                        flags: thing_creature_flag::WILL_FIGHT,
                        ..CreatureThing::default()
                    },
                    ..KeeperCreature::default()
                }),
                Thing::KeeperCreature(KeeperCreature {
                    player_id: OWNER,
                    base: CreatureThing {
                        creature_id: 3,
                        pos_x: 6,
                        pos_y: 5,
                        level: 1,
                        initial_health: 100,
                        flags: thing_creature_flag::WILL_FIGHT,
                        ..CreatureThing::default()
                    },
                    ..KeeperCreature::default()
                }),
            ]),
            ..KwdFile::default()
        };
        let world = World::new(&kwd, &[OWNER, ENEMY]).expect("world");
        (kwd, world)
    }

    #[test]
    fn victim_is_tortured_and_converted() {
        let (kwd, mut world) = fixture();
        let victim = WorldCreatureId(0);
        world.tick_torturing(&kwd, 1.0 / 30.0);
        assert!(world.creatures[victim.0].tortured);
        assert!(world.creatures[victim.0].tortured_info.is_some());
        assert_eq!(world.creatures[victim.0].control_id, OWNER);
        // Здоровье падает на torture_hp_change раз в интервал.
        world.game_time = 1.1;
        world.tick_health(&kwd, 1.1, 1.0 / 30.0);
        assert_eq!(world.creatures[victim.0].health.expect("health").current, 95);
        // Секунды пыток: 1, 2 — ещё враг; 3 — обращение.
        world.tick_torturing(&kwd, 1.0 / 30.0);
        assert_eq!(world.creatures[victim.0].owner_id, ENEMY);
        world.game_time = 2.2;
        world.tick_torturing(&kwd, 1.0 / 30.0);
        assert_eq!(world.creatures[victim.0].owner_id, ENEMY);
        world.game_time = 3.3;
        world.tick_torturing(&kwd, 1.0 / 30.0);
        assert_eq!(world.creatures[victim.0].owner_id, OWNER);
        assert!(!world.creatures[victim.0].tortured);
        assert!(world.creatures[victim.0].tortured_info.is_none());
    }

    /// Шок электростула (`isShockDue`): первый при посадке, затем каждые
    /// 6 с (3 с электрошока + 3 с сидения); субъект — стул, цель — жертва.
    #[test]
    fn electric_chair_shocks_on_electrocution_cycle() {
        let (kwd, mut world) = fixture_with(ELECTRIC_CHAIR_OBJECT_ID, true, 100.0);
        world.tick_torturing(&kwd, 1.0 / 30.0);
        let events: Vec<_> = world
            .take_game_events()
            .into_iter()
            .filter(|event| event.event_type == GameEventType::TortureElectrocuted)
            .collect();
        assert_eq!(events.len(), 1, "первый шок при посадке");
        assert_eq!(events[0].subject_kind, Some(ThingFlag::Object));
        assert_eq!(events[0].subject_id, i32::from(ELECTRIC_CHAIR_OBJECT_ID));
        assert_eq!(events[0].target_kind, Some(ThingFlag::Creature));
        assert_eq!(events[0].target_id, 2);
        for (time, expected) in [(3.0, 0), (5.9, 0), (6.0, 1), (9.0, 0), (12.0, 1)] {
            world.game_time = time;
            world.tick_torturing(&kwd, 1.0 / 30.0);
            let count = world
                .take_game_events()
                .iter()
                .filter(|event| event.event_type == GameEventType::TortureElectrocuted)
                .count();
            assert_eq!(count, expected, "t={time}");
        }
    }

    #[test]
    fn torturer_whips_victim() {
        let (kwd, mut world) = fixture();
        world.tick_torturing(&kwd, 1.0 / 30.0);
        let torturer = WorldCreatureId(1);
        let mut rng = JavaRandom::new(3);
        world.tick_researcher(&kwd, torturer, 0.0, 1.0 / 30.0, &mut rng);
        let work = world.creatures[torturer.0].torture_work.expect("torture assigned");
        assert!(work.whip);
        world.creatures[torturer.0].pose.position = work.position;
        world.creatures[torturer.0].stop_navigation();
        world.tick_researcher(&kwd, torturer, 0.1, 1.0 / 30.0, &mut rng);
        assert!(world.creatures[torturer.0].torture_work.expect("work").started);
    }

    #[test]
    fn self_torture_blocks_device() {
        let (kwd, mut world) = fixture();
        // Убираем жертву: палач ложится сам и занимает устройство.
        world.creatures[0].pose.position = [9.0, 6.0];
        let torturer = WorldCreatureId(1);
        let mut rng = JavaRandom::new(3);
        world.tick_researcher(&kwd, torturer, 0.0, 1.0 / 30.0, &mut rng);
        let work = world.creatures[torturer.0].torture_work.expect("self torture assigned");
        assert!(!work.whip);
        world.creatures[torturer.0].pose.position = work.position;
        world.creatures[torturer.0].stop_navigation();
        world.tick_researcher(&kwd, torturer, 0.1, 1.0 / 30.0, &mut rng);
        assert!(world.creatures[torturer.0].torture_work.expect("work").started);
        world.creatures[0].pose.position = [2.0, 2.0];
        let room_index = world
            .rooms
            .iter()
            .position(|room| room.room_id == 12)
            .expect("torture room") as u32;
        assert!(world.store_victim(&kwd, room_index, WorldCreatureId(0), (2, 2)).is_none());
    }
}

/// `RoomTortureeControl.ELECTRIC_CHAIR_OBJECT_ID`.
const ELECTRIC_CHAIR_OBJECT_ID: u8 = 61;
/// `CreatureViewSystem.ELECTROCUTION_TIME`: электростул бьёт жертву 3 с,
/// затем даёт ей сидеть 3 с; событие шока — в начале каждого электрошока.
const ELECTROCUTION_TIME: f64 = 3.0;
/// Период событий шока (`isShockDue`): начало электрошока каждые
/// `2 * ELECTROCUTION_TIME` секунд, первый — сразу при посадке.
const SHOCK_CYCLE_SECONDS: f64 = ELECTROCUTION_TIME * 2.0;
/// `RoomTortureeControl.TORTURE_COALS_OBJECT_ID` / `TORTURE_WATER_OBJECT_ID`:
/// подставки под колёсами жертв не держат.
const TROUGH_OBJECT_IDS: [u8; 2] = [62, 63];
/// Что знает палач о хранителе жертвы (`CreatureTorturingSystem`).
const INFO_ARTISAN: i32 = 3;
const INFO_THINKER: i32 = 4;
const INFO_FIGHTER: i32 = 5;
const INFO_ARTISAN_2: i32 = 7;
const INFO_FIGHTER_2: i32 = 8;
const INFO_THINKER_2: i32 = 9;
const INFO_ANY: i32 = 10;
const INFO_ROOM: i32 = 11;

/// Порт компонента `CreatureTortured`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CreatureTorturedInfo {
    pub time_tortured: f64,
    pub torture_check_time: f64,
    pub health_check_time: f64,
    pub device: WorldObjectId,
    /// Внутреннее: информация о хранителе уже рассказана (`revealInformation` срабатывает один раз при уходе из множества пыток смертью).
    revealed: bool,
    /// Внутреннее: время следующего события шока электростула
    /// (`CreatureViewState` в порту нет, цикл ведёт сама пытка).
    next_shock_time: f64,
}

/// Задача `Torture` палача.
#[derive(Debug, Clone, Copy)]
pub struct TortureWork {
    pub room_index: u32,
    pub device: WorldObjectId,
    pub device_tile: Point,
    pub position: PlanePoint,
    pub face: Point,
    /// `true` — бьёт жертву на устройстве, `false` — сам на устройстве.
    pub whip: bool,
    /// `TaskComponent.taskStarted` (устройство занято добровольцем).
    pub started: bool,
}

/// Хранилище жертв одной Пыточной (`RoomTortureeControl`).
#[derive(Debug, Default)]
pub struct TortureStorage {
    /// `(жертва, устройство)` по порядку вселения.
    pub victims: Vec<(WorldCreatureId, WorldObjectId)>,
}

/// Что палач знает о хранителе (`KeeperInformation`).
#[derive(Debug, Default, Clone)]
pub struct KeeperInfo {
    pub told: HashSet<i32>,
    pub rooms_revealed: HashSet<u32>,
}

fn center(tile: Point) -> PlanePoint {
    [f32::from(tile.0), f32::from(tile.1)]
}

fn manhattan(a: Point, b: Point) -> u32 {
    u32::from(a.0.abs_diff(b.0)) + u32::from(a.1.abs_diff(b.1))
}

/// `CreatureTorturingSystem.getTortureInterval`.
pub(super) fn torture_interval(ticks_per_second: i32) -> f64 {
    f64::from(ticks_per_second + 1) / f64::from(ticks_per_second.max(1))
}

impl World {
    /// Комната названа «Torture Chamber».
    pub(super) fn is_torture_room(kwd: &KwdFile, room: &super::RoomInstance) -> bool {
        kwd.rooms_by_terrain_id
            .as_ref()
            .and_then(|rooms| rooms.get(&room.terrain_id))
            .is_some_and(|definition| definition.name.eq_ignore_ascii_case("Torture Chamber"))
    }

    /// Устройства комнаты (`getDevices`): мебель пола и стен без
    /// подставок с углями и водой.
    fn torture_devices(&self, kwd: &KwdFile, room_index: u32) -> Vec<(WorldObjectId, Point)> {
        let Some(room) = self.rooms.get(room_index as usize) else {
            return Vec::new();
        };
        let Some(def) = kwd
            .rooms_by_terrain_id
            .as_ref()
            .and_then(|rooms| rooms.get(&room.terrain_id))
        else {
            return Vec::new();
        };
        let mut ids: Vec<u8> = def.objects[0..6].iter().copied().filter(|&id| id != 0).collect();
        ids.retain(|id| !TROUGH_OBJECT_IDS.contains(id));
        self.objects()
            .filter(|(_, object)| {
                ids.contains(&object.object_id)
                    && position_tile([object.position[0], object.position[2]])
                        .is_some_and(|tile| {
                            self.tile(tile.0, tile.1).and_then(|t| t.room_id)
                                == Some(room_index)
                        })
            })
            .filter_map(|(id, object)| {
                position_tile([object.position[0], object.position[2]]).map(|tile| (id, tile))
            })
            .collect()
    }

    fn device_victim(&self, room_index: u32, device: WorldObjectId) -> Option<WorldCreatureId> {
        self.tortures
            .get(&room_index)?
            .victims
            .iter()
            .find(|(_, held_device)| *held_device == device)
            .map(|(victim, _)| *victim)
    }

    /// Устройство занято добровольцем (`isTorturedVoluntarily`):
    /// палач с начатой задачей TORTURE без жертвы на этом устройстве.
    fn device_volunteered(&self, device: WorldObjectId) -> bool {
        self.creatures.iter().any(|creature| {
            creature.torture_work.is_some_and(|work| {
                !work.whip && work.started && work.device == device
            })
        })
    }

    /// `RoomTortureeControl.addItem`: жертва на ближайшее свободное
    /// устройство к точке сброса; электростул убивает неэлектропригодных.
    pub(super) fn store_victim(
        &mut self,
        kwd: &KwdFile,
        room_index: u32,
        victim: WorldCreatureId,
        dropped_at: Point,
    ) -> Option<WorldObjectId> {
        let devices = self.torture_devices(kwd, room_index);
        let mut best: Option<(u32, WorldObjectId, Point)> = None;
        for (device, tile) in devices {
            if self.device_victim(room_index, device).is_some() || self.device_volunteered(device) {
                continue;
            }
            let score = manhattan(dropped_at, tile);
            if best.is_none_or(|(best_score, _, _)| score < best_score) {
                best = Some((score, device, tile));
            }
        }
        let (_, device, _) = best?;
        let owner = self.rooms[room_index as usize].owner_id;
        let device_position = self.object(device)?.position;
        {
            let creature = &mut self.creatures[victim.0];
            creature.tortured = true;
            creature.control_id = owner;
            creature.pose.position = [device_position[0], device_position[2]];
            creature.hauled_by = None;
            creature.stop_navigation();
            creature.tortured_info = Some(CreatureTorturedInfo {
                time_tortured: 0.0,
                torture_check_time: self.game_time,
                health_check_time: self.game_time,
                device,
                revealed: false,
                // Первый шок — сразу при посадке (`isShockDue`).
                next_shock_time: self.game_time,
            });
        }
        self.tortures
            .entry(room_index)
            .or_default()
            .victims
            .push((victim, device));
        // `killIfNotElectrocutable`.
        let electrocutable = kwd
            .creatures
            .as_ref()
            .and_then(|defs| defs.get(&self.creatures[victim.0].creature_id))
            .is_some_and(|def| def.has_flag(ok_assets::kwd::creatures::creature_flag::CAN_BE_ELECTROCUTED));
        let device_kind = self.object(device).map(|object| object.object_id);
        if device_kind == Some(ELECTRIC_CHAIR_OBJECT_ID) && !electrocutable {
            if let Some(health) = self.creatures[victim.0].health {
                self.set_damage(victim, health.current);
            }
        }
        Some(device)
    }

    /// Снять жертву с устройства (`leaveDevice`).
    fn leave_device(&mut self, victim: WorldCreatureId) {
        for storage in self.tortures.values_mut() {
            storage.victims.retain(|(id, _)| *id != victim);
        }
    }

    fn torture_room_of(&self, victim: WorldCreatureId) -> Option<u32> {
        self.tortures
            .iter()
            .find(|(_, storage)| storage.victims.iter().any(|(id, _)| *id == victim))
            .map(|(room_index, _)| *room_index)
    }

    /// Порт `CreatureTorturingSystem.processTick`.
    pub(super) fn tick_torturing(&mut self, kwd: &KwdFile, _tpf: f32) {
        let interval = torture_interval(i32::from(self.logic_ticks_per_second()));
        let chance_dying =
            misc_value(kwd, MiscType::TortureChanceOfDyingWhenConverted) as i32;
        let now = self.game_time;

        // Новые жертвы: сброс в Пыточную и спавн на чужой территории
        // (`tortureOrImprisonment` / `getCreatureStateByMapLocation`).
        let newcomers: Vec<(WorldCreatureId, u32, Point)> = self
            .creatures
            .iter()
            .enumerate()
            .filter(|(_, creature)| {
                !creature.removed
                    && !creature.imprisoned
                    && creature.tortured_info.is_none()
                    && creature.hauled_by.is_none()
                    && creature.condition == super::CreatureCondition::Mobile
            })
            .filter_map(|(index, creature)| {
                let tile = position_tile(creature.pose.position)?;
                let room_index = self.tile(tile.0, tile.1)?.room_id?;
                let room = self.rooms.get(room_index as usize)?;
                (Self::is_torture_room(kwd, room)
                    && !room.destroyed
                    && room.owner_id != creature.owner_id)
                .then_some((WorldCreatureId(index), room_index, tile))
            })
            .collect();
        for (victim, room_index, tile) in newcomers {
            self.store_victim(kwd, room_index, victim, tile);
        }

        let victims: Vec<WorldCreatureId> = self
            .creatures
            .iter()
            .enumerate()
            .filter(|(_, creature)| creature.tortured_info.is_some())
            .map(|(index, _)| WorldCreatureId(index))
            .collect();
        for victim in victims {
            let Some(info) = self.creatures[victim.0].tortured_info else {
                continue;
            };
            let creature = &self.creatures[victim.0];
            if creature.removed {
                self.leave_device(victim);
                self.creatures[victim.0].tortured_info = None;
                continue;
            }
            // Смерть в пытках: враг рассказывает о хранителе один раз.
            if creature.condition == super::CreatureCondition::Dead && !info.revealed {
                if let Some(room_index) = self.torture_room_of(victim) {
                    let chamber_owner = self.rooms[room_index as usize].owner_id;
                    if creature.owner_id != chamber_owner {
                        let victim_owner = creature.owner_id;
                        self.reveal_information(kwd, chamber_owner, victim_owner, creature.creature_id);
                    }
                }
                if let Some(info) = self.creatures[victim.0].tortured_info.as_mut() {
                    info.revealed = true;
                }
                continue;
            }
            if creature.hand_carried {
                continue;
            }
            let Some(room_index) = self.torture_room_of(victim) else {
                continue;
            };
            let chamber_owner = self.rooms[room_index as usize].owner_id;
            // Звуки пыток каждый такт (`playTortureSounds`).
            let device_kind = self.object(info.device).map(|object| object.object_id);
            if device_kind == Some(ELECTRIC_CHAIR_OBJECT_ID) {
                // `playTortureSounds` + `isShockDue`: шок в начале каждого
                // электрошока (3 с бьёт, 3 с сидит), первый — при посадке.
                // Побочных эффектов у события в Java нет, только звук/вид.
                if now >= info.next_shock_time {
                    let (creature_id, position) = {
                        let creature = &self.creatures[victim.0];
                        (creature.creature_id, creature.pose.position)
                    };
                    let mut event = GameEvent::new(GameEventType::TortureElectrocuted).about_object(
                        info.device,
                        ELECTRIC_CHAIR_OBJECT_ID,
                        [position[0], super::FLOOR_HEIGHT, position[1]],
                    );
                    event.target_kind = Some(ThingFlag::Creature);
                    event.target_id = i32::from(creature_id);
                    self.emit_game_event(event);
                    if let Some(info) = self.creatures[victim.0].tortured_info.as_mut() {
                        info.next_shock_time = now + SHOCK_CYCLE_SECONDS;
                    }
                }
            } else {
                let (creature_id, position) = {
                    let creature = &self.creatures[victim.0];
                    (creature.creature_id, creature.pose.position)
                };
                self.emit_game_event(
                    GameEvent::new(GameEventType::TortureWheel)
                        .about_creature(victim, creature_id, position),
                );
            }
            if now - info.torture_check_time < interval {
                continue;
            }
            let torture_check_time = info.torture_check_time + interval;
            let own = self.creatures[victim.0].owner_id == chamber_owner;
            if own {
                self.torture_for_a_second(kwd, victim);
            }
            let time_to_convert =
                f64::from(self.creatures[victim.0].torture_time_to_convert);
            if !own && info.time_tortured + 1.0 >= time_to_convert {
                if (self.fast_math.next_int(100) as i32) < chance_dying {
                    // Смерть вместо обращения; пытка начинается заново.
                    if let Some(health) = self.creatures[victim.0].health {
                        self.set_damage(victim, health.current);
                    }
                    if let Some(info) = self.creatures[victim.0].tortured_info.as_mut() {
                        info.time_tortured = 0.0;
                        info.torture_check_time = torture_check_time;
                    }
                    continue;
                }
                // Обращение (`convertCreature`).
                let old_owner = self.creatures[victim.0].owner_id;
                self.leave_device(victim);
                self.remove_lair(victim);
                {
                    let creature = &mut self.creatures[victim.0];
                    creature.tortured = false;
                    creature.tortured_info = None;
                    creature.owner_id = chamber_owner;
                    creature.control_id = chamber_owner;
                    creature.kill_player = None;
                    creature.ai_state = None;
                    creature.stop_navigation();
                }
                self.emit_game_event(
                    GameEvent::new(GameEventType::TortureConvertedByEnemy).to_player(old_owner),
                );
                self.emit_game_event(
                    GameEvent::new(GameEventType::TortureConverted).to_player(chamber_owner),
                );
                continue;
            }
            if let Some(info) = self.creatures[victim.0].tortured_info.as_mut() {
                info.time_tortured += 1.0;
                info.torture_check_time = torture_check_time;
            }
        }
    }

    /// `tortureForASecond`: своя жертва получает настроение пыток.
    fn torture_for_a_second(&mut self, kwd: &KwdFile, victim: WorldCreatureId) {
        let def = kwd
            .creatures
            .as_ref()
            .and_then(|defs| defs.get(&self.creatures[victim.0].creature_id));
        let Some(def) = def else { return };
        let change = def.attributes.torture_mood_change;
        if change == 0 {
            return;
        }
        if def.flags2.is_some_and(|flags| flags & creature_flag2::IS_EMOTIONLESS != 0) {
            return;
        }
        if let Some(mood) = self.creatures[victim.0].mood.as_mut() {
            mood.add(REASON_OTHER, i32::from(change));
        }
    }

    /// `CreatureTorturingSystem.revealInformation` (только комната —
    /// панель хранителя в порту не показывает остальное; выбор тот же).
    fn reveal_information(&mut self, kwd: &KwdFile, player: u8, victim_owner: u8, creature_id: i16) {
        let job_class = kwd
            .creatures
            .as_ref()
            .and_then(|defs| defs.get(&creature_id))
            .map_or(255, |def| def.job_class);
        let base: &[i32] = match job_class {
            0 => &[INFO_ARTISAN, INFO_ARTISAN_2, INFO_ANY],
            1 => &[INFO_THINKER, INFO_THINKER_2, INFO_ANY],
            2 => &[INFO_FIGHTER, INFO_FIGHTER_2, INFO_ANY],
            _ => &[INFO_ANY],
        };
        let entry = self.keeper_info.entry((player, victim_owner)).or_default();
        let mut info: Vec<i32> = base.iter().copied().filter(|item| !entry.told.contains(item)).collect();
        info.push(INFO_ROOM);
        let item = info[self.fast_math.next_int(info.len() as u32) as usize];
        if item != INFO_ROOM {
            entry.told.insert(item);
            return;
        }
        let revealed = entry.rooms_revealed.clone();
        for (index, room) in self.rooms.iter().enumerate() {
            if room.owner_id == victim_owner
                && !room.destroyed
                && !revealed.contains(&(index as u32))
            {
                entry.rooms_revealed.insert(index as u32);
                let tiles = room.coordinates.clone();
                drop(entry);
                if let Some(fog) = self.fog_of_war_mut() {
                    fog.reveal_script_tiles(&tiles, true);
                }
                return;
            }
        }
    }

    /// Снятие Пыточной (`RoomTortureeControl.destroy`): жертвы
    /// освобождаются под контроль своего владельца.
    pub(super) fn remove_torture_chamber(&mut self, room_index: u32) {
        let Some(storage) = self.tortures.remove(&room_index) else {
            return;
        };
        for (victim, _) in storage.victims {
            let Some(creature) = self.creatures.get_mut(victim.0) else {
                continue;
            };
            if creature.removed {
                continue;
            }
            creature.tortured = false;
            creature.tortured_info = None;
            creature.control_id = creature.owner_id;
            creature.ai_state = None;
            creature.stop_navigation();
        }
    }

    /// `TaskManager.assignTask(TORTURE)` из любимых работ: ближайшая
    /// Пыточная, случайное устройство, достижимое для палача.
    pub(super) fn try_assign_torture(
        &mut self,
        kwd: &KwdFile,
        id: WorldCreatureId,
        def: &Creature,
        time: f64,
        rng: &mut JavaRandom,
    ) -> bool {
        let creature = &self.creatures[id.0];
        let owner = creature.owner_id;
        if creature.worker || i16::from(owner) < crate::keeper::KEEPER1_ID {
            return false;
        }
        let Some(start) = position_tile(creature.pose.position) else {
            return false;
        };
        // `assignClosestRoomTask(TORTUREE)`: Пыточных нет — просьба.
        let has_torture_room = self
            .rooms
            .iter()
            .any(|room| room.owner_id == owner && Self::is_torture_room(kwd, room));
        if !has_torture_room {
            self.publish_room_wanted(owner, super::keeper_ai::WANTED_TORTUREE);
        }
        let creature = &self.creatures[id.0];
        let pathfinder = PathFinder::new(self, kwd, self.creature_agent(kwd, creature));
        let mut rooms: BTreeMap<u32, u32> = BTreeMap::new();
        for (index, room) in self.rooms.iter().enumerate() {
            if room.owner_id != owner || room.destroyed || !Self::is_torture_room(kwd, room) {
                continue;
            }
            if let Some(nearest) = room.coordinates.iter().map(|&t| manhattan(start, t)).min() {
                rooms.insert(nearest, index as u32);
            }
        }
        for room_index in rooms.into_values() {
            let devices = self.torture_devices(kwd, room_index);
            if devices.is_empty() {
                continue;
            }
            let (device, device_tile) = devices[rng.next_int(devices.len() as u32) as usize];
            if !pathfinder.is_reachable(start, device_tile) {
                continue;
            }
            let whip = self.device_victim(room_index, device).is_some();
            let (position, face) = self.torture_work_position(kwd, def, room_index, device_tile);
            let creature = &mut self.creatures[id.0];
            creature.clear_tasks();
            creature.torture_work = Some(TortureWork {
                room_index,
                device,
                device_tile,
                position,
                face,
                whip,
                started: false,
            });
            let _ = time;
            return true;
        }
        false
    }

    fn torture_work_position(
        &self,
        kwd: &KwdFile,
        def: &Creature,
        room_index: u32,
        tile: Point,
    ) -> (PlanePoint, Point) {
        let mut position = center(tile);
        let mut face = tile;
        if let Some((object_id, object_position, on_wall)) = self.furniture_at(kwd, room_index, tile) {
            let width = kwd
                .objects
                .as_ref()
                .and_then(|objects| objects.get(&object_id))
                .map_or(0.0, |object| object.width);
            let distance = (width + def.attributes.width) * 0.5;
            let angle = if on_wall {
                (f32::from(tile.0) - object_position[0])
                    .atan2(object_position[2] - f32::from(tile.1))
                    - std::f32::consts::PI / 8.0
            } else {
                let random = super::get_tile_random((i32::from(tile.0), i32::from(tile.1)), 2048);
                random as f32 * std::f32::consts::TAU / 2048.0
            };
            position = [
                object_position[0] + angle.sin() * distance,
                object_position[2] - angle.cos() * distance,
            ];
            if on_wall {
                let dx = (object_position[0] - f32::from(tile.0)).signum() as i32;
                let dz = (object_position[2] - f32::from(tile.1)).signum() as i32;
                face = offset(tile, dx, dz).unwrap_or(tile);
            }
        }
        (position, face)
    }

    /// `WORK.update` для `Torture`: стоять и бить (или лежать и терпеть).
    pub(super) fn torture_work_update(
        &mut self,
        kwd: &KwdFile,
        id: WorldCreatureId,
        def: &Creature,
        time: f64,
        rng: &mut JavaRandom,
    ) {
        let Some(mut task) = self.creatures[id.0].torture_work else {
            return;
        };
        let room_ok = self.rooms.get(task.room_index as usize).is_some_and(|room| {
            room.owner_id == self.creatures[id.0].owner_id && !room.destroyed
        });
        let victim_now = self.device_victim(task.room_index, task.device).is_some();
        let device_exists = self.object(task.device).is_some();
        if !room_ok || task.whip != victim_now || (!task.whip && !device_exists) {
            self.change_state(kwd, id, def, AiState::Idle, time, rng);
            return;
        }
        let creature = &self.creatures[id.0];
        let at_target = creature.is_at_work_target(center(task.device_tile), task.position);
        if at_target {
            task.started = true;
            self.creatures[id.0].torture_work = Some(task);
        } else if creature.navigation().is_none() {
            self.creatures[id.0].torture_work = Some(task);
            self.navigate_creature_to_work(
                kwd,
                id,
                center(task.device_tile),
                Some(task.position),
                Some(task.face),
                time,
            );
        } else {
            self.creatures[id.0].torture_work = Some(task);
        }
    }
}
