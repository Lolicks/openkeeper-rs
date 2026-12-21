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
//! и `CreatureViewSystem.isShockDue`): первый шок при посадке, затем каждые
//! 6 с (3 с электрошока + 3 с сидения), без кадров анимации скелета.
//!
//! Перестройка комнаты (`refreshDevices`): в `TortureChamberController.construct`
//! после стройки мебель новая — жертвы с исчезнувшим устройством
//! укладываются заново немедленно (`refresh_devices`, зовётся из
//! `construct_single_room_furniture`). Ленивый путь в такте пыток
//! остаётся для жертв, перенесённых в другую Пыточную, и как сетка
//! безопасности. Автоподбора вопреки
//! этому в Java нет: враг, просто вошедший в Пыточную, не становится
//! жертвой — жертвой его делает сброс рукой (`tortureOrImprisonment`,
//! флаг `tortured` из пути сброса) либо спавн с `SpawnType.DROP`
//! (`getCreatureStateByMapLocation`, порт — `apply_creature_drop_state`).

use std::collections::{BTreeMap, HashSet};

use ok_assets::kwd::catalog::Room;
use ok_assets::kwd::creatures::{creature_flag2, Creature};
use ok_assets::kwd::variables::MiscType;
use ok_assets::kwd::KwdFile;

use crate::movement::{position_tile, PlanePoint};
use crate::navigation::{offset, JavaRandom, PathFinder, Point};

use super::events::{GameEvent, GameEventType, ThingFlag};
use super::mood::REASON_OTHER;
use super::pay::misc_value;
use super::research_work::AiState;
use super::{World, WorldCreatureId, WorldObjectId};

#[cfg(test)]
mod tests {
    use super::*;
    use ok_assets::kwd::catalog::{room_flag, Room};
    use ok_assets::kwd::creatures::{creature_flag, job_type, CreatureAttributes, JobPreference};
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

    /// Флаг пути сброса рукой в Пыточную (`creatures.rs` ставит
    /// `tortured = true`): только с ним такт пыток кладёт жертву.
    fn drop_flag(world: &mut World, id: WorldCreatureId) {
        world.creatures[id.0].tortured = true;
    }

    #[test]
    fn victim_is_tortured_and_converted() {
        let (kwd, mut world) = fixture();
        let victim = WorldCreatureId(0);
        let creature = &mut world.creatures[victim.0];
        creature.set_scripted_hero_objective(ok_assets::kwd::things::objective::SEND_TO_ACTION_POINT, ENEMY, 5);
        creature.waypoint_step = Some(super::super::hero_parties::WaypointStep::Next { id: 5 });
        creature.waypoint_destination = Some((5, (4, 4)));
        creature.player_objective = Some(1);
        drop_flag(&mut world, victim);
        world.tick_torturing(&kwd, 1.0 / 30.0);
        assert!(world.creatures[victim.0].tortured);
        assert!(world.creatures[victim.0].tortured_info.is_some());
        assert_eq!(world.creatures[victim.0].control_id, OWNER);
        // Здоровье падает на torture_hp_change раз в интервал.
        world.game_time = 1.1;
        world.take_game_events();
        world.set_damage(victim, 7);
        world.tick_health(&kwd, 1.1, 1.0 / 30.0);
        assert_eq!(world.creatures[victim.0].health.expect("health").current, 88);
        assert!(world.take_game_events().iter().any(|e| e.event_type == GameEventType::CreatureHurt));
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
        let creature = &world.creatures[victim.0];
        assert!(creature.tortured_info.is_none());
        assert_eq!(creature.hero_objective_kind(), ok_assets::kwd::things::objective::NONE);
        assert_eq!(creature.hero_objective_target(), 0);
        assert_eq!(creature.hero_objective_action_point_id, 0);
        assert!(creature.waypoint_step.is_none());
        assert!(creature.waypoint_destination.is_none());
        assert_eq!(creature.player_objective(), Some(1));
    }

    #[test]
    fn interrogated_room_is_revealed_only_to_the_interrogating_keeper() {
        let (mut kwd, mut world) = fixture();
        kwd.creatures.as_mut().unwrap().get_mut(&2).unwrap().job_class = u8::MAX;
        let room = world.rooms.iter().position(|room| !room.destroyed).unwrap();
        world.rooms[room].owner_id = ENEMY;
        let tile = world.rooms[room].coordinates[0];
        let uninvolved = 5;
        world.fog = Some(super::super::fog::FogOfWar::new(uninvolved, world.width, world.height, &kwd));
        assert!(!world.is_explored(tile.0, tile.1));
        world.set_torture_random_seed(0); // nextInt(2) = 1 (INFO_ROOM)
        world.reveal_information(&kwd, OWNER, ENEMY, 2);
        assert!(world.keeper_info[&(OWNER, ENEMY)].rooms_revealed.contains(&(room as u32)));
        assert!(!world.is_explored(tile.0, tile.1));

        world.fog = Some(super::super::fog::FogOfWar::new(uninvolved, world.width, world.height, &kwd));
        world.set_torture_random_seed(0);
        world.reveal_information(&kwd, uninvolved, ENEMY, 2);
        assert!(world.is_explored(tile.0, tile.1));
    }

    /// Спавн `SpawnType.DROP` на чужой Пыточной (`getCreatureStateByMapLocation`)
    /// становится жертвой сразу — флаг, устройство, контроль; обращение —
    /// как у сброшенной рукой (аудит п.4).
    #[test]
    fn drop_spawn_on_foreign_chamber_becomes_victim() {
        let (kwd, mut world) = fixture();
        let victim = world
            .spawn_creature(&kwd, 2, ENEMY, [2.0, 2.0], 1, crate::world::SpawnKind::Drop)
            .expect("spawn");
        assert!(world.creatures[victim.0].tortured);
        assert!(world.creatures[victim.0].tortured_info.is_some());
        assert_eq!(world.creatures[victim.0].control_id, OWNER);

        // Обращение как у сброшенной рукой: 1, 2 — ещё враг; 3 — свой.
        world.tick_torturing(&kwd, 1.0 / 30.0);
        assert_eq!(world.creatures[victim.0].owner_id, ENEMY);
        world.game_time = 1.1;
        world.tick_torturing(&kwd, 1.0 / 30.0);
        world.game_time = 2.2;
        world.tick_torturing(&kwd, 1.0 / 30.0);
        world.game_time = 3.3;
        world.tick_torturing(&kwd, 1.0 / 30.0);
        assert_eq!(world.creatures[victim.0].owner_id, OWNER);
        assert!(!world.creatures[victim.0].tortured);
    }

    /// Спавн `DROP` на своей земле ничего не помечает (`getOwnerId() ==
    /// ownerId` в Java) — жертвой делает только чужая Пыточная.
    #[test]
    fn drop_spawn_on_own_chamber_stays_idle() {
        let (kwd, mut world) = fixture();
        let id = world
            .spawn_creature(&kwd, 3, OWNER, [2.0, 2.0], 1, crate::world::SpawnKind::Drop)
            .expect("spawn");
        assert!(!world.creatures[id.0].tortured);
        assert!(world.creatures[id.0].tortured_info.is_none());
    }

    /// Загрузка вещи с `ACT_AS_DROPPED` (без `START_AS_DYING`) — `DROP`:
    /// существо на чужой Пыточной уже жертвой при загрузке уровня;
    /// с `START_AS_DYING` — `PLACE` (умирающее), метки нет.
    #[test]
    fn dropped_thing_marks_at_load() {
        let (mut kwd, _) = fixture_with(8, false, 3.0);
        let Thing::KeeperCreature(t) = &mut kwd.things.as_mut().expect("things")[0] else {
            panic!("первая вещь — KeeperCreature");
        };
        t.base.flags |= thing_creature_flag::ACT_AS_DROPPED;
        let world = World::new(&kwd, &[OWNER, ENEMY]).expect("world");
        assert!(world.creatures[0].tortured);
        assert!(world.creatures[0].tortured_info.is_some());
        assert_eq!(world.creatures[0].control_id, OWNER);

        // `START_AS_DYING` — `PLACE`: умирающее, метки жертвы нет.
        let Thing::KeeperCreature(t) = &mut kwd.things.as_mut().expect("things")[0] else {
            panic!("первая вещь — KeeperCreature");
        };
        t.base.flags |= thing_creature_flag::START_AS_DYING;
        let world = World::new(&kwd, &[OWNER, ENEMY]).expect("world");
        assert_eq!(
            world.creatures[0].condition,
            super::super::CreatureCondition::Unconscious
        );
        assert!(!world.creatures[0].tortured);
        assert!(world.creatures[0].tortured_info.is_none());
    }

    /// Смерть при конверсии — бросок статического `Utils.getRandom()`
    /// (`CreatureTorturingSystem.java:155`) — свой поток мира, не
    /// `FastMath.rand`. Шанс 61: сид 1 даёт 85 ≥ 61 — обращение; если
    /// бы бросок шёл из fast_math (сид 0, первый бросок 60 < 61),
    /// жертва умерла бы. После такта в потоке ровно один расход
    /// (второй бросок `Random(1)` — 88), fast_math не тронут (60).
    #[test]
    fn conversion_death_rolls_utils_random_stream() {
        let (mut kwd, mut world) = fixture_with(8, false, 3.0);
        kwd.vars
            .variables
            .get_mut(&MiscType::TortureChanceOfDyingWhenConverted.value())
            .expect("chance variable")
            .value = 61.0;
        let victim = WorldCreatureId(0);
        drop_flag(&mut world, victim);
        world.set_utils_random_seed(1);
        // Секунды пыток: 1, 2 — ещё враг; 3 — бросок смерти.
        world.tick_torturing(&kwd, 1.0 / 30.0);
        world.game_time = 1.1;
        world.tick_torturing(&kwd, 1.0 / 30.0);
        world.game_time = 2.2;
        world.tick_torturing(&kwd, 1.0 / 30.0);
        world.game_time = 3.3;
        world.tick_torturing(&kwd, 1.0 / 30.0);
        assert_eq!(world.creatures[victim.0].owner_id, OWNER);
        assert_eq!(world.utils_random.next_int(100), 88);
        assert_eq!(world.fast_math.next_int(100), 60);
    }

    /// Смерть по броску utils_random (сид 2: 8 < 61) и рассказ тайны —
    /// поток `Random` системы (сид 0, `nextInt(4) = 2` → не ROOM);
    /// fast_math после смерти не тронут (первый бросок 60). Порядок
    /// потребления — эталонная последовательность выборов (аудит п.3).
    #[test]
    fn torture_death_reveal_rolls_system_stream() {
        let (mut kwd, _) = fixture_with(8, false, 3.0);
        // Труп остаётся (`GENERATE_DEAD_BODY`): без него жертву удаляют
        // целиком — в Java `CreatureComponent == null`, рассказа нет.
        kwd.creatures
            .as_mut()
            .and_then(|defs| defs.get_mut(&2i16))
            .expect("creature 2")
            .flags |= creature_flag::GENERATE_DEAD_BODY;
        kwd.vars
            .variables
            .get_mut(&MiscType::TortureChanceOfDyingWhenConverted.value())
            .expect("chance variable")
            .value = 61.0;
        let mut world = World::new(&kwd, &[OWNER, ENEMY]).expect("world");
        let victim = WorldCreatureId(0);
        drop_flag(&mut world, victim);
        world.set_utils_random_seed(2);
        world.set_torture_random_seed(0);
        world.tick_torturing(&kwd, 1.0 / 30.0); // посадка
        world.game_time = 1.1;
        world.tick_torturing(&kwd, 1.0 / 30.0); // секунда 1
        world.game_time = 2.2;
        world.tick_torturing(&kwd, 1.0 / 30.0); // секунда 2
        world.game_time = 3.3;
        world.tick_torturing(&kwd, 1.0 / 30.0); // 8 < 61 — урон вместо обращения
        assert_eq!(world.creatures[victim.0].damage(), Some(100));
        // Урон убивает — такт здоровья ставит Dead.
        world.tick_health(&kwd, 3.3, 1.0 / 30.0);
        assert_eq!(
            world.creatures[victim.0].condition,
            super::super::CreatureCondition::Dead
        );
        // Рассказ тайны мёртвой жертвы — из потока системы.
        world.tick_torturing(&kwd, 1.0 / 30.0);
        let told = &world.keeper_info[&(OWNER, ENEMY)].told;
        assert!(told.contains(&INFO_ANY));
        assert!(!told.contains(&INFO_ROOM));
        // Ровно один расход: второй бросок Random(0) по (4) — 3.
        assert_eq!(world.torture_random.next_int(4), 3);
        // fast_math не расходован: первый бросок Random(0) — 60.
        assert_eq!(world.fast_math.next_int(100), 60);
    }

    /// Шок электростула (`isShockDue`): первый при посадке, затем каждые
    /// 6 с (3 с электрошока + 3 с сидения); субъект — стул, цель — жертва.
    #[test]
    fn electric_chair_shocks_on_electrocution_cycle() {
        let (kwd, mut world) = fixture_with(ELECTRIC_CHAIR_OBJECT_ID, true, 100.0);
        drop_flag(&mut world, WorldCreatureId(0));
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
        drop_flag(&mut world, WorldCreatureId(0));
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

    /// Враг, просто оказавшийся в Пыточной без флага сброса, жертвой
    /// не становится (M3): автоподбора в такте пыток нет.
    #[test]
    fn enemy_without_drop_flag_is_not_stored() {
        let (kwd, mut world) = fixture();
        world.tick_torturing(&kwd, 1.0 / 30.0);
        let victim = &world.creatures[0];
        assert!(!victim.tortured);
        assert!(victim.tortured_info.is_none());
    }

    /// Своя жертва, сброшенная рукой (флаг есть), кладётся на
    /// устройство так же, как чужая (M2).
    #[test]
    fn own_hand_dropped_victim_is_stored_via_flag() {
        let (kwd, mut world) = fixture();
        // Отодвигаем чужую жертву, чтобы устройство было свободно.
        world.creatures[0].pose.position = [9.0, 6.0];
        let own = WorldCreatureId(1);
        world.creatures[own.0].pose.position = [2.0, 2.0];
        drop_flag(&mut world, own);
        world.tick_torturing(&kwd, 1.0 / 30.0);
        let creature = &world.creatures[own.0];
        assert_eq!(creature.owner_id, OWNER);
        assert!(creature.tortured_info.is_some(), "своя жертва на устройстве");
    }

    #[test]
    fn hand_drop_reserves_device_immediately_and_does_not_queue_a_second_victim() {
        let (kwd, mut world) = fixture();
        let first = WorldCreatureId(0);
        world.creatures[first.0].hand_carried = true;
        assert!(world.drop_hand_creature_at_for_player(first, (2, 2), OWNER));
        assert!(world.creatures[first.0].tortured_info.is_some());
        assert_eq!(world.creatures[first.0].control_id, OWNER);
        assert!(!world.creatures[first.0].falling);

        let second = world.push_test_creature([2.0, 2.0], ENEMY, false, true);
        world.creatures[second.0].hand_carried = true;
        assert!(world.drop_hand_creature_at_for_player(second, (2, 2), OWNER));
        assert!(world.creatures[second.0].falling);
        assert_eq!(world.creatures[second.0].control_id, ENEMY);
        assert!(!world.creatures[second.0].tortured);
        world.leave_device(first);
        world.tick_torturing(&kwd, 1.0 / 30.0);
        assert!(world.creatures[second.0].tortured_info.is_none());
        assert_eq!(world.creatures[second.0].control_id, ENEMY);
    }

    /// Своя жертва в полную Пыточную не кладётся, и флаг с неё
    /// снимается (в Java `addItem == null` — пыток нет вовсе).
    #[test]
    fn own_victim_full_room_clears_flag() {
        let (kwd, mut world) = fixture();
        drop_flag(&mut world, WorldCreatureId(0));
        world.tick_torturing(&kwd, 1.0 / 30.0);
        assert!(world.creatures[0].tortured_info.is_some(), "устройство занято врагом");
        let own = WorldCreatureId(1);
        world.creatures[own.0].pose.position = [2.0, 2.0];
        drop_flag(&mut world, own);
        world.tick_torturing(&kwd, 1.0 / 30.0);
        assert!(!world.creatures[own.0].tortured, "флаг снят: места нет");
        assert!(world.creatures[own.0].tortured_info.is_none());
    }

    /// Труп пытаемой жертвы: устройство освобождается в такт после
    /// смерти, рассказано один раз, обращения нет (M1).
    #[test]
    fn dead_victim_reveals_once_frees_device_never_converts() {
        let (mut kwd, mut world) = fixture();
        let victim = WorldCreatureId(0);
        drop_flag(&mut world, victim);
        world.tick_torturing(&kwd, 1.0 / 30.0);
        let info = world.creatures[victim.0].tortured_info.expect("stored");
        // Труп остаётся только у вида с `GENERATE_DEAD_BODY`: без флага
        // существо удаляется сразу, и рассказа некому рассказывать.
        kwd.creatures
            .as_mut()
            .expect("creatures")
            .get_mut(&2)
            .expect("victim def")
            .flags |= ok_assets::kwd::creatures::creature_flag::GENERATE_DEAD_BODY;
        let room_index = world
            .rooms
            .iter()
            .position(|room| room.room_id == 12)
            .expect("torture room") as u32;
        world.set_damage(victim, info_health(&world, victim));
        world.tick_health(&kwd, 0.0, 1.0 / 30.0);
        assert_eq!(
            world.creatures[victim.0].condition,
            super::super::CreatureCondition::Dead
        );
        assert!(
            world.creatures[victim.0].tortured_info.is_some(),
            "info сохранён ради рассказа"
        );
        for time in [1.0, 5.0, 20.0] {
            world.game_time = time;
            world.tick_torturing(&kwd, 1.0 / 30.0);
        }
        let creature = &world.creatures[victim.0];
        assert_eq!(creature.owner_id, ENEMY, "труп не обращается");
        assert!(creature.tortured_info.is_some_and(|info| info.revealed));
        assert!(
            world.device_victim(room_index, info.device).is_none(),
            "устройство свободно"
        );
    }

    fn info_health(world: &World, id: WorldCreatureId) -> i32 {
        world.creatures[id.0].health.expect("health").current
    }

    /// Ленивый `refreshDevices` (M4): исчезло устройство — жертва на
    /// ближайшем свободном с сохранённым временем пыток; устройств
    /// не осталось — жертва свободна.
    #[test]
    fn refresh_reassigns_then_frees_without_device() {
        let (kwd, mut world) = fixture();
        let victim = WorldCreatureId(0);
        drop_flag(&mut world, victim);
        world.tick_torturing(&kwd, 1.0 / 30.0);
        let original = world.creatures[victim.0].tortured_info.expect("stored").device;
        if let Some(info) = world.creatures[victim.0].tortured_info.as_mut() {
            info.time_tortured = 2.0;
        }
        let spare = world.push_object(super::super::WorldObject {
            object_id: TORTURE_WHEEL_OBJECT_ID,
            owner_id: 0,
            position: [3.0, super::super::FLOOR_HEIGHT, 3.0],
            rotation: 0.0,
            additional_mesh: None,
            library_item: None,
            loose_gold: None,
            loose_gold_max: None,
            health: None,
            damage: 0,
            regeneration: 0,
            regeneration_time: None,
            decay: None,
        });
        world.objects[original.0] = None;
        world.tick_torturing(&kwd, 1.0 / 30.0);
        let info = world.creatures[victim.0].tortured_info.expect("reassigned");
        assert_eq!(info.device, spare);
        assert_eq!(info.time_tortured, 2.0, "время пыток сохранено");
        assert_eq!(world.creatures[victim.0].pose.position, [3.0, 3.0]);

        world.objects[spare.0] = None;
        world.tick_torturing(&kwd, 1.0 / 30.0);
        let creature = &world.creatures[victim.0];
        assert!(creature.tortured_info.is_none(), "устройств нет — жертва свободна");
        assert!(!creature.tortured);
        assert_eq!(creature.control_id, ENEMY);
    }

    /// Немедленный `refreshDevices`: после перестройки Пыточной
    /// (`construct_single_room_furniture` — порт `TortureChamberController.construct`)
    /// мебель строится заново, и жертва с исчезнувшим устройством
    /// уложена на новое устройство сразу, без такта пыток.
    #[test]
    fn room_reconstruction_relays_victim_immediately() {
        let (kwd, mut world) = fixture();
        let victim = WorldCreatureId(0);
        drop_flag(&mut world, victim);
        world.tick_torturing(&kwd, 1.0 / 30.0);
        let original = world.creatures[victim.0].tortured_info.expect("stored").device;
        if let Some(info) = world.creatures[victim.0].tortured_info.as_mut() {
            info.time_tortured = 2.0;
        }
        // Перестройка: старая мебель снесена, комната строится заново.
        world.objects[original.0] = None;
        let room_index = world
            .rooms
            .iter()
            .position(|room| room.room_id == 12)
            .expect("torture room") as u32;
        world.construct_single_room_furniture(&kwd, room_index);
        // Жертва уже на новом устройстве — такт пыток не понадобился.
        let creature = &world.creatures[victim.0];
        let info = creature.tortured_info.expect("re-laid immediately");
        assert_ne!(info.device, original, "устройство новое");
        assert!(creature.tortured, "жертва осталась на пытках");
        assert_eq!(info.time_tortured, 2.0, "время пыток сохранено");
    }

    /// Пыточная определяется тайлом жертвы (L4): вынесенная из
    /// Пыточной жертва не получает ни хода пыток, ни звуков, хотя
    /// запись хранилища на неё ещё есть.
    #[test]
    fn victim_outside_chamber_gets_no_progress_or_sound() {
        let (kwd, mut world) = fixture();
        let victim = WorldCreatureId(0);
        drop_flag(&mut world, victim);
        world.tick_torturing(&kwd, 1.0 / 30.0);
        assert!(world.creatures[victim.0].tortured_info.is_some());
        world.take_game_events();
        world.creatures[victim.0].pose.position = [9.0, 6.0];
        world.game_time = 1.1;
        world.tick_torturing(&kwd, 1.0 / 30.0);
        let info = world.creatures[victim.0].tortured_info.expect("info kept");
        assert_eq!(info.time_tortured, 0.0);
        let events = world.take_game_events();
        assert!(
            events.iter().all(|event| event.event_type != GameEventType::TortureWheel),
            "звуков вне Пыточной нет: {events:?}"
        );
    }

    fn push_wheel(world: &mut World, tile: Point) -> WorldObjectId {
        world.push_object(super::super::WorldObject {
            object_id: TORTURE_WHEEL_OBJECT_ID,
            owner_id: 0,
            position: [f32::from(tile.0), super::super::FLOOR_HEIGHT, f32::from(tile.1)],
            rotation: 0.0,
            additional_mesh: None,
            library_item: None,
            loose_gold: None,
            loose_gold_max: None,
            health: None,
            damage: 0,
            regeneration: 0,
            regeneration_time: None,
            decay: None,
        })
    }

    /// Палач сначала идёт к жертве, даже если свободное устройство
    /// ближе; устройство, уже выбранное другим палачом, пропускается
    /// (M6).
    #[test]
    fn torturer_prefers_victim_device_and_skips_targeted() {
        let (kwd, mut world) = fixture();
        let victim = WorldCreatureId(0);
        drop_flag(&mut world, victim);
        world.tick_torturing(&kwd, 1.0 / 30.0);
        let victim_device = world.creatures[victim.0].tortured_info.expect("stored").device;
        let free_device = push_wheel(&mut world, (3, 3));
        let def = &kwd.creatures.as_ref().expect("defs")[&3];
        let mut rng = JavaRandom::new(3);

        let first = WorldCreatureId(1);
        world.creatures[first.0].pose.position = [5.0, 3.0];
        assert!(world.try_assign_torture(&kwd, first, def, 0.0, &mut rng));
        let work = world.creatures[first.0].torture_work.expect("assigned");
        assert!(work.whip, "сначала жертва, хоть свободное устройство ближе");
        assert_eq!(work.device, victim_device);

        let second = world
            .spawn_creature(&kwd, 3, OWNER, [5.0, 4.0], 1, crate::world::SpawnKind::Place)
            .expect("second torturer");
        assert!(world.try_assign_torture(&kwd, second, def, 0.0, &mut rng));
        let work = world.creatures[second.0].torture_work.expect("assigned");
        assert!(!work.whip, "устройство жертвы уже выбрано первым палачом");
        assert_eq!(work.device, free_device);
    }

    /// Стенное колесо над подставкой: trough и wheel на одном тайле,
    /// устройство тайла — колесо на высоте колеса (H3).
    #[test]
    fn wall_trough_spawns_wheel_device_and_stores_victim() {
        let (kwd, world) = wall_trough_fixture();
        let troughs: Vec<[f32; 3]> = world
            .objects()
            .filter(|(_, object)| object.object_id == 62)
            .map(|(_, object)| object.position)
            .collect();
        let wheels: Vec<[f32; 3]> = world
            .objects()
            .filter(|(_, object)| object.object_id == TORTURE_WHEEL_OBJECT_ID)
            .map(|(_, object)| object.position)
            .collect();
        assert!(!troughs.is_empty(), "подставки построены");
        assert_eq!(wheels.len(), troughs.len(), "над каждой подставкой — колесо");
        for wheel in &wheels {
            assert!(
                (wheel[1] - (super::super::FLOOR_HEIGHT + 0.5)).abs() < 1e-4,
                "колесо на высоте 0x800/4096: {wheel:?}"
            );
            let wheel_tile = position_tile([wheel[0], wheel[2]]).expect("wheel tile");
            assert!(
                troughs.iter().any(|trough| {
                    position_tile([trough[0], trough[2]]) == Some(wheel_tile)
                }),
                "колесо и подставка на одном тайле"
            );
        }
        let mut world = world;
        let room_index = world
            .rooms
            .iter()
            .position(|room| room.room_id == 12)
            .expect("torture room") as u32;
        let devices = world.torture_devices(&kwd, room_index);
        assert_eq!(devices.len(), wheels.len(), "по устройству на тайл стены");
        for (device, tile) in &devices {
            assert_eq!(
                world.object(*device).map(|object| object.object_id),
                Some(TORTURE_WHEEL_OBJECT_ID),
                "устройство тайла — колесо, тайл {tile:?}"
            );
        }
        let (device, tile) = devices[0];
        let victim = WorldCreatureId(0);
        assert_eq!(world.store_victim(&kwd, room_index, victim, tile), Some(device));
        assert_eq!(position_tile(world.creatures[victim.0].pose.position), Some(tile));
    }

    /// Пыточная 7×7 в скале, стенах только подставки углей (62):
    /// постройка мира должна повесить над каждой колесо пыток.
    fn wall_trough_fixture() -> (KwdFile, World) {
        let kwd = KwdFile {
            level: Some(LevelInfo { ticks_per_sec: 30, ..LevelInfo::default() }),
            map: Some(GameMap {
                width: 9,
                height: 9,
                tiles: (0..9)
                    .flat_map(|y| {
                        (0..9).map(move |x| Tile {
                            terrain_id: if x == 0 || y == 0 || x == 8 || y == 8 {
                                3
                            } else {
                                12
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
                    (3, terrain_flag::SOLID | terrain_flag::ALLOW_ROOM_WALLS),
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
                    flags: room_flag::SPECIAL_TILES | room_flag::SPECIAL_WALLS,
                    objects: [0, 0, 0, 62, 0, 0, 0, 0],
                    ..Room::default()
                }]
                .into_iter()
                .map(|room| (room.terrain_id, room))
                .collect(),
            ),
            creatures: Some(
                [(
                    2,
                    Creature {
                        creature_id: 2,
                        attributes: CreatureAttributes {
                            width: 0.75,
                            hp: 100,
                            speed: 2.0,
                            torture_hp_change: -5,
                            torture_time_to_convert: 100.0,
                            ..CreatureAttributes::default()
                        },
                        ..Creature::default()
                    },
                )]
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
            things: Some(vec![Thing::KeeperCreature(KeeperCreature {
                player_id: ENEMY,
                base: CreatureThing {
                    creature_id: 2,
                    pos_x: 4,
                    pos_y: 4,
                    level: 1,
                    initial_health: 100,
                    flags: thing_creature_flag::WILL_FIGHT,
                    ..CreatureThing::default()
                },
                ..KeeperCreature::default()
            })]),
            ..KwdFile::default()
        };
        let world = World::new(&kwd, &[OWNER, ENEMY]).expect("world");
        (kwd, world)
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
/// `TortureChamberController.OBJECT_TORTURE_WHEEL_ID`.
const TORTURE_WHEEL_OBJECT_ID: u8 = 8;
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
    /// подставок с углями и водой, по одному на тайл. Если на тайле
    /// стоит колесо пыток (в том числе повешенное над подставкой
    /// 62/63 при постройке стены), устройством тайла является именно
    /// оно; тайл только с подставкой устройства не даёт.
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
        self.torture_devices_from_definition(room_index, def)
    }

    fn torture_devices_from_definition(
        &self,
        room_index: u32,
        def: &Room,
    ) -> Vec<(WorldObjectId, Point)> {
        let mut ids: Vec<u8> = def.objects[0..6].iter().copied().filter(|&id| id != 0).collect();
        ids.retain(|id| !TROUGH_OBJECT_IDS.contains(id));
        if !ids.contains(&TORTURE_WHEEL_OBJECT_ID) {
            ids.push(TORTURE_WHEEL_OBJECT_ID);
        }
        let mut by_tile: Vec<(Point, WorldObjectId, u8)> = Vec::new();
        for (id, object) in self.objects() {
            if !ids.contains(&object.object_id) {
                continue;
            }
            let Some(tile) = position_tile([object.position[0], object.position[2]]) else {
                continue;
            };
            if self.tile(tile.0, tile.1).and_then(|t| t.room_id) != Some(room_index) {
                continue;
            }
            match by_tile.iter_mut().find(|(held_tile, _, _)| *held_tile == tile) {
                Some((_, held_device, held_kind)) => {
                    if object.object_id == TORTURE_WHEEL_OBJECT_ID {
                        *held_device = id;
                        *held_kind = object.object_id;
                    }
                }
                None => by_tile.push((tile, id, object.object_id)),
            }
        }
        by_tile.into_iter().map(|(tile, id, _)| (id, tile)).collect()
    }

    fn device_victim(&self, room_index: u32, device: WorldObjectId) -> Option<WorldCreatureId> {
        self.tortures
            .get(&room_index)?
            .victims
            .iter()
            .find(|(_, held_device)| *held_device == device)
            .map(|(victim, _)| *victim)
            .filter(|victim| {
                self.creatures
                    .get(victim.0)
                    .is_some_and(|creature| {
                        !creature.removed
                            && creature.condition != super::CreatureCondition::Dead
                    })
            })
    }

    /// Устройство занято живой жертвой в любом хранилище (кроме
    /// указанной, для переназначения своей жертвы).
    fn device_held_by_other(&self, device: WorldObjectId, except: WorldCreatureId) -> bool {
        self.tortures.values().any(|storage| {
            storage.victims.iter().any(|(victim, held_device)| {
                *held_device == device
                    && *victim != except
                    && self
                        .creatures
                        .get(victim.0)
                        .is_some_and(|creature| {
                            !creature.removed
                                && creature.condition != super::CreatureCondition::Dead
                        })
            })
        })
    }

    /// Устройство уже выбрано другим палачом (`torture_work` любого
    /// вида: и бьющим жертву, и лягущим сам).
    fn device_targeted_by_other(&self, device: WorldObjectId, except: WorldCreatureId) -> bool {
        self.creatures.iter().enumerate().any(|(index, creature)| {
            WorldCreatureId(index) != except
                && creature
                    .torture_work
                    .is_some_and(|work| work.device == device)
        })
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
        let room = self.rooms.get(room_index as usize)?;
        let definition = kwd.rooms_by_terrain_id.as_ref()?.get(&room.terrain_id)?;
        let device = self.free_torture_device(room_index, definition, dropped_at)?;
        let electrocutable = kwd
            .creatures
            .as_ref()
            .and_then(|defs| defs.get(&self.creatures[victim.0].creature_id))
            .is_some_and(|def| def.has_flag(ok_assets::kwd::creatures::creature_flag::CAN_BE_ELECTROCUTED));
        self.place_torture_victim(room_index, victim, device, electrocutable);
        Some(device)
    }

    pub(super) fn free_torture_device(
        &self,
        room_index: u32,
        definition: &Room,
        dropped_at: Point,
    ) -> Option<WorldObjectId> {
        self.torture_devices_from_definition(room_index, definition).into_iter()
            .filter(|&(device, _)| {
                self.device_victim(room_index, device).is_none() && !self.device_volunteered(device)
            })
            .min_by_key(|&(_, tile)| manhattan(dropped_at, tile))
            .map(|(device, _)| device)
    }

    /// Reserve a device selected from this room in the same world action.
    pub(super) fn place_torture_victim(
        &mut self,
        room_index: u32,
        victim: WorldCreatureId,
        device: WorldObjectId,
        electrocutable: bool,
    ) {
        let owner = self.rooms[room_index as usize].owner_id;
        let Some(device_object) = self.object(device) else { return };
        let [x, _, z] = device_object.position;
        let rotation = device_object.rotation;
        let device_kind = device_object.object_id;
        {
            let creature = &mut self.creatures[victim.0];
            creature.tortured = true;
            creature.control_id = owner;
            creature.pose.position = [x, z];
            creature.pose.rotation = rotation;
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
        // RoomTortureeControl.killIfNotElectrocutable.
        if device_kind == ELECTRIC_CHAIR_OBJECT_ID && !electrocutable {
            if let Some(health) = self.creatures[victim.0].health {
                self.set_damage(victim, health.current);
            }
        }
    }

    /// Revalidate legacy/transitional victim flags without repeatedly
    /// capturing a creature whose original drop found the room full.
    fn store_hand_dropped_victim(
        &mut self,
        kwd: &KwdFile,
        victim: WorldCreatureId,
        room_index: u32,
        dropped_at: Point,
    ) -> Option<WorldObjectId> {
        let creature = &self.creatures[victim.0];
        let owner_id = creature.owner_id;
        let is_own_imp = self.rooms[room_index as usize].owner_id == owner_id
            && kwd.imp().is_some_and(|def| def.creature_id == creature.creature_id);
        let stored = if is_own_imp {
            None
        } else {
            self.store_victim(kwd, room_index, victim, dropped_at)
        };
        if stored.is_none() {
            self.creatures[victim.0].tortured = false;
            self.creatures[victim.0].control_id = owner_id;
        }
        stored
    }

    /// Снять жертву с устройства (`leaveDevice`).
    pub(super) fn leave_device(&mut self, victim: WorldCreatureId) {
        for storage in self.tortures.values_mut() {
            storage.victims.retain(|(id, _)| *id != victim);
        }
    }

    /// Пыточная жертвы по её текущему тайлу (`getChamber` в Java:
    /// комнату даёт позиция, а не запись хранилища; жертву рукой могли
    /// перенести в другую Пыточную). Нет Пыточной — нет ни звуков,
    /// ни хода пыток.
    fn torture_room_of(&self, kwd: &KwdFile, victim: WorldCreatureId) -> Option<u32> {
        let creature = self.creatures.get(victim.0)?;
        let tile = position_tile(creature.pose.position)?;
        let room_index = self.tile(tile.0, tile.1)?.room_id?;
        let room = self.rooms.get(room_index as usize)?;
        (Self::is_torture_room(kwd, room) && !room.destroyed).then_some(room_index)
    }

    /// Ленивый `RoomTortureeControl.refreshDevices` для одной жертвы:
    /// если записанное устройство больше не входит в текущие
    /// устройства комнаты, жертва уходит на устройство своего тайла
    /// (позиция не меняется), иначе на ближайшее свободное (позиция
    /// переносится на устройство), иначе освобождается. Время пыток
    /// в `tortured_info` сохраняется. `true` — жертва осталась на
    /// устройстве (возможно, новом) в комнате `room_index`.
    fn refresh_victim_device(
        &mut self,
        kwd: &KwdFile,
        victim: WorldCreatureId,
        room_index: u32,
        info: &CreatureTorturedInfo,
    ) -> bool {
        let devices = self.torture_devices(kwd, room_index);
        if devices.iter().any(|(device, _)| *device == info.device) {
            // Устройство на месте; запись хранилища могла отстать от
            // комнаты по тайлу жертвы — приводим её в соответствие.
            let stored_here = self
                .tortures
                .get(&room_index)
                .is_some_and(|storage| {
                    storage
                        .victims
                        .iter()
                        .any(|(id, device)| *id == victim && *device == info.device)
                });
            if !stored_here {
                self.leave_device(victim);
                self.tortures
                    .entry(room_index)
                    .or_default()
                    .victims
                    .push((victim, info.device));
            }
            return true;
        }
        let Some(victim_tile) = position_tile(self.creatures[victim.0].pose.position) else {
            return false;
        };
        let free: Vec<(WorldObjectId, Point)> = devices
            .into_iter()
            .filter(|(device, _)| {
                !self.device_held_by_other(*device, victim) && !self.device_volunteered(*device)
            })
            .collect();
        let chosen = free
            .iter()
            .find(|(_, tile)| *tile == victim_tile)
            .or_else(|| {
                free.iter()
                    .min_by_key(|(_, tile)| manhattan(victim_tile, *tile))
            })
            .copied();
        let Some((device, device_tile)) = chosen else {
            // Свободного устройства нет: как `refreshDevices` без
            // устройства — жертва свободна (и снимается с устройства
            // добровольного палача следующим его тактом).
            self.leave_device(victim);
            let creature = &mut self.creatures[victim.0];
            creature.tortured = false;
            creature.tortured_info = None;
            creature.control_id = creature.owner_id;
            creature.ai_state = None;
            creature.stop_navigation();
            return false;
        };
        self.leave_device(victim);
        self.tortures
            .entry(room_index)
            .or_default()
            .victims
            .push((victim, device));
        if device_tile != victim_tile {
            if let Some(object) = self.object(device) {
                let position = object.position;
                self.creatures[victim.0].pose.position = [position[0], position[2]];
            }
        }
        if let Some(stored) = self.creatures[victim.0].tortured_info.as_mut() {
            stored.device = device;
        }
        true
    }

    /// Немедленный `RoomTortureeControl.refreshDevices`, как в
    /// `TortureChamberController.construct`: после (пере)стройки Пыточной
    /// мебель новая, поэтому жертвы с исчезнувшим устройством укладываются
    /// на устройство своего тайла или ближайшее свободное сразу, а без
    /// свободного — освобождаются. Вызывается из
    /// `construct_single_room_furniture`; идемпотентно: жертвы, чьё
    /// устройство уцелело, не трогаются.
    pub(super) fn refresh_devices(&mut self, kwd: &KwdFile) {
        let victims: Vec<WorldCreatureId> = self
            .tortures
            .values()
            .flat_map(|storage| storage.victims.iter().map(|(id, _)| *id))
            .collect();
        for victim in victims {
            let Some(info) = self.creatures[victim.0].tortured_info else {
                continue;
            };
            // Устройство на месте: перестройка его не тронула, такт
            // пыток справится и сам (пустой `refresh_victim_device`).
            if self.object(info.device).is_some() {
                continue;
            }
            let Some(room_index) = self.torture_room_of(kwd, victim) else {
                continue;
            };
            self.refresh_victim_device(kwd, victim, room_index, &info);
        }
    }

    /// Порт `CreaturesController.getCreatureStateByMapLocation`
    /// (`CreaturesController.java:524-553`) для спавна `SpawnType.DROP`
    /// (вещь с `ACT_AS_DROPPED` без `START_AS_DYING`, `:259`): появившееся
    /// на тайле чужой комнаты существо Тюрьма (на клетке) заключает,
    /// Пыточная (со свободным устройством) садит жертвой; на своей земле
    /// и без контроля комнаты — обычный `IDLE` (аудит п.4): жертвой
    /// существо делает сам факт нахождения на тайле Пыточной при
    /// спавне, без сброса рукой.
    pub(super) fn apply_creature_drop_state(&mut self, kwd: &KwdFile, dropped: WorldCreatureId) {
        let owner_id = self.creatures[dropped.0].owner_id;
        let Some(tile) = position_tile(self.creatures[dropped.0].pose.position) else {
            return;
        };
        let Some(room_index) = self
            .tile(tile.0, tile.1)
            .and_then(|map_tile| map_tile.room_id)
        else {
            return;
        };
        let Some(room) = self.rooms.get(room_index as usize) else {
            return;
        };
        // Чужая комната (`room.getOwnerId() != ownerId`); разрушенная —
        // устройств и клеток уже нет.
        let foreign = !room.destroyed && room.owner_id != owner_id;
        // Порядок Java: сначала Тюрьма — только тайлы клеток
        // (`isCageTile` = `insideCoordinates`).
        let prison_cage = foreign
            && Self::is_prison_room(kwd, room)
            && room.inside_coordinates().contains(&tile);
        let torture = foreign && Self::is_torture_room(kwd, room);
        if !foreign {
            return;
        }
        if prison_cage {
            self.store_prisoner(kwd, room_index, dropped, tile);
        } else if torture {
            // Без свободного устройства `store_victim` возвращает `None`
            // и флаг не ставит — существо остаётся `IDLE`, как в Java
            // при `addItem == null` (`CreatureTortured`-компонент
            // не создаётся).
            self.store_victim(kwd, room_index, dropped, tile);
        }
    }

    /// Порт `CreatureTorturingSystem.processTick`.
    pub(super) fn tick_torturing(&mut self, kwd: &KwdFile, _tpf: f32) {
        let interval = torture_interval(i32::from(self.logic_ticks_per_second()));
        let chance_dying =
            misc_value(kwd, MiscType::TortureChanceOfDyingWhenConverted) as i32;
        let now = self.game_time;

        // Новые жертвы — только сброшенные рукой (`tortureOrImprisonment`:
        // путь сброса ставит флаг `tortured`), свои и чужие, кроме
        // своего беса. Враг, просто вошедший в Пыточную, жертвой не
        // становится. Спавн `SpawnType.DROP` (вещь с `ACT_AS_DROPPED`)
        // помечается сразу при появлении — `apply_creature_drop_state`.
        let newcomers: Vec<(WorldCreatureId, u32, Point)> = self
            .creatures
            .iter()
            .enumerate()
            .filter(|(_, creature)| {
                !creature.removed
                    && !creature.imprisoned
                    && creature.tortured
                    && creature.tortured_info.is_none()
                    && creature.hauled_by.is_none()
                    && creature.condition != super::CreatureCondition::Dead
            })
            .filter_map(|(index, creature)| {
                let tile = position_tile(creature.pose.position)?;
                let room_index = self.tile(tile.0, tile.1)?.room_id?;
                let room = self.rooms.get(room_index as usize)?;
                (Self::is_torture_room(kwd, room) && !room.destroyed)
                    .then_some((WorldCreatureId(index), room_index, tile))
            })
            .collect();
        for (victim, room_index, tile) in newcomers {
            self.store_hand_dropped_victim(kwd, victim, room_index, tile);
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
            // Смерть в пытках: враг рассказывает о хранителе один раз,
            // устройство освобождается в тот же такт; `tortured_info`
            // остаётся у трупа ради этого рассказа, но ход пыток и
            // обращение для мёртвой жертвы дальше не идут.
            if creature.condition == super::CreatureCondition::Dead {
                if !info.revealed {
                    if let Some(room_index) = self.torture_room_of(kwd, victim) {
                        let chamber_owner = self.rooms[room_index as usize].owner_id;
                        if creature.owner_id != chamber_owner {
                            let victim_owner = creature.owner_id;
                            let creature_id = creature.creature_id;
                            self.reveal_information(kwd, chamber_owner, victim_owner, creature_id);
                        }
                    }
                    if let Some(info) = self.creatures[victim.0].tortured_info.as_mut() {
                        info.revealed = true;
                    }
                }
                self.leave_device(victim);
                continue;
            }
            if creature.hand_carried {
                continue;
            }
            let Some(room_index) = self.torture_room_of(kwd, victim) else {
                continue;
            };
            // Ленивый `refreshDevices`: устройство могло исчезнуть
            // при перестройке комнаты (или жертву перенесли в другую
            // Пыточную); без свободного устройства жертва свободна.
            if !self.refresh_victim_device(kwd, victim, room_index, &info) {
                continue;
            }
            let Some(info) = self.creatures[victim.0].tortured_info else {
                continue;
            };
            let chamber_owner = self.rooms[room_index as usize].owner_id;
            // Звуки пыток каждый такт (`playTortureSounds`); нет
            // устройства — нет звука (колесо впрок не подставляется).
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
            } else if device_kind.is_some() {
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
                // Смерть вместо обращения — статический `Utils.getRandom()`
                // (`CreatureTorturingSystem.java:155`), не `FastMath.rand` и
                // не собственный `Random` системы.
                if (self.utils_random.next_int(100) as i32) < chance_dying {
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
                    // CreatureController.convertCreature removes Objective, not
                    // the separate campaign PlayerObjective marker.
                    creature.kill_player = None;
                    creature.hero_objective_kind = ok_assets::kwd::things::objective::NONE;
                    creature.hero_objective_target = 0;
                    creature.hero_objective_action_point_id = 0;
                    creature.hero_objective_player_id = 0;
                    creature.waypoint_destination = None;
                    creature.waypoint_step = None;
                    creature.gold_theft = None;
                    creature.ai_state = None;
                    creature.recorded_state = None;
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
        // Выбор тайны — собственный `Random random` системы
        // (`CreatureTorturingSystem.java:309`), не общий статический.
        let item = info[self.torture_random.next_int(info.len() as u32) as usize];
        if item != INFO_ROOM {
            entry.told.insert(item);
            return;
        }
        let revealed = entry.rooms_revealed.clone();
        let next_room = self.rooms.iter().enumerate().find_map(|(index, room)| {
            (room.owner_id == victim_owner
                && !room.destroyed
                && !revealed.contains(&(index as u32)))
            .then(|| (index as u32, room.coordinates.clone()))
        });
        if let Some((index, tiles)) = next_room {
            self.keeper_info
                .entry((player, victim_owner))
                .or_default()
                .rooms_revealed
                .insert(index);
            self.reveal_script_tiles_for(player, &tiles, true);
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

    /// `TaskManager.assignTask(TORTURE)` из любимых работ: сначала
    /// ближайшее устройство с жертвой во всех Пыточных владельца
    /// (`getTortureVictimSpots` первым проходом в Java), лишь затем
    /// ближайшее свободное; устройства, уже выбранные другим
    /// палачом (в том числе добровольцем, ещё не добравшимся),
    /// пропускаются.
    pub(super) fn try_assign_torture(
        &mut self,
        kwd: &KwdFile,
        id: WorldCreatureId,
        def: &Creature,
        time: f64,
        _rng: &mut JavaRandom,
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
        // Кандидаты всех Пыточных: (дистанция до устройства, порядок
        // комнаты по её ближайшему тайлу, комната, устройство, тайл).
        let mut candidates: Vec<(u32, usize, u32, WorldObjectId, Point, bool)> = Vec::new();
        for (room_order, room_index) in rooms.into_values().enumerate() {
            for (device, device_tile) in self.torture_devices(kwd, room_index) {
                let has_victim = self.device_victim(room_index, device).is_some();
                candidates.push((
                    manhattan(start, device_tile),
                    room_order,
                    room_index,
                    device,
                    device_tile,
                    has_victim,
                ));
            }
        }
        candidates.sort_by_key(|&(distance, room_order, _, _, _, _)| (distance, room_order));
        // Первый проход — устройства с жертвами, второй — свободные.
        for want_victim in [true, false] {
            for &(_, _, room_index, device, device_tile, has_victim) in &candidates {
                if has_victim != want_victim
                    || self.device_targeted_by_other(device, id)
                    || (!has_victim && self.device_volunteered(device))
                    || !pathfinder.is_reachable(start, device_tile)
                {
                    continue;
                }
                let (position, face) =
                    self.torture_work_position(kwd, def, room_index, device_tile);
                let creature = &mut self.creatures[id.0];
                creature.clear_tasks();
                creature.torture_work = Some(TortureWork {
                    room_index,
                    device,
                    device_tile,
                    position,
                    face,
                    whip: has_victim,
                    started: false,
                });
                let _ = time;
                return true;
            }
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
