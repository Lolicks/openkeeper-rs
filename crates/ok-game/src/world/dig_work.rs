//! `TaskManager` и `DigTileTask`: задачи по меткам, подход и удары рабочего.

use std::collections::BTreeMap;

use ok_assets::kwd::art::{art_resource_flag, ArtResourceData};
use ok_assets::kwd::creatures::{animation_type, Creature};
use ok_assets::kwd::terrain::terrain_flag;
use ok_assets::kwd::variables::MiscType;
use ok_assets::kwd::KwdFile;

use super::{tile_work, CreatureCondition, CreatureOrder, World, WorldCreatureId};
use crate::keeper::KEEPER1_ID;
use crate::movement::{distance_squared, position_tile, PlanePoint};
use crate::navigation::{
    offset, room_accessible, JavaRandom, NavigationAgent, PathFinder, Point, CARDINAL,
};

const SPOTS_PER_SIDE: usize = 3;
const IDLE_RECHECK_SECONDS: f32 = 5.0;

/// Порт `Task.getPriority`: `DigTileTask` переопределяет на 10, остальные
/// наследуют 100 из `AbstractTask`.
fn task_priority(kind: WorkKind) -> u32 {
    match kind {
        WorkKind::Dig => 10,
        // ClaimWallTileTask переопределяет приоритет.
        WorkKind::ClaimWall => 176,
        WorkKind::Claim | WorkKind::RepairWall | WorkKind::ClaimRoom => 100,
    }
}

/// `AbstractTask.isRemovable` для задачи в очереди: `!isValid(null)`.
fn task_is_valid(world: &World, kwd: &KwdFile, point: Point, owner: u8, kind: WorkKind) -> bool {
    match kind {
        WorkKind::Dig => world.is_tile_to_dig(kwd, point, owner),
        // С существом эти задачи дополнительно требуют снятой метки.
        WorkKind::ClaimWall => world.is_claimable_wall(kwd, point.0, point.1, owner),
        WorkKind::Claim => world.is_claimable_tile(kwd, point.0, point.1, owner),
        WorkKind::RepairWall => world.is_repairable_wall(kwd, point.0, point.1, owner),
        WorkKind::ClaimRoom => world.is_claimable_room(kwd, point.0, point.1, owner),
    }
}

#[derive(Debug, Clone, Copy)]
pub struct DigWork {
    pub tile: Point,
    pub side: Point,
    /// `None` до первого исполнения, `Some(0)` в такт первого удара.
    pub elapsed: Option<f32>,
    serial: u64,
    swing_end: f32,
    /// Какая задача очереди исполняется (`TaskType` в Java).
    kind: WorkKind,
}

/// Вид работы в очереди `TaskManager.taskQueues`: на одном тайле у игрока
/// не бывает двух задач (`AbstractTileTask.equals` — тайл и игрок).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum WorkKind {
    /// `DigTileTask` (`DIG_TILE`).
    Dig,
    /// `ClaimTileTask` (`CLAIM_TILE`).
    Claim,
    /// `ClaimWallTileTask` (`CLAIM_WALL`).
    ClaimWall,
    /// `RepairWallTileTask` (`REPAIR_WALL`).
    RepairWall,
    /// `ClaimRoomTask` (`CLAIM_ROOM`).
    ClaimRoom,
}

/// Порт `CarryGoldToTreasuryTask`: рабочему назначен тайл Сокровищницы, куда
/// он несёт своё золото. Задача одноразовая (`executed` в Java).
#[derive(Debug, Clone, Copy)]
pub(super) struct GoldWork {
    pub tile: Point,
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
        kind: WorkKind::Dig,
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
    queue: BTreeMap<(u8, Point), QueuedWork>,
    next_serial: u64,
}

/// Задача в очереди: вид работы и дата добавления (`Task.getTaskCreated`).
#[derive(Debug, Clone, Copy)]
struct QueuedWork {
    kind: WorkKind,
    serial: u64,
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

/// `AbstractTileTask.getLoopEnd`: когда заканчивается виток рабочей анимации,
/// играющей с начала работы.
fn loop_end(creature: Option<&Creature>, animation: u8, elapsed: f32) -> f32 {
    let Some(animation) = creature.and_then(|def| def.animation(animation)) else {
        return elapsed;
    };
    let ArtResourceData::AnimatingMesh { frames, fps, .. } = animation.data else {
        return elapsed;
    };
    if fps == 0 {
        return elapsed;
    }
    let round = frames as f32 / fps as f32;
    (elapsed / round).ceil() * round
}

/// `AbstractTileTask.isBlowDue`: первый удар в такт начала работы, затем
/// каждый такт после конца витка анимации. Возвращает новый `swing_end`.
fn blow_end(creature: Option<&Creature>, animation: u8, elapsed: f32, swing_end: f32) -> f32 {
    if swing_end == 0.0 {
        elapsed + loop_end(creature, animation, elapsed)
    } else {
        swing_end
    }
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
    /// Тайл Сокровищницы, к которому рабочий несёт золото, если задача выдана.
    pub fn gold_work_target(&self, id: WorldCreatureId) -> Option<Point> {
        self.gold_work.get(&id).map(|work| work.tile)
    }

    /// `isTooMuchGold`: `getGold() >= getFullGold() && isWorker()`, где
    /// `getFullGold() = getMaxGold() - WORKER_FULL_GOLD_MARGIN`
    /// (Java CreatureController.java:820-832). Нулевое золото не считается.
    fn too_much_gold(&self, id: WorldCreatureId) -> bool {
        let creature = &self.creatures[id.0];
        if !creature.worker || i16::from(creature.owner_id) < KEEPER1_ID || creature.gold <= 0 {
            return false;
        }
        let margin = self
            .level_variables
            .get(&MiscType::WorkerFullGoldMargin.value())
            .copied()
            .unwrap_or(0);
        creature.gold >= creature.max_gold - margin
    }

    /// `TaskManager.assignGoldToTreasuryTask` + `assignClosestRoomTask`:
    /// ближайшая не разрушенная Сокровищница владельца, в которой есть место.
    /// Если у игрока нет свободной вместимости (`PlayerGoldControl
    /// .isFullCapacity`), задача не выдаётся — Java просит построить
    /// Сокровищницу (`ROOM_WANTED`).
    fn assign_gold_to_treasury(&mut self, kwd: &KwdFile, id: WorldCreatureId) -> bool {
        let creature = &self.creatures[id.0];
        let owner = creature.owner_id;
        if self
            .keeper(owner)
            .is_none_or(|keeper| keeper.gold() >= self.gold_max(owner))
        {
            return false;
        }
        let Some(start) = position_tile(creature.pose.position) else {
            return false;
        };

        let mut best: Option<(u32, Point)> = None;
        for (room_index, treasury) in self.treasuries.iter() {
            let room = &self.rooms[room_index as usize];
            if room.owner_id != owner || room.destroyed {
                continue;
            }
            if treasury.used_capacity() >= treasury.max_capacity() {
                continue;
            }
            for &tile in &room.coordinates {
                if !room_accessible(self, kwd, None, tile, room_index) {
                    continue;
                }
                let distance = distance(start, tile);
                if best.is_none_or(|(best_distance, _)| distance < best_distance) {
                    best = Some((distance, tile));
                }
            }
        }

        let Some((_, tile)) = best else { return false };
        self.gold_work.insert(id, GoldWork { tile });
        true
    }

    pub(crate) fn sync_dig_tasks(&mut self, kwd: &KwdFile, updated: &[Point]) {
        if updated.is_empty() {
            return;
        }
        let mut tasks = std::mem::take(&mut self.dig_tasks);
        tasks.queue.retain(|&(player, point), work| {
            if !task_is_valid(self, kwd, point, player, work.kind) {
                return false;
            }
            // После снятия отметки тайл может дать другую работу
            // (`createTerrainTask` в том же обходе).
            if let Some(replacement) = self.terrain_task(kwd, point, player) {
                work.kind = replacement;
            }
            true
        });
        // `onTilesChange` обходит изменённый тайл и затем N/E/S/W. Все метки
        // прямоугольника уже записаны; повторный просмотр не меняет дату задачи.
        for point in updated.iter().copied().flat_map(around) {
            for owner in KEEPER1_ID as u8..16 {
                if !self.players.contains(&owner) {
                    continue;
                }
                let Some(kind) = self.terrain_task(kwd, point, owner) else {
                    continue;
                };
                tasks.queue.entry((owner, point)).or_insert_with(|| {
                    let serial = tasks.next_serial;
                    tasks.next_serial += 1;
                    QueuedWork { kind, serial }
                });
            }
        }
        self.dig_tasks = tasks;
    }

    /// Порт `TaskManager.createTerrainTask`: какую работу даёт тайл игроку.
    /// Порядок проверок важен: копание, стена, захват, ремонт, комната.
    fn terrain_task(&self, kwd: &KwdFile, point: Point, player_id: u8) -> Option<WorkKind> {
        let tile = self.tile(point.0, point.1)?;
        let terrain = self.terrain(kwd, tile)?;
        if self.is_selected(point.0, point.1, player_id) {
            return Some(WorkKind::Dig);
        }
        if self.is_claimable_wall(kwd, point.0, point.1, player_id) {
            // Ничейная укреплённая стена становится работой только ниже
            // половины здоровья (DKII.EXE 0x453E90).
            if !terrain.has_flag(terrain_flag::OWNABLE)
                || i32::from(tile.health) < i32::from(tile.max_health) / 2
            {
                return Some(WorkKind::ClaimWall);
            }
            return None;
        }
        if self.is_claimable_tile(kwd, point.0, point.1, player_id) {
            return Some(WorkKind::Claim);
        }
        if self.is_repairable_wall(kwd, point.0, point.1, player_id) {
            return Some(WorkKind::RepairWall);
        }
        if self.is_claimable_room(kwd, point.0, point.1, player_id) {
            return Some(WorkKind::ClaimRoom);
        }
        None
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
        // `AbstractTask.isReachable(creature, target)`: у цели должен быть
        // доступный сосед, иначе задача недостижима (цель может быть
        // непроходимой, например, ничейный пол вне владения).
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
            self.gold_work.remove(&id);
            return None;
        }
        // `startPossession` снимает `CreatureAi`: вселённый рабочий не
        // тикает, как и вселённое обычное существо.
        if creature.possessed_movement.is_some() {
            return None;
        }
        // `FreezeSystem`: замороженный рабочий стоит в `STUNNED`.
        if creature.frozen.is_some() {
            return None;
        }
        // `CHICKEN`: рабочий клюёт землю до конца срока заклинания.
        if creature.ai_state == Some(super::AiState::Chicken) {
            match creature.chicken_end {
                Some(end) if time >= end => {
                    creature.chicken_end = None;
                    creature.ai_state = Some(super::AiState::Idle);
                    creature.state_started_at = time;
                }
                _ => return None,
            }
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
            self.gold_work.remove(&id);
            return Some(WorkRequest::Enter);
        }

        // `CarryGoldToTreasuryTask`: рабочий идёт к выданной Сокровищнице и
        // сдаёт золото при прибытии (`executeTask`). Задача одноразовая.
        if let Some(work) = self.gold_work.get(&id).copied() {
            let at_target = self.creatures[id.0].stopped_or_at_walk_end()
                && distance_squared(self.creatures[id.0].pose.position, center(work.tile)) < 0.5;
            if at_target {
                let gold = self.creatures[id.0].gold;
                let owner = self.creatures[id.0].owner_id;
                // `creature.substractGold(gold - addGold(playerId, location, gold))`
                let left = self.add_gold(kwd, owner, Some(work.tile), gold);
                self.creatures[id.0].gold -= gold - left;
                self.gold_work.remove(&id);
                // WORK.executeTask, затем задача становится невалидной: в
                // следующем такте `IDLE` вновь ищет работу.
                return Some(WorkRequest::Enter);
            }
            if self.creatures[id.0].stopped_or_at_walk_end() {
                let order = self.navigate_creature_to_work(
                    kwd,
                    id,
                    center(work.tile),
                    None,
                    Some(work.tile),
                    time,
                );
                if order == CreatureOrder::Unreachable {
                    self.gold_work.remove(&id);
                    return Some(WorkRequest::Enter);
                }
            }
            return None;
        }

        // `IDLE.enter`/`IDLE.update` и `WORK.update` после исполнения задачи:
        // полный рабочий сдаёт золото, прежде чем брать новую работу
        // (CreatureState.java:136-141). Назначение задачи снимает текущую.
        if self.too_much_gold(id) && self.assign_gold_to_treasury(kwd, id) {
            self.creatures[id.0].dig_work = None;
            if let Some(work) = self.gold_work.get(&id).copied() {
                if self.creatures[id.0].stopped_or_at_walk_end() {
                    // `dropGoldToTreasury` -> `navigateToAssignedTask`.
                    let _ = self.navigate_creature_to_work(
                        kwd,
                        id,
                        center(work.tile),
                        None,
                        Some(work.tile),
                        time,
                    );
                }
            }
            return None;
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

        // `WORK.update`: `!isAssignedTaskValid() && !(isTooMuchGold() && dropGoldToTreasury())`
        // уводит в `IDLE` (задача снимается в `WORK.exit`). Валидность —
        // по задачам Java: копание `(isTileToDig || swingEnd > 0) &&
        // hasWorkSpot` (полная сторона снимает задачу сразу, даже посреди
        // удара); захват земли — `isClaimableTile || stored < 0` (конец
        // анимации сыгран); стены — `isClaimableWall/Repairable &&
        // !selected`; комната — `isClaimableRoom`.
        let has_spot = self.open_dig_sides(kwd, work.tile).any(|side| !self.full_dig_side(side));
        let tile_to_dig = self.is_tile_to_dig(kwd, work.tile, owner);
        let valid = match work.kind {
            WorkKind::Dig => (tile_to_dig || work.swing_end > 0.0) && has_spot,
            WorkKind::Claim => {
                task_is_valid(self, kwd, work.tile, owner, work.kind) || work.swing_end < 0.0
            }
            WorkKind::ClaimWall | WorkKind::RepairWall => {
                task_is_valid(self, kwd, work.tile, owner, work.kind)
                    && !self.is_selected(work.tile.0, work.tile.1, owner)
            }
            WorkKind::ClaimRoom => task_is_valid(self, kwd, work.tile, owner, work.kind),
        };
        if !valid && !(self.too_much_gold(id) && self.assign_gold_to_treasury(kwd, id)) {
            self.creatures[id.0].dig_work = None;
            return Some(WorkRequest::Enter);
        }
        let execute_allowed = valid;

        // `TaskComponent.taskDuration`: время копится только после первого
        // исполнения (`taskStarted` ставится в `executeAssignedTask`), до
        // этого `elapsed` остаётся `None` и вставляется нулём в момент
        // первого удара — как в откаченном сверённом варианте.
        work.elapsed = work.elapsed.map(|elapsed| elapsed + tpf);
        // `isAtAssignedTaskTarget`: остановился или у конца пути — и
        // только затем проверяется близость к точке работы (< 0.5 ниже).
        if self.creatures[id.0].stopped_or_at_walk_end() {
            if let Some(side) = self.dig_target(kwd, id, feet, work.tile) {
                work.side = side;
                let creature = &self.creatures[id.0];
                if distance_squared(creature.pose.position, center(side)) < 0.5 {
                    let elapsed = *work.elapsed.get_or_insert(0.0);
                    if execute_allowed && elapsed >= work.swing_end {
                        let def_id = creature.creature_id;
                        let def = kwd.creatures.as_ref().and_then(|defs| defs.get(&def_id));
                        match work.kind {
                            WorkKind::Dig => {
                                if !tile_to_dig {
                                    work.swing_end = 0.0;
                                } else if self.full_dig_side(feet) {
                                    let creature = &mut self.creatures[id.0];
                                    creature.dig_work = None;
                                    creature.worker_lost_task = true;
                                    return None;
                                } else {
                                    let gold = self.damage_tile_with_worker(kwd, work.tile, owner, Some(id));
                                    self.give_mined_gold(kwd, id, gold, rng);
                                    work.swing_end = swing_end(
                                        def,
                                        elapsed,
                                        work.swing_end == 0.0,
                                        !self.is_tile_to_dig(kwd, work.tile, owner),
                                    );
                                }
                            }
                            // `ClaimTileTask`: ничейный «пол» захватывается
                            // каждый такт начиная со второго, комната и стены
                            // — ударами (EATING или SLEEPING).
                            WorkKind::Claim => {
                                if self.is_ground_tile(kwd, work.tile) {
                                    if elapsed > 0.0 {
                                        let tile = work.tile;
                                        self.apply_claim_tile_with_worker(kwd, tile.0, tile.1, owner, Some(id));
                                    }
                                } else if elapsed >= work.swing_end {
                                    let tile = work.tile;
                                    self.apply_claim_tile_with_worker(kwd, tile.0, tile.1, owner, Some(id));
                                    work.swing_end = blow_end(def, animation_type::EATING, elapsed, work.swing_end);
                                }
                            }
                            WorkKind::ClaimWall | WorkKind::RepairWall => {
                                if elapsed >= work.swing_end {
                                    let tile = work.tile;
                                    self.apply_claim_tile_with_worker(kwd, tile.0, tile.1, owner, Some(id));
                                    work.swing_end = blow_end(def, animation_type::SLEEPING, elapsed, work.swing_end);
                                }
                            }
                            WorkKind::ClaimRoom => {
                                if elapsed >= work.swing_end {
                                    let tile = work.tile;
                                    self.apply_claim_tile_with_worker(kwd, tile.0, tile.1, owner, Some(id));
                                    work.swing_end = blow_end(def, animation_type::EATING, elapsed, work.swing_end);
                                }
                            }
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

    /// `ClaimTileTask.isGround`: не твёрдый террейн, который при полном
    /// здоровье превращается в другой.
    fn is_ground_tile(&self, kwd: &KwdFile, tile: Point) -> bool {
        self.tile(tile.0, tile.1)
            .and_then(|tile| self.terrain(kwd, tile))
            .is_some_and(|terrain| {
                !terrain.has_flag(terrain_flag::SOLID) && tile_work::converts_at_full_health(terrain)
            })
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
            for (&(owner, tile), work) in &self.dig_tasks.queue {
                if owner == creature.owner_id && around(tile).any(|p| pathfinder.is_reachable(start, p)) {
                    candidates.push((
                        distance(start, tile) + task_priority(work.kind),
                        work.serial,
                        id,
                        start,
                        tile,
                    ));
                }
            }
        }
        // Порт `TaskWorkerPriorityComparator`: сначала `points`
        // (расстояние + приоритет задачи), при равенстве — дата добавления.
        // При полном равенстве Java обходит HashMap контроллеров, здесь
        // сохраняем порядок существ.
        candidates.sort_by_key(|&(score, serial, id, ..)| (score, serial, id.0));
        // Абстрактные задачи разрешают одного исполнителя
        // (`getMaxAllowedNumberOfAsignees`), копание даёт три места на сторону.
        let mut counts = BTreeMap::<_, usize>::new();
        for work in self.creatures.iter().filter_map(|creature| creature.dig_work) {
            *counts.entry(work.serial).or_default() += 1;
        }
        for (_, serial, id, start, tile) in candidates {
            let (owner, has_work) = {
                let creature = &self.creatures[id.0];
                (creature.owner_id, creature.dig_work.is_some())
            };
            let kind = self.dig_tasks.queue.get(&(owner, tile)).map(|work| work.kind).unwrap_or(WorkKind::Dig);
            let max = if kind == WorkKind::Dig {
                SPOTS_PER_SIDE * self.open_dig_sides(kwd, tile).count()
            } else {
                1
            };
            if has_work
                || counts.get(&serial).copied().unwrap_or(0) >= max
                || !task_is_valid(self, kwd, tile, owner, kind)
            {
                continue;
            }
            if let Some(side) = self.dig_target(kwd, id, start, tile) {
                self.creatures[id.0].dig_work = Some(DigWork {
                    tile, side, elapsed: None, serial, swing_end: 0.0, kind,
                });
                *counts.entry(serial).or_default() += 1;
                self.navigate_creature_to_work(kwd, id, center(side), None, Some(tile), time);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use ok_assets::kwd::catalog::{room_flag, Room, TileConstruction};
    use ok_assets::kwd::creatures::{creature_flag, Creature, CreatureAttributes};
    use ok_assets::kwd::terrain::{terrain_flag, Terrain};
    use ok_assets::kwd::things::{CreatureThing, KeeperCreature, Thing};
    use ok_assets::kwd::variables::{MiscType, MiscVariable};
    use ok_assets::kwd::{BridgeTerrainType, GameMap, KwdFile, LevelInfo, Tile};

    use super::*;

    const PLAYER: u8 = 3;
    const NEUTRAL: u8 = 2;
    const ROCK: u8 = 1;
    const FLOOR: u8 = 2;
    const TREASURY: u8 = 3;
    const GOLD_PER_TILE: i32 = 1000;
    const WORKER_FULL_GOLD_MARGIN: i32 = 50;

    fn set_var(kwd: &mut KwdFile, kind: MiscType, value: i32) {
        let variable_id = kind.value();
        kwd.vars.variables.insert(
            variable_id,
            MiscVariable {
                variable_id,
                value: value as f32,
                ..Default::default()
            },
        );
    }

    fn terrain(terrain_id: u8, flags: u32) -> Terrain {
        Terrain {
            terrain_id,
            flags,
            starting_health: 100,
            max_health: 100,
            ..Terrain::default()
        }
    }

    fn treasury() -> Room {
        Room {
            room_id: 1,
            name: "Treasury".into(),
            terrain_id: TREASURY,
            tile_construction: TileConstruction::Normal,
            flags: room_flag::PLACEABLE_ON_LAND | room_flag::BUILDABLE,
            ..Room::default()
        }
    }

    /// 7×5: скала по краю, Сокровищница 2×1 на (2,2)-(3,2), рабочий в (1,1).
    fn fixture() -> KwdFile {
        let worker = Creature {
            creature_id: 1,
            flags: creature_flag::IS_WORKER | creature_flag::IS_EVIL,
            attributes: CreatureAttributes {
                hp: 100,
                speed: 2.0,
                max_gold_held: GOLD_PER_TILE as u16,
                ..CreatureAttributes::default()
            },
            ..Creature::default()
        };
        let terrains: BTreeMap<u8, Terrain> = [
            (ROCK, terrain(ROCK, terrain_flag::SOLID)),
            (FLOOR, terrain(FLOOR, terrain_flag::OWNABLE)),
            (TREASURY, terrain(TREASURY, terrain_flag::ROOM | terrain_flag::OWNABLE)),
        ]
        .into();
        let room = treasury();
        let tiles = (0..5u32)
            .flat_map(|y| {
                (0..7u32).map(move |x| {
                    let edge = x == 0 || y == 0 || x == 6 || y == 4;
                    let in_treasury = (x == 2 || x == 3) && y == 2;
                    Tile {
                        terrain_id: if edge {
                            ROCK
                        } else if in_treasury {
                            TREASURY
                        } else {
                            FLOOR
                        },
                        player_id: if edge { NEUTRAL } else { PLAYER },
                        bridge: BridgeTerrainType::None,
                        unknown: 0,
                    }
                })
            })
            .collect();
        let mut kwd = KwdFile {
            level: Some(LevelInfo {
                ticks_per_sec: 30,
                ..LevelInfo::default()
            }),
            map: Some(GameMap {
                width: 7,
                height: 5,
                tiles,
            }),
            terrain_tiles: Some(terrains),
            rooms: Some([(1, room.clone())].into()),
            rooms_by_terrain_id: Some([(TREASURY, room)].into()),
            creatures: Some([(1, worker)].into()),
            things: Some(vec![Thing::KeeperCreature(KeeperCreature {
                player_id: PLAYER,
                base: CreatureThing {
                    creature_id: 1,
                    pos_x: 1,
                    pos_y: 1,
                    level: 1,
                    initial_health: 100,
                    ..CreatureThing::default()
                },
                ..KeeperCreature::default()
            })]),
            ..KwdFile::default()
        };
        set_var(&mut kwd, MiscType::MaxGoldPerTreasuryTile, GOLD_PER_TILE);
        set_var(
            &mut kwd,
            MiscType::WorkerFullGoldMargin,
            WORKER_FULL_GOLD_MARGIN,
        );
        kwd
    }

    /// E5: рабочий с избытком золота получает задачу доставки в ближайшую
    /// Сокровищницу владельца (`dropGoldToTreasury`/`assignGoldToTreasuryTask`)
    /// и сдаёт золото при прибытии (`CarryGoldToTreasuryTask.executeTask`).
    #[test]
    fn full_worker_gets_gold_task_and_delivers_to_treasury() {
        let kwd = fixture();
        let mut world = World::new(&kwd, &[PLAYER]).expect("world");
        let id = WorldCreatureId(0);
        // too much: gold >= max_gold - WORKER_FULL_GOLD_MARGIN
        world.creatures[id.0].gold = GOLD_PER_TILE - WORKER_FULL_GOLD_MARGIN + 10;
        let mut rng = JavaRandom::new(0);

        assert!(world.gold_work_target(id).is_none());
        assert!(world
            .tick_digger(&kwd, id, 0.0, 1.0 / 30.0, &mut rng)
            .is_none());
        assert_eq!(world.gold_work_target(id), Some((2, 2)));

        // Прибыл в Сокровищницу — золото уходит хранителю и в хранилище.
        world.creatures[id.0].pose.position = [2.0, 2.0];
        world.creatures[id.0].stop_navigation();
        let _ = world.tick_digger(&kwd, id, 1.0 / 30.0, 1.0 / 30.0, &mut rng);

        let carried = GOLD_PER_TILE - WORKER_FULL_GOLD_MARGIN + 10;
        assert_eq!(world.creatures[id.0].gold, 0);
        assert!(world.gold_work_target(id).is_none());
        assert_eq!(world.keeper(PLAYER).unwrap().gold(), carried);
        let room = world.tile(2, 2).unwrap().room_id.expect("treasury");
        assert_eq!(world.treasury(room).unwrap().used_capacity(), carried);
    }

    /// Захват ничейного «пола»: `TaskManager.createTerrainTask` даёт
    /// `ClaimTileTask`, рабочий подходит и захватывает тайл
    /// (`ClaimTileTask.executeTask` → `MapController.applyClaimTile`).
    #[test]
    fn worker_claims_unowned_floor_tile() {
        let mut kwd = fixture();
        let dirt_id = 4u8;
        let claimed_id = 5u8;
        let mut dirt = terrain(dirt_id, 0);
        dirt.max_health_type_terrain_id = claimed_id;
        dirt.starting_health = 50;
        // Стартовать с полного здоровья (50/50): конверсия в `healTile`
        // происходит при достижении максимума, а не по объёму лечения.
        dirt.max_health = 50;
        let claimed = terrain(claimed_id, terrain_flag::OWNABLE);
        if let Some(terrains) = kwd.terrain_tiles.as_mut() {
            terrains.insert(dirt_id, dirt);
            terrains.insert(claimed_id, claimed);
        }
        // (2,1) — нейтральный «пол», который при полном здоровье становится своим.
        kwd.map.as_mut().unwrap().tiles[7 + 2].terrain_id = dirt_id;
        let mut world = World::new(&kwd, &[PLAYER]).unwrap();
        let id = WorldCreatureId(0);
        world.sync_dig_tasks(&kwd, &[(2, 1)]);
        let mut rng = JavaRandom::new(0);

        let request = world
            .tick_digger(&kwd, id, 0.0, 1.0 / 30.0, &mut rng)
            .expect("work request");
        // Как `assign_diggers` в такте уровня: очередь выдаёт задачу рабочему.
        world.assign_diggers(&kwd, vec![(id, request)], 0.0, &mut rng);
        let work = world.creatures[id.0].dig_work.expect("claim work");
        assert_eq!(work.tile, (2, 1));
        assert_eq!(work.kind, WorkKind::Claim);

        // Рабочий на месте: первый такт на задаче только копит время
        // (`duration > 0`), второй исполняет захват пола.
        world.creatures[id.0].pose.position = [f32::from(work.side.0), f32::from(work.side.1)];
        world.creatures[id.0].stop_navigation();
        let _ = world.tick_digger(&kwd, id, 1.0 / 30.0, 1.0 / 30.0, &mut rng);
        assert_eq!(world.tile(2, 1).unwrap().terrain_id, dirt_id);
        let _ = world.tick_digger(&kwd, id, 2.0 / 30.0, 1.0 / 30.0, &mut rng);
        assert_eq!(world.tile(2, 1).unwrap().terrain_id, claimed_id);
        assert_eq!(world.tile(2, 1).unwrap().owner_id, PLAYER);
    }
}
