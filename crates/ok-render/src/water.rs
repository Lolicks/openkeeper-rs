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

use ok_assets::kwd::art::{ArtResource, ArtResourceData};
use ok_assets::kwd::terrain::{terrain_flag, Terrain};
use ok_assets::kwd::KwdFile;
use ok_game::world::{TileState, World};

use std::f32::consts::{FRAC_PI_2, PI};

/// Порт `WorldUtils.WATER_LEVEL = FLOOR_HEIGHT - 0.07`.
pub const WATER_LEVEL: f32 = 0.93;

/// Порт `WorldUtils.TILE_WIDTH`.
const TILE_WIDTH: f32 = 1.0;

/// Порт `AssetUtils.createLightningSpriteMaterial`: скорость анимации кадров
/// берётся из `resource.getData("fps")`; у ALPHA/SPRITE-ресурсов (вода) его
/// нет, и Java подставляет 30.
pub const TEXTURE_DEFAULT_FPS: u32 = 30;

/// Порт `AssetUtils.getTextureFrames`: Java перебирает кадры `<name>0.png` …
/// `<name>31.png` и останавливается на первом отсутствующем.
pub const MAX_TEXTURE_FRAMES: usize = 32;

/// Порт `LavaWaveControl.WAVE_AMPLITUDE`.
pub const LAVA_WAVE_AMPLITUDE: f32 = 0.08;
/// Порт `LavaWaveControl.WAVE_LENGTH`.
pub const LAVA_WAVE_LENGTH: f32 = 3.0;
/// Порт `LavaWaveControl.WAVE_SPEED`.
pub const LAVA_WAVE_SPEED: f32 = 3.0;

/// Скорость анимации текстуры: `resource.getData("fps")`, иначе 30.
///
/// В KWD `fps` заполнен только у `ANIMATING_MESH`; у `ANIMATING_TEXTURE`
/// типов SPRITE/ALPHA/MESH Java получает `null` и использует 30.
pub fn texture_animation_speed(resource: &ArtResource) -> u32 {
    match resource.data {
        ArtResourceData::AnimatingMesh { fps, .. } if fps > 0 => fps,
        _ => TEXTURE_DEFAULT_FPS,
    }
}

/// Число доступных кадров `<base>0..<base>N` (порт `getTextureFrames`).
pub fn texture_frame_count(mut has_frame: impl FnMut(&str) -> bool) -> usize {
    let mut count = 0;
    for frame in 0..MAX_TEXTURE_FRAMES {
        if has_frame(&frame.to_string()) {
            count += 1;
        } else {
            break;
        }
    }
    count
}

/// Кадр анимированной текстуры для времени `time` (секунды).
///
/// Порт `LightingSprite.vert`: `selectedTile = int(g_Time * Speed)`,
/// `frame = mod(selectedTile, NumberOfTiles)`. `NumberOfTiles` — число
/// реально найденных кадров, `Speed` — fps из данных (30 для воды).
pub fn texture_frame_index(frames: usize, speed: u32, time: f32) -> usize {
    if frames == 0 {
        return 0;
    }
    let selected = (time * speed as f32) as i64;
    selected.rem_euclid(frames as i64) as usize
}

/// Смещение высоты вершины лавы: порт `LavaWaveControl.controlUpdate`.
///
/// `amplitude * sin((x - time * speed) * freq) * cos(z * freq)`,
/// `freq = 2π / WAVE_LENGTH`.
pub fn lava_wave_offset(x: f32, z: f32, time: f32) -> f32 {
    let freq = 2.0 * PI / LAVA_WAVE_LENGTH;
    LAVA_WAVE_AMPLITUDE
        * ((x - time * LAVA_WAVE_SPEED) * freq).sin()
        * (z * freq).cos()
}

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
    build_surface_animated(world, kwd, terrain_id, None)
}

/// То же, но с волнами лавы (`LavaWaveControl`): `wave_time` — время
/// анимации в секундах, `None` — статичная поверхность (вода).
///
/// Порт `LavaWaveControl.controlUpdate`: смещение считается для каждой
/// вершины по её базовым координатам X/Z.
pub fn build_surface_animated(
    world: &World,
    kwd: &KwdFile,
    terrain_id: u8,
    wave_time: Option<f32>,
) -> Vec<SurfaceVertex> {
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
            // vertice1..4, затем индексы 3,4,2,2,1,3.
            let positions = [(x0, z0), (x1, z0), (x0, z1), (x1, z1)];
            for index in [2usize, 3, 1, 1, 0, 2] {
                let (px, pz) = positions[index];
                let py = WATER_LEVEL
                    + wave_time.map_or(0.0, |time| lava_wave_offset(px, pz, time));
                vertices.push(SurfaceVertex {
                    position: [px, py, pz],
                    uv: [
                        if index % 2 == 0 { 0.0 } else { 1.0 },
                        if index < 2 { 0.0 } else { 1.0 },
                    ],
                });
            }
        }
    }

    vertices
}

#[cfg(test)]
mod tests {
    use super::*;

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

    #[test]
    fn water_frames_step_with_time_and_wrap() {
        // R7: shader `int(g_Time * Speed)`, mod по числу кадров.
        // Вода: 32 кадра, Speed = 30 fps (Java default для ALPHA).
        let frames = 32;
        assert_eq!(texture_frame_index(frames, 30, 0.0), 0);
        assert_eq!(texture_frame_index(frames, 30, 0.5), 15);
        // 1.0 * 30 = 30; 2.0 * 30 = 60 -> 60 mod 32 = 28.
        assert_eq!(texture_frame_index(frames, 30, 1.0), 30);
        assert_eq!(texture_frame_index(frames, 30, 2.0), 28);
        // Скорость из данных: явный fps важнее default.
        assert_eq!(texture_frame_index(frames, 10, 3.3), 1);
        // Пустой набор кадров не паникует.
        assert_eq!(texture_frame_index(0, 30, 12.0), 0);
    }

    #[test]
    fn texture_frame_count_stops_at_first_gap() {
        // Порт `getTextureFrames`: Water0..Water3, дальше нет.
        let present = ["Water0", "Water1", "Water2", "Water3"];
        let count = texture_frame_count(|frame| present.contains(&format!("Water{frame}").as_str()));
        assert_eq!(count, 4);
        let none = texture_frame_count(|_| false);
        assert_eq!(none, 0);
    }

    #[test]
    fn texture_speed_comes_from_resource_data() {
        use ok_assets::kwd::art::{ArtResource, ArtResourceData};
        let alpha = ArtResource {
            name: "Water".into(),
            flags: 0,
            type_raw: 2,
            r#type: None,
            sometimes_one: 0,
            start_af: None,
            end_af: None,
            unknown_n: None,
            data: ArtResourceData::Sprite {
                width: 1.0,
                height: 1.0,
                frames: 32,
            },
        };
        assert_eq!(texture_animation_speed(&alpha), TEXTURE_DEFAULT_FPS);

        let anim = ArtResource {
            data: ArtResourceData::AnimatingMesh {
                frames: 10,
                fps: 12,
                start_dist: 0,
                end_dist: 0,
            },
            ..alpha
        };
        assert_eq!(texture_animation_speed(&anim), 12);
    }

    #[test]
    fn lava_wave_matches_java_formula() {
        // R7: LavaWaveControl — амплитуда 0.08, длина 3, скорость 3.
        assert_eq!(lava_wave_offset(0.0, 0.0, 0.0), 0.0);
        // Амплитуда никогда не превышается.
        for i in 0..100 {
            for j in 0..20 {
                let (x, z, t) = (i as f32 * 0.37, j as f32 * 0.41, i as f32 * 0.13);
                let offset = lava_wave_offset(x, z, t);
                assert!(offset.abs() <= LAVA_WAVE_AMPLITUDE + 1e-6, "{offset}");
            }
        }
        // Волна бежит по X: при сдвиге времени на WAVE_LENGTH/WAVE_SPEED
        // картина повторяется.
        let shift = LAVA_WAVE_LENGTH / LAVA_WAVE_SPEED;
        let a = lava_wave_offset(1.3, 0.7, 0.4);
        let b = lava_wave_offset(1.3, 0.7, 0.4 + shift);
        assert!((a - b).abs() < 1e-4, "{a} vs {b}");
        // Точно воспроизводим формулу Java.
        let freq = 2.0 * PI / LAVA_WAVE_LENGTH;
        let expected =
            LAVA_WAVE_AMPLITUDE * ((1.7 - 2.5 * LAVA_WAVE_SPEED) * freq).sin() * (0.9 * freq).cos();
        assert!((lava_wave_offset(1.7, 0.9, 2.5) - expected).abs() < 1e-6);
    }
}
