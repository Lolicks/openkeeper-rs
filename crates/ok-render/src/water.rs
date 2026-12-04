//! Вода и лава: порт `WaterConstructor` (дно) и `Water.createMesh`
//! (поверхность).
//!
//! Оригинал:
//! - `toniarts.openkeeper.view.map.construction.WaterConstructor`
//! - `toniarts.openkeeper.view.map.Water`
//! - `toniarts.openkeeper.view.map.MapViewController.findTerrainBatch`
//!
//! Copyright (C) 2014-2015 OpenKeeper, GPL-3.0-or-later.
//!
//! Дно (`complete_resource`) собирается из кусков 0–7 по соседям, поверхность
//! (`top_resource`) — квады на высоте `WorldUtils.WATER_LEVEL` (1 - 0.07).
//! Вода прозрачная, лава — нет; это решает вызывающий по флагу `WATER`.

use std::collections::HashSet;

use ok_assets::kwd::terrain::{terrain_flag, Terrain};
use ok_assets::kwd::KwdFile;
use ok_game::world::{TileState, World};

use std::f32::consts::{FRAC_PI_2, PI};

/// Порт `WorldUtils.WATER_LEVEL = FLOOR_HEIGHT - 0.07`.
pub const WATER_LEVEL: f32 = 0.93;

/// Порт `WorldUtils.TILE_WIDTH`.
const TILE_WIDTH: f32 = 1.0;

/// Один кусок дна: KMF-модель, поворот вокруг Y и локальное смещение
/// относительно тайла (применяется после поворота, как `Spatial.move`).
#[derive(Debug, Clone)]
pub struct BedPiece {
    pub model: String,
    pub rotation: f32,
    pub translation: [f32; 3],
}

/// Вершина поверхности: позиция и UV.
#[derive(Debug, Clone, Copy)]
pub struct SurfaceVertex {
    pub position: [f32; 3],
    pub uv: [f32; 2],
}

/// Порт `SingleTileConstructor.hasSameTile` для terrain-тайлов.
///
/// Тайл считается «тем же», если совпадает terrain id либо его bridge-terrain
/// (комната-мост над водой/лавой) равен искомому terrain.
fn has_same_tile(world: &World, kwd: &KwdFile, x: i32, y: i32, terrain_id: u8) -> bool {
    if x < 0 || y < 0 || x >= world.width as i32 || y >= world.height as i32 {
        return false;
    }
    let Some(tile) = world.tile(x as u16, y as u16) else {
        return false;
    };
    if tile.terrain_id == terrain_id {
        return true;
    }
    kwd.terrain_bridge(tile.bridge, tile.terrain_id)
        .map(|terrain| terrain.terrain_id == terrain_id)
        .unwrap_or(false)
}

/// Выбор куска дна по маске соседей (N, NE, E, SE, S, SW, W, NW).
///
/// Порт веток `WaterConstructor.construct`; `None` — ни одна ветка не
/// подошла, нужен fallback `QuadConstructor.constructQuad(base = 4, angle = PI)`.
pub fn water_piece(neighbours: [bool; 8]) -> Option<(u8, f32)> {
    let [n, ne, e, se, s, sw, w, nw] = neighbours;

    if s && sw && w && se && n && ne && e && nw {
        Some((3, 0.0))
    } else if !e && s && sw && w && nw && n {
        Some((0, FRAC_PI_2))
    } else if !s && w && nw && n && ne && e {
        Some((0, 0.0))
    } else if !w && n && ne && e && se && s {
        Some((0, -FRAC_PI_2))
    } else if !n && e && se && s && sw && w {
        Some((0, PI))
    } else if !sw && s && se && e && w && n && ne && nw {
        Some((2, PI))
    } else if !ne && s && se && e && w && n && sw && nw {
        Some((2, 0.0))
    } else if !se && s && sw && e && w && n && ne && nw {
        Some((2, -FRAC_PI_2))
    } else if !nw && s && sw && e && w && n && ne && se {
        Some((2, FRAC_PI_2))
    } else if !n && !nw && !w && s && se && e {
        Some((1, -FRAC_PI_2))
    } else if !n && !ne && !e && sw && s && w {
        Some((1, PI))
    } else if !s && !se && !e && n && w && nw {
        Some((1, FRAC_PI_2))
    } else if !s && !sw && !w && n && ne && e {
        Some((1, 0.0))
    } else {
        None
    }
}

/// Порт `QuadConstructor.constructQuad(..., base, angle, ...)`: для дна воды
/// `base = 4`, `angle = PI`. Возвращает четыре куска (2×2).
fn water_quad_pieces(model: &str, neighbours: [bool; 8]) -> Vec<BedPiece> {
    let [n, ne, e, se, s, sw, w, nw] = neighbours;
    const Q: f32 = TILE_WIDTH / 4.0;
    const BASE: u8 = 4;
    const ANGLE: f32 = PI;
    let mut pieces = Vec::with_capacity(4);

    for i in 0..2 {
        for k in 0..2 {
            let (piece, y_angle, movement) = match (i, k) {
                (0, 0) => {
                    let (piece, angle) = if n && w && nw {
                        (3, -FRAC_PI_2)
                    } else if n && w && !nw {
                        (2, -FRAC_PI_2)
                    } else if !n && w {
                        (0, 0.0)
                    } else if n && !w {
                        (0, FRAC_PI_2)
                    } else {
                        (1, FRAC_PI_2)
                    };
                    (piece, angle, [-Q, 0.0, -Q])
                }
                (1, 0) => {
                    let (piece, angle) = if n && e && ne {
                        (3, PI)
                    } else if n && e && !ne {
                        (2, PI)
                    } else if !n && e {
                        (0, 0.0)
                    } else if n && !e {
                        (0, -FRAC_PI_2)
                    } else {
                        (1, 0.0)
                    };
                    (piece, angle, [Q, 0.0, -Q])
                }
                (0, 1) => {
                    let (piece, angle) = if s && w && sw {
                        (3, 0.0)
                    } else if s && w && !sw {
                        (2, 0.0)
                    } else if !s && w {
                        (0, PI)
                    } else if s && !w {
                        (0, FRAC_PI_2)
                    } else {
                        (1, PI)
                    };
                    (piece, angle, [-Q, 0.0, Q])
                }
                _ => {
                    let (piece, angle) = if s && e && se {
                        (3, FRAC_PI_2)
                    } else if s && e && !se {
                        (2, FRAC_PI_2)
                    } else if !s && e {
                        (0, PI)
                    } else if s && !e {
                        (0, -FRAC_PI_2)
                    } else {
                        (1, -FRAC_PI_2)
                    };
                    (piece, angle, [Q, 0.0, Q])
                }
            };
            pieces.push(BedPiece {
                model: format!("{model}{}", BASE + piece),
                rotation: ANGLE + y_angle,
                translation: movement,
            });
        }
    }
    pieces
}

/// Порт `WaterConstructor.construct`: куски дна для одного тайла воды/лавы.
pub fn build_bed(world: &World, kwd: &KwdFile, tile: &TileState, terrain: &Terrain) -> Vec<BedPiece> {
    let Some(resource) = terrain.complete_resource.as_ref() else {
        return Vec::new();
    };
    let model = resource.name.as_str();
    let tid = terrain.terrain_id;
    let (x, y) = (tile.x as i32, tile.y as i32);

    let n = has_same_tile(world, kwd, x, y - 1, tid);
    let ne = has_same_tile(world, kwd, x + 1, y - 1, tid);
    let e = has_same_tile(world, kwd, x + 1, y, tid);
    let se = has_same_tile(world, kwd, x + 1, y + 1, tid);
    let s = has_same_tile(world, kwd, x, y + 1, tid);
    let sw = has_same_tile(world, kwd, x - 1, y + 1, tid);
    let w = has_same_tile(world, kwd, x - 1, y, tid);
    let nw = has_same_tile(world, kwd, x - 1, y - 1, tid);
    let neighbours = [n, ne, e, se, s, sw, w, nw];

    match water_piece(neighbours) {
        Some((piece, rotation)) => vec![BedPiece {
            model: format!("{model}{piece}"),
            rotation,
            translation: [0.0, 0.0, 0.0],
        }],
        // Порт fallback: `QuadConstructor.constructQuad(..., 4, PI, ...)`.
        None => water_quad_pieces(model, neighbours),
    }
}

/// Порт `SingleTileConstructor.isSolidTile`.
fn is_solid_tile(world: &World, kwd: &KwdFile, x: i32, y: i32) -> bool {
    if x < 0 || y < 0 || x >= world.width as i32 || y >= world.height as i32 {
        return false;
    }
    let Some(tile) = world.tile(x as u16, y as u16) else {
        return false;
    };
    kwd.terrain_tiles
        .as_ref()
        .and_then(|terrain| terrain.get(&tile.terrain_id))
        .map(|terrain| terrain.has_flag(terrain_flag::SOLID))
        .unwrap_or(false)
}

/// Порт `SingleQuadConstructor.construct`: 2×2 куска пола/верха terrain
/// с `CONSTRUCTION_TYPE_QUAD`.
pub fn build_quad(
    world: &World,
    kwd: &KwdFile,
    tile: &TileState,
    terrain: &Terrain,
) -> Vec<BedPiece> {
    let Some(resource) = terrain.complete_resource.as_ref() else {
        return Vec::new();
    };
    let mut model = resource.name.clone();

    // Если ownable, первым идёт playerId. Исключение — Hero Lair (id 35).
    if terrain.has_flag(terrain_flag::OWNABLE) && terrain.terrain_id != 35 {
        model.push_str(&format!("{}_", tile.owner_id as i32 - 1));
    }

    let solid = is_solid_tile(world, kwd, tile.x as i32, tile.y as i32);
    let (x, y) = (tile.x as i32, tile.y as i32);
    let same_or_solid = |nx: i32, ny: i32| -> bool {
        has_same_tile(world, kwd, nx, ny, terrain.terrain_id)
            || (solid && is_solid_tile(world, kwd, nx, ny))
    };
    let n = same_or_solid(x, y - 1);
    let ne = same_or_solid(x + 1, y - 1);
    let e = same_or_solid(x + 1, y);
    let se = same_or_solid(x + 1, y + 1);
    let s = same_or_solid(x, y + 1);
    let sw = same_or_solid(x - 1, y + 1);
    let w = same_or_solid(x - 1, y);
    let nw = same_or_solid(x - 1, y - 1);

    const Q: f32 = 0.25;
    let mut pieces = Vec::with_capacity(4);
    for i in 0..2 {
        for k in 0..2 {
            let (piece, rotation, movement) = match (i, k) {
                (0, 0) => {
                    let piece = if n && w && nw {
                        3
                    } else if n && w && !nw {
                        2
                    } else if !n && !w {
                        1
                    } else if n && !w {
                        4
                    } else {
                        0
                    };
                    (piece, PI, [-Q, 0.0, -Q])
                }
                (1, 0) => {
                    let piece = if n && e && ne {
                        3
                    } else if n && e && !ne {
                        2
                    } else if !n && !e {
                        1
                    } else if !n && e {
                        4
                    } else {
                        0
                    };
                    (piece, FRAC_PI_2, [Q, 0.0, -Q])
                }
                (0, 1) => {
                    let piece = if s && w && sw {
                        3
                    } else if s && w && !sw {
                        2
                    } else if !s && !w {
                        1
                    } else if !s && w {
                        4
                    } else {
                        0
                    };
                    (piece, -FRAC_PI_2, [-Q, 0.0, Q])
                }
                _ => {
                    let piece = if s && e && se {
                        3
                    } else if s && e && !se {
                        2
                    } else if !s && !e {
                        1
                    } else if s && !e {
                        4
                    } else {
                        0
                    };
                    (piece, 0.0, [Q, 0.0, Q])
                }
            };
            pieces.push(BedPiece {
                model: format!("{model}{piece}"),
                rotation,
                translation: movement,
            });
        }
    }
    pieces
}

/// Порт `findTerrainBatch`: одна связная область (N/E/S/W, без диагоналей)
/// тайлов с одинаковым эффективным terrain (bridge-terrain заменяет terrain).
fn find_terrain_batch(
    world: &World,
    kwd: &KwdFile,
    p: (u16, u16),
    terrain_id: u8,
    visited: &mut HashSet<(u16, u16)>,
    out: &mut Vec<(u16, u16)>,
) {
    if visited.contains(&p) {
        return;
    }
    let Some(tile) = world.tile(p.0, p.1) else {
        return;
    };
    let effective_id = kwd
        .terrain_bridge(tile.bridge, tile.terrain_id)
        .map(|terrain| terrain.terrain_id)
        .unwrap_or(tile.terrain_id);
    if effective_id != terrain_id {
        return;
    }
    visited.insert(p);
    out.push(p);

    if p.1 > 0 {
        find_terrain_batch(world, kwd, (p.0, p.1 - 1), terrain_id, visited, out);
    }
    if (p.0 as usize + 1) < world.width as usize {
        find_terrain_batch(world, kwd, (p.0 + 1, p.1), terrain_id, visited, out);
    }
    if (p.1 as usize + 1) < world.height as usize {
        find_terrain_batch(world, kwd, (p.0, p.1 + 1), terrain_id, visited, out);
    }
    if p.0 > 0 {
        find_terrain_batch(world, kwd, (p.0 - 1, p.1), terrain_id, visited, out);
    }
}

/// Порт `Water.createMesh` для CLASSIC-типа (вершины не разделяются).
///
/// Возвращает квады поверхности для всех связных водоёмов/лавовых озёр
/// заданного terrain. UV каждого тайла — (0,0)…(1,1), индексы
/// `3,4,2,2,1,3` (0-based: `2,3,1,1,0,2`).
pub fn build_surface(world: &World, kwd: &KwdFile, terrain_id: u8) -> Vec<SurfaceVertex> {
    let mut visited = HashSet::new();
    let mut vertices = Vec::new();

    for tile in &world.tiles {
        // Порт `MapViewController.refreshWaterAndLavaSurfaces` +
        // `findTerrainBatch`: поверхность рисуется и под мостами, когда
        // bridge-terrain заменяет terrain тайла (вода/лава под комнатой).
        let effective_id = kwd
            .terrain_bridge(tile.bridge, tile.terrain_id)
            .map(|terrain| terrain.terrain_id)
            .unwrap_or(tile.terrain_id);
        if effective_id != terrain_id || visited.contains(&(tile.x, tile.y)) {
            continue;
        }
        let mut batch = Vec::new();
        find_terrain_batch(
            world,
            kwd,
            (tile.x, tile.y),
            terrain_id,
            &mut visited,
            &mut batch,
        );

        // Порт `Water.createMesh`: координаты в порядке `TreeSet` (y, x).
        batch.sort_unstable_by_key(|&(x, y)| (y, x));
        for (x, y) in batch {
            let (x, y) = (x as f32, y as f32);
            let x0 = (x - 0.5) * TILE_WIDTH;
            let x1 = (x + 0.5) * TILE_WIDTH;
            let z0 = (y - 0.5) * TILE_WIDTH;
            let z1 = (y + 0.5) * TILE_WIDTH;
            let y_level = WATER_LEVEL;
            // vertice1..4, затем индексы 3,4,2,2,1,3.
            let quad = [
                ([x0, y_level, z0], [0.0, 0.0]),
                ([x1, y_level, z0], [1.0, 0.0]),
                ([x0, y_level, z1], [0.0, 1.0]),
                ([x1, y_level, z1], [1.0, 1.0]),
            ];
            for index in [2usize, 3, 1, 1, 0, 2] {
                vertices.push(SurfaceVertex {
                    position: quad[index].0,
                    uv: quad[index].1,
                });
            }
        }
    }

    vertices
}

#[cfg(test)]
mod tests {
    use super::water_piece;

    #[test]
    fn full_surround_is_piece_3() {
        // Порт первой ветки WaterConstructor: все 8 соседей — (3, 0).
        assert_eq!(water_piece([true; 8]), Some((3, 0.0)));
    }

    #[test]
    fn open_east_is_piece_0_half_pi() {
        // !E && S && SW && W && NW && N.
        let mask = [true, false, false, false, true, true, true, true];
        assert_eq!(water_piece(mask), Some((0, std::f32::consts::FRAC_PI_2)));
    }

    #[test]
    fn open_north_west_corner_is_piece_1() {
        // !N && !NW && !W && S && SE && E.
        let mask = [false, false, true, true, true, false, false, false];
        assert_eq!(
            water_piece(mask),
            Some((1, -std::f32::consts::FRAC_PI_2))
        );
    }

    #[test]
    fn isolated_tile_uses_quad_fallback() {
        assert_eq!(water_piece([false; 8]), None);
    }
}
