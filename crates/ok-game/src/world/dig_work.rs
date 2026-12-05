//! `TaskManager` и `DigTileTask`: задачи по меткам, подход и удары рабочего.

use std::collections::BTreeMap;

use ok_assets::kwd::art::{art_resource_flag, ArtResourceData};
use ok_assets::kwd::creatures::{animation_type, Creature};
use ok_assets::kwd::terrain::terrain_flag;
use ok_assets::kwd::variables::MiscType;
use ok_assets::kwd::KwdFile;

use super::{tile_work, CreatureCondition, World, WorldCreatureId};
use crate::keeper::KEEPER1_ID;
use crate::movement::{distance_squared, position_tile, PlanePoint};
use crate::navigation::{offset, JavaRandom, NavigationAgent, PathFinder, Point, CARDINAL};

const SPOTS_PER_SIDE: usize = 3;
const DIG_PRIORITY: u32 = 10;
const IDLE_RECHECK_SECONDS: f32 = 5.0;

#[derive(Debug, Clone, Copy)]
pub struct DigWork {
    pub tile: Point,
    pub side: Point,
    /// `None` до первого исполнения, `Some(0)` в такт первого удара.
    pub elapsed: Option<f32>,
    serial: u64,
    swing_end: f32,
}

/// Заглушка для сценариев сверки, где важен только факт назначенной работы.
#[cfg(test)]
pub(super) fn test_work(tile: Point) -> DigWork {
    DigWork {
        tile,
        side: tile,
        elapsed: None,
        serial: 0,
        swing_end: 0.0,
    }
}

/// Откуда рабочий встал в `addToUnemployedWorkerQueue`: от этого зависит,
/// бродит ли он, когда работы не нашлось.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum WorkRequest {
    /// `IDLE.enter`: без работы бродит всегда.
    Enter,
    /// `IDLE.update`: бродит, только если стоит (`isStopped`).
    Update,
}

#[derive(Default)]
pub(super) struct DigTasks {
    queue: BTreeMap<(u8, Point), u64>,
    next_serial: u64,
}

fn neighbors(point: Point) -> impl Iterator<Item = Point> {
    CARDINAL.into_iter().filter_map(move |(x, y)| offset(point, x, y))
}

pub(super) fn around(point: Point) -> impl Iterator<Item = Point> {
    std::iter::once(point).chain(neighbors(point))
}

fn center((x, z): Point) -> PlanePoint {
    [f32::from(x), f32::from(z)]
}

fn distance(a: Point, b: Point) -> u32 {
    u32::from(a.0.abs_diff(b.0)) + u32::from(a.1.abs_diff(b.1))
}

fn swing_end(creature: Option<&Creature>, time: f32, first: bool, last: bool) -> f32 {
    // Для логики берётся MELEE_ATTACK; в CreatureViewSystem показывается DIG.
    let Some(animation) = creature.and_then(|def| def.animation(animation_type::MELEE_ATTACK)) else {
        return time + 1.0;
    };
    let ArtResourceData::AnimatingMesh { frames, fps, .. } = animation.data else {
        return time + 1.0;
    };
    if fps == 0 {
        return time + 1.0;
    }
    let fps = fps as f32;
    let round = frames as f32 / fps;
    let companion_time = |flag, frames: Option<u8>| {
        if animation.flags & flag != 0 {
            f32::from(frames.unwrap_or(0)) / fps
        } else {
            0.0
        }
    };
    let start = companion_time(art_resource_flag::HAS_START_ANIMATION, animation.start_af);
    if !last {
        return if first { time + start + round } else { time.next_up() };
    }
    let end = companion_time(art_resource_flag::HAS_END_ANIMATION, animation.end_af);
    let played = if first { -start } else { (time - start) % round };
    time + round - played + end
}

impl World {
    pub(crate) fn sync_dig_tasks(&mut self, kwd: &KwdFile, updated: &[Point]) {
        if updated.is_empty() {
            return;
        }
        let mut tasks = std::mem::take(&mut self.dig_tasks);
        tasks.queue.retain(|&(player, point), _| self.is_tile_to_dig(kwd, point, player));
        // `onTilesChange` обходит изменённый тайл и затем N/E/S/W. Все метки
        // прямоугольника уже записаны; повторный просмотр не меняет дату задачи.
        for point in updated.iter().copied().flat_map(around) {
            let Some(tile) = self.tile(point.0, point.1).filter(|t| t.selected_by != 0) else {
                continue;
            };
            for owner in KEEPER1_ID as u8..16 {
                if tile.is_selected(owner)
                    && self.players.contains(&owner)
                    && tile_work::can_damage_tile(self.terrain(kwd, tile), tile.owner_id, owner)
                {
                    tasks.queue.entry((owner, point)).or_insert_with(|| {
                        let serial = tasks.next_serial;
                        tasks.next_serial += 1;
                        serial
                    });
                }
            }
        }
        self.dig_tasks = tasks;
    }

    fn is_tile_to_dig(&self, kwd: &KwdFile, point: Point, owner: u8) -> bool {
        self.tile(point.0, point.1).is_some_and(|tile| {
            tile.is_selected(owner)
                && tile_work::can_damage_tile(self.terrain(kwd, tile), tile.owner_id, owner)
        })
    }

    fn open_dig_sides<'a>(&'a self, kwd: &'a KwdFile, tile: Point) -> impl Iterator<Item = Point> + 'a {
        neighbors(tile).filter(|&(x, y)| {
            self.tile(x, y)
                .and_then(|tile| self.terrain(kwd, tile))
                .is_some_and(|terrain| !terrain.has_flag(terrain_flag::SOLID))
        })
    }

    fn full_dig_side(&self, point: Point) -> bool {
        let max_pile = self.level_variable(MiscType::MaxGoldPileOutsideTreasury.value());
        self.loose_gold_at(point) > SPOTS_PER_SIDE as i32 * max_pile
    }

    /// `AbstractTask.getAccessibleTargetNextToLocation`: при равном
    /// расстоянии важен порядок первого обнаружения подходов.
    fn dig_target(&self, kwd: &KwdFile, id: WorldCreatureId, start: Point, tile: Point) -> Option<Point> {
        let agent = self.creature_agent(kwd, &self.creatures[id.0]);
        let on_map = |point: &Point| self.tile(point.0, point.1).is_some();
        let mut accessible = Vec::with_capacity(4);
        for to in around(tile).filter(on_map) {
            for side in neighbors(tile).filter(on_map) {
                if !accessible.contains(&side)
                    && !self.full_dig_side(side)
                    && agent.cost(self, kwd, side, to).is_some()
                {
                    accessible.push(side);
                }
            }
        }
        accessible.sort_by_key(|&side| distance(start, side));
        let pathfinder = PathFinder::new(self, kwd, agent);
        // AbstractTask.isReachable требует хотя бы один доступный переход
        // к позиции (включая проверку позиции относительно неё самой).
        let agent = self.creature_agent(kwd, &self.creatures[id.0]);
        accessible.into_iter().find(|&side| {
            around(side).filter(on_map).any(|from| agent.cost(self, kwd, from, side).is_some())
                && pathfinder.is_reachable(start, side)
        })
    }

    /// Возвращает запрос на работу, который будет обработан после всех существ.
    pub(super) fn tick_digger(
        &mut self,
        kwd: &KwdFile,
        id: WorldCreatureId,
        time: f64,
        tpf: f32,
        rng: &mut JavaRandom,
    ) -> Option<WorkRequest> {
        let creature = &mut self.creatures[id.0];
        if creature.owner_id < KEEPER1_ID as u8 {
            return None;
        }
        if creature.condition != CreatureCondition::Mobile {
            if creature.dig_work.take().is_some() {
                creature.stop_navigation();
            }
            return None;
        }
        let Some(feet) = position_tile(creature.pose.position) else { return None };
        let stopped = creature.navigation().is_none();
        let first = creature.worker_motionless.is_none();
        let idle = if stopped { creature.worker_motionless.unwrap_or(0.0) + tpf } else { 0.0 };
        creature.worker_motionless = Some(idle);
        let owner = creature.owner_id;
        self.pick_up_loose_gold(kwd, id, feet);

        // `WORK.update` и `IDLE.update` начинаются с `shouldFleeOrAttack`
        if self.check_surroundings(kwd, id) {
            self.creatures[id.0].dig_work = None;
            return Some(WorkRequest::Enter);
        }

        let creature = &mut self.creatures[id.0];
        let Some(mut work) = creature.dig_work else {
            // `IDLE.enter` сразу запрашивает работу, `IDLE.update` — через 5 с без движения.
            if std::mem::take(&mut creature.worker_lost_task) || first {
                return Some(WorkRequest::Enter);
            }
            if idle >= IDLE_RECHECK_SECONDS {
                creature.worker_motionless = Some(0.0);
                return Some(WorkRequest::Update);
            }
            return None;
        };

        // `WORK` может пережить снятие метки и смену террейна до конца удара.
        let still_tagged = self.is_tile_to_dig(kwd, work.tile, owner);
        if !(still_tagged || work.swing_end > 0.0)
            || !self.open_dig_sides(kwd, work.tile).any(|side| !self.full_dig_side(side))
        {
            self.creatures[id.0].dig_work = None;
            return Some(WorkRequest::Enter);
        }

        work.elapsed = work.elapsed.map(|elapsed| elapsed + tpf);
        if self.creatures[id.0].stopped_or_at_walk_end() {
            if let Some(side) = self.dig_target(kwd, id, feet, work.tile) {
                work.side = side;
                let creature = &self.creatures[id.0];
                if distance_squared(creature.pose.position, center(side)) < 0.5 {
                    let elapsed = *work.elapsed.get_or_insert(0.0);
                    if elapsed >= work.swing_end {
                        if !still_tagged {
                            work.swing_end = 0.0;
                        } else if self.full_dig_side(feet) {
                            let creature = &mut self.creatures[id.0];
                            creature.dig_work = None;
                            creature.worker_lost_task = true;
                            return None;
                        } else {
                            let def_id = creature.creature_id;
                            let gold = self.damage_tile_with_worker(kwd, work.tile, owner, Some(id));
                            self.give_mined_gold(kwd, id, gold, rng);
                            work.swing_end = swing_end(
                                kwd.creatures.as_ref().and_then(|defs| defs.get(&def_id)),
                                elapsed,
                                work.swing_end == 0.0,
                                !self.is_tile_to_dig(kwd, work.tile, owner),
                            );
                        }
                    }
                } else if stopped {
                    self.navigate_creature_to_work(kwd, id, center(side), None, Some(work.tile), time);
                }
            }
        }
        self.creatures[id.0].dig_work = Some(work);
        None
    }

    /// `processUnemployedWorkerQueue`. Без работы рабочий получает `false` и
    /// бродит. Хеш контроллера — `2697 + 32 * id`, все рабочие попадают в одну
    /// корзину `HashMap`, поэтому обход идёт по игрокам, затем в порядке такта.
    pub(super) fn assign_diggers(
        &mut self,
        kwd: &KwdFile,
        mut waiting: Vec<(WorldCreatureId, WorkRequest)>,
        time: f64,
        rng: &mut JavaRandom,
    ) {
        waiting.sort_by_key(|&(id, _)| self.creatures[id.0].owner_id);
        self.assign_dig_tasks(kwd, waiting.iter().map(|&(id, _)| id).collect(), time);
        for (id, request) in waiting {
            let creature = &self.creatures[id.0];
            if creature.dig_work.is_none()
                && (request == WorkRequest::Enter || creature.navigation().is_none())
            {
                self.wander(kwd, id, time, rng);
            }
        }
    }

    fn assign_dig_tasks(&mut self, kwd: &KwdFile, waiting: Vec<WorldCreatureId>, time: f64) {
        if waiting.is_empty() || self.dig_tasks.queue.is_empty() {
            return;
        }
        let mut candidates = Vec::new();
        for id in waiting {
            let creature = &self.creatures[id.0];
            let Some(start) = position_tile(creature.pose.position) else { continue };
            let pathfinder = PathFinder::new(self, kwd, self.creature_agent(kwd, creature));
            for (&(owner, tile), &serial) in &self.dig_tasks.queue {
                if owner == creature.owner_id && around(tile).any(|p| pathfinder.is_reachable(start, p)) {
                    candidates.push((distance(start, tile) + DIG_PRIORITY, serial, id, start, tile));
                }
            }
        }
        // Все заявки — одного приоритета профессии; число занятых мест влияет
        // на доступность, но не на порядок компаратора. При полном равенстве
        // Java обходит HashMap контроллеров, здесь сохраняем порядок существ.
        candidates.sort_by_key(|&(score, serial, id, ..)| (score, serial, id.0));
        let mut counts = BTreeMap::<_, usize>::new();
        for work in self.creatures.iter().filter_map(|creature| creature.dig_work) {
            *counts.entry(work.serial).or_default() += 1;
        }
        for (_, serial, id, start, tile) in candidates {
            let creature = &self.creatures[id.0];
            let count = counts.entry(serial).or_default();
            if creature.dig_work.is_some()
                || *count >= SPOTS_PER_SIDE * self.open_dig_sides(kwd, tile).count()
                || !self.is_tile_to_dig(kwd, tile, creature.owner_id)
            {
                continue;
            }
            if let Some(side) = self.dig_target(kwd, id, start, tile) {
                self.creatures[id.0].dig_work = Some(DigWork {
                    tile, side, elapsed: None, serial, swing_end: 0.0,
                });
                *count += 1;
                self.navigate_creature_to_work(kwd, id, center(side), None, Some(tile), time);
            }
        }
    }
}
