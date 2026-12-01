//! `TaskManager`, `Research` и ветка WORK контроллера существа
//! (OpenKeeper, GPL-3.0-or-later). Пока подключена только профессия исследователя.

use std::collections::BTreeMap;

use ok_assets::kwd::art::ArtResourceData;
use ok_assets::kwd::creatures::{animation_type, job_type, Creature};
use ok_assets::kwd::KwdFile;

use super::{get_tile_random, CreatureCondition, World, WorldCreatureId};
use crate::keeper::KEEPER1_ID;
use crate::movement::{position_tile, PlanePoint};
use crate::navigation::{offset, room_accessible, JavaRandom, PathFinder, Point};

const JOB_PICK_INTERVAL: f64 = 5.0;
const IDLE_RECHECK_INTERVAL: f32 = 5.0;

#[derive(Debug, Clone, Copy)]
pub struct ResearchWork {
    pub room_index: u32,
    /// Тайл мебели, от которого выбирается ближайшее место для созданной книги.
    pub furniture_tile: Point,
    pub destination: Point,
    pub position: PlanePoint,
    pub face: Point,
    /// `None` в пути, `Some(0)` в первый такт исполнения.
    pub elapsed: Option<f32>,
    rounds: u32,
}

fn center(tile: Point) -> PlanePoint {
    [f32::from(tile.0), f32::from(tile.1)]
}

fn distance(a: Point, b: Point) -> u32 {
    u32::from(a.0.abs_diff(b.0)) + u32::from(a.1.abs_diff(b.1))
}

fn research_round_seconds(creature: &Creature) -> f64 {
    match creature
        .animation(animation_type::RESEARCHING)
        .map(|a| &a.data)
    {
        Some(ArtResourceData::AnimatingMesh { frames, fps, .. }) => {
            f64::from(*frames) / f64::from(*fps)
        }
        _ => 0.0,
    }
}

impl World {
    pub fn logic_ticks_per_second(&self) -> u16 {
        self.ticks_per_sec.max(1)
    }

    pub(crate) fn tick_level_logic(&mut self, kwd: &KwdFile, time: f64, tpf: f32, rng: &mut JavaRandom) {
        self.begin_navigation_tick();
        self.begin_gold_lookup_tick();
        self.tick_stored_books();
        let mut unemployed = Vec::new();
        for index in 0..self.creatures.len() {
            let id = WorldCreatureId(index);
            if self.creatures[index].worker {
                if self.tick_digger(kwd, id, time, tpf, rng) {
                    unemployed.push(id);
                }
            } else {
                self.tick_researcher(kwd, id, time, tpf, rng);
            }
        }
        self.assign_diggers(kwd, unemployed, time);
    }

    /// Подмножество GameLoopManager: книги, затем задания существ с отдельным
    /// тактом руления. Книга, созданная в этом такте, учитывается в следующем.
    /// Голод, усталость, оплата и конкурирующие профессии сюда пока не входят.
    pub fn tick_research_logic(
        &mut self,
        kwd: &KwdFile,
        time: f64,
        tpf: f32,
        rng: &mut JavaRandom,
    ) {
        self.begin_navigation_tick();
        self.tick_stored_books();
        for index in 0..self.creatures.len() {
            self.tick_researcher(kwd, WorldCreatureId(index), time, tpf, rng);
        }
    }

    fn tick_researcher(
        &mut self,
        kwd: &KwdFile,
        id: WorldCreatureId,
        time: f64,
        tpf: f32,
        rng: &mut JavaRandom,
    ) {
        let creature = &self.creatures[id.0];
        if creature.condition != CreatureCondition::Mobile {
            if creature.research_work.is_some() {
                self.end_research_work(id);
            }
            return;
        }
        let Some(def) = kwd
            .creatures
            .as_ref()
            .and_then(|defs| defs.get(&creature.creature_id))
        else {
            return;
        };

        if creature.research_work.is_none() {
            if creature.worker
                || i16::from(creature.owner_id) < KEEPER1_ID
                || creature.navigation().is_some()
                || !def
                    .happy_jobs
                    .iter()
                    .any(|job| job.job_type == job_type::RESEARCH)
            {
                return;
            }
            let first_tick = creature.idle_recheck.is_none();
            let idle = creature.idle_recheck.unwrap_or(IDLE_RECHECK_INTERVAL) + tpf;
            let recheck = idle >= IDLE_RECHECK_INTERVAL;
            self.creatures[id.0].idle_recheck = Some(if recheck { 0.0 } else { idle });
            if !recheck || !self.try_pick_research(kwd, id, def, time, rng) || !first_tick {
                return;
            }
            // На первом тике CreatureController входит в IDLE до обновления
            // автомата. Уже стоящий у мебели исследователь может работать сразу.
        }

        let creature = &self.creatures[id.0];
        let mut task = creature.research_work.expect("assigned research work");
        let owner = creature.owner_id;
        if !self.valid_research_room(task.room_index, owner)
            || self
                .tile(task.furniture_tile.0, task.furniture_tile.1)
                .and_then(|t| t.room_id)
                != Some(task.room_index)
        {
            self.end_research_work(id);
            self.try_pick_research(kwd, id, def, time, rng);
            return;
        }

        let elapsed = task.elapsed.map(|elapsed| elapsed + tpf);
        task.elapsed = elapsed;
        let at_target = creature.is_at_work_target(center(task.destination), task.position);
        let stopped = creature.navigation().is_none();
        let points = creature.research_per_tick;
        if at_target {
            let duration = elapsed.unwrap_or(0.0);
            let round_time = research_round_seconds(def);
            if round_time > 0.0 && f64::from(duration) >= f64::from(task.rounds) * round_time {
                if let Some(tile) = self.free_research_spot(kwd, id, task.room_index) {
                    let rounds = 7 + rng.next_int(7);
                    self.creatures[id.0].research_work =
                        Some(self.make_research_work(kwd, def, task.room_index, tile, rounds, rng));
                    // assignFreeRoomTask подменяет назначение, но не ставит
                    // Navigation до следующего обновления WORK.
                    return;
                }
            }
            task.elapsed = Some(duration);
            self.creatures[id.0].research_work = Some(task);
            self.tick_library_research(task.furniture_tile, owner, points);
        } else {
            self.creatures[id.0].research_work = Some(task);
            if stopped {
                self.navigate_researcher(kwd, id, task, time);
            }
        }
    }

    fn end_research_work(&mut self, id: WorldCreatureId) {
        let creature = &mut self.creatures[id.0];
        creature.research_work = None;
        creature.idle_recheck = Some(0.0);
        creature.stop_navigation();
    }

    fn try_pick_research(
        &mut self,
        kwd: &KwdFile,
        id: WorldCreatureId,
        def: &Creature,
        time: f64,
        rng: &mut JavaRandom,
    ) -> bool {
        let creature = &self.creatures[id.0];
        if creature
            .research_job_picked_at
            .is_some_and(|last| time - last < JOB_PICK_INTERVAL)
        {
            return false;
        }
        // findWork сперва вызывает isTaskAvailable (создаёт пробный Research),
        // затем assignTask (новый выбор места и новый бросок числа раундов).
        let Some((room, _)) = self.closest_research_spot(kwd, id, rng) else {
            return false;
        };
        rng.next_int(7);
        if !self.valid_research_room(room, creature.owner_id) {
            return false;
        }
        let Some((room, tile)) = self.closest_research_spot(kwd, id, rng) else {
            return false;
        };
        let rounds = 7 + rng.next_int(7);
        let task = self.make_research_work(kwd, def, room, tile, rounds, rng);
        self.creatures[id.0].research_work = Some(task);
        self.creatures[id.0].research_job_picked_at = Some(time);
        self.navigate_researcher(kwd, id, task, time);
        true
    }

    fn navigate_researcher(
        &mut self,
        kwd: &KwdFile,
        id: WorldCreatureId,
        task: ResearchWork,
        time: f64,
    ) {
        self.navigate_creature_to_work(
            kwd,
            id,
            center(task.destination),
            Some(task.position),
            Some(task.face),
            time,
        );
    }

    fn valid_research_room(&self, room: u32, owner: u8) -> bool {
        let room_state = &self.rooms[room as usize];
        room_state.owner_id == owner
            && !room_state.destroyed
            && self
                .libraries
                .get(&room)
                .is_some_and(|lib| lib.used_capacity() < lib.max_capacity())
            && self
                .keeper(owner)
                .and_then(|keeper| keeper.current_research())
                .is_some()
    }

    fn reservations(&self, room: u32) -> Vec<Point> {
        self.creatures
            .iter()
            .filter_map(|c| {
                c.research_work
                    .filter(|work| work.room_index == room)
                    .map(|work| work.furniture_tile)
            })
            .collect()
    }

    fn closest_research_spot(
        &self,
        kwd: &KwdFile,
        id: WorldCreatureId,
        rng: &mut JavaRandom,
    ) -> Option<(u32, Point)> {
        let creature = self.creature(id)?;
        let start = position_tile(creature.pose.position)?;
        let pathfinder = PathFinder::new(self, kwd, self.creature_agent(kwd, creature));

        // Как TreeMap в TaskManager: более поздняя комната на той же дистанции заменяет предыдущую.
        let mut rooms = BTreeMap::new();
        for (&index, lib) in &self.libraries {
            let room = &self.rooms[index as usize];
            if room.owner_id != creature.owner_id
                || room.destroyed
                || lib.researcher_capacity() == 0
            {
                continue;
            }
            if let Some(nearest) = room
                .coordinates
                .iter()
                .map(|&tile| distance(start, tile))
                .min()
            {
                rooms.insert(nearest, index);
            }
        }
        for index in rooms.into_values() {
            let lib = &self.libraries[&index];
            let reserved = self.reservations(index);
            let mut spots: Vec<_> = lib
                .research_furniture()
                .map(|(tile, _, _)| tile)
                .filter(|&tile| room_accessible(self, kwd, None, tile, index))
                .collect();
            let free: Vec<_> = spots
                .iter()
                .copied()
                .filter(|tile| !reserved.contains(tile))
                .collect();
            if !free.is_empty() || reserved.len() >= lib.researcher_capacity() {
                spots = free;
            }
            let chosen = match spots.as_slice() {
                [] => continue,
                [only] => *only,
                _ => spots[rng.next_int(spots.len() as u32) as usize],
            };
            // Java пробует одну случайную мебель на комнату, а не все точки.
            if pathfinder.is_reachable(start, chosen) {
                return Some((index, chosen));
            }
        }
        None
    }

    fn free_research_spot(&self, kwd: &KwdFile, id: WorldCreatureId, room: u32) -> Option<Point> {
        let creature = self.creature(id)?;
        let start = position_tile(creature.pose.position)?;
        let reserved = self.reservations(room);
        let target = self.libraries[&room]
            .research_furniture()
            .map(|(tile, _, _)| tile)
            .filter(|tile| {
                !reserved.contains(tile) && room_accessible(self, kwd, None, *tile, room)
            })
            .min_by_key(|&tile| distance(start, tile))?;
        PathFinder::new(self, kwd, self.creature_agent(kwd, creature))
            .is_reachable(start, target)
            .then_some(target)
    }

    fn make_research_work(
        &self,
        kwd: &KwdFile,
        def: &Creature,
        room_index: u32,
        tile: Point,
        rounds: u32,
        rng: &mut JavaRandom,
    ) -> ResearchWork {
        let origin = center(tile);
        let mut position = origin;
        let mut face = tile;
        if let Some((object, on_wall)) = self.libraries[&room_index]
            .research_furniture()
            .find_map(|(at, id, on_wall)| (at == tile).then_some((self.object(id)?, on_wall)))
        {
            let [x, _, z] = object.position;
            if on_wall {
                // Настенная мебель сдвинута к стене по ровно одной оси.
                let dx = if x == origin[0] {
                    0
                } else {
                    (x - origin[0]).signum() as i32
                };
                let dz = if z == origin[1] {
                    0
                } else {
                    (z - origin[1]).signum() as i32
                };
                position = [origin[0] + dx as f32 * 0.25, origin[1] + dz as f32 * 0.25];
                face = offset(tile, dx, dz).unwrap_or(tile);
            } else {
                use std::f32::consts::PI;
                let mut angle = f32::from(tile.1 & 1) * PI;
                if get_tile_random((i32::from(tile.0), i32::from(tile.1)), 3) == 2
                    && rng.next_int(2) == 1
                {
                    angle += PI;
                }
                let width = kwd
                    .objects
                    .as_ref()
                    .and_then(|objects| objects.get(&object.object_id))
                    .map_or(0.0, |object| object.width);
                let distance = (width + def.attributes.width) * 0.5;
                position = [x + angle.sin() * distance, z - angle.cos() * distance];
            }
        }
        ResearchWork {
            room_index,
            furniture_tile: tile,
            destination: position_tile(position).unwrap_or(tile),
            position,
            face,
            elapsed: None,
            rounds,
        }
    }
}
