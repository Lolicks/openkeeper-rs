//! Порт навигации: `MapIndexedGraph`, `MapDistance`, `MapPathFinder`,
//! `NavigationService`
//! (`toniarts.openkeeper.game.navigation`).
//!
//! A* по тайлам (4/8 соседей, диагонали только если оба ортогональных
//! соседа проходимы), стоимости через `INavigable`.
//!
//! Оригинал: Copyright (C) 2014-2015 OpenKeeper, GPL-3.0-or-later.

use ok_assets::kwd::terrain::terrain_flag;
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

/// Порт `MapIndexedGraph.getCost` — стоимость перехода from → to.
///
/// `None` — тайл непроходим для этой сущности.
/// `blocking_door` — есть ли дверь на тайле, которую можно сломать.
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

    // Двери: ломаемые стоят усилий, прочие останавливают.
    // Двери добавляются на этапе дверей; здесь — проходимость тайла без двери.

    // Terrain
    if terrain.has_flag(terrain_flag::ROOM) {
        // Комнаты: проходимость решается комнатой; тайл комнаты не solid,
        // значит пешеходен (мостики/вода в комнатах уточняются комнатой)
        Some(DEFAULT_COST)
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
            get_cost(self.world, self.kwd, &self.navigable, Some(p), (x as u16, y as u16), true)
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

    /// Порт `searchConnectionPath(start, endNode, heuristic)`.
    ///
    /// Возвращает путь из тайлов НЕ включая старт (как в libGDX
    /// `searchNodePath` — путь начинается со следующего тайла).
    pub fn find_path(&self, start: Point, end: Point) -> Option<MapPath> {
        if start == end {
            return Some(MapPath { points: vec![] });
        }
        // Старт и цель должны быть проходимы
        if get_cost(self.world, self.kwd, &self.navigable, None, end, false).is_none() {
            return None;
        }

        let n = self.world.width as usize * self.world.height as usize;
        let idx = |p: Point| -> usize { p.1 as usize * self.world.width as usize + p.0 as usize };
        let _ = n;

        let mut g_score = vec![f32::INFINITY; self.world.tiles.len()];
        let mut came_from: Vec<Option<Point>> = vec![None; self.world.tiles.len()];
        let mut open: Vec<(f32, Point)> = Vec::new(); // (f, point) — бинарная куча вручную

        // Простой минимизирующий пуш
        let push_open = |open: &mut Vec<(f32, Point)>, f: f32, p: Point| {
            open.push((f, p));
            // sift up
            let mut i = open.len() - 1;
            while i > 0 {
                let parent = (i - 1) / 2;
                if open[parent].0 <= open[i].0 {
                    break;
                }
                open.swap(parent, i);
                i = parent;
            }
        };
        let pop_open = |open: &mut Vec<(f32, Point)>| -> Point {
            let top = open[0].1;
            let last = open.pop().unwrap();
            if !open.is_empty() {
                open[0] = last;
                let mut i = 0;
                loop {
                    let l = i * 2 + 1;
                    let r = i * 2 + 2;
                    let mut smallest = i;
                    if l < open.len() && open[l].0 < open[smallest].0 {
                        smallest = l;
                    }
                    if r < open.len() && open[r].0 < open[smallest].0 {
                        smallest = r;
                    }
                    if smallest == i {
                        break;
                    }
                    open.swap(smallest, i);
                    i = smallest;
                }
            }
            top
        };

        g_score[idx(start)] = 0.0;
        push_open(&mut open, map_distance(start, end), start);

        let mut connections = Vec::with_capacity(8);
        let mut closed = vec![false; self.world.tiles.len()];

        while !open.is_empty() {
            let current = pop_open(&mut open);
            if current == end {
                // Восстановить путь
                let mut points = Vec::new();
                let mut cur = end;
                while cur != start {
                    points.push(cur);
                    match came_from[idx(cur)] {
                        Some(prev) => cur = prev,
                        None => break,
                    }
                }
                points.reverse();
                return Some(MapPath { points });
            }
            let ci = idx(current);
            if closed[ci] {
                continue;
            }
            closed[ci] = true;

            self.connections(current, &mut connections);
            for (next, cost) in &connections {
                let ni = idx(*next);
                if closed[ni] {
                    continue;
                }
                let tentative = g_score[ci] + cost;
                if tentative < g_score[ni] {
                    g_score[ni] = tentative;
                    came_from[ni] = Some(current);
                    let f = tentative + map_distance(*next, end);
                    push_open(&mut open, f, *next);
                }
            }
        }
        None
    }

    /// Порт `NavigationService.isReachable`: BFS/проверка досягаемости.
    pub fn is_reachable(&self, start: Point, end: Point) -> bool {
        // Быстрая проверка через A*: путь найден = достижимо
        self.find_path(start, end).is_some()
    }

    /// Порт `findRandomAccessibleTile`: случайный проходимый тайл в радиусе.
    pub fn find_random_accessible_tile(&self, start: Point, radius: u16, rng: &mut impl FnMut() -> u32) -> Option<Point> {
        let mut candidates = Vec::new();
        for dy in -(radius as i32)..=(radius as i32) {
            for dx in -(radius as i32)..=(radius as i32) {
                let x = start.0 as i32 + dx;
                let y = start.1 as i32 + dy;
                if x < 0 || y < 0 || x >= self.world.width as i32 || y >= self.world.height as i32 {
                    continue;
                }
                let p = (x as u16, y as u16);
                if get_cost(self.world, self.kwd, &self.navigable, None, p, false).is_some() {
                    candidates.push(p);
                }
            }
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
