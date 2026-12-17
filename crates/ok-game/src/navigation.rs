//! Порт навигации: `MapIndexedGraph`, `MapDistance`, `MapPathFinder`,
//! `NavigationService`
//! (`toniarts.openkeeper.game.navigation`).
//!
//! A* по тайлам (4/8 соседей, диагонали только если оба ортогональных
//! соседа проходимы), стоимости через `INavigable`.
//!
//! Оригинал: Copyright (C) 2014-2015 OpenKeeper, GPL-3.0-or-later.

use std::any::TypeId;
use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::Arc;

use ok_assets::kwd::catalog::TileConstruction;
use ok_assets::kwd::terrain::{terrain_flag, Terrain};
use ok_assets::kwd::KwdFile;

use crate::movement::{position_tile, PlanePoint, Route, RoutePlan, RouteRequest};
use crate::world::{World, WorldDoorId};

mod random;
pub use random::JavaRandom;

/// Порт `INavigable`: DEFAULT_COST.
pub const DEFAULT_COST: f32 = 1.0;
/// Порт `INavigable`: WATER_COST.
pub const WATER_COST: f32 = 1.4;
/// Порт `INavigable`: DOOR_COST.
pub const DOOR_COST: f32 = 8.0;
/// Порт `Tunneller.getTunnelCost`: туннель сквозь `SOLID|DWARF_CAN_DIG_THROUGH`.
pub const TUNNEL_DIG_COST: f32 = 5.0;
/// Порт `Tunneller.getTunnelCost`: пробивание `SOLID|ATTACKABLE`.
pub const TUNNEL_ATTACKABLE_COST: f32 = 6.0;

/// Порт `Tunneller.getTunnelCost`: стоимость копания/пробивания тайла для
/// агента, которому разрешено туннелирование (`None` — нельзя).
pub fn tunnel_cost(terrain: &Terrain) -> Option<f32> {
    if !terrain.has_flag(terrain_flag::SOLID) {
        return None;
    }
    if terrain.has_flag(terrain_flag::DWARF_CAN_DIG_THROUGH) {
        return Some(TUNNEL_DIG_COST);
    }
    if terrain.has_flag(terrain_flag::ATTACKABLE) {
        return Some(TUNNEL_ATTACKABLE_COST);
    }
    None
}

/// Порт `INavigable` — свойства передвигающейся сущности.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub struct Navigable {
    pub owner_id: u8,
    pub can_move_diagonally: bool,
    pub can_fly: bool,
    pub can_walk_on_water: bool,
    pub can_walk_on_lava: bool,
    pub can_break_doors: bool,
}

/// Точка пути.
pub type Point = (u16, u16);

/// Правила движущейся сущности. Тип отделяет нестандартные стоимости, как в Java.
pub trait NavigationAgent: 'static {
    fn movement(&self) -> Navigable;

    /// `CreatureController.canBreakDoor`: ведомый в партии не ломает двери,
    /// лидер ломает по своим правилам (N14).
    fn is_party_follower(&self) -> bool {
        false
    }

    fn can_break_door(&self, _world: &World, _door: WorldDoorId) -> bool {
        !self.is_party_follower() && self.movement().can_break_doors
    }

    /// Порт `KillPlayer.getNavigable`/`PartyController.getCost`: агент
    /// разрешает туннелирование сквозь сплошную породу (герой-рабочий
    /// сам — `Tunneller`, партия — при доступных рабочих). Отдельный
    /// признак типа агента, как класс `Tunneller` в Java: ключ кэша
    /// достижимости обязан различать туннелирующих (`NavigableKey`).
    fn can_tunnel(&self) -> bool {
        false
    }

    /// Порт переопределения `INavigable.getCost` у `Tunneller` и
    /// `PartyController`: обычная стоимость или туннельная, если пути
    /// обычным способом нет.
    fn tunnel_cost(&self, terrain: &Terrain) -> Option<f32> {
        if self.can_tunnel() {
            tunnel_cost(terrain)
        } else {
            None
        }
    }

    fn cost(&self, world: &World, kwd: &KwdFile, from: Point, to: Point) -> Option<f32> {
        get_cost(world, kwd, self, Some(from), to, true)
    }
}

/// Синтетический ходок `KeeperAiSystem.getWalker(playerId)`: наземное
/// существо игрока, умеющее только ходить (не летает, не ходит по воде
/// и лаве, по диагонали не ходит, двери не ломает). Владелец — игрок,
/// чьи двери для него свои.
pub fn ground_walker_navigable(owner_id: u8) -> Navigable {
    Navigable {
        owner_id,
        ..Navigable::default()
    }
}

impl NavigationAgent for Navigable {
    fn movement(&self) -> Navigable {
        *self
    }
}

pub(crate) const CARDINAL: [(i32, i32); 4] = [(0, -1), (1, 0), (0, 1), (-1, 0)];

pub(crate) fn offset((x, y): Point, dx: i32, dy: i32) -> Option<Point> {
    Some((
        (i32::from(x) + dx).try_into().ok()?,
        (i32::from(y) + dy).try_into().ok()?,
    ))
}

/// Правила `RoomControllerFactory` и `IRoomController.isTileAccessible`.
pub(crate) fn room_accessible(
    world: &World,
    kwd: &KwdFile,
    from: Option<Point>,
    to: Point,
    room_index: u32,
) -> bool {
    let room = &world.rooms[room_index as usize];
    let Some(definition) = kwd
        .rooms_by_terrain_id
        .as_ref()
        .and_then(|rooms| rooms.get(&room.terrain_id))
    else {
        return true;
    };
    match definition.tile_construction {
        TileConstruction::ThreeByThree | TileConstruction::FiveByFiveRotated => {
            let Some((min_x, _, min_y, _)) = room.bounds() else {
                return true;
            };
            let (x, y) = (i32::from(to.0) - min_x, i32::from(to.1) - min_y);
            if definition.tile_construction == TileConstruction::ThreeByThree {
                (x, y) != (1, 1)
            } else {
                x == 0 || x == 4 || y == 0 || y == 4
            }
        }
        TileConstruction::DoubleQuad => {
            let in_room =
                |(x, y)| world.tile(x, y).and_then(|tile| tile.room_id) == Some(room_index);
            let inside = |point| {
                in_room(point)
                    && (-1..=1)
                        .all(|dy| (-1..=1).all(|dx| offset(point, dx, dy).is_some_and(in_room)))
            };
            let to_inside = inside(to);
            let prison = definition.name.eq_ignore_ascii_case("Prison");
            let pit = definition.name.eq_ignore_ascii_case("Combat Pit");
            // `PrisonController.constructObjects`: дверь — первый тайл комнаты,
            // у которого сосед снизу внутри клетки.
            let door = room
                .coordinates
                .iter()
                .copied()
                .find(|&point| offset(point, 0, 1).is_some_and(inside));
            // `fromX == null && fromY == null`:
            // `DoubleQuadController` (Combat Pit, Temple) — `!inside`;
            // `PrisonController` — доступно, только если дверь построена.
            let Some(from) = from else {
                return (prison && door.is_some()) || !to_inside;
            };
            let from_inside = inside(from);
            if from_inside == to_inside {
                return true;
            }
            if prison || pit {
                // Порядок координат RoomInstance совпадает с порядком Java.
                let outside = if from_inside { to } else { from };
                return door == Some(outside);
            }
            false
        }
        _ => true,
    }
}

/// Порт `MapIndexedGraph.getCost` — стоимость перехода from → to.
///
/// `None` — тайл непроходим для этой сущности.
pub fn get_cost<A: NavigationAgent + ?Sized>(
    world: &World,
    kwd: &KwdFile,
    agent: &A,
    from: Option<Point>,
    to: Point,
    check_diagonal: bool,
) -> Option<f32> {
    let tile = world.tile(to.0, to.1)?;
    let terrain = kwd.terrain_tiles.as_ref()?.get(&tile.terrain_id)?;

    if terrain.has_flag(terrain_flag::SOLID) {
        // `Tunneller`/`PartyController.getCost`: сплошная порода проходима
        // только для туннелирующего агента, по туннельной стоимости.
        // По диагонали не туннелируют: граф кандидатов не строит
        // (`can_move_diagonally` у таких агентов выключен).
        return agent.tunnel_cost(terrain);
    }
    let navigable = agent.movement();

    // Нельзя протискиваться через препятствия даже по диагонали
    if check_diagonal {
        if let Some(f) = from {
            if f.0 != to.0 && f.1 != to.1 {
                if !navigable.can_move_diagonally {
                    return None;
                }
                // Два соседних "угла" — хотя бы один должен быть проходим
                let hi = if f.1 < to.1 { (to.0, f.1) } else { (f.0, to.1) };
                let lo = if f.1 > to.1 { (to.0, f.1) } else { (f.0, to.1) };
                let has_connection = get_cost(world, kwd, agent, from, hi, false).is_some()
                    || get_cost(world, kwd, agent, from, lo, false).is_some();
                if !has_connection {
                    return None;
                }
            }
        }
    }

    if let Some(door) = world.blocking_door(to, navigable.owner_id) {
        return agent.can_break_door(world, door).then_some(DOOR_COST);
    }

    // Terrain
    if terrain.has_flag(terrain_flag::ROOM) {
        tile.room_id
            .is_none_or(|room| room_accessible(world, kwd, from, to, room))
            .then_some(DEFAULT_COST)
    } else if navigable.can_fly {
        Some(DEFAULT_COST)
    } else if terrain.has_flag(terrain_flag::LAVA) && !navigable.can_walk_on_lava {
        None
    } else if terrain.has_flag(terrain_flag::WATER) {
        if navigable.can_walk_on_water {
            Some(WATER_COST)
        } else {
            None
        }
    } else {
        Some(DEFAULT_COST)
    }
}

/// Порт `MapDistance` — манхэттен-эвристика
/// (`WorldUtils.calculateDistance` по тайлам).
pub fn map_distance(a: Point, b: Point) -> f32 {
    (a.0 as f32 - b.0 as f32).abs() + (a.1 as f32 - b.1 as f32).abs()
}

/// Результат поиска пути.
#[derive(Debug, Clone, Default)]
pub struct MapPath {
    pub points: Vec<Point>,
}

impl MapPath {
    pub fn is_empty(&self) -> bool {
        self.points.is_empty()
    }
}

/// Очередь libGDX 1.9.8: равные дочерние узлы при спуске выбираются справа.
struct OpenList {
    heap: Vec<(f32, usize)>,
    slots: Vec<Option<usize>>,
}

impl OpenList {
    fn new(node_count: usize) -> Self {
        Self {
            heap: Vec::new(),
            slots: vec![None; node_count],
        }
    }

    fn swap(&mut self, a: usize, b: usize) {
        self.heap.swap(a, b);
        self.slots[self.heap[a].1] = Some(a);
        self.slots[self.heap[b].1] = Some(b);
    }

    fn push(&mut self, cost: f32, node: usize) {
        let mut at = self.heap.len();
        self.heap.push((cost, node));
        self.slots[node] = Some(at);
        while at > 0 {
            let parent = (at - 1) / 2;
            if self.heap[parent].0 <= cost {
                break;
            }
            self.swap(at, parent);
            at = parent;
        }
    }

    fn remove(&mut self, mut at: usize) -> usize {
        let (_, removed) = self.heap.swap_remove(at);
        self.slots[removed] = None;
        if let Some(&(_, moved)) = self.heap.get(at) {
            self.slots[moved] = Some(at);
            loop {
                let left = at * 2 + 1;
                if left >= self.heap.len() {
                    break;
                }
                let right = left + 1;
                let child = if right < self.heap.len() && self.heap[right].0 <= self.heap[left].0 {
                    right
                } else {
                    left
                };
                if self.heap[child].0 >= self.heap[at].0 {
                    break;
                }
                self.swap(at, child);
                at = child;
            }
        }
        removed
    }
}

/// Порт `MapPathFinder` (libGDX `IndexedAStarPathFinder`) — A* по индексам.
pub struct PathFinder<'a, A = Navigable> {
    world: &'a World,
    kwd: &'a KwdFile,
    agent: A,
}

impl<'a, A: NavigationAgent> PathFinder<'a, A> {
    pub fn new(world: &'a World, kwd: &'a KwdFile, agent: A) -> Self {
        Self { world, kwd, agent }
    }

    /// `CreatureController.createNavigation`: путь до рабочей точки или до двери.
    pub fn plan_movement(&self, position: PlanePoint, request: RouteRequest) -> RoutePlan {
        let Some(start) = position_tile(position) else {
            return RoutePlan::Unreachable;
        };
        let Some(path) = self.find_path(start, request.target) else {
            return RoutePlan::Unreachable;
        };
        Route::plan(path, position, request, |tile| {
            let door = self
                .world
                .blocking_door(tile, self.agent.movement().owner_id)?;
            self.agent.can_break_door(self.world, door).then_some(door)
        })
    }

    fn cost(&self, from: Point, to: Point) -> Option<f32> {
        self.agent.cost(self.world, self.kwd, from, to)
    }

    /// Один переход по правилам этого агента (NavigationService.isAccessible).
    pub(crate) fn is_accessible(&self, from: Point, to: Point) -> bool {
        self.cost(from, to).is_some()
    }

    fn connections(&self, p: Point, out: &mut Vec<(Point, f32)>) {
        out.clear();
        let w = self.world.width;
        let h = self.world.height;
        let valid = |x: i32, y: i32| -> Option<f32> {
            if x < 0 || y < 0 || x >= w as i32 || y >= h as i32 {
                return None;
            }
            self.cost(p, (x as u16, y as u16))
        };

        // Порядок как в оригинале: N, E, S, W (+ диагонали)
        let north = valid(p.0 as i32, p.1 as i32 - 1);
        let east = valid(p.0 as i32 + 1, p.1 as i32);
        let south = valid(p.0 as i32, p.1 as i32 + 1);
        let west = valid(p.0 as i32 - 1, p.1 as i32);
        for (v, pt) in [
            (north, (p.0, p.1.saturating_sub(1))),
            (east, (p.0 + 1, p.1)),
            (south, (p.0, p.1 + 1)),
            (west, (p.0.saturating_sub(1), p.1)),
        ] {
            if let Some(cost) = v {
                out.push((pt, cost));
            }
        }

        if self.agent.movement().can_move_diagonally {
            for (a, b, pt) in [
                (north, east, (p.0 + 1, p.1.saturating_sub(1))),
                (north, west, (p.0.saturating_sub(1), p.1.saturating_sub(1))),
                (south, east, (p.0 + 1, p.1 + 1)),
                (south, west, (p.0.saturating_sub(1), p.1 + 1)),
            ] {
                if a.is_some() && b.is_some() {
                    if let Some(cost) = valid(pt.0 as i32, pt.1 as i32) {
                        out.push((pt, cost));
                    }
                }
            }
        }
    }

    /// Порт `searchNodePath`: включает старт и цель (один тайл, если они совпадают).
    ///
    pub fn find_path(&self, start: Point, end: Point) -> Option<MapPath> {
        self.world.tile(start.0, start.1)?;
        self.world.tile(end.0, end.1)?;
        let width = usize::from(self.world.width);
        let idx = |(x, y): Point| usize::from(y) * width + usize::from(x);
        let point = |index: usize| ((index % width) as u16, (index / width) as u16);
        let count = self.world.tiles.len();
        let mut costs = vec![f32::INFINITY; count];
        let mut estimates = vec![0.0; count];
        let mut came_from = vec![None; count];
        let mut open = OpenList::new(count);
        costs[idx(start)] = 0.0;
        estimates[idx(start)] = map_distance(start, end);
        open.push(estimates[idx(start)], idx(start));
        let mut connections = Vec::with_capacity(8);

        while !open.heap.is_empty() {
            let current = open.remove(0);
            if current == idx(end) {
                let mut points = vec![end];
                let mut node = current;
                while let Some(prev) = came_from[node] {
                    points.push(point(prev));
                    node = prev;
                }
                points.reverse();
                return Some(MapPath { points });
            }
            self.connections(point(current), &mut connections);
            for &(next, cost) in &connections {
                let node = idx(next);
                let tentative = costs[current] + cost;
                if costs[node] <= tentative {
                    continue;
                }
                // IndexedAStarPathFinder переоткрывает даже уже закрытый узел.
                let heuristic = if costs[node].is_finite() {
                    if let Some(at) = open.slots[node] {
                        open.remove(at);
                    }
                    estimates[node] - costs[node]
                } else {
                    map_distance(next, end)
                };
                costs[node] = tentative;
                estimates[node] = tentative + heuristic;
                came_from[node] = Some(current);
                open.push(estimates[node], node);
            }
        }
        None
    }

    /// Достижимость по ортогональным шагам, с кэшем до `World::begin_navigation_tick`.
    pub fn is_reachable(&self, start: Point, end: Point) -> bool {
        if self.world.tile(start.0, start.1).is_none() || self.world.tile(end.0, end.1).is_none() {
            return false;
        }
        // `NavigationService.NavigableKey`: тип агента (`Tunneller` против
        // обычного) держит области достижимости порознь — туннелирующий
        // агент иначе разделил бы кэш с обычным при равных свойствах.
        let key = (
            TypeId::of::<A>(),
            Navigable {
                can_break_doors: false,
                ..self.agent.movement()
            },
            self.agent.can_tunnel(),
        );
        let cached = self
            .world
            .reachability
            .borrow()
            .0
            .get(&key)
            .and_then(|areas| areas.get(&start))
            .cloned();
        if let Some(area) = cached {
            if area
                .doors
                .iter()
                .all(|(&door, &breaks)| self.agent.can_break_door(self.world, door) == breaks)
            {
                return area.tiles.contains(&end);
            }
            // Другой участник отряда может ломать другие двери. Его область не вытесняет кэш.
            return self.reachable_area(start).tiles.contains(&end);
        }

        let area = Arc::new(self.reachable_area(start));
        let reusable = self
            .neighbours(start)
            .any(|p| area.tiles.contains(&p) && self.cost(p, start).is_some());
        let mut cache = self.world.reachability.borrow_mut();
        let areas = cache.0.entry(key).or_default();
        if reusable {
            for &point in &area.tiles {
                areas.entry(point).or_insert_with(|| Arc::clone(&area));
            }
        } else {
            // С запертой клетки можно выйти, но нельзя вернуться в неё.
            areas.insert(start, Arc::clone(&area));
        }
        area.tiles.contains(&end)
    }

    fn neighbours(&self, point: Point) -> impl Iterator<Item = Point> + '_ {
        CARDINAL.into_iter().filter_map(move |(dx, dy)| {
            let (x, y) = offset(point, dx, dy)?;
            self.world.tile(x, y).map(|_| (x, y))
        })
    }

    fn reachable_area(&self, start: Point) -> ReachableArea {
        let mut area = ReachableArea {
            tiles: HashSet::from([start]),
            doors: HashMap::new(),
        };
        let owner = self.agent.movement().owner_id;
        let mut record_door = |point| {
            if let Some(door) = self.world.blocking_door(point, owner) {
                area.doors
                    .entry(door)
                    .or_insert_with(|| self.agent.can_break_door(self.world, door));
            }
        };
        record_door(start);
        let mut queue = VecDeque::from([start]);
        while let Some(current) = queue.pop_front() {
            for next in self.neighbours(current) {
                if area.tiles.contains(&next) {
                    continue;
                }
                record_door(next);
                if self.cost(current, next).is_some() {
                    area.tiles.insert(next);
                    queue.push_back(next);
                }
            }
        }
        area
    }

    /// Порт `findRandomAccessibleTile`: случайный проходимый тайл в радиусе.
    pub fn find_random_accessible_tile(
        &self,
        start: Point,
        radius: u16,
        rng: &mut JavaRandom,
    ) -> Option<Point> {
        self.find_random_tile(start, radius, None, rng)
    }

    pub fn find_random_tile_in_room(
        &self,
        start: Point,
        radius: u16,
        rng: &mut JavaRandom,
    ) -> Option<Point> {
        let room = self.world.tile(start.0, start.1)?.room_id?;
        self.find_random_tile(start, radius, Some(room), rng)
    }

    fn find_random_tile(
        &self,
        start: Point,
        radius: u16,
        room: Option<u32>,
        rng: &mut JavaRandom,
    ) -> Option<Point> {
        self.world.tile(start.0, start.1)?;
        let mut candidates = random::Candidates::new(radius);
        let mut visited = HashSet::new();
        // Обход в глубину как в Java: включая проверку текущей клетки,
        // поскольку она тоже может попасть в множество посещённых.
        let mut stack = vec![(start, radius, 0_u8)];
        while let Some((current, remaining, next)) = stack.last_mut() {
            if *remaining == 0 || *next == 9 {
                stack.pop();
                continue;
            }
            let i = i32::from(*next);
            *next += 1;
            let Some(p) = offset(*current, i % 3 - 1, i / 3 - 1) else {
                continue;
            };
            let Some(tile) = self.world.tile(p.0, p.1) else {
                continue;
            };
            if visited.contains(&p)
                || self.cost(*current, p).is_none()
                || room.is_some_and(|id| tile.room_id != Some(id))
            {
                continue;
            }
            visited.insert(p);
            candidates.push(p);
            let remaining = *remaining - 1;
            stack.push((p, remaining, 0));
        }
        candidates.choose_except(start, rng)
    }
}

struct ReachableArea {
    tiles: HashSet<Point>,
    doors: HashMap<WorldDoorId, bool>,
}

#[derive(Default)]
pub(crate) struct ReachabilityCache(
    HashMap<(TypeId, Navigable, bool), HashMap<Point, Arc<ReachableArea>>>,
);

impl World {
    /// Сбросить кэш областей достижимости (дверь изменила блокировку).
    pub(crate) fn invalidate_reachability(&mut self) {
        self.reachability.get_mut().0.clear();
    }

    /// Порт `NavigationService.processTick`. A* всегда читает текущее состояние,
    /// но области достижимости Java сохраняет до следующего такта логики.
    pub fn begin_navigation_tick(&mut self) {
        self.invalidate_reachability();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ok_assets::kwd::catalog::{Room, TileConstruction};
    use ok_assets::kwd::catalog2::Door;
    use ok_assets::kwd::creatures::{Creature, CreatureAttributes};
    use ok_assets::kwd::terrain::{terrain_flag, Terrain};
    use ok_assets::kwd::things::{CreatureThing, DoorThing, KeeperCreature, Thing};
    use ok_assets::kwd::{BridgeTerrainType, GameMap, KwdFile, Tile};

    #[test]
    fn heuristic() {
        assert_eq!(map_distance((0, 0), (3, 4)), 7.0);
        assert_eq!(map_distance((5, 5), (5, 5)), 0.0);
    }

    #[test]
    fn defaults() {
        assert_eq!(DEFAULT_COST, 1.0);
        assert_eq!(WATER_COST, 1.4);
        assert_eq!(DOOR_COST, 8.0);
    }

    #[test]
    fn tunnel_cost_matches_tunneller() {
        let terrain = |flags| Terrain {
            flags,
            ..Terrain::default()
        };
        assert_eq!(
            tunnel_cost(&terrain(terrain_flag::SOLID | terrain_flag::DWARF_CAN_DIG_THROUGH)),
            Some(5.0)
        );
        assert_eq!(
            tunnel_cost(&terrain(terrain_flag::SOLID | terrain_flag::ATTACKABLE)),
            Some(6.0)
        );
        // DWARF-вариант старше ATTACKABLE, как в `Tunneller.getTunnelCost`.
        assert_eq!(
            tunnel_cost(&terrain(
                terrain_flag::SOLID
                    | terrain_flag::DWARF_CAN_DIG_THROUGH
                    | terrain_flag::ATTACKABLE
            )),
            Some(5.0)
        );
        // Не сплошная или сплошная без копаемых флагов — туннеля нет.
        assert_eq!(tunnel_cost(&terrain(terrain_flag::ATTACKABLE)), None);
        assert_eq!(tunnel_cost(&terrain(terrain_flag::SOLID)), None);
        assert_eq!(tunnel_cost(&terrain(0)), None);
    }

    #[test]
    fn ground_walker_is_all_false() {
        let walker = ground_walker_navigable(3);
        assert_eq!(walker.owner_id, 3);
        assert!(!walker.can_move_diagonally);
        assert!(!walker.can_fly);
        assert!(!walker.can_walk_on_water);
        assert!(!walker.can_walk_on_lava);
        assert!(!walker.can_break_doors);
    }

    /// 3×1: земля — копаемая скала — земля. Туннелирующий агент находит
    /// путь сквозь скалу за 5.0, обычный — пути нет.
    #[test]
    fn tunneller_paths_through_diggable_rock() {
        const LAND: u8 = 1;
        const ROCK: u8 = 2;
        let kwd = KwdFile {
            map: Some(GameMap {
                width: 3,
                height: 1,
                tiles: [LAND, ROCK, LAND]
                    .into_iter()
                    .map(|terrain_id| Tile {
                        terrain_id,
                        player_id: 3,
                        bridge: BridgeTerrainType::None,
                        unknown: 0,
                    })
                    .collect(),
            }),
            terrain_tiles: Some(
                [
                    (
                        LAND,
                        Terrain {
                            terrain_id: LAND,
                            flags: terrain_flag::OWNABLE,
                            ..Terrain::default()
                        },
                    ),
                    (
                        ROCK,
                        Terrain {
                            terrain_id: ROCK,
                            flags: terrain_flag::SOLID | terrain_flag::DWARF_CAN_DIG_THROUGH,
                            ..Terrain::default()
                        },
                    ),
                ]
                .into(),
            ),
            ..KwdFile::default()
        };
        let world = World::new(&kwd, &[3]).unwrap();

        struct Tunneller(Navigable);
        impl NavigationAgent for Tunneller {
            fn movement(&self) -> Navigable {
                self.0
            }

            fn can_tunnel(&self) -> bool {
                true
            }
        }

        let agent = Tunneller(Navigable {
            owner_id: 3,
            ..Navigable::default()
        });
        assert_eq!(
            get_cost(&world, &kwd, &agent, Some((0, 0)), (1, 0), false),
            Some(TUNNEL_DIG_COST)
        );
        let path = PathFinder::new(&world, &kwd, agent).find_path((0, 0), (2, 0));
        assert_eq!(
            path.map(|path| path.points),
            Some(vec![(0, 0), (1, 0), (2, 0)])
        );

        let walker = ground_walker_navigable(3);
        assert_eq!(get_cost(&world, &kwd, &walker, Some((0, 0)), (1, 0), false), None);
        assert!(PathFinder::new(&world, &kwd, walker)
            .find_path((0, 0), (2, 0))
            .is_none());
    }

    /// N14: по умолчанию сущность не ведомая; партия включается только явно.
    #[test]
    fn party_follower_flag_is_opt_in() {
        assert!(!Navigable::default().is_party_follower());

        struct Follower(Navigable);
        impl NavigationAgent for Follower {
            fn movement(&self) -> Navigable {
                self.0
            }

            fn is_party_follower(&self) -> bool {
                true
            }
        }

        assert!(Follower(Navigable::default()).is_party_follower());
    }

    /// Две комнаты 3×3 друг под другом: сверху Prison, снизу Combat Pit.
    fn double_quad_world() -> (KwdFile, World) {
        let room_types = [(17, "Prison"), (18, "Combat Pit")];
        let kwd = KwdFile {
            map: Some(GameMap {
                width: 3,
                height: 6,
                tiles: (0..18)
                    .map(|i| Tile {
                        terrain_id: if i < 9 { 17 } else { 18 },
                        player_id: 3,
                        bridge: BridgeTerrainType::None,
                        unknown: 0,
                    })
                    .collect(),
            }),
            terrain_tiles: Some(
                room_types
                    .iter()
                    .map(|&(terrain_id, _)| {
                        (
                            terrain_id,
                            Terrain {
                                terrain_id,
                                flags: terrain_flag::OWNABLE | terrain_flag::ROOM,
                                ..Terrain::default()
                            },
                        )
                    })
                    .collect(),
            ),
            rooms_by_terrain_id: Some(
                room_types
                    .iter()
                    .map(|&(terrain_id, name)| {
                        (
                            terrain_id,
                            Room {
                                room_id: terrain_id,
                                terrain_id,
                                name: name.to_owned(),
                                tile_construction: TileConstruction::DoubleQuad,
                                ..Room::default()
                            },
                        )
                    })
                    .collect(),
            ),
            ..KwdFile::default()
        };
        let world = World::new(&kwd, &[3]).unwrap();
        (kwd, world)
    }

    #[test]
    fn inaccessible_from_none_matches_java() {
        let (kwd, world) = double_quad_world();
        let prison = world
            .rooms
            .iter()
            .position(|room| room.terrain_id == 17)
            .unwrap() as u32;
        let pit = world
            .rooms
            .iter()
            .position(|room| room.terrain_id == 18)
            .unwrap() as u32;
        let room_at = |x, y| world.tile(x, y).and_then(|tile| tile.room_id);
        // Центры 3×3-комнат — единственные inside-тайлы.
        assert_eq!(room_at(1, 1), Some(prison));
        assert_eq!(room_at(1, 4), Some(pit));

        // DoubleQuad (Combat Pit): from == None → !inside.
        assert!(!room_accessible(&world, &kwd, None, (1, 4), pit));
        assert!(room_accessible(&world, &kwd, None, (0, 3), pit));
        // Prison: from == None → door.is_some() || !inside.
        assert!(room_accessible(&world, &kwd, None, (1, 1), prison));
        assert!(room_accessible(&world, &kwd, None, (0, 0), prison));
    }

    /// 3×1: дверь-баррикада (1, 0) игрока 3 и его существо на том же тайле.
    fn door_with_owner_creature_world() -> (KwdFile, World) {
        let kwd = KwdFile {
            map: Some(GameMap {
                width: 3,
                height: 1,
                tiles: (0..3)
                    .map(|_| Tile {
                        terrain_id: 1,
                        player_id: 3,
                        bridge: BridgeTerrainType::None,
                        unknown: 0,
                    })
                    .collect(),
            }),
            terrain_tiles: Some(
                [(
                    1,
                    Terrain {
                        terrain_id: 1,
                        flags: terrain_flag::OWNABLE,
                        ..Terrain::default()
                    },
                )]
                .into(),
            ),
            players: Some(
                [3u8, 4]
                    .into_iter()
                    .map(|player_id| {
                        (
                            player_id,
                            ok_assets::kwd::catalog::Player {
                                player_id,
                                ..Default::default()
                            },
                        )
                    })
                    .collect(),
            ),
            creatures: Some(
                [(
                    1,
                    Creature {
                        creature_id: 1,
                        attributes: CreatureAttributes {
                            hp: 100,
                            speed: 1.0,
                            ..CreatureAttributes::default()
                        },
                        ..Creature::default()
                    },
                )]
                .into(),
            ),
            doors: Some(
                [(
                    1,
                    Door {
                        flags: 0x0040, // IS_BARRICADE
                        health: 100,
                        door_id: 1,
                        ..Door::default()
                    },
                )]
                .into(),
            ),
            things: Some(vec![
                Thing::KeeperCreature(KeeperCreature {
                    player_id: 3,
                    base: CreatureThing {
                        pos_x: 1,
                        pos_y: 0,
                        creature_id: 1,
                        level: 1,
                        initial_health: 100,
                        ..CreatureThing::default()
                    },
                    ..KeeperCreature::default()
                }),
                Thing::Door(DoorThing {
                    pos_x: 1,
                    pos_y: 0,
                    door_id: 1,
                    player_id: 3,
                    ..DoorThing::default()
                }),
            ]),
            ..KwdFile::default()
        };
        let world = World::new(&kwd, &[3, 4]).unwrap();
        (kwd, world)
    }

    /// Java `getBlockingDoor`/`MapIndexedGraph.getCost` состояние open не
    /// читают: открытая чужая дверь блокирует путь (`DOOR_COST` /
    /// недостижима), своя открытая — нет.
    #[test]
    fn open_door_blocks_foreign_navigation_but_not_owner() {
        let (kwd, mut world) = door_with_owner_creature_world();
        let door = world.doors_at((1, 0)).next().unwrap().0;
        let breaker = Navigable {
            owner_id: 4,
            can_break_doors: true,
            ..Navigable::default()
        };
        let walker = Navigable {
            owner_id: 4,
            ..Navigable::default()
        };
        let owner = Navigable {
            owner_id: 3,
            ..Navigable::default()
        };

        assert_eq!(world.blocking_door((1, 0), 4), Some(door));
        assert_eq!(
            get_cost(&world, &kwd, &breaker, Some((0, 0)), (1, 0), false),
            Some(DOOR_COST)
        );
        assert!(!PathFinder::new(&world, &kwd, walker).is_reachable((0, 0), (1, 0)));

        world.tick_door_views(1.0);
        assert!(world.door(door).unwrap().open);
        // Открытая чужая дверь блокирует: open — только представление.
        assert_eq!(world.blocking_door((1, 0), 4), Some(door));
        assert_eq!(
            get_cost(&world, &kwd, &breaker, Some((0, 0)), (1, 0), false),
            Some(DOOR_COST)
        );
        world.begin_navigation_tick();
        assert!(!PathFinder::new(&world, &kwd, walker).is_reachable((0, 0), (1, 0)));

        // Своя открытая дверь не блокирует.
        assert_eq!(world.blocking_door((1, 0), 3), None);
        assert_eq!(
            get_cost(&world, &kwd, &owner, Some((0, 0)), (1, 0), false),
            Some(DEFAULT_COST)
        );
        world.begin_navigation_tick();
        assert!(PathFinder::new(&world, &kwd, owner).is_reachable((0, 0), (1, 0)));
    }
}
