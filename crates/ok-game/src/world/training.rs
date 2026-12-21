//! Порт задачи `Train` (`TaskManager.assignClosestRoomTask` с
//! `ObjectType.TRAINEE`, `Train`), `TrainingDummySystem` и ветки
//! тренировки в `findWork` — OpenKeeper, GPL-3.0-or-later.
//!
//! Существо без работы (после любимых работ и гнева за их отсутствие)
//! идёт в Тренировочную комнату к ближайшему манекену: встаёт в
//! случайной точке в `0x7FF/4096` тайла от него, лицом к манекену, и
//! раз в секунду платит `MODIFY_PLAYER_GOLD_WHILE_TRAINING_PER_SECOND`;
//! опыт тренировки начисляет `CreatureExperienceSystem`
//! (`training_task`/`training_started`). Пока манекен качается
//! (`TrainingDummySystem`): удар раз в перезарядку ближнего боя,
//! откат — первый дополнительный ресурс объекта на время его анимации.
//!
//! Настенные цели (`TaskManager.getTrainingSpot`/`getShootingTile`, задача
//! `Train` с `wallTarget`): готовое дальнобойное заклинание с вероятностью
//! 1/2 выбирает настенную мишень вместо манекена, боец без заклинания —
//! только если манекенов нет. Настенная мишень требует прямой видимости;
//! выстрел идёт через тот же мгновенный обработчик, что в Java.

use std::collections::BTreeMap;

use ok_assets::kwd::art::{ArtResourceData, ArtResourceType};
use ok_assets::kwd::creatures::Creature;
use ok_assets::kwd::variables::MiscType;
use ok_assets::kwd::KwdFile;

use crate::movement::{position_tile, PlanePoint};
use crate::navigation::{room_accessible, JavaRandom, PathFinder, Point};

use ok_assets::kwd::catalog2::creature_spell_flag;

use super::pay::misc_value;
use super::research_work::AiState;
use super::{World, WorldCreatureId, WorldObjectId};

#[cfg(test)]
mod tests {
    use super::*;
    use ok_assets::kwd::art::ArtResource;
    use ok_assets::kwd::catalog::{room_flag, GameObject, Room, TileConstruction};
    use ok_assets::kwd::creatures::{creature_flag, CreatureAttributes};
    use ok_assets::kwd::terrain::{terrain_flag, Terrain};
    use ok_assets::kwd::things::{thing_creature_flag, CreatureThing, KeeperCreature, Thing};
    use ok_assets::kwd::variables::{MiscVariable, Variables};
    use ok_assets::kwd::{BridgeTerrainType, GameMap, KwdFile, LevelInfo, Tile};

    const OWNER: u8 = 3;

    fn fixture() -> (KwdFile, World, WorldCreatureId) {
        let misc = |id: i32, value: f32| {
            (id, MiscVariable { variable_id: id, value, unknown1: 0, unknown2: 0 })
        };
        let kwd = KwdFile {
            level: Some(LevelInfo { ticks_per_sec: 30, ..LevelInfo::default() }),
            map: Some(GameMap {
                width: 10,
                height: 8,
                tiles: (0..8)
                    .flat_map(|y| {
                        (0..10).map(move |x| Tile {
                            terrain_id: if (1..=3).contains(&x) && (1..=3).contains(&y) {
                                7
                            } else if (8..=9).contains(&x) && (6..=7).contains(&y) {
                                9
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
                    (7, terrain_flag::ROOM | terrain_flag::OWNABLE),
                    (9, terrain_flag::ROOM | terrain_flag::OWNABLE),
                ]
                .into_iter()
                .map(|(id, flags)| (id, Terrain { terrain_id: id, flags, ..Terrain::default() }))
                .collect(),
            ),
            rooms_by_terrain_id: Some(
                [
                    Room {
                        room_id: 7,
                        terrain_id: 7,
                        flags: room_flag::SPECIAL_TILES,
                        objects: [30, 0, 0, 0, 0, 0, 0, 0],
                        ..Room::default()
                    },
                    Room {
                        room_id: 9,
                        name: "Treasury".to_string(),
                        terrain_id: 9,
                        tile_construction: TileConstruction::Normal,
                        ..Room::default()
                    },
                ]
                .into_iter()
                .map(|room| (room.terrain_id, room))
                .collect(),
            ),
            creatures: Some(
                [(
                    2,
                    Creature {
                        creature_id: 2,
                        lair_object_id: 21,
                        melee_recharge: 1.0,
                        attributes: CreatureAttributes {
                            width: 0.75,
                            hp: 100,
                            speed: 2.0,
                            ..CreatureAttributes::default()
                        },
                        ..Creature::default()
                    },
                )]
                .into(),
            ),
            objects: Some(
                [(
                    30,
                    GameObject {
                        additional_resources: vec![ArtResource {
                            name: "dummy-recoil".to_string(),
                            flags: 0,
                            type_raw: 6,
                            r#type: Some(ArtResourceType::AnimatingMesh),
                            sometimes_one: 0,
                            start_af: None,
                            end_af: None,
                            unknown_n: None,
                            data: ArtResourceData::AnimatingMesh {
                                frames: 10,
                                fps: 10,
                                start_dist: 0,
                                end_dist: 0,
                            },
                        }],
                        ..GameObject::default()
                    },
                )]
                .into(),
            ),
            vars: Variables {
                variables: [
                    misc(MiscType::ModifyPlayerGoldWhileTrainingPerSecond.value(), 5.0),
                    misc(MiscType::TrainingRoomMaxExperienceLevel.value(), 10.0),
                    misc(MiscType::MaxGoldPerTreasuryTile.value(), 1000.0),
                ]
                .into_iter()
                .collect(),
                ..Variables::default()
            },
            things: Some(vec![Thing::KeeperCreature(KeeperCreature {
                player_id: OWNER,
                base: CreatureThing {
                    creature_id: 2,
                    pos_x: 6,
                    pos_y: 5,
                    level: 1,
                    initial_health: 100,
                    flags: thing_creature_flag::WILL_FIGHT,
                    ..CreatureThing::default()
                },
                ..KeeperCreature::default()
            })]),
            ..KwdFile::default()
        };
        let mut world = World::new(&kwd, &[OWNER]).expect("world");
        world.add_gold(&kwd, OWNER, None, 100);
        let id = WorldCreatureId(0);
        (kwd, world, id)
    }

    #[test]
    fn trains_at_dummy_and_pays_per_second() {
        let (kwd, mut world, id) = fixture();
        let mut rng = JavaRandom::new(42);
        // IDLE.enter → findStuffToDo → тренировка (любимых работ нет).
        world.tick_researcher(&kwd, id, 0.0, 1.0 / 30.0, &mut rng);
        let task = world.creatures[id.0].train_work.expect("train assigned");
        assert!(world.creatures[id.0].training_task);
        assert_eq!(task.dummy_tile, (2, 2));
        // Ставим существо на рабочую позицию.
        let position = task.position;
        world.creatures[id.0].pose.position = position;
        world.creatures[id.0].stop_navigation();
        world.tick_researcher(&kwd, id, 0.5, 1.0 / 30.0, &mut rng);
        assert!(world.creatures[id.0].training_started);
        assert_eq!(world.keeper(OWNER).expect("keeper").gold(), 100);
        world.tick_researcher(&kwd, id, 1.5, 1.0 / 30.0, &mut rng);
        assert_eq!(world.keeper(OWNER).expect("keeper").gold(), 95);
        world.tick_researcher(&kwd, id, 2.5, 1.0 / 30.0, &mut rng);
        assert_eq!(world.keeper(OWNER).expect("keeper").gold(), 90);
    }

    #[test]
    fn preferred_training_is_not_idle_fallback_and_does_not_add_no_work_anger() {
        use ok_assets::kwd::creatures::{job_type, JobPreference};
        use super::super::mood::REASON_NO_WORK;

        let (mut kwd, mut world, id) = fixture();
        let def = kwd.creatures.as_mut().unwrap().get_mut(&2).unwrap();
        // This flag suppresses idle training, but not a preferred TRAIN job.
        def.flags |= creature_flag::NOT_TRAIN_WHEN_IDLE;
        def.attributes.anger_no_work = 10;
        def.happy_jobs[0] = JobPreference {
            job_type: job_type::TRAIN,
            chance: 100,
            ..JobPreference::default()
        };
        let mut rng = JavaRandom::new(42);
        world.tick_researcher(&kwd, id, 1.0, 1.0 / 30.0, &mut rng);

        let creature = &world.creatures[id.0];
        assert!(creature.train_work.is_some());
        assert_eq!(creature.research_job_picked_at, Some(1.0));
        assert_eq!(creature.mood().unwrap().get(REASON_NO_WORK), 0);
    }

    #[test]
    fn dummy_recoils_on_swing() {
        let (kwd, mut world, id) = fixture();
        let mut rng = JavaRandom::new(42);
        world.tick_researcher(&kwd, id, 0.0, 1.0 / 30.0, &mut rng);
        let position = world.creatures[id.0].train_work.expect("train").position;
        world.creatures[id.0].pose.position = position;
        world.creatures[id.0].stop_navigation();
        world.tick_researcher(&kwd, id, 0.5, 1.0 / 30.0, &mut rng);
        assert!(world.creatures[id.0].training_started);
        // Первый такт планирует замах через melee_recharge (1 с от t=1.0
        // не проходит — следующий запланирован на t=2.0).
        world.tick_training_dummy(&kwd, 1.0);
        assert!(world.objects().all(|(_, o)| o.additional_mesh != Some(0)));
        world.tick_training_dummy(&kwd, 2.0);
        assert!(world.objects().any(|(_, o)| o.object_id == 30 && o.additional_mesh == Some(0)));
        // Тренировка прервана: откат (10 кадров / 10 fps = 1 с) истекает.
        world.creatures[id.0].training_started = false;
        world.tick_training_dummy(&kwd, 3.5);
        assert!(world.objects().all(|(_, o)| o.additional_mesh != Some(0)));
    }

    #[test]
    fn no_training_without_gold() {
        let (kwd, mut world, id) = fixture();
        world.keeper_mut(OWNER).expect("keeper").set_gold(3);
        let mut rng = JavaRandom::new(42);
        world.tick_researcher(&kwd, id, 0.0, 1.0 / 30.0, &mut rng);
        assert!(world.creatures[id.0].train_work.is_none());
    }

    /// H2: готовый дальнобойный боец (монета сида 42 — настенная мишень
    /// первой) получает задачу на настенную цель и кастует в неё: откат
    /// мишени срабатывает в первый такт исполнения.
    #[test]
    fn ranged_trainee_picks_wall_target_without_artificial_recoil() {
        use ok_assets::kwd::catalog2::{creature_spell_flag, CreatureSpell as CatalogSpell};

        use super::super::WorldObject;
        use super::super::creatures::CreatureSpellSlot;

        let (mut kwd, mut world, id) = fixture();
        kwd.creature_spells = Some(
            [(
                1,
                CatalogSpell {
                    creature_spell_id: 1,
                    flags: creature_spell_flag::IS_ATTACKING,
                    recharge_time: 2.0,
                    shot_type_id: 1,
                    ..CatalogSpell::default()
                },
            )]
            .into(),
        );
        kwd.shots = Some([(1, ok_assets::kwd::catalog2::Shot {
            shot_id: 1,
            speed: 1.0,
            collide_type: ok_assets::kwd::catalog2::ShotCollideType::AllCreatures.value(),
            ..ok_assets::kwd::catalog2::Shot::default()
        })].into());
        kwd.rooms_by_terrain_id
            .as_mut()
            .expect("rooms")
            .get_mut(&7)
            .expect("training def")
            .objects[3] = 31;
        kwd.objects.as_mut().expect("objects").insert(
            31,
            GameObject {
                additional_resources: vec![ArtResource {
                    name: "wall-recoil".to_string(),
                    flags: 0,
                    type_raw: 6,
                    r#type: Some(ArtResourceType::AnimatingMesh),
                    sometimes_one: 0,
                    start_af: None,
                    end_af: None,
                    unknown_n: None,
                    data: ArtResourceData::AnimatingMesh {
                        frames: 10,
                        fps: 10,
                        start_dist: 0,
                        end_dist: 0,
                    },
                }],
                ..GameObject::default()
            },
        );
        let wall = world.push_object(WorldObject {
            object_id: 31,
            owner_id: 0,
            position: [2.0, 0.0, 1.0],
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
        world.creatures[id.0].spellbook = vec![CreatureSpellSlot {
            spell_id: 1,
            recharge_until: f64::NEG_INFINITY,
        }];

        let mut rng = JavaRandom::new(42);
        assert!(world.try_assign_train(&kwd, id, 0.0, &mut rng));
        let task = world.creatures[id.0].train_work.expect("train assigned");
        assert_eq!(task.wall_target, Some(wall));
        assert_eq!(task.dummy_tile, (2, 1));

        world.creatures[id.0].pose.position = task.position;
        world.creatures[id.0].stop_navigation();
        world.creatures[id.0].ai_state = Some(AiState::Work);
        world.tick_researcher(&kwd, id, 0.5, 1.0 / 30.0, &mut rng);
        assert!(world.creatures[id.0].training_started);
        assert_eq!(world.object(wall).expect("wall").additional_mesh, None);
        assert_eq!(world.creatures[id.0].spellbook[0].recharge_until, 3.0);
        assert!(world.shots.is_empty());
    }

    #[test]
    fn ranged_training_rejects_nearest_tile_behind_solid_terrain() {
        let (mut kwd, mut world, _) = fixture();
        let room = world.tile(1, 2).unwrap().room_id.unwrap();
        world.rooms[room as usize].coordinates = vec![(1, 2), (3, 2)];
        kwd.rooms_by_terrain_id.as_mut().unwrap().get_mut(&7).unwrap().objects = [0; 8];
        kwd.terrain_tiles.as_mut().unwrap().insert(99, Terrain {
            terrain_id: 99, flags: terrain_flag::SOLID, ..Terrain::default()
        });
        let wall_target = world.push_object(crate::world::WorldObject {
            object_id: 31, owner_id: 0, position: [4.0, 0.0, 2.0], rotation: 0.0,
            additional_mesh: None, library_item: None, loose_gold: None, loose_gold_max: None,
            health: None, damage: 0, regeneration: 0, regeneration_time: None, decay: None,
        });
        assert_eq!(world.training_shooting_tile(&kwd, room, (1, 2), wall_target), Some((1, 2)));

        world.tile_mut(2, 2).unwrap().terrain_id = 99;
        assert_eq!(world.training_shooting_tile(&kwd, room, (1, 2), wall_target), Some((3, 2)));
        world.rooms[room as usize].coordinates.pop();
        assert_eq!(world.training_shooting_tile(&kwd, room, (1, 2), wall_target), None);
    }

    /// H3: точка делится, пока комната не полна задачами и начавшими;
    /// полная комната третьего не принимает.
    #[test]
    fn trainees_share_dummy_until_room_fills() {
        let (kwd, mut world, id) = fixture();
        let mut rng = JavaRandom::new(42);
        assert!(world.try_assign_train(&kwd, id, 0.0, &mut rng));
        let second = world.spawn_creature(&kwd, 2, OWNER, [6.0, 5.0], 1, crate::world::SpawnKind::Place).expect("spawn");
        // Вместимость 2 (манекен + 1), задач 1, начавших 0 — общий манекен.
        assert!(world.try_assign_train(&kwd, second, 0.0, &mut rng));
        assert_eq!(world.creatures[second.0].train_work.expect("train").dummy_tile, (2, 2));

        world.creatures[id.0].training_started = true;
        world.creatures[second.0].training_started = true;
        let third = world.spawn_creature(&kwd, 2, OWNER, [6.0, 5.0], 1, crate::world::SpawnKind::Place).expect("spawn");
        assert!(!world.try_assign_train(&kwd, third, 0.0, &mut rng));
        assert!(world.creatures[third.0].train_work.is_none());
    }

    /// H3: не начавший тренировку в заполненной комнате невалиден.
    #[test]
    fn unstarted_trainee_is_invalid_in_full_room() {
        let (kwd, mut world, id) = fixture();
        let mut rng = JavaRandom::new(42);
        assert!(world.try_assign_train(&kwd, id, 0.0, &mut rng));
        let first = world.creatures[id.0].train_work.expect("train");
        let second = world.spawn_creature(&kwd, 2, OWNER, [6.0, 5.0], 1, crate::world::SpawnKind::Place).expect("spawn");
        assert!(world.try_assign_train(&kwd, second, 0.0, &mut rng));
        world.creatures[id.0].training_started = true;
        world.creatures[second.0].training_started = true;

        let third = world.spawn_creature(&kwd, 2, OWNER, [6.0, 5.0], 1, crate::world::SpawnKind::Place).expect("spawn");
        let task = TrainWork {
            room_index: first.room_index,
            dummy_tile: (2, 2),
            wall_target: None,
            capacity: first.capacity,
            position: first.position,
            elapsed: 0.0,
            last_step: 0.0,
            last_time: 0.0,
            next_blow: None,
        };
        assert_eq!(task.capacity, 2);
        assert!(!world.train_task_valid(&kwd, third, &task));
    }
}

/// `CreatureDisturbanceSystem.TRAINING_ROOM_ID`.
pub(super) const TRAINING_ROOM_ID: u8 = 7;
/// `Train.DISTANCE_FROM_DUMMY`.
const DISTANCE_FROM_DUMMY: f32 = 0x7FF as f32 / 4096.0;

#[derive(Debug, Clone, Copy)]
pub struct TrainWork {
    pub room_index: u32,
    /// Тайл манекена или настенной мишени (цель задачи).
    pub dummy_tile: Point,
    /// Настенная мишень (`Train.wallTarget`), `None` у манекена пола.
    pub wall_target: Option<WorldObjectId>,
    /// Вместимость комнаты на момент назначения (`Storage.maxCapacity`
    /// контроллера TRAINEE в Java заморожена конструктором).
    pub capacity: i32,
    /// Рабочая позиция у манекена (выбирается один раз при назначении);
    /// у настенной мишени — тайл стрельбы (`Train.shootingTile`).
    pub position: PlanePoint,
    /// Непрерывное время исполнения у манекена (`executionDuration`).
    elapsed: f32,
    /// Последний оплаченный шаг (`isWorkStepDue` хранит его в задаче).
    last_step: f32,
    /// Время предыдущего обновления WORK (для накопления `elapsed`).
    last_time: f64,
    /// `TrainingBlow.nextBlowTime`.
    next_blow: Option<f64>,
}

fn center(tile: Point) -> PlanePoint {
    [f32::from(tile.0), f32::from(tile.1)]
}

fn manhattan(a: Point, b: Point) -> u32 {
    u32::from(a.0.abs_diff(b.0)) + u32::from(a.1.abs_diff(b.1))
}

/// `Train.trainingCost`: `abs` от переменной уровня.
fn training_cost(kwd: &KwdFile) -> i32 {
    let cost = misc_value(kwd, MiscType::ModifyPlayerGoldWhileTrainingPerSecond);
    (cost as i32).abs()
}

/// `Train.trainingRoomMaxExperienceLevel`.
fn training_max_level(kwd: &KwdFile) -> i32 {
    misc_value(kwd, MiscType::TrainingRoomMaxExperienceLevel) as i32
}

impl World {
    fn valid_train_room(&self, room: u32, owner: u8) -> bool {
        self.rooms
            .get(room as usize)
            .is_some_and(|r| r.room_id == TRAINING_ROOM_ID && r.owner_id == owner && !r.destroyed)
    }

    /// `CreatureController.hasRangedAttackReady`: есть атакующее
    /// заклинание, чья перезарядка истекла (`rechargeUntil < time`).
    fn ranged_attack_ready(&self, kwd: &KwdFile, id: WorldCreatureId, time: f64) -> bool {
        let Some(creature) = self.creatures.get(id.0) else {
            return false;
        };
        creature.spellbook.iter().any(|slot| {
            slot.recharge_until < time
                && kwd
                    .creature_spells
                    .as_ref()
                    .and_then(|spells| spells.get(&slot.spell_id))
                    .is_some_and(|def| def.flags & creature_spell_flag::IS_ATTACKING != 0)
        })
    }

    /// `Train.isValid`: золото хранителя хватает на шаг, уровень ниже
    /// потолка комнаты, комната цела; у настенной мишени — готовая
    /// дальнобойная атака (после первого шага работы); комната,
    /// заполнившаяся до прихода (`AbstractRoomTask.isValid` +
    /// `isFullCapacity`), не начавшего тренировку не пускает.
    fn train_task_valid(&self, kwd: &KwdFile, id: WorldCreatureId, task: &TrainWork) -> bool {
        let creature = &self.creatures[id.0];
        if !self.valid_train_room(task.room_index, creature.owner_id) {
            return false;
        }
        if self
            .tile(task.dummy_tile.0, task.dummy_tile.1)
            .and_then(|t| t.room_id)
            != Some(task.room_index)
        {
            return false;
        }
        if task.wall_target.is_some()
            && task.elapsed >= 1.0
            && !self.ranged_attack_ready(kwd, id, self.game_time)
        {
            return false;
        }
        if !creature.training_started {
            let capacity = if task.capacity > 0 {
                task.capacity
            } else {
                self.training_spots(kwd, task.room_index).2
            };
            let started = self
                .creatures
                .iter()
                .filter(|c| {
                    c.training_started
                        && c.train_work.is_some_and(|w| w.room_index == task.room_index)
                })
                .count() as i32;
            if capacity > 0 && started >= capacity {
                return false;
            }
        }
        let gold_ok = self
            .keeper(creature.owner_id)
            .is_some_and(|keeper| keeper.gold() >= training_cost(kwd));
        gold_ok && i32::from(creature.level) < training_max_level(kwd)
    }

    /// `RoomTraineeControl.getMaxCapacity` тренировочной комнаты: один
    /// ученик на манекен/мишень плюс один.
    pub(super) fn training_capacity(&self, kwd: &KwdFile, room_index: u32) -> i32 {
        self.training_spots(kwd, room_index).2
    }

    /// Мебель комнаты (`RoomTraineeControl.getCoordinates` — пол и стены)
    /// по отдельности и вместимость (`furniture + 1`, если мебель есть).
    fn training_spots(&self, kwd: &KwdFile, room_index: u32) -> (Vec<Point>, Vec<Point>, i32) {
        let Some(room) = self.rooms.get(room_index as usize) else {
            return (Vec::new(), Vec::new(), 0);
        };
        let (floor, wall) = self.room_furniture_tiles(kwd, room);
        let furniture = floor.len() + wall.len();
        let capacity = if furniture > 0 { furniture as i32 + 1 } else { 0 };
        (floor, wall, capacity)
    }

    /// Настенная мебель на тайле комнаты (мишень — объект из `objects[3..6]`).
    fn wall_furniture_at(&self, kwd: &KwdFile, room_index: u32, tile: Point) -> Option<WorldObjectId> {
        let room = self.rooms.get(room_index as usize)?;
        let def = kwd
            .rooms_by_terrain_id
            .as_ref()
            .and_then(|rooms| rooms.get(&room.terrain_id))?;
        let wall_ids: Vec<u8> = def.objects[3..6].iter().copied().filter(|&id| id != 0).collect();
        self.objects()
            .find(|(_, object)| {
                wall_ids.contains(&object.object_id)
                    && object.position[0].round() as i32 == i32::from(tile.0)
                    && object.position[2].round() as i32 == i32::from(tile.1)
            })
            .map(|(id, _)| id)
    }

    /// TaskManager.getShootingTile: first rule out candidates that cannot
    /// actually see the chosen target.
    fn training_shooting_tile(
        &self,
        kwd: &KwdFile,
        room_index: u32,
        start: Point,
        wall_target: WorldObjectId,
    ) -> Option<Point> {
        let room = self.rooms.get(room_index as usize)?;
        let target = self.object(wall_target)?.position;
        let (floor, wall, _) = self.training_spots(kwd, room_index);
        let mut furniture: Vec<Point> = floor;
        furniture.extend(wall);
        room.coordinates
            .iter()
            .copied()
            .filter(|tile| {
                !furniture.contains(tile)
                    && room_accessible(self, kwd, None, *tile, room_index)
                    && self.has_line_of_sight(kwd, center(*tile), [target[0], target[2]])
            })
            .min_by_key(|&tile| manhattan(start, tile))
    }

    /// Ближайший свободный (или общий) манекен ближайшей комнаты, как
    /// `assignClosestRoomTask` + `getTrainingSpot`: комнаты по возрастанию
    /// дистанции (при равной — поздняя заменяет в `TreeMap`), пробуется
    /// один манекен. Возвращает комнату, тайл цели, настенную мишень
    /// (`Some` у настенной цели) и тайл стрельбы для неё.
    fn closest_train_spot(
        &self,
        kwd: &KwdFile,
        id: WorldCreatureId,
        time: f64,
        rng: &mut JavaRandom,
    ) -> Option<(u32, Point, Option<WorldObjectId>, Option<Point>)> {
        let creature = self.creature(id)?;
        let start = position_tile(creature.pose.position)?;
        let pathfinder = PathFinder::new(self, kwd, self.creature_agent(kwd, creature));
        let mut rooms: BTreeMap<u32, u32> = BTreeMap::new();
        for (index, room) in self.rooms.iter().enumerate() {
            if room.room_id != TRAINING_ROOM_ID
                || room.owner_id != creature.owner_id
                || room.destroyed
            {
                continue;
            }
            let (_, _, capacity) = self.training_spots(kwd, index as u32);
            if capacity == 0 {
                continue;
            }
            if let Some(nearest) = room.coordinates.iter().map(|&t| manhattan(start, t)).min() {
                rooms.insert(nearest, index as u32);
            }
        }
        // Готовность дальнобойной атаки нужна `getTrainingSpot` ниже.
        let ranged = self.ranged_attack_ready(kwd, id, time);
        for index in rooms.into_values() {
            let (floor, wall, capacity) = self.training_spots(kwd, index);
            let wall_set: std::collections::HashSet<Point> = wall.iter().copied().collect();
            let mut spots = floor;
            spots.extend(wall);
            let spots: Vec<Point> = spots
                .into_iter()
                .filter(|&tile| room_accessible(self, kwd, None, tile, index))
                .collect();
            if spots.is_empty() {
                continue;
            }
            // `taskPoints` в Java: все выданные задачи тренировки комнаты.
            let reserved: Vec<Point> = self
                .creatures
                .iter()
                .filter_map(|c| c.train_work.filter(|w| w.room_index == index).map(|w| w.dummy_tile))
                .collect();
            // `getCurrentCapacity` контроллера: только начавшие (`addOccupant`
            // в `executeTask` при первом исполнении у манекена).
            let occupants = self
                .creatures
                .iter()
                .filter(|c| {
                    c.training_started
                        && c.train_work.is_some_and(|w| w.room_index == index)
                })
                .count() as i32;
            let free: Vec<Point> = spots
                .iter()
                .copied()
                .filter(|tile| !reserved.contains(tile))
                .collect();
            // Точка не делится, когда комната полна (задачи + начавшие),
            // иначе выбирается из всех.
            let candidates = if !free.is_empty()
                || reserved.len() as i32 + occupants >= capacity
            {
                free
            } else {
                spots
            };
            // `getTrainingSpot`: дальнобойный готовый с вероятностью 1/2
            // сначала смотрит настенные мишени, иначе — манекены пола;
            // без подходящей при готовности — любая ближайшая.
            let wall_first = ranged && rng.next_boolean();
            let mut chosen = candidates
                .iter()
                .copied()
                .filter(|tile| wall_set.contains(tile) == wall_first)
                .min_by_key(|&tile| manhattan(start, tile));
            if chosen.is_none() && ranged {
                chosen = candidates.iter().copied().min_by_key(|&tile| manhattan(start, tile));
            }
            let Some(chosen) = chosen else {
                continue;
            };
            if wall_set.contains(&chosen) {
                let Some(wall_target) = self.wall_furniture_at(kwd, index, chosen) else {
                    continue;
                };
                let Some(shooting) = self.training_shooting_tile(kwd, index, start, wall_target) else {
                    continue;
                };
                if pathfinder.is_reachable(start, chosen) {
                    return Some((index, chosen, Some(wall_target), Some(shooting)));
                }
            } else if pathfinder.is_reachable(start, chosen) {
                return Some((index, chosen, None, None));
            }
        }
        None
    }

    pub(super) fn train_available(
        &mut self, kwd: &KwdFile, id: WorldCreatureId, time: f64, rng: &mut JavaRandom,
    ) -> bool {
        let creature = &self.creatures[id.0];
        let owner = creature.owner_id;
        let available = self.closest_train_spot(kwd, id, time, rng).is_some();
        if !available && self.room_type_count(owner, 7) == 0 {
            self.publish_room_wanted(owner, super::keeper_ai::WANTED_TRAINEE);
        }
        available
            && self.keeper(owner).is_some_and(|keeper| keeper.gold() >= training_cost(kwd))
            && i32::from(self.creatures[id.0].level) < training_max_level(kwd)
    }

    /// `assignTask(TRAIN)` из `findWork`: после любимых работ и гнева
    /// без работы; настенные цели выбирает `getTrainingSpot`.
    pub(super) fn try_assign_train(
        &mut self,
        kwd: &KwdFile,
        id: WorldCreatureId,
        time: f64,
        rng: &mut JavaRandom,
    ) -> bool {
        let creature = &self.creatures[id.0];
        let owner = creature.owner_id;
        let gold_ok = self
            .keeper(owner)
            .is_some_and(|keeper| keeper.gold() >= training_cost(kwd));
        if !gold_ok || i32::from(creature.level) >= training_max_level(kwd) {
            return false;
        }
        let Some((room_index, dummy_tile, wall_target, shooting_tile)) =
            self.closest_train_spot(kwd, id, time, rng)
        else {
            if self.room_type_count(owner, 7) == 0 {
                self.publish_room_wanted(owner, super::keeper_ai::WANTED_TRAINEE);
            }
            return false;
        };
        // `Train.getWorkPosition`: у настенной мишени — тайл стрельбы;
        // у манекена — случайный угол, один раз на задачу.
        let position = if let Some(shooting) = shooting_tile {
            center(shooting)
        } else {
            let angle = rng.next_float() * std::f32::consts::TAU;
            let origin = center(dummy_tile);
            [
                origin[0] + angle.cos() * DISTANCE_FROM_DUMMY,
                origin[1] + angle.sin() * DISTANCE_FROM_DUMMY,
            ]
        };
        let capacity = self.training_spots(kwd, room_index).2;
        let creature = &mut self.creatures[id.0];
        creature.research_work = None;
        creature.manufacture_work = None;
        creature.haul_work = None;
        creature.gamble_work = None;
        creature.collect_work = None;
        creature.torture_work = None;
        creature.pray_work = None;
        creature.guard_work = None;
        creature.eat_work = None;
        creature.lair_work = None;
        creature.pay_work = None;
        creature.mood_work = None;
        creature.train_work = Some(TrainWork {
            room_index,
            dummy_tile,
            wall_target,
            capacity,
            position,
            elapsed: 0.0,
            last_step: 0.0,
            last_time: time,
            next_blow: None,
        });
        creature.training_task = true;
        creature.training_started = false;
        true
    }

    /// `WORK.update` для задачи `Train`: исполнение у манекена,
    /// оплата раз в секунду (`isWorkStepDue` + `substractGold`).
    pub(super) fn train_work_update(
        &mut self,
        kwd: &KwdFile,
        id: WorldCreatureId,
        def: &Creature,
        time: f64,
        rng: &mut JavaRandom,
    ) {
        let Some(mut task) = self.creatures[id.0].train_work else {
            return;
        };
        if !self.train_task_valid(kwd, id, &task) {
            self.change_state(kwd, id, def, AiState::Idle, time, rng);
            return;
        }
        let dt = ((time - task.last_time).max(0.0)) as f32;
        task.last_time = time;
        let creature = &self.creatures[id.0];
        let at_target = creature.is_at_work_target(center(task.dummy_tile), task.position);
        if at_target {
            task.elapsed += dt;
            self.creatures[id.0].training_started = true;
            // `Train.executeTask` с настенной мишенью: каст при готовности.
            if let Some(wall_target) = task.wall_target {
                self.cast_training_shot(kwd, id, wall_target, time);
            }
            if task.elapsed - task.last_step >= 1.0 {
                task.last_step += 1.0;
                let owner = self.creatures[id.0].owner_id;
                self.creatures[id.0].train_work = Some(task);
                self.substract_gold(training_cost(kwd), owner);
                return;
            }
            self.creatures[id.0].train_work = Some(task);
        } else if creature.navigation().is_none() {
            self.creatures[id.0].train_work = Some(task);
            self.navigate_creature_to_work(
                kwd,
                id,
                center(task.dummy_tile),
                Some(task.position),
                Some(task.dummy_tile),
                time,
            );
        } else {
            self.creatures[id.0].train_work = Some(task);
        }
    }

    /// Java's training cast uses createShot, not fireShot. Attacking
    /// projectiles are rejected by that handler; there is no forced recoil.
    fn cast_training_shot(
        &mut self,
        kwd: &KwdFile,
        id: WorldCreatureId,
        wall_target: WorldObjectId,
        time: f64,
    ) {
        let ready = self.creatures[id.0].spellbook.iter().position(|slot| {
            slot.recharge_until < time
                && kwd
                    .creature_spells
                    .as_ref()
                    .and_then(|spells| spells.get(&slot.spell_id))
                    .is_some_and(|def| def.flags & creature_spell_flag::IS_ATTACKING != 0)
        });
        let Some(slot_index) = ready else {
            return;
        };
        let spell_id = self.creatures[id.0].spellbook[slot_index].spell_id;
        let Some(spell) = kwd.creature_spells.as_ref().and_then(|spells| spells.get(&spell_id))
        else { return };
        let creature = &mut self.creatures[id.0];
        creature.spellbook[slot_index].recharge_until = time + f64::from(spell.recharge_time) / 0.8;
        let owner = creature.owner_id;
        let position = creature.position();
        self.create_training_shot_on_object(
            kwd, spell.shot_type_id, spell.shot_data1 as i32, spell.shot_data2 as i32,
            owner, position, id, wall_target,
        );
    }

    /// Откат объекта (`TrainingDummySystem.hitDummy`): только если у
    /// объекта есть откат — первый дополнительный ресурс-анимация.
    fn trigger_dummy_recoil(&mut self, kwd: &KwdFile, object_id: WorldObjectId, time: f64) {
        let Some(object) = self.object(object_id) else {
            return;
        };
        let duration = kwd
            .objects
            .as_ref()
            .and_then(|objects| objects.get(&object.object_id))
            .and_then(|object_def| object_def.additional_resources.first())
            .and_then(|recoil| match &recoil.data {
                ArtResourceData::AnimatingMesh { frames, fps, .. }
                    if recoil.r#type == Some(ArtResourceType::AnimatingMesh) && *fps > 0 =>
                {
                    Some(f64::from(*frames) / f64::from(*fps))
                }
                _ => None,
            });
        let Some(duration) = duration else {
            return;
        };
        if let Some(object) = self.objects.get_mut(object_id.0).and_then(Option::as_mut) {
            object.additional_mesh = Some(0);
        }
        self.dummy_recoils.insert(object_id, time + duration);
    }

    /// Порт `TrainingDummySystem.processTick`: удары по манекену раз в
    /// перезарядку и откат-feedback (`additional_mesh = 0` на время
    /// анимации первого дополнительного ресурса).
    pub(super) fn tick_training_dummy(&mut self, kwd: &KwdFile, time: f64) {
        // Замахи тренирующихся. Java `swing` идёт только при виде
        // MELEE_ATTACK; в порте вида нет — его эквивалент для задачи
        // TRAIN — `training_started` в состоянии WORK (рендер выбирает
        // MELEE_ATTACK по нему же). Прерванный замах сбрасывает
        // `next_blow`, как снятие `TrainingBlow` в Java.
        let mut hits: Vec<Point> = Vec::new();
        for index in 0..self.creatures.len() {
            let creature = &self.creatures[index];
            let Some(mut task) = creature.train_work else {
                continue;
            };
            let swinging = creature.training_started
                && matches!(
                    creature.ai_state,
                    Some(AiState::Work | AiState::MeleeAttack)
                );
            if !swinging {
                if task.next_blow.is_some() {
                    task.next_blow = None;
                    self.creatures[index].train_work = Some(task);
                }
                continue;
            }
            // По настенной мишени тренировка — каст, а не замах (Java
            // `hitDummy` смотрит только мебель пола на тайле цели).
            if task.wall_target.is_some() {
                continue;
            }
            let Some(def) = kwd
                .creatures
                .as_ref()
                .and_then(|defs| defs.get(&creature.creature_id))
            else {
                continue;
            };
            // `Math.max(meleeRecharge, 0.1)`: перезарядка накапливается
            // от прошлого удара, как `nextBlowTime + swingTime`.
            let swing = def.melee_recharge.max(0.1);
            match task.next_blow {
                None => task.next_blow = Some(time + f64::from(swing)),
                Some(next) if time >= next => {
                    task.next_blow = Some(next + f64::from(swing));
                    hits.push(task.dummy_tile);
                }
                Some(_) => {}
            }
            self.creatures[index].train_work = Some(task);
        }
        for tile in hits {
            self.hit_training_dummy(kwd, tile, time);
        }
        // Концы откатов.
        let ended: Vec<super::WorldObjectId> = self
            .dummy_recoils
            .iter()
            .filter(|(_, &end)| time >= end)
            .map(|(id, _)| *id)
            .collect();
        for object_id in ended {
            self.dummy_recoils.remove(&object_id);
            if let Some(object) = self.objects.get_mut(object_id.0).and_then(Option::as_mut) {
                if object.additional_mesh == Some(0) {
                    object.additional_mesh = None;
                }
            }
        }
    }

    /// `TrainingDummySystem.hitDummy`: мебель пола на тайле манекена
    /// получает откат (`ADDITIONAL_RESOURCE_1`) на время анимации.
    fn hit_training_dummy(&mut self, kwd: &KwdFile, dummy_tile: Point, time: f64) {
        let Some(room_index) = self
            .tile(dummy_tile.0, dummy_tile.1)
            .and_then(|tile| tile.room_id)
        else {
            return;
        };
        let floor_ids: Vec<u8> = {
            let Some(room) = self.rooms.get(room_index as usize) else {
                return;
            };
            let Some(def) = kwd
                .rooms_by_terrain_id
                .as_ref()
                .and_then(|rooms| rooms.get(&room.terrain_id))
            else {
                return;
            };
            def.objects[0..3].iter().copied().filter(|&id| id != 0).collect()
        };
        if floor_ids.is_empty() {
            return;
        }
        let targets: Vec<super::WorldObjectId> = self
            .objects()
            .filter(|(_, object)| {
                floor_ids.contains(&object.object_id)
                    && object.position[0].round() as i32 == i32::from(dummy_tile.0)
                    && object.position[2].round() as i32 == i32::from(dummy_tile.1)
            })
            .map(|(id, _)| id)
            .collect();
        for object_id in targets {
            // Без анимации отката `additional_mesh` не ставится (Java:
            // `getRecoil(...) == null` — мебель пропускается).
            self.trigger_dummy_recoil(kwd, object_id, time);
        }
    }
}
