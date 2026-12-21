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
use ok_game::map_scene_snapshot::MapSceneSnapshot;
use ok_game::world::TileState;
#[cfg(test)]
use ok_game::world::World;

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
fn has_same_tile(world: &MapSceneSnapshot, kwd: &KwdFile, x: i32, y: i32, terrain_id: u8) -> bool {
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
pub fn build_bed(world: &MapSceneSnapshot, kwd: &KwdFile, tile: &TileState, terrain: &Terrain) -> Vec<BedPiece> {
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

/// Эффективный terrain тайла: bridge-terrain комнаты-моста заменяет terrain
/// тайла (порт `KwdFile.getTerrainBridge` в `MapViewController.handleTile`).
pub fn effective_terrain<'a>(kwd: &'a KwdFile, tile: &TileState) -> Option<&'a Terrain> {
    kwd.terrain_bridge(tile.bridge, tile.terrain_id)
        .or_else(|| kwd.terrain_tiles.as_ref()?.get(&tile.terrain_id))
}

/// Дно воды/лавы для любого тайла, включая комнату-мост (R12).
///
/// Java после обработки комнаты подменяет terrain на bridge-terrain и
/// вызывает `handleTop` — то есть строит `WaterConstructor` под комнатой.
/// Здесь terrain разрешается тем же правилом, поэтому вызов работает и для
/// обычного тайла воды/лавы, и для тайла комнаты над водой/лавой.
pub fn build_bed_for_tile(world: &MapSceneSnapshot, kwd: &KwdFile, tile: &TileState) -> Vec<BedPiece> {
    let Some(terrain) = effective_terrain(kwd, tile) else {
        return Vec::new();
    };
    if !terrain.has_flag(terrain_flag::CONSTRUCTION_TYPE_WATER) {
        return Vec::new();
    }
    build_bed(world, kwd, tile, terrain)
}

/// Порт `SingleTileConstructor.isSolidTile`.
fn is_solid_tile(world: &MapSceneSnapshot, kwd: &KwdFile, x: i32, y: i32) -> bool {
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

/// Порт `MapViewController.handleTop`: у Hero Lair (terrain id 35) без
/// `complete_resource` модель называется `hero_outpost_floor` (R11).
pub const HERO_LAIR_TERRAIN_ID: u8 = 35;
const HERO_OUTPOST_FLOOR: &str = "hero_outpost_floor";

/// Имя модели для `SingleQuadConstructor.construct` (R11).
///
/// Java: `(model == null && terrain.getTerrainId() == 35)
/// ? "hero_outpost_floor" : model.getName()`, затем для OWNABLE (кроме 35)
/// добавляется `ownerId - 1 + "_"`.
pub fn quad_model_name(terrain: &Terrain, owner_id: u8) -> Option<String> {
    let mut model = match terrain.complete_resource.as_ref() {
        Some(resource) => resource.name.clone(),
        None if terrain.terrain_id == HERO_LAIR_TERRAIN_ID => HERO_OUTPOST_FLOOR.to_string(),
        None => return None,
    };

    // Если ownable, первым идёт playerId. Исключение — Hero Lair (id 35).
    if terrain.has_flag(terrain_flag::OWNABLE) && terrain.terrain_id != HERO_LAIR_TERRAIN_ID {
        model.push_str(&format!("{}_", owner_id as i32 - 1));
    }
    Some(model)
}

/// Порт `SingleQuadConstructor.construct`: 2×2 куска пола/верха terrain
/// с `CONSTRUCTION_TYPE_QUAD`.
pub fn build_quad(
    world: &MapSceneSnapshot,
    kwd: &KwdFile,
    tile: &TileState,
    terrain: &Terrain,
) -> Vec<BedPiece> {
    let Some(model) = quad_model_name(terrain, tile.owner_id) else {
        return Vec::new();
    };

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
// Match Java's getTerrain(tile) before applying a bridge substrate. A hidden
// liquid tile may resolve to rock and must not enter the visible lake batch.
fn surface_terrain_id(world: &MapSceneSnapshot, kwd: &KwdFile, tile: &TileState) -> u8 {
    let rendered_id = world.render_terrain_id(tile.x, tile.y).unwrap_or(tile.terrain_id);
    kwd.terrain_bridge(tile.bridge, rendered_id)
        .map_or(rendered_id, |terrain| terrain.terrain_id)
}

fn find_terrain_batch(
    world: &MapSceneSnapshot,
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
    let effective_id = surface_terrain_id(world, kwd, tile);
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
pub fn build_surface(world: &MapSceneSnapshot, kwd: &KwdFile, terrain_id: u8) -> Vec<SurfaceVertex> {
    build_surface_animated(world, kwd, terrain_id, None)
}

/// То же, но с волнами лавы (`LavaWaveControl`): `wave_time` — время
/// анимации в секундах, `None` — статичная поверхность (вода).
///
/// Порт `LavaWaveControl.controlUpdate`: смещение считается для каждой
/// вершины по её базовым координатам X/Z.
pub fn build_surface_animated(
    world: &MapSceneSnapshot,
    kwd: &KwdFile,
    terrain_id: u8,
    wave_time: Option<f32>,
) -> Vec<SurfaceVertex> {
    let mut visited = HashSet::new();
    let mut vertices = Vec::new();

    for tile in world.tiles() {
        // Порт `MapViewController.refreshWaterAndLavaSurfaces` +
        // `findTerrainBatch`: поверхность рисуется и под мостами, когда
        // bridge-terrain заменяет terrain тайла (вода/лава под комнатой).
        let effective_id = surface_terrain_id(world, kwd, tile);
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
        vertices.extend(build_surface_quads(&batch, wave_time));
    }

    vertices
}

/// Квады поверхности (6 вершин на тайл) для произвольного набора координат.
///
/// Порт `Water.createMesh` без привязки к terrain-каталогу: используется и
/// для обычных водоёмов, и для водоёмов Temple (R9), у которых тайлы — это
/// тайлы комнаты, а не terrain воды.
pub fn build_surface_quads(
    coordinates: &[(u16, u16)],
    wave_time: Option<f32>,
) -> Vec<SurfaceVertex> {
    let mut coordinates = coordinates.to_vec();
    coordinates.sort_unstable_by_key(|&(x, y)| (y, x));
    let mut vertices = Vec::with_capacity(coordinates.len() * 6);
    for (x, y) in coordinates {
        let (x, y) = (x as f32, y as f32);
        let x0 = (x - 0.5) * TILE_WIDTH;
        let x1 = (x + 0.5) * TILE_WIDTH;
        let z0 = (y - 0.5) * TILE_WIDTH;
        let z1 = (y + 0.5) * TILE_WIDTH;
        // vertice1..4, затем индексы 3,4,2,2,1,3.
        let positions = [(x0, z0), (x1, z0), (x0, z1), (x1, z1)];
        for index in [2usize, 3, 1, 1, 0, 2] {
            let (px, pz) = positions[index];
            let py = WATER_LEVEL + wave_time.map_or(0.0, |time| lava_wave_offset(px, pz, time));
            vertices.push(SurfaceVertex {
                position: [px, py, pz],
                uv: [
                    if index % 2 == 0 { 0.0 } else { 1.0 },
                    if index < 2 { 0.0 } else { 1.0 },
                ],
            });
        }
    }
    vertices
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hidden_liquid_only_enters_surface_after_script_reveal() {
        use ok_assets::kwd::{BridgeTerrainType, GameMap, LevelInfo, Tile};
        const ROCK: u8 = 1;
        const WATER: u8 = 2;
        let kwd = KwdFile {
            level: Some(LevelInfo::default()),
            map: Some(GameMap { width: 3, height: 3, tiles: vec![Tile {
                terrain_id: WATER, player_id: 2, bridge: BridgeTerrainType::None, unknown: 0,
            }; 9] }),
            terrain_tiles: Some([
                (ROCK, Terrain { terrain_id: ROCK, name: "Rock".into(), flags: terrain_flag::SOLID, ..Terrain::default() }),
                (WATER, Terrain { terrain_id: WATER, flags: terrain_flag::WATER | terrain_flag::CONSTRUCTION_TYPE_WATER, ..Terrain::default() }),
            ].into_iter().collect()),
            ..KwdFile::default()
        };
        let mut world = World::new(&kwd, &[3]).unwrap();
        assert_eq!(build_surface(&MapSceneSnapshot::new(&world, &kwd, 3), &kwd, WATER).len(), 9 * 6);
        world.enable_fog_of_war(&kwd, 3);
        assert!(build_surface(&MapSceneSnapshot::new(&world, &kwd, 3), &kwd, WATER).is_empty());
        world.fog_of_war_mut().unwrap().reveal_script_tiles(&[(1, 1)], true);
        assert_eq!(build_surface(&MapSceneSnapshot::new(&world, &kwd, 3), &kwd, WATER).len(), 6);
    }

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

    fn sprite(name: &str) -> ArtResource {
        ArtResource {
            name: name.into(),
            flags: 0,
            type_raw: 0,
            r#type: None,
            sometimes_one: 0,
            start_af: None,
            end_af: None,
            unknown_n: None,
            data: ArtResourceData::Sprite {
                width: 1.0,
                height: 1.0,
                frames: 1,
            },
        }
    }

    fn terrain(terrain_id: u8, flags: u32) -> Terrain {
        Terrain {
            terrain_id,
            flags,
            ..Terrain::default()
        }
    }

    #[test]
    fn quad_model_name_uses_hero_outpost_floor_for_lair() {
        // R11: terrain id 35 без complete_resource -> hero_outpost_floor;
        // OWNABLE-суффикс к нему не применяется.
        let lair = terrain(HERO_LAIR_TERRAIN_ID, terrain_flag::OWNABLE);
        assert_eq!(
            quad_model_name(&lair, 2).as_deref(),
            Some(HERO_OUTPOST_FLOOR)
        );

        // Обычный ownable terrain получает суффикс ownerId - 1.
        let mut path = terrain(7, terrain_flag::OWNABLE);
        path.complete_resource = Some(sprite("Path"));
        assert_eq!(quad_model_name(&path, 3).as_deref(), Some("Path2_"));

        // Без ресурса и не Hero Lair — пусто (Java упал бы, рендер молчит).
        assert_eq!(quad_model_name(&terrain(9, 0), 1), None);
    }

    #[test]
    fn hero_lair_quad_builds_outpost_floor_pieces() {
        // R11: полный путь `build_quad` для id 35 без complete_resource.
        use ok_assets::kwd::{GameMap, Tile};

        let kwd = KwdFile {
            map: Some(GameMap {
                width: 1,
                height: 1,
                tiles: vec![Tile {
                    terrain_id: HERO_LAIR_TERRAIN_ID,
                    player_id: 1,
                    bridge: ok_assets::kwd::BridgeTerrainType::None,
                    unknown: 0,
                }],
            }),
            terrain_tiles: Some(
                [
                    (1, terrain(1, 0)),
                    (
                        HERO_LAIR_TERRAIN_ID,
                        terrain(
                            HERO_LAIR_TERRAIN_ID,
                            terrain_flag::OWNABLE | terrain_flag::CONSTRUCTION_TYPE_QUAD,
                        ),
                    ),
                ]
                .into_iter()
                .collect(),
            ),
            ..KwdFile::default()
        };
        let world = World::new(&kwd, &[1]).expect("world");
        let tile = world.tile(0, 0).expect("tile");
        let lair = kwd
            .terrain_tiles
            .as_ref()
            .and_then(|t| t.get(&HERO_LAIR_TERRAIN_ID))
            .expect("terrain");
        let pieces = build_quad(&MapSceneSnapshot::new(&world, &kwd, 3), &kwd, tile, lair);
        assert_eq!(pieces.len(), 4);
        assert!(
            pieces
                .iter()
                .all(|p| p.model.starts_with(HERO_OUTPOST_FLOOR)),
            "{:?}",
            pieces.iter().map(|p| &p.model).collect::<Vec<_>>()
        );
    }

    #[test]
    fn room_bridge_builds_water_bed() {
        // R12: тайл комнаты над водой: effective terrain — вода, дно строится.
        use ok_assets::kwd::catalog::Room;
        use ok_assets::kwd::{BridgeTerrainType, GameMap, Tile};
        use std::collections::BTreeMap;

        const ROOM_TERRAIN: u8 = 2;
        const WATER_TERRAIN: u8 = 3;

        let mut water = terrain(
            WATER_TERRAIN,
            terrain_flag::WATER | terrain_flag::CONSTRUCTION_TYPE_WATER,
        );
        water.complete_resource = Some(sprite("Water"));

        let room = Room {
            room_id: 1,
            terrain_id: ROOM_TERRAIN,
            name: "Stone Bridge".into(),
            flags: 0, // не PLACEABLE_ON_LAND -> мост возможен
            ..Room::default()
        };

        let kwd = KwdFile {
            map: Some(GameMap {
                width: 1,
                height: 1,
                tiles: vec![Tile {
                    terrain_id: ROOM_TERRAIN,
                    player_id: 1,
                    bridge: BridgeTerrainType::Water,
                    unknown: 0,
                }],
            }),
            terrain_tiles: Some(BTreeMap::from([
                (ROOM_TERRAIN, terrain(ROOM_TERRAIN, terrain_flag::ROOM)),
                (WATER_TERRAIN, water),
            ])),
            rooms_by_terrain_id: Some(BTreeMap::from([(ROOM_TERRAIN, room)])),
            water_terrain_id: Some(WATER_TERRAIN),
            ..KwdFile::default()
        };
        let world = World::new(&kwd, &[1]).expect("world");
        let tile = world.tile(0, 0).expect("tile");

        assert_eq!(
            effective_terrain(&kwd, tile).map(|t| t.terrain_id),
            Some(WATER_TERRAIN)
        );
        let bed = build_bed_for_tile(&MapSceneSnapshot::new(&world, &kwd, 3), &kwd, tile);
        assert!(!bed.is_empty());
        assert!(bed.iter().all(|p| p.model.starts_with("Water")), "{bed:?}");
    }

    #[test]
    fn ordinary_water_tile_still_builds_bed() {
        // R12: без моста работает прежний путь (свой terrain).
        use ok_assets::kwd::{BridgeTerrainType, GameMap, Tile};

        let mut water = terrain(
            3,
            terrain_flag::WATER | terrain_flag::CONSTRUCTION_TYPE_WATER,
        );
        water.complete_resource = Some(sprite("Lava"));
        let kwd = KwdFile {
            map: Some(GameMap {
                width: 1,
                height: 1,
                tiles: vec![Tile {
                    terrain_id: 3,
                    player_id: 0,
                    bridge: BridgeTerrainType::None,
                    unknown: 0,
                }],
            }),
            terrain_tiles: Some([(3, water)].into_iter().collect()),
            ..KwdFile::default()
        };
        let world = World::new(&kwd, &[]).expect("world");
        let tile = world.tile(0, 0).expect("tile");
        assert_eq!(
            effective_terrain(&kwd, tile).map(|t| t.terrain_id),
            Some(3)
        );
        assert!(!build_bed_for_tile(&MapSceneSnapshot::new(&world, &kwd, 3), &kwd, tile).is_empty());
    }

    #[test]
    fn surface_quads_cover_coordinates_at_water_level() {
        // R9: поверхность для водоёма Temple из мировых координат.
        let vertices = build_surface_quads(&[(2, 3), (1, 3)], None);
        assert_eq!(vertices.len(), 12); // 2 тайла * 6 вершин
        assert!(vertices.iter().all(|v| v.position[1] == WATER_LEVEL));
        // Первый тайл — (1,3) после сортировки по (y, x).
        let xs: Vec<f32> = vertices.iter().map(|v| v.position[0]).collect();
        assert!(xs.iter().any(|x| (*x - 0.5).abs() < 1e-6));
        assert!(xs.iter().any(|x| (*x - 1.5).abs() < 1e-6));
    }
}
