//! `TaskManager` и `DigTileTask`: задачи по меткам, подход и удары рабочего.

use std::collections::BTreeMap;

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
/// Кандидат назначения: порт `TaskManager.TaskWorkerPriority` — задача,
/// рабочий и очки. Очки считаются на каждого рабочего заново
/// (`TaskManager.java:1540`).
struct TaskCandidate {
    /// `points = WorldUtils.calculateDistance + Task.getPriority()`.
    points: u32,
    /// Дата добавления (`Task.getTaskCreated`) — серийный номер задачи
    /// очереди террейна. Перевозочные задачи Java создаёт один раз при
    /// появлении предмета и хранит в очереди; Rust выводит их заново
    /// каждый такт, даты нет — при равных очках решает порядок
    /// обнаружения (стабильная сортировка).
    created: Option<u64>,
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
}

/// Чертёж, куда несут ящик (`ArmTrapTask` — ловушка, `BuildDoorTask` — дверь).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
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
    /// (книгу, спецпредмет, ящик) и отнести в хранилище своей комнаты.
    FetchObject {
        object: WorldObjectId,
        /// Комната-хранилище, назначенная после подбора; `None` до него.
        storage: Option<(u32, Point)>,
        phase: HaulPhase,
    },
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

        let mut candidates: Vec<(u32, Point)> = Vec::new();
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
                candidates.push((distance(start, tile), tile));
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
        candidates.sort_by_key(|&(dist, _)| dist);
        let pathfinder =
            PathFinder::new(self, kwd, self.creature_agent(kwd, &self.creatures[id.0]));
        let Some((_, tile)) = candidates
            .into_iter()
            .find(|&(_, tile)| pathfinder.is_reachable(start, tile))
        else {
            return false;
        };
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

    /// Точка работы по `Task.getTarget`: `ClaimTileTask`/`ClaimRoomTask`
    /// возвращают сам тайл задачи (рабочий встаёт на него и захватывает
    /// землю/комнату с этого тайла), остальные — доступную сторону
    /// (`DigTileTask.getAccessibleTargetNextToLocation`). Если тайл
    /// захвата рабочему недоступен (правила комнатной конструкции),
    /// остаёмся на стороне, как раньше, чтобы задача не потерялась.
    fn work_target(
        &self,
        kwd: &KwdFile,
        id: WorldCreatureId,
        start: Point,
        tile: Point,
        kind: WorkKind,
    ) -> Option<Point> {
        if matches!(kind, WorkKind::Claim | WorkKind::ClaimRoom) {
            let on_map = |point: &Point| self.tile(point.0, point.1).is_some();
            if on_map(&tile) {
                // `AbstractTask.isReachable(creature, target)`: у тайла
                // должен быть доступный переход, и путь до него сам.
                let agent = self.creature_agent(kwd, &self.creatures[id.0]);
                let enterable = around(tile)
                    .filter(on_map)
                    .any(|from| agent.cost(self, kwd, from, tile).is_some());
                if enterable {
                    let pathfinder =
                        PathFinder::new(self, kwd, self.creature_agent(kwd, &self.creatures[id.0]));
                    if pathfinder.is_reachable(start, tile) {
                        return Some(tile);
                    }
                }
            }
        }
        self.dig_target(kwd, id, start, tile)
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
        // `CreatureController.processTick`: снятие истёкшего `Armour`
        // (после `HealthSystem` и `InfernoSystem` такта, как у не-рабочих
        // в `tick_researcher`).
        if self.creatures[id.0]
            .armour
            .is_some_and(|end| end <= time)
        {
            self.creatures[id.0].armour = None;
        }
        let creature = &mut self.creatures[id.0];
        // В руке рабочий не тикает (`putToKeeperHand` снял `CreatureAi`).
        if creature.hand_carried {
            return None;
        }
        // Рабочий геройской партии (владелец GOOD) тикает здесь же:
        // боевые состояния и задачу лидера ведёт этот такт, а не
        // `tick_researcher`, которого у рабочих нет.
        if creature.owner_id < KEEPER1_ID as u8 && creature.hero_party_id == 0 {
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
        // `FreezeSystem`: замороженный рабочий стоит в `STUNNED`.
        if creature.frozen.is_some() {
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
        }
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
            // EATING checks for combat only after its animation has finished.
            if self.creatures[id.0].ai_state == Some(super::AiState::Eating) {
                self.eating_update(kwd, id, def, time, rng);
                self.sync_worker_ai_state(id, time);
                if !self.creatures[id.0].is_idle() {
                    return None;
                }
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
                        if self.creatures[id.0].eat_work.is_some() {
                            self.creatures[id.0].exit_state();
                            self.creatures[id.0].ai_state = Some(super::AiState::Idle);
                            self.sync_worker_ai_state(id, time);
                        }
                        self.creatures[id.0].dig_work = None;
                        self.creatures[id.0].haul_work = None;
                        self.gold_work.remove(&id);
                        return Some(WorkRequest::Enter);
                    }
                }
            }

            if self.tick_worker_party_follow(kwd, id, def, first, time, rng) {
                return None;
            }

            if let Some(meal) = self.creatures[id.0].eat_work {
                self.eat_work_update(kwd, id, def, meal, time, rng);
                self.sync_worker_ai_state(id, time);
                if !self.creatures[id.0].is_idle() {
                    return None;
                }
            }

            // IDLE checks hunger every tick, before waiting for work. Worker
            // tasks live outside ai_state; none of dig/haul/deposit can be
            // interrupted by hunger (CreatureState.WORK.update).
            let c = &self.creatures[id.0];
            let entering = first && c.ai_state.is_none();
            if c.hunger.is_some()
                && (c.ai_state.is_none() || c.is_idle())
                && !c.is_incapacitated()
                && c.hero_party_id == 0
                && !c.combat_pit_fighter
                && !c.has_task()
                && !self.gold_work.contains_key(&id)
                && self.is_hungry(kwd, id, time)
                && self.go_to_eat(kwd, id, time)
            {
                self.creatures[id.0].worker_lost_task = false;
                self.change_state(kwd, id, def, super::AiState::Work, time, rng);
                // processTick runs update after initState. Only an initial
                // IDLE.enter assignment can execute on the same tick.
                if entering {
                    if let Some(meal) = self.creatures[id.0].eat_work {
                        self.eat_work_update(kwd, id, def, meal, time, rng);
                    }
                }
                self.sync_worker_ai_state(id, time);
                return None;
            }
        } else if self.check_surroundings(kwd, id) {
            self.creatures[id.0].dig_work = None;
            self.creatures[id.0].haul_work = None;
            self.gold_work.remove(&id);
            return Some(WorkRequest::Enter);
        }

        // Герой-рабочий партии: задачу исполняет лидер здесь, без `FOLLOW`.
        if self.creatures[id.0].hero_party_id != 0 && self.creatures[id.0].is_leader {
            self.hero_objective_update(kwd, id, time);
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

        // Перевозка (`ArmTrapTask`/`DeliverTrapCrateTask`,
        // `FetchCorpseTask`): задачи из очереди рабочих, приоритет 100.
        if let Some(work) = self.creatures[id.0].haul_work {
            if self.haul_update(kwd, id, work, time, rng) {
                self.creatures[id.0].haul_work = None;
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
            if let Some(side) = self.work_target(kwd, id, feet, work.tile, work.kind) {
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
                    if execute_allowed && (elapsed >= work.swing_end || claim_ground_due) {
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
                                        self.apply_claim_tile_with_worker(kwd, tile.0, tile.1, owner, Some(id));
                                        if !self.is_claimable_tile(kwd, tile.0, tile.1, owner) {
                                            let end = loop_end(def, animation_type::EATING, elapsed);
                                            if end > elapsed {
                                                work.swing_end = -end;
                                            }
                                        }
                                    }
                                } else if elapsed > 0.0 && elapsed >= work.swing_end {
                                    let tile = work.tile;
                                    self.apply_claim_tile_with_worker(kwd, tile.0, tile.1, owner, Some(id));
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
                                    self.apply_claim_tile_with_worker(kwd, tile.0, tile.1, owner, Some(id));
                                    work.swing_end = blow_end(def, animation_type::SLEEPING, elapsed, work.swing_end);
                                }
                            }
                            WorkKind::ClaimRoom => {
                                if elapsed > 0.0 && elapsed >= work.swing_end {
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

    /// Initial IDLE.enter and steady FOLLOW for a hero worker under a live
    /// leader. Keep succession and explicit leader-issued jobs separate.
    fn tick_worker_party_follow(
        &mut self, kwd: &KwdFile, id: WorldCreatureId, def: &Creature, first: bool, time: f64, rng: &mut JavaRandom,
    ) -> bool {
        use super::AiState;

        let creature = &self.creatures[id.0];
        let following = creature.ai_state == Some(AiState::Follow);
        if !following && (!first || creature.ai_state.is_some()) {
            return false;
        }
        let party = creature.party_id.filter(|_| {
            creature.hero_party_id != 0
                && i16::from(creature.owner_id) == crate::keeper::GOOD_PLAYER_ID
                && !creature.is_leader
                && !creature.is_incapacitated()
                && !creature.combat_pit_fighter
                && !creature.has_task()
                && !self.gold_work.contains_key(&id)
        });
        let leader = party.and_then(|party| {
            if following {
                // Java stores the target in FollowTarget, not a fresh election.
                creature.follow_target
            } else {
                self.creatures.iter().position(|c| c.party_id == Some(party) && c.is_leader)
                    .map(WorldCreatureId)
            }.filter(|&leader| {
                leader != id && self.creatures.get(leader.0)
                    .is_some_and(|c| c.party_id == Some(party) && !c.is_incapacitated())
            })
        });
        if let Some(leader) = leader {
            // IDLE.enter checks visible traps before selecting FOLLOW.
            // FOLLOW.update does not repeat this scan.
            if !following && self.attack_visible_trap(kwd, id, def, time) {
                self.sync_worker_ai_state(id, time);
                return true;
            }
            self.creatures[id.0].follow_target = Some(leader);
            self.creatures[id.0].ai_state = Some(AiState::Follow);
            self.follow_target_navigation(kwd, id, leader, time, rng);
            self.sync_worker_ai_state(id, time);
            return true;
        }
        if following {
            // Leave a stale FOLLOW without routing workers through the
            // non-worker job picker or changing party leadership here.
            let creature = &mut self.creatures[id.0];
            creature.follow_target = None;
            creature.stop_navigation();
            creature.ai_state = Some(AiState::Idle);
            self.sync_worker_ai_state(id, time);
        }
        false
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
                    created: Some(work.serial),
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
                candidates.push(TaskCandidate {
                    points,
                    created: None,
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
            if Some(entry.serial) != candidate.created {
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
            // AbstractTask.canAssign: одна задача на предмет. В доставке
            // груз уже HauledBy; держим его занятым до снятия haul_work.
            HaulWork::FetchObject { object, .. } => {
                self.object(object).is_some() && !self.creatures.iter().any(|creature| {
                    !creature.removed
                        && matches!(
                            creature.haul_work,
                            Some(
                                HaulWork::FetchObject { object: claimed, .. }
                                | HaulWork::Crate { object: claimed, phase: HaulPhase::Deliver, .. }
                            ) if claimed == object
                        )
                })
            }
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

    pub(super) fn find_crate(&self, object: WorldObjectId) -> Option<(u32, usize)> {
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
                self.haul_fetch_object_update(kwd, id, object, storage, phase, time)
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
                    self.release_workshop_crate(kwd, room_index, slot);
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

    /// `FetchObjectTask`: предмет с минимальной оценкой на своей земле.
    /// Предметы в хранилище комнат и золото не перевозятся этой задачей
    /// (золото берёт `CarryGoldToTreasuryTask`). Очки — дистанция плюс
    /// `GameObject.pickUpPriority` из каталога KWD, как в Java.
    /// С определением требуем PLACEABLE и проверяем владельца земли, а не
    /// предмета. Без определения сохраняем защитный случай Rust: только
    /// свой предмет и оценка с 100. У Java здесь нет аналога.
    /// Нужен путь на сам тайл предмета. Сохраняем все доступные варианты:
    /// пока сортируется очередь, лучший может достаться другому рабочему.
    fn fetch_object_candidates(
        &self,
        kwd: &KwdFile,
        start: Point,
        owner: u8,
        pathfinder: &PathFinder<'_, impl NavigationAgent>,
    ) -> Vec<(u32, WorldObjectId, Point)> {
        let mut candidates = Vec::new();
        for (object_id, object) in self.objects() {
            if object.loose_gold.is_some() {
                // Золото имеет свою задачу (`CarryGoldToTreasuryTask`).
                continue;
            }
            if object.library_item.is_none()
                && !self.crate_components.contains_key(&object_id.0)
            {
                // Только книги/спецпредметы/ящики; прочие предметы
                // (`ObjectType` = null в Java) задач не получают
                // (`createFetchObjectTask`).
                continue;
            }
            if self.object_is_stored_in_room(object_id) {
                continue;
            }
            let Some(tile) = position_tile([object.position[0], object.position[2]]) else {
                continue;
            };
            if self.tile(tile.0, tile.1).is_none_or(|t| t.owner_id != owner) {
                continue;
            }
            let definition = kwd.objects.as_ref().and_then(|objects| objects.get(&object.object_id));
            let priority = match definition {
                Some(definition) if definition.has_flag(object_flag::PLACEABLE) => {
                    u32::from(definition.pick_up_priority)
                }
                None if object.owner_id == owner => 100,
                _ => continue,
            };
            if !self.has_storage_for_object(kwd, object, owner) {
                continue;
            }
            let score = distance(start, tile) + priority;
            // FetchObjectTask.getTarget + AbstractTask.isReachable: проверяем
            // вход и саму цель до сортировки. Даже если рабочий уже на
            // цели, область достижимости включает старт без проверки входа.
            let enterable = around(tile)
                .filter(|&(x, y)| self.tile(x, y).is_some())
                .any(|from| pathfinder.is_accessible(from, tile));
            if enterable && pathfinder.is_reachable(start, tile) {
                candidates.push((score, object_id, tile));
            }
        }
        candidates
    }

    /// `FetchObjectTask.isPlayerCapacityFull`: есть ли у хранителя предмета
    /// комнатное хранилище этого типа с местом. Нет комнаты — «полно»:
    /// ящик без Мастерской не подбирается вовсе.
    fn has_storage_for_object(&self, kwd: &KwdFile, object: &WorldObject, owner: u8) -> bool {
        if let Some(item) = object.library_item {
            return self.libraries.values().any(|storage| {
                let used = match item {
                    super::library::LibraryItem::Special => storage.used_special_capacity(),
                    super::library::LibraryItem::SpellBook { .. } => storage.used_capacity(),
                };
                used < storage.max_capacity()
            });
        }
        // Ящик: `getRoomsByFunction(CRATE, playerId)` — комнаты хранителя
        // с `RoomCrateControl`, т.е. Мастерские; `isFullCapacity()` — по
        // замороженной при регистрации вместимости (`crate_capacity`).
        // Ни одной комнаты — цикл в Java пуст, `isPlayerCapacityFull`
        // возвращает true: ящик не подбирается вовсе.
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
        self.libraries
            .values()
            .any(|storage| storage.stored_objects().any(|stored| stored == object))
            || (self.crate_components.contains_key(&object.0) && self.find_crate(object).is_some())
    }

    /// `FetchObjectTask.executeTask` (`creaturePicksUp`) и
    /// `CarryObjectToStorageTask.executeTask` (`Room*Control.addItem`):
    /// подобрать предмет и положить его в хранилище своей комнаты.
    fn haul_fetch_object_update(
        &mut self,
        kwd: &KwdFile,
        id: WorldCreatureId,
        object: WorldObjectId,
        storage: Option<(u32, Point)>,
        phase: HaulPhase,
        time: f64,
    ) -> bool {
        let Some(definition) = self.object(object).cloned() else {
            return true;
        };
        let owner = self.creatures[id.0].owner_id;
        match phase {
            HaulPhase::Fetch => {
                if self.object_is_stored_in_room(object) {
                    return true;
                }
                let Some(tile) = position_tile([definition.position[0], definition.position[2]])
                else {
                    return true;
                };
                let creature = &self.creatures[id.0];
                let at_target = creature.stopped_or_at_walk_end()
                    && distance_squared(creature.pose.position, center(tile)) < 0.5;
                if at_target {
                    // `CarryObjectToStorageTask.isValid`: у комнаты есть
                    // свободное место на тайле под предмет.
                    let Some((room_index, spot)) =
                        self.storage_spot_for(kwd, &definition, owner)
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
        self.store_workshop_crate(kwd, room_index, object, component.kind, component.type_id, spot);
    }

    /// `assignClosestRoomTask(SPECIAL/SPELL_BOOK)`: ближайшая к предмету
    /// комната хранителя с местом на полке.
    fn storage_spot_for(
        &self,
        kwd: &KwdFile,
        object: &WorldObject,
        owner: u8,
    ) -> Option<(u32, Point)> {
        if object.library_item.is_none() {
            // `assignClosestRoomTask(CRATE)`: комнаты по возрастанию
            // дистанции (TreeMap), точка — случайный доступный тайл
            // (`getRandomItem`); в порте — первый доступный тайл
            // ближайшей комнаты, как у штабелей при производстве.
            // `spots`: комната без доступного тайла не участвует в
            // сортировке, даже если её сохранённая вместимость не исчерпана.
            let source = position_tile([object.position[0], object.position[2]]);
            let mut rooms: BTreeMap<u32, (u32, Point)> = BTreeMap::new();
            for (room_index, room) in self.rooms.iter().enumerate() {
                let room_index = room_index as u32;
                if room.room_id != manufacture::WORKSHOP_ROOM_ID
                    || room.owner_id != owner
                    || room.destroyed
                {
                    continue;
                }
                let Some(spot) = self.free_crate_spot(kwd, room_index) else {
                    continue;
                };
                let score = source
                    .map(|source| {
                        room.coordinates
                            .iter()
                            .map(|&tile| distance(source, tile))
                            .min()
                            .unwrap_or(u32::MAX)
                    })
                    .unwrap_or(u32::MAX);
                rooms.insert(score, (room_index, spot));
            }
            return rooms.into_values().next();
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
                    // Тело положено: `tick_graveyard` увидит его на тайле.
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
                    // CarryCreatureToLairTask starts recuperation while the
                    // creature still has Unconscious. Health removes it.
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
    /// `RescueCreatureTask` (обычный приоритет 100) и
    /// `FetchObjectTask` (приоритет из KWD). Кандидаты попадают в общий пул с копанием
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
        // `TaskManager.processUnemployedWorkers`: свободный рабочий среди
        // задач копания и перевозки берёт и `FetchObjectTask` предмета на
        // своей земле. Приоритет задачи — приоритет подбора предмета из
        // данных KWD (`FetchObjectTask.getPriority` →
        // `GameObject.pickUpPriority`).
        for (points, object, tile) in self.fetch_object_candidates(kwd, start, owner, &pathfinder)
        {
            candidates.push((
                points,
                HaulWork::FetchObject { object, storage: None, phase: HaulPhase::Fetch },
                tile,
            ));
        }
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
                           candidates: &mut Vec<(u32, HaulWork, Point)>| {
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
                        if pathfinder.is_reachable(start, crate_tile) {
                            candidates.push((
                                distance(start, crate_tile) + 100,
                                HaulWork::Crate {
                                    object,
                                    blueprint,
                                    phase: HaulPhase::Fetch,
                                },
                                crate_tile,
                            ));
                        }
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
        deliver(&trap_blueprints, &trap_crates, &mut candidates);
        deliver(&door_blueprints, &door_crates, &mut candidates);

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

    mod worker_food {
        use super::*;
        use crate::level_simulation::LevelSimulation;
        use crate::world::AiState;
        use ok_assets::kwd::art::{ArtResource, ArtResourceType};
        use ok_assets::kwd::catalog::GameObject;
        use ok_assets::kwd::things::ObjectThing;
        use std::time::Duration;

        // IS_WORKER does not imply hungerFill == 0. The isolated floor tiles keep
        // wandering out of the trace and let us check unreachable food as well.
        fn scenario(fill: u8, food_x: &[i32]) -> (KwdFile, World, LevelSimulation) {
            let mut kwd = fixture();
            kwd.level.as_mut().unwrap().ticks_per_sec = 4;
            let worker = kwd.creatures.as_mut().unwrap().get_mut(&1).unwrap();
            worker.attributes.hunger_fill = fill;
            worker.attributes.hunger_rate = 2.0;
            worker.animations.insert(animation_type::EATING, Some(ArtResource {
                name: "meal".into(), flags: 0, type_raw: 0,
                r#type: Some(ArtResourceType::AnimatingMesh), sometimes_one: 0,
                start_af: None, end_af: None, unknown_n: None,
                data: ArtResourceData::AnimatingMesh {
                    frames: 10, fps: 20, start_dist: 0, end_dist: 0,
                },
            }));
            for (i, tile) in kwd.map.as_mut().unwrap().tiles.iter_mut().enumerate() {
                if i != 8 && i != 10 {
                    tile.terrain_id = ROCK;
                    tile.player_id = NEUTRAL;
                }
            }
            kwd.objects = Some([(9, GameObject {
                object_id: 9, flags: object_flag::OBJECT_TYPE_FOOD, hp: 10,
                ..GameObject::default()
            })].into());
            for &pos_x in food_x {
                kwd.things.as_mut().unwrap().push(Thing::Object(ObjectThing {
                    object_id: 9, player_id: PLAYER, pos_x, pos_y: 1,
                    ..ObjectThing::default()
                }));
            }
            let world = World::new(&kwd, &[PLAYER]).unwrap();
            assert!(world.creatures[0].worker);
            assert_eq!(world.creatures[0].gold, 0);
            assert_eq!(world.objects().count(), food_x.len());
            let sim = LevelSimulation::new(&world, 14);
            (kwd, world, sim)
        }

        #[test]
        fn idle_checks_hunger_before_worker_recheck_and_finishes_meals() {
            for fill in [1, 2] {
                let (kwd, mut world, mut sim) = scenario(fill, &[1, 1][..usize::from(fill)]);
                // Java CreatureState.IDLE.update at 4 Hz: first hungry tick is 8.
                // At tick 11 elapsed == animation duration, not yet exceeded.
                let mut ticks = 0;
                let end = 8 + 4 * u64::from(fill);
                sim.advance_to(&mut world, &kwd, Duration::from_millis(end * 250), |tick, w| {
                    ticks = tick;
                    let c = &w.creatures[0];
                    let h = c.hunger.unwrap();
                    if tick < 8 {
                        assert!(c.eat_work.is_none());
                        assert_eq!(h.amount_needed, 0);
                        assert_eq!(w.objects().count(), fill as usize);
                        return;
                    }
                    let remaining = (end - tick).div_ceil(4);
                    let state = if tick == end {
                        AiState::Idle
                    } else if tick % 4 == 0 {
                        AiState::Work
                    } else {
                        AiState::Eating
                    };
                    assert_eq!(c.ai_state, Some(state), "fill={fill} tick={tick}");
                    assert_eq!(c.recorded_state, Some(state));
                    assert_eq!(h.amount_needed, remaining as i32);
                    assert_eq!(w.objects().count(), ((end - tick) / 4) as usize);
                    assert_eq!(c.eat_work.is_some(), state == AiState::Work);
                    assert!(c.dig_work.is_none() && c.haul_work.is_none());
                });
                assert_eq!(ticks, end);
                let h = world.creatures[0].hunger.unwrap();
                assert_eq!(h.last_eat_time, end as f64 / 4.0);
                assert_eq!(h.last_eat_attempt_time, f64::NEG_INFINITY);
            }
        }

        #[test]
        fn unavailable_food_retries_in_four_ticks_and_zero_fill_never_eats() {
            for (fill, food) in [(1, &[][..]), (1, &[3][..]), (0, &[1][..])] {
                let (kwd, mut world, mut sim) = scenario(fill, food);
                sim.advance_to(&mut world, &kwd, Duration::from_secs(3), |tick, w| {
                    let c = &w.creatures[0];
                    assert!(c.eat_work.is_none());
                    assert_eq!(w.objects().count(), food.len());
                    if fill == 0 {
                        assert!(c.hunger.is_none());
                    } else if tick >= 8 {
                        let h = c.hunger.unwrap();
                        assert_eq!(h.amount_needed, 1);
                        assert_eq!(h.last_eat_attempt_time, if tick < 12 { 2.0 } else { 3.0 });
                    }
                });
            }
        }

        #[test]
        fn first_enter_executes_immediately() {
            let (kwd, mut world, mut sim) = scenario(1, &[1]);
            world.make_creature_hungry(WorldCreatureId(0));
            sim.advance_to(&mut world, &kwd, Duration::from_millis(250), |_, w| {
                assert_eq!(w.creatures[0].ai_state, Some(AiState::Eating));
                assert_eq!(w.objects().count(), 0);
            });

        }

        #[test]
        fn digging_is_not_interruptible() {
            let (kwd, mut world, mut sim) = scenario(1, &[1]);
            let id = digging_imp(&mut world);
            world.make_creature_hungry(id);
            sim.advance_to(&mut world, &kwd, Duration::from_millis(250), |_, w| {
                let c = &w.creatures[id.0];
                assert!(c.dig_work.unwrap().elapsed.is_some());
                assert!(c.eat_work.is_none());
                assert_eq!(c.hunger.unwrap().last_eat_attempt_time, f64::NEG_INFINITY);
                assert_eq!(w.objects().count(), 1);
            });
        }

        #[test]
        fn vanished_food_releases_worker_without_sating() {
            let (kwd, mut world, mut sim) = scenario(1, &[1]);
            sim.advance_to(&mut world, &kwd, Duration::from_secs(2), |_, _| {});
            let meal = world.creatures[0].eat_work.unwrap();
            world.objects[meal.food.0] = None;
            sim.advance_to(&mut world, &kwd, Duration::from_millis(2250), |_, w| {
                let c = &w.creatures[0];
                assert_eq!(c.ai_state, Some(AiState::Idle));
                assert!(c.eat_work.is_none() && !c.worker_lost_task);
                assert_eq!(c.hunger.unwrap().amount_needed, 1);
                assert_eq!(c.hunger.unwrap().last_eat_attempt_time, 2.0);
            });
        }

        #[test]
        fn already_carrying_gold_or_crate_does_not_attempt_food() {
            let id = WorldCreatureId(0);
            let kwd = fixture();
            let mut world = World::new(&kwd, &[PLAYER]).unwrap();
            world.creatures[0].gold = GOLD_PER_TILE;
            assert!(world.assign_gold_to_treasury(&kwd, id));
            let target = world.gold_work_target(id).unwrap();
            world.creatures[0].hunger = Some(crate::world::CreatureHunger::new(0.0, 1));
            let _ = world.tick_digger(&kwd, id, 0.25, 0.25, &mut JavaRandom::new(14));
            assert_eq!(world.gold_work_target(id), Some(target));
            assert_eq!(world.creatures[0].hunger.unwrap().last_eat_attempt_time, f64::NEG_INFINITY);

            let (kwd, mut world, object, mut rng) = specialized_workshop_delivery();
            world.creatures[0].hunger = Some(crate::world::CreatureHunger::new(0.0, 1));
            let _ = world.tick_digger(&kwd, id, 0.25, 0.25, &mut rng);
            assert_eq!(world.creatures[0].hunger.unwrap().last_eat_attempt_time, f64::NEG_INFINITY);
            assert!(matches!(world.creatures[0].haul_work,
                Some(HaulWork::Crate { object: carried, phase: HaulPhase::Deliver, .. }) if carried == object));
        }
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
        let mut kwd = fixture();
        let mut wall = terrain(WALL, terrain_flag::SOLID | terrain_flag::OWNABLE);
        wall.max_health_type_terrain_id = WALL;
        if let Some(terrains) = kwd.terrain_tiles.as_mut() {
            terrains.insert(WALL, wall);
            let rock = terrains.get_mut(&ROCK).unwrap();
            rock.starting_health = 25;
            rock.max_health = 100;
            rock.max_health_type_terrain_id = WALL;
        }
        let tile = &mut kwd.map.as_mut().unwrap().tiles[7 + 2];
        tile.terrain_id = ROCK;
        tile.player_id = NEUTRAL;
        set_var(&mut kwd, MiscType::ReinforceWallHealth, -300);
        let mut world = World::new(&kwd, &[PLAYER]).unwrap();
        let id = WorldCreatureId(0);
        world.sync_dig_tasks(&kwd, &[(2, 1)]);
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
        assert_eq!(reinforcing.terrain_id, ROCK);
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
                created: Some(serial),
                creature: WorldCreatureId(0),
                start: (0, 0),
                tile: (1, 1),
                work: CandidateWork::Queue(kind),
            }
        }

        fn crate_candidate(points: u32) -> TaskCandidate {
            TaskCandidate {
                points,
                created: None,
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
        drop_crate_with_object_id(world, x, z, owner, 40)
    }

    fn drop_crate_with_object_id(
        world: &mut World, x: f32, z: f32, owner: u8, object_id: u8,
    ) -> WorldObjectId {
        let id = world.push_object(super::super::WorldObject {
            object_id,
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
    fn fetch_object_skips_unreachable_targets() {
        use ok_assets::kwd::catalog::{object_flag, GameObject};

        let mut cases = 0;
        for line in include_str!("../../tests/fixtures/dig_work.trace").lines() {
            let Some(trace) = line.strip_prefix("# fetch-path|") else {
                continue;
            };
            cases += 1;
            let fields: Vec<_> = trace.split('|').collect();
            assert_eq!(fields.len(), 5, "{line}");
            let wall: usize = fields[1].parse().unwrap();
            let first: u16 = fields[2].parse().unwrap();
            let second: u16 = fields[3].parse().unwrap();
            let mut kwd = crate_fetch_kwd();
            kwd.terrain_tiles.as_mut().unwrap().insert(
                11,
                terrain(11, terrain_flag::SOLID | terrain_flag::IMPENETRABLE),
            );
            let map = kwd.map.as_mut().unwrap();
            for row in map.tiles.chunks_mut(map.width as usize) {
                row[wall].terrain_id = 11;
            }
            let definition = GameObject {
                object_id: 40,
                flags: object_flag::OBJECT_TYPE_CRATE | object_flag::PLACEABLE,
                pick_up_priority: 25,
                ..GameObject::default()
            };
            kwd.objects = Some([(40, definition)].into());
            let mut world = World::new(&kwd, &[PLAYER]).expect("world");
            // World::new делает скалу нейтральной. Как и в Java looseCrate,
            // исключаем отказ по владельцу даже при ящике на самой стене.
            for x in [first, second] {
                world.tile_mut(x, 5).unwrap().owner_id = PLAYER;
                assert_eq!(world.tile(x, 5).unwrap().owner_id, PLAYER, "{line}");
            }
            assert_eq!(position_tile(world.creatures[0].pose.position), Some((6, 5)), "{line}");
            let a = drop_crate(&mut world, f32::from(first), 5.0, PLAYER);
            let b = drop_crate(&mut world, f32::from(second), 5.0, PLAYER);
            let worker = WorldCreatureId(0);
            let mut rng = JavaRandom::new(9);
            world.assign_diggers(&kwd, vec![(worker, WorkRequest::Enter)], 0.0, &mut rng);
            let creature = &world.creatures[worker.0];
            let actual = match creature.haul_work {
                Some(HaulWork::FetchObject { object, phase: HaulPhase::Fetch, .. }) => {
                    assert!(object == a || object == b, "{line}");
                    Some(if object == a { first } else { second })
                }
                None => None,
                work => panic!("{line}: unexpected assignment {work:?}"),
            };
            let expected = (fields[4] != "-").then(|| fields[4].parse::<u16>().unwrap());
            assert_eq!(actual, expected, "{line}");
            if let Some(x) = actual {
                let target = creature.navigation().map(|route| route.target);
                assert_eq!(target, (x != 6).then_some((x, 5)), "{line}");
            }
        }
        assert_eq!(cases, 7, "shared fetch path scenarios");
    }

    fn two_pickup_workers(first_x: u16, second_x: u16) -> KwdFile {
        use ok_assets::kwd::catalog::{object_flag, GameObject};

        let mut kwd = crate_fetch_kwd();
        let things = kwd.things.as_mut().unwrap();
        let Thing::KeeperCreature(first) = &mut things[0] else {
            panic!("expected worker placement");
        };
        first.base.pos_x = i32::from(first_x);
        let mut second = first.clone();
        second.base.pos_x = i32::from(second_x);
        things.push(Thing::KeeperCreature(second));
        let definition = GameObject {
            object_id: 40,
            flags: object_flag::OBJECT_TYPE_CRATE | object_flag::PLACEABLE,
            pick_up_priority: 25,
            ..GameObject::default()
        };
        kwd.objects = Some([(40, definition)].into());
        kwd
    }

    fn claimed_pickup(world: &World, id: WorldCreatureId) -> Option<(WorldObjectId, HaulPhase)> {
        match world.creatures[id.0].haul_work {
            Some(HaulWork::FetchObject { object, phase, .. }) => Some((object, phase)),
            None => None,
            other => panic!("unexpected work: {other:?}"),
        }
    }

    #[test]
    fn fetch_object_claims_once_and_uses_alternative() {
        let mut cases = 0;
        for line in include_str!("../../tests/fixtures/dig_work.trace").lines() {
            let Some(trace) = line.strip_prefix("# fetch-claim|") else { continue };
            cases += 1;
            let fields: Vec<_> = trace.split('|').collect();
            assert_eq!(fields.len(), 8, "{line}");
            let kwd = two_pickup_workers(fields[1].parse().unwrap(), fields[2].parse().unwrap());
            let mut world = World::new(&kwd, &[PLAYER]).expect("world");
            let near = drop_crate(&mut world, fields[3].parse().unwrap(), 5.0, PLAYER);
            let far = (fields[4] != "-")
                .then(|| drop_crate(&mut world, fields[4].parse().unwrap(), 5.0, PLAYER));
            let expected = |field| {
                if field == "-" {
                    None
                } else if field == fields[3] {
                    Some(near)
                } else if field == fields[4] {
                    far
                } else {
                    panic!("invalid expected crate: {field}")
                }
            };
            let (a, b) = (WorldCreatureId(0), WorldCreatureId(1));
            let mut rng = JavaRandom::new(9);
            world.assign_diggers(
                &kwd, vec![(a, WorkRequest::Enter), (b, WorkRequest::Enter)], 0.0, &mut rng,
            );
            for (worker, expected_field) in [(a, fields[5]), (b, fields[6])] {
                assert_eq!(
                    claimed_pickup(&world, worker),
                    expected(expected_field).map(|id| (id, HaulPhase::Fetch)),
                    "{line}: worker {}", worker.0,
                );
            }
            if fields[7] != ">" {
                // Live reservation also blocks an independent, later request.
                world.assign_diggers(&kwd, vec![(b, WorkRequest::Enter)], 0.1, &mut rng);
                assert!(claimed_pickup(&world, b).is_none(), "{line}: assigned while occupied");
                world.creatures[a.0].clear_tasks();
                world.creatures[a.0].stop_navigation();
                world.assign_diggers(&kwd, vec![(b, WorkRequest::Enter)], 0.2, &mut rng);
                assert_eq!(
                    claimed_pickup(&world, b),
                    expected(fields[7]).map(|id| (id, HaulPhase::Fetch)),
                    "{line}: released claim",
                );
            }
        }
        assert_eq!(cases, 3, "shared fetch claim scenarios");
    }

    #[test]
    fn fetch_object_reserved_while_carried_and_released_when_carrier_is_removed() {
        let kwd = two_pickup_workers(6, 7);
        let mut world = World::new(&kwd, &[PLAYER]).expect("world");
        let object = drop_crate(&mut world, 6.0, 5.0, PLAYER);
        let (carrier, waiting) = (WorldCreatureId(0), WorldCreatureId(1));
        let mut rng = JavaRandom::new(9);
        world.assign_diggers(&kwd, vec![(carrier, WorkRequest::Enter)], 0.0, &mut rng);
        assert_eq!(claimed_pickup(&world, carrier), Some((object, HaulPhase::Fetch)));
        assert!(world.tick_digger(&kwd, carrier, 0.1, 1.0 / 30.0, &mut rng).is_none());
        assert_eq!(claimed_pickup(&world, carrier), Some((object, HaulPhase::Deliver)));
        world.tick_hauling();
        world.assign_diggers(&kwd, vec![(waiting, WorkRequest::Enter)], 0.2, &mut rng);
        assert!(claimed_pickup(&world, waiting).is_none(), "carried object is unavailable");
        let stale_work = world.creatures[carrier.0].haul_work;
        world.remove_creature(&kwd, carrier);
        assert!(world.creatures[carrier.0].removed);
        assert!(world.creatures[carrier.0].haul_work.is_none());
        assert!(world.object(object).is_some(), "cancelled delivery leaves the object");
        // Defensive check: an old task on a removed slot must not retain a claim.
        world.creatures[carrier.0].haul_work = stale_work;
        world.assign_diggers(&kwd, vec![(waiting, WorkRequest::Enter)], 0.3, &mut rng);
        assert_eq!(claimed_pickup(&world, waiting), Some((object, HaulPhase::Fetch)));
    }

    #[test]
    fn fetch_object_requires_placeable_and_uses_tile_owner() {
        use ok_assets::kwd::catalog::object_flag;

        let mut count = 0;
        let mut differences = Vec::new();
        for line in include_str!("../../tests/fixtures/dig_work.trace").lines() {
            let Some(trace) = line.strip_prefix("# fetch-eligible|") else { continue };
            count += 1;
            let fields: Vec<_> = trace.split('|').collect();
            assert_eq!(fields.len(), 6, "{line}");
            let owner = fields[1].parse::<u8>().unwrap();
            let tile_owner = fields[2].parse::<u8>().unwrap();
            let mut kwd = two_pickup_workers(6, 7);
            let Some(Thing::KeeperCreature(second)) =
                kwd.things.as_mut().and_then(|things| things.get_mut(1)) else {
                    panic!("second worker placement");
                };
            second.player_id = 4;
            // A separate free workshop for player 4. Occupancy remains zero.
            let map = kwd.map.as_mut().unwrap();
            let width = map.width as usize;
            for y in 1..=3 {
                for x in 8..=10 {
                    let tile = &mut map.tiles[width * y + x];
                    tile.terrain_id = 10;
                    tile.player_id = 4;
                }
            }
            let definition = kwd.objects.as_mut().unwrap().get_mut(&40).unwrap();
            definition.flags = object_flag::OBJECT_TYPE_CRATE;
            if fields[3] == "1" {
                definition.flags |= object_flag::PLACEABLE;
            }
            if fields[4] == "1" {
                definition.flags |= object_flag::CAN_BE_PICKED_UP;
            }
            let mut world = World::new(&kwd, &[PLAYER, 4]).unwrap_or_else(|| panic!("{line}: world"));
            // Set current ownership after loading, as Java does. Loading a floor
            // encoded for a nonparticipant can replace its terrain entirely.
            world.tile_mut(5, 5).unwrap().owner_id = tile_owner;
            let candidate = drop_crate(&mut world, 5.0, 5.0, owner);
            assert_eq!(world.object(candidate).unwrap().owner_id, owner, "{line}");
            assert_eq!(world.tile(5, 5).unwrap().owner_id, tile_owner, "{line}");
            for player in [PLAYER, 4] {
                assert!(world.rooms.iter().enumerate().any(|(index, room)| {
                    room.owner_id == player && room.room_id == manufacture::WORKSHOP_ROOM_ID
                        && world.crate_capacity(&kwd, index as u32) > 0
                        && world.workshop_crate_count(index as u32) == 0
                }), "{line}: player {player} has empty crate capacity");
            }
            let (first, second) = (WorldCreatureId(0), WorldCreatureId(1));
            assert_eq!(world.creatures[first.0].owner_id, PLAYER, "{line}");
            assert_eq!(world.creatures[second.0].owner_id, 4, "{line}");
            let mut rng = JavaRandom::new(9);
            world.assign_diggers(
                &kwd, vec![(first, WorkRequest::Enter), (second, WorkRequest::Enter)], 0.0, &mut rng,
            );
            let assignments: Vec<_> = [first, second].into_iter().filter_map(|id| {
                claimed_pickup(&world, id).map(|(object, phase)| {
                    assert_eq!((object, phase), (candidate, HaulPhase::Fetch), "{line}");
                    world.creatures[id.0].owner_id
                })
            }).collect();
            let expected: Vec<_> = if fields[5] == "-" { Vec::new() }
                else { vec![fields[5].parse::<u8>().unwrap()] };
            if assignments != expected {
                differences.push(format!("{line}: {assignments:?} != {expected:?}"));
            }
        }
        assert_eq!(count, 8, "shared fetch eligibility scenarios");
        assert!(differences.is_empty(), "{}", differences.join("\n"));
    }

    #[test]
    fn fetch_object_without_definition_keeps_fallback() {
        let mut kwd = crate_fetch_kwd();
        let mut world = World::new(&kwd, &[PLAYER]).expect("world");
        let id = drop_crate(&mut world, 5.0, 5.0, PLAYER);
        for objects in [None, Some(std::collections::BTreeMap::new())] {
            kwd.objects = objects;
            let pathfinder =
                PathFinder::new(&world, &kwd, world.creature_agent(&kwd, &world.creatures[0]));
            assert_eq!(
                world
                    .fetch_object_candidates(&kwd, (6, 5), PLAYER, &pathfinder)
                    .into_iter()
                    .min_by_key(|candidate| candidate.0),
                Some((101, id, (5, 5)))
            );
        }
    }

    #[test]
    fn fetch_object_uses_shared_pickup_priority() {
        use ok_assets::kwd::catalog::GameObject;

        let mut cases = 0;
        for line in include_str!("../../tests/fixtures/dig_work.trace").lines() {
            let Some(trace) = line.strip_prefix("# pickup|") else {
                continue;
            };
            cases += 1;
            let fields: Vec<_> = trace.split('|').collect();
            assert_eq!(fields.len(), 6, "{line}");
            let name = fields[0];
            let near_priority = fields[1].parse::<u8>().expect("near priority");
            let far_priority = fields[2].parse::<u8>().expect("far priority");
            let mut kwd = crate_fetch_kwd();
            kwd.objects = Some(
                [(40, near_priority), (41, far_priority)]
                    .into_iter()
                    .map(|(object_id, pick_up_priority)| {
                        let definition = GameObject {
                            object_id,
                            flags: object_flag::OBJECT_TYPE_CRATE | object_flag::PLACEABLE,
                            pick_up_priority,
                            ..GameObject::default()
                        };
                        (object_id, definition)
                    })
                    .collect(),
            );
            let mut world = World::new(&kwd, &[PLAYER]).expect("world");
            let worker = WorldCreatureId(0);
            let near = drop_crate(&mut world, 5.0, 5.0, PLAYER);
            let pathfinder =
                PathFinder::new(&world, &kwd, world.creature_agent(&kwd, &world.creatures[worker.0]));
            assert_eq!(
                world
                    .fetch_object_candidates(&kwd, (6, 5), PLAYER, &pathfinder)
                    .into_iter()
                    .min_by_key(|candidate| candidate.0),
                Some((fields[3].parse().expect("near score"), near, (5, 5))),
                "{name}"
            );
            let far = drop_crate_with_object_id(&mut world, 3.0, 5.0, PLAYER, 41);
            let (expected_id, expected_points) = match fields[5] {
                "near" => (near, fields[3]),
                "far" => (far, fields[4]),
                other => panic!("invalid winner: {other}"),
            };
            let pathfinder =
                PathFinder::new(&world, &kwd, world.creature_agent(&kwd, &world.creatures[worker.0]));
            let (points, object_id, _) = world
                .fetch_object_candidates(&kwd, (6, 5), PLAYER, &pathfinder)
                .into_iter()
                .min_by_key(|candidate| candidate.0)
                .expect("fetch candidate");
            assert_eq!(points, expected_points.parse::<u32>().unwrap(), "{name}");
            assert_eq!(object_id, expected_id, "{name}");
            let mut rng = JavaRandom::new(9);
            world.assign_diggers(&kwd, vec![(worker, WorkRequest::Enter)], 0.0, &mut rng);
            assert!(matches!(
                world.creatures[worker.0].haul_work,
                Some(HaulWork::FetchObject { object, .. }) if object == expected_id
            ), "{name}");
        }
        assert_eq!(cases, 4, "shared pickup priority scenarios");
    }

    /// Порт `FetchObjectTask` + `CarryObjectToStorageTask` +
    /// `RoomCrateControl.addItem`: сброшенный рабочим ящик — на полу
    /// Мастерской и вне её — подбирается и возвращается в штабель;
    /// вместимость штабеля учитывается.
    #[test]
    fn dropped_crate_is_fetched_back_to_workshop_stack() {
        // (5,5) — пол хранителя вне Мастерской, (1,3) — пол Мастерской.
        for (x, z) in [(5.0, 5.0), (1.0, 3.0)] {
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
            let crate_object = drop_crate(&mut world, x, z, PLAYER);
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
            let Some(HaulWork::FetchObject { storage: Some(_), phase: HaulPhase::Deliver, .. }) =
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
            world.creatures[worker.0].pose.position = [1.0, 1.0];
            world.creatures[worker.0].stop_navigation();
            let _ = world.tick_digger(&kwd, worker, 0.2, 1.0 / 30.0, &mut rng);
            assert!(world.creatures[worker.0].haul_work.is_none());
            let storage = &world.workshops[&room_index];
            assert_eq!(storage.crates.len(), 1, "ящик в штабеле");
            assert_eq!(storage.crates[0].object, crate_object);
            assert_eq!(storage.crates[0].kind, ResearchableType::Trap);
            let stored = world.object(crate_object).expect("crate");
            assert_eq!(stored.owner_id, PLAYER);
            assert_eq!(stored.position, [1.0, super::super::FLOOR_HEIGHT, 1.0]);
        }
    }

    #[test]
    fn workshop_crate_stack_delivery_honors_the_selected_tile() {
        for fills_in_transit in [false, true] {
            let kwd = crate_fetch_kwd();
            let mut world = World::new(&kwd, &[PLAYER]).expect("world");
            let room_index = world.rooms.iter().position(|room|
                room.room_id == manufacture::WORKSHOP_ROOM_ID).unwrap() as u32;
            let worker = WorldCreatureId(0);
            let mut rng = JavaRandom::new(9);
            let object = drop_crate(&mut world, 6.0, 5.0, PLAYER);
            world.assign_diggers(&kwd, vec![(worker, WorkRequest::Enter)], 0.0, &mut rng);
            assert_eq!(claimed_pickup(&world, worker), Some((object, HaulPhase::Fetch)));
            let _ = world.tick_digger(&kwd, worker, 0.1, 1.0 / 30.0, &mut rng);
            let Some(HaulWork::FetchObject {
                storage: Some((room, selected)), phase: HaulPhase::Deliver, ..
            }) = world.creatures[0].haul_work else { panic!("delivery not assigned") };
            assert_eq!(room, room_index);
            let alternate = world.rooms[room_index as usize].coordinates.iter().copied().find(|&p|
                p != selected && p != (2, 2) && room_accessible(&world, &kwd, None, p, room_index)
            ).unwrap();
            let seed = drop_crate(&mut world, 6.0, 5.0, PLAYER);
            world.store_workshop_crate(&kwd, room_index, seed, ResearchableType::Trap, 1, None);
            // Simulate a different delivery's valid stacking tile, without
            // touching task reservations or the carrier's existing waypoint.
            let p = world.objects[seed.0].as_mut().unwrap();
            p.position[0] = f32::from(alternate.0);
            p.position[2] = f32::from(alternate.1);
            if fills_in_transit {
                // Set up a complete third-party stack on the reserved tile.
                // The seed already on the other tile must remain available.
                for _ in 0..3 {
                    let id = drop_crate(&mut world, 6.0, 5.0, PLAYER);
                    world.store_workshop_crate(&kwd, room_index, id, ResearchableType::Trap, 1, None);
                    let p = world.objects[id.0].as_mut().unwrap();
                    p.position[0] = f32::from(selected.0);
                    p.position[2] = f32::from(selected.1);
                }
            }
            assert_eq!(claimed_pickup(&world, worker), Some((object, HaulPhase::Deliver)));
            world.creatures[0].pose.position = center(selected);
            world.creatures[0].stop_navigation();
            let _ = world.tick_digger(&kwd, worker, 0.2, 1.0 / 30.0, &mut rng);
            assert!(world.find_crate(object).is_some());
            let stored = world.object(object).unwrap();
            let expected = if fills_in_transit { alternate } else { selected };
            assert_eq!(position_tile([stored.position[0], stored.position[2]]), Some(expected),
                "fills_in_transit={fills_in_transit}");
        }
    }

    #[test]
    fn workshop_crate_stack_skips_saturated_room_in_distance_tie() {
        for saturated in [false, true] {
            let mut kwd = crate_fetch_kwd();
            let map = kwd.map.as_mut().unwrap();
            for y in 1..=3 {
                for x in 7..=9 {
                    map.tiles[y * map.width as usize + x].terrain_id = 10;
                }
            }
            let Thing::KeeperCreature(worker) = &mut kwd.things.as_mut().unwrap()[0] else {
                panic!("expected worker placement");
            };
            worker.base.pos_x = 5;
            worker.base.pos_y = 2;
            let mut world = World::new(&kwd, &[PLAYER]).unwrap();
            let room_ids: Vec<_> = world.rooms.iter().enumerate()
                .filter(|(_, room)| room.room_id == manufacture::WORKSHOP_ROOM_ID)
                .map(|(index, _)| index as u32)
                .collect();
            let [first, second] = room_ids[..] else { panic!("two workshops required") };
            let source = (5, 2);
            let score = |id: u32| world.rooms[id as usize].coordinates.iter()
                .map(|&p| distance(source, p)).min().unwrap();
            assert_eq!((score(first), score(second)), (2, 2));
            let first_spot = world.free_crate_spot(&kwd, first).expect("viable first room");
            let room = &world.rooms[second as usize];
            let (floor, _) = world.room_furniture_tiles(&kwd, room);
            let legal: Vec<_> = room.coordinates.iter().copied()
                .filter(|p| !floor.contains(p) && room_accessible(&world, &kwd, None, *p, second))
                .collect();
            let furniture = world.objects().find(|(_, o)| o.object_id == 31).unwrap().1.clone();
            for &(x, z) in &legal[3..] {
                world.push_object(WorldObject {
                    position: [f32::from(x), furniture.position[1], f32::from(z)],
                    ..furniture.clone()
                });
            }
            world.register_workshop_room(&kwd, second);
            assert_eq!(world.crate_capacity(&kwd, second), 9);
            let second_spot = world.free_crate_spot(&kwd, second).expect("viable second room");
            if saturated {
                let (x, z) = legal[2];
                world.push_object(WorldObject {
                    position: [f32::from(x), furniture.position[1], f32::from(z)],
                    ..furniture
                });
                for _ in 0..6 {
                    let object = drop_crate(&mut world, 5.0, 2.0, PLAYER);
                    world.store_workshop_crate(&kwd, second, object, ResearchableType::Trap, 1, None);
                }
                assert_eq!(world.workshop_crate_count(second), 6);
                assert_eq!(world.crate_capacity(&kwd, second), 9);
                assert_eq!(world.free_crate_spot(&kwd, second), None);
            }

            let object = drop_crate(&mut world, 5.0, 2.0, PLAYER);
            let worker = WorldCreatureId(0);
            let mut rng = JavaRandom::new(9);
            world.assign_diggers(&kwd, vec![(worker, WorkRequest::Enter)], 0.0, &mut rng);
            assert_eq!(claimed_pickup(&world, worker), Some((object, HaulPhase::Fetch)));
            let _ = world.tick_digger(&kwd, worker, 0.1, 1.0 / 30.0, &mut rng);
            let expected = if saturated { (first, first_spot) } else { (second, second_spot) };
            assert!(matches!(
                world.creatures[0].haul_work,
                Some(HaulWork::FetchObject {
                    object: picked, storage: Some(target), phase: HaulPhase::Deliver,
                }) if picked == object && target == expected
            ), "saturated={saturated}: expected {expected:?}, got {:?}", world.creatures[0].haul_work);
            world.creatures[0].pose.position = center(expected.1);
            world.creatures[0].stop_navigation();
            let _ = world.tick_digger(&kwd, worker, 0.2, 1.0 / 30.0, &mut rng);
            assert_eq!(world.find_crate(object).map(|(room, _)| room), Some(expected.0));
        }
    }

    fn workshop_restack_fixture() -> (KwdFile, World, u32, [WorldObjectId; 4]) {
        use ok_assets::kwd::catalog::GameObject;

        let mut kwd = crate_fetch_kwd();
        let trap = haul_kwd().things.unwrap().into_iter()
            .find(|thing| matches!(thing, Thing::Trap(_))).unwrap();
        kwd.things.as_mut().unwrap().push(trap);
        kwd.traps = haul_kwd().traps;
        // Distinct, exactly representable widths prove that restacking uses
        // the first surviving crate's width, not the one that was picked up.
        kwd.objects = Some([(40, 0.25), (41, 0.375), (42, 0.5), (43, 0.25)]
            .into_iter().map(|(id, width)| (id, GameObject {
                object_id: id, width, hp: 10, ..GameObject::default()
            })).collect());
        let mut world = World::new(&kwd, &[PLAYER]).unwrap();
        let room = world.rooms.iter().position(|room| room.room_id == manufacture::WORKSHOP_ROOM_ID).unwrap() as u32;
        let (other_x, other_z) = (2, 1);
        let ids = std::array::from_fn(|index| {
            let kind = 40 + index as u8;
            let id = drop_crate_with_object_id(&mut world, 5.0, 5.0, PLAYER, kind);
            let object = world.objects[id.0].as_mut().unwrap();
            object.health = crate::world::object_health(&kwd, kind);
            object.rotation = index as f32 * 0.25;
            world.store_workshop_crate(&kwd, room, id, ResearchableType::Trap, 1,
                (index == 3).then_some((other_x, other_z)));
            id
        });
        let floor = crate::world::FLOOR_HEIGHT;
        let layout = [[1.0-0.135, floor, 1.0], [1.0+0.135, floor, 1.0],
            [1.0, floor+0.25, 1.0], [2.0, floor, 1.0]];
        for (id, position) in ids.into_iter().zip(layout) {
            assert_eq!(world.object(id).unwrap().position, position);
        }
        assert_eq!(world.workshop_crate_count(room), 4);
        assert_eq!(world.free_crate_spot(&kwd, room), Some((other_x, other_z)));
        (kwd, world, room, ids)
    }

    fn assert_workshop_restack(
        kwd: &KwdFile, world: &World, room: u32, ids: [WorldObjectId; 4], removed_index: usize,
    ) {
        let expected: Vec<_> = ids.into_iter().enumerate()
            .filter(|&(index, _)| index != removed_index)
            .collect();
        let survivors: Vec<_> = world.workshops[&room].crates.iter().map(|entry| entry.object).collect();
        assert_eq!(survivors, expected.iter().map(|&(_, id)| id).collect::<Vec<_>>());
        assert_eq!(world.workshop_crate_count(room), 3);
        assert_eq!(world.free_crate_spot(kwd, room), Some((1, 1)));
        let floor = crate::world::FLOOR_HEIGHT;
        let width = if removed_index == 0 { 0.375_f32 } else { 0.25_f32 };
        let offset = (width + 0.02) / 2.0;
        let layout = [[1.0-offset, floor, 1.0], [1.0+offset, floor, 1.0], [2.0, floor, 1.0]];
        for ((index, id), position) in expected.into_iter().zip(layout) {
            let obj = world.object(id).unwrap();
            assert_eq!(obj.position, position, "removed index {removed_index}, survivor {index}");
            assert_eq!(obj.owner_id, PLAYER);
            assert_eq!(obj.object_id, 40 + index as u8);
            assert_eq!(obj.rotation, index as f32 * 0.25);
            assert_eq!(obj.health.unwrap().current, 10);
            let component = world.crate_components.get(&id.0).unwrap();
            assert_eq!((component.kind, component.type_id), (ResearchableType::Trap, 1));
        }
    }

    #[test]
    fn workshop_restack_on_specialized_pickup() {
        for removed in 0..3 {
            let (kwd, mut world, room, ids) = workshop_restack_fixture();
            let worker = WorldCreatureId(0);
            let selected = ids[removed];
            let blueprint = BlueprintRef::Trap(0);
            let capacity = world.crate_capacity(&kwd, room);
            world.creatures[0].haul_work = Some(HaulWork::Crate {
                object: selected, blueprint, phase: HaulPhase::Fetch,
            });
            world.creatures[0].pose.position = center((1, 1));
            let mut rng = JavaRandom::new(9);
            let _ = world.tick_digger(&kwd, worker, 0.1, 1.0 / 30.0, &mut rng);
            assert!(matches!(world.creatures[0].haul_work,
                Some(HaulWork::Crate { object, phase: HaulPhase::Deliver, .. }) if object == selected));
            assert!(world.find_crate(selected).is_none());
            assert!(world.object(selected).is_some());
            assert!(world.crate_components.contains_key(&selected.0));
            assert_eq!(world.crate_capacity(&kwd, room), capacity);
            assert_workshop_restack(&kwd, &world, room, ids, removed);
        }
    }

    #[test]
    fn workshop_restack_on_stored_crate_destruction() {
        for removed in 0..3 {
            let (kwd, mut world, room, ids) = workshop_restack_fixture();
            let capacity = world.crate_capacity(&kwd, room);
            // Run the real damage path, not a manual storage vector mutation.
            assert!(world.damage_object(ids[removed], 10));
            world.tick_health(&kwd, 0.1, 1.0 / 30.0);
            assert!(world.object(ids[removed]).is_none());
            assert!(world.find_crate(ids[removed]).is_none());
            assert_eq!(world.crate_capacity(&kwd, room), capacity);
            assert_workshop_restack(&kwd, &world, room, ids, removed);

            let survivors: Vec<_> = ids[..3].iter().enumerate()
                .filter_map(|(i, &id)| (i != removed).then_some(id)).collect();
            assert!(world.damage_object(survivors[0], 10));
            world.tick_health(&kwd, 0.2, 1.0 / 30.0);
            assert_eq!(world.object(survivors[1]).unwrap().position,
                [1.0, crate::world::FLOOR_HEIGHT, 1.0]);
            assert_eq!(world.object(ids[3]).unwrap().position,
                [2.0, crate::world::FLOOR_HEIGHT, 1.0]);
        }
    }

    /// A real workshop contains a placeable trap crate. Put two workers and
    /// a trap blueprint on its land, without forcing any task or Stored state.
    fn specialized_workshop_delivery() -> (KwdFile, World, WorldObjectId, JavaRandom) {
        let mut kwd = two_pickup_workers(6, 7);
        let mut trap_source = haul_kwd();
        kwd.traps = trap_source.traps.take();
        let trap = trap_source.things.take().unwrap().into_iter()
            .find(|thing| matches!(thing, Thing::Trap(_)))
            .expect("trap blueprint fixture");
        kwd.things.as_mut().unwrap().push(trap);
        let mut world = World::new(&kwd, &[PLAYER]).expect("world");
        let object = drop_crate(&mut world, 5.0, 5.0, PLAYER);
        let room = world.rooms.iter().position(|room| {
            room.room_id == manufacture::WORKSHOP_ROOM_ID
        }).expect("workshop") as u32;
        world.store_workshop_crate(&kwd, room, object, ResearchableType::Trap, 1, None);
        assert!(world.find_crate(object).is_some());
        let (first, second) = (WorldCreatureId(0), WorldCreatureId(1));
        let mut rng = JavaRandom::new(9);
        world.assign_diggers(&kwd, vec![(first, WorkRequest::Enter)], 0.0, &mut rng);
        assert!(matches!(
            world.creatures[first.0].haul_work,
            Some(HaulWork::Crate { object: reserved, phase: HaulPhase::Fetch, .. })
                if reserved == object
        ), "first worker reserved specialized delivery without leaving storage");

        world.assign_diggers(&kwd, vec![(second, WorkRequest::Enter)], 0.02, &mut rng);
        assert!(world.creatures[second.0].haul_work.is_none());
        assert!(world.find_crate(object).is_some(), "reservation is not yet pickup");

        let [x, _, z] = world.object(object).expect("stored crate").position;
        world.creatures[first.0].pose.position = [x, z];
        world.creatures[first.0].stop_navigation();
        let _ = world.tick_digger(&kwd, first, 0.1, 1.0 / 30.0, &mut rng);
        assert!(world.find_crate(object).is_none(), "actual specialized pickup frees workshop slot");
        assert!(matches!(
            world.creatures[first.0].haul_work,
            Some(HaulWork::Crate { object: carried, phase: HaulPhase::Deliver, .. })
                if carried == object
        ));
        world.creatures[first.0].pose.position = [5.0, 5.0];
        world.tick_hauling();
        assert_eq!(world.object(object).expect("carried crate").position, [5.0, super::super::FLOOR_HEIGHT, 5.0]);
        (kwd, world, object, rng)
    }

    #[test]
    fn live_specialized_carrier_excludes_generic_pickup_of_the_same_crate() {
        let (kwd, mut world, object, mut rng) = specialized_workshop_delivery();
        let second = WorldCreatureId(1);
        world.assign_diggers(&kwd, vec![(second, WorkRequest::Enter)], 0.2, &mut rng);
        if let Some((picked, phase)) = claimed_pickup(&world, second) {
            assert_eq!((picked, phase), (object, HaulPhase::Fetch));
            let [x, _, z] = world.object(object).expect("still carried").position;
            world.creatures[second.0].pose.position = [x, z];
            world.creatures[second.0].stop_navigation();
            let _ = world.tick_digger(&kwd, second, 0.23, 1.0 / 30.0, &mut rng);
            assert_eq!(
                claimed_pickup(&world, second), None,
                "second worker reached the moving specialized crate and entered generic pickup/delivery while first carried it",
            );
            panic!("second worker was assigned a generic pickup for the active specialized crate");
        }
        // The restriction is for one exact object, not the carrier's tile,
        // room capacity or crate kind.
        let other = drop_crate(&mut world, 5.0, 5.0, PLAYER);
        world.assign_diggers(&kwd, vec![(second, WorkRequest::Enter)], 0.26, &mut rng);
        assert_eq!(claimed_pickup(&world, second), Some((other, HaulPhase::Fetch)));
        assert!(matches!(
            world.creatures[0].haul_work,
            Some(HaulWork::Crate { object: carried, phase: HaulPhase::Deliver, .. })
                if carried == object
        ));
    }

    #[test]
    fn selling_blueprint_and_letting_the_carrier_cancel_releases_the_crate() {
        let (kwd, mut world, object, mut rng) = specialized_workshop_delivery();
        assert!(world.sell_trap(&kwd, (9, 6), PLAYER));
        let first = WorldCreatureId(0);
        let _ = world.tick_digger(&kwd, first, 0.2, 1.0 / 30.0, &mut rng);
        assert!(world.creatures[first.0].haul_work.is_none(), "invalid blueprint cancelled by actual worker tick");
        assert!(world.object(object).is_some());
        assert!(world.find_crate(object).is_none());
        let second = WorldCreatureId(1);
        world.assign_diggers(&kwd, vec![(second, WorkRequest::Enter)], 0.23, &mut rng);
        assert_eq!(claimed_pickup(&world, second), Some((object, HaulPhase::Fetch)));
    }

    #[test]
    fn death_releases_a_specialized_carried_crate_without_restoring_storage() {
        let (kwd, mut world, object, mut rng) = specialized_workshop_delivery();
        let first = WorldCreatureId(0);
        world.process_death(&kwd, first);
        assert_eq!(world.creatures[first.0].condition, CreatureCondition::Dead);
        assert!(world.creatures[first.0].haul_work.is_none());
        assert!(world.object(object).is_some());
        assert!(world.find_crate(object).is_none());
        let second = WorldCreatureId(1);
        world.assign_diggers(&kwd, vec![(second, WorkRequest::Enter)], 0.2, &mut rng);
        assert_eq!(claimed_pickup(&world, second), Some((object, HaulPhase::Fetch)));
    }

    #[test]
    fn workshop_crate_leaves_generic_fetch_queue_after_delivery() {
        use ok_assets::kwd::catalog::{object_flag, GameObject};

        let mut kwd = crate_fetch_kwd();
        kwd.objects = Some(
            [(
                40,
                GameObject {
                    object_id: 40,
                    flags: object_flag::PLACEABLE,
                    pick_up_priority: 10,
                    ..GameObject::default()
                },
            )]
            .into(),
        );
        let mut world = World::new(&kwd, &[PLAYER]).expect("world");
        let worker = WorldCreatureId(0);
        let dropped_tile = (5, 5);
        let drop_position = center(dropped_tile);
        let object = drop_crate(&mut world, drop_position[0], drop_position[1], PLAYER);
        let mut rng = JavaRandom::new(9);

        world.assign_diggers(&kwd, vec![(worker, WorkRequest::Enter)], 0.0, &mut rng);
        assert!(matches!(
            world.creatures[worker.0].haul_work,
            Some(HaulWork::FetchObject { object: assigned, phase: HaulPhase::Fetch, .. })
                if assigned == object
        ), "loose placeable crate starts a generic fetch");

        world.creatures[worker.0].pose.position = drop_position;
        world.creatures[worker.0].stop_navigation();
        let _ = world.tick_digger(&kwd, worker, 0.1, 1.0 / 30.0, &mut rng);
        let Some(HaulWork::FetchObject {
            object: carried,
            storage: Some((room, stack_tile)),
            phase: HaulPhase::Deliver,
        }) = world.creatures[worker.0].haul_work else {
            panic!("generic fetch should become delivery to an available workshop");
        };
        assert_eq!(carried, object);
        assert!(world.crate_capacity(&kwd, room) > 1, "fixture leaves storage capacity after delivery");
        world.creatures[worker.0].pose.position = center(stack_tile);
        world.creatures[worker.0].stop_navigation();
        let _ = world.tick_digger(&kwd, worker, 0.2, 1.0 / 30.0, &mut rng);
        assert!(world.creatures[worker.0].haul_work.is_none());
        assert_eq!(
            world.workshops[&room].crates.iter().map(|krate| krate.object).collect::<Vec<_>>(),
            vec![object],
        );

        // Another idle pass may not pick up an item already accepted by its
        // workshop, even though that workshop is not full.
        world.creatures[worker.0].pose.position = center((6, 5));
        world.creatures[worker.0].stop_navigation();
        world.assign_diggers(&kwd, vec![(worker, WorkRequest::Enter)], 0.3, &mut rng);
        let reassignment = &world.creatures[worker.0].haul_work;
        assert!(
            reassignment.is_none(),
            "stored Workshop crate {object:?} was requeued as a generic fetch: {reassignment:?}",
        );

        // Another loose crate on precisely the same floor tile is eligible.
        // Storage belongs to the object ID, not the tile or the room.
        let stack = center(stack_tile);
        let released = drop_crate(&mut world, stack[0], stack[1], PLAYER);
        world.assign_diggers(&kwd, vec![(worker, WorkRequest::Enter)], 0.4, &mut rng);
        assert!(matches!(
            world.creatures[worker.0].haul_work,
            Some(HaulWork::FetchObject { object, phase: HaulPhase::Fetch, .. })
                if object == released
        ), "a different loose crate on the stored crate's tile remains eligible");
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

    /// Без каталога сохраняется прежний консервативный допуск Rust.
    /// При известном PLACEABLE нейтральный объект на своей земле доступен.
    #[test]
    fn neutral_crate_without_definition_keeps_ownership_fallback() {
        let kwd = crate_fetch_kwd();
        assert!(kwd.objects.is_none());
        let mut world = World::new(&kwd, &[PLAYER]).expect("world");
        drop_crate(&mut world, 1.0, 3.0, super::super::NEUTRAL_PLAYER_ID);
        let mut rng = JavaRandom::new(9);
        world.assign_diggers(&kwd, vec![(WorldCreatureId(0), WorkRequest::Enter)], 0.0, &mut rng);
        assert!(
            world.creatures[0].haul_work.is_none(),
            "без определения нейтральный ящик не подбирается"
        );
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

    fn worker_party_follow_fixture(fighter: bool, hostile_trap: bool) -> (KwdFile, World, [WorldCreatureId; 3]) {
        use ok_assets::kwd::things::{objective, GoodCreature, HeroParty};
        let (mut kwd, good) = (fixture(), crate::keeper::GOOD_PLAYER_ID as u8);
        kwd.things.as_mut().unwrap().clear();
        if fighter {
            let def = kwd.creatures.as_mut().unwrap().get_mut(&1).unwrap();
            def.fight_style = 1;
            def.melee_damage = 10;
            def.melee_range = 1.0;
            def.attributes.distance_can_see = 4.0;
        }
        if hostile_trap {
            use ok_assets::kwd::catalog2::Trap;
            use ok_assets::kwd::things::TrapThing;
            kwd.traps = Some([(1, Trap { trap_id: 1, health: 100, ..Trap::default() })].into());
            kwd.things.as_mut().unwrap().push(Thing::Trap(TrapThing {
                trap_id: 1, pos_x: 2, pos_y: 1, number_of_shots: 1, player_id: PLAYER,
                ..TrapThing::default()
            }));
        }
        let mut world = World::new(&kwd, &[PLAYER, good]).unwrap();
        let party = HeroParty {
            id: 7,
            hero_party_members: [
                (1, thing_creature_flag::LEADER, objective::WAIT),
                (2, thing_creature_flag::FOLLOWER, objective::NONE),
                (5, thing_creature_flag::FOLLOWER, objective::NONE),
            ].into_iter().map(|(x, flag, objective)| GoodCreature {
                base: CreatureThing {
                    pos_x: x, pos_y: 1, creature_id: 1, level: 1,
                    initial_health: 100, flags: flag | if fighter { thing_creature_flag::WILL_FIGHT } else { 0 },
                    ..CreatureThing::default()
                },
                objective,
                ..GoodCreature::default()
            }).collect(),
            ..HeroParty::default()
        };
        let ids: [WorldCreatureId; 3] = world.spawn_hero_party(&kwd, &party).try_into().unwrap();
        assert!(ids.iter().all(|id| world.creatures[id.0].worker && world.creatures[id.0].owner_id == good));
        assert!(world.creatures[ids[0].0].is_leader);
        assert!(world.creatures[ids[0].0].party_id.is_some());
        (kwd, world, ids)
    }

    #[test]
    fn worker_party_follow_prefers_living_leader_and_only_navigates_when_far() {
        use crate::level_simulation::LevelSimulation;
        use crate::world::AiState;
        use std::time::Duration;
        let (kwd, mut world, [leader, near, far]) = worker_party_follow_fixture(false, false);
        let mut simulation = LevelSimulation::new(&world, 21);
        simulation.advance_to(&mut world, &kwd, Duration::from_millis(35), |tick, world| {
            let lead = &world.creatures[leader.0];
            assert!(lead.is_leader);
            assert_ne!(lead.ai_state, Some(AiState::Follow));
            assert!(lead.follow_target.is_none());
            for id in [near, far] {
                let follower = &world.creatures[id.0];
                assert_eq!(follower.follow_target, Some(leader), "tick {tick} id={id:?}");
                assert_eq!(follower.ai_state, Some(AiState::Follow));
                assert_eq!(follower.recorded_state, Some(AiState::Follow));
                assert_eq!(follower.hero_objective_kind, ok_assets::kwd::things::objective::NONE);
                assert!(!follower.has_task());
                assert!(world.gold_work_target(id).is_none());
            }
            assert!(world.creatures[near.0].navigation().is_none());
            let route = world.creatures[far.0].navigation().expect("distant follower has a route");
            assert!(route.target.0.abs_diff(1) <= 1 && route.target.1.abs_diff(1) <= 1);
        });
    }

    #[test]
    fn worker_party_follow_yields_to_initial_visible_hostile_trap_for_fighter() {
        use crate::level_simulation::LevelSimulation;
        use crate::world::AiState;
        use std::time::Duration;
        for hostile_trap in [false, true] {
            let (kwd, mut world, [leader, worker, _]) = worker_party_follow_fixture(true, hostile_trap);
            assert!(world.creatures[worker.0].fighter && !world.creatures[worker.0].peaceful);
            assert_eq!(world.traps.len(), usize::from(hostile_trap));
            let mut sim = LevelSimulation::new(&world, 21);
            sim.advance_to(&mut world, &kwd, Duration::from_millis(1), |_, world| {
                let actor = &world.creatures[worker.0];
                if hostile_trap {
                    assert_eq!(actor.ai_state, Some(AiState::MeleeAttack));
                    assert!(actor.follow_target.is_none());
                    assert!(world.traps[0].health < 100);
                } else {
                    assert_eq!(actor.ai_state, Some(AiState::Follow));
                    assert_eq!(actor.follow_target, Some(leader));
                }
            });
        }
    }

    #[test]
    fn worker_party_follow_does_not_take_keeper_worker_out_of_worker_queue() {
        let kwd = fixture();
        let mut world = World::new(&kwd, &[PLAYER]).unwrap();
        let id = WorldCreatureId(0);
        let request = world.tick_digger(&kwd, id, 1.0 / 30.0, 1.0 / 30.0, &mut JavaRandom::new(21));
        assert_eq!(request, Some(WorkRequest::Enter));
        assert!(world.creatures[0].follow_target.is_none());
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
