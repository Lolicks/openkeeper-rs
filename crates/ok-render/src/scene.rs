//! Сцена мира: геометрия тайлов с UV, камера, цикл winit, текстуры.
//!
//! Порт (этап 1) `toniarts.openkeeper.view.map.MapViewController`.
//! Система координат — как в jME: Y-up, плоскость карты X/Z,
//! тайл `(x, y)` стоит в точке `(x, 0, y)` (`WorldUtils.pointToVector3f`).
//! Платформенный рендер — Direct3D 9 (`d3d9`); шов под другие бэкенды.

use std::collections::{hash_map::RandomState, HashMap, HashSet};
use std::hash::BuildHasher;
use std::sync::Arc;
use std::time::Instant;

use winit::application::ApplicationHandler;
use winit::dpi::PhysicalPosition;
use winit::event::{ElementState, MouseButton, WindowEvent};
use winit::event_loop::{ActiveEventLoop, EventLoop};
use winit::keyboard::{KeyCode, PhysicalKey};
use winit::window::{Window, WindowId};

use crate::creature_view::CreatureViews;
use crate::cursor::{self, CursorKind, CursorManager};
use crate::d3d9;
use crate::d3d9::CursorDraw;
use crate::mesh_cache::{MeshCache, MeshData, MeshGroup};
use crate::player_camera::{camera_mode, CameraPreset, CameraSettings, PlayerCamera};
use crate::room_floor;
use crate::room_wall;
use crate::tex_cache::TextureCache;
use crate::tile_picker::{self, TagDrag};
use crate::torch;
use crate::torch_flame;
use crate::water;
use ok_assets::kwd::art::{art_resource_flag, ArtResourceData};
use ok_assets::kwd::catalog::object_flag;
use ok_assets::kwd::catalog2::door_flag;
use ok_assets::kwd::terrain::terrain_flag;
use ok_assets::kwd::things::Thing;
use ok_assets::kwd::KwdFile;
use ok_game::dungeon_heart::DungeonHeartConstruction;
use ok_game::keeper::KEEPER1_ID;
use ok_game::level_simulation::LevelSimulation;
use ok_game::tile_selection::{TileIndex, TileRect};
use ok_game::world::{
    has_room_walls, WallDirection, WorldCreatureId, WorldObject, FLOOR_HEIGHT,
    OBJECT_PRISON_DOORBAR_ID, OBJECT_PRISON_DOOR_ID,
};

/// Скорости из `PlayerCameraState`.
const ZOOM_SPEED: f32 = 20.0;
const MOVE_SPEED: f32 = 10.0;
const ROTATION_SPEED: f32 = 4.0;
/// `PlayerCameraState.ZOOM_MOUSE`.
const ZOOM_MOUSE: f32 = 0.08;
/// `PlayerCameraState.EDGE_SCROLL_MARGIN`.
const EDGE_SCROLL_MARGIN: f64 = 5.0;
/// Знаки edge-scroll как в Java (`PlayerCameraState:359-369`):
/// x < margin -> `move(+d, 0)`, x >= width-margin -> `move(-d, 0)`,
/// y < margin -> `move(0, -d)`, y >= height-margin -> `move(0, +d)`.
///
/// НЕ меняйте без подтверждения на живой игре: пользователь сообщил, что
/// при этих знаках панорама идёт от курсора. `false` только для проверки
/// обратной гипотезы (знаки инвертируются).
const JAVA_SIGNS: bool = true;
const CAMERA_MODE_BLEND_TIME: f32 = 0.5;
const LOCAL_PLAYER: u8 = KEEPER1_ID as u8;
/// `MapViewController.TAG_OVERLAY`.
pub(crate) const TAG_BLUE: u32 = 0xff3f40ff;

/// Диагональ: Java вызывает `camera.move(dx, 0)` и `camera.move(0, dz)`
/// отдельно, потому что `move` применяет только одну ось.
fn move_camera_axes(camera: &mut PlayerCamera, dx: f32, dz: f32) {
    if dx != 0.0 {
        camera.r#move(dx, 0.0);
    }
    if dz != 0.0 {
        camera.r#move(0.0, dz);
    }
}

/// Дельта edge-scroll для позиции курсора. Знаки соответствуют Java при
/// `java_signs == true`; выход за окно движения не даёт.
fn edge_scroll_delta(
    cursor_x: f64,
    cursor_y: f64,
    width: f64,
    height: f64,
    distance: f32,
    java_signs: bool,
) -> (f32, f32) {
    if width <= 0.0 || height <= 0.0 {
        return (0.0, 0.0);
    }
    // Java: координаты за пределами окна игнорируются целиком.
    if cursor_x < 0.0 || cursor_x >= width || cursor_y < 0.0 || cursor_y >= height {
        return (0.0, 0.0);
    }
    let mut dx = 0.0;
    let mut dz = 0.0;
    if cursor_x < EDGE_SCROLL_MARGIN {
        dx = distance;
    } else if cursor_x >= width - EDGE_SCROLL_MARGIN {
        dx = -distance;
    }
    if cursor_y < EDGE_SCROLL_MARGIN {
        dz = -distance;
    } else if cursor_y >= height - EDGE_SCROLL_MARGIN {
        dz = distance;
    }
    if !java_signs {
        dx = -dx;
        dz = -dz;
    }
    (dx, dz)
}

/// D1: `world.drop` забирает предмет из руки. Если мир вернул `false`,
/// предмет не принят и должен вернуться в руку (Java его не теряет).
fn hand_after_drop<T>(object: T, dropped: bool) -> Option<T> {
    if dropped {
        None
    } else {
        Some(object)
    }
}

/// Приложение мира.
struct App {
    kwd: Arc<KwdFile>,
    dk2_root: std::path::PathBuf,
    textures: Option<TextureCache>,
    meshes: Option<MeshCache>,
    renderer: Option<d3d9::Renderer>,
    window: Option<Window>,
    scene: Option<Scene>,
    /// Кеш статической геометрии (террейн, комнаты, вода, статичные объекты).
    static_scene: Option<Scene>,
    /// Фаза `DungeonHeartConstruction`, для которой построен кеш.
    static_phase: (bool, bool),
    /// Порт `PlayerCamera` с пресетом GAME из уровня.
    camera: PlayerCamera,
    /// Порт настроек `PlayerCameraState` (`Settings.java`): чувствительность,
    /// инверсия, скорость прокрутки. Пока нет UI настроек — дефолты Java.
    camera_settings: CameraSettings,
    pressed: HashSet<PhysicalKey>,
    cursor: Option<PhysicalPosition<f64>>,
    /// Рука-курсор из `Data/Sprite.WAD` (ленивая загрузка PNG).
    cursors: CursorManager,
    tag_drag: TagDrag,
    /// Активное выделение тегов (ЛКМ начата на taggable-тайле). Порт
    /// `selectionHandler.isActive()` для выбора `HOLD_PICKAXE_TAGGING`
    /// (`PlayerInteractionState:662-663`).
    tagging: bool,
    /// Предмет, удерживаемый рукой хранителя до сброса ПКМ.
    hand_object: Option<WorldObject>,
    hand_creature: Option<WorldCreatureId>,
    /// Средняя кнопка мыши: вращение/наклон камеры (`PlayerCameraState`).
    middle_drag: bool,
    /// Одноразовая реакция руки (Slap/Drop*): тип и время старта.
    reaction: Option<(CursorKind, Instant)>,
    start: Instant,
    shot: Option<(String, f32)>,
    shot_taken: bool,
    /// Отладка: смотреть в заданный тайл вместо стартовой камеры уровня.
    look: Option<[f32; 2]>,
    /// Отладка: абсолютная высота камеры (приближение).
    zoom: Option<f32>,
    last_frame: Instant,
    world: Option<ok_game::World>,
    simulation: Option<LevelSimulation>,
    creature_views: CreatureViews,
    /// Время анимаций (секунды от запуска) для Anim-мешей.
    anim_time: f32,
    /// Порт `DungeonHeartConstruction` — видимость плага, шагов и арок.
    heart_construction: DungeonHeartConstruction,
}

/// Вершина: XYZ + цвет + UV (D3DFVF_XYZ | D3DFVF_DIFFUSE | D3DFVF_TEX1).
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct Vertex {
    pub x: f32,
    pub y: f32,
    pub z: f32,
    /// 0xAARRGGBB.
    pub color: u32,
    pub u: f32,
    pub v: f32,
}

/// 0xAARRGGBB.
pub fn argb(r: u8, g: u8, b: u8, a: u8) -> u32 {
    ((a as u32) << 24) | ((r as u32) << 16) | ((g as u32) << 8) | b as u32
}

/// Геометрия сцены: вершины тайлов с UV, батчи по текстуре.
#[derive(Clone)]
pub struct Scene {
    pub vertices: Vec<Vertex>,
    pub batches: Vec<SceneBatch>,
    /// Есть Anim-объекты: сцену нужно перестраивать каждый кадр.
    pub has_animations: bool,
}

/// Какая часть сцены строится: статика кешируется, динамика — каждый кадр.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum ScenePart {
    /// Всё сразу (отладка/скриншоты без кеша).
    Full,
    /// Террейн, комнаты, вода, статичные объекты, модели факелов.
    Static,
    /// Существа, подвижные предметы, анимированные объекты и пламя факелов.
    Dynamic,
}

/// Батч геометрии: текстура, диапазон вершин и режим прозрачности.
///
/// `alpha_blend` — порт `RenderQueue.Bucket.Transparent`: такой батч
/// рисуется после непрозрачных, с alpha blending и без записи в Z-буфер.
#[derive(Clone)]
pub struct SceneBatch {
    pub texture: Option<String>,
    pub start: usize,
    pub count: usize,
    pub alpha_blend: bool,
    /// Порт `RenderState.BlendMode.AlphaAdditive` (иначе Alpha).
    pub alpha_additive: bool,
    /// Порт `KmfModelLoader`: `D3DCULL_NONE` только для `DOUBLE_SIDED`,
    /// иначе обычное отсечение задних граней.
    pub double_sided: bool,
    /// Центр батча в мире — для сортировки Transparent far-to-near.
    pub(crate) center: [f32; 3],
    pub(crate) tagged: bool,
}

/// Порядок отрисовки батчей для jME-очередей: непрозрачные — как в сцене,
/// затем `RenderQueue.Bucket.Transparent` far-to-near (R18).
pub(crate) fn batch_draw_order(batches: &[SceneBatch], eye: [f32; 3]) -> Vec<usize> {
    let dist_sq = |p: [f32; 3]| {
        let d = [p[0] - eye[0], p[1] - eye[1], p[2] - eye[2]];
        d[0] * d[0] + d[1] * d[1] + d[2] * d[2]
    };
    let mut order: Vec<usize> = (0..batches.len())
        .filter(|&i| batches[i].count > 0)
        .collect();
    // Стабильная сортировка: непрозрачные сохраняют исходный порядок,
    // прозрачные упорядочиваются по убыванию расстояния до камеры.
    order.sort_by(|&a, &b| {
        let ta = batches[a].alpha_blend;
        let tb = batches[b].alpha_blend;
        match ta.cmp(&tb) {
            std::cmp::Ordering::Equal if ta => dist_sq(batches[b].center)
                .total_cmp(&dist_sq(batches[a].center)),
            other => other,
        }
    });
    order
}

/// Группа вершин до упаковки в батчи.
struct SceneGroup {
    texture: Option<String>,
    alpha_blend: bool,
    alpha_additive: bool,
    double_sided: bool,
    tagged: bool,
    vertices: Vec<Vertex>,
}

type BatchKey = (String, bool, bool, bool, bool);

fn tag_color(color: u32) -> u32 {
    let add = |shift: u32| (((color >> shift) & 255) + ((TAG_BLUE >> shift) & 255)).min(255) << shift;
    (color & 0xff000000) | add(16) | add(8) | add(0)
}

/// Цвета игроков (приближение; точная палитра DK2 — отдельным этапом).
fn player_color(player_id: u8) -> [u8; 3] {
    match player_id {
        0 => [255, 255, 255],  // Hero/Good
        1 => [40, 90, 230],    // Keeper 1 — синий
        2 => [230, 50, 40],    // Keeper 2 — красный
        3 => [50, 220, 60],    // Keeper 3 — зелёный
        4 => [240, 230, 50],   // Keeper 4 — жёлтый
        _ => [150, 150, 150],  // Нейтральный
    }
}

/// Порт `LightConstants.ROOM_LIGHTING_ENABLED`.
const ROOM_LIGHTING_ENABLED: bool = true;
/// Порт `LightConstants.TERRAIN_AMBIENT_ENABLED`.
const TERRAIN_AMBIENT_ENABLED: bool = true;
/// Порт `LightConstants.ROOM_AMBIENT_SCALE` (gamma correction в Java
/// включена по умолчанию).
const ROOM_AMBIENT_SCALE: f32 = 0.2;
/// Порт `LightConstants.TERRAIN_OVER_BRIGHT_BONUS`.
const TERRAIN_OVER_BRIGHT_BONUS: u32 = 255;

/// Порт `MapViewController.getVertexAmbient` (MapViewController.java:1803-1826).
///
/// Ambient берётся только из `ambient_light` и только при флаге
/// `AMBIENT_LIGHT`; иначе — чёрный. Оттенка владельца здесь нет: в Java
/// закрашенные тайлы освещаются факелами, а не owner-tint'ом.
///
/// `lit_solid_terrain` — параметр конструктора `MapViewController`; в игре
/// на карте он `false` (`PlayerMapViewState`), у model viewer — настраиваемый.
fn terrain_ambient(
    terrain: &ok_assets::kwd::terrain::Terrain,
    lit_solid_terrain: bool,
) -> [u8; 3] {
    if !ROOM_LIGHTING_ENABLED && terrain.has_flag(terrain_flag::ROOM) {
        return [0, 0, 0];
    }
    if !TERRAIN_AMBIENT_ENABLED
        || (!lit_solid_terrain && terrain.has_flag(terrain_flag::SOLID))
    {
        return [0, 0, 0];
    }
    if !terrain.has_flag(terrain_flag::AMBIENT_LIGHT) {
        return [0, 0, 0];
    }

    let c = terrain.ambient_light;
    let channel = |value: u8, flag: u32| -> u32 {
        if terrain.has_flag(flag) {
            value as u32 + TERRAIN_OVER_BRIGHT_BONUS
        } else {
            value as u32
        }
    };
    let scale = if terrain.has_flag(terrain_flag::ROOM) {
        ROOM_AMBIENT_SCALE
    } else {
        1.0
    };
    // Java: `r * scale / 255f`; финальное значение клампится цветом вершины.
    let scale_channel = |v: u32| -> u8 { (v as f32 * scale).clamp(0.0, 255.0) as u8 };
    [
        scale_channel(channel(c.red, terrain_flag::AMBIENT_COLOR_RED)),
        scale_channel(channel(c.green, terrain_flag::AMBIENT_COLOR_GREEN)),
        scale_channel(channel(c.blue, terrain_flag::AMBIENT_COLOR_BLUE)),
    ]
}

/// Пресет камеры GAME. Как в `PlayerCameraState.getCameraPresets`:
/// более поздняя запись того же режима заменяет раннюю.
fn game_camera_preset(kwd: &KwdFile) -> Option<CameraPreset> {
    kwd.things.as_ref()?.iter().rev().find_map(|thing| match thing {
        Thing::Camera(cam) if cam.id == camera_mode::GAME => Some(CameraPreset::from_thing(cam)),
        _ => None,
    })
}

/// Стартовая камера локального игрока.
///
/// В Java `PlayerCameraState` создаётся для игрока; в одиночной игре
/// камера GAME принадлежит Keeper 1 (id 3). Пока нет выбора игрока,
/// берём id 3, иначе первого «не ИИ».
fn starting_camera_tile(kwd: &KwdFile, world: &ok_game::World) -> [f32; 2] {
    let players = kwd.players.as_ref();
    let player = players
        .and_then(|p| p.get(&LOCAL_PLAYER))
        .or_else(|| players.and_then(|p| p.values().find(|p| !p.ai)))
        .or_else(|| players.and_then(|p| p.values().next()));
    match player {
        Some(p) => [
            p.starting_camera_x as f32,
            p.starting_camera_y as f32,
        ],
        None => [world.width as f32 / 2.0, world.height as f32 / 2.0],
    }
}

/// Вариант текстуры тайла: порт `MapViewController.setRandomTexture` и
/// `applyDecayTexture`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum TextureVariant {
    /// Обычная первая текстура материала.
    #[default]
    Default,
    /// `RANDOM_TEXTURE`: `floorMod(tile.randomTextureIndex, textures.size())`.
    Random {
        index: i32,
    },
    /// `DECAY`: `round((textures.size() - 1) * (1 - healthPercent / 100))`.
    Decay {
        health_percent: i32,
    },
}

/// Порт `getHealthPercent`: `Math.round(health / maxHealth * 100)`.
fn tile_health_percent(health: i32, max_health: i32) -> i32 {
    if max_health <= 0 {
        return 100;
    }
    (health as f32 / max_health as f32 * 100.0).round() as i32
}

/// Индекс альтернативной текстуры (в списке `alternative_textures`).
///
/// `None` — оставить текстуру материала по умолчанию. Как в Java, список
/// альтернатив существует только при `size > 1`; у `RANDOM_TEXTURE` индекс 0
/// означает «по умолчанию» (`if (tex != 0)`).
fn variant_texture_index(variant: TextureVariant, count: usize) -> Option<usize> {
    if count < 2 {
        return None;
    }
    match variant {
        TextureVariant::Default => None,
        TextureVariant::Random { index } => {
            // Java Math.floorMod (отрицательный индекс тоже валиден).
            let index = index.rem_euclid(count as i32) as usize;
            (index != 0).then_some(index)
        }
        TextureVariant::Decay { health_percent } => {
            let slot = ((count - 1) as f32
                * (1.0 - health_percent as f32 / 100.0))
                .round();
            Some((slot as usize).min(count - 1))
        }
    }
}

/// Выбранная текстура группы с учётом варианта, без проверки кеша.
fn chosen_texture_name(group: &MeshGroup, variant: TextureVariant) -> Option<String> {
    variant_texture_index(variant, group.alternative_textures.len())
        .and_then(|index| group.alternative_textures.get(index).cloned())
        .or_else(|| group.texture.clone())
}

/// Текстура группы меша с учётом варианта тайла.
///
/// Выбранная альтернатива должна быть в кеше EngineTextures; иначе остаётся
/// текстура материала (Java при ошибке загрузки материала оставляет старую).
fn group_texture(
    group: &MeshGroup,
    variant: TextureVariant,
    textures: Option<&TextureCache>,
) -> Option<String> {
    let cached = |name: &str| textures.map(|cache| cache.has(name)).unwrap_or(false);
    if let Some(name) = chosen_texture_name(group, variant) {
        if cached(&name) {
            return Some(name);
        }
    }
    group
        .texture
        .as_ref()
        .filter(|name| cached(name))
        .cloned()
}

/// Добавить меш в батчи сцены: поворот вокруг Y, затем перенос.
///
/// Порт `Spatial.rotate(0, angle, 0)` + `AssetUtils.translateToTile`
/// (или `moveSpatial` + `translateToTile(root, start)`).
fn append_mesh(
    groups: &mut Vec<SceneGroup>,
    index_by_key: &mut HashMap<BatchKey, usize>,
    mesh: &MeshData,
    rotation: f32,
    translation: [f32; 3],
    fallback_color: u32,
    textures: Option<&TextureCache>,
    tagged: bool,
    variant: TextureVariant,
) {
    let (sin_a, cos_a) = rotation.sin_cos();
    for group in &mesh.groups {
        // Текстура группы должна быть в кеше EngineTextures.
        let tex_name = group_texture(group, variant, textures);
        // Текстурные тайлы: белый diffuse (MODULATE затемнил бы текстуру);
        // оттенок владельца добавляется на этапе света.
        let color = if tex_name.is_some() {
            argb(255, 255, 255, 255)
        } else if tagged {
            tag_color(fallback_color)
        } else {
            fallback_color
        };
        let tagged = tagged && tex_name.is_some();
        let key = (
            tex_name.clone().unwrap_or_default(),
            group.alpha_blend,
            group.alpha_additive,
            group.double_sided,
            tagged,
        );
        let group_idx = *index_by_key.entry(key).or_insert_with(|| {
            groups.push(SceneGroup {
                texture: tex_name,
                alpha_blend: group.alpha_blend,
                alpha_additive: group.alpha_additive,
                double_sided: group.double_sided,
                tagged,
                vertices: Vec::new(),
            });
            groups.len() - 1
        });
        let verts = &mut groups[group_idx].vertices;

        // Порт jME `wall.rotate(0, angle, 0)` + translate:
        // поворот вокруг Y, затем перенос.
        for idx in &group.indices {
            let i = *idx as usize;
            let Some(p) = group.positions.get(i) else { continue };
            let uv = group.uvs.get(i).copied().unwrap_or([0.0, 0.0]);
            let rx = p[0] * cos_a + p[2] * sin_a;
            let rz = -p[0] * sin_a + p[2] * cos_a;
            verts.push(Vertex {
                x: rx + translation[0],
                y: p[1] + translation[1],
                z: rz + translation[2],
                color,
                u: uv[0],
                v: uv[1],
            });
        }
    }
}

/// Построение сцены: меши terrain с UV, батчи по текстуре
/// (`complete_resource`/`top_resource`/`side_resource`, как `handleTop`/`handleSide`).
fn build_scene(
    world: &ok_game::World,
    kwd: &KwdFile,
    textures: Option<&TextureCache>,
    mut meshes: Option<&mut MeshCache>,
    anim_time: f32,
    heart_construction: &DungeonHeartConstruction,
    camera_eye: [f32; 3],
    part: ScenePart,
    creature_views: &CreatureViews,
) -> Scene {
    let build_static = part != ScenePart::Dynamic;
    let build_dynamic = part != ScenePart::Static;
    // Преразрешение мешей по ресурсам terrain (один раз на terrain id):
    // (верх/пол, боковая стена).
    let mut resolved: HashMap<u8, (Option<MeshData>, Option<MeshData>)> = HashMap::new();
    if build_static {
    if let Some(meshes) = meshes.as_deref_mut() {
        for tile in &world.tiles {
            let tid = tile.terrain_id;
            if resolved.contains_key(&tid) {
                continue;
            }
            let Some(terrain) = kwd.terrain_tiles.as_ref().and_then(|t| t.get(&tid)) else {
                continue;
            };
            // Вода и quad-тайлы строятся конструкторами (см. ниже), но у
            // твёрдых quad-тайлов (укреплённая стена) всё равно нужна боковая
            // модель для handleSide, иначе стены остаются плоскими.
            if terrain.has_flag(terrain_flag::CONSTRUCTION_TYPE_WATER)
                || terrain.has_flag(terrain_flag::CONSTRUCTION_TYPE_QUAD)
            {
                let side = if terrain.has_flag(terrain_flag::SOLID) {
                    terrain
                        .side_resource
                        .as_ref()
                        .and_then(|res| meshes.get(&res.name))
                        .map(|m| m.clone())
                } else {
                    None
                };
                resolved.insert(tid, (None, side));
                continue;
            }
            // Порт handleTop/handleSide: SOLID -> top + side, иначе -> complete.
            if terrain.has_flag(terrain_flag::SOLID) {
                let top = terrain
                    .top_resource
                    .as_ref()
                    .and_then(|res| meshes.get(&res.name))
                    .map(|m| m.clone());
                let side = terrain
                    .side_resource
                    .as_ref()
                    .and_then(|res| meshes.get(&res.name))
                    .map(|m| m.clone());
                resolved.insert(tid, (top, side));
            } else {
                let floor = terrain
                    .complete_resource
                    .as_ref()
                    .and_then(|res| meshes.get(&res.name))
                    .map(|m| m.clone());
                resolved.insert(tid, (floor, None));
            }
        }
    }
    }

    let mut groups: Vec<SceneGroup> = Vec::new();
    let mut index_by_key: HashMap<BatchKey, usize> = Default::default();

    // Тайл комнаты → индекс инстанса (порт `roomCoordinates` в MapViewController).
    let mut room_by_coord: HashMap<(u16, u16), usize> = HashMap::new();
    if build_static {
        for (index, room) in world.rooms.iter().enumerate() {
            for &coordinate in &room.coordinates {
                room_by_coord.insert(coordinate, index);
            }
        }
    }
    let mut missing_wall_models: HashSet<String> = HashSet::new();
    let mut missing_special_models: HashSet<String> = HashSet::new();

    if build_static {
    for tile in &world.tiles {
        let Some(terrain) = kwd
            .terrain_tiles
            .as_ref()
            .and_then(|t| t.get(&tile.terrain_id))
        else {
            continue;
        };

        // Порт `AssetUtils.translateToTile`: точка тайла (x, 0, y), без центрирования.
        let tx = tile.x as f32;
        let tz = tile.y as f32;

        let is_solid = terrain.has_flag(terrain_flag::SOLID);
        let is_room = terrain.has_flag(terrain_flag::ROOM);
        let tagged = tile.is_selected(LOCAL_PLAYER);
        // Порт `setRandomTexture` + `applyDecayTexture`: DECAY применяется
        // после random-текстуры и поэтому важнее, если флаги совпали.
        let texture_variant = if terrain.has_flag(terrain_flag::DECAY) {
            TextureVariant::Decay {
                health_percent: tile_health_percent(tile.health, tile.max_health),
            }
        } else if terrain.has_flag(terrain_flag::RANDOM_TEXTURE) {
            TextureVariant::Random {
                index: tile.random_texture_index,
            }
        } else {
            TextureVariant::Default
        };

        // Порт `handleTile`: обычная комната возвращает управление после
        // RoomConstructor, terrain-меш и фолбэк для неё не рисуются.
        // (Комнаты-мосты, у которых есть bridge terrain, — отдельный этап.)
        if is_room {
            continue;
        }

        // Ambient — только `ambient_light` при флаге `AMBIENT_LIGHT`
        // (`getVertexAmbient`); owner-tint в Java нет.
        let base = terrain_ambient(terrain, false);
        let color = argb(base[0], base[1], base[2], 255);

        // Порт `handleTop` -> `WaterConstructor` / `SingleQuadConstructor`:
        // эти terrain строятся кусками, а не прямым complete_resource.
        let mut has_top = false;
        if terrain.has_flag(terrain_flag::CONSTRUCTION_TYPE_WATER) {
            for piece in water::build_bed(world, kwd, tile, terrain) {
                let Some(mesh) = meshes.as_deref_mut().and_then(|m| m.get(&piece.model)) else {
                    if missing_special_models.insert(piece.model.clone()) {
                        log::warn!("вода/лава: нет меша {}", piece.model);
                    }
                    continue;
                };
                append_mesh(
                    &mut groups,
                    &mut index_by_key,
                    mesh,
                    piece.rotation,
                    [
                        tx + piece.translation[0],
                        piece.translation[1],
                        tz + piece.translation[2],
                    ],
                    color,
                    textures,
                    tagged,
                    texture_variant,
                );
            }
            continue;
        }
        if terrain.has_flag(terrain_flag::CONSTRUCTION_TYPE_QUAD) {
            for piece in water::build_quad(world, kwd, tile, terrain) {
                let Some(mesh) = meshes.as_deref_mut().and_then(|m| m.get(&piece.model)) else {
                    if missing_special_models.insert(piece.model.clone()) {
                        log::warn!("quad: нет меша {}", piece.model);
                    }
                    continue;
                };
                has_top = true;
                append_mesh(
                    &mut groups,
                    &mut index_by_key,
                    mesh,
                    piece.rotation,
                    [
                        tx + piece.translation[0],
                        piece.translation[1],
                        tz + piece.translation[2],
                    ],
                    color,
                    textures,
                    tagged,
                    texture_variant,
                );
            }
            // НЕ продолжаем: у твёрдых quad-тайлов (укреплённая стена)
            // дальше строятся боковые грани, как в handleSide.
        }

        // Без clone: меши берутся из кэша по ссылке (клон MeshData на каждый
        // тайл стоил десятки миллисекунд).
        let (floor_mesh, side_mesh) = match resolved.get(&terrain.terrain_id) {
            Some((floor, side)) => (floor.as_ref(), side.as_ref()),
            None => (None, None),
        };

        // Порт handleTop: SOLID -> top_resource, иначе -> complete_resource.
        let mut mesh_passes: Vec<(&MeshData, f32)> = Vec::new();
        if let Some(m) = floor_mesh {
            mesh_passes.push((m, 0.0));
        }

        // Порт handleSide: стороны SOLID-тайла к не-SOLID соседям.
        if is_solid {
            // Порт `WallDirection.values()`: EAST, NORTH, WEST, SOUTH
            // (порядок объявления enum в Java) и их углы поворота.
            const DIRS: [(i32, i32, f32); 4] = [
                (1, 0, -std::f32::consts::FRAC_PI_2),  // EAST
                (0, -1, 0.0),                         // NORTH
                (-1, 0, std::f32::consts::FRAC_PI_2), // WEST
                (0, 1, std::f32::consts::PI),         // SOUTH
            ];
            const DIRECTIONS: [WallDirection; 4] = [
                WallDirection::East,
                WallDirection::North,
                WallDirection::West,
                WallDirection::South,
            ];

            for (dir_index, (dx, dz, angle)) in DIRS.iter().enumerate() {
                let direction = DIRECTIONS[dir_index];
                let nx = tile.x as i32 + dx;
                let nz = tile.y as i32 + dz;
                let in_bounds = nx >= 0
                    && nz >= 0
                    && (nx as u16) < world.width
                    && (nz as u16) < world.height;

                let neighbor_solid = if in_bounds {
                    world
                        .tile(nx as u16, nz as u16)
                        .and_then(|t| {
                            kwd.terrain_tiles
                                .as_ref()
                                .and_then(|tt| tt.get(&t.terrain_id))
                        })
                        .map(|t| t.has_flag(terrain_flag::SOLID))
                        .unwrap_or(false)
                } else {
                    // За границей карты стена ставится (как null-сосед в Java).
                    false
                };
                if neighbor_solid {
                    continue;
                }

                // Порт `getWallSpatial`: у скалы с ALLOW_ROOM_WALLS соседняя
                // комната со стенами строит свою стену вместо скальной.
                let mut room_wall_requested = false;
                if in_bounds && terrain.has_flag(terrain_flag::ALLOW_ROOM_WALLS) {
                    if let Some(&room_index) = room_by_coord.get(&(nx as u16, nz as u16)) {
                        let room_instance = &world.rooms[room_index];
                        let room_def = kwd
                            .rooms_by_terrain_id
                            .as_ref()
                            .and_then(|rooms| rooms.get(&room_instance.terrain_id));
                        if let Some(room_def) = room_def {
                            if has_room_walls(room_def) {
                                // `getWallSpatial` может вернуть null — тогда
                                // скальная стена не рисуется вовсе.
                                room_wall_requested = true;
                                for piece in room_wall::build_wall(
                                    room_instance,
                                    room_def,
                                    (nx as u16, nz as u16),
                                    direction,
                                ) {
                                    let Some(mesh) =
                                        meshes.as_deref_mut().and_then(|m| m.get(&piece.model))
                                    else {
                                        if missing_wall_models.insert(piece.model.clone()) {
                                            log::warn!("стена комнаты: нет меша {}", piece.model);
                                        }
                                        continue;
                                    };
                                    append_mesh(
                                        &mut groups,
                                        &mut index_by_key,
                                        mesh,
                                        piece.rotation,
                                        [
                                            tx + piece.translation[0],
                                            piece.translation[1],
                                            tz + piece.translation[2],
                                        ],
                                        color,
                                        textures,
                                        tagged,
                                        TextureVariant::Default,
                                    );
                                }
                            }
                        }
                    }
                }
                if room_wall_requested {
                    continue;
                }

                if let Some(side) = side_mesh {
                    mesh_passes.push((side, *angle));
                }
            }
        }

        for (mesh, rotation) in &mesh_passes {
            append_mesh(
                &mut groups,
                &mut index_by_key,
                mesh,
                *rotation,
                [tx, 0.0, tz],
                color,
                textures,
                tagged,
                texture_variant,
            );
        }

        // Фолбэк для тайлов без мешей. В Java такого нет (просто пусто), но
        // без него карта выглядит дырами. Пол в KMF лежит на y=1, верх скалы —
        // на y=2, поэтому квады ставим на те же высоты.
        if mesh_passes.is_empty() && !has_top {
            let y = if is_solid { 2.0 } else { 1.0 };
            let color = if tagged { tag_color(color) } else { color };
            let key = (String::default(), false, false, false, false);
            let group_idx = *index_by_key.entry(key).or_insert_with(|| {
                groups.push(SceneGroup {
                    texture: None,
                    alpha_blend: false,
                    alpha_additive: false,
                    double_sided: false,
                    tagged: false,
                    vertices: Vec::new(),
                });
                groups.len() - 1
            });
            let verts = &mut groups[group_idx].vertices;

            let (x0, x1) = (tx - 0.5, tx + 0.5);
            let (z0, z1) = (tz - 0.5, tz + 0.5);
            verts.extend([
                Vertex { x: x0, y, z: z0, color, u: 0.0, v: 0.0 },
                Vertex { x: x1, y, z: z1, color, u: 1.0, v: 1.0 },
                Vertex { x: x1, y, z: z0, color, u: 1.0, v: 0.0 },
                Vertex { x: x0, y, z: z0, color, u: 0.0, v: 0.0 },
                Vertex { x: x0, y, z: z1, color, u: 0.0, v: 1.0 },
                Vertex { x: x1, y, z: z1, color, u: 1.0, v: 1.0 },
            ]);
        }
    }
    }

    // Полы комнат: порт `MapViewController.handleRoom` ->
    // `RoomFactory.constructRoom` -> `RoomConstructor.constructFloor`.
    // Пол строится один раз на инстанс комнаты, а не на тайл.
    let mut missing_floor_models: HashSet<String> = HashSet::new();
    if build_static {
    if let Some(meshes) = meshes.as_deref_mut() {
        if let Some(rooms) = &kwd.rooms_by_terrain_id {
            for room in &world.rooms {
                let Some(room_def) = rooms.get(&room.terrain_id) else {
                    continue;
                };
                let owner = player_color(room.owner_id);
                let fallback = argb(owner[0], owner[1], owner[2], 255);
                for piece in room_floor::build_floor(room, room_def) {
                    let Some(mesh) = meshes.get(&piece.model) else {
                        if missing_floor_models.insert(piece.model.clone()) {
                            log::warn!("пол комнаты: нет меша {}", piece.model);
                        }
                        continue;
                    };
                    append_mesh(
                        &mut groups,
                        &mut index_by_key,
                        mesh,
                        piece.rotation,
                        piece.translation,
                        fallback,
                        textures,
                        false,
                        TextureVariant::Default,
                    );
                }
            }
        }
    }
    }

    // Объекты карты: порт `PlayerEntityViewState.ObjectModelContainer` +
    // `ObjectViewControl` (модель — ресурс из текущего ObjectViewState).
    let mut has_animations = false;

    // Поверхности воды/лавы: порт `refreshWaterAndLavaSurfaces` ->
    // `Water.createMesh`. Вода прозрачная, лава — непрозрачная.
    //
    // R7: поверхность динамическая. В Java кадры воды выбирает шейдер
    // (`LightingSprite.vert`), а лаву покачивает `LavaWaveControl`; здесь
    // кадр текстуры и высоты вершин пересчитываются при каждой сборке
    // сцены. Поэтому поверхность живёт в Dynamic-части, а не в кеше статики.
    if build_dynamic {
        if let Some(terrains) = &kwd.terrain_tiles {
            for terrain in terrains.values() {
                if !terrain.has_flag(terrain_flag::CONSTRUCTION_TYPE_WATER) {
                    continue;
                }
                let is_water = terrain.has_flag(terrain_flag::WATER);
                let is_lava = terrain.has_flag(terrain_flag::LAVA);
                let top = terrain.top_resource.as_ref();
                let mut tex_name = top
                    .map(|res| res.name.clone())
                    .filter(|name| textures.map(|c| c.has(name)).unwrap_or(false));
                // Порт `AssetUtils.getTextureFrames`: кадры называются
                // `<name>0`, `<name>1`, …; `NumberOfTiles` — их число,
                // `Speed` — fps из данных (для ALPHA Java подставляет 30).
                if let Some(res) = top {
                    if res.flags & art_resource_flag::ANIMATING_TEXTURE != 0 {
                        let base = res.name.clone();
                        let frames = textures
                            .map(|cache| {
                                water::texture_frame_count(|suffix| {
                                    cache.has(&format!("{base}{suffix}"))
                                })
                            })
                            .unwrap_or(0);
                        if frames > 0 {
                            let speed = water::texture_animation_speed(res);
                            let frame = water::texture_frame_index(frames, speed, anim_time);
                            tex_name = Some(format!("{base}{frame}"));
                            has_animations = true;
                        } else if let Some(base) = &tex_name {
                            // Нет кадров — как раньше, первый доступный кадр.
                            let frame0 = format!("{base}0");
                            if textures.map(|c| c.has(&frame0)).unwrap_or(false) {
                                tex_name = Some(frame0);
                            }
                        }
                    }
                }
                // Java `createAnimatingTexture`: для ALPHA-ресурса без альфы
                // в исходной текстуре накладывается 75% непрозрачности (вода).
                let mut alpha = 255u8;
                if is_water {
                    let alpha_resource = top
                        .map(|res| {
                            res.r#type == Some(ok_assets::kwd::art::ArtResourceType::Alpha)
                        })
                        .unwrap_or(false);
                    let source_opaque = tex_name
                        .as_ref()
                        .and_then(|name| textures.and_then(|c| c.get(name)))
                        .map(|(_, _, pixels)| pixels.iter().all(|p| p >> 24 == 255))
                        .unwrap_or(false);
                    if alpha_resource && source_opaque {
                        alpha = (255.0 * 0.75) as u8;
                    }
                }
                // Порт `setTerrainMaterialLighting`: у лавы
                // `Common/MatDefs/Light/Lighting` с DiffuseMap и Ambient из
                // данных террейна. Динамического света в порте ещё нет (R1),
                // поэтому текстура не модулируется цветом ambient.
                let fallback = if is_water {
                    argb(40, 90, 190, alpha)
                } else {
                    let c = terrain_ambient(terrain, false);
                    argb(c[0], c[1], c[2], 255)
                };
                let color = if tex_name.is_some() {
                    argb(255, 255, 255, alpha)
                } else {
                    fallback
                };
                // LavaWaveControl: волны по времени анимации.
                let wave_time = is_lava.then_some(anim_time);
                if is_lava {
                    has_animations = true;
                }
                let surface =
                    water::build_surface_animated(world, kwd, terrain.terrain_id, wave_time);
                if surface.is_empty() {
                    continue;
                }
                let key = (
                    tex_name.clone().unwrap_or_default(),
                    is_water,
                    false,
                    false,
                    false,
                );
                let group_idx = *index_by_key.entry(key).or_insert_with(|| {
                    groups.push(SceneGroup {
                        texture: tex_name,
                        alpha_blend: is_water,
                        alpha_additive: false,
                        double_sided: false,
                        tagged: false,
                        vertices: Vec::new(),
                    });
                    groups.len() - 1
                });
                let verts = &mut groups[group_idx].vertices;
                for v in surface {
                    verts.push(Vertex {
                        x: v.position[0],
                        y: v.position[1],
                        z: v.position[2],
                        color,
                        u: v.uv[0],
                        v: v.uv[1],
                    });
                }
            }
        }
    }

    let mut missing_object_models: HashSet<String> = HashSet::new();
    if let Some(meshes) = meshes.as_deref_mut() {
        if let Some(objects) = &kwd.objects {
            for (_, object) in world.objects() {
                // Порт `DungeonHeartConstruction`: плаг убирается через 6 с,
                // шаги и арки скрыты до конца строительства (11 с).
                if !heart_construction.object_visible(object.object_id) {
                    if !heart_construction.done() {
                        has_animations = true;
                    }
                    continue;
                }
                let Some(resource) = objects
                    .get(&object.object_id)
                    .and_then(|definition| {
                        object
                            .additional_mesh
                            .and_then(|index| definition.additional_resources.get(usize::from(index)))
                            .or(definition.mesh_resource.as_ref())
                    })
                else {
                    continue;
                };
                if resource.name.is_empty() {
                    continue;
                }
                // Статика кешируется, анимированные меши (сердце)
                // перестраиваются каждый кадр.
                //
                // Порт `ObjectViewControl.setSpatial`: для 109/116 (дверь и
                // засов тюрьмы, `PrisonController.constructObjects`) анимация
                // не запускается вовсе, поэтому остаётся bind-поза KMF —
                // кадр 0. Для остальных AnimatingMesh порт
                // `ObjectViewControl.playAnimation` играет с текущего времени.
                let is_prison_door = matches!(
                    object.object_id,
                    OBJECT_PRISON_DOOR_ID | OBJECT_PRISON_DOORBAR_ID
                );
                let is_animated = !is_prison_door
                    && matches!(
                        resource.data,
                        ArtResourceData::AnimatingMesh { frames, fps, .. } if frames > 0 && fps > 0
                    );
                // Книга может появиться, исчезнуть или сменить позицию даже
                // со статичным KMF. Она не должна попасть в кеш террейна.
                let is_dynamic = is_animated || object.library_item.is_some() || object.loose_gold.is_some();
                if (is_dynamic && !build_dynamic) || (!is_dynamic && !build_static) {
                    continue;
                }
                let mut frame_mesh = None;
                if !is_prison_door {
                    if let ArtResourceData::AnimatingMesh { frames, fps, .. } = resource.data {
                        if frames > 0 && fps > 0 {
                            let mut frame = anim_time * fps as f32;
                            if resource.flags & art_resource_flag::DOESNT_LOOP != 0 {
                                frame = frame.min((frames - 1) as f32);
                            }
                            frame_mesh = meshes.get_frame(&resource.name, frame);
                            if frame_mesh.is_some() {
                                has_animations = true;
                            }
                        }
                    }
                }
                let mesh = match &frame_mesh {
                    Some(mesh) => mesh,
                    None => match meshes.get(&resource.name) {
                        Some(mesh) => mesh,
                        None => {
                            if missing_object_models.insert(resource.name.clone()) {
                                log::warn!("объект: нет меша {}", resource.name);
                            }
                            continue;
                        }
                    },
                };
                let owner = player_color(object.owner_id);
                append_mesh(
                    &mut groups,
                    &mut index_by_key,
                    mesh,
                    object.rotation,
                    object.position,
                    argb(owner[0], owner[1], owner[2], 255),
                    textures,
                    false,
                    TextureVariant::Default,
                );
            }
        }
    }

    // Двери и ловушки карты (порт `MapViewController` → `DoorViewControl` /
    // `TrapViewControl`). Пока — статичные модели из каталога:
    // - дверь: `mesh` для баррикады, иначе `close_resource` (`DoorLoader`);
    //   поворот 0 / -HALF_PI по опоре (`DoorsController.loadDoor`);
    // - ловушка: `mesh_resource` (`TrapLoader`), позиция из `Thing.Trap`.
    // Ловушка видна владельцу всегда, остальным — если не blueprint и не
    // hidden (`TrapViewState.isShownTo`).
    let mut missing_door_models: HashSet<String> = HashSet::new();
    let mut missing_trap_models: HashSet<String> = HashSet::new();
    if build_static {
        if let Some(meshes) = meshes.as_deref_mut() {
            if let Some(doors) = &kwd.doors {
                for door in world.doors() {
                    let Some(definition) = doors.get(&door.door_id) else {
                        continue;
                    };
                    let is_barricade = definition.flags & door_flag::IS_BARRICADE != 0;
                    let resource = if is_barricade {
                        definition.mesh.as_ref()
                    } else {
                        definition.close_resource.as_ref()
                    };
                    let Some(resource) = resource else { continue };
                    if resource.name.is_empty() {
                        continue;
                    }
                    let Some(mesh) = meshes.get(&resource.name) else {
                        if missing_door_models.insert(resource.name.clone()) {
                            log::warn!("дверь: нет меша {}", resource.name);
                        }
                        continue;
                    };
                    let owner = player_color(door.owner_id);
                    let (x, y) = door.point;
                    append_mesh(
                        &mut groups,
                        &mut index_by_key,
                        mesh,
                        door.rotation(),
                        [f32::from(x), FLOOR_HEIGHT, f32::from(y)],
                        argb(owner[0], owner[1], owner[2], 255),
                        textures,
                        false,
                        TextureVariant::Default,
                    );
                }
            }
            if let Some(traps) = &kwd.traps {
                for trap in world.traps() {
                    let Some((x, y)) = trap.point else { continue };
                    // `TrapViewState.isShownTo(ownerId, localPlayer)`.
                    if trap.owner_id != LOCAL_PLAYER && (trap.blueprint || trap.hidden) {
                        continue;
                    }
                    let Some(resource) = traps
                        .get(&trap.trap_id)
                        .and_then(|definition| definition.mesh_resource.as_ref())
                    else {
                        continue;
                    };
                    if resource.name.is_empty() {
                        continue;
                    }
                    let Some(mesh) = meshes.get(&resource.name) else {
                        if missing_trap_models.insert(resource.name.clone()) {
                            log::warn!("ловушка: нет меша {}", resource.name);
                        }
                        continue;
                    };
                    let owner = player_color(trap.owner_id);
                    append_mesh(
                        &mut groups,
                        &mut index_by_key,
                        mesh,
                        0.0,
                        [f32::from(x), FLOOR_HEIGHT, f32::from(y)],
                        argb(owner[0], owner[1], owner[2], 255),
                        textures,
                        false,
                        TextureVariant::Default,
                    );
                }
            }
        }
    }

    if build_dynamic {
        if let Some(meshes) = meshes.as_deref_mut() {
            for (id, creature) in world.creatures() {
                has_animations = true;
                // Существо в руке тоже рисуется: его позицию каждый кадр
                // переставляет cursor, поэтому перенос виден в мире.
                if let Some(mesh) = creature_views.mesh(id, creature, kwd, meshes) {
                    append_mesh(
                        &mut groups,
                        &mut index_by_key,
                        &mesh,
                        creature.pose.rotation,
                        creature.position(),
                        argb(255, 255, 255, 255),
                        textures,
                        false,
                        TextureVariant::Default,
                    );
                }
            }
        }
    }

    // Факелы: порт `MapViewController.handleTorch`/`addTorch`.
    let mut missing_torch_models: HashSet<String> = HashSet::new();
    // Порт `TorchControl.createTexture`: атлас ktorch0..19. Если кадров нет,
    // Java ловит исключение и не создаёт пламя — здесь так же.
    let flame_atlas = textures
        .map(|t| t.has_frames("ktorch", torch_flame::FRAMES))
        .unwrap_or(false);
    let flame_group = if build_dynamic && flame_atlas {
        let key = (torch_flame::ATLAS_NAME.to_string(), true, true, true, false);
        Some(*index_by_key.entry(key).or_insert_with(|| {
            groups.push(SceneGroup {
                texture: Some(torch_flame::ATLAS_NAME.to_string()),
                alpha_blend: true,
                alpha_additive: true,
                // `TorchControl`: `FaceCullMode.Off`.
                double_sided: true,
                tagged: false,
                vertices: Vec::new(),
            });
            groups.len() - 1
        }))
    } else {
        None
    };
    let mut torch_count = 0usize;
    if let Some(meshes) = meshes.as_deref_mut() {
        for torch in torch::build(world, kwd) {
            torch_count += 1;
            if build_static {
                let Some(mesh) = meshes.get(&torch.model) else {
                    if missing_torch_models.insert(torch.model.clone()) {
                        log::warn!("факел: нет меша {}", torch.model);
                    }
                    continue;
                };
                append_mesh(
                    &mut groups,
                    &mut index_by_key,
                    mesh,
                    torch.rotation,
                    torch.position,
                    argb(255, 255, 255, 255),
                    textures,
                    false,
                    TextureVariant::Default,
                );
            }
            if build_dynamic {
                if let Some(group_index) = flame_group {
                    torch_flame::append(
                        &mut groups[group_index].vertices,
                        &torch,
                        camera_eye,
                        anim_time,
                    );
                }
            }
        }
    }
    // Пламя анимировано (20 кадров/с) и billboard-квады должны поворачиваться
    // за камерой — сцену перестраиваем каждый кадр.
    if flame_group.is_some() && torch_count > 0 {
        has_animations = true;
    }

    // Порт очередей jME: непрозрачные батчи первыми, прозрачные — последними.
    groups.sort_by_key(|group| (group.alpha_blend, group.alpha_additive));

    let mut vertices = Vec::with_capacity(groups.iter().map(|g| g.vertices.len()).sum());
    let mut batches = Vec::with_capacity(groups.len());
    for group in groups {
        let start = vertices.len();
        let count = group.vertices.len();
        // Центр батча нужен Transparent-очереди: jME сортирует её
        // far-to-near по расстоянию до камеры (R18).
        let center = if group.vertices.is_empty() {
            [0.0, 0.0, 0.0]
        } else {
            let inv = 1.0 / group.vertices.len() as f32;
            let mut sum = [0.0f32; 3];
            for v in &group.vertices {
                sum[0] += v.x;
                sum[1] += v.y;
                sum[2] += v.z;
            }
            [sum[0] * inv, sum[1] * inv, sum[2] * inv]
        };
        vertices.extend(group.vertices);
        batches.push(SceneBatch {
            texture: group.texture,
            start,
            count,
            alpha_blend: group.alpha_blend,
            alpha_additive: group.alpha_additive,
            double_sided: group.double_sided,
            center,
            tagged: group.tagged,
        });
    }
    Scene {
        vertices,
        batches,
        has_animations,
    }
}

impl App {
    fn rebuild_scene(&mut self) {
        if let Some(world) = &self.world {
            let phase = self.heart_construction.visibility_phase();
            // Статика строится один раз (и при смене фазы сердца), динамика —
            // каждый кадр: сердце анимировано, пламя — billboard.
            let static_rebuilt = self.static_scene.is_none() || self.static_phase != phase;
            if static_rebuilt {
                let static_scene = build_scene(
                    world,
                    &self.kwd,
                    self.textures.as_ref(),
                    self.meshes.as_mut(),
                    self.anim_time,
                    &self.heart_construction,
                    self.camera.eye,
                    ScenePart::Static,
                    &self.creature_views,
                );
                self.static_scene = Some(static_scene);
                self.static_phase = phase;
            }
            let dynamic = build_scene(
                world,
                &self.kwd,
                self.textures.as_ref(),
                self.meshes.as_mut(),
                self.anim_time,
                &self.heart_construction,
                self.camera.eye,
                ScenePart::Dynamic,
                &self.creature_views,
            );
            let static_vertices = self
                .static_scene
                .as_ref()
                .map(|scene| scene.vertices.len())
                .unwrap_or(0);
            // Не клонируем статику каждый кадр: отрезаем прошлый динамический
            // хвост и дописываем новый.
            let mut scene = if static_rebuilt {
                self.static_scene.clone().unwrap_or(Scene {
                    vertices: Vec::new(),
                    batches: Vec::new(),
                    has_animations: false,
                })
            } else {
                self.scene.take().unwrap_or_else(|| {
                    self.static_scene.clone().unwrap_or(Scene {
                        vertices: Vec::new(),
                        batches: Vec::new(),
                        has_animations: false,
                    })
                })
            };
            scene.vertices.truncate(static_vertices);
            scene.batches.retain(|batch| batch.start < static_vertices);
            for mut batch in dynamic.batches {
                batch.start += static_vertices;
                scene.batches.push(batch);
            }
            scene.vertices.extend(dynamic.vertices);
            scene.has_animations = dynamic.has_animations;
            // Порт очередей jME: непрозрачные батчи первыми, прозрачные — последними.
            scene.batches.sort_by_key(|b| (b.alpha_blend, b.alpha_additive));
            self.scene = Some(scene);
            // Новая сцена — заново зальётся в буфер
            if let Some(r) = &mut self.renderer {
                r.invalidate_scene();
            }
        }
    }

    /// Порт `PlayerCameraState.setCameraMode` (F1/F2/F3).
    fn switch_camera_mode(&mut self, mode: u16) {
        let preset = self.kwd.things.as_ref().and_then(|things| {
            things.iter().rev().find_map(|thing| match thing {
                Thing::Camera(cam) if cam.id == mode => Some(CameraPreset::from_thing(cam)),
                _ => None,
            })
        });
        match preset {
            Some(p) => self.camera.switch_to(p, CAMERA_MODE_BLEND_TIME),
            None => log::warn!("в уровне нет камеры режима {mode}"),
        }
    }

    fn init_renderer(&mut self, window: &Window) {
        use raw_window_handle::{HasWindowHandle, RawWindowHandle};
        let size = window.inner_size();
        let handle = match window.window_handle() {
            Ok(h) => h,
            Err(e) => {
                log::error!("нет дескриптора окна: {e}");
                return;
            }
        };
        let hwnd = match handle.as_raw() {
            RawWindowHandle::Win32(w) => windows::Win32::Foundation::HWND(
                w.hwnd.get() as *mut core::ffi::c_void,
            ),
            _ => {
                log::error!("платформа окна не Win32");
                return;
            }
        };
        match d3d9::Renderer::new(hwnd, size.width.max(1), size.height.max(1)) {
            Ok(r) => {
                log::warn!("D3D9 адаптер: {}", d3d9::adapter_info());
                self.renderer = Some(r);
                // Сцена зальётся на первом RedrawRequested (окно уже показано)
            }
            Err(e) => {
                log::error!("D3D9 init: {e}");
            }
        }
        let _ = window.request_redraw();
    }
}

impl ApplicationHandler for App {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.window.is_some() {
            return;
        }
        let attrs = Window::default_attributes()
            .with_title("OpenKeeper-rs")
            .with_inner_size(winit::dpi::LogicalSize::new(960.0, 600.0));
        match event_loop.create_window(attrs) {
            Ok(window) => {
                // Руку рисуем сами; системный курсор Windows скрыт.
                window.set_cursor_visible(false);
                // Winit не всегда перебивает ShowCursor-счётчик окна: гасим
                // его до отрицательного значения (как иначе курсор остаётся).
                #[cfg(windows)]
                unsafe {
                    use windows::Win32::UI::WindowsAndMessaging::ShowCursor;
                    // windows-rs 0.61: ShowCursor(bool); счётчик уходит < 0.
                    while ShowCursor(false) >= 0 {}
                }
                // Стартовая позиция руки — центр окна (до первого движения мыши).
                let size = window.inner_size();
                self.cursor = Some(winit::dpi::PhysicalPosition::new(
                    size.width as f64 / 2.0,
                    size.height as f64 / 2.0,
                ));
                self.window = Some(window);
                // Текстурный кеш (runtime-версия AssetsConverter.TEXTURES)
                match TextureCache::open(&self.dk2_root) {
                    Ok(t) => {
                        log::warn!("TextureCache: {} текстур", t.len());
                        self.textures = Some(t);
                    }
                    Err(e) => log::warn!("TextureCache недоступен: {e}"),
                }
                match MeshCache::open(&self.dk2_root.join("Data").join("Meshes.WAD")) {
                    Ok(m) => self.meshes = Some(m),
                    Err(e) => log::warn!("MeshCache недоступен: {e}"),
                }
                // Мир из kwd (порт new MapData + loadRooms)
                let player_ids: Vec<u8> = self
                    .kwd
                    .players
                    .as_ref()
                    .map(|p| p.keys().copied().collect())
                    .unwrap_or_default();
                self.world = ok_game::World::new(&self.kwd, &player_ids);

                if let Some(world) = &self.world {
                    self.simulation = Some(LevelSimulation::new(
                        world,
                        RandomState::new().hash_one(()) as i64,
                    ));
                    self.creature_views.observe(world);
                    // Порт `DungeonHeartConstruction(... delay ...)`: задержка
                    // берётся из переменной уровня
                    // `TIME_BEFORE_DUNGEON_HEART_CONSTRUCTION_BEGINS`.
                    let delay = world.level_variable(
                        ok_assets::kwd::variables::MiscType::TimeBeforeDungeonHeartConstructionBegins
                            .value(),
                    ) as f32;
                    self.heart_construction = DungeonHeartConstruction::new(delay);
                    // Порт PlayerCameraState.initialize:
                    // new PlayerCamera(cam, GAME) -> setLimit -> loadCameraStartLocation.
                    let preset = match game_camera_preset(&self.kwd) {
                        Some(p) => p,
                        None => {
                            log::error!("в уровне нет камеры GAME (Java: RuntimeException)");
                            CameraPreset::default()
                        }
                    };
                    let start = self
                        .look
                        .unwrap_or_else(|| starting_camera_tile(&self.kwd, world));
                    let mut camera =
                        PlayerCamera::new(preset, [world.width as f32, world.height as f32]);
                    if let Some(height) = self.zoom {
                        camera.set_height(height - camera.get_height());
                    }
                    camera.set_look_at(start);
                    self.camera = camera;
                }
                self.rebuild_scene();
                if let Some(w) = self.window.take() {
                    self.init_renderer(&w);
                    self.window = Some(w);
                }
                // Время загрузки карты, WAD и устройства не является игровым.
                self.start = Instant::now();
                self.last_frame = self.start;
            }
            Err(e) => {
                log::error!("create_window: {e}");
                event_loop.exit();
            }
        }
    }

    fn window_event(
        &mut self,
        event_loop: &ActiveEventLoop,
        _window_id: WindowId,
        event: WindowEvent,
    ) {
        match event {
            WindowEvent::CloseRequested => event_loop.exit(),
            WindowEvent::KeyboardInput { event, .. } => {
                if event.state == ElementState::Pressed {
                    self.pressed.insert(event.physical_key);
                    match event.physical_key {
                        PhysicalKey::Code(KeyCode::Escape) => event_loop.exit(),
                        // Порт PlayerCameraState.onAction: F1/F2/F3.
                        PhysicalKey::Code(KeyCode::F1) => self.switch_camera_mode(camera_mode::GAME),
                        PhysicalKey::Code(KeyCode::F2) => {
                            self.switch_camera_mode(camera_mode::OVERHEAD)
                        }
                        PhysicalKey::Code(KeyCode::F3) => self.switch_camera_mode(camera_mode::FAR),
                        _ => {}
                    }
                } else {
                    self.pressed.remove(&event.physical_key);
                }
            }
            WindowEvent::MouseWheel { delta, .. } => {
                // Порт CAMERA_MOUSE_ZOOM_*: value = MOUSE_SENSITIVITY *
                // ZOOM_MOUSE (0.08), MOUSE_INVERT меняет знак, затем
                // camera.zoom(value * ZOOM_SPEED 20).
                let lines = match delta {
                    winit::event::MouseScrollDelta::LineDelta(_, y) => y,
                    winit::event::MouseScrollDelta::PixelDelta(p) => (p.y as f32) / 120.0,
                };
                let mut value = lines * self.camera_settings.mouse_sensitivity * ZOOM_MOUSE;
                if self.camera_settings.mouse_invert {
                    value = -value;
                }
                self.camera.zoom(value * ZOOM_SPEED);
            }
            WindowEvent::CursorMoved { position, .. } => {
                // Порт CAMERA_MOUSE_ROTATE: средняя кнопка + движение мыши.
                // Shift запирает только наклон, Ctrl — только вращение.
                if self.middle_drag {
                    if let Some(previous) = self.cursor {
                        let dx = (position.x - previous.x) as f32;
                        let dy = (position.y - previous.y) as f32;
                        let key = |code: KeyCode| {
                            self.pressed.contains(&PhysicalKey::Code(code))
                        };
                        let shift =
                            key(KeyCode::ShiftLeft) || key(KeyCode::ShiftRight);
                        let ctrl =
                            key(KeyCode::ControlLeft) || key(KeyCode::ControlRight);
                        // Порт `value * MOUSE_SENSITIVITY * 2`; 0.005 —
                        // перевод пикселей в значение Java-события.
                        let angle = 2.0 * 0.005 * self.camera_settings.mouse_sensitivity;
                        if !shift {
                            self.camera.rotate_around(dx * angle);
                        }
                        if !ctrl {
                            // Порт `MOUSE_INVERT`: знак наклона меняется.
                            let pitch_angle = if self.camera_settings.mouse_invert {
                                -angle
                            } else {
                                angle
                            };
                            self.camera.pitch_around(-dy * pitch_angle);
                        }
                    }
                }
                self.cursor = Some(position);
            }
            WindowEvent::MouseInput {
                button: MouseButton::Middle,
                state,
                ..
            } => self.middle_drag = state == ElementState::Pressed,
            WindowEvent::CursorLeft { .. } => self.cursor = None,
            WindowEvent::Focused(false) => {
                self.tag_drag.cancel();
                self.pressed.clear();
            }
            WindowEvent::MouseInput { button: MouseButton::Left, state, .. } => {
                self.hand_mouse_button(state);
            }
            WindowEvent::MouseInput {
                button: MouseButton::Right,
                state: ElementState::Released,
                ..
            } => {
                if self.hand_creature.is_some() {
                    self.drop_hand_creature();
                } else if self.hand_object.is_some() {
                    self.drop_hand_object();
                } else if let Some(point) = self.pointed_tile() {
                    if self.world.as_ref().is_some_and(|world| map_point(world, point).is_some()) {
                        self.tag_drag.cancel();
                        self.tagging = false;
                    }
                }
            }
            WindowEvent::Resized(size) => {
                // Порт обработки Resized в jME: пересоздать backbuffer и
                // пересчитать аспект. `cursor_ray` берёт размер из Renderer,
                // `pointed_tile` — из `window.inner_size()`, поэтому NDC
                // обновляется из нового размера автоматически.
                if size.width > 0 && size.height > 0 {
                    if let Some(renderer) = &mut self.renderer {
                        if let Err(e) = renderer.resize(size.width, size.height) {
                            log::error!("D3D9 resize: {e}");
                        }
                    }
                    if let Some(window) = &self.window {
                        window.request_redraw();
                    }
                }
            }
            WindowEvent::RedrawRequested => {
                self.frame(event_loop);
            }
            _ => {}
        }
    }

    fn about_to_wait(&mut self, _event_loop: &ActiveEventLoop) {
        if let Some(w) = &self.window {
            w.request_redraw();
        }
    }
}

impl App {
    /// Позиция указателя в экранных координатах. В режиме `--shot` событий
    /// мыши нет; чтобы скриншот не зависел от физической позиции мыши,
    /// ставим указатель в центр окна (обычный запуск это не затрагивает).
    fn pointer_position(&self) -> Option<PhysicalPosition<f64>> {
        if self.shot.is_some() && !self.shot_taken {
            let size = self
                .window
                .as_ref()
                .map(|w| w.inner_size())
                .unwrap_or_default();
            return Some(PhysicalPosition::new(
                size.width as f64 * 0.5,
                size.height as f64 * 0.5,
            ));
        }
        self.cursor
    }

    fn pointed_tile(&self) -> Option<TileIndex> {
        let cursor = self.pointer_position()?;
        let size = self.window.as_ref()?.inner_size();
        if size.width == 0 || size.height == 0 {
            return None;
        }
        let world = self.world.as_ref()?;
        let ndc = [
            (2.0 * cursor.x / f64::from(size.width) - 1.0) as f32,
            (1.0 - 2.0 * cursor.y / f64::from(size.height)) as f32,
        ];
        let ray = self.renderer.as_ref()?.cursor_ray(&self.camera, ndc);
        let hit = tile_picker::pick(self.camera.eye, ray, |point| {
            map_point(world, point)
                .and_then(|(x, y)| world.tile(x, y))
                .and_then(|tile| world.terrain(&self.kwd, tile))
                .is_none_or(|terrain| terrain.has_flag(terrain_flag::SOLID))
        })?;
        Some(hit.tile)
    }

    /// Состояние тайла под указателем, которое есть в порте (без тумана,
    /// GUI и hover-пикинга сущностей — см. U10/U13).
    fn pointed_cursor_state(&self) -> PointedCursorState {
        let Some(point) = self.pointed_tile() else {
            return PointedCursorState::default();
        };
        let Some(world) = self.world.as_ref() else {
            return PointedCursorState::default();
        };
        let Some(tile) = map_point(world, point) else {
            return PointedCursorState::default();
        };
        // `PlayerInteractionState:561-569`: `isTaggable` для исследованной
        // земли — флаг `Terrain.TAGGABLE` (`isHighlightable` в
        // `FogOfWarController:573-581`).
        let taggable = world.is_taggable(&self.kwd, point);
        // `isInteractable` (`PlayerInteractionState:399-432, 657-658`):
        // `interactiveControl != null && (pickable || interactable) &&
        // controlId == player`. Владелец и есть controlId у дверей/ловушек/
        // объектов (`Owner(ownerId, ownerId)`, DoorsController:126,
        // TrapsController:104, ObjectsController:210).
        //  * двери и ловушки получают `Interaction(true, …)` всегда
        //    (DoorsController:155, TrapsController:117);
        //  * у объектов `Interaction` создаётся только при
        //    `CAN_BE_SLAPPED || CAN_BE_PICKED_UP` (ObjectsController:265-269).
        //    Тогда `PlayerInteractionState:429-431` даёт POINTER, если объект
        //    `isPickable` (pickUppable) или `isInteractable` (interactable ||
        //    slappable); при наличии Interaction хотя бы одно из этих условий
        //    выполнено (`EntityViewControl:132-150`).
        let own_interactive = world
            .doors_at(tile)
            .any(|(_, door)| door.owner_id == LOCAL_PLAYER)
            || world
                .traps()
                .iter()
                .any(|trap| trap.point == Some(tile) && trap.owner_id == LOCAL_PLAYER)
            || world.objects().any(|(_, object)| {
                object.owner_id == LOCAL_PLAYER
                    && ok_game::movement::position_tile([
                        object.position[0],
                        object.position[2],
                    ]) == Some(tile)
                    && self
                        .kwd
                        .objects
                        .as_ref()
                        .and_then(|objects| objects.get(&object.object_id))
                        .is_some_and(|definition| {
                            definition.flags
                                & (object_flag::CAN_BE_PICKED_UP | object_flag::CAN_BE_SLAPPED)
                                != 0
                        })
            });
        PointedCursorState {
            taggable,
            own_interactive,
        }
    }

    fn hand_mouse_button(&mut self, state: ElementState) {
        if state == ElementState::Pressed {
            if let Some(id) = self.hand_creature {
                // Повторный клик по существу в руке — slap, как в KeeperHandState.
                if let Some(world) = &mut self.world {
                    world.slap_creature(id);
                }
                // Одноразовая анимация Slap.png (15 кадров).
                self.reaction = Some((CursorKind::Slap, Instant::now()));
                return;
            }
            if self.hand_object.is_none() {
                if let Some(point) = self.pointed_tile().and_then(|p| self.world.as_ref().and_then(|w| map_point(w, p))) {
                    if let Some(world) = &mut self.world {
                        self.hand_creature = world.take_hand_creature_at(point, LOCAL_PLAYER);
                        if self.hand_creature.is_some() {
                            self.tagging = false;
                            self.static_scene = None;
                            self.scene = None;
                            return;
                        }
                        self.hand_object = world.take_hand_object_at(point);
                        if self.hand_object.is_some() {
                            self.tagging = false;
                            self.static_scene = None;
                            self.scene = None;
                            return;
                        }
                    }
                }
            }
        }
        if self.hand_object.is_none() && self.hand_creature.is_none() {
            self.tag_mouse_button(state);
        }
    }

    fn drop_hand_creature(&mut self) {
        let Some(point) = self.pointed_tile().and_then(|p| self.world.as_ref().and_then(|w| map_point(w, p))) else {
            return;
        };
        let Some(id) = self.hand_creature else { return };
        if let Some(world) = &mut self.world {
            if world.drop_hand_creature_at(id, point) {
                self.hand_creature = None;
                self.static_scene = None;
                self.scene = None;
            }
        }
    }

    fn drop_hand_object(&mut self) {
        let Some(point) = self.pointed_tile().and_then(|p| self.world.as_ref().and_then(|w| map_point(w, p))) else {
            return;
        };
        let Some(object) = self.hand_object.take() else { return };
        // Java `PlayerInteractionState:848-851`: реакция сброса запускается
        // только если `entityViewControl.getDropCursor() != null`.
        // `ObjectViewControl:247-252` возвращает `DROP_GOLD` только для
        // `OBJECT_TYPE_GOLD`, для остальных — `super.getDropCursor()`, а
        // `EntityViewControl:157-159` возвращает null. Поэтому для не-золота
        // `DROP_THING` не проигрываем.
        let is_gold = object.loose_gold.is_some();
        let Some(world) = &mut self.world else {
            // Мира ещё нет — предмет не принят, возвращаем в руку.
            self.hand_object = Some(object);
            return;
        };
        // D1: `drop` забирает предмет; на `false` мир его не принял.
        // Клонируем, чтобы исходный предмет можно было вернуть в руку.
        let dropped = world.drop_hand_object_at_for_player(
            object.clone(),
            point,
            LOCAL_PLAYER,
        );
        self.hand_object = hand_after_drop(object, dropped);
        if dropped {
            // Java играет реакцию после успешного `drop` (848-851).
            if is_gold {
                self.reaction = Some((CursorKind::DropGold, Instant::now()));
            }
            self.static_scene = None;
            self.scene = None;
        }
    }

    fn tag_mouse_button(&mut self, state: ElementState) {
        let Some(point) = self.pointed_tile() else {
            if state == ElementState::Released && self.cursor.is_none() {
                self.tag_drag.cancel();
                self.tagging = false;
            }
            return;
        };
        let Some(world) = self.world.as_ref() else { return };
        if map_point(world, point).is_none() {
            return;
        }
        match state {
            ElementState::Pressed => {
                let taggable = world.is_taggable(&self.kwd, point);
                if taggable {
                    self.tagging = true;
                }
                self.tag_drag.press(point, taggable);
            }
            ElementState::Released => {
                self.tagging = false;
                if let Some(order) = self.tag_drag.release(point, LOCAL_PLAYER, |start| {
                    map_point(world, start)
                        .and_then(|(x, y)| world.tile(x, y))
                        .is_some_and(|tile| tile.is_selected(LOCAL_PLAYER))
                }) {
                    if let Some(simulation) = &mut self.simulation {
                        simulation.queue_tile_selection(order);
                    }
                }
            }
        }
    }

    fn tag_outline(&self) -> Option<TileRect> {
        let point = self.pointed_tile()?;
        let taggable = self.world.as_ref()?.is_taggable(&self.kwd, point);
        self.tag_drag.outline(point, taggable)
    }

    /// Порт `PlayerCameraState.updateEdgeScroll`: курсор у края окна
    /// двигает камеру. Маргин 5 px, скорость
    /// `MOVE_SPEED * SCROLL_SPEED`; оси двигаются раздельными вызовами.
    fn update_edge_scroll(&mut self, dt: f32) {
        let Some(cursor) = self.cursor else { return };
        let Some(window) = &self.window else { return };
        let size = window.inner_size();
        let (width, height) = (size.width as f64, size.height as f64);
        // Порт `getMoveSpeed()`: MOVE_SPEED * SCROLL_SPEED.
        let distance = dt * MOVE_SPEED * self.camera_settings.scroll_speed;
        let (dx, dz) = edge_scroll_delta(
            cursor.x,
            cursor.y,
            width,
            height,
            distance,
            JAVA_SIGNS,
        );
        // Java вызывает move(dx, 0) и move(0, dz) отдельно.
        move_camera_axes(&mut self.camera, dx, dz);
    }

    /// Порт `PlayerCameraState.onAnalog` для удержания клавиш.
    fn update_camera_input(&mut self, dt: f32) {
        let key = |code: KeyCode| self.pressed.contains(&PhysicalKey::Code(code));
        let ctrl = key(KeyCode::ControlLeft) || key(KeyCode::ControlRight);

        // Порт `onAnalog` с value = tpf (KeyTrigger каждый кадр).
        // Home/End (CAMERA_KEY_ZOOM_*): Ctrl — наклон, без Ctrl — зум.
        if key(KeyCode::Home) {
            if ctrl {
                self.camera.pitch_around(dt * ROTATION_SPEED);
            } else {
                self.camera.zoom(dt * ZOOM_SPEED);
            }
        }
        if key(KeyCode::End) {
            if ctrl {
                self.camera.pitch_around(-dt * ROTATION_SPEED);
            } else {
                self.camera.zoom(-dt * ZOOM_SPEED);
            }
        }
        // Delete / PageDown (CAMERA_KEY_ROTATE_*): Ctrl — крен.
        if key(KeyCode::Delete) {
            if ctrl {
                self.camera.roll_free(-dt * ROTATION_SPEED);
            } else {
                self.camera.rotate_around(-dt * ROTATION_SPEED);
            }
        }
        if key(KeyCode::PageDown) {
            if ctrl {
                self.camera.roll_free(dt * ROTATION_SPEED);
            } else {
                self.camera.rotate_around(dt * ROTATION_SPEED);
            }
        }
        // Ctrl+A/D — поворот, Ctrl+W/S — зум (Setting.CAMERA_ROTATE_* / ZOOM_*).
        // Ctrl+Insert / Ctrl+PageUp — биндинги Java `ROLL_CAMERA_LEFT` и
        // `YAW_CAMERA_LEFT` (`Settings.java:153-156`,
        // `PlayerCameraState:603-607`).
        if ctrl {
            if key(KeyCode::Insert) {
                self.camera.roll(-dt * ROTATION_SPEED);
            }
            if key(KeyCode::PageUp) {
                self.camera.rotate_around(-dt * ROTATION_SPEED);
            }
            if key(KeyCode::KeyA) {
                self.camera.rotate_around(-dt * ROTATION_SPEED);
            }
            if key(KeyCode::KeyD) {
                self.camera.rotate_around(dt * ROTATION_SPEED);
            }
            if key(KeyCode::KeyW) {
                self.camera.zoom(dt * ZOOM_SPEED);
            }
            if key(KeyCode::KeyS) {
                self.camera.zoom(-dt * ZOOM_SPEED);
            }
            return;
        }

        // Порт Setting.CAMERA_UP/DOWN/LEFT/RIGHT: скорость — `getMoveSpeed()`
        // (`MOVE_SPEED * SCROLL_SPEED`). Java зовёт move() на каждую клавишу;
        // `move()` применяет dx или dz, поэтому диагональ — два вызова.
        let step = dt * MOVE_SPEED * self.camera_settings.scroll_speed;
        let mut dx = 0.0;
        let mut dz = 0.0;
        if key(KeyCode::KeyW) {
            dz += step;
        }
        if key(KeyCode::KeyS) {
            dz -= step;
        }
        if key(KeyCode::KeyA) {
            dx += step;
        }
        if key(KeyCode::KeyD) {
            dx -= step;
        }
        move_camera_axes(&mut self.camera, dx, dz);
    }

    fn frame(&mut self, event_loop: &ActiveEventLoop) {
        let now = Instant::now();
        let elapsed = now - self.start;
        let t = elapsed.as_secs_f32();
        // Порт jME `tpf`: реальное время кадра, без обрезки (как в Java).
        let dt = (now - self.last_frame).as_secs_f32();
        self.last_frame = now;
        self.anim_time += dt;
        // Порт `DungeonHeartConstruction.processTick` (видимость плага,
        // шагов и арок).
        self.heart_construction.process_tick(dt);

        self.camera.update(dt);
        self.update_camera_input(dt);
        // Порт `PlayerCameraState.updateEdgeScroll`.
        self.update_edge_scroll(dt);

        let mut logic_advanced = false;
        let mut tiles_changed = false;
        if let (Some(world), Some(simulation)) = (&mut self.world, &mut self.simulation) {
            let views = &mut self.creature_views;
            simulation.advance_to(world, &self.kwd, elapsed, |_, world| {
                logic_advanced = true;
                views.observe(world);
            });
            views.advance(world, &self.kwd, dt);
            tiles_changed = !world.drain_dirty_tiles().is_empty();
        }
        if tiles_changed {
            self.static_scene = None;
        }

        // Анимации и существа перестраиваются каждый кадр, а такт логики
        // может добавить или передвинуть книгу даже при отсутствии анимаций.
        let phase_changed =
            self.static_phase != self.heart_construction.visibility_phase();
        if phase_changed || logic_advanced || tiles_changed
            // Позицию существа в руке двигает курсор, а не логика.
            || self.hand_creature.is_some()
            || self
                .scene
                .as_ref()
                .map(|scene| scene.has_animations)
                .unwrap_or(false)
        {
            self.rebuild_scene();
        }

        // Существо в руке следует за курсором до сброса.
        if let Some(id) = self.hand_creature {
            let still_carried = self
                .world
                .as_ref()
                .is_some_and(|world| world.creature_is_hand_carried(id));
            if !still_carried {
                // Существо убито или снято из руки другим кодом.
                self.hand_creature = None;
            } else if let Some(point) = self.pointed_tile() {
                if let Some(world) = &mut self.world {
                    world.carry_hand_creature_to(id, [point.0 as f32, point.1 as f32]);
                }
            }
        }

        let outline = self.tag_outline();

        // Порт `PlayerInteractionState.updateCursor` (638-677).
        // Реакция руки (Slap/DropGold) проигрывается один раз и перекрывает
        // базовый выбор.
        let reaction = self.reaction.filter(|(kind, started)| {
            let frames = cursor::spec(*kind).frames.max(1);
            started.elapsed().as_secs_f32()
                < frames as f32 * (cursor::DELAY_MS as f32 / 1000.0)
        });
        if reaction.is_none() {
            self.reaction = None;
        }
        let pointed = self.pointed_cursor_state();
        let base_kind = cursor_kind(
            self.hand_object.as_ref(),
            self.hand_creature.is_some(),
            pointed,
            self.tagging,
        );
        let kind = reaction.map_or(base_kind, |(kind, _)| kind);
        let cursor_time = reaction.map_or(t, |(_, started)| started.elapsed().as_secs_f32());
        // Автоскриншот без событий мыши: `pointer_position` ставит указатель
        // в центр окна (обычный запуск это не затрагивает).
        let render_cursor_position = self.pointer_position().map(|p| [p.x, p.y]);
        let cursor_draw = render_cursor_position.and_then(|position| {
            let image = self.cursors.load_with_fallback(kind)?;
            Some(CursorDraw {
                image,
                screen: [position[0] as f32, position[1] as f32],
                frame: cursor::frame_index(image.layout.frames, cursor_time),
            })
        });

        if let (Some(r), Some(scene)) = (&mut self.renderer, &self.scene) {
            if !r.scene_uploaded {
                // Повторяем до успеха (старые драйверы отказывают до показа окна)
                if let Err(e) = r.upload_scene(scene) {
                    log::warn!("upload retry: {e}");
                }
            }
            if let Err(e) = r.render_frame(
                &self.camera, scene, self.textures.as_ref(), [0.05, 0.15, 0.05, 1.0], outline,
                    render_cursor_position, cursor_draw,
            ) {
                log::error!("render_frame: {e}");
            }

            // Автоскриншот (автономная проверка)
            if let Some((path, delay)) = &self.shot {
                if !self.shot_taken && t >= *delay {
                    self.shot_taken = true;
                    log::info!("Автоскриншот -> {path}");
                    match r.screenshot_rgba() {
                        Ok((w, h, rgba)) => {
                            if let Err(e) = save_png(path.as_ref(), w, h, &rgba) {
                                log::error!("save_png: {e}");
                            }
                        }
                        Err(e) => log::error!("screenshot: {e}"),
                    }
                }
                if self.shot_taken && t >= delay + 2.0 {
                    event_loop.exit();
                }
            }
        }
    }
}

fn map_point(world: &ok_game::World, (x, y): TileIndex) -> Option<(u16, u16)> {
    let (x, y) = (u16::try_from(x).ok()?, u16::try_from(y).ok()?);
    (x < world.width && y < world.height).then_some((x, y))
}

/// Состояние тайла под указателем, доступное в порте.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct PointedCursorState {
    taggable: bool,
    own_interactive: bool,
}

/// Курсор руки — порт `PlayerInteractionState.updateCursor` (638-677).
///
/// Порядок в Java: `reactionCursor` (653-656) → POINTER при
/// `isOnGui || isInteractable || SPELL` (657-658) → pickaxe по
/// `selectionHandler.isActive() && isTaggable` / `isTaggable` (662-665) →
/// `keeperHandState.getItem().getInHandCursor()` (666-670) → IDLE (671-672).
///
/// В порте нет GUI и заклинаний, а `isTaggable` — это флаг `TAGGABLE`
/// (`FogOfWarController:573-581`). `isInteractable()` при `isTaggable`
/// сбрасывает `interactiveControl` (`PlayerInteractionState:399-402`),
/// поэтому taggable проверяется раньше POINTER. Рука проверяется ещё раньше:
/// иначе переноска золота/предмета над обычной землёй теряла бы HOLD_GOLD/
/// HOLD_THING. Java на наведение над taggable возвращает HOLD_PICKAXE
/// (и HOLD_PICKAXE_TAGGING при активном выделении); `CursorType.PICKAXE_TAG`
/// в `PlayerInteractionState` не используется (`CursorFactory:93` — только
/// объявление), поэтому берём именно курсоры PickAxeHold*.
fn cursor_kind(
    hand_object: Option<&WorldObject>,
    hand_creature: bool,
    pointed: PointedCursorState,
    tagging: bool,
) -> CursorKind {
    if hand_creature {
        // `CreatureViewControl:381-383` → HOLD_THING.
        return CursorKind::HoldThing;
    }
    if let Some(object) = hand_object {
        // `ObjectViewControl:239-244`: золото → HOLD_GOLD, иначе HOLD_THING.
        return if object.loose_gold.is_some() {
            CursorKind::HoldGold
        } else {
            CursorKind::HoldThing
        };
    }
    if pointed.taggable {
        return if tagging {
            CursorKind::HoldPickaxeTagging
        } else {
            CursorKind::HoldPickaxe
        };
    }
    if pointed.own_interactive {
        return CursorKind::Pointer;
    }
    CursorKind::Idle
}

/// Сохранение RGBA в PNG.
pub fn save_png(
    path: &std::path::Path,
    width: u32,
    height: u32,
    rgba: &[u8],
) -> Result<(), Box<dyn std::error::Error>> {
    use std::io::BufWriter;
    let file = std::fs::File::create(path)?;
    let mut encoder = png::Encoder::new(BufWriter::new(file), width, height);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    let mut writer = encoder.write_header()?;
    writer.write_image_data(rgba)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn edge_scroll_axes_are_independent_and_java_signed() {
        // N5: углы окна дают ненулевые дельты по обеим осям, знаки — Java.
        let top_left = edge_scroll_delta(2.0, 2.0, 100.0, 100.0, 1.0, true);
        assert!(top_left.0 > 0.0 && top_left.1 < 0.0, "{top_left:?}");
        let bottom_right = edge_scroll_delta(99.0, 99.0, 100.0, 100.0, 1.0, true);
        assert!(bottom_right.0 < 0.0 && bottom_right.1 > 0.0, "{bottom_right:?}");
        // Вне окна — без движения (как Java).
        assert_eq!(
            edge_scroll_delta(-1.0, 50.0, 100.0, 100.0, 1.0, true),
            (0.0, 0.0)
        );
        // Конфигурация обратных знаков.
        assert_eq!(
            edge_scroll_delta(2.0, 2.0, 100.0, 100.0, 1.0, false),
            (-1.0, 1.0)
        );
    }

    #[test]
    fn failed_drop_keeps_object_in_hand() {
        // D1: invalid drop (мир вернул false) не теряет предмет.
        assert_eq!(hand_after_drop(7u32, false), Some(7));
        assert_eq!(hand_after_drop(7u32, true), None);
    }

    #[test]
    fn separate_axes_change_both_coordinates() {
        // N5: диагональ через раздельные вызовы меняет и X, и Z взгляда.
        let mut cam = PlayerCamera::new(CameraPreset::default(), [61.0, 61.0]);
        cam.set_look_at([30.0, 30.0]);
        let before = cam.look_at_point();
        // При yaw камеры по умолчанию оси left и cross(left, Y) имеют разные
        // знаки по X, поэтому берём разные величины (иначе X компенсируется).
        move_camera_axes(&mut cam, 2.0, 1.0);
        let after = cam.look_at_point();
        assert!((after[0] - before[0]).abs() > 1e-4, "x: {before:?} -> {after:?}");
        assert!((after[1] - before[1]).abs() > 1e-4, "z: {before:?} -> {after:?}");
    }

    #[test]
    fn cursor_follows_interaction_state() {
        let empty = PointedCursorState::default();
        assert_eq!(cursor_kind(None, false, empty, false), CursorKind::Idle);
        // `PlayerInteractionState:664-665` — HOLD_PICKAXE над taggable.
        let taggable = PointedCursorState {
            taggable: true,
            ..empty
        };
        assert_eq!(
            cursor_kind(None, false, taggable, false),
            CursorKind::HoldPickaxe
        );
        // `PlayerInteractionState:662-663` — вариант с активным выделением.
        assert_eq!(
            cursor_kind(None, false, taggable, true),
            CursorKind::HoldPickaxeTagging
        );
        // `PlayerInteractionState:657-658` — POINTER над своим
        // интерактивным объектом (дверь/ловушка/объект с Interaction).
        let interactive = PointedCursorState {
            own_interactive: true,
            ..empty
        };
        assert_eq!(
            cursor_kind(None, false, interactive, false),
            CursorKind::Pointer
        );
        // `PlayerInteractionState:399-402`: при isTaggable интерактивный
        // контрол сбрасывается, поэтому pickaxe важнее POINTER.
        let both = PointedCursorState {
            taggable: true,
            own_interactive: true,
        };
        assert_eq!(
            cursor_kind(None, false, both, false),
            CursorKind::HoldPickaxe
        );
        // Существо в руке перекрывает состояние тайла (HOLD_THING).
        assert_eq!(
            cursor_kind(None, true, taggable, true),
            CursorKind::HoldThing
        );
    }

    #[test]
    fn ambient_light_requires_flag() {
        use ok_assets::kwd::art::Color;
        use ok_assets::kwd::terrain::Terrain;

        let mut terrain = Terrain::default();
        terrain.ambient_light = Color {
            red: 10,
            green: 20,
            blue: 30,
            alpha: 255,
        };

        // R2: без AMBIENT_LIGHT — чёрный, даже если ambient_light заполнен.
        terrain.flags = 0;
        assert_eq!(terrain_ambient(&terrain, false), [0, 0, 0]);

        // С флагом — ровно ambient_light (никакого terrain_light/owner-tint).
        terrain.flags = terrain_flag::AMBIENT_LIGHT;
        assert_eq!(terrain_ambient(&terrain, false), [10, 20, 30]);

        // Over-bright bonus: флаг канала добавляет 255 и зажимается.
        terrain.flags = terrain_flag::AMBIENT_LIGHT | terrain_flag::AMBIENT_COLOR_RED;
        assert_eq!(terrain_ambient(&terrain, false), [255, 20, 30]);

        // Room-тайлы масштабируются ROOM_AMBIENT_SCALE (gamma on).
        terrain.ambient_light = Color {
            red: 100,
            green: 50,
            blue: 0,
            alpha: 255,
        };
        terrain.flags = terrain_flag::AMBIENT_LIGHT | terrain_flag::ROOM;
        assert_eq!(terrain_ambient(&terrain, false), [20, 10, 0]);

        // SOLID без litSolidTerrain — без ambient (конструктор игры).
        terrain.flags = terrain_flag::AMBIENT_LIGHT | terrain_flag::SOLID;
        assert_eq!(terrain_ambient(&terrain, false), [0, 0, 0]);
        assert_eq!(terrain_ambient(&terrain, true), [100, 50, 0]);
    }

    fn test_batch(center: [f32; 3], alpha_blend: bool) -> SceneBatch {
        SceneBatch {
            texture: None,
            start: 0,
            count: 3,
            alpha_blend,
            alpha_additive: false,
            double_sided: false,
            center,
            tagged: false,
        }
    }

    #[test]
    fn transparent_batches_sorted_far_to_near() {
        // R18: opaque в исходном порядке, Transparent — дальние раньше.
        let eye = [0.0, 0.0, 0.0];
        let batches = vec![
            test_batch([0.0, 0.0, 0.5], false),  // 0: opaque near
            test_batch([0.0, 0.0, 4.0], true),   // 1: near
            test_batch([0.0, 0.0, 10.0], true),  // 2: far
            test_batch([0.0, 0.0, 6.0], true),   // 3: mid
        ];
        assert_eq!(batch_draw_order(&batches, eye), vec![0, 2, 3, 1]);
    }

    fn variant_group(alternatives: &[&str]) -> MeshGroup {
        MeshGroup {
            texture: alternatives.first().map(|s| s.to_string()),
            alternative_textures: alternatives.iter().map(|s| s.to_string()).collect(),
            ..Default::default()
        }
    }

    #[test]
    fn random_texture_uses_floor_mod_index() {
        // R13: `Math.floorMod(tile.randomTextureIndex, textures.size())`,
        // индекс 0 — материал по умолчанию (Java `if (tex != 0)`).
        let group = variant_group(&["t0", "t1", "t2"]);
        assert_eq!(
            chosen_texture_name(&group, TextureVariant::Random { index: 0 }),
            Some("t0".into())
        );
        assert_eq!(
            chosen_texture_name(&group, TextureVariant::Random { index: 1 }),
            Some("t1".into())
        );
        assert_eq!(
            chosen_texture_name(&group, TextureVariant::Random { index: 2 }),
            Some("t2".into())
        );
        // floorMod: 3 % 3 == 0, -1 % 3 == 2.
        assert_eq!(
            chosen_texture_name(&group, TextureVariant::Random { index: 3 }),
            Some("t0".into())
        );
        assert_eq!(
            chosen_texture_name(&group, TextureVariant::Random { index: -1 }),
            Some("t2".into())
        );
        // Без альтернатив материал не меняется.
        let single = variant_group(&["only"]);
        assert_eq!(
            chosen_texture_name(&single, TextureVariant::Random { index: 2 }),
            Some("only".into())
        );
    }

    #[test]
    fn decay_texture_follows_health_percent() {
        // R14: `round((size - 1) * (1 - healthPercent / 100))`.
        let group = variant_group(&["full", "half", "broken"]);
        assert_eq!(
            chosen_texture_name(&group, TextureVariant::Decay { health_percent: 100 }),
            Some("full".into())
        );
        assert_eq!(
            chosen_texture_name(&group, TextureVariant::Decay { health_percent: 50 }),
            Some("half".into())
        );
        assert_eq!(
            chosen_texture_name(&group, TextureVariant::Decay { health_percent: 0 }),
            Some("broken".into())
        );
        // 75% -> round(2 * 0.25) = 1.
        assert_eq!(
            chosen_texture_name(&group, TextureVariant::Decay { health_percent: 75 }),
            Some("half".into())
        );
        // Значения за границами не выходят за список.
        assert_eq!(
            chosen_texture_name(&group, TextureVariant::Decay { health_percent: 150 }),
            Some("full".into())
        );
        assert_eq!(
            chosen_texture_name(&group, TextureVariant::Decay { health_percent: -50 }),
            Some("broken".into())
        );
    }

    #[test]
    fn health_percent_uses_java_rounding() {
        assert_eq!(tile_health_percent(100, 100), 100);
        assert_eq!(tile_health_percent(50, 100), 50);
        assert_eq!(tile_health_percent(1, 3), 33);
        assert_eq!(tile_health_percent(2, 3), 67);
        // maxHealth == 0 не должен давать NaN/полный decay.
        assert_eq!(tile_health_percent(0, 0), 100);
    }

    #[test]
    fn texture_sorter_matches_java_texture_sorter() {
        // Порт `KmfModelLoader.TextureSorter`: числовой суффикс, затем
        // регистронезависимое сравнение.
        let mut names = vec![
            "T_Rock_top2".to_string(),
            "T_Gold_Top".to_string(),
            "T_Gold_Top3".to_string(),
            "T_Gold_Top2".to_string(),
        ];
        names.sort_by(crate::mesh_cache::texture_sorter);
        // Как в Java: нечисловые сравниваются регистронезависимо, а среди
        // двух числовых — по числу (`T_Rock_top2` раньше `T_Gold_Top3`).
        assert_eq!(
            names,
            vec![
                "T_Gold_Top".to_string(),
                "T_Gold_Top2".to_string(),
                "T_Rock_top2".to_string(),
                "T_Gold_Top3".to_string(),
            ]
        );
        // «top10» идёт после «top2» (числовое сравнение, не строковое).
        let mut numeric = vec!["top2".to_string(), "top10".to_string()];
        numeric.sort_by(crate::mesh_cache::texture_sorter);
        assert_eq!(numeric, vec!["top2".to_string(), "top10".to_string()]);
    }
}

/// Запуск сцены мира.
pub fn run(
    kwd: Arc<KwdFile>,
    dk2_root: std::path::PathBuf,
    shot: Option<(String, f32)>,
    look: Option<[f32; 2]>,
    zoom: Option<f32>,
) {
    let event_loop = EventLoop::new().expect("event loop");
    let cursors = CursorManager::new(&dk2_root);
    let mut app = App {
        kwd,
        dk2_root,
        textures: None,
        meshes: None,
        shot,
        look,
        zoom,
        renderer: None,
        window: None,
        scene: None,
        static_scene: None,
        static_phase: (false, false),
        camera: PlayerCamera::new(CameraPreset::default(), [1.0, 1.0]),
        camera_settings: CameraSettings::default(),
        pressed: HashSet::new(),
        cursor: None,
        cursors,
        tag_drag: TagDrag::default(),
        tagging: false,
        hand_object: None,
        hand_creature: None,
        middle_drag: false,
        reaction: None,
        start: Instant::now(),
        shot_taken: false,
        last_frame: Instant::now(),
        world: None,
        simulation: None,
        creature_views: CreatureViews::default(),
        anim_time: 0.0,
        heart_construction: DungeonHeartConstruction::new(0.0),
    };
    event_loop.run_app(&mut app).expect("run_app");
}
