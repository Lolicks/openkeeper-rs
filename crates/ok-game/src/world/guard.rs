//! Порт задачи `Guard` (`TaskManager.assignTask(GUARD)` →
//! `assignClosestRoomTask(ObjectType.GUARD)`, задача `Guard`):
//! ближайшая Сторожевая комната своего хранителя, случайный
//! достижимый тайл комнаты как зарезервированная точка задачи;
//! сам страж идёт на ближайший guard post комнаты — тайл, где
//! комната не продолжается по обеим противоположным сторонам
//! (углы и концы одноширинных частей), и стоит там 75 тактов
//! (на обычном тайле комнаты — 50), плюс случайные такты из
//! `MAX_TIME_IN_GUARD_ROOM_BEFORE_WANDERING_TO_GUARD_POST_SECONDS`,
//! затем уходит к другому посту.
//!
//! Объявлен в `research_work.rs` через `#[path]` (прецедент
//! `possessed`/`hero_retreat`): `world.rs` принадлежит другому
//! агенту; `research_work` реэкспортирует `GuardWork`.
//!
//! Сторожевая в Rust определяется по имени определения комнаты
//! (`Rooms.kwd`: "Guard Room"), как Арена/Тюрьма в `creatures.rs`;
//! числового id у неё в порте нет. Просьба о комнате публикуется с
//! видом 10 (`WANTED_GUARD`); `keeper_ai.rs` картирует его в комнату
//! 9 (`ROOM_GUARD_ROOM`) в `ROOMS_WANTED`.

use std::collections::BTreeMap;
use std::collections::HashSet;

use ok_assets::kwd::creatures::Creature;
use ok_assets::kwd::variables::MiscType;
use ok_assets::kwd::KwdFile;

use crate::keeper::KEEPER1_ID;
use crate::movement::{position_tile, PlanePoint};
use crate::navigation::{room_accessible, JavaRandom, PathFinder, Point};
use crate::world::pay::misc_value;
use crate::world::research_work::AiState;
use crate::world::{World, WorldCreatureId};

/// Вид просьбы о Сторожевой для `publish_room_wanted`
/// (`ObjectType.GUARD` в Java; картируется в `ROOMS_WANTED` в `keeper_ai.rs`).
pub(super) const WANTED_GUARD: u8 = 10;

/// `Guard.GUARD_POST_TICKS`: минимум тактов на guard post.
const GUARD_POST_TICKS: i32 = 75;
/// `Guard.ROOM_TILE_TICKS`: минимум тактов на обычном тайле комнаты.
const ROOM_TILE_TICKS: i32 = 50;

/// Задача `Guard` существа.
#[derive(Debug, Clone, Copy)]
pub struct GuardWork {
    pub room_index: u32,
    /// Зарезервированная точка задачи комнаты (вместимость 1/тайл).
    pub reserved_tile: Point,
    /// Текущий guard post: ближайший при назначении, затем следующий
    /// случайно выбранный (`Guard.getTarget`/`getNextGuardPost`).
    pub post: Point,
    /// `TaskComponent.taskStarted`.
    pub started: bool,
    /// `TaskComponent.taskDuration`: секунды работы у постов.
    pub duration: f32,
    /// Момент прибытия на текущий пост (`Guard.arrivalTime`), -1 — нет.
    arrival: f32,
    /// Сколько стоять на текущем посту (`Guard.standTime`), секунды.
    stand_time: f32,
}

fn center(tile: Point) -> PlanePoint {
    [f32::from(tile.0), f32::from(tile.1)]
}

fn manhattan(a: Point, b: Point) -> u32 {
    u32::from(a.0.abs_diff(b.0)) + u32::from(a.1.abs_diff(b.1))
}

impl World {
    /// Сторожевая ли комната: определение по террейну с именем
    /// "Guard Room" (как комнаты Арены/Тюрьмы в `creatures.rs`).
    fn is_guard_room(&self, kwd: &KwdFile, room_index: u32) -> bool {
        let Some(room) = self.rooms.get(room_index as usize) else {
            return false;
        };
        kwd.rooms_by_terrain_id
            .as_ref()
            .and_then(|rooms| rooms.get(&room.terrain_id))
            .is_some_and(|def| def.name.eq_ignore_ascii_case("Guard Room"))
    }

    fn guard_room_count(&self, kwd: &KwdFile, owner: u8) -> usize {
        self.rooms
            .iter()
            .enumerate()
            .filter(|(index, room)| {
                room.owner_id == owner
                    && !room.destroyed
                    && self.is_guard_room(kwd, *index as u32)
            })
            .count()
    }

    /// `Guard.getGuardPosts`: тайлы, где комната не продолжается по
    /// обеим противоположным сторонам сразу.
    fn guard_posts(&self, room_index: u32) -> Vec<Point> {
        let Some(room) = self.rooms.get(room_index as usize) else {
            return Vec::new();
        };
        let tiles: HashSet<Point> = room.coordinates.iter().copied().collect();
        room.coordinates
            .iter()
            .copied()
            .filter(|&(x, y)| {
                let horizontal =
                    tiles.contains(&(x.wrapping_sub(1), y)) && tiles.contains(&(x.wrapping_add(1), y));
                let vertical =
                    tiles.contains(&(x, y.wrapping_sub(1))) && tiles.contains(&(x, y.wrapping_add(1)));
                !horizontal && !vertical
            })
            .collect()
    }

    /// Ближайший guard post (`Guard.getNearest`); без постов — точка
    /// задачи, как в оригинале.
    fn nearest_guard_post(&self, room_index: u32, from: Point, task_location: Point) -> Point {
        let mut nearest = task_location;
        let mut nearest_distance = u32::MAX;
        for post in self.guard_posts(room_index) {
            let distance = manhattan(from, post);
            if distance < nearest_distance {
                nearest_distance = distance;
                nearest = post;
            }
        }
        nearest
    }

    /// Следующий пост (`Guard.getNextGuardPost`): случайный другой
    /// guard post или, если его нет, случайный другой тайл комнаты.
    fn next_guard_post(&mut self, work: &GuardWork) -> Point {
        let mut candidates: Vec<Point> = self
            .guard_posts(work.room_index)
            .into_iter()
            .filter(|&tile| tile != work.post)
            .collect();
        if candidates.is_empty() {
            if let Some(room) = self.rooms.get(work.room_index as usize) {
                candidates = room
                    .coordinates
                    .iter()
                    .copied()
                    .filter(|&tile| tile != work.post)
                    .collect();
            }
        }
        if candidates.is_empty() {
            return work.post;
        }
        candidates[self.fast_math.next_int(candidates.len() as u32) as usize]
    }

    /// Выбор места `assignClosestRoomTask(GUARD)`: комнаты по
    /// возрастанию манхэттенской дистанции (при равной — поздняя
    /// заменяет в `TreeMap`), одна случайная точка на комнату,
    /// свободная раньше разделяемой; недостижимая — следующая
    /// комната без нового броска.
    fn closest_guard_spot(
        &self,
        kwd: &KwdFile,
        id: WorldCreatureId,
        rng: &mut JavaRandom,
    ) -> Option<(u32, Point)> {
        let creature = self.creature(id)?;
        let start = position_tile(creature.pose.position)?;
        let owner = creature.owner_id;
        let pathfinder = PathFinder::new(self, kwd, self.creature_agent(kwd, creature));
        let mut rooms: BTreeMap<u32, u32> = BTreeMap::new();
        for (index, room) in self.rooms.iter().enumerate() {
            if room.owner_id != owner || room.destroyed || !self.is_guard_room(kwd, index as u32) {
                continue;
            }
            if let Some(nearest) = room.coordinates.iter().map(|&t| manhattan(start, t)).min() {
                rooms.insert(nearest, index as u32);
            }
        }
        for room_index in rooms.into_values() {
            let room = &self.rooms[room_index as usize];
            let capacity = room.coordinates.len() as i32;
            let occupants = self
                .creatures
                .iter()
                .filter(|c| c.guard_work.is_some_and(|work| work.room_index == room_index))
                .count() as i32;
            // `RoomGuardControl`: один страж на тайл комнаты.
            if occupants >= capacity {
                continue;
            }
            let spots: Vec<Point> = room
                .coordinates
                .iter()
                .copied()
                .filter(|&tile| room_accessible(self, kwd, None, tile, room_index))
                .collect();
            if spots.is_empty() {
                continue;
            }
            let reserved: Vec<Point> = self
                .creatures
                .iter()
                .filter_map(|c| {
                    c.guard_work
                        .filter(|work| work.room_index == room_index)
                        .map(|work| work.reserved_tile)
                })
                .collect();
            let free: Vec<Point> = spots
                .iter()
                .copied()
                .filter(|tile| !reserved.contains(tile))
                .collect();
            let candidates = if !free.is_empty() || reserved.len() as i32 >= spots.len() as i32 {
                free
            } else {
                spots
            };
            if candidates.is_empty() {
                continue;
            }
            let chosen = candidates[rng.next_int(candidates.len() as u32) as usize];
            if pathfinder.is_reachable(start, chosen) {
                return Some((room_index, chosen));
            }
        }
        None
    }

    fn make_guard_work(&self, room_index: u32, reserved_tile: Point, from: Point) -> GuardWork {
        let post = self.nearest_guard_post(room_index, from, reserved_tile);
        GuardWork {
            room_index,
            reserved_tile,
            post,
            started: false,
            duration: 0.0,
            arrival: -1.0,
            stand_time: 0.0,
        }
    }

    /// `assignTask(GUARD)` из любимых работ (`findWork`): Сторожевых
    /// нет — просьба о комнате. Отметку `JobPicked` ставит вызывающий
    /// (`find_stuff_to_do`), как в `findWork` только для любимых работ.
    pub(super) fn try_assign_guard(
        &mut self,
        kwd: &KwdFile,
        id: WorldCreatureId,
        def: &Creature,
        time: f64,
        rng: &mut JavaRandom,
    ) -> bool {
        let _ = (def, time);
        let creature = &self.creatures[id.0];
        let owner = creature.owner_id;
        if creature.worker || i16::from(owner) < KEEPER1_ID {
            return false;
        }
        let Some((room_index, tile)) = self.closest_guard_spot(kwd, id, rng) else {
            if self.guard_room_count(kwd, owner) == 0 {
                self.publish_room_wanted(owner, WANTED_GUARD);
            }
            return false;
        };
        let Some(from) = position_tile(self.creatures[id.0].pose.position) else {
            return false;
        };
        let work = self.make_guard_work(room_index, tile, from);
        let creature = &mut self.creatures[id.0];
        creature.clear_tasks();
        creature.guard_work = Some(work);
        true
    }

    /// `assignTask(GUARD)` из работы настроения: тот же выбор места,
    /// но без просьбы о комнате и без отметки `JobPicked`.
    /// Видимость `pub(in crate::world)`: вызывающий — `mood_work.rs`.
    pub(in crate::world) fn assign_guard_task(
        &mut self,
        kwd: &KwdFile,
        id: WorldCreatureId,
        rng: &mut JavaRandom,
    ) -> bool {
        let Some((room_index, tile)) = self.closest_guard_spot(kwd, id, rng) else {
            return false;
        };
        let Some(from) = position_tile(self.creatures[id.0].pose.position) else {
            return false;
        };
        let work = self.make_guard_work(room_index, tile, from);
        let creature = &mut self.creatures[id.0];
        creature.clear_tasks();
        creature.guard_work = Some(work);
        true
    }

    /// Доступность поста для взвешенного выбора любимых работ без
    /// назначения (`isTaskAvailable(GUARD)`): `assignClosestRoomTask`
    /// с `assign=false` создаёт пробную задачу и проверяет её
    /// валидность; здесь повторяется только выбор места.
    pub(super) fn guard_available(
        &mut self,
        kwd: &KwdFile,
        id: WorldCreatureId,
        rng: &mut JavaRandom,
    ) -> bool {
        if self.closest_guard_spot(kwd, id, rng).is_some() {
            return true;
        }
        let owner = self.creatures[id.0].owner_id;
        if self.guard_room_count(kwd, owner) == 0 {
            self.publish_room_wanted(owner, WANTED_GUARD);
        }
        false
    }

    /// `AbstractRoomTask.isValid` для охраны: Сторожевая своя и цела.
    fn guard_task_valid(&self, kwd: &KwdFile, id: WorldCreatureId, work: &GuardWork) -> bool {
        let creature = &self.creatures[id.0];
        self.rooms.get(work.room_index as usize).is_some_and(|room| {
            room.owner_id == creature.owner_id
                && !room.destroyed
                && room.coordinates.contains(&work.post)
        }) && self.is_guard_room(kwd, work.room_index)
    }

    /// `WORK.update` для задачи `Guard`; прерывания нуждами и
    /// перепроверка логова без него — в `work_update`
    /// (`research_work.rs`), как в `CreatureState.WORK`.
    pub(super) fn guard_work_update(
        &mut self,
        kwd: &KwdFile,
        id: WorldCreatureId,
        def: &Creature,
        time: f64,
        rng: &mut JavaRandom,
    ) {
        let Some(mut work) = self.creatures[id.0].guard_work else {
            return;
        };
        if !self.guard_task_valid(kwd, id, &work) {
            self.change_state(kwd, id, def, AiState::Idle, time, rng);
            return;
        }
        let creature = &self.creatures[id.0];
        if creature.is_at_work_target(center(work.post), center(work.post)) {
            work.started = true;
            if work.arrival < 0.0 {
                // `Guard.executeTask`: только что пришёл на пост.
                work.arrival = work.duration;
                let at_post = self.guard_posts(work.room_index).contains(&work.post);
                let base_ticks = if at_post { GUARD_POST_TICKS } else { ROOM_TILE_TICKS };
                let extra_max =
                    misc_value(kwd, MiscType::MaxTimeInGuardRoomBeforeWanderingToGuardPostSeconds)
                        as i32;
                let extra = if extra_max > 0 {
                    self.fast_math.next_int(extra_max as u32) as i32
                } else {
                    0
                };
                work.stand_time = (base_ticks + extra) as f32
                    / f32::from(self.logic_ticks_per_second());
            } else if work.duration - work.arrival >= work.stand_time {
                work.post = self.next_guard_post(&work);
                work.arrival = -1.0;
            }
            self.creatures[id.0].guard_work = Some(work);
        } else if creature.navigation().is_none() {
            self.creatures[id.0].guard_work = Some(work);
            self.navigate_creature_to_work(
                kwd,
                id,
                center(work.post),
                None,
                Some(work.post),
                time,
            );
        } else {
            self.creatures[id.0].guard_work = Some(work);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ok_assets::kwd::catalog::{room_flag, Room, TileConstruction};
    use ok_assets::kwd::creatures::{job_type, CreatureAttributes, JobPreference};
    use ok_assets::kwd::terrain::{terrain_flag, Terrain};
    use ok_assets::kwd::things::{thing_creature_flag, CreatureThing, KeeperCreature, Thing};
    use ok_assets::kwd::variables::{MiscVariable, Variables};
    use ok_assets::kwd::{BridgeTerrainType, GameMap, KwdFile, LevelInfo, Tile};

    const OWNER: u8 = 3;
    const LAND_TERRAIN: u8 = 1;
    const GUARD_TERRAIN: u8 = 20;
    const FOOD_OBJECT: u8 = 50;

    /// 12×8: Сторожевая 5×5 на (1..=5, 1..=5), существо хранителя вне её.
    fn fixture(with_guard_room: bool) -> (KwdFile, World) {
        let misc = |kind: MiscType, value: f32| {
            (kind.value(), MiscVariable { variable_id: kind.value(), value, unknown1: 0, unknown2: 0 })
        };
        let kwd = KwdFile {
            level: Some(LevelInfo { ticks_per_sec: 30, ..LevelInfo::default() }),
            map: Some(GameMap {
                width: 12,
                height: 8,
                tiles: (0..8)
                    .flat_map(|y| {
                        (0..12).map(move |x| Tile {
                            terrain_id: if with_guard_room
                                && (1..=5).contains(&x)
                                && (1..=5).contains(&y)
                            {
                                GUARD_TERRAIN
                            } else {
                                LAND_TERRAIN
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
                    (LAND_TERRAIN, terrain_flag::OWNABLE),
                    (GUARD_TERRAIN, terrain_flag::ROOM | terrain_flag::OWNABLE),
                ]
                .into_iter()
                .map(|(id, flags)| (id, Terrain { terrain_id: id, flags, starting_health: 100, max_health: 100, ..Terrain::default() }))
                .collect(),
            ),
            rooms: Some([(16, Room {
                room_id: 16,
                name: "Guard Room".to_string(),
                terrain_id: GUARD_TERRAIN,
                tile_construction: TileConstruction::Normal,
                flags: room_flag::PLACEABLE_ON_LAND | room_flag::BUILDABLE,
                ..Room::default()
            })].into()),
            rooms_by_terrain_id: Some([(GUARD_TERRAIN, Room {
                room_id: 16,
                name: "Guard Room".to_string(),
                terrain_id: GUARD_TERRAIN,
                tile_construction: TileConstruction::Normal,
                flags: room_flag::PLACEABLE_ON_LAND | room_flag::BUILDABLE,
                ..Room::default()
            })].into()),
            creatures: Some([(3, Creature {
                creature_id: 3,
                happy_jobs: [
                    JobPreference { job_type: job_type::GUARD, chance: 100, ..JobPreference::default() },
                    JobPreference::default(),
                    JobPreference::default(),
                ],
                attributes: CreatureAttributes {
                    width: 0.75,
                    hp: 100,
                    speed: 2.0,
                    hunger_fill: 2,
                    hunger_rate: 1000.0,
                    ..CreatureAttributes::default()
                },
                ..Creature::default()
            })].into()),
            objects: Some([(FOOD_OBJECT, ok_assets::kwd::catalog::GameObject {
                object_id: FOOD_OBJECT,
                flags: ok_assets::kwd::catalog::object_flag::OBJECT_TYPE_FOOD,
                ..ok_assets::kwd::catalog::GameObject::default()
            })].into()),
            vars: Variables {
                variables: [misc(MiscType::MaxTimeInGuardRoomBeforeWanderingToGuardPostSeconds, 0.0)].into_iter().collect(),
                ..Variables::default()
            },
            things: Some(vec![Thing::KeeperCreature(KeeperCreature {
                player_id: OWNER,
                base: CreatureThing {
                    creature_id: 3,
                    pos_x: 7,
                    pos_y: 6,
                    level: 1,
                    initial_health: 100,
                    flags: thing_creature_flag::WILL_FIGHT,
                    ..CreatureThing::default()
                },
                ..KeeperCreature::default()
            })]),
            ..KwdFile::default()
        };
        let world = World::new(&kwd, &[OWNER]).expect("world");
        (kwd, world)
    }

    /// `Guard`: любимая работа GUARD назначает пост в Сторожевой —
    /// ближайший guard post (угол комнаты) к существу.
    #[test]
    fn guard_assigns_nearest_guard_post() {
        let (kwd, mut world) = fixture(true);
        let id = WorldCreatureId(0);
        let mut rng = JavaRandom::new(3);

        world.tick_researcher(&kwd, id, 0.0, 1.0 / 30.0, &mut rng);

        let work = world.creatures[id.0].guard_work.expect("guard assigned");
        let posts = world.guard_posts(work.room_index);
        assert!(posts.contains(&work.post), "post {:?} is a guard post", work.post);
        // Существо в (7,6): ближайший угол Сторожевой (1..=5, 1..=5) — (5,5).
        assert_eq!(work.post, (5, 5));
        assert_eq!(world.creatures[id.0].ai_state, Some(AiState::Work));
        assert_eq!(world.creatures[id.0].research_job_picked_at, Some(0.0));
    }

    /// `Guard` прерывается голодом (`WORK`): существо с начатой
    /// охраной уходит есть, задача охраны снимается.
    #[test]
    fn guard_interrupted_by_hunger() {
        let (kwd, mut world) = fixture(true);
        let id = WorldCreatureId(0);
        let mut rng = JavaRandom::new(3);
        world.tick_researcher(&kwd, id, 0.0, 1.0 / 30.0, &mut rng);
        let work = world.creatures[id.0].guard_work.expect("guard assigned");
        world.creatures[id.0].pose.position = center(work.post);
        world.creatures[id.0].stop_navigation();
        world.tick_researcher(&kwd, id, 0.5, 1.0 / 30.0, &mut rng);
        assert!(world.creatures[id.0].guard_work.expect("work").started);

        world.push_object(crate::world::WorldObject {
            object_id: FOOD_OBJECT,
            owner_id: OWNER,
            position: [9.0, crate::world::FLOOR_HEIGHT, 6.0],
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
        world.creatures[id.0].hunger.as_mut().expect("hunger").amount_needed = 1;

        world.tick_researcher(&kwd, id, 1.0, 1.0 / 30.0, &mut rng);

        assert!(world.creatures[id.0].guard_work.is_none(), "guard interrupted");
        assert!(world.creatures[id.0].eat_work.is_some(), "switched to eat");
    }
}
