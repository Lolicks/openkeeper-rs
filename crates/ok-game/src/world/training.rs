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
//! Не перенесено: тренировка по настенным целям (`getTrainingSpot` при
//! готовой дальнобойной атаке — выстрелы существ по объектам), ветка
//! TRAIN в любимых работах (выбирается только RESEARCH).

use std::collections::BTreeMap;

use ok_assets::kwd::art::{ArtResourceData, ArtResourceType};
use ok_assets::kwd::creatures::Creature;
use ok_assets::kwd::variables::MiscType;
use ok_assets::kwd::KwdFile;

use crate::movement::{position_tile, PlanePoint};
use crate::navigation::{room_accessible, JavaRandom, PathFinder, Point};

use super::pay::misc_value;
use super::research_work::AiState;
use super::{World, WorldCreatureId};

#[cfg(test)]
mod tests {
    use super::*;
    use ok_assets::kwd::art::ArtResource;
    use ok_assets::kwd::catalog::{room_flag, GameObject, Room, TileConstruction};
    use ok_assets::kwd::creatures::CreatureAttributes;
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
}

/// `CreatureDisturbanceSystem.TRAINING_ROOM_ID`.
pub(super) const TRAINING_ROOM_ID: u8 = 7;
/// `Train.DISTANCE_FROM_DUMMY`.
const DISTANCE_FROM_DUMMY: f32 = 0x7FF as f32 / 4096.0;

#[derive(Debug, Clone, Copy)]
pub struct TrainWork {
    pub room_index: u32,
    /// Тайл манекена (цель задачи).
    pub dummy_tile: Point,
    /// Рабочая позиция у манекена (выбирается один раз при назначении).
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

    /// `Train.isValid`: золото хранителя хватает на шаг, уровень ниже
    /// потолка комнаты, комната цела.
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
        let gold_ok = self
            .keeper(creature.owner_id)
            .map_or(false, |keeper| keeper.gold() >= training_cost(kwd));
        gold_ok && i32::from(creature.level) < training_max_level(kwd)
    }

    /// Манекены комнаты (`RoomTraineeControl.getCoordinates` — только
    /// мебель пола) и её вместимость (`furniture + 1`, если мебель есть).
    fn training_spots(&self, kwd: &KwdFile, room_index: u32) -> (Vec<Point>, i32) {
        let Some(room) = self.rooms.get(room_index as usize) else {
            return (Vec::new(), 0);
        };
        let (floor, wall) = self.room_furniture_tiles(kwd, room);
        let furniture = floor.len() + wall.len();
        let capacity = if furniture > 0 { furniture as i32 + 1 } else { 0 };
        (floor, capacity)
    }

    /// Ближайший свободный (или общий) манекен ближайшей комнаты, как
    /// `assignClosestRoomTask`: комнаты по возрастанию дистанции (при
    /// равной — поздняя заменяет в `TreeMap`), пробуется один манекен.
    fn closest_train_spot(
        &self,
        kwd: &KwdFile,
        id: WorldCreatureId,
        _rng: &mut JavaRandom,
    ) -> Option<(u32, Point)> {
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
            let (_, capacity) = self.training_spots(kwd, index as u32);
            if capacity == 0 {
                continue;
            }
            if let Some(nearest) = room.coordinates.iter().map(|&t| manhattan(start, t)).min() {
                rooms.insert(nearest, index as u32);
            }
        }
        for index in rooms.into_values() {
            let (dummies, capacity) = self.training_spots(kwd, index);
            let spots: Vec<Point> = dummies
                .into_iter()
                .filter(|&tile| room_accessible(self, kwd, None, tile, index))
                .collect();
            if spots.is_empty() {
                continue;
            }
            let reserved: Vec<Point> = self
                .creatures
                .iter()
                .filter_map(|c| c.train_work.filter(|w| w.room_index == index).map(|w| w.dummy_tile))
                .collect();
            let occupants = self
                .creatures
                .iter()
                .filter(|c| c.train_work.is_some_and(|w| w.room_index == index))
                .count() as i32;
            let free: Vec<Point> = spots
                .iter()
                .copied()
                .filter(|tile| !reserved.contains(tile))
                .collect();
            // Точка не делится, когда комната полна (занятые + занятые
            // точками задачи), иначе выбирается из всех.
            let candidates = if !free.is_empty()
                || reserved.len() as i32 + occupants >= capacity
            {
                free
            } else {
                spots
            };
            // `getTrainingSpot` без настенных целей: ближайший манекен.
            let chosen = candidates.into_iter().min_by_key(|&tile| manhattan(start, tile))?;
            if pathfinder.is_reachable(start, chosen) {
                return Some((index, chosen));
            }
        }
        None
    }

    /// `assignTask(TRAIN)` из `findWork`: после любимых работ и гнева
    /// без работы. Настенные цели не выбираются (см. шапку файла).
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
            .map_or(false, |keeper| keeper.gold() >= training_cost(kwd));
        if !gold_ok || i32::from(creature.level) >= training_max_level(kwd) {
            return false;
        }
        let Some((room_index, dummy_tile)) = self.closest_train_spot(kwd, id, rng) else {
            if self.room_type_count(owner, 7) == 0 {
                self.publish_room_wanted(owner, super::keeper_ai::WANTED_TRAINEE);
            }
            return false;
        };
        // `Train.getWorkPosition`: случайный угол, один раз на задачу.
        let angle = rng.next_float() * std::f32::consts::TAU;
        let origin = center(dummy_tile);
        let position = [
            origin[0] + angle.cos() * DISTANCE_FROM_DUMMY,
            origin[1] + angle.sin() * DISTANCE_FROM_DUMMY,
        ];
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

    /// Порт `TrainingDummySystem.processTick`: удары по манекену раз в
    /// перезарядку и откат-feedback (`additional_mesh = 0` на время
    /// анимации первого дополнительного ресурса).
    pub(super) fn tick_training_dummy(&mut self, kwd: &KwdFile, time: f64) {
        // Замахи тренирующихся.
        let mut hits: Vec<Point> = Vec::new();
        for index in 0..self.creatures.len() {
            let creature = &self.creatures[index];
            let Some(mut task) = creature.train_work.filter(|_| creature.training_started) else {
                continue;
            };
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
            let Some(object) = self.objects.get_mut(object_id.0).and_then(Option::as_mut) else {
                continue;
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
                })
                .unwrap_or(0.0);
            object.additional_mesh = Some(0);
            self.dummy_recoils.insert(object_id, time + duration);
        }
    }
}
