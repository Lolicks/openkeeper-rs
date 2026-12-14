//! Порт задачи `Pray`: молитва существа в Храме (OpenKeeper, GPL-3.0-or-later).
//!
//! `TaskManager.assignTask(PRAY)` — `assignClosestRoomTask(WORSHIPPER)`:
//! ближайший свой Храм (порядок по манхэттену, как `TreeMap`), одна
//! случайная точка пола на комнату; свободный тайл берётся раньше
//! разделяемого, разделяется он лишь пока комната не полна
//! (`reserved + started < capacity`, где capacity — число тайлов пола).
//! Комнат нет — хранитель получает просьбу `WORSHIPPER` (молящийся).
//! Молящийся стоит в центре тайла без доворачивания; с первого такта у
//! цели он числится в комнате (`taskStarted`), дальше раз в секунду
//! работы (`Pray.executeTask`) каждый вид гнева меняется на
//! `MODIFY_CREATURE_ANGER_WHILE_PRAYING_PER_SECOND`, здоровье — на
//! `MODIFY_CREATURE_HEALTH_WHILE_PRAYING_PER_SECOND` с потолком, а
//! хранитель получает `manaGenPrayer` существа. Задача сама не
//! заканчивается: прерывают её голод, сон и жалованье (`WORK`).

use std::collections::BTreeMap;

use ok_assets::kwd::creatures::Creature;
use ok_assets::kwd::variables::MiscType;
use ok_assets::kwd::KwdFile;

use crate::keeper::KEEPER1_ID;
use crate::movement::{position_tile, PlanePoint};
use crate::navigation::{room_accessible, JavaRandom, PathFinder, Point};

use super::mood::{
    REASON_GENERAL, REASON_NO_FOOD, REASON_NO_LAIR, REASON_NO_PAY, REASON_NO_WORK, REASON_OTHER,
};
use super::pay::misc_value;
use super::research_work::AiState;
use super::{World, WorldCreatureId};

/// Комната Храма (id 13).
const TEMPLE_ROOM_ID: u8 = 13;

/// Задача `Pray` существа.
#[derive(Debug, Clone, Copy)]
pub struct PrayWork {
    pub room_index: u32,
    /// Тайл пола Храма, на котором стоит молящийся.
    pub tile: Point,
    /// `getWorkPosition`: центр `tile`.
    pub position: PlanePoint,
    /// `getFaceLocation`: сам тайл. Не задаёт поворот: `isFaceTarget` у Pray ложен.
    pub face: Point,
    /// `TaskComponent.taskStarted`: существо уже числится в Храме.
    pub started: bool,
    /// `TaskComponent.taskDuration`: накопленные секунды у цели.
    pub duration: f32,
    /// `AbstractTask`: время работы последней секунды молитвы.
    last_step: f32,
}

fn center(tile: Point) -> PlanePoint {
    [f32::from(tile.0), f32::from(tile.1)]
}

fn manhattan(a: Point, b: Point) -> u32 {
    u32::from(a.0.abs_diff(b.0)) + u32::from(a.1.abs_diff(b.1))
}

impl PrayWork {
    pub fn new(room_index: u32, tile: Point) -> Self {
        Self {
            room_index,
            tile,
            position: center(tile),
            face: tile,
            started: false,
            duration: 0.0,
            last_step: 0.0,
        }
    }

    /// `Pray.executeTask`: раз в секунду работы, не чаще одной секунды
    /// за вызов (как `MoodWork::work_step_due`).
    fn work_step_due(&mut self, duration: f32) -> bool {
        if duration - self.last_step < 1.0 {
            return false;
        }
        self.last_step += 1.0;
        true
    }
}

impl World {
    /// `TaskManager.assignTask(PRAY)` из любимых работ: ближайший Храм,
    /// случайный достижимый тайл пола. Храмов нет — просьба молящегося.
    pub(super) fn try_assign_pray(
        &mut self,
        kwd: &KwdFile,
        id: WorldCreatureId,
        _def: &Creature,
        _time: f64,
        rng: &mut JavaRandom,
    ) -> bool {
        let creature = &self.creatures[id.0];
        let owner = creature.owner_id;
        if creature.worker || i16::from(owner) < KEEPER1_ID {
            return false;
        }
        // `assignClosestRoomTask(WORSHIPPER)`: комнат нет — просьба.
        if self.room_type_count(owner, TEMPLE_ROOM_ID) == 0 {
            self.publish_room_wanted(owner, super::keeper_ai::WANTED_WORSHIPPER);
        }
        let Some((room_index, tile)) = self.closest_pray_spot(kwd, id, rng) else {
            return false;
        };
        let creature = &mut self.creatures[id.0];
        creature.clear_tasks();
        creature.pray_work = Some(PrayWork::new(room_index, tile));
        true
    }

    /// `assignTask(PRAY)` из работы настроения: тот же выбор места, но
    /// без просьбы о комнате (как `assign_research_task`).
    pub(super) fn assign_pray_task(
        &mut self,
        kwd: &KwdFile,
        id: WorldCreatureId,
        _def: &Creature,
        rng: &mut JavaRandom,
    ) -> bool {
        let Some((room_index, tile)) = self.closest_pray_spot(kwd, id, rng) else {
            return false;
        };
        let creature = &mut self.creatures[id.0];
        creature.clear_tasks();
        creature.pray_work = Some(PrayWork::new(room_index, tile));
        true
    }

    /// Выбор места `assignClosestRoomTask(WORSHIPPER)`: комнаты по
    /// возрастанию манхэттенской дистанции, одна случайная точка на
    /// комнату; недостижимая точка — следующая комната без нового броска.
    fn closest_pray_spot(
        &self,
        kwd: &KwdFile,
        id: WorldCreatureId,
        rng: &mut JavaRandom,
    ) -> Option<(u32, Point)> {
        let creature = self.creature(id)?;
        let start = position_tile(creature.pose.position)?;
        let owner = creature.owner_id;
        let pathfinder = PathFinder::new(self, kwd, self.creature_agent(kwd, creature));
        // `TreeMap` в оригинале: более поздняя комната на той же
        // дистанции заменяет предыдущую.
        let mut rooms: BTreeMap<u32, u32> = BTreeMap::new();
        for (index, room) in self.rooms.iter().enumerate() {
            if room.room_id != TEMPLE_ROOM_ID || room.owner_id != owner || room.destroyed {
                continue;
            }
            if let Some(nearest) = room.coordinates.iter().map(|&t| manhattan(start, t)).min() {
                rooms.insert(nearest, index as u32);
            }
        }
        for room_index in rooms.into_values() {
            let room = &self.rooms[room_index as usize];
            let inside = room.inside_coordinates();
            let capacity = room.coordinates.len().saturating_sub(inside.len());
            let floor: Vec<Point> = room
                .coordinates
                .iter()
                .copied()
                .filter(|tile| !inside.contains(tile))
                .filter(|&tile| room_accessible(self, kwd, None, tile, room_index))
                .collect();
            if floor.is_empty() {
                continue;
            }
            let reserved: Vec<Point> = self
                .creatures
                .iter()
                .filter_map(|c| {
                    c.pray_work
                        .filter(|work| work.room_index == room_index)
                        .map(|work| work.tile)
                })
                .collect();
            let started_count = self
                .creatures
                .iter()
                .filter(|c| {
                    c.pray_work
                        .is_some_and(|work| work.room_index == room_index && work.started)
                })
                .count();
            let free: Vec<Point> = floor
                .iter()
                .copied()
                .filter(|tile| !reserved.contains(tile))
                .collect();
            // Свободный тайл раньше разделяемого; разделяется он, лишь
            // пока комната не полна (`taskPoints + currentCapacity <
            // maxCapacity` в оригинале).
            let spots = if !free.is_empty() || reserved.len() + started_count >= capacity {
                free
            } else {
                floor
            };
            if spots.is_empty() {
                continue;
            }
            // Utils.getRandomItem(List) не расходует бросок при одном варианте.
            let chosen = match spots.as_slice() {
                [only] => *only,
                _ => spots[rng.next_int(spots.len() as u32) as usize],
            };
            if pathfinder.is_reachable(start, chosen) {
                return Some((room_index, chosen));
            }
        }
        None
    }

    /// `AbstractRoomTask.isValid` для молитвы: Храм свой и цел, тайл
    /// всё ещё пол храма (не бассейн), а начатых молящихся ещё меньше
    /// числа тайлов пола — или это существо уже числится в Храме.
    fn pray_work_valid(&self, id: WorldCreatureId, task: &PrayWork) -> bool {
        let creature = &self.creatures[id.0];
        let Some(room) = self.rooms.get(task.room_index as usize) else {
            return false;
        };
        if room.room_id != TEMPLE_ROOM_ID || room.owner_id != creature.owner_id || room.destroyed {
            return false;
        }
        let inside = room.inside_coordinates();
        if !room.coordinates.contains(&task.tile) || inside.contains(&task.tile) {
            return false;
        }
        let capacity = room.coordinates.len().saturating_sub(inside.len());
        let started_count = self
            .creatures
            .iter()
            .filter(|c| {
                c.pray_work
                    .is_some_and(|work| work.room_index == task.room_index && work.started)
            })
            .count();
        started_count < capacity || task.started
    }

    /// `WORK.update` для `Pray`.
    pub(super) fn pray_work_update(
        &mut self,
        kwd: &KwdFile,
        id: WorldCreatureId,
        def: &Creature,
        time: f64,
        rng: &mut JavaRandom,
    ) {
        let Some(mut task) = self.creatures[id.0].pray_work else {
            return;
        };
        if !self.pray_work_valid(id, &task) {
            self.change_state(kwd, id, def, AiState::Idle, time, rng);
            return;
        }
        let creature = &self.creatures[id.0];
        let at_target = creature.is_at_work_target(center(task.tile), task.position);
        if at_target {
            task.started = true;
            self.creatures[id.0].pray_work = Some(task);
            self.pray_execute(kwd, id);
        } else if creature.navigation().is_none() {
            self.creatures[id.0].pray_work = Some(task);
            self.navigate_creature_to_work(
                kwd,
                id,
                center(task.tile),
                Some(task.position),
                None, // Pray наследует AbstractTask.isFaceTarget() == false
                time,
            );
        } else {
            self.creatures[id.0].pray_work = Some(task);
        }
    }

    /// `Pray.executeTask`: секунда молитвы спокойствия, лечения и маны.
    fn pray_execute(&mut self, kwd: &KwdFile, id: WorldCreatureId) {
        let due = {
            let Some(work) = self.creatures[id.0].pray_work.as_mut() else {
                return;
            };
            let duration = work.duration;
            work.work_step_due(duration)
        };
        if !due {
            return;
        }
        let anger = misc_value(kwd, MiscType::ModifyCreatureAngerWhilePrayingPerSecond) as i32;
        let heal = misc_value(kwd, MiscType::ModifyCreatureHealthWhilePrayingPerSecond) as i32;
        let (owner, mana_gen_prayer) = {
            let creature = &self.creatures[id.0];
            (creature.owner_id, creature.mana_gen_prayer)
        };
        {
            let creature = &mut self.creatures[id.0];
            if let Some(mood) = creature.mood.as_mut() {
                mood.add(REASON_GENERAL, anger);
                mood.add(REASON_NO_FOOD, anger);
                mood.add(REASON_NO_LAIR, anger);
                mood.add(REASON_NO_WORK, anger);
                mood.add(REASON_NO_PAY, anger);
                mood.add(REASON_OTHER, anger);
            }
            if let Some(health) = creature.health.as_mut() {
                if health.current < health.maximum {
                    health.current += heal.min(health.maximum - health.current);
                }
            }
        }
        self.add_keeper_mana(owner, mana_gen_prayer);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ok_assets::kwd::catalog::{object_flag, room_flag, GameObject, Room, TileConstruction};
    use ok_assets::kwd::creatures::{job_type, CreatureAttributes, JobPreference};
    use ok_assets::kwd::terrain::{terrain_flag, Terrain};
    use ok_assets::kwd::things::{thing_creature_flag, CreatureThing, KeeperCreature, Thing};
    use ok_assets::kwd::variables::{MiscVariable, Variables};
    use ok_assets::kwd::{BridgeTerrainType, GameMap, KwdFile, LevelInfo, Tile};

    const OWNER: u8 = 3;
    const LAND_TERRAIN: u8 = 1;
    const TEMPLE_TERRAIN: u8 = 13;
    const FOOD_OBJECT: u8 = 50;
    const ANGER_PER_SECOND: i32 = -275;
    const HEALTH_PER_SECOND: i32 = 33;

    fn fixture(with_temple: bool) -> (KwdFile, World) {
        let misc = |kind: MiscType, value: f32| {
            (
                kind.value(),
                MiscVariable {
                    variable_id: kind.value(),
                    value,
                    unknown1: 0,
                    unknown2: 0,
                },
            )
        };
        let kwd = KwdFile {
            level: Some(LevelInfo {
                ticks_per_sec: 30,
                ..LevelInfo::default()
            }),
            map: Some(GameMap {
                width: 12,
                height: 8,
                tiles: (0..8)
                    .flat_map(|y| {
                        (0..12).map(move |x| Tile {
                            terrain_id: if with_temple
                                && (1..=5).contains(&x)
                                && (1..=5).contains(&y)
                            {
                                TEMPLE_TERRAIN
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
                    (TEMPLE_TERRAIN, terrain_flag::ROOM | terrain_flag::OWNABLE),
                ]
                .into_iter()
                .map(|(id, flags)| Terrain {
                    terrain_id: id,
                    flags,
                    ..Terrain::default()
                })
                .map(|terrain| (terrain.terrain_id, terrain))
                .collect(),
            ),
            rooms_by_terrain_id: Some(
                [Room {
                    room_id: TEMPLE_ROOM_ID,
                    terrain_id: TEMPLE_TERRAIN,
                    name: "Temple".to_string(),
                    tile_construction: TileConstruction::DoubleQuad,
                    flags: room_flag::PLACEABLE_ON_LAND,
                    ..Room::default()
                }]
                .into_iter()
                .map(|room| (room.terrain_id, room))
                .collect(),
            ),
            creatures: Some(
                [(
                    3,
                    Creature {
                        creature_id: 3,
                        happy_jobs: [
                            JobPreference {
                                job_type: job_type::PRAY,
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
                            mana_gen_prayer: 12,
                            hunger_fill: 2,
                            hunger_rate: 1000.0,
                            ..CreatureAttributes::default()
                        },
                        ..Creature::default()
                    },
                )]
                .into(),
            ),
            objects: Some(
                [(
                    FOOD_OBJECT,
                    GameObject {
                        object_id: FOOD_OBJECT,
                        width: 0.0,
                        flags: object_flag::OBJECT_TYPE_FOOD,
                        ..GameObject::default()
                    },
                )]
                .into(),
            ),
            vars: Variables {
                variables: [
                    misc(
                        MiscType::ModifyCreatureAngerWhilePrayingPerSecond,
                        ANGER_PER_SECOND as f32,
                    ),
                    misc(
                        MiscType::ModifyCreatureHealthWhilePrayingPerSecond,
                        HEALTH_PER_SECOND as f32,
                    ),
                ]
                .into_iter()
                .collect(),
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

    fn pray_id() -> WorldCreatureId {
        WorldCreatureId(0)
    }

    /// Телепортировать существо на место молитвы и дать такт в точке.
    fn tick_at_target(
        world: &mut World,
        kwd: &KwdFile,
        id: WorldCreatureId,
        time: f64,
        tpf: f32,
        rng: &mut JavaRandom,
    ) {
        let work = world.creatures[id.0].pray_work.expect("pray assigned");
        world.creatures[id.0].pose.position = work.position;
        world.creatures[id.0].stop_navigation();
        world.tick_researcher(kwd, id, time, tpf, rng);
    }

    fn assign_prayer(
        world: &mut World,
        kwd: &KwdFile,
        id: WorldCreatureId,
        rng: &mut JavaRandom,
    ) {
        world.tick_researcher(kwd, id, 0.0, 1.0 / 30.0, rng);
        assert!(world.creatures[id.0].pray_work.is_some(), "pray assigned");
    }

    #[test]
    fn assignment_via_tick_and_spot_not_in_pool() {
        let (kwd, mut world) = fixture(true);
        let id = pray_id();
        let mut rng = JavaRandom::new(3);

        assign_prayer(&mut world, &kwd, id, &mut rng);

        let work = world.creatures[id.0].pray_work.expect("pray work");
        let room = &world.rooms[work.room_index as usize];
        assert_eq!(room.room_id, TEMPLE_ROOM_ID);
        assert!(room.coordinates.contains(&work.tile));
        assert!(
            !room.inside_coordinates().contains(&work.tile),
            "spot {:?} must not be in the pool",
            work.tile
        );
        assert_eq!(work.position, center(work.tile));
        assert_eq!(work.face, work.tile);
    }

    #[test]
    fn missing_temple_queues_worshipper_wanted() {
        let (kwd, mut world) = fixture(false);
        let id = pray_id();
        let mut rng = JavaRandom::new(3);

        world.tick_researcher(&kwd, id, 0.0, 1.0 / 30.0, &mut rng);

        assert!(world.creatures[id.0].pray_work.is_none());
        let queue = world.room_wanted.get(&OWNER).expect("room wanted queue");
        assert!(
            queue.contains(&super::super::keeper_ai::WANTED_WORSHIPPER),
            "queue {queue:?}"
        );
    }

    #[test]
    fn prayer_steps_once_per_second() {
        let (kwd, mut world) = fixture(true);
        let id = pray_id();
        let mut rng = JavaRandom::new(3);
        assign_prayer(&mut world, &kwd, id, &mut rng);

        world.creatures[id.0]
            .mood
            .as_mut()
            .expect("mood")
            .counters = [1000, 2000, 100, 0, 3000, 500];
        world.creatures[id.0].health.as_mut().expect("health").current = 50;
        let mana_before = world.keeper(OWNER).expect("keeper").mana();
        let mana_gen = world.creatures[id.0].mana_gen_prayer;
        assert_eq!(mana_gen, 12);

        // Первый такт у цели: задача начата, эффектов ещё нет.
        tick_at_target(&mut world, &kwd, id, 0.0, 0.25, &mut rng);
        assert!(world.creatures[id.0].pray_work.expect("work").started);
        assert_eq!(world.creatures[id.0].mood.expect("mood").counters, [1000, 2000, 100, 0, 3000, 500]);
        assert_eq!(world.creatures[id.0].health.expect("health").current, 50);
        assert_eq!(world.keeper(OWNER).expect("keeper").mana(), mana_before);

        // До первой секунды — по-прежнему ничего.
        for step in 1..=3 {
            tick_at_target(&mut world, &kwd, id, 0.25 * step as f64, 0.25, &mut rng);
        }
        assert_eq!(world.keeper(OWNER).expect("keeper").mana(), mana_before);

        // Ровно 1 секунда работы: один шаг.
        tick_at_target(&mut world, &kwd, id, 1.0, 0.25, &mut rng);
        assert_eq!(
            world.creatures[id.0].mood.expect("mood").counters,
            [1000 + ANGER_PER_SECOND, 2000 + ANGER_PER_SECOND, 0, 0, 3000 + ANGER_PER_SECOND, 500 + ANGER_PER_SECOND]
        );
        assert_eq!(
            world.creatures[id.0].health.expect("health").current,
            50 + HEALTH_PER_SECOND
        );
        assert_eq!(
            world.keeper(OWNER).expect("keeper").mana() - mana_before,
            mana_gen
        );

        // Ещё две секунды по 0.25: всего ровно три шага.
        for step in 5..=12 {
            tick_at_target(&mut world, &kwd, id, 0.25 * step as f64, 0.25, &mut rng);
        }
        assert_eq!(
            world.keeper(OWNER).expect("keeper").mana() - mana_before,
            3 * mana_gen
        );
        assert_eq!(
            world.creatures[id.0].mood.expect("mood").get(REASON_GENERAL),
            1000 + 3 * ANGER_PER_SECOND
        );
        // Лечение упирается в максимум на втором шаге.
        assert_eq!(world.creatures[id.0].health.expect("health").current, 100);
        assert!(world.creatures[id.0].pray_work.is_some(), "pray never self-terminates");
    }

    #[test]
    fn prayer_heal_is_capped_at_maximum() {
        let (kwd, mut world) = fixture(true);
        let id = pray_id();
        let mut rng = JavaRandom::new(3);
        assign_prayer(&mut world, &kwd, id, &mut rng);
        world.creatures[id.0].health.as_mut().expect("health").current = 90;

        tick_at_target(&mut world, &kwd, id, 0.0, 0.25, &mut rng);
        for step in 1..=4 {
            tick_at_target(&mut world, &kwd, id, 0.25 * step as f64, 0.25, &mut rng);
        }
        assert_eq!(world.creatures[id.0].health.expect("health").current, 100);
    }

    #[test]
    fn hungry_creature_stops_praying_to_eat() {
        let (kwd, mut world) = fixture(true);
        let id = pray_id();
        let mut rng = JavaRandom::new(3);
        assign_prayer(&mut world, &kwd, id, &mut rng);
        tick_at_target(&mut world, &kwd, id, 0.0, 0.25, &mut rng);
        assert!(world.creatures[id.0].pray_work.expect("work").started);

        // Еда на земле и голодное существо: молитва прерывается.
        world.push_object(super::super::WorldObject {
            object_id: FOOD_OBJECT,
            owner_id: OWNER,
            position: [9.0, super::super::FLOOR_HEIGHT, 6.0],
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
        world.creatures[id.0]
            .hunger
            .as_mut()
            .expect("hunger")
            .amount_needed = 1;

        world.tick_researcher(&kwd, id, 1.0, 0.25, &mut rng);

        assert!(world.creatures[id.0].pray_work.is_none(), "pray interrupted");
        assert!(world.creatures[id.0].eat_work.is_some(), "switched to eat");
    }
}
