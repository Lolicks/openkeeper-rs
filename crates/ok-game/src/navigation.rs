//! Порт навигации: `MapIndexedGraph`, `MapDistance`, `MapPathFinder`,
//! `NavigationService`
//! (`toniarts.openkeeper.game.navigation`).
//!
//! A* по тайлам (4/8 соседей, диагонали только если оба ортогональных
//! соседа проходимы), стоимости через `INavigable`.
//!
//! Оригинал: Copyright (C) 2014-2015 OpenKeeper, GPL-3.0-or-later.

use std::collections::VecDeque;

use ok_assets::kwd::catalog::TileConstruction;
use ok_assets::kwd::terrain::terrain_flag;
use ok_assets::kwd::things::Thing;
use ok_assets::kwd::KwdFile;

use crate::world::World;

/// Порт `INavigable`: DEFAULT_COST.
pub const DEFAULT_COST: f32 = 1.0;
/// Порт `INavigable`: WATER_COST.
pub const WATER_COST: f32 = 1.4;
/// Порт `INavigable`: DOOR_COST.
pub const DOOR_COST: f32 = 8.0;

/// Порт `INavigable` — свойства передвигающейся сущности.
#[derive(Debug, Clone, Copy, Default)]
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

#[derive(Clone, Copy)]
pub(crate) struct PlacedDoor {
    owner: u8,
    locked: bool,
}

const CARDINAL: [(i32, i32); 4] = [(0, -1), (1, 0), (0, 1), (-1, 0)];

fn offset((x, y): Point, dx: i32, dy: i32) -> Option<Point> {
    Some((
        (i32::from(x) + dx).try_into().ok()?,
        (i32::from(y) + dy).try_into().ok()?,
    ))
}

/// Правила `RoomControllerFactory` и `IRoomController.isTileAccessible`.
fn room_accessible(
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
            let Some(from) = from else {
                return prison || !to_inside;
            };
            let from_inside = inside(from);
            if from_inside == to_inside {
                return true;
            }
            if prison || pit {
                // Порядок координат RoomInstance совпадает с порядком Java.
                let door = room
                    .coordinates
                    .iter()
                    .copied()
                    .find(|&point| offset(point, 0, 1).is_some_and(inside));
                let outside = if from_inside { to } else { from };
                return door == Some(outside);
            }
            false
        }
        _ => true,
    }
}

impl World {
    // DoorsController.loadDoors discards doors without support or on another player's land.
    pub(crate) fn load_navigation_doors(&mut self, kwd: &KwdFile) {
        const LOCKED: u8 = 1;
        const BLUEPRINT: u8 = 2;
        const IS_BARRICADE: u32 = 0x0040;
        let (Some(things), Some(catalog), Some(terrains)) =
            (&kwd.things, &kwd.doors, &kwd.terrain_tiles)
        else {
            return;
        };
        for thing in things {
            let Thing::Door(door) = thing else { continue };
            if door.flag == BLUEPRINT || !self.players.contains(&door.player_id) {
                continue;
            }
            let (Ok(x), Ok(y)) = (u16::try_from(door.pos_x), u16::try_from(door.pos_y)) else {
                continue;
            };
            let Some(definition) = catalog.get(&door.door_id) else {
                continue;
            };
            if !self
                .tile(x, y)
                .is_some_and(|tile| tile.owner_id == door.player_id)
            {
                continue;
            }
            let solid = |dx, dy| {
                offset((x, y), dx, dy)
                    .and_then(|(x, y)| self.tile(x, y))
                    .and_then(|tile| terrains.get(&tile.terrain_id))
                    .is_some_and(|terrain| terrain.has_flag(terrain_flag::SOLID))
            };
            if definition.flags & IS_BARRICADE != 0
                || (solid(-1, 0) && solid(1, 0))
                || (solid(0, -1) && solid(0, 1))
            {
                self.placed_doors.entry((x, y)).or_insert(PlacedDoor {
                    owner: door.player_id,
                    locked: door.flag == LOCKED,
                });
            }
        }
    }
}

/// Порт `MapIndexedGraph.getCost` — стоимость перехода from → to.
///
/// `None` — тайл непроходим для этой сущности.
pub fn get_cost(
    world: &World,
    kwd: &KwdFile,
    navigable: &Navigable,
    from: Option<Point>,
    to: Point,
    check_diagonal: bool,
) -> Option<f32> {
    let tile = world.tile(to.0, to.1)?;
    let terrain = kwd.terrain_tiles.as_ref()?.get(&tile.terrain_id)?;

    if terrain.has_flag(terrain_flag::SOLID) {
        return None;
    }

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
                let has_connection = get_cost(world, kwd, navigable, from, hi, false).is_some()
                    || get_cost(world, kwd, navigable, from, lo, false).is_some();
                if !has_connection {
                    return None;
                }
            }
        }
    }

    if world
        .placed_doors
        .get(&to)
        .is_some_and(|door| door.locked || door.owner != navigable.owner_id)
    {
        return navigable.can_break_doors.then_some(DOOR_COST);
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
pub struct PathFinder<'a> {
    world: &'a World,
    kwd: &'a KwdFile,
    navigable: Navigable,
}

impl<'a> PathFinder<'a> {
    pub fn new(world: &'a World, kwd: &'a KwdFile, navigable: Navigable) -> Self {
        Self {
            world,
            kwd,
            navigable,
        }
    }

    fn connections(&self, p: Point, out: &mut Vec<(Point, f32)>) {
        out.clear();
        let w = self.world.width;
        let h = self.world.height;
        let valid = |x: i32, y: i32| -> Option<f32> {
            if x < 0 || y < 0 || x >= w as i32 || y >= h as i32 {
                return None;
            }
            get_cost(
                self.world,
                self.kwd,
                &self.navigable,
                Some(p),
                (x as u16, y as u16),
                true,
            )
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

        if self.navigable.can_move_diagonally {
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

    /// Свежая проверка достижимости по ортогональным шагам. Кэша на такт пока нет.
    pub fn is_reachable(&self, start: Point, end: Point) -> bool {
        if self.world.tile(start.0, start.1).is_none() || self.world.tile(end.0, end.1).is_none() {
            return false;
        }
        let index = |(x, y): Point| usize::from(y) * usize::from(self.world.width) + usize::from(x);
        let mut visited = vec![false; self.world.tiles.len()];
        visited[index(start)] = true;
        let mut queue = VecDeque::from([start]);
        while let Some(current) = queue.pop_front() {
            if current == end {
                return true;
            }
            for next in CARDINAL
                .into_iter()
                .filter_map(|(dx, dy)| offset(current, dx, dy))
            {
                if self.world.tile(next.0, next.1).is_some()
                    && !visited[index(next)]
                    && get_cost(
                        self.world,
                        self.kwd,
                        &self.navigable,
                        Some(current),
                        next,
                        true,
                    )
                    .is_some()
                {
                    visited[index(next)] = true;
                    queue.push_back(next);
                }
            }
        }
        false
    }

    /// Порт `findRandomAccessibleTile`: случайный проходимый тайл в радиусе.
    pub fn find_random_accessible_tile(
        &self,
        start: Point,
        radius: u16,
        rng: &mut impl FnMut() -> u32,
    ) -> Option<Point> {
        self.world.tile(start.0, start.1)?;
        let mut candidates = Vec::new();
        let mut visited = vec![false; self.world.tiles.len()];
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
            if self.world.tile(p.0, p.1).is_none() {
                continue;
            }
            let index = usize::from(p.1) * usize::from(self.world.width) + usize::from(p.0);
            if visited[index]
                || get_cost(
                    self.world,
                    self.kwd,
                    &self.navigable,
                    Some(*current),
                    p,
                    true,
                )
                .is_none()
            {
                continue;
            }
            visited[index] = true;
            if p != start {
                candidates.push(p);
            }
            let remaining = *remaining - 1;
            stack.push((p, remaining, 0));
        }
        if candidates.is_empty() {
            return None;
        }
        Some(candidates[(rng() as usize) % candidates.len()])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
}
