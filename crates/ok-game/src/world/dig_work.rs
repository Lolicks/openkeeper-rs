//! `TaskManager` и `DigTileTask`: задачи по меткам, подход и удары рабочего.

use std::collections::{BTreeMap, HashMap, HashSet};

use ok_assets::kwd::art::{art_resource_flag, ArtResourceData};
use ok_assets::kwd::catalog::object_flag;
use ok_assets::kwd::creatures::{animation_type, Creature};
use ok_assets::kwd::terrain::terrain_flag;
use ok_assets::kwd::variables::MiscType;
use ok_assets::kwd::KwdFile;

use super::{
    manufacture, tile_work, CreatureCondition, CreatureOrder, World, WorldCreatureId,
    WorldObject, WorldObjectId,
};
use crate::keeper::KEEPER1_ID;
use crate::movement::{distance_squared, position_tile, PlanePoint};
use crate::navigation::{
    offset, room_accessible, JavaRandom, NavigationAgent, PathFinder, Point, CARDINAL,
};
use crate::researchable::ResearchableType;

const SPOTS_PER_SIDE: usize = 3;
const IDLE_RECHECK_SECONDS: f32 = 5.0;

/// RepairWallTileTask inherits DigTileTask.getPriority; ClaimWall overrides it.
fn task_priority(kind: WorkKind) -> u32 {
    match kind {
        WorkKind::Dig | WorkKind::RepairWall => 10,
        WorkKind::ClaimWall => 176,
        WorkKind::Claim | WorkKind::ClaimRoom => 100,
    }
}
/// Кандидат назначения: порт `TaskManager.TaskWorkerPriority` — задача,
/// рабочий и очки. Очки считаются на каждого рабочего заново
/// (`TaskManager.java:1540`).
struct TaskCandidate {
    /// `points = WorldUtils.calculateDistance + Task.getPriority()`.
    points: u32,
    /// One creation serial namespace for terrain and hauling tasks.
    created: u64,
    creature: WorldCreatureId,
    /// Откуда рабочий рассматривал задачу.
    start: Point,
    /// Тайл задачи (`getTaskLocation`).
    tile: Point,
    work: CandidateWork,
}

/// Источник кандидата: очередь террейна или задача перевозки.
#[derive(Debug, Clone, Copy)]
enum CandidateWork {
    /// `DIG_TILE`, `CLAIM_TILE`, `CLAIM_WALL`, `REPAIR_WALL`, `CLAIM_ROOM`.
    Queue(WorkKind),
    /// Перевозка (`FETCH_TRAP_CRATE`, `FETCH_CORPSE`, …).
    Haul(HaulWork),
}

impl CandidateWork {
    /// `TaskWorkerPriorityComparator.isArmingTrap`: `FETCH_TRAP_CRATE`/
    /// `DELIVER_TRAP_CRATE`. В Rust это одна перевозка `Crate` до чертежа
    /// ловушки — обе фазы Java считаются взведением ловушки.
    fn is_arming_trap(&self) -> bool {
        matches!(
            self,
            CandidateWork::Haul(HaulWork::Crate {
                blueprint: BlueprintRef::Trap(_),
                ..
            })
        )
    }

    /// `TaskWorkerPriorityComparator.isClaimWall`.
    fn is_claim_wall(&self) -> bool {
        matches!(self, CandidateWork::Queue(WorkKind::ClaimWall))
    }
}

/// Порт `TaskWorkerPriorityComparator.compare`
/// (`TaskWorkerPriorityComparator.java:25-60`): (1) задачи взведения
/// ловушки всегда раньше любых других — булев класс до очков; (2)
/// `CLAIM_WALL` всегда позже всех не-стен — тоже до очков; (3) очки;
/// (4) дата добавления. Полное равенство в Java разбирает стабильность
/// `Collections.sort` по порядку `HashMap` контроллеров; здесь номер
/// существа, как и прежде.
fn compare_task_candidates(a: &TaskCandidate, b: &TaskCandidate) -> std::cmp::Ordering {
    b.work
        .is_arming_trap()
        .cmp(&a.work.is_arming_trap())
        .then_with(|| a.work.is_claim_wall().cmp(&b.work.is_claim_wall()))
        .then_with(|| a.points.cmp(&b.points))
        .then_with(|| a.created.cmp(&b.created))
        .then_with(|| a.creature.0.cmp(&b.creature.0))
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
    objective_leader: Option<WorldCreatureId>,
    swing_end: f32,
    /// Какая задача очереди исполняется (`TaskType` в Java).
    kind: WorkKind,
}

/// Вид работы для рендера (`CreatureViewSystem.getAnimation` по
/// `TaskType`): публичная проекция приватного [`WorkKind`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum DigWorkKind {
    /// `DIG_TILE`.
    Dig,
    /// `CLAIM_TILE`.
    ClaimTile,
    /// `CLAIM_ROOM`.
    ClaimRoom,
    /// `REPAIR_WALL`.
    RepairWall,
    /// `CLAIM_WALL`.
    ClaimWall,
}

impl DigWork {
    pub(super) fn objective(tile: Point, side: Point, leader: WorldCreatureId) -> Self {
        Self { tile, side, elapsed: None, serial: u64::MAX, swing_end: 0.0,
            kind: WorkKind::Dig, objective_leader: Some(leader) }
    }

    pub(super) fn belongs_to(&self, leader: WorldCreatureId) -> bool {
        self.objective_leader == Some(leader)
    }

    fn still_diggable(&self, world: &World, kwd: &KwdFile, owner: u8) -> bool {
        if self.objective_leader.is_none() {
            return world.is_tile_to_dig(kwd, self.tile, owner);
        }
        world.tile(self.tile.0, self.tile.1).and_then(|tile| world.terrain(kwd, tile))
            .and_then(crate::navigation::tunnel_cost).is_some()
    }

    /// Код вида работы для внешних потребителей (рендер): 0 — Dig,
    /// 1 — ClaimTile, 2 — ClaimRoom, 3 — RepairWall, 4 — ClaimWall.
    /// Отдельный `u8`, потому что `DigWorkKind` виден только модулю
    /// `world`, а `creature_view` живёт в другом крейте.
    pub fn kind_code(&self) -> u8 {
        match self.kind {
            WorkKind::Dig => 0,
            WorkKind::Claim => 1,
            WorkKind::ClaimRoom => 2,
            WorkKind::RepairWall => 3,
            WorkKind::ClaimWall => 4,
        }
    }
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
    room_index: u32,
}

/// Чертёж, куда несут ящик (`ArmTrapTask` — ловушка, `BuildDoorTask` — дверь).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum BlueprintRef {
    Trap(usize),
    Door(super::WorldDoorId),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HaulPhase {
    Fetch,
    Deliver,
}

/// Порт задач перевозки рабочего: `ArmTrapTask` + `DeliverTrapCrateTask`
/// (ящик из мастерской к чертежу), `FetchCorpseTask` (тело в Кладбище).
/// Приоритет очереди задач — 100 (`AbstractTask`), как у остальных
/// задач, кроме копания (10) и захвата стены (176).
#[derive(Debug, Clone, Copy)]
pub enum HaulWork {
    Crate {
        object: WorldObjectId,
        blueprint: BlueprintRef,
        phase: HaulPhase,
    },
    Corpse {
        corpse: WorldCreatureId,
        spot: Option<Point>,
        phase: HaulPhase,
    },
    /// `CaptureEnemyCreatureTask`: унести врага без сознания в тюрьму.
    Capture {
        target: WorldCreatureId,
        spot: Option<(u32, Point)>,
        phase: HaulPhase,
    },
    /// `RescueCreatureTask` + `CarryCreatureToLairTask`: унести своё
    /// существо без сознания в логово (рабочего — просто разбудить).
    Rescue {
        target: WorldCreatureId,
        spot: Option<Point>,
        phase: HaulPhase,
    },
    /// `FetchObjectTask` + `CarryObjectToStorageTask`: подобрать предмет
    /// (книгу, спецпредмет, ящик) и отнести в хранилище своей комнаты,
    /// либо сразу взять золото.
    FetchObject {
        object: WorldObjectId,
        /// Комната-хранилище, назначенная после подбора; `None` до него.
        storage: Option<(u32, Point)>,
        phase: HaulPhase,
    },
}

/// Position, assignment and reachability do not change the age of a task.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum HaulTaskKey {
    Rescue(WorldCreatureId),
    Capture(WorldCreatureId),
    Corpse(WorldCreatureId),
    FetchObject(WorldObjectId),
    Crate(BlueprintRef, WorldObjectId),
}

impl HaulWork {
    /// Non-creature load is represented by the task's Deliver phase rather than a HauledBy field.
    pub fn object_in_transit(&self) -> Option<WorldObjectId> {
        match *self {
            Self::Crate { object, phase: HaulPhase::Deliver, .. }
            | Self::FetchObject { object, phase: HaulPhase::Deliver, .. } => Some(object),
            _ => None,
        }
    }

    fn creation_key(self) -> HaulTaskKey {
        match self {
            Self::Rescue { target, .. } => HaulTaskKey::Rescue(target),
            Self::Capture { target, .. } => HaulTaskKey::Capture(target),
            Self::Corpse { corpse, .. } => HaulTaskKey::Corpse(corpse),
            Self::FetchObject { object, .. } => HaulTaskKey::FetchObject(object),
            Self::Crate { object, blueprint, .. } => HaulTaskKey::Crate(blueprint, object),
        }
    }
}

/// Заглушка для сценариев сверки, где важен только факт назначенной работы.
#[cfg(test)]
pub(super) fn test_work(tile: Point) -> DigWork {
    DigWork {
        tile,
        side: tile,
        elapsed: None,
        serial: 0,
        objective_leader: None,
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
    haul_created: HashMap<(u8, HaulTaskKey), u64>,
    next_serial: u64,
}

impl DigTasks {
    fn push(&mut self, owner: u8, point: Point, kind: WorkKind) {
        if let std::collections::btree_map::Entry::Vacant(entry) = self.queue.entry((owner, point)) {
            entry.insert(QueuedWork { kind, serial: self.next_serial });
            self.next_serial += 1;
        }
    }

    fn push_haul(&mut self, owner: u8, key: HaulTaskKey) {
        if let std::collections::hash_map::Entry::Vacant(entry) = self.haul_created.entry((owner, key)) {
            entry.insert(self.next_serial);
            self.next_serial += 1;
        }
    }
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
    /// Вид текущей работы по тайлам существа (`TaskType` у его задачи),
    /// если работа по тайлам назначена. Внешний потребитель (рендер в
    /// другом крейте) идёт через `DigWork.kind_code`.
    #[allow(dead_code)]
    pub(super) fn dig_work_kind(&self, id: WorldCreatureId) -> Option<DigWorkKind> {
        self.creatures.get(id.0).and_then(|creature| creature.dig_work).map(|work| {
            match work.kind {
                WorkKind::Dig => DigWorkKind::Dig,
                WorkKind::Claim => DigWorkKind::ClaimTile,
                WorkKind::ClaimWall => DigWorkKind::ClaimWall,
                WorkKind::RepairWall => DigWorkKind::RepairWall,
                WorkKind::ClaimRoom => DigWorkKind::ClaimRoom,
            }
        })
    }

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
        let owner = self.creatures[id.0].owner_id;
        // Java `TaskManager.assignGoldToTreasuryTask`: `isFullCapacity`
        // игрока (золото не меньше `goldMax`, включая пустой запас при нулевой
        // вместимости) — задача не выдаётся, а GOLD публикуется в `ROOM_WANTED`.
        if self
            .keeper(owner)
            .is_some_and(|keeper| keeper.gold() >= self.gold_max(owner))
        {
            self.publish_room_wanted(owner, super::keeper_ai::WANTED_GOLD);
            return false;
        }
        let Some(start) = position_tile(self.creatures[id.0].pose.position) else {
            return false;
        };

        let mut candidates: Vec<(u32, Point, u32)> = Vec::new();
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
                candidates.push((distance(start, tile), tile, room_index));
            }
        }

        if candidates.is_empty() {
            // `assignGoldToTreasuryTask`: полная или отсутствующая
            // Сокровищница — просьба GOLD компьютерному игроку.
            self.publish_room_wanted(owner, super::keeper_ai::WANTED_GOLD);
            return false;
        }
        // Java `assignClosestRoomTask`: комнаты перебираются от ближайшей, и
        // задача выдаётся только при `navigationService.isReachable(...)`.
        // Без этой проверки ближайший недоступный тайл вечно переназначался.
        candidates.sort_by_key(|&(dist, _, _)| dist);
        let pathfinder =
            PathFinder::new(self, kwd, self.creature_agent(kwd, &self.creatures[id.0]));
        let Some((_, tile, room_index)) = candidates
            .into_iter()
            .find(|&(_, tile, _)| pathfinder.is_reachable(start, tile))
        else {
            return false;
        };
        self.gold_work.insert(id, GoldWork { tile, room_index });
        true
    }

    /// CreatureController.dropGoldToTreasury replaces the worker's task *and*
    /// routes to its new destination, even if an old walking order is still active.
    fn begin_gold_delivery(&mut self, kwd: &KwdFile, id: WorldCreatureId, time: f64) -> bool {
        if !self.too_much_gold(id) || !self.assign_gold_to_treasury(kwd, id) {
            return false;
        }
        let tile = self.gold_work[&id].tile;
        self.creatures[id.0].dig_work = None;
        self.creatures[id.0].haul_work = None;
        self.navigate_creature_to_work(kwd, id, center(tile), None, None, time);
        true
    }

    /// TaskManager.scanInitialTasks: seed all terrain queues once in row-major
    /// order, after the map/rooms are initialized but before any worker acts.
    pub(super) fn init_dig_tasks(&mut self, kwd: &KwdFile) {
        let mut tasks = DigTasks::default();
        for tile in &self.tiles {
            self.queue_terrain_tasks_at(kwd, (tile.x, tile.y), &mut tasks);
        }
        self.dig_tasks = tasks;
        self.sync_haul_task_ages(kwd);
    }

    fn queue_terrain_tasks_at(&self, kwd: &KwdFile, point: Point, tasks: &mut DigTasks) {
        for owner in KEEPER1_ID as u8..16 {
            if !self.players.contains(&owner) {
                continue;
            }
            if let Some(kind) = self.terrain_task(kwd, point, owner) {
                tasks.push(owner, point, kind);
            }
        }
    }

    /// Refresh only the two affected ownership/worker pairs after a real
    /// diplomacy change. A break must reopen jobs without a dirty tile;
    /// unchanged orders keep their original queue age.
    pub(crate) fn sync_alliance_terrain_tasks(
        &mut self,
        kwd: &KwdFile,
        one: u8,
        two: u8,
        one_changed: bool,
        two_changed: bool,
    ) {
        let can_queue = |player| (KEEPER1_ID as u8..16).contains(&player);
        let one_changed = one_changed && can_queue(one);
        let two_changed = two_changed && can_queue(two);
        if !one_changed && !two_changed {
            return;
        }

        let mut tasks = std::mem::take(&mut self.dig_tasks);
        for tile in &self.tiles {
            let worker = if one_changed && tile.owner_id == two {
                one
            } else if two_changed && tile.owner_id == one {
                two
            } else {
                continue;
            };
            let point = (tile.x, tile.y);
            let kind = self.terrain_task(kwd, point, worker);
            let key = (worker, point);
            if kind == tasks.queue.get(&key).map(|work| work.kind) {
                continue;
            }
            tasks.queue.remove(&key);
            if let Some(kind) = kind {
                tasks.push(worker, point, kind);
            }
        }
        self.dig_tasks = tasks;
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
        let mut pickups = BTreeMap::<Point, Vec<(u8, WorldObjectId)>>::new();
        for (id, object) in self.objects() {
            if let Some(tile) = position_tile([object.position[0], object.position[2]]) {
                if updated.contains(&tile) {
                    if let Some((_, owner, _)) = self.fetch_task_source(kwd, id, object) {
                        pickups.entry(tile).or_default().push((owner, id));
                    }
                }
            }
        }
        for &point in updated {
            for adjacent in around(point) {
                self.queue_terrain_tasks_at(kwd, adjacent, &mut tasks);
            }
            // Java's onTilesChange scans pickups on the changed tile after
            // the tile and its neighboring terrain jobs.
            if let Some(pickups) = pickups.get(&point) {
                for &(owner, id) in pickups {
                    tasks.push_haul(owner, HaulTaskKey::FetchObject(id));
                }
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
                || tile.health < tile.max_health / 2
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

    /// ClaimTileTask and ClaimRoomTask require access to the actual target
    /// tile. Digging, reinforcing and repairing can work from an adjacent tile.
    fn work_target(
        &self,
        kwd: &KwdFile,
        id: WorldCreatureId,
        start: Point,
        tile: Point,
        kind: WorkKind,
    ) -> Option<Point> {
        if !matches!(kind, WorkKind::Claim | WorkKind::ClaimRoom) {
            // Only normal mining registers the gold-pile lookup in Java.
            return self.dig_target(kwd, id, start, tile, kind == WorkKind::Dig);
        }
        self.tile(tile.0, tile.1)?;
        let agent = self.creature_agent(kwd, &self.creatures[id.0]);
        let enterable = around(tile)
            .filter(|&(x, y)| self.tile(x, y).is_some())
            .any(|from| agent.cost(self, kwd, from, tile).is_some());
        if !enterable {
            return None;
        }
        PathFinder::new(self, kwd, agent).is_reachable(start, tile).then_some(tile)
    }

    /// `AbstractTask.getAccessibleTargetNextToLocation`: при равном
    /// расстоянии важен порядок первого обнаружения подходов.
    fn dig_target(
        &self,
        kwd: &KwdFile,
        id: WorldCreatureId,
        start: Point,
        tile: Point,
        avoid_full_gold_piles: bool,
    ) -> Option<Point> {
        let agent = self.creature_agent(kwd, &self.creatures[id.0]);
        let on_map = |point: &Point| self.tile(point.0, point.1).is_some();
        let mut accessible = Vec::with_capacity(4);
        for to in around(tile).filter(on_map) {
            for side in neighbors(tile).filter(on_map) {
                if !accessible.contains(&side)
                    && (!avoid_full_gold_piles || !self.full_dig_side(side))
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
    #[cfg(test)]
    pub(super) fn tick_digger(
        &mut self,
        kwd: &KwdFile,
        id: WorldCreatureId,
        time: f64,
        tpf: f32,
        rng: &mut JavaRandom,
    ) -> Option<WorkRequest> {
        self.tick_digger_with_triggers(kwd, id, time, tpf, rng, None)
    }

    pub(super) fn tick_digger_with_triggers(
        &mut self,
        kwd: &KwdFile,
        id: WorldCreatureId,
        time: f64,
        tpf: f32,
        rng: &mut JavaRandom,
        mut triggers: Option<&mut crate::TriggerSystem>,
    ) -> Option<WorkRequest> {
        // Same CreatureController.processTick effect expiry as non-workers.
        self.creatures[id.0].expire_creature_ai_effects(time);
        let creature = &mut self.creatures[id.0];
        // Neither a carried nor a falling worker can choose tasks.
        if creature.hand_carried || creature.falling {
            return None;
        }
        // Рабочий геройской партии (владелец GOOD) тикает здесь же:
        // боевые состояния и задачу лидера ведёт этот такт, а не
        // `tick_researcher`, которого у рабочих нет.
        if creature.owner_id < KEEPER1_ID as u8
            && i16::from(creature.owner_id) != crate::keeper::GOOD_PLAYER_ID
            && creature.party_id.is_none()
        {
            return None;
        }
        if creature.condition != CreatureCondition::Mobile {
            if creature.dig_work.take().is_some() {
                creature.stop_navigation();
            }
            creature.haul_work = None;
            self.gold_work.remove(&id);
            return None;
        }
        // Сознательный пленник/пытаемый: `IMPRISONED`/`TORTURED.update`
        // в Java пуст и у рабочего.
        if creature.imprisoned || creature.tortured_info.is_some() {
            return None;
        }
        // `startPossession` снимает `CreatureAi`: вселённый рабочий не
        // тикает, как и вселённое обычное существо.
        if creature.possessed_movement.is_some() {
            return None;
        }
        // STUNNED.update is empty. A timed Freeze can still exit through
        // landed_pending_idle when it thaws; the artifact does not thaw.
        if creature.frozen.is_some()
            || (creature.ai_state == Some(super::AiState::Stunned) && !creature.landed_pending_idle)
        {
            return None;
        }
        // `CHICKEN`: рабочий клюёт землю до конца срока заклинания.
        if creature.ai_state == Some(super::AiState::Chicken) {
            match creature.chicken_end {
                Some(end) if time > end => {
                    creature.chicken_end = None;
                    creature.ai_state = Some(super::AiState::Idle);
                    creature.state_started_at = time;
                }
                _ => return None,
            }
        }
        // `ENTERING_DUNGEON.update` пуст, кроме завершения входа: по
        // истечении анимации `ENTRANCE` сдвиг на `PORTAL_ENTRANCE` и
        // `IDLE` (дальше такт идёт как у `CHICKEN` выше).
        if creature.ai_state == Some(super::AiState::EnteringDungeon) {
            let completed = kwd
                .creatures
                .as_ref()
                .and_then(|defs| defs.get(&creature.creature_id))
                .is_some_and(|def| creature.try_complete_dungeon_entrance(def, time));
            if !completed {
                return None;
            }
            creature.ai_state = Some(super::AiState::Idle);
            creature.recorded_state = Some(super::AiState::Idle);
            creature.state_started_at = time;
        }
        // Приземление рабочего: `IDLE` без `IDLE.enter` не-рабочего —
        // входом рабочего автомата служит очередь безработных ниже.
        if creature.landed_pending_idle {
            creature.landed_pending_idle = false;
            creature.ai_state = Some(super::AiState::Idle);
            creature.state_started_at = time;
            let (wants_rest, creature_id) = (creature.lair_rest_on_landing, creature.creature_id);
            if wants_rest
                && kwd.creatures.as_ref().and_then(|defs| defs.get(&creature_id))
                    .is_some_and(|def| self.try_rest_after_hand_drop(kwd, id, def, time, rng))
            {
                self.sync_worker_ai_state(id, time);
                return None;
            }
        }
        let creature = &mut self.creatures[id.0];
        let feet = position_tile(creature.pose.position)?;
        let stopped = creature.navigation().is_none();
        let first = creature.worker_motionless.is_none();
        let idle = if stopped { creature.worker_motionless.unwrap_or(0.0) + tpf } else { 0.0 };
        creature.worker_motionless = Some(idle);
        let owner = creature.owner_id;
        let def_id = creature.creature_id;
        self.pick_up_loose_gold(kwd, id, feet);

        // `WORK.update` и `IDLE.update` начинаются с `shouldFleeOrAttack`.
        // Автомат рабочего ведёт `tick_digger`, а не `tick_researcher`,
        // поэтому боевые состояния исполняются здесь же, как в
        // `tick_researcher`. Обращение нейтральных прежним вызовом
        // `check_surroundings` сохранено явным флагом: оно по-прежнему
        // снимает задачу и ставит рабочего в очередь безработных в этом
        // же такте, если бой/бегство не выбраны (`should_flee_or_attack`
        // внутри повторно проверит окрестности, уже без нейтральных).
        // `clear_tasks` рабочие задачи не знает, поэтому копание,
        // перевозку и сдачу золота при выходе из работы снимаем вручную,
        // как `WORK.exit`/`FIGHT.enter`/`FLEE.enter` (`unassingCurrentTask`);
        // отпущенный груз подберёт `tick_hauling`.
        if let Some(def) = kwd.creatures.as_ref().and_then(|defs| defs.get(&def_id)) {
            // The normal Imp has no sleep component, but authored worker
            // species with a bed can take the same explicit Lair rest order.
            if self.creatures[id.0].ai_state == Some(super::AiState::Sleeping) {
                self.sleeping_update(kwd, id, def, time, rng);
                self.sync_worker_ai_state(id, time);
                return None;
            }
            if let Some(work) = self.creatures[id.0].lair_work {
                if !self.should_flee_or_attack(kwd, id, def, time, rng) {
                    self.lair_work_update(kwd, id, def, work, time, rng);
                }
                self.sync_worker_ai_state(id, time);
                return None;
            }
            match self.creatures[id.0].ai_state {
                Some(
                    super::AiState::Fight
                    | super::AiState::Flee
                    | super::AiState::BackOff
                    | super::AiState::CastSpell
                    | super::AiState::MeleeAttack,
                ) => return self.tick_worker_combat(kwd, id, def, time, rng),
                _ => {
                    let converted = self.check_surroundings(kwd, id);
                    if self.should_flee_or_attack(kwd, id, def, time, rng) {
                        self.creatures[id.0].dig_work = None;
                        self.creatures[id.0].haul_work = None;
                        self.gold_work.remove(&id);
                        self.sync_worker_ai_state(id, time);
                        return None;
                    }
                    if converted {
                        self.creatures[id.0].dig_work = None;
                        self.creatures[id.0].haul_work = None;
                        self.gold_work.remove(&id);
                        return Some(WorkRequest::Enter);
                    }
                }
            }
        } else if self.check_surroundings(kwd, id) {
            self.creatures[id.0].dig_work = None;
            self.creatures[id.0].haul_work = None;
            self.gold_work.remove(&id);
            return Some(WorkRequest::Enter);
        }

        // A worker follows its own party leader unless the leader has given
        // it an objective excavation. Combat above still interrupts either.
        if self.creatures[id.0].party_id.is_some() {
            let is_leader = self.creatures[id.0].is_leader;
            let excavating_for_leader =
                self.creatures[id.0].dig_work.is_some_and(|work| work.objective_leader.is_some());
            if !is_leader && !excavating_for_leader {
                if let Some(leader) = self.party_follow_leader(id) {
                    let creature = &mut self.creatures[id.0];
                    if creature.ai_state != Some(super::AiState::Follow) {
                        creature.clear_tasks();
                        creature.stop_navigation();
                        creature.ai_state = Some(super::AiState::Follow);
                        self.gold_work.remove(&id);
                    }
                    creature.follow_target = Some(leader);
                    self.keep_near_party_leader(kwd, id, leader, time, rng);
                    self.sync_worker_ai_state(id, time);
                    return None;
                }
            }
            if self.creatures[id.0].ai_state == Some(super::AiState::Follow) {
                let creature = &mut self.creatures[id.0];
                creature.follow_target = None;
                creature.stop_navigation();
                creature.ai_state = Some(if excavating_for_leader {
                    super::AiState::Work
                } else {
                    super::AiState::Idle
                });
            }
        }
        // CreatureState.IDLE.findStuffToDo tests the party and the scripted
        // objective before requesting ordinary worker jobs. A dwarf placed
        // directly on the map has no party but must still patrol, fight or
        // execute objective excavation. WAIT is not a request for imp work.
        let hero = &self.creatures[id.0];
        if (i16::from(hero.owner_id) == crate::keeper::GOOD_PLAYER_ID || hero.party_id.is_some())
            && (hero.party_id.is_none() || hero.is_leader)
        {
            self.tick_hero_objective(kwd, id, time, rng);
            let hero = &mut self.creatures[id.0];
            let waiting_or_assigned = matches!(hero.hero_objective_kind,
                ok_assets::kwd::things::objective::WAIT | ok_assets::kwd::things::objective::SEND_TO_ACTION_POINT)
                || hero.hero_march.is_some()
                || hero.navigation().is_some()
                || hero.attack_target.is_some()
                || hero.heart_attack_target.is_some();
            if hero.dig_work.is_none() && waiting_or_assigned {
                hero.ai_state.get_or_insert(super::AiState::Idle);
                self.sync_worker_ai_state(id, time);
                return None;
            }
        }

        // `CarryGoldToTreasuryTask`: рабочий идёт к выданной Сокровищнице и
        // сдаёт золото при прибытии (`executeTask`). Задача одноразовая.
        // AbstractRoomTask.isValid keeps the originally assigned room, not
        // whatever room now occupies its tile. The room can be sold, captured
        // or filled by another worker while this delivery is still in flight.
        if self.gold_work.get(&id).is_some_and(|work| {
            self.tile(work.tile.0, work.tile.1).and_then(|t| t.room_id) != Some(work.room_index)
                || self.rooms[work.room_index as usize].owner_id != owner
                || self.rooms[work.room_index as usize].destroyed
                || self.treasury(work.room_index).is_none_or(|t| t.used_capacity() >= t.max_capacity())
        }) {
            self.gold_work.remove(&id);
            self.creatures[id.0].stop_navigation();
        }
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
                    None,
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
        if self.creatures[id.0].dig_work.is_none()
            && self.creatures[id.0].haul_work.is_none()
            && self.begin_gold_delivery(kwd, id, time)
        {
            return None;
        }

        // Перевозка (`ArmTrapTask`/`DeliverTrapCrateTask`,
        // `FetchCorpseTask`): задачи из очереди рабочих, приоритет 100.
        if let Some(work) = self.creatures[id.0].haul_work {
            if self.haul_update(kwd, id, work, time, rng) {
                self.creatures[id.0].haul_work = None;
                if self.begin_gold_delivery(kwd, id, time) {
                    return None;
                }
                return Some(WorkRequest::Enter);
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
        if let Some(leader) = work.objective_leader {
            let valid = self.creature(leader).is_some_and(|c| !c.is_incapacitated()
                && c.hero_objective_kind == ok_assets::kwd::things::objective::KILL_PLAYER
                && (leader == id || (c.is_leader && c.party_id == self.creatures[id.0].party_id))
                && u8::try_from(c.hero_objective_target).ok().and_then(|p| self.keeper(p))
                    .is_some_and(|k| !k.is_destroyed()));
            if !valid {
                self.creatures[id.0].dig_work = None;
                self.creatures[id.0].stop_navigation();
                return None;
            }
        }
        let tile_to_dig = work.still_diggable(self, kwd, owner);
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
        if !valid {
            if self.begin_gold_delivery(kwd, id, time) {
                return None;
            }
            self.creatures[id.0].dig_work = None;
            return Some(WorkRequest::Enter);
        }

        // `TaskComponent.taskDuration`: время копится только после первого
        // исполнения (`taskStarted` ставится в `executeAssignedTask`), до
        // этого `elapsed` остаётся `None` и вставляется нулём в момент
        // первого удара — как в откаченном сверённом варианте.
        work.elapsed = work.elapsed.map(|elapsed| elapsed + tpf);
        // `isAtAssignedTaskTarget`: остановился или у конца пути — и
        // только затем проверяется близость к точке работы (< 0.5 ниже).
        if self.creatures[id.0].stopped_or_at_walk_end() {
            let destination = if work.objective_leader.is_some() {
                Some(work.side)
            } else {
                self.work_target(kwd, id, feet, work.tile, work.kind)
            };
            if let Some(side) = destination {
                work.side = side;
                let creature = &self.creatures[id.0];
                if distance_squared(creature.pose.position, center(side)) < 0.5 {
                    let elapsed = *work.elapsed.get_or_insert(0.0);
                    // `ClaimTileTask`: земля без владельца лечится каждый
                    // такт в обход сохранённого конца удара атаки по вражескому
                    // полу (`isGround() ? duration > 0 : isBlowDue(...)`).
                    let claim_ground_due = work.kind == WorkKind::Claim
                        && work.swing_end >= 0.0
                        && self.is_ground_tile(kwd, work.tile);
                    if elapsed >= work.swing_end || claim_ground_due {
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
                                    let gold = self.damage_tile_with_worker(kwd, work.tile, owner, Some(id), triggers.as_deref_mut());
                                    self.give_mined_gold(kwd, id, gold, rng);
                                    work.swing_end = swing_end(
                                        def,
                                        elapsed,
                                        work.swing_end == 0.0,
                                        !work.still_diggable(self, kwd, owner),
                                    );
                                }
                            }
                            // `ClaimTileTask`: ничейный «пол» захватывается
                            // каждый такт начиная со второго, вражеский пол
                            // и комната — ударами (EATING). Первый удар —
                            // только на такте после начала (`isBlowDue` при
                            // нулевом времени ложен). Когда тайл перестал
                            // быть захватываемым, задача доигрывает виток
                            // рабочей анимации: сохранённое время становится
                            // `-loopEnd`, и только потом рабочий уходит.
                            WorkKind::Claim => {
                                if work.swing_end < 0.0 {
                                    if elapsed >= -work.swing_end {
                                        work.swing_end = 0.0;
                                    }
                                } else if self.is_ground_tile(kwd, work.tile) {
                                    if elapsed > 0.0 {
                                        let tile = work.tile;
                                        self.apply_claim_tile_with_triggers(kwd, tile.0, tile.1, owner, Some(id), triggers.as_deref_mut());
                                        if !self.is_claimable_tile(kwd, tile.0, tile.1, owner) {
                                            let end = loop_end(def, animation_type::EATING, elapsed);
                                            if end > elapsed {
                                                work.swing_end = -end;
                                            }
                                        }
                                    }
                                } else if elapsed > 0.0 && elapsed >= work.swing_end {
                                    let tile = work.tile;
                                    self.apply_claim_tile_with_triggers(kwd, tile.0, tile.1, owner, Some(id), triggers.as_deref_mut());
                                    work.swing_end = blow_end(def, animation_type::EATING, elapsed, work.swing_end);
                                    if !self.is_claimable_tile(kwd, tile.0, tile.1, owner) {
                                        let end = loop_end(def, animation_type::EATING, elapsed);
                                        if end > elapsed {
                                            work.swing_end = -end;
                                        }
                                    }
                                }
                            }
                            WorkKind::ClaimWall | WorkKind::RepairWall => {
                                if elapsed > 0.0 && elapsed >= work.swing_end {
                                    let tile = work.tile;
                                    self.apply_claim_tile_with_triggers(kwd, tile.0, tile.1, owner, Some(id), triggers.as_deref_mut());
                                    work.swing_end = blow_end(def, animation_type::SLEEPING, elapsed, work.swing_end);
                                }
                            }
                            WorkKind::ClaimRoom => {
                                if elapsed > 0.0 && elapsed >= work.swing_end {
                                    let tile = work.tile;
                                    self.apply_claim_tile_with_triggers(kwd, tile.0, tile.1, owner, Some(id), triggers);
                                    work.swing_end = blow_end(def, animation_type::EATING, elapsed, work.swing_end);
                                }
                            }
                        }
                    }
                    // WORK.update executes a valid task before the fullness check;
                    // it never assigns a second task while still approaching it.
                    if self.begin_gold_delivery(kwd, id, time) {
                        return None;
                    }
                } else if stopped {
                    self.navigate_creature_to_work(kwd, id, center(side), None, Some(work.tile), time);
                }
            }
        }
        self.creatures[id.0].dig_work = Some(work);
        None
    }

    /// Запись `CreatureAi` в конце такта — хвост `tick_researcher`:
    /// смена внутри такта сдвигает время входа только при новом итоге.
    fn sync_worker_ai_state(&mut self, id: WorldCreatureId, time: f64) {
        let creature = &mut self.creatures[id.0];
        if creature.recorded_state != creature.ai_state {
            creature.recorded_state = creature.ai_state;
            creature.state_started_at = time;
        }
    }

    /// Такт рабочего в боевом состоянии — диспетчер `tick_researcher`
    /// для `FIGHT`/`FLEE`/`BACK_OFF`/`MELEE_ATTACK`. Если бой в этом такте
    /// кончился, переход в `IDLE` у боевого обновления проходит через
    /// `idle_enter` не-рабочего (он ищет еду/сон/работу не-рабочего), поэтому
    /// не-рабочие задачи снимаем и возвращаем рабочего в очередь
    /// безработных, где ему выберут работу копания/перевозки.
    fn tick_worker_combat(
        &mut self,
        kwd: &KwdFile,
        id: WorldCreatureId,
        def: &Creature,
        time: f64,
        rng: &mut JavaRandom,
    ) -> Option<WorkRequest> {
        self.creatures[id.0].dig_work = None;
        self.creatures[id.0].haul_work = None;
        self.gold_work.remove(&id);
        match self.creatures[id.0].ai_state {
            Some(super::AiState::Fight) => self.fight_update(kwd, id, def, time, rng),
            Some(super::AiState::Flee) => self.flee_update(kwd, id, def, time, rng),
            Some(super::AiState::BackOff) => self.back_off_update(kwd, id, def, time, rng),
            Some(super::AiState::CastSpell) => self.cast_spell_update(kwd, id, def, time, rng),
            Some(super::AiState::MeleeAttack) => self.melee_attack_update(kwd, id, def, time, rng),
            _ => {}
        }
        let in_combat = matches!(
            self.creatures[id.0].ai_state,
            Some(
                super::AiState::Fight
                | super::AiState::Flee
                | super::AiState::BackOff
                | super::AiState::CastSpell
                | super::AiState::MeleeAttack
            )
        );
        if !in_combat {
            self.creatures[id.0].clear_tasks();
            self.creatures[id.0].ai_state = Some(super::AiState::Idle);
            self.sync_worker_ai_state(id, time);
            return Some(WorkRequest::Enter);
        }
        self.sync_worker_ai_state(id, time);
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
        self.sync_haul_task_ages(kwd);
        waiting.sort_by_key(|&(id, _)| self.creatures[id.0].owner_id);
        // Единый пул: задачи копания и перевозки соревнуются в одном списке
        // (`TaskManager.processUnemployedWorkers`, `TaskManager.java:1516`),
        // а не двумя фазами «сначала копание, потом перевозки».
        let (mut candidates, prisoner_requests) = self.task_candidates(kwd, &waiting);
        candidates.sort_by(compare_task_candidates);
        // Абстрактные задачи разрешают одного исполнителя
        // (`getMaxAllowedNumberOfAsignees`), копание даёт три места на сторону.
        let mut counts = BTreeMap::<_, usize>::new();
        for work in self.creatures.iter().filter_map(|creature| creature.dig_work) {
            *counts.entry(work.serial).or_default() += 1;
        }
        // Назначение в отсортированном порядке: валидность и вместимость
        // перепроверяются в момент назначения (`task.isFull`/`canAssign`,
        // `TaskManager.java:1552-1556`) — прежние назначения их меняют.
        let mut assigned: Vec<(WorldCreatureId, CandidateWork)> = Vec::new();
        for candidate in &candidates {
            if let Some(work) = self.assign_candidate(kwd, candidate, &mut counts, time) {
                assigned.push((candidate.creature, work));
            }
        }
        // `assignClosestRoomTask(PRISONER)`: Тюрем нет — просьба. Прежде
        // публиковали рабочие, дошедшие до обзора перевозок, — без задачи
        // очереди и без подбираемого предмета; здесь то же самое.
        for (id, owner, requests) in prisoner_requests {
            let reached_hauls = !assigned.iter().any(|&(worker, work)| {
                worker == id
                    && matches!(
                        work,
                        CandidateWork::Queue(_) | CandidateWork::Haul(HaulWork::FetchObject { .. })
                    )
            });
            if reached_hauls {
                for _ in 0..requests {
                    self.publish_room_wanted(owner, super::keeper_ai::WANTED_PRISONER);
                }
            }
        }
        for (id, request) in waiting {
            let creature = &self.creatures[id.0];
            if creature.dig_work.is_none()
                && creature.haul_work.is_none()
                && (request == WorkRequest::Enter || creature.navigation().is_none())
            {
                self.wander(kwd, id, time, rng);
            }
        }
    }

    /// Кандидаты всех безработных: задачи очереди террейна и перевозки в
    /// одном списке; очки по `TaskManager.java:1540` — дистанция +
    /// `Task.getPriority()` (`task_priority`). Попутно собирает просьбы
    /// `WANTED_PRISONER` из обзора захватов.
    fn task_candidates(
        &self,
        kwd: &KwdFile,
        waiting: &[(WorldCreatureId, WorkRequest)],
    ) -> (Vec<TaskCandidate>, Vec<(WorldCreatureId, u8, u32)>) {
        let mut candidates = Vec::new();
        let mut prisoner_requests = Vec::new();
        for &(id, _) in waiting {
            let owner = self.creatures[id.0].owner_id;
            let Some(start) = position_tile(self.creatures[id.0].pose.position) else {
                continue;
            };
            let pathfinder =
                PathFinder::new(self, kwd, self.creature_agent(kwd, &self.creatures[id.0]));
            for (&(task_owner, tile), work) in &self.dig_tasks.queue {
                if task_owner != owner
                    || !around(tile).any(|p| pathfinder.is_reachable(start, p))
                {
                    continue;
                }
                candidates.push(TaskCandidate {
                    points: distance(start, tile) + task_priority(work.kind),
                    created: work.serial,
                    creature: id,
                    start,
                    tile,
                    work: CandidateWork::Queue(work.kind),
                });
            }
            // Перевозки не даются рабочему с ожидающей доставкой золота.
            if self.gold_work.contains_key(&id) {
                continue;
            }
            let (hauls, prisoners) = self.haul_candidates(kwd, id, start);
            for (points, work, tile) in hauls {
                let Some(&created) = self.dig_tasks.haul_created.get(&(owner, work.creation_key())) else {
                    continue;
                };
                candidates.push(TaskCandidate {
                    points,
                    created,
                    creature: id,
                    start,
                    tile,
                    work: CandidateWork::Haul(work),
                });
            }
            if prisoners > 0 {
                prisoner_requests.push((id, owner, prisoners));
            }
        }
        (candidates, prisoner_requests)
    }

    /// Назначение одного кандидата; `Some` — что назначено.
    fn assign_candidate(
        &mut self,
        kwd: &KwdFile,
        candidate: &TaskCandidate,
        counts: &mut BTreeMap<u64, usize>,
        time: f64,
    ) -> Option<CandidateWork> {
        let creature = &self.creatures[candidate.creature.0];
        if creature.dig_work.is_some() || creature.haul_work.is_some() {
            return None;
        }
        let assigned = match &candidate.work {
            CandidateWork::Queue(kind) => {
                self.assign_queue_task(kwd, candidate, *kind, counts, time)
            }
            CandidateWork::Haul(work) => self.assign_haul_task(kwd, candidate, *work, time),
        };
        assigned.then_some(candidate.work)
    }

    /// Задача очереди террейна: серийный номер подтверждает, что на тайле
    /// всё ещё та же работа; вместимость и валидность — как раньше.
    fn assign_queue_task(
        &mut self,
        kwd: &KwdFile,
        candidate: &TaskCandidate,
        kind: WorkKind,
        counts: &mut BTreeMap<u64, usize>,
        time: f64,
    ) -> bool {
        let id = candidate.creature;
        let owner = self.creatures[id.0].owner_id;
        let serial = {
            let Some(entry) = self.dig_tasks.queue.get(&(owner, candidate.tile)) else {
                return false;
            };
            if entry.serial != candidate.created {
                return false;
            }
            entry.serial
        };
        let max = if kind == WorkKind::Dig {
            SPOTS_PER_SIDE * self.open_dig_sides(kwd, candidate.tile).count()
        } else {
            1
        };
        if counts.get(&serial).copied().unwrap_or(0) >= max
            || !task_is_valid(self, kwd, candidate.tile, owner, kind)
        {
            return false;
        }
        let Some(side) = self.work_target(kwd, id, candidate.start, candidate.tile, kind) else {
            return false;
        };
        self.creatures[id.0].dig_work = Some(DigWork {
            tile: candidate.tile,
            side,
            elapsed: None,
            serial,
            objective_leader: None,
            swing_end: 0.0,
            kind,
        });
        *counts.entry(serial).or_default() += 1;
        self.navigate_creature_to_work(kwd, id, center(side), None, Some(candidate.tile), time);
        true
    }

    /// Задача перевозки: ящик, труп или цель мог забрать предыдущий
    /// кандидат этого такта (`under_way`/`hauledBy`).
    fn assign_haul_task(
        &mut self,
        kwd: &KwdFile,
        candidate: &TaskCandidate,
        work: HaulWork,
        time: f64,
    ) -> bool {
        let id = candidate.creature;
        if self.gold_work.contains_key(&id) || !self.haul_available(work) {
            return false;
        }
        self.creatures[id.0].haul_work = Some(work);
        let _ = self.navigate_creature_to_work(
            kwd,
            id,
            center(candidate.tile),
            None,
            Some(candidate.tile),
            time,
        );
        true
    }

    /// Перепроверка перевозки в момент назначения: цель не занята
    /// назначениями этого такта.
    fn haul_available(&self, work: HaulWork) -> bool {
        match work {
            HaulWork::Crate { object, blueprint, .. } => {
                self.find_crate(object)
                    .is_some_and(|(room_index, index)| {
                        self.workshops.get(&room_index).is_some_and(|storage| {
                            storage
                                .crates
                                .get(index)
                                .is_some_and(|krate| krate.hauled_by.is_none())
                        })
                    })
                    && !self.creatures.iter().any(|creature| {
                        !creature.removed
                            && matches!(
                                &creature.haul_work,
                                Some(HaulWork::Crate {
                                    object: hauled_object,
                                    blueprint: hauled_blueprint,
                                    ..
                                }) if *hauled_object == object
                                    || *hauled_blueprint == blueprint
                            )
                    })
            }
            HaulWork::Corpse { corpse, .. } => {
                let creature = &self.creatures[corpse.0];
                !creature.removed
                    && creature.condition == CreatureCondition::Dead
                    && creature.dead_body_since.is_some()
                    && creature.hauled_by.is_none()
                    && !self.stored_corpses.contains_key(&corpse)
            }
            HaulWork::Capture { target, .. } | HaulWork::Rescue { target, .. } => {
                let creature = &self.creatures[target.0];
                !creature.removed
                    && creature.condition == CreatureCondition::Unconscious
                    && creature.hauled_by.is_none()
            }
            // AbstractTask allows one assignee. Recheck after earlier
            // candidates in this batch may already have claimed this object.
            HaulWork::FetchObject { object, .. } => self.object(object).is_some()
                && !self.creatures.iter().any(|creature| {
                    !creature.removed && matches!(
                        creature.haul_work,
                        Some(HaulWork::FetchObject { object: claimed, .. }
                            | HaulWork::Crate { object: claimed, .. }) if claimed == object
                    )
                }),
        }
    }

    /// Порт `HaulingSystem.processTick`: перевозимый следует за
    /// перевозчиком; без задачи перевозчика (`TaskComponent` снят)
    /// перевозка прекращается на месте.
    pub(super) fn tick_hauling(&mut self) {
        // Ящик в пути уже снят из хранилища мастерской при подборе
        // (`RoomCrateControl.removeItem`): перевозимый следует за
        // носильщиком по его задаче, а не по записи хранилища. Без
        // задачи носителя ящик остаётся там, где его отпустили.
        let mut crate_moves: Vec<(WorldObjectId, PlanePoint)> = Vec::new();
        for creature in &self.creatures {
            if creature.removed {
                continue;
            }
            if let Some(HaulWork::Crate {
                object,
                phase: HaulPhase::Deliver,
                ..
            }) = creature.haul_work
            {
                crate_moves.push((object, creature.pose.position));
            }
        }
        // `FetchObjectTask` в доставке: предмет следует за носильщиком.
        for creature in &self.creatures {
            if creature.removed {
                continue;
            }
            if let Some(HaulWork::FetchObject {
                object,
                phase: HaulPhase::Deliver,
                ..
            }) = creature.haul_work
            {
                crate_moves.push((object, creature.pose.position));
            }
        }
        for (object, position) in crate_moves {
            if let Some(object) = self.objects.get_mut(object.0).and_then(Option::as_mut) {
                object.position[0] = position[0];
                object.position[2] = position[1];
            }
        }

        let mut corpse_moves: Vec<(usize, PlanePoint)> = Vec::new();
        let mut corpse_drops: Vec<usize> = Vec::new();
        for (index, creature) in self.creatures.iter().enumerate() {
            let Some(hauler) = creature.hauled_by else { continue };
            let valid = self.creatures.get(hauler.0).is_some_and(|hauler_creature| {
                !hauler_creature.removed
                    && (matches!(hauler_creature.haul_work, Some(HaulWork::Corpse { corpse, .. }) if corpse.0 == index)
                        || matches!(hauler_creature.haul_work, Some(HaulWork::Capture { target, .. }) if target.0 == index)
                        || matches!(hauler_creature.haul_work, Some(HaulWork::Rescue { target, .. }) if target.0 == index))
            });
            if valid {
                corpse_moves.push((index, self.creatures[hauler.0].pose.position));
            } else {
                corpse_drops.push(index);
            }
        }
        for index in corpse_drops {
            self.creatures[index].hauled_by = None;
        }
        for (index, position) in corpse_moves {
            self.creatures[index].pose.position = position;
        }
    }

    fn find_crate(&self, object: WorldObjectId) -> Option<(u32, usize)> {
        for (&room_index, storage) in &self.workshops {
            if let Some(slot) = storage.crates.iter().position(|krate| krate.object == object) {
                return Some((room_index, slot));
            }
        }
        None
    }

    fn blueprint_tile(&self, blueprint: BlueprintRef) -> Option<Point> {
        match blueprint {
            BlueprintRef::Trap(index) => self.traps.get(index).and_then(|trap| trap.point),
            BlueprintRef::Door(id) => self.door(id).map(|door| door.point),
        }
    }

    fn blueprint_is_blueprint(&self, blueprint: BlueprintRef) -> bool {
        match blueprint {
            BlueprintRef::Trap(index) => {
                // Снятая ловушка (продана или уничтожена) — не чертёж:
                // в Java сущность удалена, задача доставки становится
                // невалидной.
                self.traps
                    .get(index)
                    .is_some_and(|trap| trap.blueprint && !trap.removed)
            }
            BlueprintRef::Door(id) => self.door(id).is_some_and(|door| door.blueprint),
        }
    }

    /// Исполнение задачи перевозки; `true` — задача завершена или
    /// невалидна (снять её, как `WORK.update` с невалидной задачей).
    fn haul_update(
        &mut self,
        kwd: &KwdFile,
        id: WorldCreatureId,
        work: HaulWork,
        time: f64,
        rng: &mut JavaRandom,
    ) -> bool {
        match work {
            HaulWork::Crate { object, blueprint, phase } => {
                self.haul_crate_update(kwd, id, object, blueprint, phase, time)
            }
            HaulWork::Corpse { corpse, spot, phase } => {
                self.haul_corpse_update(kwd, id, corpse, spot, phase, time, rng)
            }
            HaulWork::Capture { target, spot, phase } => {
                self.haul_capture_update(kwd, id, target, spot, phase, time, rng)
            }
            HaulWork::FetchObject { object, storage, phase } => {
                self.haul_fetch_object_update(kwd, id, object, storage, phase, time, rng)
            }
            HaulWork::Rescue { target, spot, phase } => {
                self.haul_rescue_update(kwd, id, target, spot, phase, time, rng)
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn haul_crate_update(
        &mut self,
        kwd: &KwdFile,
        id: WorldCreatureId,
        object: WorldObjectId,
        blueprint: BlueprintRef,
        phase: HaulPhase,
        time: f64,
    ) -> bool {
        if !self.blueprint_is_blueprint(blueprint) {
            return true;
        }
        let blueprint_tile = self.blueprint_tile(blueprint);
        let Some(blueprint_tile) = blueprint_tile else { return true };
        match phase {
            HaulPhase::Fetch => {
                let Some((room_index, slot)) = self.find_crate(object) else {
                    return true;
                };
                let hauled_by = self.workshops[&room_index].crates[slot].hauled_by;
                if hauled_by.is_some_and(|hauler| hauler != id) {
                    return true;
                }
                let Some(crate_object) =
                    self.object(object).and_then(|object| {
                        position_tile([object.position[0], object.position[2]])
                    })
                else {
                    return true;
                };
                let creature = &self.creatures[id.0];
                let at_target = creature.stopped_or_at_walk_end()
                    && distance_squared(creature.pose.position, center(crate_object)) < 0.5;
                if at_target {
                    // `ArmTrapTask.executeTask`: ящик снимается из хранилища
                    // мастерской (`removeItem` освобождает вместимость),
                    // дальше — доставка к чертежу; в пути ящик ведёт сама
                    // задача носильщика (`HaulingSystem` по `HauledBy`).
                    if let Some(storage) = self.workshops.get_mut(&room_index) {
                        if slot < storage.crates.len() && storage.crates[slot].object == object {
                            storage.crates.remove(slot);
                        }
                    }
                    self.creatures[id.0].haul_work = Some(HaulWork::Crate {
                        object,
                        blueprint,
                        phase: HaulPhase::Deliver,
                    });
                    let order = self.navigate_creature_to_work(
                        kwd,
                        id,
                        center(blueprint_tile),
                        None,
                        Some(blueprint_tile),
                        time,
                    );
                    return order == CreatureOrder::Unreachable;
                }
                if creature.stopped_or_at_walk_end() {
                    // Цель задачи — текущий тайл ящика (Java:
                    // `getTaskLocation` по позиции ящика).
                    let order = self.navigate_creature_to_work(
                        kwd,
                        id,
                        center(crate_object),
                        None,
                        Some(crate_object),
                        time,
                    );
                    return order == CreatureOrder::Unreachable;
                }
                false
            }
            HaulPhase::Deliver => {
                // Ящик уже вне хранилища: несёт его задача этого рабочего.
                let carried = matches!(
                    self.creatures[id.0].haul_work,
                    Some(HaulWork::Crate { object: carried, phase: HaulPhase::Deliver, .. }) if carried == object
                );
                if !carried {
                    return true;
                }
                let creature = &self.creatures[id.0];
                let at_target = creature.stopped_or_at_walk_end()
                    && distance_squared(creature.pose.position, center(blueprint_tile)) < 0.5;
                if !at_target {
                    if creature.stopped_or_at_walk_end() {
                        let order = self.navigate_creature_to_work(
                            kwd,
                            id,
                            center(blueprint_tile),
                            None,
                            Some(blueprint_tile),
                            time,
                        );
                        return order == CreatureOrder::Unreachable;
                    }
                    return false;
                }
                // `DeliverTrapCrateTask.executeTask`: отпустить ящик,
                // вооружить ловушку/дверь, ящик исчезает. Записи в
                // хранилище уже нет — она снята при подборе.
                if object.0 < self.objects.len() {
                    self.objects[object.0] = None;
                }
                match blueprint {
                    BlueprintRef::Trap(index) => {
                        self.set_trap_armed(kwd, index, true);
                    }
                    BlueprintRef::Door(door_id) => {
                        self.build_door(door_id);
                    }
                }
                true
            }
        }
    }

    /// FetchObjectTask: placeable, loose, on the worker's land. The
    /// object's owner does not decide who can collect it.
    fn fetch_object_location(
        &self,
        kwd: &KwdFile,
        worker: WorldCreatureId,
        id: WorldObjectId,
        object: &WorldObject,
    ) -> Option<(Point, u8)> {
        let (tile, owner, priority) = self.fetch_task_source(kwd, id, object)?;
        let creature = &self.creatures[worker.0];
        if creature.owner_id != owner {
            return None;
        }
        if let Some(gold) = object.loose_gold {
            // Java fetches gold even with full/no treasuries, provided that
            // the worker has space and is not already considered full.
            if gold <= 0
                || creature.gold >= creature.max_gold
                || self.too_much_gold(worker)
            {
                return None;
            }
        } else if (object.library_item.is_none() && !self.crate_components.contains_key(&id.0))
            || !self.has_storage_for_object(kwd, object, owner)
        {
            return None;
        }
        Some((tile, priority))
    }

    fn fetch_task_source(
        &self, kwd: &KwdFile, id: WorldObjectId, object: &WorldObject,
    ) -> Option<(Point, u8, u8)> {
        let def = kwd.objects.as_ref()?.get(&object.object_id)?;
        if !def.has_flag(object_flag::PLACEABLE) || self.object_is_stored_in_room(id) {
            return None;
        }
        let tile = position_tile([object.position[0], object.position[2]])?;
        let owner = self.tile(tile.0, tile.1)?.owner_id;
        (owner >= KEEPER1_ID as u8 && self.players.contains(&owner))
            .then_some((tile, owner, def.pick_up_priority))
    }

    /// FetchObjectTask.isPlayerCapacityFull uses the keeper of the
    /// worker, not the previous owner of a loose object.
    fn has_storage_for_object(&self, kwd: &KwdFile, object: &WorldObject, owner: u8) -> bool {
        if let Some(item) = object.library_item {
            return self.libraries.iter().any(|(&room_index, storage)| {
                let Some(room) = self.rooms.get(room_index as usize) else {
                    return false;
                };
                if room.owner_id != owner || room.destroyed {
                    return false;
                }
                let used = match item {
                    super::library::LibraryItem::Special => storage.used_special_capacity(),
                    super::library::LibraryItem::SpellBook { .. } => storage.used_capacity(),
                };
                used < storage.max_capacity()
            });
        }
        self.rooms.iter().enumerate().any(|(room_index, room)| {
            room.room_id == manufacture::WORKSHOP_ROOM_ID
                && room.owner_id == owner
                && !room.destroyed
                && self.workshop_crate_count(room_index as u32)
                    < self.crate_capacity(kwd, room_index as u32)
        })
    }

    /// Предмет уже принят хранилищем комнаты (`Stored` в Java).
    fn object_is_stored_in_room(&self, object: WorldObjectId) -> bool {
        self.find_crate(object).is_some()
            || self.libraries
                .values()
                .any(|storage| storage.stored_objects().any(|stored| stored == object))
    }

    /// `FetchObjectTask.executeTask` (`creaturePicksUp`) и
    /// `CarryObjectToStorageTask.executeTask` (`Room*Control.addItem`):
    /// подобрать предмет и положить его в хранилище своей комнаты.
    #[allow(clippy::too_many_arguments)]
    fn haul_fetch_object_update(
        &mut self,
        kwd: &KwdFile,
        id: WorldCreatureId,
        object: WorldObjectId,
        storage: Option<(u32, Point)>,
        phase: HaulPhase,
        time: f64,
        rng: &mut JavaRandom,
    ) -> bool {
        let Some(definition) = self.object(object).cloned() else {
            return true;
        };
        match phase {
            HaulPhase::Fetch => {
                let Some((tile, _)) = self.fetch_object_location(kwd, id, object, &definition)
                else {
                    return true;
                };
                let creature = &self.creatures[id.0];
                let at_target = creature.stopped_or_at_walk_end()
                    && distance_squared(creature.pose.position, center(tile)) < 0.5;
                if at_target {
                    if definition.loose_gold.is_some() {
                        self.take_gold_from_pile(id, object, tile);
                        return true;
                    }
                    // `CarryObjectToStorageTask.isValid`: у комнаты есть
                    // свободное место на тайле под предмет.
                    let Some((room_index, spot)) =
                        self.storage_spot_for(kwd, &definition, id, rng)
                    else {
                        return true;
                    };
                    self.creatures[id.0].haul_work = Some(HaulWork::FetchObject {
                        object,
                        storage: Some((room_index, spot)),
                        phase: HaulPhase::Deliver,
                    });
                    let order = self.navigate_creature_to_work(
                        kwd,
                        id,
                        center(spot),
                        None,
                        Some(spot),
                        time,
                    );
                    return order == CreatureOrder::Unreachable;
                }
                if creature.stopped_or_at_walk_end() {
                    let order =
                        self.navigate_creature_to_work(kwd, id, center(tile), None, Some(tile), time);
                    return order == CreatureOrder::Unreachable;
                }
                false
            }
            HaulPhase::Deliver => {
                let carried = matches!(
                    self.creatures[id.0].haul_work,
                    Some(HaulWork::FetchObject { object: carried, phase: HaulPhase::Deliver, .. })
                        if carried == object
                );
                if !carried {
                    return true;
                }
                let Some((room_index, spot)) = storage else {
                    return true;
                };
                let creature = &self.creatures[id.0];
                // AbstractRoomTask.isValid: destination may have been lost
                // or filled since assignment. A full stack is not a full
                // room: addItem can still choose another eligible stack.
                if definition.library_item.is_none()
                    && (!self.valid_manufacture_room(room_index, creature.owner_id)
                        || self.workshop_crate_count(room_index) >= self.crate_capacity(kwd, room_index))
                {
                    self.creatures[id.0].stop_navigation();
                    return true;
                }
                let at_target = creature.stopped_or_at_walk_end()
                    && distance_squared(creature.pose.position, center(spot)) < 0.5;
                if !at_target {
                    if creature.stopped_or_at_walk_end() {
                        let order = self.navigate_creature_to_work(
                            kwd, id, center(spot), None, Some(spot), time,
                        );
                        return order == CreatureOrder::Unreachable;
                    }
                    return false;
                }
                self.store_hauled_object(kwd, room_index, object, Some(spot));
                true
            }
        }
    }

    /// `CarryObjectToStorageTask.executeTask` (`Room*Control.addItem`):
    /// книга/спецпредмет — на полку Библиотеки, ящик — в штабель
    /// Мастерской (`RoomCrateControl.addItem`).
    fn store_hauled_object(
        &mut self,
        kwd: &KwdFile,
        room_index: u32,
        object: WorldObjectId,
        spot: Option<Point>,
    ) {
        let Some(definition) = self.object(object) else {
            return;
        };
        if definition.library_item.is_some() {
            self.store_library_item(room_index, object, spot);
            return;
        }
        let Some(component) = self.crate_components.get(&object.0).copied() else {
            return;
        };
        self.store_workshop_crate_at(kwd, room_index, object, component.kind, component.type_id, spot);
    }

    /// TaskManager.assignClosestRoomTask skips an unreachable room's spot
    /// and continues with the next room before it assigns delivery.
    fn storage_spot_for(
        &self,
        kwd: &KwdFile,
        object: &WorldObject,
        worker: WorldCreatureId,
        rng: &mut JavaRandom,
    ) -> Option<(u32, Point)> {
        let creature = self.creature(worker)?;
        let owner = creature.owner_id;
        let start = position_tile(creature.pose.position)?;
        let paths = PathFinder::new(self, kwd, self.walking_agent(kwd, creature));
        if object.library_item.is_none() {
            // Java ranks by the worker's tile. Its pickup radius can
            // permit grabbing a crate from the adjacent tile.
            let mut rooms = BTreeMap::new();
            for (room_index, room) in self.rooms.iter().enumerate() {
                let room_index = room_index as u32;
                if !self.valid_manufacture_room(room_index, owner) {
                    continue;
                }
                let spots = self.free_crate_spots(kwd, room_index);
                if spots.is_empty() {
                    continue;
                }
                let score = room.coordinates.iter().map(|&tile| distance(start, tile))
                    .min().unwrap_or(u32::MAX);
                // Java TreeMap retains the later room on equal distance,
                // before reserved task positions are filtered.
                rooms.insert(score, (room_index, spots));
            }
            for (_, (room_index, spots)) in rooms {
                let spots = self.filter_crate_delivery_spots(kwd, room_index, worker, spots);
                let spot = match spots.as_slice() {
                    [] => continue,
                    [one] => *one, // Utils.getRandomItem(List) does not draw for a singleton.
                    list => list[rng.next_int(list.len() as u32) as usize],
                };
                if paths.is_reachable(start, spot) {
                    return Some((room_index, spot));
                }
            }
            return None;
        }
        let item = object.library_item?;
        let mut best: Option<(u32, u32, Point)> = None;
        let source = position_tile([object.position[0], object.position[2]]);
        for (&room_index, storage) in &self.libraries {
            let room = &self.rooms[room_index as usize];
            if room.owner_id != owner || room.destroyed {
                continue;
            }
            let used = match item {
                super::library::LibraryItem::Special => storage.used_special_capacity(),
                super::library::LibraryItem::SpellBook { .. } => storage.used_capacity(),
            };
            if used >= storage.max_capacity() {
                continue;
            }
            let Some(shelf) = storage.find_shelf(object.position, None) else {
                continue;
            };
            let Some(spot) = storage.shelf_tile(shelf) else {
                continue;
            };
            if !paths.is_reachable(start, spot) {
                continue;
            }
            // `getShortestDistance` до координат комнаты, комната берётся
            // по возрастанию номера при равной дистанции (TreeMap).
            let score = source
                .map(|source| {
                    room.coordinates
                        .iter()
                        .map(|&tile| distance(source, tile))
                        .min()
                        .unwrap_or(u32::MAX)
                })
                .unwrap_or(u32::MAX);
            if best.is_none_or(|(best_score, best_room, _)| {
                (score, room_index) < (best_score, best_room)
            }) {
                best = Some((score, room_index, spot));
            }
        }
        best.map(|(_, room_index, spot)| (room_index, spot))
    }

    #[allow(clippy::too_many_arguments)]
    fn haul_corpse_update(
        &mut self,
        kwd: &KwdFile,
        id: WorldCreatureId,
        corpse: WorldCreatureId,
        spot: Option<Point>,
        phase: HaulPhase,
        time: f64,
        rng: &mut JavaRandom,
    ) -> bool {
        let owner = self.creatures[id.0].owner_id;
        let corpse_state = self.creatures.get(corpse.0).and_then(|creature| {
            (!creature.removed
                && creature.condition == CreatureCondition::Dead
                && creature.dead_body_since.is_some()
                && !self.stored_corpses.contains_key(&corpse))
            .then_some((creature.hauled_by, position_tile(creature.pose.position)))
        });
        let Some((hauled_by, Some(corpse_tile))) = corpse_state else {
            return true;
        };
        match phase {
            HaulPhase::Fetch => {
                if hauled_by.is_some_and(|hauler| hauler != id) {
                    return true;
                }
                let creature = &self.creatures[id.0];
                let at_target = creature.stopped_or_at_walk_end()
                    && distance_squared(creature.pose.position, center(corpse_tile)) < 0.5;
                if at_target {
                    // `FetchCorpseTask.executeTask`:
                    // `assignClosestRoomTask(CORPSE)` + `HauledBy`.
                    let Some(spot) = self.graveyard_spot(kwd, id, owner, rng) else {
                        return true;
                    };
                    self.creatures[corpse.0].hauled_by = Some(id);
                    self.creatures[id.0].haul_work = Some(HaulWork::Corpse {
                        corpse,
                        spot: Some(spot),
                        phase: HaulPhase::Deliver,
                    });
                    let order = self.navigate_creature_to_work(
                        kwd,
                        id,
                        center(spot),
                        None,
                        Some(spot),
                        time,
                    );
                    return order == CreatureOrder::Unreachable;
                }
                if creature.stopped_or_at_walk_end() {
                    let order = self.navigate_creature_to_work(
                        kwd,
                        id,
                        center(corpse_tile),
                        None,
                        Some(corpse_tile),
                        time,
                    );
                    return order == CreatureOrder::Unreachable;
                }
                false
            }
            HaulPhase::Deliver => {
                if hauled_by != Some(id) {
                    return true;
                }
                let Some(spot) = spot else { return true };
                let spot_room = self.tile(spot.0, spot.1).and_then(|tile| tile.room_id);
                // Перепроверка места перед самой доставкой: комната могла
                // измениться, место — занять или переполниться (M5).
                let spot_valid = spot_room.is_some_and(|room_index| {
                    let Some(room) = self.rooms.get(room_index as usize) else {
                        return false;
                    };
                    if room.owner_id != owner
                        || room.destroyed
                        || !super::graveyard::is_graveyard_room(kwd, room)
                        || !room.inside_coordinates().contains(&spot)
                        || self.is_crypt_tile(room, spot)
                    {
                        return false;
                    }
                    let stored = self
                        .stored_corpses
                        .values()
                        .filter(|stored| stored.room_index == room_index)
                        .count() as i32;
                    if stored >= self.corpse_capacity_for_room(room) {
                        return false;
                    }
                    !self.stored_corpses.iter().any(|(other, other_stored)| {
                        *other != corpse
                            && other_stored.room_index == room_index
                            && self
                                .creatures
                                .get(other.0)
                                .and_then(|creature| position_tile(creature.pose.position))
                                == Some(spot)
                    })
                });
                if !spot_valid {
                    self.creatures[corpse.0].hauled_by = None;
                    return true;
                }
                let creature = &self.creatures[id.0];
                let at_target = creature.stopped_or_at_walk_end()
                    && distance_squared(creature.pose.position, center(spot)) < 0.5;
                if at_target {
                    // The death position is not enough to count as storage.
                    if let Some(room) = spot_room {
                        self.store_graveyard_corpse(kwd, corpse, room, spot);
                    }
                    self.creatures[corpse.0].hauled_by = None;
                    return true;
                }
                if creature.stopped_or_at_walk_end() {
                    let order = self.navigate_creature_to_work(
                        kwd,
                        id,
                        center(spot),
                        None,
                        Some(spot),
                        time,
                    );
                    return order == CreatureOrder::Unreachable;
                }
                false
            }
        }
    }

    /// `CaptureEnemyCreatureTask`: цель без сознания на своей земле,
    /// тюрьма не полна; в пути тащит в тюрьму, там — пленник.
    #[allow(clippy::too_many_arguments)]
    fn haul_capture_update(
        &mut self,
        kwd: &KwdFile,
        id: WorldCreatureId,
        target: WorldCreatureId,
        spot: Option<(u32, Point)>,
        phase: HaulPhase,
        time: f64,
        rng: &mut JavaRandom,
    ) -> bool {
        let owner = self.creatures[id.0].owner_id;
        let target_state = self.creatures.get(target.0).and_then(|creature| {
            (!creature.removed
                && creature.condition == CreatureCondition::Unconscious
                && creature.hauled_by.is_none_or(|hauler| hauler == id))
            .then_some((
                creature.hauled_by,
                creature.imprisoned,
                position_tile(creature.pose.position),
            ))
        });
        let Some((hauled_by, imprisoned, Some(target_tile))) = target_state else {
            return true;
        };
        if imprisoned {
            return true;
        }
        // Цель должна лежать на земле рабочего.
        if self.tile(target_tile.0, target_tile.1).is_none_or(|t| t.owner_id != owner) {
            return true;
        }
        match phase {
            HaulPhase::Fetch => {
                let creature = &self.creatures[id.0];
                let at_target = creature.stopped_or_at_walk_end()
                    && distance_squared(creature.pose.position, center(target_tile)) < 0.5;
                if at_target {
                    let Some(spot) = self.prison_spot(kwd, id, owner, rng) else {
                        return true;
                    };
                    self.creatures[target.0].hauled_by = Some(id);
                    self.creatures[id.0].haul_work = Some(HaulWork::Capture {
                        target,
                        spot: Some(spot),
                        phase: HaulPhase::Deliver,
                    });
                    // CaptureEnemyCreatureTask.executeTask только назначает перенос.
                    // Новый путь строит WORK.update следующего такта, после
                    // проверки, что тюрьма всё ещё открыта.
                    return false;
                }
                if creature.stopped_or_at_walk_end() {
                    let order = self.navigate_creature_to_work(
                        kwd,
                        id,
                        center(target_tile),
                        None,
                        None,
                        time,
                    );
                    return order == CreatureOrder::Unreachable;
                }
                false
            }
            HaulPhase::Deliver => {
                if hauled_by != Some(id) {
                    return true;
                }
                let Some((room_index, spot)) = spot else { return true };
                // Перепроверка тюрьмы перед вселением (M5): пока рабочий
                // нёс врага, тюрьму могли закрыть или заполнить. Тогда
                // враг отпускается на месте (без сознания, как был) и
                // задача прерывается тем же путём, что и невалидная.
                let prison_valid = self.rooms.get(room_index as usize).is_some_and(|room| {
                    room.owner_id == owner
                        && !room.destroyed
                        && Self::is_prison_room(kwd, room)
                }) && self.prison_open(room_index)
                    && !self.prison_is_full(room_index);
                if !prison_valid {
                    self.creatures[target.0].hauled_by = None;
                    return true;
                }
                let creature = &self.creatures[id.0];
                let at_target = creature.stopped_or_at_walk_end()
                    && distance_squared(creature.pose.position, center(spot)) < 0.5;
                if at_target {
                    self.store_prisoner_worker_capture(kwd, room_index, target, spot);
                    return true;
                }
                if creature.stopped_or_at_walk_end() {
                    let order = self.navigate_creature_to_work(
                        kwd,
                        id,
                        center(spot),
                        None,
                        None, // CarryEnemyCreatureToPrison не поворачивается к тайлу
                        time,
                    );
                    return order == CreatureOrder::Unreachable;
                }
                false
            }
        }
    }

    /// `RescueCreatureTask` + `CarryCreatureToLairTask`: своё существо
    /// без сознания на своей земле — рабочего разбудить на месте,
    /// остальных унести в логово (там спит или просыпается).
    #[allow(clippy::too_many_arguments)]
    fn haul_rescue_update(
        &mut self,
        kwd: &KwdFile,
        id: WorldCreatureId,
        target: WorldCreatureId,
        spot: Option<Point>,
        phase: HaulPhase,
        time: f64,
        rng: &mut JavaRandom,
    ) -> bool {
        let owner = self.creatures[id.0].owner_id;
        let target_state = self.creatures.get(target.0).and_then(|creature| {
            (!creature.removed
                && creature.condition == CreatureCondition::Unconscious
                && creature.recuperating.is_none()
                && creature.hauled_by.is_none_or(|hauler| hauler == id))
            .then_some((
                creature.hauled_by,
                creature.worker,
                position_tile(creature.pose.position),
            ))
        });
        let Some((hauled_by, target_worker, Some(target_tile))) = target_state else {
            return true;
        };
        if self.tile(target_tile.0, target_tile.1).is_none_or(|t| t.owner_id != owner) {
            return true;
        }
        match phase {
            HaulPhase::Fetch => {
                let creature = &self.creatures[id.0];
                let at_target = creature.stopped_or_at_walk_end()
                    && distance_squared(creature.pose.position, center(target_tile)) < 0.5;
                if at_target {
                    // Рабочий поднимается сам (`wakeUp` + выход из задачи).
                    if target_worker {
                        self.wake_up_creature(target);
                        return true;
                    }
                    let Some(spot) = self.rescue_lair_spot(kwd, target) else {
                        return true;
                    };
                    self.creatures[target.0].hauled_by = Some(id);
                    self.creatures[id.0].haul_work = Some(HaulWork::Rescue {
                        target,
                        spot: Some(spot),
                        phase: HaulPhase::Deliver,
                    });
                    let order = self.navigate_creature_to_work(
                        kwd,
                        id,
                        center(spot),
                        None,
                        Some(spot),
                        time,
                    );
                    return order == CreatureOrder::Unreachable;
                }
                if creature.stopped_or_at_walk_end() {
                    let order = self.navigate_creature_to_work(
                        kwd,
                        id,
                        center(target_tile),
                        None,
                        Some(target_tile),
                        time,
                    );
                    return order == CreatureOrder::Unreachable;
                }
                false
            }
            HaulPhase::Deliver => {
                if hauled_by != Some(id) {
                    return true;
                }
                let Some(spot) = spot else { return true };
                let creature = &self.creatures[id.0];
                let at_target = creature.stopped_or_at_walk_end()
                    && distance_squared(creature.pose.position, center(spot)) < 0.5;
                if !at_target {
                    if creature.stopped_or_at_walk_end() {
                        let order = self.navigate_creature_to_work(
                            kwd,
                            id,
                            center(spot),
                            None,
                            Some(spot),
                            time,
                        );
                        return order == CreatureOrder::Unreachable;
                    }
                    return false;
                }
                self.creatures[target.0].hauled_by = None;
                // `CarryCreatureToLairTask.executeTask`: со своим
                // логовом — спать на кровати, без — проснуться здесь.
                let has_lair = self.lair_location(target).is_some();
                if has_lair {
                    self.creatures[target.0].condition = CreatureCondition::Mobile;
                    self.creatures[target.0].unconscious_since = None;
                    if let Some(def) = kwd
                        .creatures
                        .as_ref()
                        .and_then(|defs| defs.get(&self.creatures[target.0].creature_id))
                        .cloned()
                    {
                        self.sleep(kwd, target, &def, time, rng);
                    }
                } else {
                    self.wake_up_creature(target);
                }
                true
            }
        }
    }

    /// Свободное место Кладбища для рабочего (`assignClosestRoomTask`
    /// для `CORPSE`): ближайшая комната с местом, случайный свободный
    /// достижимый внутренний тайл.
    fn graveyard_spot(
        &self,
        kwd: &KwdFile,
        id: WorldCreatureId,
        owner: u8,
        rng: &mut JavaRandom,
    ) -> Option<Point> {
        let creature = self.creature(id)?;
        let start = position_tile(creature.pose.position)?;
        let pathfinder = PathFinder::new(self, kwd, self.creature_agent(kwd, creature));
        let mut rooms: BTreeMap<u32, u32> = BTreeMap::new();
        for (index, room) in self.rooms.iter().enumerate() {
            if room.owner_id != owner
                || room.destroyed
                || !super::graveyard::is_graveyard_room(kwd, room)
            {
                continue;
            }
            let stored = self
                .stored_corpses
                .values()
                .filter(|stored| stored.room_index == index as u32)
                .count() as i32;
            if stored >= self.corpse_capacity_for_room(room) {
                continue;
            }
            if let Some(nearest) = room.coordinates.iter().map(|&t| distance(start, t)).min() {
                rooms.insert(nearest, index as u32);
            }
        }
        for index in rooms.into_values() {
            let room = &self.rooms[index as usize];
            let occupied: Vec<Point> = self
                .stored_corpses
                .iter()
                .filter(|(_, stored)| stored.room_index == index)
                .filter_map(|(corpse_id, _)| {
                    self.creatures
                        .get(corpse_id.0)
                        .and_then(|creature| position_tile(creature.pose.position))
                })
                .collect();
            let spots: Vec<Point> = room
                .inside_coordinates()
                .into_iter()
                .filter(|tile| {
                    !occupied.contains(tile)
                        && !self.is_crypt_tile(room, *tile)
                        && pathfinder.is_reachable(start, *tile)
                })
                .collect();
            if spots.is_empty() {
                continue;
            }
            let chosen = spots[rng.next_int(spots.len() as u32) as usize];
            return Some(chosen);
        }
        None
    }

    /// Перевозки, доступные безработному рабочему: `updateCrateDeliveryTasks`
    /// и задачи `FetchCorpseTask`/`CaptureEnemyCreatureTask`/
    /// `RescueCreatureTask`/`FetchObjectTask`. Кандидаты попадают в общий пул с копанием
    /// (`task_candidates`), где порядок решает
    /// `TaskWorkerPriorityComparator`. Возвращает кандидатов
    /// (очки, задача, тайл) и число просьб `WANTED_PRISONER`.
    fn haul_candidates(
        &self,
        kwd: &KwdFile,
        id: WorldCreatureId,
        start: Point,
    ) -> (Vec<(u32, HaulWork, Point)>, u32) {
        let owner = self.creatures[id.0].owner_id;
        let pathfinder = PathFinder::new(self, kwd, self.creature_agent(kwd, &self.creatures[id.0]));
        let mut candidates: Vec<(u32, HaulWork, Point)> = Vec::new();
        // Each reachable pickup competes in the same pool as terrain jobs.
        for (object, definition) in self.objects() {
            let Some((tile, priority)) = self.fetch_object_location(kwd, id, object, definition) else {
                continue;
            };
            if pathfinder.is_reachable(start, tile) {
                candidates.push((
                    distance(start, tile) + u32::from(priority),
                    HaulWork::FetchObject { object, storage: None, phase: HaulPhase::Fetch },
                    tile,
                ));
            }
        }
        for (work, tile) in self.crate_haul_sources(owner) {
            if pathfinder.is_reachable(start, tile) {
                candidates.push((distance(start, tile) + 100, work, tile));
            }
        }

        // Трупы в Кладбище (`FetchCorpseTask`).
        for (index, creature) in self.creatures.iter().enumerate() {
            if creature.removed
                || creature.condition != CreatureCondition::Dead
                || creature.dead_body_since.is_none()
                || creature.hauled_by.is_some()
                || self.stored_corpses.contains_key(&WorldCreatureId(index))
            {
                continue;
            }
            let Some(def) = kwd
                .creatures
                .as_ref()
                .and_then(|defs| defs.get(&creature.creature_id))
            else {
                continue;
            };
            if !def.has_flag(ok_assets::kwd::creatures::creature_flag::GENERATE_DEAD_BODY) {
                continue;
            }
            let Some(tile) = position_tile(creature.pose.position) else { continue };
            if self.tile(tile.0, tile.1).is_none_or(|t| t.owner_id != owner) {
                continue;
            }
            if !pathfinder.is_reachable(start, tile) {
                continue;
            }
            candidates.push((
                distance(start, tile) + 100,
                HaulWork::Corpse {
                    corpse: WorldCreatureId(index),
                    spot: None,
                    phase: HaulPhase::Fetch,
                },
                tile,
            ));
        }

        // Захват врагов и спасение своих (`CaptureEnemyCreatureTask` /
        // `RescueCreatureTask`, приоритет очереди 100).
        // Просьбы PRISONER возвращает вызывающему: итератор держит
        // `&self.creatures`, `publish_room_wanted` требует `&mut self`.
        let mut prisoner_requests = 0u32;
        for (index, creature) in self.creatures.iter().enumerate() {
            if creature.removed
                || creature.condition != CreatureCondition::Unconscious
                || creature.hauled_by.is_some()
            {
                continue;
            }
            let Some(tile) = position_tile(creature.pose.position) else { continue };
            if self.tile(tile.0, tile.1).is_none_or(|t| t.owner_id != owner) {
                continue;
            }
            if !pathfinder.is_reachable(start, tile) {
                continue;
            }
            let target = WorldCreatureId(index);
            if creature.owner_id == owner {
                if creature.recuperating.is_some()
                    || self.rescue_lair_spot(kwd, target).is_none()
                {
                    continue;
                }
                candidates.push((
                    distance(start, tile) + 100,
                    HaulWork::Rescue { target, spot: None, phase: HaulPhase::Fetch },
                    tile,
                ));
            } else if self
                .keeper(owner)
                .is_some_and(|keeper| keeper.is_enemy(i16::from(creature.owner_id)))
                && self.room_type_count(owner, 11) == 0
            {
                // `assignClosestRoomTask(PRISONER)`: Тюрем нет — просьба.
                prisoner_requests += 1;
            } else if self
                .keeper(owner)
                .is_some_and(|keeper| keeper.is_enemy(i16::from(creature.owner_id)))
                && self.any_prison_has_room(kwd, owner)
                && !(self.keeper_ai_attrs.contains_key(&owner)
                    && creature.no_prisoner_mask
                        & super::keeper_ai_battles::no_prisoner_bit(owner)
                        != 0)
            {
                candidates.push((
                    distance(start, tile) + 100,
                    HaulWork::Capture { target, spot: None, phase: HaulPhase::Fetch },
                    tile,
                ));
            }
        }
        (candidates, prisoner_requests)
    }

    fn crate_haul_sources(&self, owner: u8) -> Vec<(HaulWork, Point)> {
        // Ящики к чертежам (`TrapDeliveries.next` по видам).
        let under_way_objects: Vec<WorldObjectId> = self
            .creatures
            .iter()
            .filter_map(|creature| match creature.haul_work {
                Some(HaulWork::Crate { object, .. }) => Some(object),
                _ => None,
            })
            .collect();
        let under_way_blueprints: Vec<BlueprintRef> = self
            .creatures
            .iter()
            .filter_map(|creature| match creature.haul_work {
                Some(HaulWork::Crate { blueprint, .. }) => Some(blueprint),
                _ => None,
            })
            .collect();
        let mut promised: Vec<WorldObjectId> = Vec::new();
        let mut deliver = |blueprints: &[(BlueprintRef, i16)],
                           crates: &[(WorldObjectId, i16, Point)],
                           sources: &mut Vec<(HaulWork, Point)>| {
            for &(blueprint, type_id) in blueprints {
                if under_way_blueprints.contains(&blueprint) {
                    continue;
                }
                for &(object, crate_type, crate_tile) in crates {
                    if crate_type == type_id
                        && !promised.contains(&object)
                        && !under_way_objects.contains(&object)
                    {
                        promised.push(object);
                        sources.push((HaulWork::Crate {
                            object, blueprint, phase: HaulPhase::Fetch,
                        }, crate_tile));
                        break;
                    }
                }
            }
        };
        let trap_blueprints: Vec<(BlueprintRef, i16)> = self
            .traps
            .iter()
            .enumerate()
            .filter(|(_, trap)| trap.blueprint && trap.owner_id == owner)
            .map(|(index, trap)| (BlueprintRef::Trap(index), i16::from(trap.trap_id)))
            .collect();
        let door_blueprints: Vec<(BlueprintRef, i16)> = self
            .door_entries()
            .filter(|(_, door)| door.blueprint && door.owner_id == owner)
            .map(|(door_id, door)| (BlueprintRef::Door(door_id), i16::from(door.door_id)))
            .collect();
        let mut trap_crates: Vec<(WorldObjectId, i16, Point)> = Vec::new();
        let mut door_crates: Vec<(WorldObjectId, i16, Point)> = Vec::new();
        for (&room_index, storage) in &self.workshops {
            let Some(room) = self.rooms.get(room_index as usize) else { continue };
            if room.owner_id != owner || room.destroyed {
                continue;
            }
            for krate in &storage.crates {
                if krate.hauled_by.is_some() {
                    continue;
                }
                let Some(object) = self.object(krate.object) else { continue };
                let Some(tile) = position_tile([object.position[0], object.position[2]]) else {
                    continue;
                };
                match krate.kind {
                    ResearchableType::Trap => trap_crates.push((krate.object, krate.type_id, tile)),
                    ResearchableType::Door => door_crates.push((krate.object, krate.type_id, tile)),
                    _ => {}
                }
            }
        }
        let mut sources = Vec::new();
        deliver(&trap_blueprints, &trap_crates, &mut sources);
        deliver(&door_blueprints, &door_crates, &mut sources);
        sources
    }

    /// TaskManager registers tasks on entity additions, not when a worker
    /// first sees them. Keep scores dynamic but preserve that creation age
    /// across worker/path/room eligibility changes.
    fn sync_haul_task_ages(&mut self, kwd: &KwdFile) {
        let mut owners: Vec<u8> = self.players.iter().copied()
            .filter(|&owner| owner >= KEEPER1_ID as u8).collect();
        owners.sort_unstable();
        let mut keys = Vec::new();
        for (id, creature) in self.creatures() {
            if creature.condition != CreatureCondition::Unconscious || creature.health.is_none() {
                continue;
            }
            for &owner in &owners {
                if owner == creature.owner_id {
                    keys.push((owner, HaulTaskKey::Rescue(id)));
                } else if self.keeper(owner).is_some_and(|keeper| keeper.is_enemy(i16::from(creature.owner_id)))
                    && !(self.keeper_ai_attrs.contains_key(&owner)
                        && creature.no_prisoner_mask & super::keeper_ai_battles::no_prisoner_bit(owner) != 0)
                {
                    keys.push((owner, HaulTaskKey::Capture(id)));
                }
            }
        }
        for (id, creature) in self.creatures() {
            if creature.has_map_position() && creature.condition == CreatureCondition::Dead
                && creature.dead_body_since.is_some()
                && kwd.creatures.as_ref().and_then(|defs| defs.get(&creature.creature_id))
                    .is_some_and(|def| def.has_flag(ok_assets::kwd::creatures::creature_flag::GENERATE_DEAD_BODY))
            {
                keys.extend(owners.iter().map(|&owner| (owner, HaulTaskKey::Corpse(id))));
            }
        }
        for (id, object) in self.objects() {
            if let Some((_, owner, _)) = self.fetch_task_source(kwd, id, object) {
                keys.push((owner, HaulTaskKey::FetchObject(id)));
            }
        }
        for &owner in &owners {
            keys.extend(self.crate_haul_sources(owner).into_iter().map(|(work, _)| (owner, work.creation_key())));
        }
        // A crate being actively collected remains a pending fetch task
        // until completion, so an interruption does not reset its age.
        for (_, creature) in self.creatures() {
            if let Some(work @ HaulWork::Crate { phase: HaulPhase::Fetch, .. }) = creature.haul_work {
                keys.push((creature.owner_id, work.creation_key()));
            }
        }
        let live: HashSet<_> = keys.iter().copied().collect();
        self.dig_tasks.haul_created.retain(|key, _| live.contains(key));
        for (owner, key) in keys {
            self.dig_tasks.push_haul(owner, key);
        }
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use ok_assets::kwd::catalog::{room_flag, Room, TileConstruction};
    use ok_assets::kwd::creatures::{creature_flag, Creature, CreatureAttributes};
    use ok_assets::kwd::terrain::{terrain_flag, Terrain};
    use ok_assets::kwd::things::{thing_creature_flag, CreatureThing, KeeperCreature, Thing};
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

    #[test]
    fn gold_delivery_replaces_the_invalid_task_route_immediately() {
        let kwd = fixture();
        let mut world = World::new(&kwd, &[PLAYER]).unwrap();
        let id = WorldCreatureId(0);
        let old_goal = (5, 3);
        // The old job is no longer valid (another worker finished it); its
        // walking order still exists. WORK.update should redirect the imp now.
        world.creatures[id.0].dig_work = Some(test_work(old_goal));
        assert_eq!(world.navigate_creature_to_work(&kwd, id, center(old_goal), None, Some(old_goal), 0.0),
            CreatureOrder::Moving);
        world.creatures[id.0].gold = GOLD_PER_TILE;
        let mut rng = JavaRandom::new(0);
        world.tick_digger(&kwd, id, 0.1, 1.0 / 30.0, &mut rng);
        let room_goal = world.gold_work_target(id).expect("full imp receives delivery");
        let route = world.creature(id).unwrap().navigation().expect("self-propelled delivery");
        assert_ne!(old_goal, room_goal);
        assert_eq!(route.target, room_goal);
        // AbstractRoomTask inherits isFaceTarget=false.
        assert_eq!(route.face, None);
        assert!(world.creatures[id.0].dig_work.is_none());
    }

    #[test]
    fn full_worker_on_the_way_to_a_valid_job_does_not_get_two_orders() {
        let kwd = fixture();
        let mut world = World::new(&kwd, &[PLAYER]).unwrap();
        let id = WorldCreatureId(0);
        // Dig an edge rock from the open floor immediately south of it.
        let rock = (5, 0);
        let side = (5, 1);
        world.tile_mut(rock.0, rock.1).unwrap().set_selected(true, PLAYER);
        world.creatures[id.0].dig_work = Some(test_work(rock));
        assert_eq!(world.navigate_creature_to_work(&kwd, id, center(side), None, Some(rock), 0.0),
            CreatureOrder::Moving);
        world.creatures[id.0].gold = GOLD_PER_TILE;
        let mut rng = JavaRandom::new(0);
        world.tick_digger(&kwd, id, 0.1, 1.0 / 30.0, &mut rng);
        assert!(world.gold_work_target(id).is_none());
        assert_eq!(world.creatures[id.0].dig_work.unwrap().tile, rock);
        assert_eq!(world.creature(id).unwrap().navigation().unwrap().target, side);
    }

    // AbstractRoomTask.isValid checks the same room instance and its owner
    // every tick, not only at assignment. A captured destination is not a bank.
    #[test]
    fn carried_gold_is_not_deposited_in_a_captured_destination() {
        let kwd = fixture();
        let mut world = World::new(&kwd, &[PLAYER, PLAYER + 1]).unwrap();
        let id = WorldCreatureId(0);
        world.creatures[id.0].gold = GOLD_PER_TILE;
        let mut rng = JavaRandom::new(0);
        world.tick_digger(&kwd, id, 0.0, 1.0 / 30.0, &mut rng);
        let (x, y) = world.gold_work_target(id).expect("initial delivery");
        let room = world.tile(x, y).unwrap().room_id.unwrap();
        world.transfer_room(&kwd, room, PLAYER + 1);
        world.creatures[id.0].pose.position = center((x, y));
        world.creatures[id.0].stop_navigation();

        world.tick_digger(&kwd, id, 1.0 / 30.0, 1.0 / 30.0, &mut rng);
        assert_eq!(world.creatures[id.0].gold, GOLD_PER_TILE);
        assert!(world.gold_work_target(id).is_none());
        assert_eq!(world.treasury(room).unwrap().used_capacity(), 0);
        assert_eq!(world.keeper(PLAYER).unwrap().gold_mined(), 0);
    }

    /// Java `TaskManager.assignGoldToTreasuryTask`: при полной вместимости
    /// игрока задача не выдаётся, рабочий золото держит при себе и заново
    /// берётся за работу, а хранитель получает `RoomWanted(GOLD)`
    /// (субъект — тип комнаты Сокровищницы, 1).
    #[test]
    fn full_treasury_holds_gold_and_publishes_room_wanted() {
        use crate::world::GameEventType;

        let kwd = fixture();
        let mut world = World::new(&kwd, &[PLAYER]).expect("world");
        let id = WorldCreatureId(0);
        // Сокровищница 2×1 по 1000: заполнена целиком — `keeper.gold() ==
        // gold_max`, как `PlayerGoldControl.isFullCapacity` в Java.
        assert_eq!(world.add_gold(&kwd, PLAYER, None, 2 * GOLD_PER_TILE), 0);
        world.creatures[id.0].gold = GOLD_PER_TILE - WORKER_FULL_GOLD_MARGIN + 10;
        let carried = world.creatures[id.0].gold;
        world.take_game_events();
        let mut rng = JavaRandom::new(0);

        let _ = world.tick_digger(&kwd, id, 0.0, 1.0 / 30.0, &mut rng);

        assert!(world.gold_work_target(id).is_none());
        assert_eq!(world.creatures[id.0].gold, carried);
        let events = world.take_game_events();
        assert!(
            events.iter().any(|event| {
                event.event_type == GameEventType::RoomWanted && event.subject_id == 1
            }),
            "expected RoomWanted(GOLD) event, got {events:?}"
        );
    }

    /// Java `assignClosestRoomTask` пропускает комнаты, до которых
    /// `navigationService.isReachable` ложно: недостижимый ближайший тайл
    /// Сокровищницы не назначается, и полный рабочий не застревает на
    /// вечной переназначении недостижимой задачи.
    #[test]
    fn unreachable_treasury_is_not_assigned() {
        let mut kwd = fixture();
        // Сокровищница (2,2)-(3,2) обнесена скалой со всех сторон.
        for &(x, y) in &[(1, 2), (4, 2), (2, 1), (3, 1), (2, 3), (3, 3)] {
            kwd.map.as_mut().unwrap().tiles[y * 7 + x].terrain_id = ROCK;
        }
        let mut world = World::new(&kwd, &[PLAYER]).expect("world");
        let id = WorldCreatureId(0);
        world.creatures[id.0].gold = GOLD_PER_TILE - WORKER_FULL_GOLD_MARGIN + 10;
        let carried = world.creatures[id.0].gold;
        let mut rng = JavaRandom::new(0);

        let _ = world.tick_digger(&kwd, id, 0.0, 1.0 / 30.0, &mut rng);

        assert!(world.gold_work_target(id).is_none());
        assert_eq!(world.creatures[id.0].gold, carried);
    }

    /// Добыча золотой жилы (`DigTileTask.executeTask` →
    /// `creature.addGold(damageTile(...))`): удар освобождает золото
    /// пропорционально здоровью жилы, рабочий уносит до `max_gold`, а
    /// излишек падает кучей у ног (`give_mined_gold`).
    #[test]
    fn mining_gold_seam_carries_to_max_and_drops_excess_pile() {
        const GOLD_ROCK: u8 = 4;
        let mut kwd = fixture();
        let mut gold_rock = terrain(GOLD_ROCK, terrain_flag::SOLID);
        gold_rock.gold_value = 1000;
        gold_rock.destroyed_type_terrain_id = ROCK;
        kwd.terrain_tiles.as_mut().unwrap().insert(GOLD_ROCK, gold_rock);
        kwd.map.as_mut().unwrap().tiles[7 + 2].terrain_id = GOLD_ROCK;
        // 2400/30 = 80 здоровья за удар при полной эффективности.
        set_var(&mut kwd, MiscType::MineGoldHealth, -2400);
        let mut world = World::new(&kwd, &[PLAYER]).expect("world");
        let id = WorldCreatureId(0);
        world.creatures[id.0].gold = 900;
        let mut rng = JavaRandom::new(0);

        let released = world.damage_tile(&kwd, 2, 1, PLAYER);
        assert_eq!(released, 800);
        assert_eq!(world.tile(2, 1).unwrap().gold, 200);
        world.give_mined_gold(&kwd, id, released, &mut rng);

        // Унесено 100 до предела 1000, излишек 700 — куча на тайле рабочего.
        assert_eq!(world.creatures[id.0].gold, 1000);
        let piles: Vec<i32> = world
            .objects()
            .filter_map(|(_, object)| object.loose_gold)
            .collect();
        assert_eq!(piles, vec![700]);
        let pile_point = world
            .objects()
            .filter_map(|(_, object)| {
                object.loose_gold?;
                crate::movement::position_tile([object.position[0], object.position[2]])
            })
            .next();
        assert_eq!(pile_point, Some((1, 1)));
    }

    #[test]
    fn repair_wall_priority_matches_dig_and_precedes_ordinary_claim() {
        assert_eq!(task_priority(WorkKind::RepairWall), task_priority(WorkKind::Dig));
        assert_eq!(task_priority(WorkKind::RepairWall), 10);
        assert!(task_priority(WorkKind::RepairWall) < task_priority(WorkKind::Claim));
    }

    #[test]
    fn full_gold_side_blocks_mining_but_not_repair_or_reinforcement() {
        let mut kwd = fixture();
        set_var(&mut kwd, MiscType::MaxGoldPileOutsideTreasury, 10);
        let mut world = World::new(&kwd, &[PLAYER]).unwrap();
        let worker = WorldCreatureId(0);
        let side = (1, 1);
        let wall = (1, 0);
        world.add_loose_gold_pile_new(side, 31, 0);
        world.begin_gold_lookup_tick();
        assert!(world.full_dig_side(side));
        assert_eq!(world.work_target(&kwd, worker, side, wall, WorkKind::Dig), None);
        for kind in [WorkKind::ClaimWall, WorkKind::RepairWall] {
            assert_eq!(world.work_target(&kwd, worker, side, wall, kind), Some(side));
        }
    }

    #[test]
    fn inaccessible_claim_target_is_not_replaced_by_an_accessible_neighbour() {
        use ok_assets::kwd::catalog2::{door_flag, Door};

        let mut kwd = fixture();
        let terrain = kwd.terrain_tiles.as_mut().unwrap();
        terrain.get_mut(&FLOOR).unwrap().flags |= terrain_flag::ATTACKABLE;
        terrain.get_mut(&TREASURY).unwrap().flags |= terrain_flag::ATTACKABLE;
        kwd.doors = Some([(1, Door {
            door_id: 1,
            health: 100,
            flags: door_flag::IS_BARRICADE,
            ..Door::default()
        })].into());

        for (target, kind) in [((2, 1), WorkKind::Claim), ((2, 2), WorkKind::ClaimRoom)] {
            let mut world = World::new(&kwd, &[PLAYER]).unwrap();
            let id = WorldCreatureId(0);
            let door = world.add_door_blueprint(&kwd, target, 1, PLAYER).unwrap();
            assert!(world.build_door(door));
            assert!(world.toggle_door_lock(door, PLAYER));
            world.tile_mut(target.0, target.1).unwrap().owner_id = NEUTRAL;
            assert!(task_is_valid(&world, &kwd, target, PLAYER, kind));
            assert!(world.dig_target(&kwd, id, (1, 1), target, false).is_some());
            assert_eq!(world.work_target(&kwd, id, (1, 1), target, kind), None);
        }
    }

    #[test]
    fn initial_scan_queues_floor_wall_repair_and_room_in_map_order() {
        const DIRT: u8 = 4;
        const WALL: u8 = 5;
        const DAMAGED: u8 = 6;

        let mut kwd = fixture();
        let mut dirt = terrain(DIRT, 0);
        dirt.max_health_type_terrain_id = FLOOR;
        let mut wall = terrain(WALL, terrain_flag::SOLID);
        wall.max_health_type_terrain_id = DAMAGED;
        let mut damaged = terrain(DAMAGED, terrain_flag::SOLID | terrain_flag::OWNABLE);
        damaged.starting_health = 40;
        damaged.max_health_type_terrain_id = DAMAGED;
        let terrains = kwd.terrain_tiles.as_mut().unwrap();
        terrains.get_mut(&ROCK).unwrap().max_health_type_terrain_id = ROCK;
        terrains.get_mut(&TREASURY).unwrap().flags |= terrain_flag::ATTACKABLE;
        terrains.extend([(DIRT, dirt), (WALL, wall), (DAMAGED, damaged)]);

        let map = kwd.map.as_mut().unwrap();
        for (x, y, terrain_id, owner) in [
            (3, 0, FLOOR, PLAYER), // Own approach for the initial wall job.
            (2, 1, DIRT, NEUTRAL),
            (3, 1, WALL, NEUTRAL),
            (4, 1, DAMAGED, PLAYER),
            (2, 2, TREASURY, NEUTRAL),
            (3, 2, TREASURY, NEUTRAL),
            // An authored diggable wall still has no job without a mark.
            (6, 2, ROCK, NEUTRAL),
        ] {
            let tile = &mut map.tiles[y * 7 + x];
            tile.terrain_id = terrain_id;
            tile.player_id = owner;
        }
        kwd.terrain_tiles.as_mut().unwrap().get_mut(&ROCK).unwrap().flags |= terrain_flag::TAGGABLE;

        let world = World::new(&kwd, &[PLAYER]).unwrap();
        let order = |point, kind| {
            let entry = world.dig_tasks.queue.get(&(PLAYER, point)).expect("initial task");
            assert_eq!(entry.kind, kind);
            entry.serial
        };
        assert!(order((2, 1), WorkKind::Claim) < order((3, 1), WorkKind::ClaimWall));
        assert!(order((3, 1), WorkKind::ClaimWall) < order((4, 1), WorkKind::RepairWall));
        assert!(order((4, 1), WorkKind::RepairWall) < order((2, 2), WorkKind::ClaimRoom));
        assert!(!world.dig_tasks.queue.contains_key(&(PLAYER, (6, 2))));
    }

    #[test]
    fn scripted_alliance_gates_floor_and_room_jobs_in_both_directions() {
        use ok_assets::kwd::triggers::{
            action_type, comparison_type, target_type, Trigger, TriggerAction, TriggerCommon,
            TriggerGeneric,
        };
        use ok_assets::kwd::variables::PlayerAlliance;

        const OTHER: u8 = 4;
        let mut kwd = fixture();
        let terrains = kwd.terrain_tiles.as_mut().unwrap();
        for kind in [FLOOR, TREASURY] {
            let terrain = terrains.get_mut(&kind).unwrap();
            terrain.flags |= terrain_flag::ATTACKABLE;
            terrain.max_health_type_terrain_id = kind;
        }
        for (x, y, player) in [
            (2, 1, OTHER),
            (2, 2, OTHER),
            (3, 2, OTHER),
            (5, 1, NEUTRAL),
        ] {
            kwd.map.as_mut().unwrap().tiles[y * 7 + x].player_id = player;
        }

        let at = |id, next, child, second| {
            Trigger::Generic(TriggerGeneric {
                trigger_type: target_type::LEVEL_TIME,
                comparison: Some(comparison_type::EQUAL_TO),
                common: TriggerCommon {
                    id,
                    id_next: next,
                    id_child: child,
                    repeat_times: 1,
                    data: [("value".into(), second)].into_iter().collect(),
                },
            })
        };
        let alliance = |id, available| {
            Trigger::Action(TriggerAction {
                action_type: action_type::SET_ALLIANCE,
                common: TriggerCommon {
                    id,
                    id_next: 0,
                    id_child: 0,
                    repeat_times: crate::triggers_logic::REPEAT_ALWAYS,
                    data: [
                        ("playerOneId".into(), u32::from(PLAYER)),
                        ("playerTwoId".into(), u32::from(OTHER)),
                        ("available".into(), available),
                    ]
                    .into_iter()
                    .collect(),
                },
            })
        };
        kwd.level.as_mut().unwrap().trigger_id = 1;
        kwd.triggers = Some(vec![at(1, 3, 2, 0), alliance(2, 0), at(3, 0, 4, 5), alliance(4, 1)]);

        let assert_claims = |kwd: &KwdFile, world: &World, allowed: bool| {
            for (player, point, kind) in [
                (PLAYER, (2, 1), WorkKind::Claim),
                (PLAYER, (2, 2), WorkKind::ClaimRoom),
                (OTHER, (1, 1), WorkKind::Claim),
            ] {
                let (x, y) = point;
                assert_eq!(world.is_claimable(kwd, x, y, player), allowed);
                assert_eq!(
                    world.dig_tasks.queue.get(&(player, point)).map(|work| work.kind),
                    allowed.then_some(kind),
                );
            }
        };

        let mut scenario = kwd;
        for initially_allied in [false, true] {
            scenario.vars.player_alliances.clear();
            if initially_allied {
                scenario.vars.player_alliances.push(PlayerAlliance {
                    player_id_one: i32::from(PLAYER),
                    player_id_two: i32::from(OTHER),
                    unknown1: 0,
                });
            }
            let mut world = World::new(&scenario, &[PLAYER, OTHER, NEUTRAL]).unwrap();
            assert_claims(&scenario, &world, !initially_allied);
            let neutral = (PLAYER, (5, 1));
            let neutral_serial = world.dig_tasks.queue.get(&neutral).unwrap().serial;

            let worker = WorldCreatureId(0);
            let mut rng = JavaRandom::new(0);
            let tpf = 1.0 / 30.0;
            if !initially_allied {
                let request = world.tick_digger(&scenario, worker, 0.0, tpf, &mut rng).unwrap();
                world.assign_diggers(&scenario, vec![(worker, request)], 0.0, &mut rng);
                assert_eq!(world.creatures[worker.0].dig_work.unwrap().tile, (2, 1));
            }

            let mut scripts = crate::TriggerSystem::new();
            for _ in 0..2 {
                scripts.tick(&scenario, &mut world, 0.0, tpf);
            }
            assert_claims(&scenario, &world, false);
            let _ = world.tick_digger(&scenario, worker, 0.1, tpf, &mut rng);
            assert!(world.creatures[worker.0].dig_work.is_none());
            assert_eq!(world.tile(2, 1).unwrap().owner_id, OTHER);

            for _ in 0..2 {
                scripts.tick(&scenario, &mut world, 5.0, tpf);
            }
            assert_claims(&scenario, &world, true);
            assert_eq!(world.dig_tasks.queue.get(&neutral).unwrap().serial, neutral_serial);
        }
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
        let mut rng = JavaRandom::new(0);

        // No selection, dirty tile, or explicit queue refresh after load.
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

    /// Копание скалы (`DigTileTask` → `MapController.damageTile`):
    /// разрушенный тайл становится ничейной землёй (`changeTerrain`
    /// прежнего владельца сбрасывает: у земли нет OWNABLE), и только
    /// отдельная `ClaimTileTask` лечит её до полного здоровья, после
    /// чего тайл становится своим. Захват земли идёт не мгновенно:
    /// первое применение — со второго такта на задаче, конверсия —
    /// лишь при полном здоровье, а потом рабочий доигрывает виток
    /// анимации захвата (`stored = -loopEnd` в Java).
    #[test]
    fn digging_rock_leaves_neutral_dirt_then_imp_claims_it() {
        use ok_assets::kwd::art::{ArtResource, ArtResourceType};

        const DIRT: u8 = 4;
        let mut kwd = fixture();
        let mut dirt = terrain(DIRT, 0);
        dirt.starting_health = 10;
        dirt.max_health = 100;
        dirt.max_health_type_terrain_id = FLOOR;
        if let Some(terrains) = kwd.terrain_tiles.as_mut() {
            terrains.insert(DIRT, dirt);
            let rock = terrains.get_mut(&ROCK).unwrap();
            rock.flags |= terrain_flag::TAGGABLE;
            rock.destroyed_type_terrain_id = DIRT;
        }
        let tile = &mut kwd.map.as_mut().unwrap().tiles[7 + 2];
        tile.terrain_id = ROCK;
        tile.player_id = NEUTRAL;
        set_var(&mut kwd, MiscType::DigRockHealth, -300_000);
        set_var(&mut kwd, MiscType::ClaimTileHealth, -300);
        // EATING импа (Imp_ClaimFloor): 11 кадров при 20 fps — виток 0.55 с.
        if let Some(worker) = kwd.creatures.as_mut().and_then(|defs| defs.get_mut(&1)) {
            worker.animations.insert(
                animation_type::EATING,
                Some(ArtResource {
                    name: "claim-fixture".into(),
                    flags: 0,
                    type_raw: 0,
                    r#type: Some(ArtResourceType::AnimatingMesh),
                    sometimes_one: 0,
                    start_af: None,
                    end_af: None,
                    unknown_n: None,
                    data: ArtResourceData::AnimatingMesh {
                        frames: 11,
                        fps: 20,
                        start_dist: 0,
                        end_dist: 0,
                    },
                }),
            );
        }
        let mut world = World::new(&kwd, &[PLAYER]).unwrap();
        let id = WorldCreatureId(0);
        world.tile_mut(2, 1).unwrap().set_selected(true, PLAYER);
        world.sync_dig_tasks(&kwd, &[(2, 1)]);
        let mut rng = JavaRandom::new(0);
        let tpf = 1.0 / 30.0;

        let request = world.tick_digger(&kwd, id, 0.0, tpf, &mut rng).expect("work request");
        world.assign_diggers(&kwd, vec![(id, request)], 0.0, &mut rng);
        let work = world.creatures[id.0].dig_work.expect("dig work");
        assert_eq!(work.tile, (2, 1));
        assert_eq!(work.kind, WorkKind::Dig);

        // Один удар сносит скалу: тайл — ничейная земля со стартовым
        // здоровьем, владелец не назначается при копании.
        world.creatures[id.0].pose.position = [f32::from(work.side.0), f32::from(work.side.1)];
        world.creatures[id.0].stop_navigation();
        let _ = world.tick_digger(&kwd, id, tpf as f64, tpf, &mut rng);
        let dug = world.tile(2, 1).unwrap();
        assert_eq!(dug.terrain_id, DIRT);
        assert_eq!(dug.owner_id, NEUTRAL);
        assert_eq!(dug.health, 10);

        // Удар отыгрывается до конца, затем задача снимается (`IDLE.enter`).
        let mut entered_idle = false;
        for tick in 2..62u64 {
            if world.tick_digger(&kwd, id, tick as f64 * f64::from(tpf), tpf, &mut rng).is_some() {
                entered_idle = true;
                break;
            }
        }
        assert!(entered_idle);
        assert!(world.creatures[id.0].dig_work.is_none());

        // Очередь выдаёт `ClaimTileTask`; по Java рабочий встаёт на сам
        // тайл земли, а не рядом с ним. Кэш достижимости, посчитанный
        // до раскопки (тайл был скалой), сбрасываем, как в начале
        // каждого живого такта (`begin_navigation_tick`).
        world.begin_navigation_tick();
        world.assign_diggers(&kwd, vec![(id, WorkRequest::Enter)], 3.0, &mut rng);
        let work = world.creatures[id.0].dig_work.expect("claim work");
        assert_eq!(work.kind, WorkKind::Claim);
        assert_eq!(work.side, (2, 1));
        world.creatures[id.0].pose.position = [2.0, 1.0];
        world.creatures[id.0].stop_navigation();

        // Первый такт на задаче только копит время; второй лечит землю,
        // но конверсии ещё нет: здоровье выросло, но тайл ничейный.
        let _ = world.tick_digger(&kwd, id, 3.0, tpf, &mut rng);
        assert_eq!(world.tile(2, 1).unwrap().health, 10);
        let _ = world.tick_digger(&kwd, id, 3.0 + f64::from(tpf), tpf, &mut rng);
        let claiming = world.tile(2, 1).unwrap();
        assert_eq!(claiming.terrain_id, DIRT);
        assert_eq!(claiming.owner_id, NEUTRAL);
        assert!(claiming.health > 10 && claiming.health < 100, "health {}", claiming.health);

        // Земля долечивается до полного здоровья — и только тогда
        // становится своей; рабочий при этом доигрывает виток анимации.
        let mut converted_at = None;
        for tick in 0..40u64 {
            let time = 3.1 + tick as f64 * f64::from(tpf);
            let _ = world.tick_digger(&kwd, id, time, tpf, &mut rng);
            if world.tile(2, 1).unwrap().terrain_id == FLOOR {
                converted_at = Some(time);
                break;
            }
        }
        assert!(converted_at.is_some(), "dirt never claimed");
        assert_eq!(world.tile(2, 1).unwrap().owner_id, PLAYER);
        let work = world.creatures[id.0].dig_work.expect("loop-out keeps task");
        assert!(work.swing_end < 0.0, "loop-out stored, swing_end {}", work.swing_end);

        // После конца витка анимации задача снимается.
        let mut released = false;
        for tick in 0..40u64 {
            let time = 4.0 + tick as f64 * f64::from(tpf);
            if world.tick_digger(&kwd, id, time, tpf, &mut rng).is_some() {
                released = true;
                break;
            }
        }
        assert!(released);
        assert!(world.creatures[id.0].dig_work.is_none());
    }

    /// Укрепление скалы (`ClaimWallTileTask` → `healTile`): стена
    /// появляется в руках игрока только при полном здоровье скалы;
    /// до этого тайл остаётся ничейной скалой, а первый удар — на
    /// такте после начала работы.
    #[test]
    fn reinforcing_rock_becomes_wall_only_at_full_health() {
        const WALL: u8 = 6;
        const REINFORCEABLE_ROCK: u8 = 7;
        let mut kwd = fixture();
        let mut wall = terrain(WALL, terrain_flag::SOLID | terrain_flag::OWNABLE);
        wall.max_health_type_terrain_id = WALL;
        let mut reinforceable = terrain(REINFORCEABLE_ROCK, terrain_flag::SOLID);
        reinforceable.starting_health = 25;
        reinforceable.max_health_type_terrain_id = WALL;
        let terrains = kwd.terrain_tiles.as_mut().unwrap();
        // The map-wide initial scan must not offer the border rock as a
        // competing reinforcement task. Only the scenario's tile can turn.
        terrains.get_mut(&ROCK).unwrap().max_health_type_terrain_id = ROCK;
        terrains.insert(WALL, wall);
        terrains.insert(REINFORCEABLE_ROCK, reinforceable);
        let tile = &mut kwd.map.as_mut().unwrap().tiles[7 + 2];
        tile.terrain_id = REINFORCEABLE_ROCK;
        tile.player_id = NEUTRAL;
        set_var(&mut kwd, MiscType::ReinforceWallHealth, -300);
        let mut world = World::new(&kwd, &[PLAYER]).unwrap();
        let id = WorldCreatureId(0);
        let mut rng = JavaRandom::new(0);
        let tpf = 1.0 / 30.0;

        let request = world.tick_digger(&kwd, id, 0.0, tpf, &mut rng).expect("work request");
        world.assign_diggers(&kwd, vec![(id, request)], 0.0, &mut rng);
        let work = world.creatures[id.0].dig_work.expect("claim wall work");
        assert_eq!(work.tile, (2, 1));
        assert_eq!(work.kind, WorkKind::ClaimWall);
        world.creatures[id.0].pose.position = [f32::from(work.side.0), f32::from(work.side.1)];
        world.creatures[id.0].stop_navigation();

        // Первый такт на задаче — без удара (`isBlowDue` при нуле ложен).
        let _ = world.tick_digger(&kwd, id, tpf as f64, tpf, &mut rng);
        assert_eq!(world.tile(2, 1).unwrap().health, 25);
        // Первый удар лечит, но скала ещё не стена и не своя.
        let _ = world.tick_digger(&kwd, id, 2.0 * f64::from(tpf), tpf, &mut rng);
        let reinforcing = world.tile(2, 1).unwrap();
        assert_eq!(reinforcing.terrain_id, REINFORCEABLE_ROCK);
        assert_eq!(reinforcing.owner_id, NEUTRAL);
        assert!(reinforcing.health > 25 && reinforcing.health < 100, "health {}", reinforcing.health);

        // Долеченная до полного здоровья скала становится стеной игрока.
        let mut walled = false;
        for tick in 3..63u64 {
            let _ = world.tick_digger(&kwd, id, tick as f64 * f64::from(tpf), tpf, &mut rng);
            if world.tile(2, 1).unwrap().terrain_id == WALL {
                walled = true;
                break;
            }
        }
        assert!(walled, "rock never reinforced into wall");
        let tile = world.tile(2, 1).unwrap();
        assert_eq!(tile.owner_id, PLAYER);
        assert!(tile.is_at_full_health());
    }

    fn haul_kwd() -> KwdFile {
        use ok_assets::kwd::catalog::{room_flag, Room};
        use ok_assets::kwd::catalog2::Trap;
        use ok_assets::kwd::creatures::creature_flag;
        use ok_assets::kwd::things::{thing_creature_flag, TrapThing};
        KwdFile {
            level: Some(LevelInfo { ticks_per_sec: 30, ..LevelInfo::default() }),
            map: Some(GameMap {
                width: 12,
                height: 8,
                tiles: (0..8)
                    .flat_map(|y| {
                        (0..12).map(move |x| Tile {
                            terrain_id: if (1..=3).contains(&x) && (1..=3).contains(&y) {
                                14
                            } else {
                                1
                            },
                            player_id: PLAYER,
                            bridge: BridgeTerrainType::None,
                            unknown: 0,
                        })
                    })
                    .collect(),
            }),
            terrain_tiles: Some(
                [
                    (1, terrain_flag::OWNABLE),
                    (14, terrain_flag::ROOM | terrain_flag::OWNABLE),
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
                    room_id: 14,
                    terrain_id: 14,
                    name: "Graveyard".to_string(),
                    flags: room_flag::SPECIAL_TILES,
                    ..Room::default()
                }]
                .into_iter()
                .map(|room| (room.terrain_id, room))
                .collect(),
            ),
            creatures: Some(
                [
                    (
                        1,
                        Creature {
                            creature_id: 1,
                            flags: creature_flag::IS_WORKER,
                            attributes: CreatureAttributes {
                                width: 0.75,
                                hp: 100,
                                speed: 2.0,
                                ..CreatureAttributes::default()
                            },
                            ..Creature::default()
                        },
                    ),
                    (
                        2,
                        Creature {
                            creature_id: 2,
                            flags: creature_flag::GENERATE_DEAD_BODY,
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
            traps: Some([(1, Trap { trap_id: 1, ..Trap::default() })].into()),
            things: Some(vec![
                Thing::KeeperCreature(KeeperCreature {
                    player_id: PLAYER,
                    base: CreatureThing {
                        creature_id: 1,
                        pos_x: 6,
                        pos_y: 5,
                        level: 1,
                        initial_health: 100,
                        flags: thing_creature_flag::WILL_FIGHT,
                        ..CreatureThing::default()
                    },
                    ..KeeperCreature::default()
                }),
                Thing::KeeperCreature(KeeperCreature {
                    player_id: PLAYER,
                    base: CreatureThing {
                        creature_id: 2,
                        pos_x: 8,
                        pos_y: 6,
                        level: 1,
                        initial_health: 100,
                        flags: thing_creature_flag::WILL_FIGHT,
                        ..CreatureThing::default()
                    },
                    ..KeeperCreature::default()
                }),
                Thing::Trap(TrapThing {
                    pos_x: 9,
                    pos_y: 6,
                    number_of_shots: 0,
                    trap_id: 1,
                    player_id: PLAYER,
                    ..TrapThing::default()
                }),
            ]),
            ..KwdFile::default()
        }
    }

    fn haul_world(kwd: &KwdFile) -> (World, WorldCreatureId) {
        let mut world = World::new(kwd, &[PLAYER]).expect("world");
        // Ящик ловушки в мастерской (2,2): объект + запись хранилища.
        let room_index = world
            .rooms
            .iter()
            .position(|room| room.room_id == 14)
            .expect("graveyard room") as u32;
        let crate_object = world.push_object(super::super::WorldObject {
            object_id: 40,
            owner_id: 0,
            position: [2.0, 1.0, 2.0],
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
        world.workshops.entry(room_index).or_default().crates.push(super::super::WorkshopCrate {
            object: crate_object,
            kind: ResearchableType::Trap,
            type_id: 1,
            hauled_by: None,
        });
        // Труп существа 2 на своей земле (8,6).
        let corpse = WorldCreatureId(1);
        world.creatures[corpse.0].condition = crate::world::CreatureCondition::Dead;
        world.creatures[corpse.0].dead_body_since = Some(0.0);
        world.creatures[corpse.0].health = None;
        (world, WorldCreatureId(0))
    }

    fn haul_fixture() -> (KwdFile, World, WorldCreatureId) {
        let kwd = haul_kwd();
        let (world, worker) = haul_world(&kwd);
        (kwd, world, worker)
    }

    #[test]
    fn worker_delivers_crate_and_arms_trap() {
        let (kwd, mut world, worker) = haul_fixture();
        let mut rng = JavaRandom::new(9);
        world.assign_diggers(&kwd, vec![(worker, WorkRequest::Enter)], 0.0, &mut rng);
        let work = world.creatures[worker.0].haul_work.expect("haul assigned");
        assert!(matches!(work, HaulWork::Crate { phase: HaulPhase::Fetch, .. }));
        // Рабочий у ящика: подбор и фаза доставки.
        let room_index = world
            .rooms
            .iter()
            .position(|room| room.room_id == 14)
            .expect("room") as u32;
        let crate_object = world.workshops[&room_index].crates[0].object;
        world.creatures[worker.0].pose.position = [2.0, 2.0];
        world.creatures[worker.0].stop_navigation();
        let _ = world.tick_digger(&kwd, worker, 0.1, 1.0 / 30.0, &mut rng);
        // Подбор освобождает хранилище мастерской.
        assert!(world.workshops[&room_index].crates.is_empty(), "ящик снят при подборе");
        // Перевозка следует за рабочим.
        world.creatures[worker.0].pose.position = [5.0, 5.0];
        world.tick_hauling();
        assert_eq!(
            world.object(crate_object).expect("crate").position,
            [5.0, 1.0, 5.0]
        );
        // До чертежа: ловушка взведена, ящик исчез.
        world.creatures[worker.0].pose.position = [9.0, 6.0];
        world.creatures[worker.0].stop_navigation();
        let _ = world.tick_digger(&kwd, worker, 0.2, 1.0 / 30.0, &mut rng);
        assert!(world.creatures[worker.0].haul_work.is_none());
        assert!(world.traps.iter().any(|trap| trap.armed && !trap.blueprint));
        assert!(world.object(crate_object).is_none());
        assert!(world.workshops[&room_index].crates.is_empty());
    }

    /// `TaskWorkerPriorityComparator` на кандидатах: ящик ловушки обгоняет
    /// любые очки, стена не обгоняет пол никогда, внутри класса — очки и
    /// дата добавления.
    mod comparator {
        use std::cmp::Ordering;

        use super::*;

        fn queue_candidate(kind: WorkKind, points: u32, serial: u64) -> TaskCandidate {
            TaskCandidate {
                points,
                created: serial,
                creature: WorldCreatureId(0),
                start: (0, 0),
                tile: (1, 1),
                work: CandidateWork::Queue(kind),
            }
        }

        fn crate_candidate(points: u32) -> TaskCandidate {
            TaskCandidate {
                points,
                created: 0,
                creature: WorldCreatureId(0),
                start: (0, 0),
                tile: (1, 1),
                work: CandidateWork::Haul(HaulWork::Crate {
                    object: WorldObjectId(0),
                    blueprint: BlueprintRef::Trap(0),
                    phase: HaulPhase::Fetch,
                }),
            }
        }

        #[test]
        fn trap_crate_beats_any_points() {
            // FETCH_TRAP_CRATE/DELIVER_TRAP_CRATE раньше любых других задач:
            // `TaskWorkerPriorityComparator.java:31-34`, булев класс до очков.
            let far_crate = crate_candidate(10_000);
            let near_dig = queue_candidate(WorkKind::Dig, 0, 0);
            assert_eq!(compare_task_candidates(&far_crate, &near_dig), Ordering::Less);
            assert_eq!(compare_task_candidates(&near_dig, &far_crate), Ordering::Greater);
        }

        #[test]
        fn claim_wall_loses_to_floor_even_76_tiles_closer() {
            // CLAIM_WALL всегда позже всех не-стен
            // (`TaskWorkerPriorityComparator.java:36-43`). Стена в тайле от
            // рабочего (очки 1 + 176) против пола в 81 тайле (81 + 100):
            // прежняя очковая модель давала стене перевес 176 − 100.
            let wall = queue_candidate(WorkKind::ClaimWall, 177, 0);
            let floor = queue_candidate(WorkKind::Claim, 181, 1);
            assert_eq!(compare_task_candidates(&floor, &wall), Ordering::Less);
            assert_eq!(compare_task_candidates(&wall, &floor), Ordering::Greater);
            // Между собой стены сравниваются очками (176 у всех стен).
            let far_wall = queue_candidate(WorkKind::ClaimWall, 377, 5);
            assert_eq!(compare_task_candidates(&wall, &far_wall), Ordering::Less);
        }

        #[test]
        fn points_then_date_added() {
            let near = queue_candidate(WorkKind::Dig, 10, 5);
            let far = queue_candidate(WorkKind::Dig, 20, 0);
            assert_eq!(compare_task_candidates(&near, &far), Ordering::Less);
            // Равные очки — раньше добавленная задача
            // (`TaskWorkerPriorityComparator.java:54`).
            let older = queue_candidate(WorkKind::Dig, 20, 3);
            let newer = queue_candidate(WorkKind::Dig, 20, 9);
            assert_eq!(compare_task_candidates(&older, &newer), Ordering::Less);
        }
    }

    /// Ящик ловушки обгоняет копание: раньше фазы шли по очереди — сначала
    /// всем рабочим задачи копания, потом перевозки; рабочий брал копание,
    /// даже когда висел невзведённый ящик ловушки. В Java один пул
    /// (`processUnemployedWorkers`) и ящик ловушки — булев класс до очков.
    #[test]
    fn worker_takes_trap_crate_while_dig_pending() {
        const DIGGABLE: u8 = 20;
        let mut kwd = haul_kwd();
        // Дигаемая скала в одном тайле от рабочего: очки 1 + 10;
        // ящик ловушки в мастерской (2,2): очки 7 + 100.
        let mut rock = terrain(DIGGABLE, terrain_flag::SOLID | terrain_flag::TAGGABLE);
        rock.starting_health = 10;
        rock.max_health = 10;
        rock.destroyed_type_terrain_id = FLOOR;
        rock.max_health_type_terrain_id = DIGGABLE;
        if let Some(terrains) = kwd.terrain_tiles.as_mut() {
            terrains.insert(DIGGABLE, rock);
        }
        let tile = &mut kwd.map.as_mut().unwrap().tiles[4 * 12 + 6];
        tile.terrain_id = DIGGABLE;
        tile.player_id = NEUTRAL;
        let (mut world, worker) = haul_world(&kwd);
        world
            .tile_mut(6, 4)
            .expect("dig tile")
            .set_selected(true, PLAYER);
        world.sync_dig_tasks(&kwd, &[(6, 4)]);
        let mut rng = JavaRandom::new(9);
        world.assign_diggers(&kwd, vec![(worker, WorkRequest::Enter)], 0.0, &mut rng);
        let work = world.creatures[worker.0].haul_work.expect("crate haul");
        assert!(matches!(
            work,
            HaulWork::Crate {
                blueprint: BlueprintRef::Trap(_),
                phase: HaulPhase::Fetch,
                ..
            }
        ));
        assert!(world.creatures[worker.0].dig_work.is_none());
    }

    #[test]
    fn worker_drags_corpse_to_graveyard() {
        let (kwd, mut world, worker) = haul_fixture();
        // Убираем ловушечный чертёж, чтобы выбирался именно труп.
        world.traps.clear();
        let mut rng = JavaRandom::new(9);
        world.assign_diggers(&kwd, vec![(worker, WorkRequest::Enter)], 0.0, &mut rng);
        let work = world.creatures[worker.0].haul_work.expect("corpse haul assigned");
        assert!(matches!(work, HaulWork::Corpse { phase: HaulPhase::Fetch, .. }));
        let corpse = WorldCreatureId(1);
        world.creatures[worker.0].pose.position = [8.0, 6.0];
        world.creatures[worker.0].stop_navigation();
        let _ = world.tick_digger(&kwd, worker, 0.1, 1.0 / 30.0, &mut rng);
        assert_eq!(world.creatures[corpse.0].hauled_by, Some(worker));
        // Тело следует за рабочим.
        world.creatures[worker.0].pose.position = [4.0, 4.0];
        world.tick_hauling();
        assert_eq!(world.creatures[corpse.0].pose.position, [4.0, 4.0]);
        // До места в Кладбище (единственный внутренний тайл (2,2)).
        world.creatures[worker.0].pose.position = [2.0, 2.0];
        world.creatures[worker.0].stop_navigation();
        world.tick_hauling();
        let _ = world.tick_digger(&kwd, worker, 0.2, 1.0 / 30.0, &mut rng);
        assert!(world.creatures[worker.0].haul_work.is_none());
        assert_eq!(world.creatures[corpse.0].hauled_by, None);
        world.tick_graveyard(&kwd);
        assert!(world.stored_corpses.contains_key(&corpse));
    }

    /// Перепроверка доставки тела (M5): Кладбище заполнено, пока
    /// рабочий нёс тело, — тело отпускается, задача прерывается.
    #[test]
    fn corpse_delivery_aborts_when_graveyard_filled() {
        let (kwd, mut world, worker) = haul_fixture();
        world.traps.clear();
        let mut rng = JavaRandom::new(9);
        world.assign_diggers(&kwd, vec![(worker, WorkRequest::Enter)], 0.0, &mut rng);
        let corpse = WorldCreatureId(1);
        world.creatures[worker.0].pose.position = [8.0, 6.0];
        world.creatures[worker.0].stop_navigation();
        let _ = world.tick_digger(&kwd, worker, 0.1, 1.0 / 30.0, &mut rng);
        assert_eq!(world.creatures[corpse.0].hauled_by, Some(worker));
        // Вместимость 3×3 Кладбища — одно тело, и оно уже занято.
        let room_index = world
            .rooms
            .iter()
            .position(|room| room.room_id == 14)
            .expect("graveyard") as u32;
        world.stored_corpses.insert(
            worker,
            super::super::graveyard::StoredCorpse {
                room_index,
                decompose_value: 0,
            },
        );
        world.creatures[worker.0].pose.position = [2.0, 2.0];
        world.creatures[worker.0].stop_navigation();
        let _ = world.tick_digger(&kwd, worker, 0.2, 1.0 / 30.0, &mut rng);
        assert!(world.creatures[worker.0].haul_work.is_none());
        assert_eq!(world.creatures[corpse.0].hauled_by, None);
        assert!(!world.stored_corpses.contains_key(&corpse));
    }

    /// Фикстура подбора ящика: Мастерская 3×3 (1..=3, 1..=3) игрока
    /// (верстак в центре, (2,2)), рабочий на (6,5); чертежей, трупов
    /// и копания нет — единственная работа — подбор предметов.
    fn crate_fetch_kwd() -> KwdFile {
        KwdFile {
            level: Some(LevelInfo { ticks_per_sec: 30, ..LevelInfo::default() }),
            map: Some(GameMap {
                width: 12,
                height: 8,
                tiles: (0..8)
                    .flat_map(|y| {
                        (0..12).map(move |x| Tile {
                            terrain_id: if (1..=3).contains(&x) && (1..=3).contains(&y) {
                                10
                            } else {
                                1
                            },
                            player_id: PLAYER,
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
                .map(|(id, flags)| {
                    (id, Terrain { terrain_id: id, flags, ..Terrain::default() })
                })
                .collect(),
            ),
            rooms_by_terrain_id: Some(
                [Room {
                    room_id: manufacture::WORKSHOP_ROOM_ID,
                    terrain_id: 10,
                    flags: room_flag::SPECIAL_TILES,
                    objects: [31, 0, 0, 0, 0, 0, 0, 0],
                    ..Room::default()
                }]
                .into_iter()
                .map(|room| (room.terrain_id, room))
                .collect(),
            ),
            objects: Some([
                (1, ok_assets::kwd::catalog::GameObject {
                    object_id: 1,
                    flags: object_flag::OBJECT_TYPE_GOLD | object_flag::PLACEABLE,
                    pick_up_priority: 10,
                    ..Default::default()
                }),
                (40, ok_assets::kwd::catalog::GameObject {
                    object_id: 40,
                    flags: object_flag::PLACEABLE,
                    pick_up_priority: 100,
                    ..Default::default()
                }),
            ].into()),
            creatures: Some(
                [(
                    1,
                    Creature {
                        creature_id: 1,
                        flags: creature_flag::IS_WORKER,
                        attributes: CreatureAttributes {
                            width: 0.75,
                            hp: 100,
                            speed: 2.0,
                            max_gold_held: 100,
                            ..CreatureAttributes::default()
                        },
                        ..Creature::default()
                    },
                )]
                .into(),
            ),
            things: Some(vec![Thing::KeeperCreature(KeeperCreature {
                player_id: PLAYER,
                base: CreatureThing {
                    creature_id: 1,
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
        }
    }

    /// Сброшенный на пол ящик: компонент `Crate` есть, в хранилище
    /// Мастерской записи нет (`ObjectsController.addRoomCrate` без
    /// `addItem` — владелец виден на полу).
    fn drop_crate(world: &mut World, x: f32, z: f32, owner: u8) -> WorldObjectId {
        let id = world.push_object(super::super::WorldObject {
            object_id: 40,
            owner_id: owner,
            position: [x, super::super::FLOOR_HEIGHT, z],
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
        world.crate_components.insert(
            id.0,
            super::super::CrateComponent { kind: ResearchableType::Trap, type_id: 1 },
        );
        id
    }

    #[test]
    fn loose_crate_fetch_skips_the_nearer_isolated_workshop() {
        fetch_uses_reachable_storage_instead_of_nearer_isolated_room(false);
    }

    #[test]
    fn loose_book_fetch_skips_the_nearer_isolated_library() {
        fetch_uses_reachable_storage_instead_of_nearer_isolated_room(true);
    }

    fn fetch_uses_reachable_storage_instead_of_nearer_isolated_room(book: bool) {
        use super::super::library::{LibraryItem, LIBRARY_ROOM_ID, OBJECT_BOOKCASE_ID, OBJECT_SPELL_BOOK_ID};
        let mut kwd = crate_fetch_kwd();
        let mut room_id = manufacture::WORKSHOP_ROOM_ID;
        if book {
            room_id = LIBRARY_ROOM_ID;
            let room = kwd.rooms_by_terrain_id.as_mut().unwrap().get_mut(&10).unwrap();
            room.room_id = room_id;
            room.objects[0] = OBJECT_BOOKCASE_ID;
            kwd.objects.as_mut().unwrap().insert(OBJECT_SPELL_BOOK_ID, ok_assets::kwd::catalog::GameObject {
                object_id: OBJECT_SPELL_BOOK_ID,
                flags: object_flag::PLACEABLE | object_flag::OBJECT_TYPE_SPELL_BOOK,
                ..Default::default()
            });
        }
        let map = kwd.map.as_mut().unwrap();
        for y in 0..map.height {
            for x in 0..map.width {
                let tile = &mut map.tiles[(y * map.width + x) as usize];
                if x == 4 {
                    tile.terrain_id = 20;
                } else if (8..=10).contains(&x) && (4..=6).contains(&y) {
                    tile.terrain_id = 10;
                }
            }
        }
        kwd.terrain_tiles.as_mut().unwrap().insert(20, Terrain {
            terrain_id: 20,
            flags: terrain_flag::SOLID | terrain_flag::IMPENETRABLE,
            ..Terrain::default()
        });
        let mut world = World::new(&kwd, &[PLAYER]).unwrap();
        let worker = WorldCreatureId(0);
        let location = (5, 2);
        let target = drop_crate(&mut world, 5.0, 2.0, PLAYER);
        if book {
            let object = world.objects[target.0].as_mut().unwrap();
            object.object_id = OBJECT_SPELL_BOOK_ID;
            object.library_item = Some(LibraryItem::SpellBook { kind: ResearchableType::Spell, id: 1 });
            world.crate_components.remove(&target.0);
        }
        let place = |x: u16, world: &World| world.rooms.iter().position(|room|
            room.room_id == room_id
                && room.coordinates.iter().any(|&(tx, _)| tx == x)).unwrap() as u32;
        let (near, far) = (place(1, &world), place(8, &world));
        assert_ne!(near, far);
        let location_for = |room| {
            if book {
                let storage = &world.libraries[&room];
                let pos = world.object(target).unwrap().position;
                return storage.find_shelf(pos, None).and_then(|index| storage.shelf_tile(index)).unwrap();
            }
            world.free_crate_spot(&kwd, room).unwrap()
        };
        let (near_spot, far_spot) = (location_for(near), location_for(far));
        let room_score = |room: u32| world.rooms[room as usize].coordinates.iter()
            .map(|&tile| distance(location, tile)).min().unwrap();
        assert!(room_score(near) < room_score(far));
        {
            let creature = world.creature(worker).unwrap();
            let paths = PathFinder::new(&world, &kwd, world.creature_agent(&kwd, creature));
            assert!(!paths.is_reachable(location, near_spot));
            assert!(paths.is_reachable(location, far_spot));
        }
        let mut rng = JavaRandom::new(9);
        world.assign_diggers(&kwd, vec![(worker, WorkRequest::Enter)], 0.0, &mut rng);
        assert!(matches!(world.creatures[worker.0].haul_work,
            Some(HaulWork::FetchObject { object, phase: HaulPhase::Fetch, .. }) if object == target));
        world.creatures[worker.0].pose.position = center(location);
        world.creatures[worker.0].stop_navigation();
        world.tick_digger(&kwd, worker, 0.1, 1.0 / 30.0, &mut rng);
        let Some(HaulWork::FetchObject { object, storage: Some((room, selected)), phase: HaulPhase::Deliver }) =
            world.creatures[worker.0].haul_work else {
                panic!("the worker must choose the reachable second storage room");
            };
        assert_eq!((object, room), (target, far));
        if book {
            assert_eq!(selected, far_spot);
        } else {
            assert!(world.free_crate_spots(&kwd, far).contains(&selected));
        }
        world.creatures[worker.0].pose.position = center(selected);
        world.creatures[worker.0].stop_navigation();
        world.tick_digger(&kwd, worker, 0.2, 1.0 / 30.0, &mut rng);
        if book {
            assert!(world.libraries[&far].stored_objects().any(|id| id == target));
            assert_eq!(world.libraries[&near].stored_objects().count(), 0);
        } else {
            assert_eq!(world.find_crate(target).unwrap().0, far);
            assert_eq!(world.workshop_crate_count(near), 0);
        }
    }

    #[test]
    fn workshop_delivery_excludes_full_stacks_and_honors_valid_destination() {
        let kwd = crate_fetch_kwd();
        let mut world = World::new(&kwd, &[PLAYER]).unwrap();
        let room = world.rooms.iter().position(|room| room.room_id == manufacture::WORKSHOP_ROOM_ID).unwrap() as u32;
        let first = world.free_crate_spot(&kwd, room).unwrap();
        for _ in 0..3 {
            let old = drop_crate(&mut world, 5.0, 5.0, PLAYER);
            world.store_workshop_crate_at(&kwd, room, old, ResearchableType::Trap, 1, Some(first));
            let at = world.object(old).unwrap().position;
            assert_eq!(position_tile([at[0], at[2]]), Some(first));
        }
        assert!(!world.free_crate_spots(&kwd, room).contains(&first));
        let second = world.free_crate_spot(&kwd, room).unwrap();
        let old = drop_crate(&mut world, 5.0, 5.0, PLAYER);
        world.store_workshop_crate_at(&kwd, room, old, ResearchableType::Trap, 1, Some(second));
        let chosen = *world.free_crate_spots(&kwd, room).last().unwrap();
        assert_ne!(chosen, second);
        let carried = drop_crate(&mut world, 5.0, 5.0, PLAYER);
        let worker = WorldCreatureId(0);
        world.creatures[worker.0].pose.position = center(chosen);
        world.creatures[worker.0].haul_work = Some(HaulWork::FetchObject {
            object: carried, storage: Some((room, chosen)), phase: HaulPhase::Deliver,
        });
        let mut rng = JavaRandom::new(9);
        assert!(world.haul_fetch_object_update(&kwd, worker, carried, Some((room, chosen)),
            HaulPhase::Deliver, 0.1, &mut rng));
        let at = world.object(carried).unwrap().position;
        assert_eq!(position_tile([at[0], at[2]]), Some(chosen));
        assert_eq!(world.find_crate(carried).unwrap().0, room);
    }

    #[test]
    fn workshop_delivery_prefers_unreserved_tiles_and_consumes_one_java_list_draw() {
        let kwd = crate_fetch_kwd();
        let mut world = World::new(&kwd, &[PLAYER]).unwrap();
        let room = world.rooms.iter().position(|room| room.room_id == manufacture::WORKSHOP_ROOM_ID).unwrap() as u32;
        let reserved = world.free_crate_spot(&kwd, room).unwrap();
        let first = drop_crate(&mut world, 5.0, 5.0, PLAYER);
        let next = drop_crate(&mut world, 5.0, 5.0, PLAYER);
        let other = world.spawn_creature(&kwd, 1, PLAYER, [6.0, 5.0], 1, crate::world::SpawnKind::Place).unwrap();
        world.creatures[other.0].haul_work = Some(HaulWork::FetchObject {
            object: first, storage: Some((room, reserved)), phase: HaulPhase::Deliver,
        });
        let spots = world.free_crate_spots(&kwd, room).into_iter()
            .filter(|&point| point != reserved).collect::<Vec<_>>();
        assert!(spots.len() > 1);
        let mut rng = JavaRandom::new(9);
        let mut oracle = JavaRandom::new(9);
        let expected = spots[oracle.next_int(spots.len() as u32) as usize];
        assert_eq!(
            world.storage_spot_for(&kwd, world.object(next).unwrap(), WorldCreatureId(0), &mut rng),
            Some((room, expected))
        );
        assert_eq!(rng.next_int(100_000), oracle.next_int(100_000));
    }

    #[test]
    fn crate_delivery_reservation_capacity_includes_other_workers_at_benches() {
        let mut kwd = crate_fetch_kwd();
        let map = kwd.map.as_mut().unwrap();
        for y in 1..=3 {
            for x in 9..=11 {
                map.tiles[(y * map.width + x) as usize].terrain_id = 10;
            }
        }
        let mut world = World::new(&kwd, &[PLAYER]).unwrap();
        let mut workshops = world.rooms.iter().enumerate().filter(|(_, r)| r.room_id == manufacture::WORKSHOP_ROOM_ID);
        let first_room = workshops.next().unwrap().0 as u32;
        let room = workshops.next().unwrap().0 as u32;
        let from = position_tile(world.creatures[0].pose.position).unwrap();
        let score = |index: u32| world.rooms[index as usize].coordinates.iter()
            .map(|&tile| distance(from, tile)).min().unwrap();
        assert_eq!(score(first_room), score(room));
        assert!(world.rooms[room as usize].coordinates.iter().all(|&(x,_)| x >= 9));
        let spots = world.free_crate_spots(&kwd, room);
        let sole = spots[0];
        for (i, &spot) in spots.iter().enumerate() {
            for _ in 0..if i == 0 { 1 } else { 3 } {
                let object = drop_crate(&mut world, 5.0, 5.0, PLAYER);
                world.store_workshop_crate_at(&kwd, room, object, ResearchableType::Trap, 1, Some(spot));
            }
        }
        assert_eq!(world.free_crate_spots(&kwd, room), [sole]);
        assert_eq!(world.crate_capacity(&kwd, room) - world.workshop_crate_count(room), 2);
        let in_transit = drop_crate(&mut world, 5.0, 5.0, PLAYER);
        let prior = world.spawn_creature(&kwd, 1, PLAYER, [5.0, 5.0], 1, crate::world::SpawnKind::Place).unwrap();
        world.creatures[prior.0].haul_work = Some(HaulWork::FetchObject {
            object: in_transit, storage: Some((room, sole)), phase: HaulPhase::Deliver,
        });
        let worker = WorldCreatureId(0);
        assert_eq!(world.crate_delivery_spots(&kwd, room, worker), [sole]);

        let pending = drop_crate(&mut world, 6.0, 5.0, PLAYER);
        let mut rng = JavaRandom::new(9);
        assert_eq!(world.storage_spot_for(&kwd, world.object(pending).unwrap(), worker, &mut rng), Some((room, sole)));
        let bench = world.spawn_creature(&kwd, 1, PLAYER, [10.0, 4.0], 1, crate::world::SpawnKind::Place).unwrap();
        world.creatures[bench.0].manufacture_per_tick = 1;
        assert!(world.assign_manufacture_task(&kwd, bench, &kwd.creatures.as_ref().unwrap()[&1], &mut JavaRandom::new(3)));
        let task = world.creatures[bench.0].manufacture_work.unwrap();
        assert_eq!(task.room_index, room);
        assert_ne!(task.bench_tile, sole);
        assert!(world.crate_delivery_spots(&kwd, room, worker).is_empty());
        assert_eq!(world.storage_spot_for(&kwd, world.object(pending).unwrap(), worker, &mut rng), None,
            "the later room replaced the equal-distance earlier room before reservations filtered it");
        assert_eq!(rng.next_int(100_000), JavaRandom::new(9).next_int(100_000));
        world.creatures[bench.0].manufacture_work = None;
        assert_eq!(world.crate_delivery_spots(&kwd, room, worker), [sole]);
    }

    #[test]
    fn crate_delivery_room_distance_uses_worker_tile_after_fractional_pickup() {
        let mut kwd = crate_fetch_kwd();
        let map = kwd.map.as_mut().unwrap();
        for y in 1..=3 {
            for x in 8..=10 {
                map.tiles[(y * map.width + x) as usize].terrain_id = 10;
            }
        }
        let mut world = World::new(&kwd, &[PLAYER]).unwrap();
        let worker = WorldCreatureId(0);
        world.creatures[worker.0].pose.position = [5.6, 2.0];
        let object = drop_crate(&mut world, 5.0, 2.0, PLAYER);
        let (_, point) = world.storage_spot_for(&kwd, world.object(object).unwrap(), worker,
            &mut JavaRandom::new(9)).unwrap();
        assert!(point.0 >= 8, "worker tile is (6,2), item is on (5,2)");
    }

    #[test]
    fn crate_delivery_cancels_stale_room_and_preserves_same_room_stack_fallback() {
        for change in 0..5 {
            let mut kwd = crate_fetch_kwd();
            kwd.rooms_by_terrain_id.as_mut().unwrap().get_mut(&10).unwrap().flags |= room_flag::BUILDABLE;
            let mut world = World::new(&kwd, &[PLAYER, 4]).unwrap();
            let room = world.rooms.iter().position(|r| r.room_id == manufacture::WORKSHOP_ROOM_ID).unwrap() as u32;
            let spots = world.free_crate_spots(&kwd, room);
            let chosen = spots[0];
            let fallback = *spots.last().unwrap();
            let worker = WorldCreatureId(0);
            world.creatures[worker.0].pose.position = center(chosen);
            let carried = drop_crate(&mut world, 5.0, 5.0, PLAYER);
            world.creatures[worker.0].haul_work = Some(HaulWork::FetchObject {
                object: carried, storage: Some((room, chosen)), phase: HaulPhase::Deliver,
            });
            world.tick_hauling();
            let add_crate = |world: &mut World, tile| {
                let old = drop_crate(world, 5.0, 5.0, PLAYER);
                world.store_workshop_crate_at(&kwd, room, old, ResearchableType::Trap, 1, Some(tile));
            };
            match change {
                0 => world.change_room_owner(&kwd, chosen.0, chosen.1, 4),
                1 => {
                    let coords = world.rooms[room as usize].coordinates.iter()
                        .map(|&(x,y)| (i32::from(x),i32::from(y))).collect::<Vec<_>>();
                    assert_eq!(world.sell_tiles(&kwd, &coords, PLAYER).len(), coords.len());
                }
                2 => world.rooms[room as usize].destroyed = true,
                3 => {
                    add_crate(&mut world, fallback);
                    for _ in 0..3 { add_crate(&mut world, chosen); }
                }
                4 => for &tile in &spots {
                    for _ in 0..3 { add_crate(&mut world, tile); }
                },
                _ => unreachable!(),
            }
            assert!(world.haul_fetch_object_update(&kwd, worker, carried, Some((room, chosen)),
                HaulPhase::Deliver, 0.1, &mut JavaRandom::new(9)));
            let object = world.object(carried).unwrap();
            if change == 3 {
                assert_eq!(world.find_crate(carried).unwrap().0, room);
                assert_eq!(position_tile([object.position[0], object.position[2]]), Some(fallback));
            } else {
                assert!(world.find_crate(carried).is_none(), "invalid destination {change}");
                assert_eq!(object.owner_id, PLAYER);
                assert_eq!(position_tile([object.position[0], object.position[2]]), Some(chosen));
            }
        }
    }

    /// Порт `FetchObjectTask` + `CarryObjectToStorageTask` +
    /// `RoomCrateControl.addItem`: сброшенный рабочим ящик — на полу
    /// Мастерской и вне её — подбирается и возвращается в штабель;
    /// вместимость штабеля учитывается.
    #[test]
    fn dropped_crate_is_fetched_back_to_workshop_stack() {
        // (5,5) — пол хранителя вне Мастерской, (1,3) — пол Мастерской.
        for (x, z, former_owner) in [(5.0, 5.0, 4), (1.0, 3.0, PLAYER)] {
            let kwd = crate_fetch_kwd();
            let (mut world, worker) = {
                let world = World::new(&kwd, &[PLAYER]).expect("world");
                (world, WorldCreatureId(0))
            };
            let room_index = world
                .rooms
                .iter()
                .position(|room| room.room_id == manufacture::WORKSHOP_ROOM_ID)
                .expect("workshop") as u32;
            let crate_object = drop_crate(&mut world, x, z, former_owner);
            let mut rng = JavaRandom::new(9);
            world.assign_diggers(&kwd, vec![(worker, WorkRequest::Enter)], 0.0, &mut rng);
            let work = world.creatures[worker.0].haul_work.expect("fetch assigned");
            assert!(
                matches!(work, HaulWork::FetchObject { phase: HaulPhase::Fetch, .. }),
                "ящик в ({x},{z}) должен дать задачу подбора"
            );
            // Рабочий у ящика: подбор и переход в фазу доставки.
            world.creatures[worker.0].pose.position = [x, z];
            world.creatures[worker.0].stop_navigation();
            let _ = world.tick_digger(&kwd, worker, 0.1, 1.0 / 30.0, &mut rng);
            let Some(HaulWork::FetchObject { storage: Some((selected_room, selected_tile)), phase: HaulPhase::Deliver, .. }) =
                world.creatures[worker.0].haul_work
            else {
                panic!("после подбора должна начаться доставка в штабель");
            };
            // В пути ящик следует за носильщиком.
            world.creatures[worker.0].pose.position = [5.0, 5.0];
            world.tick_hauling();
            assert_eq!(
                world.object(crate_object).expect("crate").position,
                [5.0, super::super::FLOOR_HEIGHT, 5.0]
            );
            // До точки штабеля: ящик принят в хранилище, владелец — мастерская.
            assert_eq!(selected_room, room_index);
            world.creatures[worker.0].pose.position = center(selected_tile);
            world.creatures[worker.0].stop_navigation();
            let _ = world.tick_digger(&kwd, worker, 0.2, 1.0 / 30.0, &mut rng);
            assert!(world.creatures[worker.0].haul_work.is_none());
            let storage = &world.workshops[&room_index];
            assert_eq!(storage.crates.len(), 1, "ящик в штабеле");
            assert_eq!(storage.crates[0].object, crate_object);
            assert_eq!(storage.crates[0].kind, ResearchableType::Trap);
            let stored = world.object(crate_object).expect("crate");
            assert_eq!(stored.owner_id, PLAYER);
            assert_eq!([stored.position[0], stored.position[2]], center(selected_tile));
            assert_eq!(stored.position[1], super::super::FLOOR_HEIGHT);
        }
    }

    #[test]
    fn equal_score_terrain_and_carry_tasks_choose_the_older_one() {
        let mut kwd = crate_fetch_kwd();
        kwd.terrain_tiles.as_mut().unwrap().get_mut(&1).unwrap().flags |= terrain_flag::ATTACKABLE;
        let mut rng = JavaRandom::new(9);
        let claim = (7, 5);
        let worker = WorldCreatureId(0);
        for crate_first in [false, true] {
            let mut world = World::new(&kwd, &[PLAYER]).unwrap();
            let mut target = None;
            if crate_first {
                target = Some(drop_crate(&mut world, 5.0, 5.0, PLAYER));
                // The task exists even during a tick with no unemployed workers.
                world.assign_diggers(&kwd, Vec::new(), 0.0, &mut rng);
            }
            world.tile_mut(claim.0, claim.1).unwrap().set_owner_id(NEUTRAL);
            world.sync_dig_tasks(&kwd, &[claim]);
            let target = target.unwrap_or_else(|| drop_crate(&mut world, 5.0, 5.0, PLAYER));

            // Both jobs are one tile away and have priority 100.
            world.assign_diggers(&kwd, vec![(worker, WorkRequest::Enter)], 1.0, &mut rng);

            let ground_age = world.dig_tasks.queue[&(PLAYER, claim)].serial;
            let haul_age = world.dig_tasks.haul_created[&(PLAYER, HaulTaskKey::FetchObject(target))];
            if crate_first {
                assert!(haul_age < ground_age);
                assert!(matches!(world.creatures[worker.0].haul_work,
                    Some(HaulWork::FetchObject { object, .. }) if object == target));
            } else {
                assert!(ground_age < haul_age);
                assert_eq!(world.creatures[worker.0].dig_work.unwrap().tile, claim);
            }
        }
    }

    #[test]
    fn imp_fetches_by_kwd_priority_and_skips_unreachable_objects() {
        use ok_assets::kwd::catalog::GameObject;

        let mut kwd = crate_fetch_kwd();
        kwd.terrain_tiles.as_mut().unwrap().insert(2, terrain(2, terrain_flag::OWNABLE | terrain_flag::SOLID));
        kwd.map.as_mut().unwrap().tiles[5 * 12 + 7].terrain_id = 2;
        for (id, priority) in [(41, 10), (42, 0)] {
            kwd.objects.as_mut().unwrap().insert(id, GameObject {
                object_id: id,
                flags: object_flag::PLACEABLE,
                pick_up_priority: priority,
                ..Default::default()
            });
        }
        let mut world = World::new(&kwd, &[PLAYER]).unwrap();
        drop_crate(&mut world, 6.0, 4.0, PLAYER);
        let preferred = drop_crate(&mut world, 4.0, 5.0, PLAYER);
        world.objects[preferred.0].as_mut().unwrap().object_id = 41;
        let unreachable = drop_crate(&mut world, 7.0, 5.0, PLAYER);
        world.objects[unreachable.0].as_mut().unwrap().object_id = 42;
        let worker = WorldCreatureId(0);
        let mut rng = JavaRandom::new(9);
        world.assign_diggers(&kwd, vec![(worker, WorkRequest::Enter)], 0.0, &mut rng);
        assert!(matches!(
            world.creatures[worker.0].haul_work,
            Some(HaulWork::FetchObject { object, .. }) if object == preferred
        ));
    }

    #[test]
    fn enemy_library_does_not_offer_storage_for_own_loose_special() {
        let kwd = crate_fetch_kwd();
        let mut world = World::new(&kwd, &[PLAYER, 4]).unwrap();
        let room = world.rooms.iter().position(|room| room.room_id == manufacture::WORKSHOP_ROOM_ID)
            .unwrap();
        world.rooms[room].owner_id = 4;
        let special = drop_crate(&mut world, 5.0, 5.0, PLAYER);
        world.crate_components.remove(&special.0);
        world.objects[special.0].as_mut().unwrap().library_item = Some(super::super::library::LibraryItem::Special);
        let mut library = super::super::library::LibraryStorage::default();
        library.add_shelf((2, 2), special);
        world.libraries.insert(room as u32, library);
        let worker = WorldCreatureId(0);
        let mut rng = JavaRandom::new(9);
        world.assign_diggers(&kwd, vec![(worker, WorkRequest::Enter)], 0.0, &mut rng);
        assert!(world.creatures[worker.0].haul_work.is_none());
    }

    #[test]
    fn imp_walks_to_placeable_gold_without_a_treasury_and_picks_it_up() {
        let kwd = crate_fetch_kwd();
        let mut world = World::new(&kwd, &[PLAYER]).unwrap();
        world.add_loose_gold_pile_new((4, 5), 60, 0);
        let target = world.objects().find(|(_, object)| object.loose_gold == Some(60)).unwrap().0;
        let worker = WorldCreatureId(0);
        let mut rng = JavaRandom::new(9);
        world.assign_diggers(&kwd, vec![(worker, WorkRequest::Enter)], 0.0, &mut rng);
        assert!(matches!(
            world.creatures[worker.0].haul_work,
            Some(HaulWork::FetchObject { object, phase: HaulPhase::Fetch, .. }) if object == target
        ));
        assert_eq!(world.creatures[worker.0].navigation().unwrap().target, (4, 5));
        assert_eq!(world.creatures[worker.0].gold, 0);
        world.creatures[worker.0].pose.position = [4.0, 5.0];
        world.creatures[worker.0].stop_navigation();
        let _ = world.tick_digger(&kwd, worker, 0.25, 0.25, &mut rng);
        assert_eq!(world.creatures[worker.0].gold, 60);
        assert!(world.creatures[worker.0].haul_work.is_none());
        assert!(world.object(target).is_none());
    }

    /// Паритет `isPlayerCapacityFull`: полная Мастерская — ящик не
    /// подбирается вовсе (задачи подбора нет).
    #[test]
    fn crate_is_not_fetched_when_workshop_is_full() {
        let kwd = crate_fetch_kwd();
        let mut world = World::new(&kwd, &[PLAYER]).expect("world");
        let room_index = world
            .rooms
            .iter()
            .position(|room| room.room_id == manufacture::WORKSHOP_ROOM_ID)
            .expect("workshop") as u32;
        let crate_object = drop_crate(&mut world, 5.0, 5.0, PLAYER);
        // Заполняем хранилище до живой вместимости записями-пустышками.
        let capacity = world.crate_capacity_live(&kwd, room_index);
        assert!(capacity > 0);
        {
            let any_object = world.objects().next().expect("object").0;
            let storage = world.workshops.entry(room_index).or_default();
            for _ in 0..capacity {
                storage.crates.push(super::super::WorkshopCrate {
                    object: any_object,
                    kind: ResearchableType::Trap,
                    type_id: 1,
                    hauled_by: None,
                });
            }
        }
        let mut rng = JavaRandom::new(9);
        world.assign_diggers(&kwd, vec![(WorldCreatureId(0), WorkRequest::Enter)], 0.0, &mut rng);
        assert!(
            world.creatures[0].haul_work.is_none(),
            "полная Мастерская — подбора нет (isPlayerCapacityFull)"
        );
        // Ящик остался лежать на месте.
        assert_eq!(
            world.object(crate_object).expect("crate").position,
            [5.0, super::super::FLOOR_HEIGHT, 5.0]
        );
    }

    /// `ObjectController.isPickableByPlayerCreature` only checks Placeable,
    /// Position and tile ownership, not the loose crate's former owner.
    #[test]
    fn crate_fetch_depends_on_tile_owner_not_object_owner() {
        let neutral = super::super::NEUTRAL_PLAYER_ID;
        for (tile_owner, object_owner, should_fetch) in [(PLAYER, neutral, true), (neutral, PLAYER, false)] {
            let kwd = crate_fetch_kwd();
            let mut world = World::new(&kwd, &[PLAYER]).expect("world");
            // Model an ownership change on the same reachable tile after loading.
            world.tile_mut(5, 5).expect("crate tile").owner_id = tile_owner;
            let crate_id = drop_crate(&mut world, 5.0, 5.0, object_owner);
            let mut rng = JavaRandom::new(9);
            world.assign_diggers(&kwd, vec![(WorldCreatureId(0), WorkRequest::Enter)], 0.0, &mut rng);
            let work = world.creatures[0].haul_work;
            if should_fetch {
                assert!(matches!(work, Some(HaulWork::FetchObject { object, .. }) if object == crate_id));
            } else {
                assert!(work.is_none());
                assert!(world.object(crate_id).is_some());
            }
        }
    }

    /// Фикстура боевого такта: рабочий (1,1) и враг игрока 4 на (2,1),
    /// чувства вида расширены до 5 тайлов, существа не `Peaceful`.
    /// У `fighter` вид — боец (`fight_style = 1` до спавна).
    fn enemy_fixture(fighter: bool) -> (KwdFile, World) {
        let mut kwd = fixture();
        let def = kwd
            .creatures
            .as_mut()
            .and_then(|defs| defs.get_mut(&1))
            .expect("worker def");
        def.attributes.distance_can_see = 5.0;
        def.attributes.distance_can_hear = 5.0;
        if fighter {
            def.fight_style = 1;
        }
        let things = kwd.things.as_mut().expect("things");
        if let Some(Thing::KeeperCreature(worker)) = things.first_mut() {
            worker.base.flags = thing_creature_flag::WILL_FIGHT;
        }
        things.push(Thing::KeeperCreature(KeeperCreature {
            player_id: 4,
            base: CreatureThing {
                creature_id: 1,
                pos_x: 2,
                pos_y: 1,
                level: 1,
                initial_health: 100,
                flags: thing_creature_flag::WILL_FIGHT,
                ..CreatureThing::default()
            },
            ..KeeperCreature::default()
        }));
        let world = World::new(&kwd, &[PLAYER, 4]).expect("world");
        (kwd, world)
    }

    /// Рабочий в (1,1) с назначенным копанием скалы (1,0): тайл отмечен,
    /// сторона работы — тайл самого рабочего.
    fn digging_imp(world: &mut World) -> WorldCreatureId {
        let id = WorldCreatureId(0);
        world.tile_mut(1, 0).expect("dig tile").set_selected(true, PLAYER);
        world.creatures[id.0].dig_work = Some(super::test_work((1, 0)));
        id
    }

    /// `WORK.update` начинается с `shouldFleeOrAttack`: копающий боец с
    /// врагом в пределах чувств переходит в `FIGHT`, копание и перевозка
    /// снимаются, запроса в очередь безработных нет.
    #[test]
    fn digging_fighter_imp_fights_enemy_in_sense_range() {
        let (kwd, mut world) = enemy_fixture(true);
        let id = digging_imp(&mut world);
        let enemy = WorldCreatureId(1);
        world.creatures[id.0].haul_work = Some(HaulWork::Corpse {
            corpse: enemy,
            spot: None,
            phase: HaulPhase::Fetch,
        });
        let mut rng = JavaRandom::new(0);

        let request = world.tick_digger(&kwd, id, 1.0, 1.0 / 30.0, &mut rng);

        assert_eq!(request, None);
        assert_eq!(
            world.creatures[id.0].ai_state,
            Some(super::super::AiState::Fight)
        );
        assert_eq!(
            world.creatures[id.0].recorded_state,
            Some(super::super::AiState::Fight)
        );
        assert!(world.creatures[id.0].dig_work.is_none());
        assert!(world.creatures[id.0].haul_work.is_none());
    }

    /// Не-боец с угрозой выше страха (`Threat` атакующего врага) вместо
    /// копания переходит в `FLEE` и теряет задачу копания.
    #[test]
    fn digging_non_fighter_imp_flees_attacking_enemy() {
        let (kwd, mut world) = enemy_fixture(false);
        let id = digging_imp(&mut world);
        let enemy = WorldCreatureId(1);
        world.creatures[enemy.0].threat = 100;
        world.creatures[enemy.0].attack_target = Some(id);
        let mut rng = JavaRandom::new(0);

        let request = world.tick_digger(&kwd, id, 1.0, 1.0 / 30.0, &mut rng);

        assert_eq!(request, None);
        assert_eq!(
            world.creatures[id.0].ai_state,
            Some(super::super::AiState::Flee)
        );
        assert_eq!(
            world.creatures[id.0].recorded_state,
            Some(super::super::AiState::Flee)
        );
        assert!(world.creatures[id.0].dig_work.is_none());
    }

    /// Без врагов проверка боя/бегства ничего не меняет: назначенный
    /// рабочий в этом же такте исполняет первый удар по тайлу.
    #[test]
    fn digging_imp_without_enemies_keeps_digging() {
        let kwd = fixture();
        let mut world = World::new(&kwd, &[PLAYER]).expect("world");
        let id = digging_imp(&mut world);
        let mut rng = JavaRandom::new(0);

        let request = world.tick_digger(&kwd, id, 1.0, 1.0 / 30.0, &mut rng);

        assert_eq!(request, None);
        assert_ne!(
            world.creatures[id.0].ai_state,
            Some(super::super::AiState::Fight)
        );
        assert_ne!(
            world.creatures[id.0].ai_state,
            Some(super::super::AiState::Flee)
        );
        let work = world.creatures[id.0].dig_work.expect("digging continues");
        assert_eq!(work.tile, (1, 0));
        assert!(work.elapsed.is_some());
    }

    /// Рабочий-лидер геройской партии: владелец GOOD не отсекает такт,
    /// задача `SEND_TO_ACTION_POINT` ведёт его к точке действия
    /// из `tick_digger`.
    #[test]
    fn hero_party_worker_leader_takes_objective_in_tick_digger() {
        use ok_assets::kwd::things::{objective, ActionPoint};

        let mut kwd = fixture();
        kwd.things.as_mut().expect("things").push(Thing::ActionPoint(ActionPoint {
            start_x: 3,
            start_y: 2,
            end_x: 3,
            end_y: 2,
            id: 9,
            ..ActionPoint::default()
        }));
        let mut world = World::new(&kwd, &[PLAYER]).expect("world");
        let id = WorldCreatureId(0);
        {
            let creature = &mut world.creatures[id.0];
            assert!(creature.worker);
            creature.owner_id = crate::keeper::GOOD_PLAYER_ID as u8;
            creature.hero_party_id = 7;
            creature.party_id = Some(1);
            creature.is_leader = true;
            creature.hero_objective_kind = objective::SEND_TO_ACTION_POINT;
            creature.hero_objective_target = 9;
        }
        let mut rng = JavaRandom::new(0);

        let _ = world.tick_digger(&kwd, id, 0.0, 1.0 / 30.0, &mut rng);

        assert!(
            world.creatures[id.0].navigation.is_some(),
            "hero worker leader navigates to the action point"
        );
    }
}
