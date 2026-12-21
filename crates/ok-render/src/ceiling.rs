//! Потолок пещеры и clearance-поля: порт
//! `toniarts.openkeeper.view.map.{Ceiling,ClearanceField,ClearanceFieldSamples}`
//! и `PillarPlacement` (R4).
//!
//! Потолок строится как один общий меш на каждый материал: по патчу на
//! каждый открытый (не SOLID, не столб, видимый) тайл. Высота патча берётся
//! из [`ClearanceField`] — «насколько далеко до ближайшей грани твёрдого
//! тайла» — и преобразуется кривой [`height_at`] так, что у стены потолок
//! опускается до `HEIGHT_APEX / 2`, а в открытом месте поднимается к
//! `HEIGHT_APEX`, никогда его не достигая.
//!
//! Оригинал: Copyright (C) 2014-2015 OpenKeeper, GPL-3.0-or-later.
//!
//! Батчи не привязаны к D3D9: интегратор сам заливает вершины/индексы и
//! использует [`CeilingMaterial`] как ссылку на материал (текстура + тинт
//! `setTerrainMaterialLighting`).

use std::collections::{BTreeMap, HashMap, HashSet};

use ok_assets::kwd::terrain::{terrain_flag, Terrain};
use ok_assets::kwd::KwdFile;
use ok_game::map_scene_snapshot::MapSceneSnapshot;
use ok_game::world::{RoomInstance, TileState};
#[cfg(test)]
use ok_game::world::World;

use crate::deform::Deformer;
use crate::mesh_cache::MeshCache;
use crate::tex_cache::TextureCache;

/// Порт `WorldUtils.TILE_WIDTH` (в DK2 = 1.0).
pub const TILE_WIDTH: f32 = 1.0;
/// Порт `WorldUtils.UNDERFLOOR_HEIGHT` (в DK2 = 0).
pub const UNDERFLOOR_HEIGHT: f32 = 0.0;
/// Текстура потолка по умолчанию (`Ceiling.construct`: `"Ceiling"`).
pub const DEFAULT_CEILING_TEXTURE: &str = "Ceiling";

/// Порт `ClearanceField.MAX_CLEARANCE`.
pub const MAX_CLEARANCE: f32 = 15.0;
/// Порт `ClearanceField.SEARCH_LIMIT`: дальше четырёх тайлов — полная
/// прозрачность (`MAX_CLEARANCE`).
const SEARCH_LIMIT: f32 = 4.0;
/// Порт `ClearanceField.SEARCH_RADIUS`.
const SEARCH_RADIUS: i32 = 5;

/// `DkFalloff.glsllib` `DK_SOFT_FALLOFF_TAIL_TILES` (как в scene.rs).
pub const SOFT_FALLOFF_TAIL: f32 = 0.1;

/// Порт `dkFalloff` (таблица DK2, как [`crate::scene`]).
fn dk_falloff(n: f32) -> f32 {
    if n < 0.5 {
        1e6
    } else if n < 256.0 {
        0.25 + 16.0 / n
    } else {
        n - 256.0
    }
}

/// Порт `dkFalloffMonotonic` (только для smooth-источников, курсор).
fn dk_falloff_monotonic(n: f32) -> f32 {
    if n < 0.5 {
        1e6
    } else {
        0.25 + 16.0 / n
    }
}

/// `dkTorchEdgeTint` (`DkFalloff.glsllib`): к краю пятна факела зелёный и
/// синий гаснут быстрее красного (0.8/1.4).
fn torch_edge_tint(contribution: [f32; 3], color: [f32; 3]) -> [f32; 3] {
    let peak = color[0].max(color[1]).max(color[2]);
    let f = if peak > 0.0 {
        (contribution[0]
            .max(contribution[1])
            .max(contribution[2])
            / peak)
            .clamp(0.0, 1.0)
    } else {
        0.0
    };
    [
        contribution[0],
        contribution[1] * f.powf(0.8),
        contribution[2] * f.powf(1.4),
    ]
}

/// Порт `Ceiling.HEIGHT_APEX`.
pub const HEIGHT_APEX: f32 = 4.0;
/// Порт `Ceiling.STEP`: половина тайла между вершинами и для нормалей.
pub const STEP: f32 = 0.5;
/// Порт `Ceiling.SPLIT_THRESHOLD`: насколько поверхность в центре квада
/// может отойти от плоского квада, прежде чем он получит центральную
/// вершину.
pub const SPLIT_THRESHOLD: f32 = 0.12;

/// Порт `ClearanceFieldSamples.MINIMUM_TILES_FOR_CACHE`.
pub const MINIMUM_TILES_FOR_CACHE: usize = 1024;
/// Порт `ClearanceFieldSamples.SAMPLES_PER_TILE`: четверть тайла.
pub const SAMPLES_PER_TILE: i32 = 4;
const SAMPLE_MARGIN: i32 = SAMPLES_PER_TILE;
const GRID_TOLERANCE: f32 = 0.0001;

/// Порт `PillarPlacement.PILLAR_ROOM_IDS`: комнаты, у которых угловой
/// предмет — настоящий столб. Work Shop (10) и Temple (13) исключены,
/// Lair (2) и Prison (11) не имеют столбов вовсе.
pub const PILLAR_ROOM_IDS: [u8; 7] = [1, 4, 12, 14, 15, 16, 26];

/// `Math.round(float)`: половина округляется вверх (в сторону +∞).
fn java_round(value: f32) -> i32 {
    (value + 0.5).floor() as i32
}

/// Порт `ClearanceField`: насколько высоко над точкой может подняться
/// потолок — в единицах `0..MAX_CLEARANCE`, четыре расстояния до
/// ближайшей грани твёрдого тайла (не более четырёх тайлов).
#[derive(Debug, Clone)]
pub struct ClearanceField {
    width: usize,
    height: usize,
    solid: Vec<bool>,
}

impl ClearanceField {
    /// `solid` — по записи на тайл, построчно (`y * width + x`).
    ///
    /// # Panics
    /// Если длина `solid` не равна `width * height`.
    pub fn new(width: usize, height: usize, solid: Vec<bool>) -> Self {
        assert_eq!(
            solid.len(),
            width * height,
            "clearance: размер сетки не совпадает с width * height"
        );
        Self {
            width,
            height,
            solid,
        }
    }

    /// Ширина карты в тайлах.
    pub fn width(&self) -> usize {
        self.width
    }

    /// Высота карты в тайлах.
    pub fn height(&self) -> usize {
        self.height
    }

    /// Число твёрдых тайлов (для проверок интегратора/тестов).
    pub fn solid_count(&self) -> usize {
        self.solid.iter().filter(|solid| **solid).count()
    }

    /// Порт `ClearanceField.clearanceAt`.
    ///
    /// `world_x`/`world_y` — непрерывные координаты в тайлах (ось Y карты).
    pub fn clearance_at(&self, world_x: f32, world_y: f32) -> f32 {
        let base_x = java_round(world_x);
        let base_y = java_round(world_y);
        let mut best_distance = SEARCH_LIMIT;

        for oy in -SEARCH_RADIUS..=SEARCH_RADIUS {
            let ty = base_y + oy;
            if ty < 0 || ty >= self.height as i32 {
                continue;
            }
            for ox in -SEARCH_RADIUS..=SEARCH_RADIUS {
                let tx = base_x + ox;
                if tx < 0 || tx >= self.width as i32 {
                    continue;
                }
                if !self.solid[ty as usize * self.width + tx as usize] {
                    continue;
                }

                // Расстояние до прямоугольника: 0, если точка над самим
                // тайлом, иначе расстояние до ближайшей грани.
                let dx = (world_x - tx as f32).abs().max(0.0) - 0.5;
                let dx = dx.max(0.0);
                let dy = (world_y - ty as f32).abs().max(0.0) - 0.5;
                let dy = dy.max(0.0);
                let distance = (dx * dx + dy * dy).sqrt();
                if distance == 0.0 {
                    return 0.0;
                }
                if distance < best_distance {
                    best_distance = distance;
                }
            }
        }

        (4.0 * best_distance).min(MAX_CLEARANCE)
    }
}

/// Кеш выборок `ClearanceField` на четверть-тайловой сетке.
///
/// Вершины потолка, центры квадов и выборки нормалей лежат на такой сетке,
/// и соседние патчи многократно запрашивают одни и те же точки. Один кеш
/// разделяется всеми материальными батчами одной перестройки.
pub struct ClearanceFieldSamples<'a> {
    field: &'a ClearanceField,
    cache: Option<SampleCache>,
}

struct SampleCache {
    grid_width: usize,
    values: Vec<f32>,
    cached: Vec<bool>,
}

impl<'a> ClearanceFieldSamples<'a> {
    /// Порт `ClearanceFieldSamples(ClearanceField, boolean cacheEnabled)`.
    pub fn new(field: &'a ClearanceField, cache_enabled: bool) -> Self {
        let cache = cache_enabled.then(|| {
            let grid_width = field.width * SAMPLES_PER_TILE as usize + SAMPLE_MARGIN as usize + 1;
            let grid_height = field.height * SAMPLES_PER_TILE as usize + SAMPLE_MARGIN as usize + 1;
            let len = grid_width * grid_height;
            SampleCache {
                grid_width,
                values: vec![0.0; len],
                cached: vec![false; len],
            }
        });
        Self { field, cache }
    }

    /// Порт `ClearanceFieldSamples.clearanceAt`.
    pub fn clearance_at(&mut self, world_x: f32, world_y: f32) -> f32 {
        let Some(cache) = self.cache.as_mut() else {
            return self.field.clearance_at(world_x, world_y);
        };

        let grid_x_value = world_x * SAMPLES_PER_TILE as f32;
        let grid_y_value = world_y * SAMPLES_PER_TILE as f32;
        let grid_x = java_round(grid_x_value);
        let grid_y = java_round(grid_y_value);
        let max_x = self.field.width as i32 * SAMPLES_PER_TILE;
        let max_y = self.field.height as i32 * SAMPLES_PER_TILE;
        if (grid_x_value - grid_x as f32).abs() > GRID_TOLERANCE
            || (grid_y_value - grid_y as f32).abs() > GRID_TOLERANCE
            || grid_x < -SAMPLE_MARGIN
            || grid_x > max_x
            || grid_y < -SAMPLE_MARGIN
            || grid_y > max_y
        {
            return self.field.clearance_at(world_x, world_y);
        }

        let index = (grid_y + SAMPLE_MARGIN) as usize * cache.grid_width
            + (grid_x + SAMPLE_MARGIN) as usize;
        if cache.cached[index] {
            return cache.values[index];
        }

        let clearance = self.field.clearance_at(world_x, world_y);
        cache.values[index] = clearance;
        cache.cached[index] = true;
        clearance
    }
}

/// Матрица комнаты (порт `EntityInstance.getCoordinatesAsMatrix`).
struct RoomMatrix {
    width: i32,
    height: i32,
    start_x: i32,
    start_y: i32,
    cells: Vec<bool>,
}

impl RoomMatrix {
    fn from_room(room: &RoomInstance) -> Option<Self> {
        let (mut min_x, mut min_y) = (i32::MAX, i32::MAX);
        let (mut max_x, mut max_y) = (i32::MIN, i32::MIN);
        for &(x, y) in &room.coordinates {
            let (x, y) = (x as i32, y as i32);
            min_x = min_x.min(x);
            min_y = min_y.min(y);
            max_x = max_x.max(x);
            max_y = max_y.max(y);
        }
        if min_x == i32::MAX {
            return None;
        }
        let width = max_x - min_x + 1;
        let height = max_y - min_y + 1;
        let mut cells = vec![false; (width * height) as usize];
        for &(x, y) in &room.coordinates {
            let lx = x as i32 - min_x;
            let ly = y as i32 - min_y;
            cells[(ly * width + lx) as usize] = true;
        }
        Some(Self {
            width,
            height,
            start_x: min_x,
            start_y: min_y,
            cells,
        })
    }

    fn has(&self, x: i32, y: i32) -> bool {
        if x < 0 || y < 0 || x >= self.width || y >= self.height {
            return false;
        }
        self.cells[(y * self.width + x) as usize]
    }
}

/// Порт `PillarPlacement.getPillarTiles` для одной комнаты.
///
/// Столб ставится только в точный угол (две перпендикулярные свободные
/// стороны), у которого вся внутренняя 3×3 область принадлежит комнате.
fn get_pillar_tiles(room: &RoomInstance, out: &mut HashSet<(u16, u16)>) {
    if !PILLAR_ROOM_IDS.contains(&room.room_id) {
        return;
    }
    let Some(map) = RoomMatrix::from_room(room) else {
        return;
    };

    for &(px, py) in &room.coordinates {
        let x = px as i32 - map.start_x;
        let y = py as i32 - map.start_y;
        let north = !map.has(x, y - 1);
        let south = !map.has(x, y + 1);
        let east = !map.has(x + 1, y);
        let west = !map.has(x - 1, y);

        let free_count = [north, south, east, west].iter().filter(|f| **f).count();
        let exact_corner = free_count == 2 && !(north && south) && !(east && west);
        if !exact_corner {
            continue;
        }

        // goWest = EAST свободен; goNorth = SOUTH свободен — блок из угла
        // уходит внутрь комнаты.
        let go_west = east;
        let go_north = south;
        let mut interior = true;
        for dy in 0..3 {
            let yp = if go_north { -dy } else { dy };
            for dx in 0..3 {
                let xp = if go_west { -dx } else { dx };
                if !map.has(x + xp, y + yp) {
                    interior = false;
                    break;
                }
            }
            if !interior {
                break;
            }
        }
        if interior {
            out.insert((px, py));
        }
    }
}

/// Все тайлы-столбы карты: порт `PillarPlacement.getPillarTiles` по всем
/// инстансам комнат.
pub fn pillar_tiles(world: &MapSceneSnapshot) -> HashSet<(u16, u16)> {
    let mut tiles = HashSet::new();
    for room in world.rooms.iter() {
        get_pillar_tiles(room, &mut tiles);
    }
    tiles
}

/// Высота потолка над непрерывной точкой (порт `Ceiling.heightAt`).
///
/// Парабола с вершиной на шаг дальше `MAX_CLEARANCE`: монотонна и вогнута
/// на всём входном диапазоне. При `clearance == 0` (грань стены) даёт
/// `HEIGHT_APEX / 2`.
pub fn height_at(samples: &mut ClearanceFieldSamples<'_>, px: f32, py: f32) -> f32 {
    let clearance = samples.clearance_at(px, py);
    let t = HEIGHT_APEX - clearance / 4.0;
    HEIGHT_APEX - (t * t) / 8.0
}

/// Нормаль вниз из центральных разностей поверхности высот (порт
/// `Ceiling.normalAt`).
pub fn normal_at(samples: &mut ClearanceFieldSamples<'_>, px: f32, py: f32) -> [f32; 3] {
    let hu0 = height_at(samples, px - STEP, py);
    let hu1 = height_at(samples, px + STEP, py);
    let hv0 = height_at(samples, px, py - STEP);
    let hv1 = height_at(samples, px, py + STEP);

    let slope_u = (hu1 - hu0) / (2.0 * STEP);
    let slope_v = (hv1 - hv0) / (2.0 * STEP);
    let length = (slope_u * slope_u + 1.0 + slope_v * slope_v).sqrt();
    [slope_u / length, -1.0 / length, slope_v / length]
}

/// Вершина потолка: позиция, нормаль, UV и суммарный вклад источников
/// (по каналам, до `dkSoftClamp`; потолок освещают только источники ниже).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CeilingVertex {
    pub position: [f32; 3],
    pub normal: [f32; 3],
    pub uv: [f32; 2],
    pub brightness: [f32; 3],
}

/// Ссылка на материал батча — порт материала `Ceiling.construct`.
///
/// `ambient`/`specular` — параметры `setTerrainMaterialLighting` в
/// нормированных компонентах `0..=2` (флаг канала прибавляет 256);
/// `None` — параметр в Java не выставлялся. `ignore_object_lights` и
/// `ambient_scale` — потолочные поправки `Ceiling.construct`.
#[derive(Debug, Clone, PartialEq)]
pub struct CeilingMaterial {
    /// Имя текстуры для `Textures/<name>.png`, если она есть в кеше.
    pub texture: Option<String>,
    /// Запрошенное имя: комната-оверрайд или `DEFAULT_CEILING_TEXTURE`.
    pub requested_texture: String,
    pub ambient: Option<[f32; 4]>,
    pub specular: Option<[f32; 4]>,
    pub diffuse: [f32; 4],
    pub ignore_object_lights: bool,
    pub ambient_scale: f32,
    /// `RenderQueue.ShadowMode.Off` — над потолком нечему давать тень.
    pub shadow_off: bool,
}

/// Один материальный батч потолка: геометрия + UV + ссылка на материал.
#[derive(Debug, Clone, PartialEq)]
pub struct CeilingBatch {
    pub terrain_id: u8,
    /// Имя оверрайда текстуры комнаты (`Room.ceiling_resource`), если есть.
    pub ceiling_resource: Option<String>,
    pub material: CeilingMaterial,
    /// Тайлы батча в порядке обхода карты (строка за строкой).
    pub tiles: Vec<(u16, u16)>,
    pub vertices: Vec<CeilingVertex>,
    /// Треугольники (индексы в `vertices`).
    pub indices: Vec<u32>,
}

impl CeilingBatch {
    /// Индексы, развёрнутые в неиндексированный triangle list: D3D9-рендер
    /// рисует только `DrawPrimitive` (`d3d9.rs:1147`), без индексного буфера.
    /// Каждый треугольник `(a, b, c)` даёт вершины `[a, b, c]` по порядку.
    pub fn triangles(&self) -> impl Iterator<Item = u32> + '_ {
        self.indices.iter().copied()
    }

    /// Вершины батча в порядке triangle list (для неиндексированного пути).
    pub fn triangle_vertices(&self) -> impl Iterator<Item = CeilingVertex> + '_ {
        self.triangles()
            .filter_map(|index| self.vertices.get(index as usize).copied())
    }

    /// Суммарная яркость источников в вершинах батча: порт per-light цикла
    /// `Vertex.vert` без насыщения канала (его делает `dkSoftClamp` суммы).
    ///
    /// `lights` — источники в jME-координатах (`[x, высота, z]`), как у
    /// `LightSource`: позиция, радиус, интенсивность, цвет и флаг
    /// `smoothFalloff` (bit 0, у курсора).
    pub fn compute_brightness<L>(&mut self, lights: L)
    where
        L: IntoIterator<Item = (([f32; 3], f32, f32, [f32; 3]), bool, bool, bool)>,
    {
        // (позиция, радиус, интенсивность, цвет), smooth, torch, yields.
        let lights: Vec<_> = lights.into_iter().collect();
        self.compute_local_brightness(|_| lights.iter().copied()
            .map(|(light, smooth, torch, yields)| (light, smooth, torch, yields, 1.0)));
    }

    /// Обход только источников, попавших в ячейку сетки данной вершины.
    pub(crate) fn compute_local_brightness<L>(&mut self, nearby: impl Fn([f32; 3]) -> L)
    where
        L: IntoIterator<Item = (([f32; 3], f32, f32, [f32; 3]), bool, bool, bool, f32)>,
    {
        for vertex in &mut self.vertices {
            let mut sum = [0.0f32; 3];
            let mut yielding = [0.0f32; 3];
            let mut torch_strength = 0.0f32;
            for ((position, radius, intensity, color), smooth, torch, yields, visibility) in nearby(vertex.position) {
                if visibility <= 0.0 { continue; }
                // `dkPointLightContribution` возвращает `lightColor * min(k, 1)`:
                // насыщение по k до умножения на цвет (в `source_brightness`
                // уже внутри).
                let k = source_brightness(
                    vertex.position,
                    vertex.normal,
                    position,
                    radius,
                    intensity,
                    smooth,
                ) * visibility;
                if k <= 0.0 {
                    continue;
                }
                let mut contribution = [color[0] * k, color[1] * k, color[2] * k];
                if torch {
                    // `Vertex.vert`: сила факела до edge-tint, затем тинт.
                    let peak = color[0].max(color[1]).max(color[2]);
                    let lit = contribution[0]
                        .max(contribution[1])
                        .max(contribution[2]);
                    torch_strength =
                        torch_strength.max(if peak > 0.0 { (lit / peak).clamp(0.0, 1.0) } else { 0.0 });
                    contribution = torch_edge_tint(contribution, color);
                }
                if yields {
                    for channel in 0..3 {
                        yielding[channel] += contribution[channel];
                    }
                } else {
                    for channel in 0..3 {
                        sum[channel] += contribution[channel];
                    }
                }
            }
            let yield_scale = 1.0 - torch_strength.clamp(0.0, 1.0);
            for channel in 0..3 {
                sum[channel] += yielding[channel] * yield_scale;
            }
            vertex.brightness = sum;
        }
    }
}

/// Тинт ambient порта `MapViewController.setTerrainMaterialLighting`.
fn ambient_color(terrain: &Terrain) -> Option<[f32; 4]> {
    if !terrain.has_flag(terrain_flag::AMBIENT_LIGHT) {
        return None;
    }
    let color = terrain.ambient_light;
    let channel = |value: u8, flag: u32| -> f32 {
        (value as u32 + if terrain.has_flag(flag) { 256 } else { 0 }) as f32 / 255.0
    };
    Some([
        channel(color.red, terrain_flag::AMBIENT_COLOR_RED),
        channel(color.green, terrain_flag::AMBIENT_COLOR_GREEN),
        channel(color.blue, terrain_flag::AMBIENT_COLOR_BLUE),
        0.0,
    ])
}

/// Тинт specular порта `MapViewController.setTerrainMaterialLighting`.
fn specular_color(terrain: &Terrain) -> Option<[f32; 4]> {
    if !terrain.has_flag(terrain_flag::TERRAIN_LIGHT) {
        return None;
    }
    let color = terrain.terrain_light;
    let channel = |value: u8, flag: u32| -> f32 {
        (value as u32 + if terrain.has_flag(flag) { 256 } else { 0 }) as f32 / 255.0
    };
    Some([
        channel(color.red, terrain_flag::TERRAIN_COLOR_RED),
        channel(color.green, terrain_flag::TERRAIN_COLOR_GREEN),
        channel(color.blue, terrain_flag::TERRAIN_COLOR_BLUE),
        0.0,
    ])
}

fn patch_vertex_index(i: usize, j: usize) -> usize {
    j * 3 + i
}

/// Порт `Ceiling.touchesAny`: тайловое пространство, края включительно.
fn touches_any(tiles: &HashSet<(u16, u16)>, px: f32, py: f32) -> bool {
    if tiles.is_empty() {
        return false;
    }
    let x0 = (px + 0.5).floor() as i32;
    let x1 = (px - 0.5).ceil() as i32;
    let y0 = (py + 0.5).floor() as i32;
    let y1 = (py - 0.5).ceil() as i32;
    for (x, y) in [(x0, y0), (x1, y0), (x0, y1), (x1, y1)] {
        if let (Ok(x), Ok(y)) = (u16::try_from(x), u16::try_from(y)) {
            if tiles.contains(&(x, y)) {
                return true;
            }
        }
    }
    false
}

#[allow(clippy::too_many_arguments)]
fn add_vertex(
    vertices: &mut Vec<CeilingVertex>,
    samples: &mut ClearanceFieldSamples<'_>,
    tile: (u16, u16),
    u: f32,
    v: f32,
    height: f32,
    deformer: Option<&Deformer>,
    straight: &HashSet<(u16, u16)>,
) {
    // Позиция в тайловом пространстве — та же единица, в которой
    // `ClearanceField` индексирует твёрдость.
    let px = tile.0 as f32 - 0.5 + u;
    let py = tile.1 as f32 - 0.5 + v;
    let mut position = [px * TILE_WIDTH, UNDERFLOOR_HEIGHT + height, py * TILE_WIDTH];
    let mut normal = normal_at(samples, px, py);
    // `Ceiling.addVertex`: на грани стены потолок ниже и изгибается вместе
    // с ней; над столбами (straight) и выше поля деформации — не трогаем.
    if let Some(deformer) = deformer {
        if !touches_any(straight, px, py) {
            (position, normal) = deformer.deform_with_normal(position, normal);
        }
    }
    vertices.push(CeilingVertex {
        position,
        normal,
        uv: [u, v],
        // Шейдер суммирует только свет: ambient карты масштабирован нулём
        // (`Ceiling.construct`: `AmbientScale = 0`).
        brightness: [0.0; 3],
    });
}

/// Яркость источника в точке потолка — точный `dkPointLightContribution`
/// (`DkFalloff.glsllib`) с нормальным членом: нормаль потолка смотрит вниз,
/// поэтому источник должен быть НИЖЕ поверхности, иначе вклад нулевой.
///
/// Невыразимо в fixed-function D3D9 (per-light цикл шейдера), поэтому
/// яркость сворачивается в множитель цвета вершины, а цвет источника
/// теряется (взят максимум канала). Ambient/Specular материала
/// (`setTerrainMaterialLighting`) переносятся как материал батча.
pub fn source_brightness(
    position: [f32; 3],
    normal: [f32; 3],
    light_position: [f32; 3],
    radius: f32,
    intensity: f32,
    smooth_falloff: bool,
) -> f32 {
    let d = [
        light_position[0] - position[0],
        light_position[1] - position[1],
        light_position[2] - position[2],
    ];
    let d2 = d[0] * d[0] + d[1] * d[1] + d[2] * d[2];
    let r = radius + SOFT_FALLOFF_TAIL;
    let r2 = r * r;
    if r2 <= 0.0 || d2 >= r2 {
        return 0.0;
    }
    let facing = normal[0] * d[0] + normal[1] * d[1] + normal[2] * d[2];
    // `dkPointLightContribution`: у верхних граней |facing|, иначе max(facing, 0).
    let lam = if normal[1] > 0.5 {
        facing.abs()
    } else {
        facing.max(0.0)
    } * intensity;
    let n = (16.0 * d2).floor();
    let f = if smooth_falloff {
        dk_falloff_monotonic(n)
    } else {
        dk_falloff(n)
    };
    let k = (r2 - d2) * f * (1.0 / r2) * lam;
    k.clamp(0.0, 1.0)
}

/// Меш одного материального батча: 3×3 вершин на тайл, 2×2 квада,
/// центр квада добавляется, если поверхность уходит от плоского квада
/// больше чем на `SPLIT_THRESHOLD` (порт `Ceiling.createMesh`).
fn create_mesh(
    tiles: &[(u16, u16)],
    samples: &mut ClearanceFieldSamples<'_>,
    deformer: Option<&Deformer>,
    straight: &HashSet<(u16, u16)>,
) -> (Vec<CeilingVertex>, Vec<u32>) {
    let mut vertices = Vec::with_capacity(tiles.len() * 9);
    let mut indices = Vec::with_capacity(tiles.len() * 24);

    for &tile in tiles {
        let base = vertices.len() as u32;
        let mut heights = [0.0f32; 9];

        for j in 0..3 {
            for i in 0..3 {
                let u = i as f32 * STEP;
                let v = j as f32 * STEP;
                let height = height_at(samples, tile.0 as f32 - 0.5 + u, tile.1 as f32 - 0.5 + v);
                heights[patch_vertex_index(i, j)] = height;
                add_vertex(
                    &mut vertices,
                    samples,
                    tile,
                    u,
                    v,
                    height,
                    deformer,
                    straight,
                );
            }
        }

        // 2×2 квада по сетке 3×3, намотка вниз. Квад, от которого
        // поверхность уходит, получает центральную вершину и 4 треугольника;
        // его края остаются на месте, поэтому соседние патчи не расходятся.
        for cj in 0..2 {
            for ci in 0..2 {
                let top_left = base + patch_vertex_index(ci, cj) as u32;
                let top_right = base + patch_vertex_index(ci + 1, cj) as u32;
                let bottom_left = base + patch_vertex_index(ci, cj + 1) as u32;
                let bottom_right = base + patch_vertex_index(ci + 1, cj + 1) as u32;

                let u = (ci as f32 + 0.5) * STEP;
                let v = (cj as f32 + 0.5) * STEP;
                let center_height =
                    height_at(samples, tile.0 as f32 - 0.5 + u, tile.1 as f32 - 0.5 + v);
                let flat_height = (heights[patch_vertex_index(ci, cj)]
                    + heights[patch_vertex_index(ci + 1, cj)]
                    + heights[patch_vertex_index(ci, cj + 1)]
                    + heights[patch_vertex_index(ci + 1, cj + 1)])
                    / 4.0;

                if (center_height - flat_height).abs() > SPLIT_THRESHOLD {
                    let center = vertices.len() as u32;
                    add_vertex(
                        &mut vertices,
                        samples,
                        tile,
                        u,
                        v,
                        center_height,
                        deformer,
                        straight,
                    );

                    indices.extend_from_slice(&[
                        top_left,
                        top_right,
                        center,
                        top_right,
                        bottom_right,
                        center,
                        bottom_right,
                        bottom_left,
                        center,
                        bottom_left,
                        top_left,
                        center,
                    ]);
                } else {
                    indices.extend_from_slice(&[
                        top_left,
                        top_right,
                        bottom_left,
                        top_right,
                        bottom_right,
                        bottom_left,
                    ]);
                }
            }
        }
    }

    (vertices, indices)
}

fn material_for(
    terrain: &Terrain,
    requested_texture: &str,
    textures: Option<&TextureCache>,
) -> CeilingMaterial {
    // Как в сцене: текстура используется только если она есть в кеше; без
    // кеша возвращаем запрошенную ссылку, чтобы интегратор мог проверить
    // её позже.
    let texture = match textures {
        Some(cache) => cache
            .has(requested_texture)
            .then(|| requested_texture.to_string()),
        None => Some(requested_texture.to_string()),
    };
    CeilingMaterial {
        texture,
        requested_texture: requested_texture.to_string(),
        ambient: ambient_color(terrain),
        specular: specular_color(terrain),
        diffuse: [1.0, 1.0, 1.0, 1.0],
        ignore_object_lights: true,
        ambient_scale: 0.0,
        shadow_off: true,
    }
}

/// Оверрайд текстуры потолка комнаты на тайле (`getRoomCeilingResource`).
fn room_ceiling_resource(
    world: &MapSceneSnapshot,
    kwd: &KwdFile,
    tile: &TileState,
    room_by_coord: &HashMap<(u16, u16), usize>,
) -> Option<String> {
    let room_index = tile
        .room_id
        .map(|index| index as usize)
        .filter(|index| *index < world.rooms.len())
        .or_else(|| room_by_coord.get(&(tile.x, tile.y)).copied())?;
    let room = world.rooms.get(room_index)?;
    let room_def = kwd
        .rooms_by_terrain_id
        .as_ref()
        .and_then(|rooms| rooms.get(&room.terrain_id))?;
    let resource = room_def.ceiling_resource.as_ref()?;
    (!resource.name.is_empty()).then(|| resource.name.clone())
}

fn room_coordinate_index(world: &MapSceneSnapshot) -> HashMap<(u16, u16), usize> {
    let mut index = HashMap::new();
    for (room_index, room) in world.rooms.iter().enumerate() {
        for &coordinate in &room.coordinates {
            index.insert(coordinate, room_index);
        }
    }
    index
}

/// Построить все батчи потолка (порт `refreshCeilingSurface`).
///
/// `meshes` принимается для единой сигнатуры строителей сцены; потолок
/// процедурный и меши KMF не использует. `textures` проверяет наличие
/// текстуры батча в кеше EngineTextures.
pub fn build_ceiling(
    world: &MapSceneSnapshot,
    kwd: &KwdFile,
    _meshes: Option<&mut MeshCache>,
    textures: Option<&TextureCache>,
    deformer: Option<&Deformer>,
) -> Vec<CeilingBatch> {
    build_ceiling_with_visibility(world, kwd, textures, deformer, |_, _| true)
}

/// То же, но с фильтром видимости fog-of-war: невидимые тайлы патча не
/// получают (порт проверки `fogOfWarInformation.isVisible`).
pub fn build_ceiling_with_visibility<F>(
    world: &MapSceneSnapshot,
    kwd: &KwdFile,
    textures: Option<&TextureCache>,
    deformer: Option<&Deformer>,
    mut visible: F,
) -> Vec<CeilingBatch>
where
    F: FnMut(u16, u16) -> bool,
{
    let Some(terrains) = kwd.terrain_tiles.as_ref() else {
        return Vec::new();
    };
    let width = world.width as usize;
    let height = world.height as usize;
    if width == 0 || height == 0 {
        return Vec::new();
    }

    let pillars = pillar_tiles(world);
    let room_by_coord = room_coordinate_index(world);

    // Твёрдость для ClearanceField: SOLID или столб. Один проход, чтобы
    // окно поиска не переразрешал террейн 81 раз на тайл.
    //
    // Как `MapViewController.createSolidGrid` (493-509): используется
    // `getTerrain(t)`, то есть для невидимого тайла — заглушка тумана
    // (`World::render_terrain_id`), а не настоящий террейн. Поэтому под
    // туманом потолок упирается в «каменную» стену и заканчивается точно на
    // границе видимости.
    let mut solid = vec![false; width * height];
    for tile in world.tiles() {
        let index = tile.y as usize * width + tile.x as usize;
        if index >= solid.len() {
            continue;
        }
        solid[index] = world
            .render_terrain_id(tile.x, tile.y)
            .and_then(|id| terrains.get(&id))
            .map(|terrain| terrain.has_flag(terrain_flag::SOLID))
            .unwrap_or(true);
    }
    for &(x, y) in &pillars {
        let index = y as usize * width + x as usize;
        if index < solid.len() {
            solid[index] = true;
        }
    }

    // Батчи по `CeilingBatchKey(terrainId, ceilingResourceName)`.
    type CeilingBatchKey = (u8, Option<String>);
    let mut batch_tiles: BTreeMap<CeilingBatchKey, Vec<(u16, u16)>> = BTreeMap::new();
    let mut ceiling_tile_count = 0usize;
    for tile in world.tiles() {
        // Java `refreshCeilingSurface` (443-449) берёт `getTerrain(tile)`:
        // невидимый тайл разрешается в заглушку тумана, а он SOLID и в
        // батч не попадает (тот же отсев, что и явная проверка `isVisible`).
        let Some(terrain) = world
            .render_terrain_id(tile.x, tile.y)
            .and_then(|id| terrains.get(&id))
        else {
            continue;
        };
        if terrain.has_flag(terrain_flag::SOLID)
            || pillars.contains(&(tile.x, tile.y))
            || !visible(tile.x, tile.y)
        {
            continue;
        }
        let resource = room_ceiling_resource(world, kwd, tile, &room_by_coord);
        let key = (terrain.terrain_id, resource);
        batch_tiles.entry(key).or_default().push((tile.x, tile.y));
        ceiling_tile_count += 1;
    }

    if batch_tiles.is_empty() {
        return Vec::new();
    }

    let field = ClearanceField::new(width, height, solid);
    let mut samples =
        ClearanceFieldSamples::new(&field, ceiling_tile_count >= MINIMUM_TILES_FOR_CACHE);

    let mut batches = Vec::with_capacity(batch_tiles.len());
    for ((terrain_id, ceiling_resource), tiles) in batch_tiles {
        let Some(terrain) = terrains.get(&terrain_id) else {
            continue;
        };
        let requested = ceiling_resource
            .clone()
            .unwrap_or_else(|| DEFAULT_CEILING_TEXTURE.to_string());
        let material = material_for(terrain, &requested, textures);
        let (vertices, indices) = create_mesh(&tiles, &mut samples, deformer, &pillars);
        batches.push(CeilingBatch {
            terrain_id,
            ceiling_resource,
            material,
            tiles,
            vertices,
            indices,
        });
    }
    batches
}

#[cfg(test)]
mod tests {
    use super::*;
    use ok_assets::kwd::art::{ArtResource, ArtResourceData, Color};
    use ok_assets::kwd::catalog::{room_flag, Room};
    use ok_assets::kwd::{BridgeTerrainType, GameMap, LevelInfo, Tile};

    const LAND: u8 = 1;
    const ROCK: u8 = 2;
    const ROOM: u8 = 3;
    const ROOM_ID: u8 = 10;

    fn terrain(terrain_id: u8, flags: u32) -> Terrain {
        Terrain {
            terrain_id,
            flags,
            ..Terrain::default()
        }
    }

    fn art_resource(name: &str) -> ArtResource {
        ArtResource {
            name: name.to_string(),
            flags: 0,
            type_raw: 2,
            r#type: None,
            sometimes_one: 0,
            start_af: None,
            end_af: None,
            unknown_n: None,
            data: ArtResourceData::None,
        }
    }

    /// Синтетический мир `width × height`; `layout` — terrain id построчно.
    fn make_world(
        layout: &[u8],
        width: u16,
        height: u16,
        ceiling_resource: Option<&str>,
    ) -> (KwdFile, World) {
        assert_eq!(layout.len(), width as usize * height as usize);
        let tiles = layout
            .iter()
            .map(|&terrain_id| Tile {
                terrain_id,
                player_id: 0,
                bridge: BridgeTerrainType::None,
                unknown: 0,
            })
            .collect();

        let terrains: BTreeMap<u8, Terrain> = [
            (LAND, terrain(LAND, terrain_flag::OWNABLE)),
            (ROCK, terrain(ROCK, terrain_flag::SOLID)),
            (
                ROOM,
                terrain(ROOM, terrain_flag::ROOM | terrain_flag::OWNABLE),
            ),
        ]
        .into_iter()
        .collect();
        let rooms: BTreeMap<u8, Room> = [(
            ROOM,
            Room {
                room_id: ROOM_ID,
                terrain_id: ROOM,
                flags: room_flag::PLACEABLE_ON_LAND,
                ceiling_resource: ceiling_resource.map(art_resource),
                ..Room::default()
            },
        )]
        .into_iter()
        .collect();

        let kwd = KwdFile {
            level: Some(LevelInfo {
                ticks_per_sec: 30,
                ..LevelInfo::default()
            }),
            map: Some(GameMap {
                width: width as u32,
                height: height as u32,
                tiles,
            }),
            terrain_tiles: Some(terrains),
            rooms_by_terrain_id: Some(rooms),
            ..KwdFile::default()
        };
        let world = World::new(&kwd, &[0]).expect("world");
        (kwd, world)
    }

    fn room_instance(room_id: u8, coordinates: Vec<(u16, u16)>) -> RoomInstance {
        RoomInstance {
            room_id,
            terrain_id: LAND,
            has_thing: false,
            direction: None,
            initial_health: 100,
            coordinates,
            owner_id: 0,
            health: 0,
            max_health: 0,
            destroyed: false,
            wall_sections: Vec::new(),
        }
    }

    #[test]
    fn clearance_field_reports_size_and_solid_count() {
        let field = ClearanceField::new(5, 3, vec![false; 15]);
        assert_eq!(field.width(), 5);
        assert_eq!(field.height(), 3);
        assert_eq!(field.solid_count(), 0);
        assert_eq!(field.clearance_at(2.0, 1.0), MAX_CLEARANCE);

        let mut solid = vec![false; 15];
        solid[7] = true; // (1, 2) в ряду ширины 5
        let field = ClearanceField::new(5, 3, solid);
        assert_eq!(field.solid_count(), 1);
        assert_eq!(field.clearance_at(2.0, 1.0), 0.0);
    }

    #[test]
    fn clearance_grows_four_times_distance_to_a_wall_face() {
        let mut solid = vec![false; 16];
        solid[5] = true; // тайл (1, 1) в ряду ширины 4
        let field = ClearanceField::new(4, 4, solid);

        // Над самим твёрдым тайлом — ноль.
        assert_eq!(field.clearance_at(1.0, 1.0), 0.0);
        // Вплотную к грани (0.5 тайла) — 4 * 0.5 = 2.
        assert!((field.clearance_at(2.0, 1.0) - 2.0).abs() < 1e-6);
        // Тайл дальше — 4 * 1 = 4.
        assert!((field.clearance_at(2.5, 1.0) - 4.0).abs() < 1e-6);
        // По диагонали от угла: 4 * sqrt(0.5^2 + 0.5^2).
        assert!((field.clearance_at(0.0, 0.0) - 4.0 * 0.5f32.sqrt()).abs() < 1e-6);
    }

    #[test]
    fn clearance_saturates_beyond_four_tiles() {
        let mut solid = vec![false; 64];
        solid[9] = true; // (1, 1) в ряду ширины 8
        let field = ClearanceField::new(8, 8, solid);
        // Дальше четырёх тайлов от единственной стены — насыщение.
        assert_eq!(field.clearance_at(7.5, 7.5), MAX_CLEARANCE);
        assert_eq!(field.clearance_at(0.0, 7.5), MAX_CLEARANCE);
    }

    #[test]
    fn one_wide_corridor_domes_at_two_clearance() {
        // Открыт только столбец x = 1; твёрдые x = 0 и x = 2.
        let mut solid = vec![false; 3 * 3];
        for y in 0..3 {
            solid[y * 3] = true;
            solid[y * 3 + 2] = true;
        }
        let field = ClearanceField::new(3, 3, solid);
        // 0.5 тайла до каждой из двух стен.
        assert!((field.clearance_at(1.0, 1.0) - 2.0).abs() < 1e-6);
        // Середина между стенами — тот же зазор.
        assert!((field.clearance_at(1.0, 0.5) - 2.0).abs() < 1e-6);
    }

    #[test]
    fn samples_cache_has_quarter_tile_grid_size() {
        let field = ClearanceField::new(1, 1, vec![false]);
        let mut samples = ClearanceFieldSamples::new(&field, true);
        assert_eq!(samples.clearance_at(0.5, 0.5), MAX_CLEARANCE);

        let cache = samples.cache.as_ref().expect("cache");
        // width * 4 + SAMPLE_MARGIN + 1 = 1 * 4 + 4 + 1.
        assert_eq!(cache.grid_width, 9);
        assert_eq!(cache.values.len(), 9 * 9);
        let index = (2 + 4) * 9 + (2 + 4);
        assert!(cache.cached[index]);
        assert_eq!(cache.values[index], MAX_CLEARANCE);
        assert_eq!(cache.cached.iter().filter(|c| **c).count(), 1);

        // Точка вне четверть-сетки кеш не трогает.
        assert_eq!(samples.clearance_at(0.6, 0.5), MAX_CLEARANCE);
        assert_eq!(
            samples
                .cache
                .as_ref()
                .unwrap()
                .cached
                .iter()
                .filter(|c| **c)
                .count(),
            1
        );
    }

    #[test]
    fn samples_without_cache_delegate_to_field() {
        let field = ClearanceField::new(2, 2, vec![false; 4]);
        let mut samples = ClearanceFieldSamples::new(&field, false);
        assert!(samples.cache.is_none());
        assert_eq!(samples.clearance_at(1.0, 1.0), MAX_CLEARANCE);
    }

    #[test]
    fn height_curve_is_two_at_wall_and_approaches_apex() {
        let mut solid = vec![false; 8 * 8];
        solid[4 * 8 + 4] = true;

        let field = ClearanceField::new(8, 8, solid);
        let mut samples = ClearanceFieldSamples::new(&field, false);
        // Над стеной: clearance 0 -> HEIGHT_APEX / 2.
        assert!((height_at(&mut samples, 4.0, 4.0) - 2.0).abs() < 1e-6);
        // Вдали: clearance MAX_CLEARANCE -> 4 - 0.25^2 / 8.
        let apex = height_at(&mut samples, 0.0, 0.0);
        assert!((apex - (4.0 - 0.0625 / 8.0)).abs() < 1e-6);
        assert!(apex < HEIGHT_APEX);
        // Монотонность: ближе к стене — ниже (не «палатка»).
        let near = height_at(&mut samples, 4.5, 4.0);
        let far = height_at(&mut samples, 6.0, 4.0);
        assert!(near < far);
    }

    #[test]
    fn normal_faces_down_and_leans_away_from_walls() {
        let field = ClearanceField::new(8, 8, vec![false; 64]);
        let mut samples = ClearanceFieldSamples::new(&field, false);
        assert_eq!(normal_at(&mut samples, 4.0, 4.0), [0.0, -1.0, 0.0]);

        let mut solid = vec![false; 64];
        solid[4 * 8 + 4] = true;
        let field = ClearanceField::new(8, 8, solid);
        let mut samples = ClearanceFieldSamples::new(&field, false);
        // Рядом с западной стеной нормаль наклонена вниз-восток (slopeU > 0).
        let normal = normal_at(&mut samples, 4.5, 4.0);
        assert!(normal[0] > 0.0);
        assert!(normal[1] < 0.0);
        assert!((normal[2]).abs() < 1e-6);
    }

    #[test]
    fn open_map_builds_one_batch_with_nine_vertices_per_tile() {
        let (kwd, world) = make_world(&[LAND; 9], 3, 3, None);
        let batches = build_ceiling(&MapSceneSnapshot::new(&world, &kwd, 0), &kwd, None, None, None);
        assert_eq!(batches.len(), 1);
        let batch = &batches[0];
        assert_eq!(batch.terrain_id, LAND);
        assert_eq!(batch.ceiling_resource, None);
        assert_eq!(batch.tiles.len(), 9);
        assert_eq!(batch.material.requested_texture, DEFAULT_CEILING_TEXTURE);
        assert_eq!(batch.material.texture.as_deref(), Some("Ceiling"));
        assert!(batch.material.ignore_object_lights);
        assert_eq!(batch.material.ambient_scale, 0.0);
        assert!(batch.material.shadow_off);

        // Открытая карта: clearance везде 15, поверхность плоская, без
        // центральных вершин. 9 вершин и 24 индекса на тайл.
        assert_eq!(batch.vertices.len(), 9 * 9);
        assert_eq!(batch.indices.len(), 9 * 24);

        let first = batch.vertices[0];
        assert_eq!(first.uv, [0.0, 0.0]);
        assert_eq!(first.position[0], -0.5);
        assert_eq!(first.position[2], -0.5);
        assert_eq!(first.position[1], 4.0 - 0.0625 / 8.0);
        assert_eq!(first.normal, [0.0, -1.0, 0.0]);

        let last = batch.vertices[8];
        assert_eq!(last.uv, [1.0, 1.0]);
        assert_eq!(last.position[0], 0.5);
        assert_eq!(last.position[2], 0.5);

        // Первый квад: (tl, tr, bl), (tr, br, bl) — намотка вниз.
        assert_eq!(&batch.indices[..6], &[0u32, 1, 3, 1, 4, 3][..]);
    }

    #[test]
    fn solid_tiles_have_no_patch_and_are_not_in_batches() {
        let layout = [LAND, LAND, LAND, LAND, ROCK, LAND, LAND, LAND, LAND];
        let (kwd, world) = make_world(&layout, 3, 3, None);
        let batches = build_ceiling(&MapSceneSnapshot::new(&world, &kwd, 0), &kwd, None, None, None);
        assert_eq!(batches.len(), 1);
        let batch = &batches[0];
        assert_eq!(batch.tiles.len(), 8);
        assert!(!batch.tiles.contains(&(1, 1)));
        assert_eq!(batch.vertices.len(), 8 * 9);
        assert_eq!(batch.indices.len(), 8 * 24);
    }

    #[test]
    fn room_ceiling_override_forms_its_own_material_batch() {
        let layout = [LAND, LAND, LAND, LAND, ROOM, LAND, LAND, LAND, LAND];
        let (kwd, world) = make_world(&layout, 3, 3, Some("CeilingRoom"));
        assert_eq!(world.rooms.len(), 1);
        assert_eq!(world.tile(1, 1).unwrap().room_id, Some(0));

        let batches = build_ceiling(&MapSceneSnapshot::new(&world, &kwd, 0), &kwd, None, None, None);
        assert_eq!(batches.len(), 2);

        let default = batches
            .iter()
            .find(|batch| batch.ceiling_resource.is_none())
            .expect("default batch");
        assert_eq!(default.tiles.len(), 8);
        assert_eq!(default.material.requested_texture, "Ceiling");

        let room = batches
            .iter()
            .find(|batch| batch.ceiling_resource.as_deref() == Some("CeilingRoom"))
            .expect("room batch");
        assert_eq!(room.terrain_id, ROOM);
        assert_eq!(room.tiles, vec![(1, 1)]);
        assert_eq!(room.material.requested_texture, "CeilingRoom");
        assert_eq!(room.material.texture.as_deref(), Some("CeilingRoom"));

        let total_vertices: usize = batches.iter().map(|b| b.vertices.len()).sum();
        let total_tiles: usize = batches.iter().map(|b| b.tiles.len()).sum();
        assert_eq!(total_tiles, 9);
        assert_eq!(total_vertices, 9 * 9);
    }

    #[test]
    fn visibility_filter_drops_invisible_tiles() {
        let (kwd, world) = make_world(&[LAND; 9], 3, 3, None);
        let batches =
            build_ceiling_with_visibility(&MapSceneSnapshot::new(&world, &kwd, 0), &kwd, None, None, |x, y| !(x == 0 && y == 0));
        assert_eq!(batches.len(), 1);
        assert_eq!(batches[0].tiles.len(), 8);
        assert!(!batches[0].tiles.contains(&(0, 0)));
    }

    #[test]
    fn pillars_are_the_four_corners_of_a_full_square_room() {
        let (kwd, mut world) = make_world(&[LAND; 25], 5, 5, None);
        let mut coordinates = Vec::new();
        for y in 0..5 {
            for x in 0..5 {
                coordinates.push((x, y));
            }
        }
        world.rooms.push(room_instance(1, coordinates));

        let pillars = pillar_tiles(&MapSceneSnapshot::new(&world, &kwd, 0));
        assert_eq!(pillars.len(), 4);
        for corner in [(0, 0), (4, 0), (0, 4), (4, 4)] {
            assert!(pillars.contains(&corner), "нет столба {corner:?}");
        }
    }

    #[test]
    fn rooms_without_pillar_objects_have_no_pillar_tiles() {
        let (kwd, mut world) = make_world(&[LAND; 25], 5, 5, None);
        let mut coordinates = Vec::new();
        for y in 0..5 {
            for x in 0..5 {
                coordinates.push((x, y));
            }
        }
        world.rooms.push(room_instance(ROOM_ID, coordinates));
        assert!(pillar_tiles(&MapSceneSnapshot::new(&world, &kwd, 0)).is_empty());
    }

    #[test]
    fn pillar_tiles_push_the_ceiling_and_get_no_patch() {
        let (kwd, mut world) = make_world(&[LAND; 25], 5, 5, None);
        let mut coordinates = Vec::new();
        for y in 0..5 {
            for x in 0..5 {
                coordinates.push((x, y));
            }
        }
        world.rooms.push(room_instance(1, coordinates));

        let batches = build_ceiling(&MapSceneSnapshot::new(&world, &kwd, 0), &kwd, None, None, None);
        let tiles: Vec<(u16, u16)> = batches.iter().flat_map(|b| b.tiles.clone()).collect();
        assert_eq!(tiles.len(), 21);
        for corner in [(0, 0), (4, 0), (0, 4), (4, 4)] {
            assert!(!tiles.contains(&corner), "патч на столбе {corner:?}");
        }
        // Потолок над столбами приподнят полем, но вершины — те же 9 на
        // каждый оставшийся тайл.
        assert!(batches
            .iter()
            .all(|b| b.vertices.len() == b.tiles.len() * 9));
    }

    #[test]
    fn material_lighting_matches_set_terrain_material_lighting() {
        let terrain = Terrain {
            flags: terrain_flag::AMBIENT_LIGHT
                | terrain_flag::AMBIENT_COLOR_RED
                | terrain_flag::TERRAIN_LIGHT
                | terrain_flag::TERRAIN_COLOR_BLUE,
            ambient_light: Color {
                red: 10,
                green: 20,
                blue: 30,
                alpha: 0,
            },
            terrain_light: Color {
                red: 1,
                green: 2,
                blue: 3,
                alpha: 0,
            },
            ..Terrain::default()
        };
        let material = material_for(&terrain, "Ceiling", None);
        assert_eq!(
            material.ambient,
            Some([(10.0 + 256.0) / 255.0, 20.0 / 255.0, 30.0 / 255.0, 0.0])
        );
        assert_eq!(
            material.specular,
            Some([1.0 / 255.0, 2.0 / 255.0, (3.0 + 256.0) / 255.0, 0.0])
        );
        assert_eq!(material.diffuse, [1.0, 1.0, 1.0, 1.0]);

        let plain = Terrain::default();
        let material = material_for(&plain, "Ceiling", None);
        assert_eq!(material.ambient, None);
        assert_eq!(material.specular, None);
    }

    #[test]
    fn touches_any_includes_tile_edges() {
        // Порт `Ceiling.touchesAny`: тайл (1,1) занимает 0.5..1.5.
        let tiles: HashSet<(u16, u16)> = [(1u16, 1u16)].into_iter().collect();
        assert!(touches_any(&tiles, 1.0, 1.0));
        assert!(touches_any(&tiles, 0.5, 0.5), "угол включён");
        assert!(touches_any(&tiles, 1.5, 1.0), "ребро включено");
        assert!(!touches_any(&tiles, 3.0, 3.0));
        assert!(!touches_any(&HashSet::new(), 1.0, 1.0));
    }

    #[test]
    fn ceiling_vertices_follow_the_deformer() {
        // (8): низкий потолок у стены изгибается вместе со стеной.
        use crate::deform::{DeformPins, Deformer, TileShape};
        let layout = [LAND, LAND, LAND, LAND, ROCK, LAND, LAND, LAND, LAND];
        let (kwd, world) = make_world(&layout, 3, 3, None);
        let shape = |x: i32, y: i32| {
            let solid = layout[y as usize * 3 + x as usize] == ROCK;
            TileShape::new(solid, 0.25, 0.125, [0.0; 3], [0.0; 3])
        };
        let deformer = Deformer::new(3, 3, shape, &DeformPins::new());

        let plain = build_ceiling(&MapSceneSnapshot::new(&world, &kwd, 0), &kwd, None, None, None);
        let bent = build_ceiling(&MapSceneSnapshot::new(&world, &kwd, 0), &kwd, None, None, Some(&deformer));
        assert_eq!(plain.len(), bent.len());
        let changed = plain
            .iter()
            .flat_map(|batch| batch.vertices.iter())
            .zip(bent.iter().flat_map(|batch| batch.vertices.iter()))
            .any(|(a, b)| a.position != b.position || a.normal != b.normal);
        assert!(changed, "потолок не деформирован");
    }

    #[test]
    fn ceiling_brightness_only_from_lights_below() {
        // Нормаль потолка смотрит вниз: источник НИЖЕ освещает, выше — нет
        // (`dkPointLightContribution`, нормальный член `max(facing, 0)`).
        let position = [0.0, 4.0, 0.0];
        let normal = [0.0, -1.0, 0.0];
        let below = source_brightness(position, normal, [0.0, 3.0, 0.0], 1.5, 1.0, false);
        let above = source_brightness(position, normal, [0.0, 5.0, 0.0], 1.5, 1.0, false);
        assert!(below > 0.0, "источник под потолком должен светить");
        assert_eq!(above, 0.0, "источник над потолком не светит");
        // За радиусом + мягким хвостом вклада нет.
        let far = source_brightness(position, normal, [0.0, 0.0, 0.0], 1.5, 1.0, false);
        assert_eq!(far, 0.0);
    }

    #[test]
    fn brightness_sums_and_yields_to_torches() {
        let mut batch = CeilingBatch {
            terrain_id: LAND,
            ceiling_resource: None,
            material: material_for(&Terrain::default(), "Ceiling", None),
            tiles: vec![(0, 0)],
            vertices: vec![CeilingVertex {
                position: [0.0, 4.0, 0.0],
                normal: [0.0, -1.0, 0.0],
                uv: [0.0, 0.0],
                brightness: [0.0; 3],
            }],
            indices: vec![0],
        };
        let light = (([0.0, 3.0, 0.0], 1.5, 1.0, [1.0, 1.0, 1.0]), false, false, false);
        // Один обычный источник: яркость = цвет * k.
        batch.compute_brightness([light]);
        let plain = batch.vertices[0].brightness;
        assert!(plain[0] > 0.0 && plain[0] < 1.0);
        assert_eq!(plain[0], plain[1]);
        assert_eq!(plain[1], plain[2]);
        let (args, smooth, torch, yields) = light;
        batch.compute_local_brightness(|_| [(args, smooth, torch, yields, 0.5)]);
        assert_eq!(batch.vertices[0].brightness, plain.map(|c| c * 0.5));
        batch.compute_local_brightness(|_| [(args, smooth, torch, yields, 0.0)]);
        assert_eq!(batch.vertices[0].brightness, [0.0; 3]);

        // Только факел.
        let torch = (([0.0, 3.0, 0.0], 1.5, 1.0, [1.0, 1.0, 1.0]), false, true, false);
        batch.compute_brightness([torch]);
        let torch_only = batch.vertices[0].brightness;
        assert!(torch_only[0] > 0.0);
        // Только уступающий источник (факела нет — не ослаблен).
        let yielding = (([0.0, 3.0, 0.0], 1.5, 1.0, [1.0, 1.0, 1.0]), false, false, true);
        batch.compute_brightness([yielding]);
        let yield_only = batch.vertices[0].brightness;
        assert!(yield_only[0] > 0.0);

        // Вместе: уступающий гасится силой факела
        // (`Vertex.vert`: `sum += yieldingSum * (1 - clamp(torchStrength))`).
        batch.compute_brightness([torch, yielding]);
        let mixed = batch.vertices[0].brightness;
        assert!(mixed[0] > torch_only[0], "вклад уступающего добавляется");
        assert!(
            mixed[0] < torch_only[0] + yield_only[0],
            "уступающий источник ослаблен факелом"
        );
    }
}
