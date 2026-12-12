//! Порт мастерской: `PlayerManufactureSystem`,
//! `PlayerManufactureControl`, `ManufactureOrders` и задача
//! `Manufacture` — OpenKeeper, GPL-3.0-or-later.
//!
//! Чертежи ловушек и дверей — заказы в одном списке по порядку
//! размещения; следующий заказ — старейший чертёж без ящика. Существа
//! в мастерской добавляют очки к текущему заказу каждый такт; при
//! наборе `manufToBuild` появляется ящик (`addRoomCrate`, владелец —
//! нейтральный, пока мастерская не примет его в хранилище). Без
//! работающих существ очки раз в секунду сгорают.
//!
//! Не перенесены: укладка ящиков штабелями (`RoomCrateControl.stack`,
//! ящик появляется на тайле верстака), унос ящиков рабочими
//! (`HaulingSystem` — отдельный кусок), порядок чертежей между
//! ловушками и дверями (в Java — по глобальному EntityId).

use std::collections::BTreeMap;

use ok_assets::kwd::creatures::{animation_type, Creature};
use ok_assets::kwd::variables::MiscType;
use ok_assets::kwd::KwdFile;

use crate::movement::{position_tile, PlanePoint};
use crate::navigation::{offset, room_accessible, JavaRandom, PathFinder, Point};
use crate::researchable::ResearchableType;

use super::hunger::animation_seconds;
use super::pay::misc_value;
use super::{World, WorldCreatureId, WorldObjectId};

/// `WorkshopController` — комната мастерской (id 10).
pub(super) const WORKSHOP_ROOM_ID: u8 = 10;
/// `RoomCrateControl.CRATES_PER_STACK`.
const CRATES_PER_STACK: i32 = 3;

/// Что производить: ловушка или дверь и её ящик.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ManufactureOrder {
    pub kind: ResearchableType,
    pub type_id: i16,
    pub manuf_to_build: i32,
    pub crate_object_id: u8,
}

/// Порт `PlayerManufactureControl`.
#[derive(Debug, Clone, Copy, Default)]
pub struct PlayerManufactureControl {
    progress: i32,
    order: Option<ManufactureOrder>,
}

impl PlayerManufactureControl {
    /// Порт `manufacture(points, required)`.
    pub fn manufacture(&mut self, points: i32, required: i32) -> bool {
        self.progress += points;
        if self.progress >= required {
            self.progress = 0;
            return true;
        }
        false
    }

    /// Порт `losePoints` (не ниже нуля).
    pub fn lose_points(&mut self, points: i32) {
        self.progress = (self.progress - points).max(0);
    }

    pub fn progress(&self) -> i32 {
        self.progress
    }

    pub fn order(&self) -> Option<ManufactureOrder> {
        self.order
    }
}

/// Порт `ManufactureOrders.next`: старейший чертёж без ящика своего типа.
fn next_item(
    blueprints: &[(ResearchableType, i16)],
    crates: &BTreeMap<(ResearchableType, i16), i32>,
) -> Option<(ResearchableType, i16)> {
    let mut unassigned: BTreeMap<(ResearchableType, i16), i32> = crates.clone();
    for &item in blueprints {
        let available = unassigned.get(&item).copied().unwrap_or(0);
        if available > 0 {
            unassigned.insert(item, available - 1);
        } else {
            return Some(item);
        }
    }
    None
}

/// Ящик мастерской (`Crate` + регистрация в `RoomCrateControl`).
#[derive(Debug, Clone, Copy)]
pub struct WorkshopCrate {
    pub object: WorldObjectId,
    pub kind: ResearchableType,
    pub type_id: i16,
    /// Компонент `HauledBy`: рабочий, который несёт ящик.
    pub hauled_by: Option<WorldCreatureId>,
}

/// Хранилище ящиков одной мастерской.
#[derive(Debug, Default)]
pub struct WorkshopStorage {
    pub crates: Vec<WorkshopCrate>,
}

/// Задача `Manufacture` существа.
#[derive(Debug, Clone, Copy)]
pub struct ManufactureWork {
    pub room_index: u32,
    /// Тайл верстака.
    pub bench_tile: Point,
    pub position: PlanePoint,
    pub face: Point,
    /// `None` в пути, `Some(0)` в первый такт исполнения.
    pub elapsed: Option<f32>,
    rounds: u32,
}

#[cfg(test)]
mod tests {
    use super::*;
    use ok_assets::kwd::catalog::{room_flag, Room};
    use ok_assets::kwd::catalog2::Trap;
    use ok_assets::kwd::creatures::{job_type, CreatureAttributes, JobPreference};
    use ok_assets::kwd::terrain::{terrain_flag, Terrain};
    use ok_assets::kwd::things::{thing_creature_flag, CreatureThing, KeeperCreature, Thing, TrapThing};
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
                                10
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
                    (10, terrain_flag::ROOM | terrain_flag::OWNABLE),
                ]
                .into_iter()
                .map(|(id, flags)| (id, Terrain { terrain_id: id, flags, ..Terrain::default() }))
                .collect(),
            ),
            rooms_by_terrain_id: Some(
                [Room {
                    room_id: 10,
                    terrain_id: 10,
                    flags: room_flag::SPECIAL_TILES,
                    objects: [31, 0, 0, 0, 0, 0, 0, 0],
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
                        lair_object_id: 21,
                        happy_jobs: [
                            JobPreference {
                                job_type: job_type::MANUFACTURE,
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
                )]
                .into(),
            ),
            traps: Some(
                [(
                    1,
                    Trap {
                        trap_id: 1,
                        manuf_to_build: 25,
                        manuf_crate_object_id: 40,
                        ..Trap::default()
                    },
                )]
                .into(),
            ),
            vars: Variables {
                variables: [misc(
                    MiscType::ManufacturePointLossWhileNoWorkersPerSecond.value(),
                    100.0,
                )]
                .into_iter()
                .collect(),
                ..Variables::default()
            },
            things: Some(vec![
                Thing::KeeperCreature(KeeperCreature {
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
                }),
                Thing::Trap(TrapThing {
                    pos_x: 6,
                    pos_y: 6,
                    number_of_shots: 0,
                    trap_id: 1,
                    player_id: OWNER,
                    ..TrapThing::default()
                }),
            ]),
            ..KwdFile::default()
        };
        let mut world = World::new(&kwd, &[OWNER]).expect("world");
        world.creatures[0].manufacture_per_tick = 10;
        (kwd, world, WorldCreatureId(0))
    }

    #[test]
    fn order_from_blueprint_and_crate_completion() {
        let (kwd, mut world, id) = fixture();
        world.tick_manufacture(&kwd, 1.0 / 30.0);
        let order = world.manufactures[&OWNER].order().expect("order");
        assert_eq!(order.kind, ResearchableType::Trap);
        assert_eq!(order.type_id, 1);
        assert_eq!(order.manuf_to_build, 25);
        assert_eq!(order.crate_object_id, 40);

        let mut rng = JavaRandom::new(3);
        world.tick_researcher(&kwd, id, 0.0, 1.0 / 30.0, &mut rng);
        let task = world.creatures[id.0].manufacture_work.expect("manufacture assigned");
        assert_eq!(task.bench_tile, (2, 2));
        world.creatures[id.0].pose.position = task.position;
        world.creatures[id.0].stop_navigation();
        // 10 очков за такт: ящик на третьем такте работы (25 нужно).
        for i in 1..=3 {
            world.tick_researcher(&kwd, id, i as f64 * 0.1, 1.0 / 30.0, &mut rng);
            world.tick_manufacture(&kwd, 1.0 / 30.0);
        }
        let room_index = world
            .rooms
            .iter()
            .position(|room| room.room_id == WORKSHOP_ROOM_ID)
            .expect("workshop") as u32;
        let crates = &world.workshops[&room_index].crates;
        assert_eq!(crates.len(), 1);
        assert_eq!(crates[0].kind, ResearchableType::Trap);
        assert_eq!(crates[0].type_id, 1);
        let object = world.object(crates[0].object).expect("crate object");
        assert_eq!(object.object_id, 40);
        assert_eq!(object.owner_id, super::super::NEUTRAL_PLAYER_ID);
        // Чертёж закрыт ящиком: следующего заказа нет.
        assert!(world.manufactures[&OWNER].order().is_none());
    }

    #[test]
    fn points_lost_without_workers() {
        let (kwd, mut world, _id) = fixture();
        world.manufactures.entry(OWNER).or_default().lose_points(0);
        world.manufactures.get_mut(&OWNER).expect("control").progress = 50;
        world.game_time = 1.1;
        world.tick_manufacture(&kwd, 0.2);
        assert_eq!(world.manufactures[&OWNER].progress(), 0);
    }

    #[test]
    fn no_order_no_assignment() {
        let (kwd, mut world, id) = fixture();
        // Снимаем чертёж: без заказа работать нечего.
        world.traps.clear();
        world.tick_manufacture(&kwd, 1.0 / 30.0);
        assert!(world.manufactures[&OWNER].order().is_none());
        let mut rng = JavaRandom::new(3);
        world.tick_researcher(&kwd, id, 0.0, 1.0 / 30.0, &mut rng);
        assert!(world.creatures[id.0].manufacture_work.is_none());
    }
}

fn center(tile: Point) -> PlanePoint {
    [f32::from(tile.0), f32::from(tile.1)]
}

fn manhattan(a: Point, b: Point) -> u32 {
    u32::from(a.0.abs_diff(b.0)) + u32::from(a.1.abs_diff(b.1))
}

/// Анимация мастерской (`CreatureViewSystem.getManufactureAnimation`):
#[allow(dead_code)]
pub(super) fn manufacture_animation(def: &Creature) -> u8 {
    if def.animation(animation_type::MANUFACTURING).is_some() {
        animation_type::MANUFACTURING
    } else {
        animation_type::MELEE_ATTACK
    }
}

fn manufacture_round_seconds(def: &Creature) -> f64 {
    animation_seconds(def, manufacture_animation(def))
}

impl World {
    /// Порт `PlayerManufactureSystem.processTick`: заказы по чертежам
    /// и ящикам, сгорание очков без работающих раз в секунду.
    pub(super) fn tick_manufacture(&mut self, kwd: &KwdFile, tpf: f32) {
        let loss = misc_value(kwd, MiscType::ManufacturePointLossWhileNoWorkersPerSecond) as i32;
        let mut players: Vec<u8> = self.players.iter().copied().collect();
        players.sort_unstable();
        for &player in &players {
            let order = self.next_manufacture_order(kwd, player);
            self.manufactures
                .entry(player)
                .or_default()
                .order = order;
        }
        let now = self.game_time;
        if now.floor() == (now - f64::from(tpf)).floor() {
            return;
        }
        for &player in &players {
            let any_working = self.creatures.iter().any(|creature| {
                creature.owner_id == player
                    && creature
                        .manufacture_work
                        .is_some_and(|work| work.elapsed.is_some())
            });
            if !any_working {
                if let Some(control) = self.manufactures.get_mut(&player) {
                    control.lose_points(loss);
                }
            }
        }
    }

    /// Следующий заказ хранителя (`PlayerManufactureSystem.updateOrders`).
    fn next_manufacture_order(&self, kwd: &KwdFile, player_id: u8) -> Option<ManufactureOrder> {
        let mut blueprints: Vec<(ResearchableType, i16)> = Vec::new();
        for trap in self.traps.iter().filter(|t| t.blueprint && t.owner_id == player_id) {
            blueprints.push((ResearchableType::Trap, i16::from(trap.trap_id)));
        }
        for door in self
            .doors()
            .filter(|door| door.blueprint && door.owner_id == player_id)
        {
            blueprints.push((ResearchableType::Door, i16::from(door.door_id)));
        }
        let mut crates: BTreeMap<(ResearchableType, i16), i32> = BTreeMap::new();
        for (&room_index, storage) in &self.workshops {
            let Some(room) = self.rooms.get(room_index as usize) else {
                continue;
            };
            if room.owner_id != player_id || room.destroyed {
                continue;
            }
            for krate in &storage.crates {
                *crates.entry((krate.kind, krate.type_id)).or_insert(0) += 1;
            }
        }
        let (kind, type_id) = next_item(&blueprints, &crates)?;
        match kind {
            ResearchableType::Trap => {
                let trap = kwd
                    .traps
                    .as_ref()
                    .and_then(|traps| traps.get(&(type_id as u8)))?;
                Some(ManufactureOrder {
                    kind,
                    type_id,
                    manuf_to_build: i32::from(trap.manuf_to_build),
                    crate_object_id: trap.manuf_crate_object_id,
                })
            }
            ResearchableType::Door => {
                let door = kwd
                    .doors
                    .as_ref()
                    .and_then(|doors| doors.get(&(type_id as u8)))?;
                Some(ManufactureOrder {
                    kind,
                    type_id,
                    manuf_to_build: door.manuf_to_build as i32,
                    crate_object_id: door.manuf_crate_object_id,
                })
            }
            _ => None,
        }
    }

    /// Вместимость ящиков мастерской: тайлы без напольной мебели × 3.
    fn crate_capacity(&self, kwd: &KwdFile, room_index: u32) -> i32 {
        let Some(room) = self.rooms.get(room_index as usize) else {
            return 0;
        };
        let (floor, _) = self.room_furniture_tiles(kwd, room);
        let floor_set: std::collections::HashSet<Point> = floor.into_iter().collect();
        let free_tiles = room
            .coordinates
            .iter()
            .filter(|tile| !floor_set.contains(tile))
            .count() as i32;
        free_tiles * CRATES_PER_STACK
    }

    fn workshop_crate_count(&self, room_index: u32) -> i32 {
        self.workshops
            .get(&room_index)
            .map_or(0, |storage| storage.crates.len() as i32)
    }

    fn valid_manufacture_room(&self, room: u32, owner: u8) -> bool {
        self.rooms.get(room as usize).is_some_and(|r| {
            r.room_id == WORKSHOP_ROOM_ID && r.owner_id == owner && !r.destroyed
        })
    }

    /// `Manufacture.isValid`: мастерская цела, есть заказ, существо
    /// умеет производить, в мастерской есть место для ящика.
    fn manufacture_task_valid(
        &self,
        kwd: &KwdFile,
        id: WorldCreatureId,
        task: &ManufactureWork,
    ) -> bool {
        let creature = &self.creatures[id.0];
        self.valid_manufacture_room(task.room_index, creature.owner_id)
            && creature.manufacture_per_tick > 0
            && self
                .manufactures
                .get(&creature.owner_id)
                .and_then(|control| control.order())
                .is_some()
            && self.workshop_crate_count(task.room_index) < self.crate_capacity(kwd, task.room_index)
    }

    /// Верстаки комнаты (`RoomManufacturerControl.getCoordinates`:
    /// мебель пола и стен) и вместимость (`furniture + 1`).
    fn workshop_benches(&self, kwd: &KwdFile, room_index: u32) -> (Vec<Point>, i32) {
        let Some(room) = self.rooms.get(room_index as usize) else {
            return (Vec::new(), 0);
        };
        let (floor, wall) = self.room_furniture_tiles(kwd, room);
        let furniture = floor.len() + wall.len();
        let capacity = if furniture > 0 { furniture as i32 + 1 } else { 0 };
        let mut benches = floor;
        benches.extend(wall);
        (benches, capacity)
    }

    fn manufacture_reservations(&self, room: u32) -> Vec<Point> {
        self.creatures
            .iter()
            .filter_map(|c| {
                c.manufacture_work
                    .filter(|work| work.room_index == room)
                    .map(|work| work.bench_tile)
            })
            .collect()
    }

    /// Ближайший свободный (или общий) верстак ближайшей мастерской,
    /// как `assignClosestRoomTask` для `MANUFACTURER`.
    fn closest_manufacture_spot(
        &self,
        kwd: &KwdFile,
        id: WorldCreatureId,
        rng: &mut JavaRandom,
    ) -> Option<(u32, Point)> {
        let creature = self.creature(id)?;
        let start = position_tile(creature.pose.position)?;
        let owner = creature.owner_id;
        // Заказ и место под ящик нужны уже при выборе (`isValid` задачи).
        if self
            .manufactures
            .get(&owner)
            .and_then(|control| control.order())
            .is_none()
        {
            return None;
        }
        let pathfinder = PathFinder::new(self, kwd, self.creature_agent(kwd, creature));
        let mut rooms: BTreeMap<u32, u32> = BTreeMap::new();
        for (index, room) in self.rooms.iter().enumerate() {
            if room.room_id != WORKSHOP_ROOM_ID || room.owner_id != owner || room.destroyed {
                continue;
            }
            let (_, capacity) = self.workshop_benches(kwd, index as u32);
            if capacity == 0
                || self.workshop_crate_count(index as u32) >= self.crate_capacity(kwd, index as u32)
            {
                continue;
            }
            if let Some(nearest) = room.coordinates.iter().map(|&t| manhattan(start, t)).min() {
                rooms.insert(nearest, index as u32);
            }
        }
        for index in rooms.into_values() {
            let (benches, capacity) = self.workshop_benches(kwd, index);
            let spots: Vec<Point> = benches
                .into_iter()
                .filter(|&tile| room_accessible(self, kwd, None, tile, index))
                .collect();
            if spots.is_empty() {
                continue;
            }
            let reserved = self.manufacture_reservations(index);
            let free: Vec<Point> = spots
                .iter()
                .copied()
                .filter(|tile| !reserved.contains(tile))
                .collect();
            let candidates = if !free.is_empty() || reserved.len() as i32 >= capacity {
                free
            } else {
                spots
            };
            let chosen = match candidates.as_slice() {
                [] => continue,
                [only] => *only,
                many => many[rng.next_int(many.len() as u32) as usize],
            };
            if pathfinder.is_reachable(start, chosen) {
                return Some((index, chosen));
            }
        }
        None
    }

    fn free_manufacture_spot(
        &self,
        kwd: &KwdFile,
        id: WorldCreatureId,
        room: u32,
    ) -> Option<Point> {
        let creature = self.creature(id)?;
        let start = position_tile(creature.pose.position)?;
        let reserved = self.manufacture_reservations(room);
        let (benches, _) = self.workshop_benches(kwd, room);
        let target = benches
            .into_iter()
            .filter(|tile| {
                !reserved.contains(tile) && room_accessible(self, kwd, None, *tile, room)
            })
            .min_by_key(|&tile| manhattan(start, tile))?;
        PathFinder::new(self, kwd, self.creature_agent(kwd, creature))
            .is_reachable(start, target)
            .then_some(target)
    }

    /// Рабочая позиция у верстака (`Manufacture.getWorkPosition`).
    fn make_manufacture_work(
        &self,
        kwd: &KwdFile,
        def: &Creature,
        room_index: u32,
        tile: Point,
        rounds: u32,
    ) -> ManufactureWork {
        let mut position = center(tile);
        let mut face = tile;
        let furniture = self.furniture_at(kwd, room_index, tile);
        if let Some((object_id, object_position, on_wall)) = furniture {
            let width = kwd
                .objects
                .as_ref()
                .and_then(|objects| objects.get(&object_id))
                .map_or(0.0, |object| object.width);
            let distance = (width + def.attributes.width) * 0.5;
            let angle = if on_wall {
                // `getAngleIntoRoom - PI/8` у настенной мебели.
                (f32::from(tile.0) - object_position[0])
                    .atan2(object_position[2] - f32::from(tile.1))
                    - std::f32::consts::PI / 8.0
            } else {
                let random = super::get_tile_random(
                    (i32::from(tile.0), i32::from(tile.1)),
                    2048,
                );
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
        ManufactureWork {
            room_index,
            bench_tile: tile,
            position,
            face,
            elapsed: None,
            rounds,
        }
    }

    /// Мебель на тайле верстака: сначала пол, затем стены
    /// (`AbstractCapacityCriticalRoomTask.getFurniture`).
    pub(super) fn furniture_at(
        &self,
        kwd: &KwdFile,
        room_index: u32,
        tile: Point,
    ) -> Option<(u8, [f32; 3], bool)> {
        let room = self.rooms.get(room_index as usize)?;
        let def = kwd
            .rooms_by_terrain_id
            .as_ref()
            .and_then(|rooms| rooms.get(&room.terrain_id))?;
        for (range, on_wall) in [(&def.objects[0..3], false), (&def.objects[3..6], true)] {
            for &object_id in range.iter().filter(|&&id| id != 0) {
                if let Some(object) = self.objects().find(|(_, object)| {
                    object.object_id == object_id
                        && object.position[0].round() as i32 == i32::from(tile.0)
                        && object.position[2].round() as i32 == i32::from(tile.1)
                }) {
                    return Some((object_id, object.1.position, on_wall));
                }
            }
        }
        None
    }

    /// `assignTask(MANUFACTURE)` из любимых работ (`findWork`).
    pub(super) fn try_assign_manufacture(
        &mut self,
        kwd: &KwdFile,
        id: WorldCreatureId,
        def: &Creature,
        time: f64,
        rng: &mut JavaRandom,
    ) -> bool {
        let creature = &self.creatures[id.0];
        if creature.manufacture_per_tick <= 0 {
            return false;
        }
        if creature
            .research_job_picked_at
            .is_some_and(|last| time - last < 5.0)
        {
            return false;
        }
        let Some((room, tile)) = self.closest_manufacture_spot(kwd, id, rng) else {
            if self.room_type_count(creature.owner_id, 10) == 0 {
                let owner = creature.owner_id;
                self.publish_room_wanted(owner, super::keeper_ai::WANTED_MANUFACTURER);
            }
            return false;
        };
        let rounds = 6 + rng.next_int(7);
        let task = self.make_manufacture_work(kwd, def, room, tile, rounds);
        let creature = &mut self.creatures[id.0];
        creature.research_work = None;
        creature.train_work = None;
        creature.haul_work = None;
        creature.gamble_work = None;
        creature.collect_work = None;
        creature.torture_work = None;
        creature.pray_work = None;
        creature.guard_work = None;
        creature.training_task = false;
        creature.training_started = false;
        creature.eat_work = None;
        creature.lair_work = None;
        creature.pay_work = None;
        creature.mood_work = None;
        creature.manufacture_work = Some(task);
        creature.research_job_picked_at = Some(time);
        true
    }

    /// Проба `isTaskAvailable(MANUFACTURE)`: заказ есть и верстак
    /// достижим; производство как таковое доступно существу.
    pub(super) fn manufacture_available(
        &mut self,
        kwd: &KwdFile,
        id: WorldCreatureId,
        rng: &mut JavaRandom,
    ) -> bool {
        if self.creatures[id.0].manufacture_per_tick <= 0 {
            return false;
        }
        if self.closest_manufacture_spot(kwd, id, rng).is_some() {
            return true;
        }
        // `assignClosestRoomTask` с `assign=false` просит комнату так же.
        let owner = self.creatures[id.0].owner_id;
        if self.room_type_count(owner, WORKSHOP_ROOM_ID) == 0 {
            self.publish_room_wanted(owner, super::keeper_ai::WANTED_MANUFACTURER);
        }
        false
    }

    /// `assignTask(MANUFACTURE)` из работы настроения: тот же выбор
    /// верстака, но без гейта `JobPicked` и без просьбы о комнате
    /// (как `assign_research_task`).
    pub(super) fn assign_manufacture_task(
        &mut self,
        kwd: &KwdFile,
        id: WorldCreatureId,
        def: &Creature,
        rng: &mut JavaRandom,
    ) -> bool {
        if self.creatures[id.0].manufacture_per_tick <= 0 {
            return false;
        }
        let Some((room, tile)) = self.closest_manufacture_spot(kwd, id, rng) else {
            return false;
        };
        let rounds = 6 + rng.next_int(7);
        let task = self.make_manufacture_work(kwd, def, room, tile, rounds);
        let creature = &mut self.creatures[id.0];
        creature.clear_tasks();
        creature.manufacture_work = Some(task);
        true
    }

    /// `WORK.update` для задачи `Manufacture`.
    pub(super) fn manufacture_work_update(
        &mut self,
        kwd: &KwdFile,
        id: WorldCreatureId,
        def: &Creature,
        time: f64,
        rng: &mut JavaRandom,
    ) {
        use super::research_work::AiState;
        let Some(mut task) = self.creatures[id.0].manufacture_work else {
            return;
        };
        if !self.manufacture_task_valid(kwd, id, &task) {
            self.change_state(kwd, id, def, AiState::Idle, time, rng);
            return;
        }
        let creature = &self.creatures[id.0];
        let at_target = creature.is_at_work_target(center(task.bench_tile), task.position);
        if at_target {
            // `moveToOtherSpot`: после 6–12 кругов анимации — к
            // ближайшему свободному верстаку, если такой есть.
            let duration = task.elapsed.unwrap_or(0.0);
            let round_time = manufacture_round_seconds(def);
            if round_time > 0.0 && f64::from(duration) >= f64::from(task.rounds) * round_time {
                if let Some(tile) = self.free_manufacture_spot(kwd, id, task.room_index) {
                    let room = task.room_index;
                    let rounds = 6 + rng.next_int(7);
                    task = self.make_manufacture_work(kwd, def, room, tile, rounds);
                    self.creatures[id.0].manufacture_work = Some(task);
                    return;
                }
            }
            task.elapsed = Some(duration);
            self.creatures[id.0].manufacture_work = Some(task);
            self.manufacture_execute(kwd, id);
        } else if creature.navigation().is_none() {
            self.creatures[id.0].manufacture_work = Some(task);
            self.navigate_creature_to_work(
                kwd,
                id,
                center(task.bench_tile),
                Some(task.position),
                Some(task.face),
                time,
            );
        } else {
            self.creatures[id.0].manufacture_work = Some(task);
        }
    }

    /// `Manufacture.executeTask`: очки каждый такт; готовый заказ —
    /// ящик на тайле верстака в хранилище мастерской.
    fn manufacture_execute(&mut self, kwd: &KwdFile, id: WorldCreatureId) {
        let (owner, points, bench_tile, room_index) = {
            let creature = &self.creatures[id.0];
            let Some(task) = creature.manufacture_work else {
                return;
            };
            (
                creature.owner_id,
                creature.manufacture_per_tick,
                task.bench_tile,
                task.room_index,
            )
        };
        let Some(order) = self
            .manufactures
            .get(&owner)
            .and_then(|control| control.order())
        else {
            return;
        };
        let finished = self
            .manufactures
            .get_mut(&owner)
            .map_or(false, |control| control.manufacture(points, order.manuf_to_build));
        if !finished {
            return;
        }
        let object_id =
            self.push_object(super::WorldObject {
                object_id: order.crate_object_id,
                owner_id: super::NEUTRAL_PLAYER_ID,
                position: [
                    f32::from(bench_tile.0),
                    super::object_position_y(order.crate_object_id),
                    f32::from(bench_tile.1),
                ],
                rotation: 0.0,
                additional_mesh: None,
                library_item: None,
                loose_gold: None,
                health: super::object_health(kwd, order.crate_object_id),
                damage: 0,
                regeneration: super::object_regeneration(kwd, order.crate_object_id),
                regeneration_time: None,
                decay: None,
            });
        self.workshops.entry(room_index).or_default().crates.push(WorkshopCrate {
            object: object_id,
            kind: order.kind,
            type_id: order.type_id,
            hauled_by: None,
        });
    }
}
