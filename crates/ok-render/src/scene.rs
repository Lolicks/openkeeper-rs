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
use winit::event::{DeviceEvent, DeviceId, ElementState, MouseButton, WindowEvent};
use winit::event_loop::{ActiveEventLoop, EventLoop};
use winit::keyboard::{KeyCode, PhysicalKey};
use winit::window::{CursorGrabMode, Window, WindowId};

#[cfg(windows)]
use crate::frame_profile::{FrameProfile, Phase as FramePhase, Stamp};
use crate::ceiling;
use crate::creature_view::{self, CreatureViews};
use crate::cursor::{self, CursorIconKind, CursorKind, CursorManager, InteractionKind};
#[cfg(windows)]
use crate::d3d9;
#[cfg(windows)]
use crate::d3d9::CursorDraw;
use crate::deform::{self, DeformPins, Deformer, TileShape};
use crate::disco_view::DiscoView;
use crate::map_tile_effects::MapTileEffectTracker;
use crate::effects::{EffectCatalog, EffectSystem, NEUTRAL_PLAYER_ID};
use crate::game_sound::GameSoundPlayer;
use crate::hover_tooltip::{self, MainTexts};
use crate::hud::{HudTab, HudValues};
use crate::hud_assets::{hud_image, HudAction, HudAssets, HudFlashTarget, HudPointer, HudUiState};
use crate::mesh_cache::{MeshCache, MeshData, MeshGroup, MeshPickRay};
use crate::messages::{
    LevelTexts, MessageBox, MessageType, Narration, NarrationQueue, SystemMessage, MESSAGE_LIFETIME_MS,
};
use crate::player_camera::{camera_mode, CameraPreset, CameraSettings, PlayerCamera};
use crate::pause_menu::{
    ConfirmMethod, LabelStyle, PauseColumn, PauseMenu, PauseMenuAction, PauseMenuItem,
    PauseMenuPage,
};
use ok_game::text_parameters::TextParameter;
use crate::possession_walk_cycle::PossessionWalkCycle;
use crate::room_floor;
use crate::room_wall;
use crate::tex_cache::TextureCache;
use crate::tile_picker::{self, TagDrag};
use crate::torch;
use crate::torch_flame;
use crate::water;
use crate::workshop_camera_cycler::WorkshopCameraCycler;
#[cfg(windows)]
use crate::hand_view::{self, HandOverlay, HandViewModel};
use ok_assets::kwd::art::{art_resource_flag, light_flag, ArtResource, ArtResourceData, ArtResourceType, Light};
use ok_assets::kwd::catalog::{object_flag, room_flag, GameObject};
use ok_assets::kwd::catalog2::door_flag;
use ok_assets::kwd::creatures::creature_flag;
use ok_assets::kwd::terrain::terrain_flag;
use ok_assets::kwd::things::Thing;
use ok_assets::kwd::variables::MiscType;
use ok_assets::kwd::KwdFile;
use ok_game::dungeon_heart::HeartConstructionView;
use ok_game::keeper::KEEPER1_ID;
use ok_game::fullscreen_map::{FullscreenMapInput, MapLayout};
use ok_game::level_simulation::{LevelSimulation, PlayerWorldAction};
use ok_game::player_hand_input::{hand_capacity, HandEntry, HandFeedback, HandInput, HandItem, PickTarget, SlapTarget};
use ok_game::TriggerEvent;
use ok_game::tile_selection::{
    PendingTaggedTiles, SelectionColor, SelectionOutline, TileIndex, TileRect, TileSelection,
    TAG_TINT,
};
use crate::interaction_modes::{
    release_drag_selection, room_drag_tags, InteractionModes, InteractionState, InteractionTarget,
    ReleaseAction,
};
use ok_game::world::{
    has_room_walls, CreatureCondition, GameResult, WallDirection,
    WorldCreatureId, WorldDoorId, WorldObjectId, FLOOR_HEIGHT,
    OBJECT_PRISON_DOORBAR_ID, OBJECT_PRISON_DOOR_ID, TOP_HEIGHT,
};
use ok_audio::{AudioEngine, Position, Volumes};

/// `SoundState.MUSIC_TRACKS`: трек уровня -> событие категории `MUSIC`.
/// Трек 2 (событие 344) в данных отсутствует — как в Java.
const MUSIC_TRACKS: [u32; 4] = [343, 343, 344, 345];
/// `MusicLevel.SILENT`: в начале уровня музыка тихая, её поднимают бои.
const MUSIC_LEVEL_SILENT: i32 = 0;

/// Скорости из `PlayerCameraState`.
const ZOOM_SPEED: f32 = 20.0;
const MOVE_SPEED: f32 = 10.0;
const ROTATION_SPEED: f32 = 4.0;
/// `PlayerCameraState.ZOOM_MOUSE`.
const ZOOM_MOUSE: f32 = 0.08;
/// `PlayerCameraState.EDGE_SCROLL_MARGIN`.
const EDGE_SCROLL_MARGIN: f64 = 5.0;
/// Знаки edge-scroll. В Java (`PlayerCameraState:359-369`): x < margin ->
/// `move(+d, 0)`, x >= width-margin -> `move(-d, 0)`, y < margin ->
/// `move(0, -d)`, y >= height-margin -> `move(0, +d)`.
///
/// В нашем D3D9-бэкенде вектор `left` направлен в противоположную сторону
/// экрана, поэтому те же вызовы `move()` уводят панораму от курсора.
/// Подтверждено на живой игре: знаки инвертированы, чтобы курсор у края
/// двигал карту к себе.
const JAVA_SIGNS: bool = false;
const CAMERA_MODE_BLEND_TIME: f32 = 0.5;
pub(crate) const LOCAL_PLAYER: u8 = KEEPER1_ID as u8;
/// `MapViewController.TAG_OVERLAY`.
pub(crate) const TAG_BLUE: u32 = 0xff3f40ff;

/// `CursorIcon`: размер значка (32), смещение от точки клика руки
/// (`OFFSET_X`/`OFFSET_Y`) и сдвиг при невозможном действии (`NO_GO_SHIFT`).
const CURSOR_ICON_SIZE: f32 = 32.0;
const CURSOR_ICON_OFFSET_X: f32 = 82.0;
const CURSOR_ICON_OFFSET_Y: f32 = 10.0;
const CURSOR_ICON_NO_GO_SHIFT: f32 = 40.0;
/// `CursorIcon.PRICE_OFFSET_X`/`PRICE_OFFSET_Y`.
const CURSOR_PRICE_OFFSET_X: f32 = 30.0;
const CURSOR_PRICE_OFFSET_Y: f32 = 10.0;
/// `CursorIcon.DIGIT_WIDTH`/`DIGIT_HEIGHT` и разрешение GUI, от которого
/// они масштабируются (`CGuiManager::scaleSize`).
const CURSOR_DIGIT_WIDTH: f32 = 48.0;
const CURSOR_DIGIT_HEIGHT: f32 = 40.0;
const CURSOR_GUI_WIDTH: f32 = 2560.0;
const CURSOR_GUI_HEIGHT: f32 = 1920.0;
/// `KeeperHandState.spellIconNode` в (90, -32) от курсора.
const SPELL_ICON_OFFSET_X: f32 = 90.0;
const SPELL_ICON_OFFSET_Y: f32 = 32.0;
/// `MapHoverHint.DELAY`: подсказка тумана появляется через 1.5 с.
const FOG_HINT_DELAY: f32 = 1.5;
/// `hintDelay` эффекта `hint` в `GameHUD.xml`: 200 мс.
const HINT_DELAY: f32 = 0.2;

/// `CursorIcon.Icon.texture` для значка режима.
fn cursor_icon_texture(icon: CursorIconKind) -> &'static str {
    match icon {
        CursorIconKind::PlaceRoom => "I-Place_Room",
        CursorIconKind::PlaceDoor => "I-Place_Door",
        CursorIconKind::PlaceTrap => "I-Place_Trap",
        CursorIconKind::Sell => "I-Sell",
    }
}

/// Порт `InteractionSelectionHandler.getColorIndicator`: без предмета в руке
/// Java для `Type.NONE` всегда отдаёт BLUE; с предметом цвет зависит от
/// допустимости сброса на тайл (RED — невалидно).
fn selection_valid(has_hand_item: bool, target_ok: bool) -> bool {
    !has_hand_item || target_ok
}

/// Порт конструктора `TerrainDeformer`: поле собирается из terrain тайлов и
/// пинов дверей (точки двери не двигаются, чтобы рама совпадала со стеной).
fn build_deformer(world: &ok_game::World, kwd: &KwdFile) -> Deformer {
    let mut pins = DeformPins::new();
    for door in world.doors() {
        let (x, y) = door.point;
        pins.add_door(i32::from(x), i32::from(y));
    }
    // Java `MapViewController.addRoomInstances`: `PillarPlacement` ->
    // `deformer.setStraight` — точки тайлов-колонн не двигаются, чтобы
    // прямые модели колонн стыковались со стенами.
    for &(x, y) in &ceiling::pillar_tiles(world) {
        pins.add_straight(i32::from(x), i32::from(y));
    }
    let tiles = |x: i32, y: i32| -> TileShape {
        let (Ok(tx), Ok(ty)) = (u16::try_from(x), u16::try_from(y)) else {
            return TileShape::OFF_MAP;
        };
        world
            .render_terrain_id(tx, ty)
            .and_then(|id| kwd.terrain_tiles.as_ref().and_then(|tt| tt.get(&id)))
            .map(TileShape::from_terrain)
            .unwrap_or(TileShape::OFF_MAP)
    };
    Deformer::new(
        world.width as usize,
        world.height as usize,
        tiles,
        &pins,
    )
}

/// Порт `PlayerCameraControl.SPEED`: темп анимации zoom-to-point
/// (`tick += tpf * SPEED`, линейная интерполяция точки взгляда).
const TRIGGER_ZOOM_SPEED: f32 = 1.5;
/// Порт `Cinematic.getFramesPerSecond`: скорость записей свипа камеры.
const TRIGGER_PATH_FPS: f32 = 30.0;
/// Порт `HudButtonFlasher.BLINK_TIME`: смена яркого/тёмного кадра мигания.
const FLASH_BLINK_TIME: f32 = 0.5;
/// Порт `PossessionCamera.Y_ANGLE_MAX`: `dir.y` камеры вселения дальше
/// ±0.8 не уходит (поворот отбрасывается целиком).
const POSSESSION_MAX_DIR_Y: f32 = 0.8;
/// Масштаб мыши вселения, радиан на пиксель: портовое соответствие
/// среднему драгу камеры (`2 * 0.005`, см. `CursorMoved`); у Java
/// `PossessionCamera.rotate` умножает значение оси на `ROTATION_SPEED = 5`.
const POSSESSION_MOUSE_SCALE: f32 = 0.01;
/// `PossessionCameraState.TURN_ROLL_DEGREES_PER_ANALOG`: крен камеры на
/// единицу поворота при вселении.
const POSSESSION_TURN_ROLL_DEGREES: f32 = 60.0;

/// Направление движения вселённого существа на плоскости карты (x, z) —
/// порт `PossessionCameraState.computeMovementDirection` через yaw:
/// вперёд — `[sin yaw, cos yaw]`, влево — перпендикуляр `[cos yaw, -sin yaw]`
/// (та же пара, что `forward`/`left` у камеры в jME). Оси — как
/// `axisValue(positive, negative)`: противоположные клавиши гасят друг друга.
fn possession_direction(
    yaw: f32,
    forward: bool,
    backward: bool,
    left: bool,
    right: bool,
) -> [f32; 2] {
    let facing = [yaw.sin(), yaw.cos()];
    let leftward = [facing[1], -facing[0]];
    let axis = |positive: bool, negative: bool| {
        (if positive { 1.0 } else { 0.0 }) - (if negative { 1.0 } else { 0.0 })
    };
    let fwd_axis = axis(forward, backward);
    let side_axis = axis(left, right);
    let mut direction = [
        facing[0] * fwd_axis + leftward[0] * side_axis,
        facing[1] * fwd_axis + leftward[1] * side_axis,
    ];
    let len_sq = direction[0] * direction[0] + direction[1] * direction[1];
    if len_sq > 0.0 {
        let len = len_sq.sqrt();
        direction = [direction[0] / len, direction[1] / len];
    }
    direction
}

/// Скорость вселения — порт `CreatureController.setPossessedMovement`
/// (`CreatureController.java:3359-3381`): назад ×0.5
/// (`POSSESSED_BACKWARD_SPEED_FACTOR`), стрейф ×0.667
/// (`POSSESSED_STRAFE_SPEED_FACTOR`), итог ×2 (`SPEED_MULTIPLIER`).
/// `mode_speed` — скорость режима (walk/run/shuffle существа).
fn possession_speed(mode_speed: f32, direction: [f32; 2], yaw: f32) -> f32 {
    if direction[0] == 0.0 && direction[1] == 0.0 {
        return mode_speed * 2.0;
    }
    let facing = [yaw.sin(), yaw.cos()];
    let forward = direction[0] * facing[0] + direction[1] * facing[1];
    let sideways = direction[0] * facing[1] - direction[1] * facing[0];
    let fwd_factor = if forward < 0.0 { 0.5 } else { 1.0 };
    let factor = (forward * fwd_factor).powi(2) + (sideways * 0.667).powi(2);
    mode_speed * factor.sqrt() * 2.0
}

/// Направление взгляда вселения из yaw/pitch: pitch — угол вверх
/// (`dir.y = sin pitch`), yaw — в конвенции `atan2(dir.x, dir.z)`
/// (`PossessionCameraState.getFacing`).
fn possession_facing(yaw: f32, pitch: f32) -> [f32; 3] {
    let (sin_yaw, cos_yaw) = yaw.sin_cos();
    let (sin_pitch, cos_pitch) = pitch.sin_cos();
    [sin_yaw * cos_pitch, sin_pitch, cos_yaw * cos_pitch]
}

/// Оси камеры вселения `(left, up, dir)` — ортонормированный базис
/// `possession_facing`, как `PlayerCamera.place`: `left = up₀ × dir`.
fn possession_axes(yaw: f32, pitch: f32) -> ([f32; 3], [f32; 3], [f32; 3]) {
    let dir = possession_facing(yaw, pitch);
    let cross = |a: [f32; 3], b: [f32; 3]| {
        [
            a[1] * b[2] - a[2] * b[1],
            a[2] * b[0] - a[0] * b[2],
            a[0] * b[1] - a[1] * b[0],
        ]
    };
    let normalize = |v: [f32; 3]| {
        let len = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
        if len > 0.0 { [v[0] / len, v[1] / len, v[2] / len] } else { v }
    };
    let left = normalize(cross([0.0, 1.0, 0.0], dir));
    let up = cross(dir, left);
    (left, up, dir)
}

/// Полосы widescreen (`GameHUD.xml`, экран `cinematic`): верхняя и нижняя
/// панели по 12% высоты окна.
fn widescreen_bars(width: f32, height: f32) -> [[f32; 4]; 2] {
    let bar = height * 0.12;
    [[0.0, 0.0, width, bar], [0.0, height - bar, width, bar]]
}

/// Запись свипа камеры для `FOLLOW_CAMERA_PATH` (`EnginePath{path}.KCS`).
#[derive(Debug, Clone, Copy)]
struct CameraPathPoint {
    eye: [f32; 3],
    rotation: crate::player_camera::Quat,
    fov: f32,
}

/// Анимация камеры от триггеров (`PlayerCameraState` + его контролы).
enum TriggerCameraAnim {
    /// Порт `PlayerCameraControl`: линейный переход точки взгляда.
    Pan {
        from: [f32; 2],
        to: [f32; 2],
        tick: f32,
        transition: bool,
        cinematic_fallback: bool,
    },
    /// Порт `Cinematic` (`doTransition`): свип по записям KCS от AP;
    /// по окончании Java применяет последнюю запись и восстанавливает
    /// сохранённую камеру (`cameraRestore`) и выключает widescreen.
    Path {
        points: Vec<CameraPathPoint>,
        rail: crate::cinematic_rail::Rail,
        elapsed: f32,
        stored: PlayerCamera,
    },
}

/// Java PlayerCameraState's container updates separate look-at and rotation
/// controls in insertion order, independently of the cutscene sweep.
enum ScriptCameraControl {
    Pan { from: [f32; 2], to: [f32; 2], tick: f32 },
    Rotate { radians_per_second: f32, remaining: f32 },
}

fn update_script_camera_controls(
    controls: &mut Vec<ScriptCameraControl>, camera: &mut PlayerCamera, dt: f32,
) {
    controls.retain_mut(|control| match control {
        ScriptCameraControl::Pan { from, to, tick } => {
            if *tick > 1.0 {
                return false;
            }
            camera.set_look_at(std::array::from_fn(|axis| {
                from[axis] + (to[axis] - from[axis]) * *tick
            }));
            *tick += dt * TRIGGER_ZOOM_SPEED;
            true
        }
        ScriptCameraControl::Rotate { radians_per_second, remaining } => {
            if *remaining <= 0.0 {
                return false;
            }
            camera.rotate_around(*radians_per_second * dt);
            *remaining -= dt;
            true
        }
    });
}

/// PlayerState.setWideScreen disables PlayerInteractionState, not only the cursor.
fn cinematic_blocks_hand(widescreen: bool, anim: Option<&TriggerCameraAnim>) -> bool {
    widescreen || matches!(anim, Some(TriggerCameraAnim::Path { .. })
        | Some(TriggerCameraAnim::Pan { cinematic_fallback: true, .. }))
}

/// Keep all ordinary camera entry points behind the same modal gate.
#[derive(Default)]
struct GameplayInputScope {
    paused: bool,
    map_open: bool,
    cinematic: bool,
    possessing: bool,
    hud_hidden: bool,
    console_open: bool,
}

impl GameplayInputScope {
    fn camera(&self) -> bool {
        !self.paused && !self.map_open && !self.cinematic && !self.possessing
            && !self.console_open
    }

    fn regular_hud(&self) -> bool {
        self.camera() && !self.hud_hidden
    }

    fn toggle_pause(&self) -> bool {
        !self.map_open && !self.console_open && (self.paused || self.regular_hud())
    }
}

/// Both the mouse and keyboard close paths restore north. Only a valid
/// clicked tile moves the camera's point of interest.
fn apply_fullscreen_map_input(camera: &mut PlayerCamera, input: FullscreenMapInput) {
    if let FullscreenMapInput::CloseTo { x, y } = input {
        camera.set_look_at([x as f32 + 0.5, y as f32 + 0.5]);
    }
    if !matches!(input, FullscreenMapInput::None) {
        camera.reset_yaw_to_north();
    }
}

/// Finish an actual cinematic without consuming ordinary camera pans.
fn skip_trigger_cinematic(
    animation: &mut Option<TriggerCameraAnim>,
    camera: &mut PlayerCamera,
    widescreen: &mut bool,
) -> bool {
    match animation.take() {
        Some(TriggerCameraAnim::Path { stored, .. }) => *camera = stored,
        Some(TriggerCameraAnim::Pan { to, cinematic_fallback: true, .. }) => {
            camera.set_look_at(to);
        }
        other => {
            *animation = other;
            return false;
        }
    }
    *widescreen = false;
    true
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum PossessionAction {
    #[default]
    Melee,
    Spell1,
    Spell2,
    Spell3,
    Ability1,
    Ability2,
    Group,
}

impl PossessionAction {
    fn from_key(key: PhysicalKey) -> Option<Self> {
        Some(match key {
            PhysicalKey::Code(KeyCode::Digit1) => Self::Melee,
            PhysicalKey::Code(KeyCode::Digit2) => Self::Spell1,
            PhysicalKey::Code(KeyCode::Digit3) => Self::Spell2,
            PhysicalKey::Code(KeyCode::Digit4) => Self::Spell3,
            PhysicalKey::Code(KeyCode::Digit5) => Self::Ability1,
            PhysicalKey::Code(KeyCode::Digit6) => Self::Ability2,
            PhysicalKey::Code(KeyCode::Digit7) => Self::Group,
            _ => return None,
        })
    }

    /// Java only dispatches melee, but always dispatches the release to
    /// clear a held attack even if a different action was selected meanwhile.
    fn focus_id(self) -> &'static str {
        match self {
            Self::Melee => "creature-melee",
            Self::Spell1 => "creature-spell_1",
            Self::Spell2 => "creature-spell_2",
            Self::Spell3 => "creature-spell_3",
            Self::Ability1 => "creature-ability_1",
            Self::Ability2 => "creature-ability_2",
            Self::Group => "creature-group",
        }
    }

    fn melee_input(self, pressed: bool) -> Option<bool> {
        (!pressed || self == Self::Melee).then_some(pressed)
    }
}

fn apply_possession_orientation(camera: &mut PlayerCamera, yaw: f32, pitch: f32, roll: f32) {
    let (left, up, dir) = possession_axes(yaw, pitch);
    camera.left = left;
    camera.up = up;
    camera.dir = dir;
    // These axes were just reconstructed from yaw/pitch, unlike Java's
    // retained quaternion. Apply the whole current roll, not its delta.
    camera.roll_free(roll);
    camera.set_possession_fov();
}

/// Состояние камеры вселения: yaw/pitch хранителя (Java
/// `PossessionCamera`), позиция следует за существом каждый кадр.
#[derive(Debug, Clone, Copy)]
struct PossessionView {
    yaw: f32,
    pitch: f32,
    /// Покачивание головы и крен (`PossessionWalkCycle`).
    walk_cycle: PossessionWalkCycle,
}

impl PossessionView {
    /// Raw deltas are independent of the system pointer / viewport edges.
    fn apply_mouse_delta(&mut self, dx: f64, dy: f64, settings: &CameraSettings) {
        if !dx.is_finite() || !dy.is_finite() {
            return;
        }
        let scale = POSSESSION_MOUSE_SCALE * settings.mouse_sensitivity;
        let yaw = -(dx as f32) * scale;
        self.yaw += yaw;
        self.walk_cycle.add_turn_roll(yaw * POSSESSION_TURN_ROLL_DEGREES);
        let pitch = (dy as f32) * scale;
        let max_pitch = POSSESSION_MAX_DIR_Y.asin();
        self.pitch = (self.pitch + if settings.mouse_invert { pitch } else { -pitch })
            .clamp(-max_pitch, max_pitch);
    }
}

/// PossessionCameraControl flies for two seconds; positions are linear and
/// orientation takes the shortest quaternion arc.
#[derive(Clone, Copy)]
struct PossessionFlight {
    from_eye: [f32; 3],
    to_eye: [f32; 3],
    from_rotation: crate::player_camera::Quat,
    to_rotation: crate::player_camera::Quat,
    elapsed: f32,
}

impl PossessionFlight {
    fn new(from: &PlayerCamera, to: &PlayerCamera) -> Self {
        Self {
            from_eye: from.eye,
            to_eye: to.eye,
            from_rotation: crate::player_camera::Quat::from_axes(from.left, from.up, from.dir),
            to_rotation: crate::player_camera::Quat::from_axes(to.left, to.up, to.dir),
            elapsed: 0.0,
        }
    }

    fn advance(&mut self, dt: f32, camera: &mut PlayerCamera) -> bool {
        self.elapsed += dt.max(0.0);
        let t = (self.elapsed * 0.5).min(1.0);
        camera.eye = std::array::from_fn(|i| self.from_eye[i] + (self.to_eye[i] - self.from_eye[i]) * t);
        [camera.left, camera.up, camera.dir] = self.from_rotation.slerp(self.to_rotation, t).axes();
        t == 1.0
    }
}

fn configured_key(progress: &crate::campaign::CampaignProgress, name: &str, fallback: KeyCode) -> KeyCode {
    progress.get(name).and_then(|s| s.parse::<u16>().ok())
        .and_then(lwjgl_key_code).unwrap_or(fallback)
}

#[derive(Clone, Copy)]
struct ViewKeyBindings {
    movement: [KeyCode; 4],
    zoom: [KeyCode; 2],
    rotate: [KeyCode; 2],
    yaw: [KeyCode; 2],
    pitch: [KeyCode; 2],
    roll: [KeyCode; 2],
    modes: [KeyCode; 3],
    map: KeyCode,
    pause: KeyCode,
    next_battle: KeyCode,
}

impl ViewKeyBindings {
    fn load(progress: &crate::campaign::CampaignProgress) -> Self {
        use KeyCode::*;
        let key = |name, fallback| configured_key(progress, name, fallback);
        Self {
            movement: [key("CameraUp", KeyW), key("CameraDown", KeyS),
                key("CameraLeft", KeyA), key("CameraRight", KeyD)],
            zoom: [key("CameraZoomIn", KeyW), key("CameraZoomOut", KeyS)],
            rotate: [key("CameraRotateLeft", KeyA), key("CameraRotateRight", KeyD)],
            yaw: [key("YawCameraLeft", PageUp), key("YawCameraRight", PageDown)],
            pitch: [key("PitchCameraUp", Home), key("PitchCameraDown", End)],
            roll: [key("RollCameraLeft", Insert), key("RollCameraRight", Delete)],
            modes: [key("IsometricCamera", F1), key("TopDownCamera", F2), key("ObliqueCamera", F3)],
            map: key("Map", KeyM),
            pause: key("PauseOrOptions", Escape),
            next_battle: key("ZoomToNextFight", KeyF),
        }
    }

    fn mode(&self, key: KeyCode) -> Option<u16> {
        [camera_mode::GAME, camera_mode::OVERHEAD, camera_mode::FAR].into_iter()
            .zip(self.modes).find_map(|(mode, binding)| (binding == key).then_some(mode))
    }

    fn update(&self, camera: &mut PlayerCamera, pressed: &HashSet<PhysicalKey>, dt: f32, scroll: f32) {
        use KeyCode::*;
        let key = |code| pressed.contains(&PhysicalKey::Code(code));
        let ctrl = key(ControlLeft) || key(ControlRight);
        let other_modifier = key(ShiftLeft) || key(ShiftRight) || key(AltLeft) || key(AltRight);
        let rotation = dt * ROTATION_SPEED;
        let zoom = dt * ZOOM_SPEED;

        // Fixed Java mappings coexist with the configurable profile mappings.
        if key(Home) {
            if ctrl { camera.pitch_around(rotation); } else { camera.zoom(zoom); }
        }
        if key(End) {
            if ctrl { camera.pitch_around(-rotation); } else { camera.zoom(-zoom); }
        }
        if key(Delete) {
            if ctrl { camera.roll_free(-rotation); } else { camera.rotate_around(-rotation); }
        }
        if key(PageDown) {
            if ctrl { camera.roll_free(rotation); } else { camera.rotate_around(rotation); }
        }

        if ctrl {
            for (i, direction) in [-1.0, 1.0].into_iter().enumerate() {
                // Java avoids applying these three remaps twice with fixed keys.
                let remapped = |code| !matches!(code, Home | End | Delete | PageDown) && key(code);
                if key(self.zoom[i]) { camera.zoom(-direction * zoom); }
                if key(self.rotate[i]) { camera.rotate_around(direction * rotation); }
                if remapped(self.yaw[i]) { camera.rotate_around(direction * rotation); }
                if remapped(self.pitch[i]) { camera.pitch(direction * rotation); }
                if remapped(self.roll[i]) { camera.roll(direction * rotation); }
            }
        } else if !other_modifier {
            let [up, down, left, right] = self.movement.map(key);
            let step = dt * MOVE_SPEED * scroll;
            // Screen directions are inverted against jME's left axis.
            move_camera_axes(camera,
                (i32::from(right) - i32::from(left)) as f32 * step,
                (i32::from(down) - i32::from(up)) as f32 * step);
        }
    }
}

/// Java Settings persists LWJGL 2/JME key numbers, not Winit discriminants
/// or text typed on the current keyboard layout.
fn lwjgl_key_code(value: u16) -> Option<KeyCode> {
    use KeyCode::*;
    Some(match value {
        1 => Escape, 2..=11 => [Digit1, Digit2, Digit3, Digit4, Digit5, Digit6, Digit7, Digit8, Digit9, Digit0][(value - 2) as usize],
        12 => Minus, 13 => Equal, 14 => Backspace, 15 => Tab,
        16..=25 => [KeyQ, KeyW, KeyE, KeyR, KeyT, KeyY, KeyU, KeyI, KeyO, KeyP][(value - 16) as usize],
        26 => BracketLeft, 27 => BracketRight, 28 => Enter, 29 => ControlLeft,
        30..=38 => [KeyA, KeyS, KeyD, KeyF, KeyG, KeyH, KeyJ, KeyK, KeyL][(value - 30) as usize],
        39 => Semicolon, 40 => Quote, 41 => Backquote, 42 => ShiftLeft, 43 => Backslash,
        44..=50 => [KeyZ, KeyX, KeyC, KeyV, KeyB, KeyN, KeyM][(value - 44) as usize],
        51 => Comma, 52 => Period, 53 => Slash, 54 => ShiftRight, 55 => NumpadMultiply,
        56 => AltLeft, 57 => Space, 58 => CapsLock,
        59..=68 => [F1, F2, F3, F4, F5, F6, F7, F8, F9, F10][(value - 59) as usize],
        71 => Numpad7, 72 => Numpad8, 73 => Numpad9, 74 => NumpadSubtract,
        75 => Numpad4, 76 => Numpad5, 77 => Numpad6, 78 => NumpadAdd,
        79 => Numpad1, 80 => Numpad2, 81 => Numpad3, 82 => Numpad0, 83 => NumpadDecimal,
        87 => F11, 88 => F12, 156 => NumpadEnter, 157 => ControlRight, 181 => NumpadDivide,
        184 => AltRight, 199 => Home, 200 => ArrowUp, 201 => PageUp, 203 => ArrowLeft,
        205 => ArrowRight, 207 => End, 208 => ArrowDown, 209 => PageDown,
        210 => Insert, 211 => Delete, _ => return None,
    })
}

/// Worlds report an active possession by movement component and owner/keeper flag.
fn possessed_creature(world: &ok_game::World) -> Option<WorldCreatureId> {
    possessed_creature_for(world, LOCAL_PLAYER)
}

pub(crate) fn possessed_creature_for(world: &ok_game::World, viewer: u8) -> Option<WorldCreatureId> {
    let local_possessing = world.keeper(viewer).is_some_and(|keeper| keeper.is_possession());
    world.creatures().find_map(|(id, creature)| {
        (creature.possessed_movement().is_some() && (local_possessing || creature.owner_id == viewer))
            .then_some(id)
    })
}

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
#[allow(dead_code)] // Проверяется тестом D1; в сбросе используется `restore_top`.
fn hand_after_drop<T>(object: T, dropped: bool) -> Option<T> {
    if dropped {
        None
    } else {
        Some(object)
    }
}

/// The visible object changes even when two consecutive held chickens
/// share the same catalog art; stack depth keeps those clips independent.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum HeldClip {
    Creature(WorldCreatureId),
    Object { kind: u8, serial: u64 },
}

trait HandItemView {
    fn queue_icon<'a>(&self, world: &ok_game::World, kwd: &'a KwdFile) -> Option<&'a str>;
    fn in_hand_cursor(&self) -> CursorKind;
}

impl HandItemView for HandItem {
    fn queue_icon<'a>(&self, world: &ok_game::World, kwd: &'a KwdFile) -> Option<&'a str> {
        let art = match self {
            Self::Creature(id) => {
                let creature = world.creature(*id)?;
                kwd.creatures.as_ref()?.get(&creature.creature_id)?.icon1_resource.as_ref()
            }
            Self::Object(object) => kwd.objects.as_ref()?.get(&object.object_id)?.gui_icon_resource.as_ref(),
        }?;
        Some(art.name.as_str())
    }

    /// `EntityViewControl.getInHandCursor` / `ObjectViewControl:239-244`.
    fn in_hand_cursor(&self) -> CursorKind {
        match self {
            Self::Creature(_) => CursorKind::HoldThing,
            Self::Object(object) => object_in_hand_cursor(object.loose_gold.is_some()),
        }
    }
}

/// `ObjectViewControl:239-244`: золото → HOLD_GOLD, иначе HOLD_THING.
fn object_in_hand_cursor(is_gold: bool) -> CursorKind {
    if is_gold {
        CursorKind::HoldGold
    } else {
        CursorKind::HoldThing
    }
}

/// Java PlayerInteractionState.onLeftMouseButtonPressed: the view-interact
/// branch consumes an LMB without issuing GameWorldController.interact.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum LeftHandAction { Pickup, ConsumeView, StartSelection }

fn left_hand_action(pickable: bool, full: bool, interactable: bool) -> LeftHandAction {
    if pickable && !full { LeftHandAction::Pickup }
    else if interactable { LeftHandAction::ConsumeView }
    else { LeftHandAction::StartSelection }
}

/// InteractionSelectionHandler.isVisible on a map tile. Starting a drag
/// from an ordinary floor with an empty hand is not an original action.
fn hand_selection_visible(mode: InteractionKind, has_held: bool, taggable: bool, active: bool) -> bool {
    taggable || active || match mode {
        InteractionKind::None => has_held,
        InteractionKind::Room | InteractionKind::Sell | InteractionKind::Door | InteractionKind::Trap => true,
        _ => false,
    }
}

/// Стек руки хранителя — порт `PlayerHandControl`.
///
/// Новый предмет кладётся наверх (index 0), сброс берёт верхний: LIFO, как
/// `PlayerHandControl.push`/`pop`. `KeeperHandState.updateHand` сортирует по
/// `InHand.index` (`maxCount - count`), поэтому верхний в стеке и есть
/// `queue.get(0)` у `getItem()`.
#[cfg(test)]
#[derive(Debug)]
struct HandStack<T> {
    /// index 0 — следующий на сброс (верх стека).
    items: Vec<T>,
}

#[cfg(test)]
impl<T> Default for HandStack<T> {
    fn default() -> Self {
        Self { items: Vec::new() }
    }
}

#[cfg(test)]
impl<T> HandStack<T> {
    #[allow(dead_code)] // Часть контракта стека, как у коллекции.
    fn len(&self) -> usize {
        self.items.len()
    }

    #[allow(dead_code)] // Часть контракта стека, как у коллекции.
    fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    /// `KeeperHandState.isFull`: `queue.size() == maxQueueSize`.
    fn is_full(&self, max: usize) -> bool {
        self.items.len() >= max
    }

    fn top(&self) -> Option<&T> {
        self.items.first()
    }

    /// `push`: `false`, если рука уже полна (`isFull` в Java не даёт класть).
    fn push(&mut self, item: T, max: usize) -> bool {
        if self.is_full(max) {
            return false;
        }
        self.items.insert(0, item);
        true
    }

    /// Вернуть неудачно сброшенный предмет наверх.
    fn restore_top(&mut self, item: T) {
        self.items.insert(0, item);
    }

    /// Reserve capacity before running a world mutation. HUD pickup and
    /// direct pickup both use this path, so overflow cannot strand an entity.
    fn try_pick_with(&mut self, max: usize, pick: impl FnOnce() -> Option<T>) -> bool {
        if self.is_full(max) {
            return false;
        }
        pick().is_some_and(|item| self.push(item, max))
    }

    /// Pop the most recently picked-up item.
    fn take_top(&mut self) -> Option<T> {
        if self.items.is_empty() {
            None
        } else {
            Some(self.items.remove(0))
        }
    }
}

/// Сущность под курсором — порт `interactiveControl` из
/// `PlayerInteractionState.updateInteractiveObjectOnCursor`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum HoverTarget {
    Creature(WorldCreatureId),
    Object(WorldObjectId),
    StoredGold { room: u32, tile: (u16, u16) },
    Door(WorldDoorId),
    Trap(usize),
}

/// Приложение мира.
#[cfg(windows)]
struct App {
    kwd: Arc<KwdFile>,
    dk2_root: std::path::PathBuf,
    textures: Option<TextureCache>,
    /// Оригинальный HUD из `GameHUD.xml`; `None` — старый `hud_vertices`.
    hud_assets: Option<HudAssets>,
    /// Видимость подвижных панелей HUD (правила `PlayerScreenController`).
    hud_state: HudUiState,
    /// Живая миникарта (`MinimapPanelState`): растр + throttle 0.15 с.
    minimap: Option<crate::minimap::LiveMinimap>,
    minimap_view: Option<(f32, [(f32, f32); 4])>,
    /// `MapColours.png`/`Map-BG.png` недоступны — не пытаться снова.
    minimap_failed: bool,
    /// ЛКМ зажата на панели миникарты: drag-scroll камеры курсором
    /// (порт `MinimapPanelState.leftButtonDown`).
    minimap_drag: bool,
    meshes: Option<std::cell::RefCell<MeshCache>>,
    renderer: Option<d3d9::Renderer>,
    window: Option<Window>,
    /// Звук игры: `None`, если архив/устройство недоступны (игра без звука).
    audio: Option<AudioEngine>,
    scene: Option<Scene>,
    /// Static geometry is the prefix of `scene`; never keep a second vertex buffer on the CPU.
    static_scene: StaticSceneStamp,
    torch_layout: torch::TorchLayout,
    /// Фаза `DungeonHeartConstruction`, для которой построен кеш.
    static_phase: (bool, bool),
    /// Порт `PlayerCamera` с пресетом GAME из уровня.
    camera: PlayerCamera,
    /// Порт настроек `PlayerCameraState` (`Settings.java`): чувствительность,
    /// инверсия, скорость прокрутки. Пока нет UI настроек — дефолты Java.
    camera_settings: CameraSettings,
    pressed: HashSet<PhysicalKey>,
    cursor: Option<PhysicalPosition<f64>>,
    /// Полноэкранная карта (`FullscreenMapState`): открыта ли и куда закрылась.
    fullscreen_map: ok_game::fullscreen_map::FullscreenMapState,
    /// Рука-курсор из `Data/Sprite.WAD` (ленивая загрузка PNG).
    cursors: CursorManager,
    tag_drag: TagDrag,
    /// Активное выделение тегов (ЛКМ зажата). Порт
    /// `selectionHandler.isActive()` для выбора `HOLD_PICKAXE_TAGGING`
    /// (`PlayerInteractionState:662-663`).
    tagging: bool,
    /// Pending-метки тумана (`FogOfWarController.markPendingTagged`): тайлы,
    /// которые должны выглядеть tagged до раскрытия их настоящего terrain.
    pending_tagged: PendingTaggedTiles,
    /// Средняя кнопка мыши: вращение/наклон камеры (`PlayerCameraState`).
    middle_drag: bool,
    /// Одноразовая реакция руки (Slap/Drop*): тип и время старта.
    reaction: Option<(CursorKind, Instant)>,
    hand_animation: Option<(HeldClip, Instant)>,
    start: Instant,
    shot: Option<(String, f32)>,
    shot_taken: bool,
    /// Отладка: смотреть в заданный тайл вместо стартовой камеры уровня.
    look: Option<[f32; 2]>,
    /// Отладка: абсолютная высота камеры (приближение).
    zoom: Option<f32>,
    last_frame: Instant,
    /// Allocated only in an explicit OK_PROFILE run.
    profile: Option<FrameProfile>,
    world: Option<ok_game::World>,
    simulation: Option<LevelSimulation>,
    creature_views: CreatureViews,
    /// R1: ambient-карта тайлов и запечённые источники статики.
    ambient: AmbientGrid,
    /// Статические источники (террейн/факелы/порталы).
    static_lights: LightField,
    /// Снимок статики + сущностей для запекания в статичную геометрию.
    baked_lights: LightField,
    static_relight: StaticRelight,
    cursor_light_in_scene: bool,
    /// Время анимаций (секунды от запуска) для Anim-мешей.
    anim_time: f32,
    shot_subtick: f32,
    /// Порт `DungeonHeartConstruction` — видимость плага, шагов и арок.
    heart_visibility: HeartConstructionView,
    /// Симуляция эффектов (`Effects.kwd`/`EffectElements.kwd`): частицы
    /// рисуются в Dynamic-части сцены.
    effects: EffectSystem,
    shot_trails: HashMap<u64, u64>,
    /// Поле деформации рельефа (`deform::Deformer`): вершины сцены и контур.
    deformer: Option<Deformer>,
    /// Кэш статического освещения динамических вершин (см. `StaticLightCache`).
    light_cache: StaticLightCache,
    /// Порт `MapViewController.ceilingVisible`: тоггл показа потолка,
    /// изначально выключен (`PlayerMapViewState:191`), включается при
    /// вселении существа (`PlayerState:215`).
    ceiling_visible: bool,
    ceiling_batches: Vec<ceiling::CeilingBatch>,
    /// Порт `InteractionState.type` (`PlayerInteractionState`): в режиме
    /// ROOM курсорный свет скрыт (`updateCursorLight`).
    interaction_kind: InteractionKind,
    /// Порт `InteractionState.itemId`: комната/дверь/ловушка/заклинание.
    interaction_item: i32,
    startup_error: Option<String>,
    result_publication: ResultPublication,
    next_result_retry: Instant,
    /// Итог показан экраном `EndGameState`: мир стоит, пока игрок не
    /// подтвердит (выход окна).
    end_game: Option<GameResult>,
    /// Порт `GameEventSoundPlayer`: звуки событий и дверей (R...).
    game_sounds: GameSoundPlayer,
    activity_sound: crate::activity_sound::ActivitySound,
    /// Анимация камеры от триггерных событий (zoom/rotate/path).
    trigger_camera: Option<TriggerCameraAnim>,
    script_camera_controls: Vec<ScriptCameraControl>,
    /// Порт `PlayerState.setWideScreen`: letterbox-полосы `cinematic`.
    widescreen: bool,
    /// Порт `HudButtonFlasher.remaining`: ключ кнопки -> осталось секунд
    /// (`f32::INFINITY` — до явной остановки, как `value == 0` у Java).
    flashing_buttons: HashMap<HudFlashTarget, f32>,
    /// Фаза мигания кнопок (`HudButtonFlasher.blinkTime`).
    flash_blink_time: f32,
    tile_flash_time: f32,
    /// Nifty resynchronizes unread icons every time a new message arrives.
    message_blink_started_ms: u64,
    /// Камера вселения активного существа (`PossessionCameraState`);
    /// `None`, пока локальный хранитель никого не вселился.
    possession_view: Option<PossessionView>,
    /// Вселённое существо прошлого кадра (переходы вход/выход).
    possession_target: Option<WorldCreatureId>,
    possession_action: PossessionAction,
    possession_flight: Option<PossessionFlight>,
    possession_mouse_captured: bool,
    possession_keys: [KeyCode; 6],
    hud_hidden: bool,
    hand_voice_deadlines: HashMap<WorldCreatureId, Instant>,
    /// Последняя позиция вселённого существа (точка возврата камеры).
    possession_last_position: [f32; 2],
    /// Словарь уровня `${level.N}` (`Interface/Texts/<LEVELn>.str`).
    level_texts: LevelTexts,
    mentor_texts: LevelTexts,
    narration: NarrationQueue,
    objectives: Vec<String>,
    /// Основной бандл `Interface/Texts/Text.str` для подсказок под курсором.
    main_texts: MainTexts,
    /// Элемент HUD с подсказкой, над которым курсор был в прошлом кадре:
    /// `onEndHover` очищает панель `tooltip` при уходе с него.
    hovered_hint: bool,
    /// Музыка дискотек Казино (`DiscoViewState`).
    disco_view: DiscoView,
    /// Мерцание факелов и пульсация порталов (`LightModulators`).
    light_state: LightState,
    /// Уровень музыки уровня (`MusicLevel` + `MusicLevelState`).
    music_level: ok_audio::music::MusicLevel,
    /// Выбор следующего существа по типу для кликов по карточкам
    /// (`CreatureCardManager.EventListener.selectionIndices`).
    hud_creature_selection: std::collections::HashMap<i16, usize>,
    /// Следующая битва для клика по вкладке боя (`PlayerScreenController.
    /// battleIndex`).
    battle_index: usize,
    /// Атмосфера уровня (`AmbienceDriver`): кровати комнат/местности,
    /// one-shot atmos, треск факела.
    ambience: Option<ok_audio::ambience::AmbienceDriver>,
    /// Кэш скана 11x11 вокруг слушателя (`AmbienceState.scan`):
    /// (тайл, время скана мс, категории тайлов, ближайший факел).
    ambience_scan: Option<(
        (i32, i32),
        u64,
        Vec<Option<String>>,
        Option<Position>,
    )>,
    /// Громкости каналов из настроек пользователя (`Main.applySoundSettings`).
    settings_volumes: Volumes,
    /// `Setting.USE_CURSORS`: свои курсоры DK2 из WAD или системный.
    settings_use_cursors: bool,
    /// Настройки пользователя: страница звука меню паузы читает их и
    /// пишет через `applySound` (`PauseMenuSettings`).
    menu_settings: crate::menu::MenuSettings,
    pending_display: crate::menu::DisplaySettings,
    pending_output: ok_audio::mixer::OutputMode,
    view_keys: ViewKeyBindings,
    /// Время прошлого кадра (нужно пересборке сцены без аргумента `dt`).
    last_dt: f32,
    /// Навигация камеры по своим дверям/ловушкам Мастерской.
    workshop_cycler: WorkshopCameraCycler,
    /// Страница меню паузы (`pauseMenuNavigate`).
    pause_menu: PauseMenu,
    /// Тянемый слайдер меню паузы: индекс строки или `None`.
    pause_slider_drag: Option<usize>,
    /// Меню паузы попросило закрыть окно (выход из игры).
    quit_requested: bool,
    /// `MapHoverHint` тумана: сколько секунд курсор на неисследованном тайле
    /// (через 1.5 с рядом с рукой появляется текст 348).
    fog_hint_elapsed: f32,
    /// Время последних брызг подставки колеса пыток: в Java `splashTrough`
    /// срабатывает раз в секунду (`TortureWheelSpinControl.lastSecond`).
    last_trough_splash: f64,
    /// `hint`-эффект Nifty: элемент HUD под курсором и время наведения
    /// (текст показывается через `hintDelay` 200 мс).
    hint_target: Option<crate::hud::TooltipTarget>,
    hint_elapsed: f32,
    /// `MapTileEffectTracker`: переходы тайлов для одноразовых эффектов.
    tile_effects: Option<MapTileEffectTracker>,
    /// Отладочный режим (`Main.isDebug`, `OK_DEBUG`): консоль F11.
    debug: bool,
    /// Консоль читов (F11, `ConsoleState`).
    console: ok_game::cheat_console::ConsoleState,
    /// Набор чита фразами (`CheatState`).
    cheat_typing: ok_game::cheat_console::CheatTyping,
    /// Режим набора чита открыт (Ctrl+Alt+C).
    cheat_mode: bool,
    /// Применённый множитель громкости музыки уровня (чтобы не слать
    /// `set_volumes` каждый кадр).
    applied_music_factor: f32,
    /// Очередь иконок сообщений (`#systemMessages`).
    system_messages: Vec<SystemMessage>,
    /// Открытое окно сообщения (`messageBox`); `None` — скрыто.
    message_box: Option<MessageBox>,
    /// Текст субтитра cinematic-экрана (`speechText`).
    cinematic_text: String,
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
    /// Число вершин статического префикса. При `ScenePart::Full` — 0
    /// (грузить всё), у статической части — все её вершины. Рендер копирует
    /// в D3D9 только хвост `[static_vertex_count..]`, когда статика не
    /// менялась.
    pub static_vertex_count: usize,
}

/// Metadata for the static prefix installed in the live scene. A missing
/// stamp means invalidated; an empty/not-flashing map is still a valid cache.
#[derive(Default)]
struct StaticSceneStamp {
    flashes: Option<bool>,
}

impl StaticSceneStamp {
    fn invalidate(&mut self) {
        self.flashes = None;
    }

    fn install(&mut self, scene: Scene, live: &mut Option<Scene>) {
        self.flashes = Some(scene.batches.iter().any(|batch| batch.flash_phase.is_some()));
        *live = Some(scene);
    }
}

/// Число вершин статического префикса для части сцены: у Static — все,
/// у Dynamic — только хвост, у Full — 0 (грузить всё).
fn static_prefix_len(part: ScenePart, total: usize) -> usize {
    match part {
        ScenePart::Static => total,
        ScenePart::Full | ScenePart::Dynamic => 0,
    }
}


/// A static mesh is not necessarily a static world object: crates get
/// picked up, hauled and restacked independently of terrain invalidation.
fn object_in_scene_part(part: ScenePart, catalog_flags: u32, dynamic: bool) -> bool {
    let dynamic = dynamic || catalog_flags & object_flag::OBJECT_TYPE_CRATE != 0;
    match part {
        ScenePart::Static => !dynamic,
        ScenePart::Dynamic => dynamic,
        ScenePart::Full => true,
    }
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
    /// Выделенный/помеченный тайл: аддитивный `TAG_OVERLAY` (TFACTOR).
    pub(crate) tagged: bool,
    /// Java model hover uses the flash tint, not the blue terrain tag.
    pub(crate) model_highlight: bool,
    /// Alternate materials for a scripted flash without rebuilding the mesh.
    pub(crate) flash_phase: Option<bool>,
    /// Готовая текстура (UnitFlower) — сцену не освещать.
    pub(crate) unlit: bool,
    /// Билборд поверх мира: `D3DRS_ZENABLE = FALSE` (UnitFlower).
    pub(crate) no_depth_test: bool,
}

/// Порядок отрисовки батчей для jME-очередей: непрозрачные — как в сцене,
/// затем `RenderQueue.Bucket.Transparent` far-to-near (R18).
pub(crate) fn batch_draw_order(batches: &[SceneBatch], eye: [f32; 3]) -> Vec<usize> {
    let dist_sq = |p: [f32; 3]| {
        let d = [p[0] - eye[0], p[1] - eye[1], p[2] - eye[2]];
        d[0] * d[0] + d[1] * d[1] + d[2] * d[2]
    };
    let mut opaque = Vec::with_capacity(batches.len());
    let mut transparent = Vec::new();
    for (index, batch) in batches.iter().enumerate().filter(|(_, b)| b.count > 0) {
        if batch.alpha_blend {
            transparent.push((index, dist_sq(batch.center)));
        } else {
            opaque.push(index);
        }
    }
    // Sort only transparent batches and compute distance once per batch.
    // Break exact ties by input index, preserving the previous stable order.
    transparent.sort_unstable_by(|a, b| b.1.total_cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    opaque.extend(transparent.into_iter().map(|(index, _)| index));
    opaque
}

/// Как применяется изгиб рельефа к группе вершин.
///
/// Java деформирует только terrain top/side, полы/стены комнат и дно
/// водоёмов; у поверхности воды/лавы двигаются лишь X/Z
/// (`Water.createMesh`). Существа, объекты, двери, ловушки, цветы и частицы
/// через `TerrainDeformer` не проходят.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum DeformKind {
    /// Геометрия не деформируется.
    None,
    /// Полная 3D-деформация позиции вершины.
    Full,
    /// Поверхность воды/лавы: поле на `FLOOR_Y`, меняются только X/Z.
    SurfaceXz,
}

/// Группа вершин до упаковки в батчи.
struct SceneGroup {
    texture: Option<String>,
    alpha_blend: bool,
    alpha_additive: bool,
    double_sided: bool,
    /// Выделенный/помеченный тайл: к освещённому цвету добавляется
    /// `TAG_BASE`, а в рендере — аддитивный `TAG_OVERLAY`.
    tagged: bool,
    model_highlight: bool,
    flash_phase: Option<bool>,
    /// Геометрия со своей готовой текстурой (UnitFlower) — сцену не освещать.
    unlit: bool,
    /// Билборд поверх мира (UnitFlower): `setDepthTest(false)` в Java.
    no_depth_test: bool,
    deform: DeformKind,
    vertices: Vec<Vertex>,
}

/// Обычная группа сцены.
#[allow(clippy::too_many_arguments)]
fn scene_group(
    texture: Option<String>,
    alpha_blend: bool,
    alpha_additive: bool,
    double_sided: bool,
    tagged: bool,
    unlit: bool,
    no_depth_test: bool,
    deform: DeformKind,
) -> SceneGroup {
    SceneGroup {
        texture,
        alpha_blend,
        alpha_additive,
        double_sided,
        tagged,
        model_highlight: false,
        flash_phase: None,
        unlit,
        no_depth_test,
        deform,
        vertices: Vec::new(),
    }
}

type BatchKey = (
    String,
    bool,
    bool,
    bool,
    bool,
    bool,
    bool,
    // `unlit`: группа не входит в общий проход освещения. Потолок
    // освещён сам (источники посчитаны при его сборке), поэтому не должен
    // слиться с terrain-группой той же текстуры.
    bool,
    // `no_depth_test`: билборд поверх мира (UnitFlower).
    bool,
    DeformKind,
    Option<bool>,
);

/// Аддитивное сложение `overlay` с цветом вершины (порт `TintOverlay`).
fn tag_color_with(color: u32, overlay: u32) -> u32 {
    let add = |shift: u32| (((color >> shift) & 255) + ((overlay >> shift) & 255)).min(255) << shift;
    (color & 0xff000000) | add(16) | add(8) | add(0)
}

fn player_color(player_id: u8) -> [u8; 3] {
    crate::palette::player_color(i16::from(player_id))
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

// ---------------------------------------------------------------------------
// R1: динамическое освещение.
//
// Порт `LightConstants` / `LightRules` / `LightSource` / `SceneLights` и
// `DkLighting/*.glsl` в объёме, который укладывается в fixed-function D3D9
// (вершинный цвет вместо шейдера). Источники собираются из данных карты:
//   * terrain lights (TERRAIN_LIGHT) — пути/вода/лава/интерьер комнат;
//   * slab lights (`Terrain.slab_light`);
//   * факелы (те же `TorchPlacement`, что и модели);
//   * portal light комнат 3/25;
//   * object lights и creature lights.
// Falloff — точная DK2-таблица `dkFalloff`, плюс мягкий хвост за радиусом;
// цвет каналов /255 с over-bright бонусами, player-coloured и флаги
// (torch edge tint, yields-to-torches) как в шейдере.
//
// Мерцание факелов и таймерная пульсация порталов перенесены
// (`light_modulator::{Modulator, Flicker}`, `LightState`): их источники
// каждый кадр идут в dynamic-набор с `getEffectiveIntensity`/
// `updatePresentation`. PULSE-флаги thing-света (существа, объекты) пока
// не читают модулятор.
// Движущиеся источники меняют цвета затронутых клеток закэшированного
// террейна (без повторной сборки мешей). Отдельный вклад во ambient-карту
// тумана и свет эффектов/снарядов остаётся вне этого пути.
// ---------------------------------------------------------------------------

/// `LightConstants.MAX_LIGHT_RADIUS_TILES`.
const MAX_LIGHT_RADIUS_TILES: f32 = 4.5;
/// `DkFalloff.glsllib` `DK_SOFT_FALLOFF_TAIL_TILES` (в Java-константе 0.01;
/// берём значение шейдера, чтобы картинка совпадала с GPU-путём).
const SOFT_FALLOFF_TAIL_TILES: f32 = 0.1;
/// `LightConstants.OVER_BRIGHT_BONUS`.
const OVER_BRIGHT_BONUS: u32 = 256;
/// `LightConstants.TERRAIN_LIGHT_RADIUS_TILES`.
const TERRAIN_LIGHT_RADIUS_TILES: f32 = 1.125;
/// `LightConstants.TERRAIN_LIGHT_INTENSITY`.
const TERRAIN_LIGHT_INTENSITY: f32 = 0.4;
/// `LightConstants.ROOM_TERRAIN_LIGHT_INTENSITY`.
const ROOM_TERRAIN_LIGHT_INTENSITY: f32 = 1.0;
/// `LightConstants.SLAB_LIGHT_INTENSITY`.
const SLAB_LIGHT_INTENSITY: f32 = 1.0;
/// `LightConstants.THING_LIGHT_RADIUS_SCALE`.
const THING_LIGHT_RADIUS_SCALE: f32 = 2.0 / 3.0;
/// `LightConstants.PLAYER_COLOURED_MIN`.
const PLAYER_COLOURED_MIN: u32 = 32;
/// `LightConstants.PLAYER_COLOURED_LIGHT_MAX_RADIUS_TILES`.
const PLAYER_COLOURED_LIGHT_MAX_RADIUS_TILES: f32 = 0.8;
/// `LightConstants.OBJECT_LIGHT_INTENSITY`.
const OBJECT_LIGHT_INTENSITY: f32 = 180.0 / 128.0;
/// `LightConstants.CREATURE_LIGHT_INTENSITY`.
const CREATURE_LIGHT_INTENSITY: f32 = 1.0;
/// `LightConstants.TORCH_LIGHT_MAX_RADIUS_TILES`.
const TORCH_LIGHT_MAX_RADIUS_TILES: f32 = 4.0;
/// `LightConstants.TORCH_MAX_CHANNEL`.
const TORCH_MAX_CHANNEL: u32 = 300;
/// `LightConstants.TORCH_OVER_BRIGHT_BONUS`.
const TORCH_OVER_BRIGHT_BONUS: u32 = 255;
/// `LightConstants.DEFAULT_TORCH_*_FALLBACK`.
const DEFAULT_TORCH_RED_FALLBACK: u32 = 300;
const DEFAULT_TORCH_GREEN_FALLBACK: u32 = 200;
const DEFAULT_TORCH_BLUE_FALLBACK: u32 = 100;
const DEFAULT_TORCH_INTENSITY_FALLBACK: f32 = 180.0 / 128.0;
const DEFAULT_TORCH_RADIUS_FALLBACK: f32 = 1.5;
const DEFAULT_TORCH_HEIGHT_FALLBACK: f32 = 1.5;
/// `LightConstants.PORTAL_*`.
const PORTAL_LIGHT_RADIUS_TILES: f32 = 1.4;
const PORTAL_LIGHT_INTENSITY: f32 = 2.0;
const PORTAL_LIGHT_RGB: [u32; 3] = [255, 33, 26];
/// `LightConstants.OBJECT_LIGHTS_PULSE`: чтит ли объектный свет
/// PULSE/FLICKER (у Сердца Подземелья свечение постоянное).
const OBJECT_LIGHTS_PULSE: bool = true;
/// `LightConstants.PORTAL_LIGHT_PULSE_SECONDS`/`PORTAL_LIGHT_DIP_SECONDS`/
/// `PORTAL_LIGHT_MIN_BRIGHTNESS`: таймер пульсации света портала.
const PORTAL_LIGHT_PULSE_SECONDS: f32 = 2.5;
const PORTAL_LIGHT_DIP_SECONDS: f32 = 1.0;
const PORTAL_LIGHT_MIN_BRIGHTNESS: f32 = 0.5;

/// Базовый цвет света портала в целых каналах 0..256 (`LightSource.baseColour`).
fn portal_light_base() -> [i32; 3] {
    [
        PORTAL_LIGHT_RGB[0] as i32,
        PORTAL_LIGHT_RGB[1] as i32,
        PORTAL_LIGHT_RGB[2] as i32,
    ]
}
/// `LightConstants.CURSOR_LIGHT_*`.
const CURSOR_LIGHT_RADIUS_TILES: f32 = 1.5;
const CURSOR_LIGHT_INTENSITY: f32 = 255.0 / 128.0;
const CURSOR_LIGHT_HEIGHT: f32 = 2.5;
/// `CURSOR_LIGHT_HEIGHT_OPEN = WorldUtils.FLOOR_HEIGHT + 0.1f`.
const CURSOR_LIGHT_HEIGHT_OPEN: f32 = ok_game::world::FLOOR_HEIGHT + 0.1;
/// `LightConstants.MAX_COLOUR`: белый цвет курсора (over-bright).
const CURSOR_LIGHT_MAX_COLOUR: f32 = 511.0;

/// Флаги источника (`SceneLights.writeLight`).
const LIGHT_FLAG_SMOOTH_FALLOFF: u16 = 1;
const LIGHT_FLAG_OBJECT: u16 = 2;
const LIGHT_FLAG_YIELDS_TO_TORCHES: u16 = 4;
const LIGHT_FLAG_TORCH: u16 = 8;

/// Один источник света. Позиция — jME-координаты (Y вверх), цвет уже
/// поделён на 255 (over-bright каналы могут быть > 1), интенсивность —
/// эффективная (у статики без мерцания).
#[derive(Debug, Clone, Copy, PartialEq)]
struct LightSource {
    position: [f32; 3],
    color: [f32; 3],
    intensity: f32,
    radius: f32,
    flags: u16,
}

/// Живые модуляторы мерцающих источников (`LightModulators`): мерцание
/// факелов и пульсация света порталов пересчитываются каждый кадр, поэтому
/// эти источники идут в динамический набор, а не в статическую запечку.
struct LightState {
    /// Мерцание факелов в порядке `torch::build`.
    torches: Vec<crate::light_modulator::Flicker>,
    /// Пульсация света порталов по номеру комнаты.
    portals: HashMap<u32, crate::light_modulator::LightSourceState>,
    /// Свет существ (`THING`): цвет, PULSE-модулятор и мерцание.
    creatures: HashMap<ok_game::world::WorldCreatureId, crate::light_modulator::LightSourceState>,
    /// The locally possessed model is hidden; Java rebuilds its light on entry/exit.
    hidden_creature_light: Option<WorldCreatureId>,
    /// Свет объектов (`THING`), по объекту.
    objects: HashMap<ok_game::world::WorldObjectId, crate::light_modulator::LightSourceState>,
    /// Dynamic effect lights follow the lifetime of their owning instance.
    effects: std::collections::BTreeMap<u64, crate::light_modulator::LightSourceState>,
    /// Общий поток случайности мерцания (`LightModulators.random`) —
    /// никогда не пересекается с потоком симуляции.
    flicker_random: ok_game::navigation::JavaRandom,
    /// Дешёвое освещение (`Setting.CHEAP_LIGHTING`) выключает мерцание.
    cheap_lighting: bool,
    /// Накопленное время кадра для двух часов модуляторов.
    tick_accumulator: f32,
    flicker_accumulator: f32,
}

impl Default for LightState {
    fn default() -> Self {
        Self {
            torches: Vec::new(),
            portals: HashMap::new(),
            creatures: HashMap::new(),
            hidden_creature_light: None,
            objects: HashMap::new(),
            effects: Default::default(),
            flicker_random: ok_game::navigation::JavaRandom::new(0),
            cheap_lighting: false,
            tick_accumulator: 0.0,
            flicker_accumulator: 0.0,
        }
    }
}

impl LightState {
    fn observe_hidden_creature(&mut self, hidden: Option<WorldCreatureId>) {
        if self.hidden_creature_light == hidden { return; }
        if let Some(previous) = self.hidden_creature_light {
            self.creatures.remove(&previous);
        }
        if let Some(next) = hidden {
            self.creatures.remove(&next);
        }
        self.hidden_creature_light = hidden;
    }

    /// Все живые источники разом: порталы, существа и объекты (`tick()`
    /// и `updatePresentation(tpf)` в Java применяются к каждому источнику).
    fn thing_sources(&mut self) -> impl Iterator<Item = &mut crate::light_modulator::LightSourceState> {
        self.portals
            .values_mut()
            .chain(self.creatures.values_mut())
            .chain(self.objects.values_mut())
            .chain(self.effects.values_mut())
    }

    /// `LightModulators.update(tpf)`: такты симуляции для пульсации и
    /// 10 Гц шагов мерцания, затем представление пульсации по времени кадра.
    fn update(&mut self, dt: f32) {
        self.tick_accumulator += dt;
        let tick_interval = 1.0 / crate::light_modulator::SIMULATION_TICKS_PER_SECOND;
        while self.tick_accumulator >= tick_interval {
            self.tick_accumulator -= tick_interval;
            for source in self.thing_sources() {
                source.tick();
            }
        }
        self.flicker_accumulator += dt;
        let flicker_interval = 1.0 / crate::light_modulator::FLICKER_HZ;
        while self.flicker_accumulator >= flicker_interval {
            self.flicker_accumulator -= flicker_interval;
            let Self {
                torches,
                portals,
                creatures,
                objects,
                effects,
                flicker_random,
                ..
            } = self;
            for flicker in torches {
                flicker.step(flicker_random);
            }
            for source in portals
                .values_mut()
                .chain(creatures.values_mut())
                .chain(objects.values_mut())
                .chain(effects.values_mut())
            {
                source.flicker_step(flicker_random);
            }
        }
        // `LightSource.updatePresentation(tpf)`: пульсация по времени кадра.
        for source in self.thing_sources() {
            source.update_presentation(dt);
        }
    }

    /// Синхронизировать свет порталов с комнатами индексов `rooms`:
    /// недостающие создаются (`addPortalLight`), лишние снимаются
    /// (`removeRoomLight`).
    fn sync_portals(&mut self, rooms: impl Iterator<Item = u32>) {
        let rooms: std::collections::HashSet<u32> = rooms.collect();
        self.portals.retain(|index, _| rooms.contains(index));
        for index in rooms {
            self.portals.entry(index).or_insert_with(|| {
                let mut source = crate::light_modulator::LightSourceState::new(
                    portal_light_base(),
                    false,
                );
                let period = (PORTAL_LIGHT_PULSE_SECONDS
                    * crate::light_modulator::SIMULATION_TICKS_PER_SECOND)
                    .round() as i32;
                let dip = (PORTAL_LIGHT_DIP_SECONDS
                    * crate::light_modulator::SIMULATION_TICKS_PER_SECOND)
                    .round() as i32;
                source
                    .modulator_mut()
                    .pulse_timed(period, dip, PORTAL_LIGHT_MIN_BRIGHTNESS);
                source
            });
        }
    }

    /// Синхронизировать мерцание факелов.
    fn sync(&mut self, torch_count: usize, cheap_lighting: bool) {
        self.torches
            .resize_with(torch_count, || crate::light_modulator::Flicker::new(true));
        self.torches.truncate(torch_count);
        self.cheap_lighting = cheap_lighting;
        for flicker in &mut self.torches {
            flicker.apply_cheap_lighting(cheap_lighting);
        }
    }
}

/// Порт `DkFalloff.glsllib` `dkFalloff`.
fn dk_falloff(n: f32) -> f32 {
    if n < 0.5 {
        1e6
    } else if n < 256.0 {
        0.25 + 16.0 / n
    } else {
        n - 256.0
    }
}

/// Порт `dkFalloffMonotonic` (cursor light и другие smooth-источники).
fn dk_falloff_monotonic(n: f32) -> f32 {
    if n < 0.5 {
        1e6
    } else {
        0.25 + 16.0 / n
    }
}

/// Один канал `dkSoftClampValue` (knee 0.85, ceiling 1.0).
fn soft_clamp_value(x: f32) -> f32 {
    const KNEE: f32 = 0.85;
    const CEILING: f32 = 1.0;
    if x <= KNEE {
        x
    } else {
        let span = CEILING - KNEE;
        let excess = x - KNEE;
        CEILING - (span * span) / (excess + span)
    }
}

/// `dkSoftClampFloor`: hue-preserving сжатие суммы перед умножением на
/// текстуру. `DK_MIN_AMBIENT_FLOOR` в шейдере = 0, поэтому тёмное остаётся
/// тёмным.
fn soft_clamp(sum: [f32; 3]) -> [f32; 3] {
    let peak = sum[0].max(sum[1]).max(sum[2]);
    if peak > 0.85 {
        let scale = soft_clamp_value(peak) / peak;
        [sum[0] * scale, sum[1] * scale, sum[2] * scale]
    } else {
        sum
    }
}

fn with_bonus(channel: u32, flag: bool, bonus: u32) -> u32 {
    if flag {
        channel + bonus
    } else {
        channel
    }
}

fn unit_channel(channel: u32) -> f32 {
    channel as f32 / 255.0
}

fn byte_channel(value: f32) -> u8 {
    (value.clamp(0.0, 1.0) * 255.0 + 0.5) as u8
}

/// Вклад одного источника в точку — порт `computeFlatLight`-ветки шейдера
/// без нормального члена (у fixed-function вершин нормалей нет):
/// `k = (r²-d²) * F(floor(16·d²)) / r² * intensity`, затем `color * min(k,1)`.
fn light_contribution(light: &LightSource, point: [f32; 3]) -> [f32; 3] {
    let d = [
        light.position[0] - point[0],
        light.position[1] - point[1],
        light.position[2] - point[2],
    ];
    let d2 = d[0] * d[0] + d[1] * d[1] + d[2] * d[2];
    let radius = light.radius + SOFT_FALLOFF_TAIL_TILES;
    let r2 = radius * radius;
    if r2 <= 0.0 || d2 >= r2 {
        return [0.0, 0.0, 0.0];
    }
    let n = (16.0 * d2).floor();
    let f = if light.flags & LIGHT_FLAG_SMOOTH_FALLOFF != 0 {
        dk_falloff_monotonic(n)
    } else {
        dk_falloff(n)
    };
    let k = ((r2 - d2) * f / r2 * light.intensity).min(1.0);
    if k <= 0.0 {
        return [0.0, 0.0, 0.0];
    }
    [
        light.color[0] * k,
        light.color[1] * k,
        light.color[2] * k,
    ]
}

/// `dkTorchEdgeTint`: к краю пятна факела зелёный/синий гаснут быстрее
/// красного.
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

/// Кэш статической части освещения для Dynamic-сцены.
///
/// Статическое поле (террейн/факелы/порталы) меняется только при перестройке
/// статики, а большинство динамических вершин (двери, ловушки, объекты с
/// анимированной текстурой, вода) стоят в мире на месте. Поэтому вклад
/// статики+ambient кэшируется по точной позиции вершины (побитовое
/// сравнение — никакой интерполяции), а вклад движущихся источников
/// сущностей считается каждый кадр. Результат совпадает с полным расчётом
/// один-в-один.
#[derive(Debug, Clone, Default)]
struct StaticLightCache {
    positions: Vec<[f32; 3]>,
    sums: Vec<[f32; 3]>,
}

/// Набор источников с равномерной сеткой по тайлам 1×1, чтобы не
/// перебирать все источники на каждую вершину.
#[derive(Debug, Clone, Default)]
struct LightField {
    sources: Vec<LightSource>,
    /// Для каждой клетки — индексы всех источников, которые могут задеть
    /// любую точку этой клетки. Источник разложен по всем клеткам в
    /// пределах своего радиуса на этапе построения, поэтому на вершину
    /// достаточно одного обращения к сетке вместо обхода `(2r+1)²` клеток.
    grid: HashMap<(i32, i32), Vec<usize>>,
    /// Источники с аномально большим радиусом, которые дорого раскладывать
    /// по клеткам; они проверяются на каждой вершине как раньше.
    wide: Vec<usize>,
}

impl LightField {
    fn new(sources: Vec<LightSource>) -> Self {
        let mut grid: HashMap<(i32, i32), Vec<usize>> = HashMap::new();
        let mut wide = Vec::new();
        for (index, light) in sources.iter().enumerate() {
            // Источник, который заведомо даёт нулевой вклад, в сетку не
            // кладём — визуально это ничего не меняет.
            if light.radius <= 0.0
                || light.intensity <= 0.0
                || light.color == [0.0, 0.0, 0.0]
            {
                continue;
            }
            let reach = light.radius + SOFT_FALLOFF_TAIL_TILES;
            // Точка в клетке `px` может быть ближе к источнику в клетке
            // `cx`, чем |px-cx| (на 1 клетку внутри клетки), поэтому
            // нижняя граница расстояния по XZ — max(0,|d|-1). В сетку
            // кладём только клетки, для которых эта граница не дальше
            // радиуса: 3D-расстояние не меньше XZ, значит остальные клетки
            // заведомо нулевые. Точную проверку всё равно делает
            // `light_contribution`.
            let cells = reach.ceil() as i32;
            if cells > 32 {
                wide.push(index);
                continue;
            }
            let cx = light.position[0].floor() as i32;
            let cz = light.position[2].floor() as i32;
            let reach2 = reach * reach;
            for ddx in -cells..=cells {
                let dx = ((ddx.abs() - 1).max(0)) as f32;
                for ddz in -cells..=cells {
                    let dz = ((ddz.abs() - 1).max(0)) as f32;
                    if dx * dx + dz * dz > reach2 {
                        continue;
                    }
                    grid.entry((cx + ddx, cz + ddz))
                        .or_default()
                        .push(index);
                }
            }
        }
        if std::env::var_os("OK_PROFILE_DETAILED").is_some() {
            let entries: usize = grid.values().map(|v| v.len()).sum();
            let max_list = grid.values().map(|v| v.len()).max().unwrap_or(0);
            let max_r = sources.iter().map(|l| l.radius).fold(0.0f32, f32::max);
            eprintln!(
                "OK_LIGHT sources={} cells={} entries={} max_list={} max_radius={:.2} wide={}",
                sources.len(),
                grid.len(),
                entries,
                max_list,
                max_r,
                wide.len()
            );
        }
        Self {
            sources,
            grid,
            wide,
        }
    }

    fn ceiling_sources(&self, point: [f32; 3]) -> impl Iterator<Item = &LightSource> {
        let cell = (point[0].floor() as i32, point[2].floor() as i32);
        self.grid.get(&cell).into_iter().flatten().chain(&self.wide)
            .map(|&index| &self.sources[index])
            .filter(|light| light.flags & LIGHT_FLAG_OBJECT == 0)
    }

    /// Суммарный вклад всех источников в точку с учётом
    /// `yields-to-torches`: вода/лава уступают факелу пропорционально его
    /// силе (шейдер `Vertex.vert`).
    fn contribution(&self, point: [f32; 3]) -> [f32; 3] {
        if self.sources.is_empty() {
            return [0.0, 0.0, 0.0];
        }
        let cx = point[0].floor() as i32;
        let cz = point[2].floor() as i32;
        let mut sum = [0.0f32; 3];
        let mut yielding = [0.0f32; 3];
        let mut torch_strength = 0.0f32;
        let local = self.grid.get(&(cx, cz));
        let mut accumulate = |light: &LightSource| {
            let mut c = light_contribution(light, point);
            if c == [0.0, 0.0, 0.0] {
                return;
            }
            if light.flags & LIGHT_FLAG_TORCH != 0 {
                let peak = light.color[0].max(light.color[1]).max(light.color[2]);
                let lit = c[0].max(c[1]).max(c[2]);
                torch_strength = torch_strength.max(if peak > 0.0 {
                    (lit / peak).clamp(0.0, 1.0)
                } else {
                    0.0
                });
                c = torch_edge_tint(c, light.color);
            }
            if light.flags & LIGHT_FLAG_YIELDS_TO_TORCHES != 0 {
                for i in 0..3 {
                    yielding[i] += c[i];
                }
            } else {
                for i in 0..3 {
                    sum[i] += c[i];
                }
            }
        };
        if let Some(indices) = local {
            for &index in indices {
                accumulate(&self.sources[index]);
            }
        }
        for &index in &self.wide {
            accumulate(&self.sources[index]);
        }
        let yield_scale = 1.0 - torch_strength.clamp(0.0, 1.0);
        [
            sum[0] + yielding[0] * yield_scale,
            sum[1] + yielding[1] * yield_scale,
            sum[2] + yielding[2] * yield_scale,
        ]
    }
}

/// Resolves moving light on the static mesh without rebuilding geometry.
#[derive(Default)]
struct StaticRelight {
    cells: HashMap<(i32, i32), Vec<(usize, u32)>>,
    previous: LightField,
}

impl StaticRelight {
    fn new(scene: &Scene) -> Self {
        let mut result = Self::default();
        for batch in &scene.batches {
            if batch.unlit || batch.alpha_additive {
                continue;
            }
            for (index, v) in scene.vertices.iter().enumerate().skip(batch.start).take(batch.count) {
                result.cells.entry((v.x.floor() as i32, v.z.floor() as i32))
                    .or_default().push((index, batch_highlight_base(batch)));
            }
        }
        result
    }

    fn update(
        &mut self,
        scene: &mut Scene,
        ambient: &AmbientGrid,
        base: &LightField,
        dynamic: LightField,
    ) -> Option<std::ops::Range<usize>> {
        let old_wide = self.previous.wide.iter().map(|&i| self.previous.sources[i]);
        let new_wide = dynamic.wide.iter().map(|&i| dynamic.sources[i]);
        let wide_changed = !old_wide.eq(new_wide);
        let fields = [base, &dynamic];
        let mut start = usize::MAX;
        let mut end = 0;
        let mut update_cell = |cell, indices: &Vec<(usize, u32)>| {
            let old = self.previous.grid.get(cell).into_iter().flatten().map(|&i| self.previous.sources[i]);
            let new = dynamic.grid.get(cell).into_iter().flatten().map(|&i| dynamic.sources[i]);
            if !wide_changed && old.eq(new) {
                return;
            }
            for &(index, highlight_base) in indices {
                let vertex = &mut scene.vertices[index];
                let old = vertex.color;
                apply_lighting_slice(std::slice::from_mut(vertex), &fields, ambient);
                if highlight_base != 0 {
                    vertex.color = tag_color_with(vertex.color, highlight_base);
                }
                if old != vertex.color {
                    start = start.min(index);
                    end = end.max(index + 1);
                }
            }
        };
        // A local source can affect only cells covered by its old or new
        // footprint. Visit the whole mesh only for a changing wide light
        // or when enumerating the two footprints would cost more.
        if wide_changed || self.previous.grid.len() + dynamic.grid.len() >= self.cells.len() {
            for (cell, indices) in &self.cells {
                update_cell(cell, indices);
            }
        } else {
            for cell in dynamic.grid.keys().chain(
                self.previous.grid.keys().filter(|cell| !dynamic.grid.contains_key(*cell)),
            ) {
                if let Some(indices) = self.cells.get(cell) {
                    update_cell(cell, indices);
                }
            }
        }
        self.previous = dynamic;
        (start < end).then_some(start..end)
    }
}

/// Ambient-карта тайлов (порт `SceneLights.initAmbientMap`): цвет
/// `getVertexAmbient`, билинейная выборка в мировых координатах, как
/// `textureLod(AmbientMap, (worldPos.xz + 0.5) / size)`.
#[derive(Debug, Clone, Default)]
struct AmbientGrid {
    width: usize,
    height: usize,
    colors: Vec<[u8; 3]>,
}

impl AmbientGrid {
    fn from_world(world: &ok_game::World, kwd: &KwdFile) -> Self {
        let width = world.width as usize;
        let height = world.height as usize;
        let mut colors = vec![[0u8; 3]; width * height];
        for tile in &world.tiles {
            let x = tile.x as usize;
            let y = tile.y as usize;
            if x >= width || y >= height {
                continue;
            }
            let ambient = kwd
                .terrain_tiles
                .as_ref()
                .and_then(|tiles| tiles.get(&tile.terrain_id))
                .map(|terrain| terrain_ambient(terrain, false))
                .unwrap_or([0, 0, 0]);
            colors[y * width + x] = ambient;
        }
        Self {
            width,
            height,
            colors,
        }
    }

    fn at(&self, x: f32, z: f32) -> [f32; 3] {
        if self.width == 0 || self.height == 0 {
            return [0.0, 0.0, 0.0];
        }
        // Тексельный центр тайла i — i+0.5; координата текселя = world + 0.5.
        let qx = x + 0.5;
        let qz = z + 0.5;
        let fx = qx - 0.5;
        let fz = qz - 0.5;
        let x0 = fx.floor();
        let z0 = fz.floor();
        let tx = fx - x0;
        let tz = fz - z0;
        let clamp = |v: f32, size: usize| -> usize {
            (v as i32).clamp(0, size as i32 - 1) as usize
        };
        let x0i = clamp(x0, self.width);
        let x1i = clamp(x0 + 1.0, self.width);
        let z0i = clamp(z0, self.height);
        let z1i = clamp(z0 + 1.0, self.height);
        let sample = |xi: usize, zi: usize| -> [f32; 3] {
            let c = self.colors[zi * self.width + xi];
            [
                c[0] as f32 / 255.0,
                c[1] as f32 / 255.0,
                c[2] as f32 / 255.0,
            ]
        };
        let a = sample(x0i, z0i);
        let b = sample(x1i, z0i);
        let c = sample(x0i, z1i);
        let d = sample(x1i, z1i);
        let mut result = [0.0f32; 3];
        for i in 0..3 {
            let top = a[i] + (b[i] - a[i]) * tx;
            let bottom = c[i] + (d[i] - c[i]) * tx;
            result[i] = top + (bottom - top) * tz;
        }
        result
    }
}

fn misc_value(kwd: &KwdFile, kind: MiscType) -> f32 {
    kwd.vars
        .variables
        .get(&kind.value())
        .map(|variable| variable.get_value())
        .unwrap_or(0.0)
}

/// `LightConstants.getDefaultTorchLight*`.
fn default_torch_light(kwd: &KwdFile) -> ([u32; 3], f32, f32, f32) {
    let channel = |kind: MiscType, fallback: u32| -> u32 {
        let value = misc_value(kwd, kind) as u32;
        if value > 0 {
            value
        } else {
            fallback
        }
    };
    let intensity = misc_value(kwd, MiscType::DefaultTorchLightIntensity) / 128.0;
    let radius = misc_value(kwd, MiscType::DefaultTorchLightRadiusTiles);
    let height = misc_value(kwd, MiscType::DefaultTorchLightHeightTiles);
    (
        [
            channel(MiscType::DefaultTorchLightRed, DEFAULT_TORCH_RED_FALLBACK),
            channel(MiscType::DefaultTorchLightGreen, DEFAULT_TORCH_GREEN_FALLBACK),
            channel(MiscType::DefaultTorchLightBlue, DEFAULT_TORCH_BLUE_FALLBACK),
        ],
        if intensity > 0.0 {
            intensity
        } else {
            DEFAULT_TORCH_INTENSITY_FALLBACK
        },
        if radius > 0.0 {
            radius
        } else {
            DEFAULT_TORCH_RADIUS_FALLBACK
        },
        if height > 0.0 {
            height
        } else {
            DEFAULT_TORCH_HEIGHT_FALLBACK
        },
    )
}

/// `PlayerColors.getRgb`: слоты 0..7, отсутствующий/неизвестный — слот 1.
fn light_player_color(player_id: u8) -> [u32; 3] {
    player_color(player_id).map(u32::from)
}

/// Цвет thing-light в целых каналах: over-bright биты + `PLAYER_COLOURED`.
/// `None` — света нет (`LightConstants.isLightEnabled`: цвет нулевой).
fn thing_light_channels(light: &Light, owner_id: u8, apply_player_colour: bool) -> Option<[i32; 3]> {
    let color = light.color;
    if color.red == 0 && color.green == 0 && color.blue == 0 {
        return None;
    }
    let mut rgb = [
        with_bonus(
            color.red as u32,
            light.flags & light_flag::COLOR_RED != 0,
            OVER_BRIGHT_BONUS,
        ),
        with_bonus(
            color.green as u32,
            light.flags & light_flag::COLOR_GREEN != 0,
            OVER_BRIGHT_BONUS,
        ),
        with_bonus(
            color.blue as u32,
            light.flags & light_flag::COLOR_BLUE != 0,
            OVER_BRIGHT_BONUS,
        ),
    ];
    let player_coloured = apply_player_colour && light.flags & light_flag::PLAYER_COLOURED != 0;
    if player_coloured {
        let player = light_player_color(owner_id);
        for (channel, &player_channel) in rgb.iter_mut().zip(player.iter()) {
            *channel = PLAYER_COLOURED_MIN.max(*channel * player_channel / 255);
        }
    }
    Some([rgb[0] as i32, rgb[1] as i32, rgb[2] as i32])
}

/// Цвет thing-light: over-bright биты + `PLAYER_COLOURED`.
/// `None` — света нет (`LightConstants.isLightEnabled`: цвет нулевой).
fn thing_light_color(light: &Light, owner_id: u8, apply_player_colour: bool) -> Option<[f32; 3]> {
    thing_light_channels(light, owner_id, apply_player_colour)
        .map(|rgb| [unit_channel(rgb[0] as u32), unit_channel(rgb[1] as u32), unit_channel(rgb[2] as u32)])
}

/// Радиус thing-light: `fileRadius * 2/3`, не больше `MAX_LIGHT_RADIUS_TILES`;
/// player-coloured дополнительно ужимается до 0.8 тайла.
fn thing_light_radius(light: &Light, player_coloured: bool) -> f32 {
    let mut radius = light.radius * THING_LIGHT_RADIUS_SCALE;
    radius = radius.min(MAX_LIGHT_RADIUS_TILES);
    if player_coloured {
        radius = radius.min(PLAYER_COLOURED_LIGHT_MAX_RADIUS_TILES);
    }
    radius
}

fn is_player_coloured(light: &Light, apply_player_colour: bool) -> bool {
    apply_player_colour && light.flags & light_flag::PLAYER_COLOURED != 0
}

/// `LightConstants.toJmeOffset`: mKPos (x, y, z) -> jME (x, z, y).
fn to_jme_offset(pos: [f32; 3]) -> [f32; 3] {
    [pos[0], pos[2], pos[1]]
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TorchLightDirection {
    North,
    West,
    South,
    East,
}

/// Тайл и направление по мировой позиции модели факела (`TorchPlacement`):
/// модель стоит в центре тайла, смещённая на полтайла к стене.
fn torch_tile_from_position(position: [f32; 3]) -> Option<(u16, u16, TorchLightDirection)> {
    let fx = position[0].fract();
    let fz = position[2].fract();
    let (tx, ty, direction) = if (fx.abs() - 0.5).abs() < 0.01 && fz.abs() < 0.01 {
        let direction = if fx < 0.0 {
            TorchLightDirection::West
        } else {
            TorchLightDirection::East
        };
        (position[0] - fx, position[2], direction)
    } else if (fz.abs() - 0.5).abs() < 0.01 && fx.abs() < 0.01 {
        let direction = if fz < 0.0 {
            TorchLightDirection::North
        } else {
            TorchLightDirection::South
        };
        (position[0], position[2] - fz, direction)
    } else {
        return None;
    };
    let tx = tx.round();
    let ty = ty.round();
    if !(0.0..=u16::MAX as f32).contains(&tx) || !(0.0..=u16::MAX as f32).contains(&ty) {
        return None;
    }
    Some((tx as u16, ty as u16, direction))
}

/// `TorchPlacement.getTorchLightPosition`: свет прижат к стене.
fn torch_light_position(
    x: u16,
    y: u16,
    direction: TorchLightDirection,
    height: f32,
) -> [f32; 3] {
    let (u, v) = match direction {
        TorchLightDirection::North => (0.5, 0.125),
        TorchLightDirection::East => (0.875, 0.5),
        TorchLightDirection::South => (0.5, 0.875),
        TorchLightDirection::West => (0.125, 0.5),
    };
    [x as f32 - 0.5 + u, height, y as f32 - 0.5 + v]
}

/// Цвет/интенсивность/радиус/высота факела — порт `MapViewController.addTorch`
/// (ветка комнаты и глобальные `DEFAULT_TORCH_LIGHT_*`).
fn torch_light_params(
    world: &ok_game::World,
    kwd: &KwdFile,
    x: u16,
    y: u16,
) -> Option<([f32; 3], f32, f32, f32)> {
    let terrain = world
        .tile(x, y)
        .and_then(|tile| kwd.terrain_tiles.as_ref()?.get(&tile.terrain_id))?;
    let (default_rgb, default_intensity, default_radius, default_height) =
        default_torch_light(kwd);

    if terrain.has_flag(terrain_flag::ROOM) {
        let room = kwd
            .rooms_by_terrain_id
            .as_ref()
            .and_then(|rooms| rooms.get(&terrain.terrain_id))?;
        // Флаг канала добавляет полное значение (255), затем канал
        // ограничивается TORCH_MAX_CHANNEL.
        let channel = |value: u8, flag: u32| -> u32 {
            with_bonus(
                value as u32,
                room.flags & flag != 0,
                TORCH_OVER_BRIGHT_BONUS,
            )
            .min(TORCH_MAX_CHANNEL)
        };
        let red = channel(room.torch_color.red, room_flag::TORCH_COLOR_RED);
        let green = channel(room.torch_color.green, room_flag::TORCH_COLOR_GREEN);
        let blue = channel(room.torch_color.blue, room_flag::TORCH_COLOR_BLUE);
        let default_light = red == 0 && green == 0 && blue == 0;
        let (rgb, intensity, radius, height) = if default_light {
            (
                default_rgb,
                default_intensity,
                default_radius,
                DEFAULT_TORCH_HEIGHT_FALLBACK,
            )
        } else {
            (
                [red, green, blue],
                room.torch_intensity as f32 / 128.0,
                room.torch_radius,
                room.torch_height,
            )
        };
        let radius = radius.min(TORCH_LIGHT_MAX_RADIUS_TILES);
        return Some((
            [
                unit_channel(rgb[0]),
                unit_channel(rgb[1]),
                unit_channel(rgb[2]),
            ],
            intensity,
            radius,
            height,
        ));
    }

    Some((
        [
            unit_channel(default_rgb[0]),
            unit_channel(default_rgb[1]),
            unit_channel(default_rgb[2]),
        ],
        default_intensity,
        default_radius.min(TORCH_LIGHT_MAX_RADIUS_TILES),
        default_height,
    ))
}

fn room_coordinate_index(world: &ok_game::World) -> HashMap<(u16, u16), usize> {
    let mut index = HashMap::new();
    for (room_index, room) in world.visible_rooms() {
        for &coordinate in &room.coordinates {
            index.insert(coordinate, room_index);
        }
    }
    index
}

/// Все 8 соседей — тайлы той же комнаты (`isInteriorRoomSlab`).
fn is_interior_room_tile(
    room_by_coord: &HashMap<(u16, u16), usize>,
    room_index: usize,
    x: u16,
    y: u16,
) -> bool {
    for dy in -1i32..=1 {
        for dx in -1i32..=1 {
            if dx == 0 && dy == 0 {
                continue;
            }
            let nx = x as i32 + dx;
            let ny = y as i32 + dy;
            if nx < 0 || ny < 0 {
                return false;
            }
            if room_by_coord.get(&(nx as u16, ny as u16)) != Some(&room_index) {
                return false;
            }
        }
    }
    true
}

/// `MapViewController.getTerrainLightColour`.
fn terrain_light_color(terrain: &ok_assets::kwd::terrain::Terrain) -> [f32; 3] {
    let color = terrain.terrain_light;
    let channel = |value: u8, flag: u32| -> f32 {
        unit_channel(with_bonus(
            value as u32,
            terrain.has_flag(flag),
            TERRAIN_OVER_BRIGHT_BONUS,
        ))
    };
    [
        channel(color.red, terrain_flag::TERRAIN_COLOR_RED),
        channel(color.green, terrain_flag::TERRAIN_COLOR_GREEN),
        channel(color.blue, terrain_flag::TERRAIN_COLOR_BLUE),
    ]
}

/// Порт `SceneLights.hiddenByFog` (251-256) для тайловых источников
/// (torch/terrain/slab): тайл не исследован и не воспринят — света нет.
/// Воспринятые тайлы остаются (свечение claim scan / золотых жил).
/// В Java проверка идёт по `fogOfWar.isExplored`/`isPerceived` владельца
/// (`Point` источника); в порте источник не несёт владельца, поэтому
/// проверяется тайл, на котором он стоит.
fn tile_light_visible(world: &ok_game::World, x: u16, y: u16) -> bool {
    world.is_explored(x, y) || world.is_perceived(x, y)
}

const CLAIM_SCAN_LIGHT_INTENSITY: f32 = 0.4;
const CLAIM_SCAN_LIGHT_RGB_IDS: [i32; 3] = [236, 237, 238];

fn claim_scan_light_color(rgb: [i32; 3], gamma: bool) -> [f32; 3] {
    let scale = if gamma { CLAIM_SCAN_LIGHT_INTENSITY } else { 1.0 };
    [rgb[0] as f32, (rgb[1] as f32 * scale).round(), (rgb[2] as f32 * scale).round()]
        .map(|channel| channel / 255.0)
}

/// Источники, не зависящие от сущностей: terrain/slab/torch/portal.
fn collect_static_lights(world: &ok_game::World, kwd: &KwdFile, gamma: bool) -> Vec<LightSource> {
    let mut sources = Vec::new();
    let room_by_coord = room_coordinate_index(world);

    // handleTerrainLight: TERRAIN_LIGHT у обычных тайлов и у интерьера
    // комнат (кроме Сердца Подземелья). Тайловые источники неисследованного
    // и невоспринятого тайла не подставляются вовсе (`SceneLights.hiddenByFog`,
    // 251-256). Воспринятые тайлы отдельно выбирают цвет Claim Scan.
    for tile in &world.tiles {
        let Some(terrain) = kwd
            .terrain_tiles
            .as_ref()
            .and_then(|tiles| tiles.get(&tile.terrain_id))
        else {
            continue;
        };
        if !tile_light_visible(world, tile.x, tile.y) {
            continue;
        }
        let perceived = !world.is_explored(tile.x, tile.y) && world.is_perceived(tile.x, tile.y);
        let is_room = !perceived && terrain.has_flag(terrain_flag::ROOM);
        let terrain = if perceived && !terrain.has_flag(terrain_flag::REVEAL_THROUGH_FOG_OF_WAR) {
            let Some(placeholder) = kwd.terrain_tiles.as_ref()
                .and_then(|terrains| terrains.get(&ok_game::world::fog::CLAIM_SCAN_TERRAIN_ID)) else { continue };
            placeholder
        } else {
            terrain
        };
        let claim_scan = terrain.terrain_id == ok_game::world::fog::CLAIM_SCAN_TERRAIN_ID
            || (perceived && terrain.gold_value == 0);
        let mut intensity = if claim_scan { CLAIM_SCAN_LIGHT_INTENSITY } else { TERRAIN_LIGHT_INTENSITY };
        if is_room {
            if !ROOM_LIGHTING_ENABLED {
                continue;
            }
            let Some(&room_index) = room_by_coord.get(&(tile.x, tile.y)) else {
                continue;
            };
            let room = &world.rooms[room_index];
            // Сердце Подземелья (roomId 5) не получает terrain light.
            if room.room_id == 5 {
                continue;
            }
            if !is_interior_room_tile(&room_by_coord, room_index, tile.x, tile.y) {
                continue;
            }
            intensity = ROOM_TERRAIN_LIGHT_INTENSITY;
        }
        if !terrain.has_flag(terrain_flag::TERRAIN_LIGHT) {
            continue;
        }
        let mut flags = 0;
        if terrain.has_flag(terrain_flag::WATER) || terrain.has_flag(terrain_flag::LAVA) {
            flags |= LIGHT_FLAG_YIELDS_TO_TORCHES;
        }
        sources.push(LightSource {
            position: [tile.x as f32, terrain.light_height, tile.y as f32],
            color: if claim_scan {
                claim_scan_light_color(CLAIM_SCAN_LIGHT_RGB_IDS.map(|id| world.level_variable(id)), gamma)
            } else {
                terrain_light_color(terrain)
            },
            intensity,
            radius: TERRAIN_LIGHT_RADIUS_TILES,
            flags,
        });
    }

    // handleSlabLight: собственный Light-блок террейна.
    for tile in &world.tiles {
        let Some(terrain) = kwd
            .terrain_tiles
            .as_ref()
            .and_then(|tiles| tiles.get(&tile.terrain_id))
        else {
            continue;
        };
        if !tile_light_visible(world, tile.x, tile.y) {
            continue;
        }
        let light = terrain.slab_light;
        let Some(color) = thing_light_color(&light, tile.owner_id, true) else {
            continue;
        };
        let offset = to_jme_offset(light.pos);
        sources.push(LightSource {
            position: [
                tile.x as f32 + offset[0],
                offset[1],
                tile.y as f32 + offset[2],
            ],
            color,
            intensity: SLAB_LIGHT_INTENSITY,
            radius: light.radius.min(MAX_LIGHT_RADIUS_TILES),
            flags: 0,
        });
    }

    sources
}

/// Мерцающие источники: факелы (`addTorchLight`, мерцание) и свет порталов
/// (`addPortalLight`, пульсация). Они пересчитываются каждый кадр
/// (`LightState`), поэтому не входят в статическую запечку.
fn collect_modulated_lights(
    world: &ok_game::World,
    kwd: &KwdFile,
    state: &LightState,
    torches: &[torch::TorchPlacement],
) -> Vec<LightSource> {
    let mut sources = Vec::new();

    // addTorch: те же позиции моделей, что строит torch::build (он уже
    // пропускает неисследованные тайлы, `handleTorch` в Java).
    for (index, placement) in torches.iter().enumerate() {
        let Some((x, y, direction)) = torch_tile_from_position(placement.position) else {
            continue;
        };
        let Some((color, intensity, radius, height)) = torch_light_params(world, kwd, x, y)
        else {
            continue;
        };
        // `getEffectiveIntensity`: интенсивность на текущий шаг мерцания.
        let scale = state.torches.get(index).map_or(1.0, |flicker| flicker.scale());
        sources.push(LightSource {
            position: torch_light_position(x, y, direction, height),
            color,
            intensity: intensity * scale,
            radius,
            flags: LIGHT_FLAG_TORCH,
        });
    }

    // Portal light комнат 3 (Portal) и 25 (Hero Portal).
    for (room_index, room) in world.rooms.iter().enumerate() {
        if room.room_id != 3 && room.room_id != 25 || room.coordinates.is_empty() {
            continue;
        }
        let count = room.coordinates.len() as i64;
        let sum_x: i64 = room.coordinates.iter().map(|c| c.0 as i64).sum();
        let sum_y: i64 = room.coordinates.iter().map(|c| c.1 as i64).sum();
        let center_x = (sum_x / count) as f32;
        let center_y = (sum_y / count) as f32;
        let nearest = room
            .coordinates
            .iter()
            .min_by(|a, b| {
                let da = (a.0 as f32 - center_x).powi(2) + (a.1 as f32 - center_y).powi(2);
                let db = (b.0 as f32 - center_x).powi(2) + (b.1 as f32 - center_y).powi(2);
                da.total_cmp(&db)
            })
            .copied();
        let Some((x, y)) = nearest else { continue };
        // `LightSource.updatePresentation` уже отработал в
        // `LightModulators.update` (см. `LightState::update`), здесь только
        // текущий цвет источника; до первого такта он базовый.
        let color = state
            .portals
            .get(&(room_index as u32))
            .map_or(
                [
                    unit_channel(PORTAL_LIGHT_RGB[0]),
                    unit_channel(PORTAL_LIGHT_RGB[1]),
                    unit_channel(PORTAL_LIGHT_RGB[2]),
                ],
                |source| source.colour(),
            );
        sources.push(LightSource {
            position: [x as f32, 0.49, y as f32],
            color,
            intensity: PORTAL_LIGHT_INTENSITY,
            radius: PORTAL_LIGHT_RADIUS_TILES,
            flags: 0,
        });
    }

    sources
}

/// Источники от сущностей: объекты и существа (порт `applyThingLight`).
/// `state` хранит их цвет, PULSE-модуляторы и мерцание; `cheap_lighting`
/// (настройка `CHEAP_LIGHTING`) гасит мерцание.
fn collect_entity_lights(
    world: &ok_game::World,
    kwd: &KwdFile,
    state: &mut LightState,
    cheap_lighting: bool,
) -> Vec<LightSource> {
    let mut sources = Vec::new();

    // Живые источники существуют ровно у видимых сущностей с ненулевым
    // светом (`thingLights.put/remove` в `applyThingLight`).
    let mut live_objects = std::collections::HashSet::new();
    let mut live_creatures = std::collections::HashSet::new();

    if let Some(objects) = &kwd.objects {
        for (id, object) in world.visible_objects() {
            let Some(definition) = objects.get(&object.object_id) else {
                continue;
            };
            let light = definition.light;
            let Some(base) = thing_light_channels(&light, object.owner_id, true) else {
                continue;
            };
            live_objects.insert(id);
            // Объектный свет чтит PULSE/FLICKER только при
            // `LightConstants.OBJECT_LIGHTS_PULSE`.
            let entry = state.objects.entry(id).or_insert_with(|| {
                let mut source = crate::light_modulator::LightSourceState::new(
                    base,
                    OBJECT_LIGHTS_PULSE && light.flags & light_flag::FLICKER != 0,
                );
                if OBJECT_LIGHTS_PULSE && light.flags & light_flag::PULSE != 0 {
                    source.modulator_mut().pulse();
                }
                source.apply_cheap_lighting(cheap_lighting);
                source
            });
            entry.set_base_colour(base);
            entry.apply_cheap_lighting(cheap_lighting);
            let colour = entry.colour();
            let scale = entry.flicker_scale();
            let player_coloured = is_player_coloured(&light, true);
            let offset = to_jme_offset(light.pos);
            sources.push(LightSource {
                position: [
                    object.position[0] + offset[0],
                    object.position[1] + offset[1],
                    object.position[2] + offset[2],
                ],
                color: colour,
                intensity: OBJECT_LIGHT_INTENSITY * scale,
                radius: thing_light_radius(&light, player_coloured),
                flags: LIGHT_FLAG_OBJECT,
            });
        }
    }

    let hidden = possessed_creature(world);
    state.observe_hidden_creature(hidden);
    if let Some(creatures) = &kwd.creatures {
        for (id, creature) in world.visible_creatures() {
            let Some(definition) = creatures.get(&creature.creature_id) else {
                continue;
            };
            let light = definition.light;
            let apply_owner_colour = hidden != Some(id);
            let Some(base) = thing_light_channels(&light, creature.owner_id, apply_owner_colour) else {
                continue;
            };
            live_creatures.insert(id);
            let entry = state.creatures.entry(id).or_insert_with(|| {
                let mut source = crate::light_modulator::LightSourceState::new(
                    base,
                    light.flags & light_flag::FLICKER != 0,
                );
                if light.flags & light_flag::PULSE != 0 {
                    source.modulator_mut().pulse();
                }
                source.apply_cheap_lighting(cheap_lighting);
                source
            });
            entry.set_base_colour(base);
            entry.apply_cheap_lighting(cheap_lighting);
            let colour = entry.colour();
            let scale = entry.flicker_scale();
            let player_coloured = is_player_coloured(&light, apply_owner_colour);
            let offset = to_jme_offset(light.pos);
            let position = creature.position();
            sources.push(LightSource {
                position: [
                    position[0] + offset[0],
                    position[1] + offset[1],
                    position[2] + offset[2],
                ],
                color: colour,
                intensity: CREATURE_LIGHT_INTENSITY * scale,
                radius: thing_light_radius(&light, player_coloured),
                flags: 0,
            });
        }
    }

    state.objects.retain(|id, _| live_objects.contains(id));
    state.creatures.retain(|id, _| live_creatures.contains(id));

    sources
}

fn collect_effect_lights(effects: &EffectSystem, state: &mut LightState) -> Vec<LightSource> {
    let mut live = std::collections::HashSet::new();
    let mut lights = Vec::new();
    let cheap_lighting = state.cheap_lighting;
    for model in effects.active_models() {
        let light = &model.definition.light;
        let owner = u8::try_from(model.owner_id).unwrap_or(2);
        let Some(base) = thing_light_channels(light, owner, true) else { continue };
        live.insert(model.id);
        let source = state.effects.entry(model.id).or_insert_with(|| {
            let mut source = crate::light_modulator::LightSourceState::new(
                base, OBJECT_LIGHTS_PULSE && light.flags & light_flag::FLICKER != 0,
            );
            if OBJECT_LIGHTS_PULSE && light.flags & light_flag::PULSE != 0 {
                source.modulator_mut().pulse();
            }
            source
        });
        source.set_base_colour(base);
        source.apply_cheap_lighting(cheap_lighting);
        let offset = to_jme_offset(light.pos);
        lights.push(LightSource {
            // Java uses the effect node position rather than the moving
            // submodel on which EffectControl runs.
            position: std::array::from_fn(|i| model.origin[i] + offset[i]),
            color: source.colour(),
            intensity: source.flicker_scale(),
            radius: thing_light_radius(light, is_player_coloured(light, true)),
            flags: 0,
        });
    }
    state.effects.retain(|id, _| live.contains(id));
    lights
}

/// Запечь освещение в вершинные цвета группы (fixed-function путь вместо
/// `DkLighting/Vertex.vert`). Аддитивные батчи (пламя, эффекты) и
/// unlit-батчи (UnitFlower, готовая текстура) не трогаем. Tagged теперь
/// освещается как обычный тайл — `TAG_BASE` добавляется позже
/// (`add_tag_base`), а `TAG_OVERLAY` рисует аддитивная стадия TFACTOR.
fn apply_lighting(
    vertices: &mut [Vertex],
    batches: &[SceneBatch],
    fields: &[&LightField],
    ambient: &AmbientGrid,
    cache: Option<&mut StaticLightCache>,
) {
    let mut ranges: Vec<(usize, usize)> = Vec::new();
    for batch in batches {
        if batch.alpha_additive || batch.unlit || batch.count == 0 {
            continue;
        }
        let end = (batch.start + batch.count).min(vertices.len());
        if batch.start < end {
            ranges.push((batch.start, end));
        }
    }
    let total: usize = ranges.iter().map(|(start, end)| end - start).sum();
    // Кэшированный путь Dynamic-сцены: вклад статики (первое поле) и ambient
    // кэшируются по точной позиции вершины, вклад остальных (движущихся)
    // источников добавляется каждый кадр.
    if let Some(cache) = cache {
        let len = vertices.len();
        if cache.positions.len() != len {
            cache.positions.clear();
            cache.positions.resize(len, [f32::NAN; 3]);
            cache.sums.clear();
            cache.sums.resize(len, [0.0; 3]);
        }
        // Вырезаем диапазоны из буфера вершин и из обоих массивов кэша.
        let mut vertex_slices: Vec<&mut [Vertex]> = Vec::with_capacity(ranges.len());
        let mut position_slices: Vec<&mut [[f32; 3]]> = Vec::with_capacity(ranges.len());
        let mut sum_slices: Vec<&mut [[f32; 3]]> = Vec::with_capacity(ranges.len());
        let mut rest_vertices = vertices;
        let mut rest_positions: &mut [[f32; 3]] = cache.positions.as_mut_slice();
        let mut rest_sums: &mut [[f32; 3]] = cache.sums.as_mut_slice();
        let mut cursor = 0usize;
        for (start, end) in ranges {
            let (_, tail) = rest_vertices.split_at_mut(start - cursor);
            let (vertex_slice, tail) = tail.split_at_mut(end - start);
            rest_vertices = tail;
            let (_, tail) = rest_positions.split_at_mut(start - cursor);
            let (position_slice, tail) = tail.split_at_mut(end - start);
            rest_positions = tail;
            let (_, tail) = rest_sums.split_at_mut(start - cursor);
            let (sum_slice, tail) = tail.split_at_mut(end - start);
            rest_sums = tail;
            cursor = end;
            vertex_slices.push(vertex_slice);
            position_slices.push(position_slice);
            sum_slices.push(sum_slice);
        }
        let workers = std::thread::available_parallelism()
            .map(|count| count.get())
            .unwrap_or(1)
            .min(16);
        let mut hits = 0usize;
        if workers <= 1 || total < 8192 {
            for ((vertex_slice, position_slice), sum_slice) in vertex_slices
                .into_iter()
                .zip(position_slices)
                .zip(sum_slices)
            {
                hits += apply_lighting_cached_slice(
                    vertex_slice,
                    position_slice,
                    sum_slice,
                    fields,
                    ambient,
                );
            }
        } else {
            let target = total.div_ceil(workers);
            let count = vertex_slices.len();
            let mut bounds: Vec<(usize, usize)> = Vec::new();
            let mut accumulated = 0usize;
            let mut start = 0usize;
            for (index, slice) in vertex_slices.iter().enumerate() {
                accumulated += slice.len();
                if bounds.len() + 1 < workers
                    && accumulated >= target * (bounds.len() + 1)
                    && index + 1 < count
                {
                    bounds.push((start, index + 1));
                    start = index + 1;
                }
            }
            bounds.push((start, count));
            // Раскладываем тройки срезов по границам.
            // Раскладка срезов по границам: (вершины, суммы, позиции).
            type Buckets<'a> = (
                Vec<&'a mut [Vertex]>,
                Vec<&'a mut [[f32; 3]]>,
                Vec<&'a mut [[f32; 3]]>,
            );
            let mut buckets: Vec<Buckets> = Vec::new();
            let mut position_slices = position_slices.into_iter().peekable();
            let mut sum_slices = sum_slices.into_iter().peekable();
            let mut vertex_slices = vertex_slices.into_iter();
            let mut bucket = (Vec::new(), Vec::new(), Vec::new());
            let mut next_bound = 0usize;
            for index in 0..count {
                if let Some(vertices) = vertex_slices.next() {
                    bucket.0.push(vertices);
                }
                if let Some(positions) = position_slices.next() {
                    bucket.1.push(positions);
                }
                if let Some(sums) = sum_slices.next() {
                    bucket.2.push(sums);
                }
                if next_bound < bounds.len() && index + 1 == bounds[next_bound].1 {
                    buckets.push(std::mem::take(&mut bucket));
                    next_bound += 1;
                }
            }
            std::thread::scope(|scope| {
                let mut handles = Vec::with_capacity(buckets.len());
                for (vertices, positions, sums) in buckets {
                    handles.push(scope.spawn(move || {
                        let mut hits = 0usize;
                        for ((vertex_slice, position_slice), sum_slice) in
                            vertices.into_iter().zip(positions).zip(sums)
                        {
                            hits += apply_lighting_cached_slice(
                                vertex_slice,
                                position_slice,
                                sum_slice,
                                fields,
                                ambient,
                            );
                        }
                        hits
                    }));
                }
                for handle in handles {
                    hits += handle.join().unwrap_or(0);
                }
            });
        }
        if std::env::var_os("OK_PROFILE_DETAILED").is_some() {
            eprintln!("OK_CACHE lit={} hits={}", total, hits);
        }
        return;
    }
    let workers = std::thread::available_parallelism()
        .map(|count| count.get())
        .unwrap_or(1)
        .min(16);
    // Вырезаем освещаемые диапазоны из общего буфера (они не пересекаются).
    let mut slices: Vec<&mut [Vertex]> = Vec::with_capacity(ranges.len());
    let mut rest = vertices;
    let mut cursor = 0usize;
    for (start, end) in ranges {
        let (_, tail) = rest.split_at_mut(start - cursor);
        let (slice, tail) = tail.split_at_mut(end - start);
        rest = tail;
        cursor = end;
        slices.push(slice);
    }
    if workers <= 1 || total < 8192 || slices.len() < 2 {
        for slice in slices {
            apply_lighting_slice(slice, fields, ambient);
        }
        return;
    }
    // Освещение каждой вершины независимо, поэтому делим диапазоны по
    // потокам. Порядок вершин и значения не меняются — результат тот же,
    // что при последовательном проходе.
    let target = total.div_ceil(workers);
    let slices_len_hint = slices.len();
    let mut chunks: Vec<Vec<&mut [Vertex]>> = Vec::new();
    let mut current: Vec<&mut [Vertex]> = Vec::new();
    let mut accumulated = 0usize;
    for slice in slices {
        accumulated += slice.len();
        current.push(slice);
        if chunks.len() + 1 < workers && accumulated >= target * (chunks.len() + 1) {
            chunks.push(std::mem::take(&mut current));
        }
    }
    if !current.is_empty() {
        chunks.push(current);
    }
    if std::env::var_os("OK_PROFILE_DETAILED").is_some() {
        eprintln!(
            "OK_LIT workers={} total={} slices={} chunks={}",
            workers,
            total,
            slices_len_hint,
            chunks.len()
        );
    }
    std::thread::scope(move |scope| {
        for chunk in chunks {
            scope.spawn(move || {
                for slice in chunk {
                    apply_lighting_slice(slice, fields, ambient);
                }
            });
        }
    });
}

fn apply_lighting_cached_slice(
    vertices: &mut [Vertex],
    positions: &mut [[f32; 3]],
    sums: &mut [[f32; 3]],
    fields: &[&LightField],
    ambient: &AmbientGrid,
) -> usize {
    let mut hits = 0usize;
    for ((vertex, position), sum_slot) in vertices
        .iter_mut()
        .zip(positions.iter_mut())
        .zip(sums.iter_mut())
    {
        let point = [vertex.x, vertex.y, vertex.z];
        let mut sum = if *position == point {
            hits += 1;
            *sum_slot
        } else {
            let mut sum = ambient.at(point[0], point[2]);
            if let Some(field) = fields.first() {
                let contribution = field.contribution(point);
                for channel in 0..3 {
                    sum[channel] += contribution[channel];
                }
            }
            *position = point;
            *sum_slot = sum;
            sum
        };
        for field in &fields[1..] {
            let contribution = field.contribution(point);
            for channel in 0..3 {
                sum[channel] += contribution[channel];
            }
        }
        let alpha = ((vertex.color >> 24) & 0xff) as u8;
        let lit = soft_clamp(sum);
        vertex.color = argb(
            byte_channel(lit[0]),
            byte_channel(lit[1]),
            byte_channel(lit[2]),
            alpha,
        );
    }
    hits
}

fn apply_lighting_slice(
    slice: &mut [Vertex],
    fields: &[&LightField],
    ambient: &AmbientGrid,
) {
    for vertex in slice {
        let alpha = ((vertex.color >> 24) & 0xff) as u8;
        let point = [vertex.x, vertex.y, vertex.z];
        let mut sum = ambient.at(point[0], point[2]);
        for field in fields {
            let contribution = field.contribution(point);
            sum[0] += contribution[0];
            sum[1] += contribution[1];
            sum[2] += contribution[2];
        }
        let lit = soft_clamp(sum);
        vertex.color = argb(
            byte_channel(lit[0]),
            byte_channel(lit[1]),
            byte_channel(lit[2]),
            alpha,
        );
    }
}

fn batch_highlight_base(batch: &SceneBatch) -> u32 {
    if batch.model_highlight {
        ok_game::tile_selection::FLASH_BASE
    } else if batch.tagged {
        TAG_TINT.base
    } else {
        0
    }
}

/// Apply the highlight after lighting, as the D3D texture stage does for its overlay.
fn add_tag_base(vertices: &mut [Vertex], batches: &[SceneBatch]) {
    for batch in batches {
        let base = batch_highlight_base(batch);
        if base == 0 {
            continue;
        }
        let start = batch.start.min(vertices.len());
        let end = (batch.start + batch.count).min(vertices.len());
        for vertex in &mut vertices[start..end] {
            vertex.color = tag_color_with(vertex.color, base);
        }
    }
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

/// Анимированная текстура модели (R30): `fps` из ArtResource и время сцены.
#[derive(Debug, Clone, Copy)]
pub(crate) struct AnimatedTexture {
    pub fps: u32,
    pub time: f32,
}

impl AnimatedTexture {
    fn new(resource: &ok_assets::kwd::art::ArtResource, time: f32) -> Option<Self> {
        creature_view::animated_texture_fps(resource).map(|fps| Self { fps, time })
    }
}

fn trap_mesh_frame(resource: &ok_assets::kwd::art::ArtResource, age: f64, blueprint: bool) -> Option<f32> {
    let ArtResourceData::AnimatingMesh { frames, fps, .. } = resource.data else { return None };
    if frames == 0 || fps == 0 || blueprint {
        return Some(0.0);
    }
    let phase = age.max(0.0) * f64::from(fps);
    Some(if resource.flags & art_resource_flag::DOESNT_LOOP != 0 {
        phase.min(f64::from(frames - 1)) as f32
    } else {
        phase.rem_euclid(f64::from(frames)) as f32
    })
}

/// Текстура группы меша с учётом варианта тайла.
///
/// Выбранная альтернатива должна быть в кеше EngineTextures; иначе остаётся
/// текстура материала (Java при ошибке загрузки материала оставляет старую).
fn group_texture(
    group: &MeshGroup,
    variant: TextureVariant,
    textures: Option<&TextureCache>,
    animation: Option<AnimatedTexture>,
) -> Option<String> {
    let cached = |name: &str| textures.map(|cache| cache.has(name)).unwrap_or(false);
    // R30: `AssetUtils.assignAnimatingTextures` — кадр выбирает
    // `LightingSprite.vert` по `g_Time * Speed`.
    if let Some(animation) = animation {
        if let Some(index) = creature_view::texture_frame_index(
            animation.fps,
            animation.time,
            group.alternative_textures.len(),
        ) {
            if let Some(name) = group.alternative_textures.get(index) {
                if cached(name) {
                    return Some(name.clone());
                }
            }
        }
    }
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
#[allow(clippy::too_many_arguments)]
fn append_mesh(
    groups: &mut Vec<SceneGroup>,
    index_by_key: &mut HashMap<BatchKey, usize>,
    mesh: &MeshData,
    rotation: f32,
    translation: [f32; 3],
    fallback_color: u32,
    textures: Option<&TextureCache>,
    tagged: bool,
    deform: DeformKind,
    variant: TextureVariant,
    animation: Option<AnimatedTexture>,
) {
    append_mesh_material(groups, index_by_key, mesh, rotation, translation, fallback_color,
        textures, tagged, deform, variant, animation, false, false, None);
}

#[allow(clippy::too_many_arguments)]
fn append_highlighted_terrain(
    groups: &mut Vec<SceneGroup>,
    index_by_key: &mut HashMap<BatchKey, usize>,
    mesh: &MeshData,
    rotation: f32,
    translation: [f32; 3],
    fallback_color: u32,
    textures: Option<&TextureCache>,
    tagged: bool,
    flashing: bool,
    variant: TextureVariant,
) {
    // Flash the actual visible terrain top and sides; a floor quad is
    // hidden by solid rock. Only the flashed tile needs two material variants.
    let normal_color = if tagged { tag_color_with(fallback_color, TAG_TINT.overlay) } else { fallback_color };
    append_mesh_material(groups, index_by_key, mesh, rotation, translation, normal_color,
        textures, tagged, DeformKind::Full, variant, None, false, false, flashing.then_some(false));
    if flashing {
        append_mesh_material(groups, index_by_key, mesh, rotation, translation, fallback_color,
            textures, false, DeformKind::Full, variant, None, false, true, Some(true));
    }
}

#[allow(clippy::too_many_arguments)]
fn append_mesh_material(
    groups: &mut Vec<SceneGroup>,
    index_by_key: &mut HashMap<BatchKey, usize>,
    mesh: &MeshData,
    rotation: f32,
    translation: [f32; 3],
    fallback_color: u32,
    textures: Option<&TextureCache>,
    tagged: bool,
    deform: DeformKind,
    variant: TextureVariant,
    animation: Option<AnimatedTexture>,
    blueprint: bool,
    model_highlight: bool,
    flash_phase: Option<bool>,
) {
    let (sin_a, cos_a) = rotation.sin_cos();
    for group in &mesh.groups {
        // Текстура группы должна быть в кеше EngineTextures.
        let tex_name = if blueprint { None } else { group_texture(group, variant, textures, animation) };
        let alpha_blend = blueprint || group.alpha_blend;
        let alpha_additive = !blueprint && group.alpha_additive;
        // EntityViewControl.setBlueprint: untextured blue, alpha 0.4.
        // Текстурные тайлы: белый diffuse (MODULATE затемнил бы текстуру);
        // освещение и tag-тинт считаются позже в apply_lighting/add_tag_base.
        let color = if blueprint {
            argb(0, 0, 204, 102)
        } else if tex_name.is_some() {
            argb(255, 255, 255, 255)
        } else {
            fallback_color
        };
        let key = (
            tex_name.clone().unwrap_or_default(),
            alpha_blend,
            alpha_additive,
            group.double_sided,
            tagged,
            model_highlight,
            false,
            blueprint,
            false,
            deform,
            flash_phase,
        );
        let group_idx = *index_by_key.entry(key).or_insert_with(|| {
            let mut group = scene_group(
                tex_name,
                alpha_blend,
                alpha_additive,
                group.double_sided,
                tagged,
                blueprint,
                false,
                deform,
            );
            group.model_highlight = model_highlight;
            group.flash_phase = flash_phase;
            groups.push(group);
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

/// Применить изгиб рельефа к группе согласно её [`DeformKind`].
fn deform_group(deformer: &Deformer, group: &mut SceneGroup) {
    match group.deform {
        DeformKind::None => {}
        DeformKind::Full => deform::deform_vertices(deformer, &mut group.vertices),
        DeformKind::SurfaceXz => deform::deform_surface_xz(deformer, &mut group.vertices),
    }
}

/// Ортонормированный базис билборда: `right` и `up` в плоскости экрана.
fn billboard_axes(center: [f32; 3], eye: [f32; 3]) -> ([f32; 3], [f32; 3]) {
    let mut view = [
        center[0] - eye[0],
        center[1] - eye[1],
        center[2] - eye[2],
    ];
    let length = (view[0] * view[0] + view[1] * view[1] + view[2] * view[2]).sqrt();
    if length < 1e-6 {
        view = [0.0, 0.0, 1.0];
    } else {
        view = [view[0] / length, view[1] / length, view[2] / length];
    }
    // right = worldUp × view.
    let mut right = [
        view[2] * 1.0 - view[1] * 0.0,
        view[0] * 0.0 - view[2] * 0.0,
        view[1] * 0.0 - view[0] * 1.0,
    ];
    let right_length =
        (right[0] * right[0] + right[1] * right[1] + right[2] * right[2]).sqrt();
    if right_length < 1e-6 {
        right = [1.0, 0.0, 0.0];
    } else {
        right = [
            right[0] / right_length,
            right[1] / right_length,
            right[2] / right_length,
        ];
    }
    // up = view × right.
    let up = [
        view[1] * right[2] - view[2] * right[1],
        view[2] * right[0] - view[0] * right[2],
        view[0] * right[1] - view[1] * right[0],
    ];
    (right, up)
}

fn flower_point(
    center: [f32; 3],
    right: [f32; 3],
    up: [f32; 3],
    x: f32,
    y: f32,
) -> [f32; 3] {
    [
        center[0] + right[0] * x + up[0] * y,
        center[1] + right[1] * x + up[1] * y,
        center[2] + right[2] * x + up[2] * y,
    ]
}

/// Квад UnitFlower: 0.5×0.5 мира, UV как в `UnitFlowerControl.createMesh`
/// (низ-лево 0,1 … верх-право 1,0).
fn push_flower_quad(
    vertices: &mut Vec<Vertex>,
    center: [f32; 3],
    right: [f32; 3],
    up: [f32; 3],
    half: f32,
    color: u32,
) {
    let at = |dx: f32, dy: f32, u: f32, v: f32| {
        let point = flower_point(center, right, up, dx * half, dy * half);
        Vertex {
            x: point[0],
            y: point[1],
            z: point[2],
            color,
            u,
            v,
        }
    };
    vertices.extend([
        at(-1.0, -1.0, 0.0, 1.0),
        at(1.0, -1.0, 1.0, 1.0),
        at(1.0, 1.0, 1.0, 0.0),
    ]);
    vertices.extend([
        at(-1.0, -1.0, 0.0, 1.0),
        at(1.0, 1.0, 1.0, 0.0),
        at(-1.0, 1.0, 0.0, 0.0),
    ]);
}

/// Keep the authoritative shot's tile as the fog gate for all of its model art.
fn shot_visible(world: &ok_game::World, [x, _, z]: [f32; 3]) -> bool {
    ok_game::movement::position_tile([x, z])
        .is_some_and(|(x, y)| world.is_visible(x, y))
}

fn shot_draw_position(shot: &ok_game::world::WorldShot, subtick: f32) -> [f32; 3] {
    std::array::from_fn(|axis| shot.position[axis] + shot.velocity[axis] * subtick)
}

#[derive(Clone, Copy)]
struct EffectMeshTransform {
    position: [f32; 3],
    size: f32,
    sin: [f32; 3],
    cos: [f32; 3],
}

impl EffectMeshTransform {
    fn new(position: [f32; 3], rotation: [f32; 3], size: f32) -> Self {
        let [(sin_x, cos_x), (sin_y, cos_y), (sin_z, cos_z)] = rotation.map(f32::sin_cos);
        Self { position, size, sin: [sin_x, sin_y, sin_z], cos: [cos_x, cos_y, cos_z] }
    }

    fn point(self, p: [f32; 3]) -> [f32; 3] {
        let [sin_x, sin_y, sin_z] = self.sin;
        let [cos_x, cos_y, cos_z] = self.cos;
        let [x, y, z] = p.map(|v| v * self.size);
        let (y, z) = (y * cos_x - z * sin_x, y * sin_x + z * cos_x);
        let (x, z) = (x * cos_y + z * sin_y, -x * sin_y + z * cos_y);
        let (x, y) = (x * cos_z - y * sin_z, x * sin_z + y * cos_z);
        [x + self.position[0], y + self.position[1], z + self.position[2]]
    }
}

fn append_thunderbolt(
    groups: &mut Vec<SceneGroup>,
    index_by_key: &mut HashMap<BatchKey, usize>,
    position: [f32; 3],
    age: f32,
    camera_eye: [f32; 3],
) {
    append_thunderbolt_with_transform(groups, index_by_key,
        EffectMeshTransform::new(position, [0.0; 3], 1.0), age, camera_eye);
}

fn append_thunderbolt_with_transform(
    groups: &mut Vec<SceneGroup>,
    index_by_key: &mut HashMap<BatchKey, usize>,
    transform: EffectMeshTransform,
    age: f32,
    camera_eye: [f32; 3],
) {
    let position = transform.position;
    // Java LightningBoltMesh and LightningBoltControl: two axial ribbons
    // around a wandering path, pointing up three tiles from the strike.
    const SEGMENTS: usize = 12;
    const HEIGHT: f32 = 3.0;
    const JITTER: f32 = 0.2;
    let step = (age * 20.0).floor().max(0.0) as u64;
    let seed = u64::from(position[0].to_bits())
        ^ u64::from(position[2].to_bits()).rotate_left(19)
        ^ step.wrapping_mul(0x9E37_79B9_7F4A_7C15);
    let mut rng = crate::effects::Rng::new(seed);
    let mut path = [0.0; SEGMENTS + 1];
    for i in 1..=SEGMENTS {
        path[i] = (path[i - 1] + rng.next_range(-0.6 * JITTER, 0.6 * JITTER))
            .clamp(-JITTER, JITTER);
    }
    let intensity = rng.next_range(0.55, 1.0);
    let (x, z) = (position[2] - camera_eye[2], camera_eye[0] - position[0]);
    let horizontal = x.hypot(z);
    let (x, z) = if horizontal > 1e-6 { (x / horizontal, z / horizontal) } else { (1.0, 0.0) };
    let key = (String::new(), true, true, true, false, false, false, true, false, DeformKind::None, None);
    let index = *index_by_key.entry(key).or_insert_with(|| {
        groups.push(scene_group(None, true, true, true, false, true, false, DeformKind::None));
        groups.len() - 1
    });
    for (width, rgba) in [(0.03, [0.9, 0.95, 1.0, 1.0]), (0.14, [0.45, 0.6, 1.0, 0.5])] {
        let vertex = |point: usize, stripe: i32| {
            let offset = path[point] + width * stripe as f32;
            let fade = ((SEGMENTS - point) as f32 / 3.0).min(1.0);
            // D3D's unlit additive path uses ONE+ONE. Bake the Java
            // SRC_ALPHA multiplier into the diffuse RGB, including edges.
            let weight = if stripe == 0 { rgba[3] * intensity * fade } else { 0.0 };
            let rgb: [u8; 3] = std::array::from_fn(|i| (rgba[i] * weight * 255.0) as u8);
            let [x, y, z] = transform.point([x * offset, HEIGHT * point as f32 / SEGMENTS as f32, z * offset]);
            Vertex {
                x, y, z,
                color: argb(rgb[0], rgb[1], rgb[2], 255),
                u: 0.0, v: 0.0,
            }
        };
        for point in 0..SEGMENTS {
            for stripe in -1..=0 {
                let (a, b) = (vertex(point, stripe), vertex(point, stripe + 1));
                let (c, d) = (vertex(point + 1, stripe), vertex(point + 1, stripe + 1));
                groups[index].vertices.extend([a, b, d, a, d, c]);
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn append_shot_art(
    groups: &mut Vec<SceneGroup>,
    index_by_key: &mut HashMap<BatchKey, usize>,
    resource: &ArtResource,
    position: [f32; 3],
    rotation: f32,
    age: f32,
    textures: Option<&TextureCache>,
    meshes: Option<&mut MeshCache>,
    camera_eye: [f32; 3],
) {
    use ok_assets::kwd::art::ArtResourceType;
    match resource.data {
        ArtResourceData::Mesh { .. } | ArtResourceData::AnimatingMesh { .. } => {
            let Some(cache) = meshes else { return };
            let presented = trap_mesh_frame(resource, f64::from(age), false)
                .and_then(|frame| cache.get_frame(&resource.name, frame));
            let Some(mesh) = presented.as_ref().or_else(|| cache.get(&resource.name)) else { return };
            append_mesh(groups, index_by_key, mesh, rotation, position, 0xFFFF_FFFF,
                textures, false, DeformKind::None, TextureVariant::Default,
                AnimatedTexture::new(resource, age));
        }
        ArtResourceData::Sprite { width, height, frames } => {
            let Some(cache) = textures else { return };
            let split = effect_frames(cache, &resource.name, resource.flags & art_resource_flag::ANIMATING_TEXTURE != 0);
            if split.is_empty() { return; }
            let (tex, u) = if split.len() > 1 || split[0] != resource.name {
                (&split[effect_animation_frame(split.len(), age, 0, true)], [0.0, 1.0])
            } else {
                let count = frames.max(1) as usize;
                let index = effect_animation_frame(count, age, 0, true);
                (&split[0], [index as f32 / count as f32, (index + 1) as f32 / count as f32])
            };
            append_sprite_quad(groups, Some(index_by_key), position, [width, height], 0xFFFF_FFFF,
                tex, resource.r#type == Some(ArtResourceType::AdditiveAlpha),
                billboard_axes(position, camera_eye), u);
        }
        ArtResourceData::ProceduralMesh { id: 2, .. } => {
            append_thunderbolt(groups, index_by_key, position, age, camera_eye);
        }
        _ => {}
    }
}

/// Квад-билборд `width x height` (в тайлах) с центром в `center`,
/// развёрнутый к камере: так Java рисует спрайт выстрела
/// (`ShotLoader.createSprite` + `BillboardControl`, размер из записи).
#[allow(clippy::too_many_arguments)]
fn append_sprite_quad(
    groups: &mut Vec<SceneGroup>,
    index_by_key: Option<&mut HashMap<BatchKey, usize>>,
    center: [f32; 3],
    size: [f32; 2],
    color: u32,
    texture: &str,
    additive: bool,
    (right, up): ([f32; 3], [f32; 3]),
    [u0, u1]: [f32; 2],
) {
    let mut new_group = || {
        groups.push(scene_group(
            Some(texture.to_string()),
            true,
            additive,
            true,
            false,
            true,
            false,
            DeformKind::None,
        ));
        groups.len() - 1
    };
    let group_idx = if let Some(index) = index_by_key {
        let key = (
            texture.to_string(),
            true,
            additive,
            true,
            false,
            false,
            false,
            true,
            false,
            DeformKind::None,
            None,
        );
        *index.entry(key).or_insert_with(new_group)
    } else {
        new_group()
    };
    let (half_w, half_h) = (size[0] * 0.5, size[1] * 0.5);
    let at = |sx: f32, sy: f32, u: f32, v: f32| Vertex {
        x: center[0] + right[0] * sx * half_w + up[0] * sy * half_h,
        y: center[1] + right[1] * sx * half_w + up[1] * sy * half_h,
        z: center[2] + right[2] * sx * half_w + up[2] * sy * half_h,
        color,
        u,
        v,
    };
    groups[group_idx].vertices.extend([
        at(-1.0, -1.0, u0, 1.0),
        at(1.0, -1.0, u1, 1.0),
        at(1.0, 1.0, u1, 0.0),
        at(-1.0, -1.0, u0, 1.0),
        at(1.0, 1.0, u1, 0.0),
        at(-1.0, 1.0, u0, 0.0),
    ]);
}

/// Билинейный сэмпл ARGB-текстуры, как `texture2D` на GPU. Координаты в
/// [0,1], `v` — сверху вниз (как у D3D-текстуры).
fn flower_sample(pixels: &[u32], width: u32, height: u32, u: f32, v: f32) -> [f32; 4] {
    if width == 0 || height == 0 {
        return [0.0; 4];
    }
    let x = (u * width as f32 - 0.5).clamp(0.0, (width - 1) as f32);
    let y = (v * height as f32 - 0.5).clamp(0.0, (height - 1) as f32);
    let x0 = x.floor() as u32;
    let y0 = y.floor() as u32;
    let x1 = (x0 + 1).min(width - 1);
    let y1 = (y0 + 1).min(height - 1);
    let fx = x - x0 as f32;
    let fy = y - y0 as f32;
    let channel = |pixel: u32, shift: u32| ((pixel >> shift) & 0xff) as f32 / 255.0;
    let read = |xx: u32, yy: u32| {
        let pixel = pixels[(yy * width + xx) as usize];
        [
            channel(pixel, 16),
            channel(pixel, 8),
            channel(pixel, 0),
            channel(pixel, 24),
        ]
    };
    let p00 = read(x0, y0);
    let p10 = read(x1, y0);
    let p01 = read(x0, y1);
    let p11 = read(x1, y1);
    std::array::from_fn(|c| {
        let top = p00[c] + (p10[c] - p00[c]) * fx;
        let bottom = p01[c] + (p11[c] - p01[c]) * fx;
        top + (bottom - top) * fy
    })
}

/// `finalColor = src + dst * (1 - src.a)` из `UnitFlower.frag`.
fn flower_over(src: [f32; 4], dst: [f32; 4]) -> [f32; 4] {
    std::array::from_fn(|c| src[c] + dst[c] * (1.0 - src[3]))
}

fn flower_smoothstep(edge0: f32, edge1: f32, x: f32) -> f32 {
    let t = ((x - edge0) / (edge1 - edge0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// Порт `UnitFlower.frag`: центр `SL-XX` кладётся первым, кольцо `H-0N`
/// поверх него, результат умножается на цвет игрока, затем дуга опыта
/// вычитает 0.2. Текстуры — оригинальные `GUI/moods/*` из EngineTextures.
///
/// Результат собирается один раз на комбинацию (здоровье, иконка, цвет,
/// шаг опыта) и кладётся в `TextureCache`; рендер лениво создаёт из него
/// D3D-текстуру.
fn compose_unit_flower(
    textures: &TextureCache,
    health_index: u8,
    icon: Option<&str>,
    objective_icon: Option<&str>,
    color: [u8; 3],
    experience: f32,
) -> Option<String> {
    let health_name = format!("GUI/moods/H-0{health_index}");
    let (health_width, health_height, health_pixels) = textures.get(&health_name)?;
    let center = icon.and_then(|name| textures.get(name));
    // `UnitFlower.frag` OBJECTIVE_TEXTURE: отдельный слой на весь квад
    // поверх центра и кольца здоровья (`CreatureFlowerControl
    // .getObjectiveIcon` — иконка объектива игрока на существе).
    let objective = objective_icon.and_then(|name| textures.get(name));
    let bucket = (experience.clamp(0.0, 1.0) * 127.0).round() as u8;
    let experience = f32::from(bucket) / 127.0;
    let name = format!(
        "__unit_flower/{health_index}/{}/{}/{r:02x}{g:02x}{b:02x}/{bucket}",
        icon.unwrap_or("-"),
        objective_icon.unwrap_or("-"),
        r = color[0],
        g = color[1],
        b = color[2],
    );
    if textures.get(&name).is_some() {
        return Some(name);
    }
    let size = 64u32;
    let tint = [
        f32::from(color[0]) / 255.0,
        f32::from(color[1]) / 255.0,
        f32::from(color[2]) / 255.0,
    ];
    let mut pixels = vec![0u32; (size * size) as usize];
    for y in 0..size {
        for x in 0..size {
            let u = (x as f32 + 0.5) / size as f32;
            let v = (y as f32 + 0.5) / size as f32;
            // Центр и кольцо сэмплируются из центральной половины квада.
            let uc = (u - 0.5) * 2.0 + 0.5;
            let vc = (v - 0.5) * 2.0 + 0.5;
            let mut final_color = [0.0f32; 4];
            if (0.0..=1.0).contains(&uc) && (0.0..=1.0).contains(&vc) {
                if let Some((w, h, px)) = &center {
                    let sample = flower_sample(px, *w, *h, uc, 1.0 - vc);
                    final_color = flower_over(sample, final_color);
                }
                let sample = flower_sample(&health_pixels, health_width, health_height, uc, 1.0 - vc);
                final_color = flower_over(sample, final_color);
            }
            // Слой объектива — на весь квад и только при значимой альфе
            // (`if (objectiveTextureColor[3] > 0.075)` в шейдере).
            if let Some((ow, oh, opx)) = &objective {
                let sample = flower_sample(opx, *ow, *oh, u, 1.0 - v);
                if sample[3] > 0.075 {
                    final_color = flower_over(sample, final_color);
                }
            }
            for channel in 0..3 {
                final_color[channel] *= tint[channel];
            }
            // Дуга опыта (`EXPERIENCE` в шейдере).
            let p = [2.0 * u - 1.0, 2.0 * v - 1.0];
            let distance = (p[0] * p[0] + p[1] * p[1]).sqrt();
            let radius = 0.33f32;
            let arc = 1.0 - experience;
            let mut angle = p[0].atan2(p[1]) * (1.0 / std::f32::consts::PI) * 0.5 - 0.5;
            angle -= angle.floor();
            let width = 1.0 / size as f32;
            let circle = flower_smoothstep(radius + width, radius - width, distance);
            let segment = if arc >= angle { 1.0 } else { 0.0 };
            let covered = if arc >= 1.0 { 1.0 } else { segment };
            if circle * covered == 1.0 {
                for channel in &mut final_color[..3] {
                    *channel -= 0.2;
                }
            }
            let to_byte = |value: f32| (value.clamp(0.0, 1.0) * 255.0 + 0.5) as u32;
            pixels[(y * size + x) as usize] = (to_byte(final_color[3]) << 24)
                | (to_byte(final_color[0]) << 16)
                | (to_byte(final_color[1]) << 8)
                | to_byte(final_color[2]);
        }
    }
    textures.put(&name, size, size, pixels);
    Some(name)
}

/// R22: цветок над существом — порт `CreatureFlowerControl`/`UnitFlowerControl`:
/// билборд с оригинальными текстурами `H-0N` и `SL-XX`, тонированный цветом
/// владельца.
#[allow(clippy::too_many_arguments)]
fn flower_center_icon(level: u8, carrying_gold: bool, activity_phase: bool) -> String {
    if carrying_gold && activity_phase {
        "GUI/moods/SJ-Take_Gold".into()
    } else {
        format!("GUI/moods/SL-{level:02}")
    }
}

fn append_flower(
    groups: &mut Vec<SceneGroup>,
    index_by_key: &mut HashMap<BatchKey, usize>,
    textures: &TextureCache,
    center: [f32; 3],
    camera_eye: [f32; 3],
    owner: [u8; 3],
    health_index: u8,
    center_icon: &str,
    experience: f32,
    objective_icon: Option<&str>,
) {
    let Some(texture) = compose_unit_flower(
        textures,
        health_index,
        Some(center_icon),
        objective_icon,
        owner,
        experience,
    )
    else {
        return;
    };
    // UnitFlower в Java: `setDepthTest(false)` и собственная текстура —
    // сцену не освещать, поверх мира. Это отдельные флаги, а не `tagged`
    // (tagged теперь только выделение тайла).
    let key = (
        texture.clone(),
        true,
        false,
        true,
        false,
        true,
        true,
        false,
        true,
        DeformKind::None,
        None,
    );
    let group_idx = *index_by_key.entry(key).or_insert_with(|| {
        groups.push(scene_group(
            Some(texture),
            true,
            false,
            true,
            false,
            true,
            true,
            DeformKind::None,
        ));
        groups.len() - 1
    });
    let (right, up) = billboard_axes(center, camera_eye);
    // `createMesh(0.5f, 0.5f)`: полуразмер 0.25.
    push_flower_quad(
        &mut groups[group_idx].vertices,
        center,
        right,
        up,
        0.25,
        0xffff_ffff,
    );
}

/// R22: показать цветок выбранным/раненым/недееспособным существам.
fn append_creature_flowers(
    groups: &mut Vec<SceneGroup>,
    index_by_key: &mut HashMap<BatchKey, usize>,
    world: &ok_game::World,
    textures: &TextureCache,
    camera_eye: [f32; 3],
    views: &CreatureViews,
    anim_time: f32,
) {
    // Вселённое существо скрыто из вида (`setHiddenEntity` у Java):
    // ни модели, ни цветка у него не рисуем.
    let local_possessing = world
        .keeper(LOCAL_PLAYER)
        .is_some_and(|keeper| keeper.is_possession());
    for (id, creature) in world.visible_creatures() {
        if creature.hand_carried() {
            continue;
        }
        if local_possessing && creature.possessed_movement().is_some() {
            continue;
        }
        let Some(health) = creature.health else { continue };
        let selected = ok_game::movement::position_tile(creature.pose.position)
            .and_then(|(x, y)| world.tile(x, y))
            .is_some_and(|tile| tile.is_selected(LOCAL_PLAYER));
        let damaged = health.current < health.maximum;
        let impaired = creature.condition != CreatureCondition::Mobile
            || creature.is_falling()
            || creature.is_imprisoned()
            || creature.is_tortured();
        // Объектив игрока сам по себе показывает цветок: иначе метка
        // Kill/Imprison/Convert была бы видна, только когда существо
        // выбрано или ранено.
        if !creature_view::flower_visible(selected, damaged, impaired)
            && creature.player_objective().is_none()
            && !views.scripted_flower_visible(id, anim_time)
        {
            continue;
        }
        // `CreatureFlowerControl.getHeight`: центр квада на высоте существа
        // (меш `createMesh` центрирован по y на `getHeight()`).
        let mut center = [
            creature.pose.position[0],
            creature.position()[1] + creature.height,
            creature.pose.position[1],
        ];
        // Жертва на настенном колесе висит перед колесом, в сторону комнаты:
        // `TortureWheelSpinControl` сдвигает её модель на
        // `WALL_WHEEL_VICTIM_DISTANCE` от колеса по направлению от его
        // позиции к центру тайла. Цветок следует за сдвинутой моделью.
        if creature.is_tortured() {
            if let Some(tile) = ok_game::movement::position_tile(creature.pose.position) {
                let wheel = world.objects().find_map(|(_, object)| {
                    (object.object_id == ok_game::world::OBJECT_TORTURE_WHEEL_ID
                        && object.position[1] > ok_game::world::FLOOR_HEIGHT
                        && ok_game::movement::position_tile([
                            object.position[0],
                            object.position[2],
                        ]) == Some(tile))
                    .then_some(object.position)
                });
                if let Some(wheel) = wheel {
                    let towards = [
                        f32::from(tile.0) - wheel[0],
                        f32::from(tile.1) - wheel[2],
                    ];
                    let length = towards[0].hypot(towards[1]);
                    if length > 0.0 {
                        const WALL_WHEEL_VICTIM_DISTANCE: f32 = 0x1C2 as f32 / 4096.0;
                        center[0] += towards[0] / length * WALL_WHEEL_VICTIM_DISTANCE;
                        center[2] += towards[1] / length * WALL_WHEEL_VICTIM_DISTANCE;
                    }
                }
            }
        }
        let experience = if creature.experience_to_next_level > 0 {
            (creature.experience as f32 / creature.experience_to_next_level as f32)
                .clamp(0.0, 1.0)
        } else {
            0.0
        };
        // `CreatureFlowerControl.getObjectiveIcon`: Convert/Imprison —
        // `Imprison`, Kill — `Objective` с портал-гемом и `Objective-2`
        // без. Набора портал-гемов из `ok-render` не видно (`pub(crate)`
        // в `world.rs`), поэтому Kill всегда рисуем вариантом без гема.
        let objective_icon = match creature.player_objective() {
            Some(2 | 3) => Some("GUI/moods/Imprison"),
            Some(1) => Some("GUI/moods/Objective-2"),
            _ => None,
        };
        let center_icon = flower_center_icon(
            creature.level,
            world.gold_work_target(id).is_some(),
            ((anim_time / 0.5) as u64) % 2 == 1,
        );
        append_flower(
            groups,
            index_by_key,
            textures,
            center,
            camera_eye,
            player_color(creature.owner_id),
            creature_view::flower_health_index(health.current, health.maximum),
            &center_icon,
            experience,
            objective_icon,
        );
    }
}

/// AssetUtils.getTextureFrames: до первого пропуска, максимум 32 кадра.
fn effect_frames(cache: &TextureCache, name: &str, animated: bool) -> Vec<String> {
    if animated {
        let frames: Vec<_> = (0..32).map(|i| format!("{name}{i}"))
            .take_while(|frame| cache.has(frame)).collect();
        if !frames.is_empty() { return frames; }
    }
    if cache.has(name) { vec![name.to_owned()] } else { Vec::new() }
}

/// Match ParticleEmitter's FLAT-over-velocity precedence. A degenerate
/// velocity (parallel to the view ray, or at rest) falls back to a normal quad.
fn particle_axes(
    billboard: ([f32; 3], [f32; 3]),
    flat: bool,
    velocity_aligned: bool,
    velocity: [f32; 3],
    angle: f32,
) -> ([f32; 3], [f32; 3]) {
    let (mut right, mut up) = billboard;
    if flat {
        right = [1.0, 0.0, 0.0];
        up = [0.0, 0.0, -1.0];
    } else if velocity_aligned {
        let dot = |a: [f32; 3], b: [f32; 3]| a.into_iter().zip(b).map(|(a, b)| a * b).sum::<f32>();
        let (x, y) = (dot(right, velocity), dot(up, velocity));
        let length = x.hypot(y);
        if length > 1e-6 {
            return (
                std::array::from_fn(|i| (right[i] * y - up[i] * x) / length),
                std::array::from_fn(|i| (right[i] * x + up[i] * y) / length),
            );
        }
    }
    let (sin, cos) = angle.sin_cos();
    (
        std::array::from_fn(|i| right[i] * cos + up[i] * sin),
        std::array::from_fn(|i| up[i] * cos - right[i] * sin),
    )
}

fn effect_animation_frame(frames: usize, age: f32, initial: usize, looping: bool) -> usize {
    if frames <= 1 {
        return 0;
    }
    let step = (4096 / frames).max(1) as u64;
    let tick = (f64::from(age) * 20.0 + 1e-6).floor().max(0.0) as u64;
    let phase = (initial as u64 % 4096).saturating_add(tick.saturating_mul(step));
    let phase = if looping { phase % 4096 } else { phase.min(4095) };
    ((phase * frames as u64) / 4096) as usize
}

/// VisualEffect.load attaches its own art in addition to any generated emitters.
fn append_effect_models(
    groups: &mut Vec<SceneGroup>,
    index_by_key: &mut HashMap<BatchKey, usize>,
    effects: &EffectSystem,
    textures: Option<&TextureCache>,
    mut meshes: Option<&mut MeshCache>,
    camera_eye: [f32; 3],
) {
    for model in effects.active_models() {
        let Some(resource) = model.definition.art_resource.as_ref().filter(|r| !r.is_null()) else {
            continue;
        };
        use ok_assets::kwd::art::ArtResourceType;
        match resource.r#type {
            Some(ArtResourceType::Mesh | ArtResourceType::AnimatingMesh) => {
                let Some(cache) = meshes.as_deref_mut() else { continue };
                let (frame, scale) = match resource.data {
                    ArtResourceData::AnimatingMesh { frames, fps, .. } => {
                        let phase = model.age * (if fps == 0 { 30 } else { fps }) as f32;
                        let frame = if frames <= 1 {
                            0.0
                        } else if resource.flags & art_resource_flag::DOESNT_LOOP != 0 {
                            phase.min((frames - 1) as f32)
                        } else {
                            phase.rem_euclid(frames as f32)
                        };
                        (Some(frame), model.scale)
                    }
                    // EffectControl.setSpatial overrides the direct mesh scale.
                    ArtResourceData::Mesh { .. } => (None, model.scale),
                    _ => (None, model.scale),
                };
                let animated = frame.and_then(|frame| cache.get_frame(&resource.name, frame));
                let Some(mesh) = animated.as_ref().or_else(|| cache.get(&resource.name)) else {
                    continue;
                };
                append_effect_mesh(
                    groups, index_by_key, mesh, model.position, [0.0, model.yaw, 0.0],
                    scale, [1.0; 4], textures,
                );
            }
            Some(ArtResourceType::Alpha | ArtResourceType::AdditiveAlpha | ArtResourceType::Sprite) => {
                let Some(cache) = textures else { continue };
                let frames = effect_frames(cache, &resource.name, resource.flags & art_resource_flag::ANIMATING_TEXTURE != 0);
                if frames.is_empty() {
                    continue;
                }
                let initial = if resource.flags & art_resource_flag::RANDOM_START_FRAME != 0 {
                    (model.id.wrapping_mul(0x9E37_79B9) as usize) & 4095
                } else { 0 };
                let frame = effect_animation_frame(
                    frames.len(), model.age, initial, resource.flags & art_resource_flag::DOESNT_LOOP == 0,
                );
                let (sin, cos) = model.yaw.sin_cos();
                let flat = resource.flags & art_resource_flag::FLAT != 0;
                let up = if flat { [sin, 0.0, cos] } else { [0.0, 1.0, 0.0] };
                let center = std::array::from_fn(|i| model.position[i] + up[i] * model.scale * 0.5);
                // Java's EffectGeometry explicitly opts out of batching. Give
                // each translucent model its own depth-sort entry even when the
                // texture is shared with another overlapping effect.
                append_sprite_quad(
                    groups, None, center, [model.scale; 2], 0xFFFF_FFFF,
                    &frames[frame], resource.r#type == Some(ArtResourceType::AdditiveAlpha),
                    ([cos, 0.0, -sin], up), [0.0, 1.0],
                );
            }
            Some(ArtResourceType::ProceduralMesh)
                if matches!(resource.data, ArtResourceData::ProceduralMesh { id: 2, .. }) =>
            {
                append_thunderbolt(groups, index_by_key, model.position, model.age, camera_eye);
            }
            _ => {}
        }
    }
}

#[derive(Debug, PartialEq)]
enum EffectParticleMeshVisual<'a> {
    Kmf { name: &'a str },
    Thunderbolt,
}

fn effect_particle_mesh_visual<'a>(
    art: Option<&'a ok_assets::kwd::art::ArtResource>,
    mesh_override: Option<&'a str>,
) -> Option<EffectParticleMeshVisual<'a>> {
    // Collection debris uses the exported part, not the shared element's art.
    if let Some(name) = mesh_override.filter(|name| !name.is_empty()) {
        return Some(EffectParticleMeshVisual::Kmf { name });
    }
    let art = art?;
    if art.r#type == Some(ArtResourceType::ProceduralMesh) {
        return matches!(art.data, ArtResourceData::ProceduralMesh { id: 2, .. })
            .then_some(EffectParticleMeshVisual::Thunderbolt);
    }
    if art.name.is_empty() || !matches!(art.r#type, Some(ArtResourceType::Mesh | ArtResourceType::AnimatingMesh)) {
        return None;
    }
    // EffectEmitter starts a composer on the actual loaded spatial, even an
    // exported collection fragment or an ordinarily named MESH resource.
    Some(EffectParticleMeshVisual::Kmf { name: &art.name })
}

/// R26: частицы эффектов (`EffectParticleEmitter` в Java).
///
/// Билборд-частицы (спрайты) идут квадом к камере; меш-частицы рисуются
/// мешем `ArtResource` в мировом ориентире: поворот по X/Y/Z из
/// `EffectMesh`-углов частицы, масштаб `size`, перенос в позицию. Позиция,
/// размер и цвет берутся из `EffectSystem::render_data`; текстура группы
/// меша — `ArtResource` элемента.
fn append_effect_particles(
    groups: &mut Vec<SceneGroup>,
    index_by_key: &mut HashMap<BatchKey, usize>,
    effects: &EffectSystem,
    textures: Option<&TextureCache>,
    mut meshes: Option<&mut MeshCache>,
    camera_eye: [f32; 3],
) {
    append_effect_models(groups, index_by_key, effects, textures, meshes.as_deref_mut(), camera_eye);
    let mut sprites = HashMap::new();
    for particle in effects.render_data() {
        if particle.size <= 0.0 {
            continue;
        }
        if particle.mesh {
            let art = effects.catalog().element(particle.element_id).and_then(|element| element.art_resource.as_ref());
            let Some(visual) = effect_particle_mesh_visual(art, particle.mesh_override.as_deref()) else {
                continue;
            };
            match visual {
                EffectParticleMeshVisual::Thunderbolt => append_thunderbolt_with_transform(
                    groups, index_by_key,
                    EffectMeshTransform::new(particle.position, particle.rotation, particle.size),
                    particle.age, camera_eye,
                ),
                EffectParticleMeshVisual::Kmf { name } => {
                    let Some(cache) = meshes.as_deref_mut() else { continue; };
                    let animated = cache.get_effect_particle_pose(name, &particle.mesh_poses);
                    let Some(mesh) = animated.as_ref().or_else(|| cache.get(name)) else { continue; };
                    append_effect_mesh(
                        groups, index_by_key, mesh, particle.position, particle.rotation,
                        particle.size, particle.color, textures,
                    );
                }
            }
            continue;
        }
        let Some(element) = effects.catalog().element(particle.element_id) else {
            continue;
        };
        let Some(resource) = element.art_resource.as_ref() else {
            continue;
        };
        if resource.name.is_empty() {
            continue;
        }
        let Some(cache) = textures else { continue };
        let frames = sprites.entry(particle.element_id).or_insert_with(||
            effect_frames(cache, &resource.name, resource.flags & art_resource_flag::ANIMATING_TEXTURE != 0));
        if frames.is_empty() { continue; }
        let phase = particle.random_image.unwrap_or(particle.life_fraction);
        let frame = ((phase * frames.len() as f32) as usize).min(frames.len() - 1);
        let tex = Some(frames[frame].clone());
        let channel = |value: f32| (value.clamp(0.0, 1.0) * 255.0) as u8;
        let color = argb(
            channel(particle.color[0]),
            channel(particle.color[1]),
            channel(particle.color[2]),
            channel(particle.color[3]),
        );
        // Particle.j3md не использует освещение геометрии.
        let key = (
            tex.clone().unwrap_or_default(),
            true,
            particle.additive,
            true,
            false,
            false,
            false,
            true,
            false,
            DeformKind::None,
            None,
        );
        let group_idx = *index_by_key.entry(key).or_insert_with(|| {
            groups.push(scene_group(
                tex,
                true,
                particle.additive,
                true,
                false,
                true,
                false,
                DeformKind::None,
            ));
            groups.len() - 1
        });
        let (right, up) = particle_axes(
            billboard_axes(particle.position, camera_eye),
            resource.flags & art_resource_flag::FLAT != 0,
            element.flags & ok_assets::kwd::catalog2::effect_element_flag::ROTATE_TO_MOVEMENT_DIRECTION != 0,
            particle.velocity,
            particle.rotation[2],
        );
        let half = particle.size * 0.5;
        let corner = |sx: f32, sy: f32| Vertex {
            x: particle.position[0] + right[0] * sx * half + up[0] * sy * half,
            y: particle.position[1] + right[1] * sx * half + up[1] * sy * half,
            z: particle.position[2] + right[2] * sx * half + up[2] * sy * half,
            color,
            u: if sx < 0.0 { 0.0 } else { 1.0 },
            v: if sy < 0.0 { 1.0 } else { 0.0 },
        };
        groups[group_idx].vertices.extend([
            corner(-1.0, -1.0),
            corner(1.0, -1.0),
            corner(1.0, 1.0),
            corner(-1.0, -1.0),
            corner(1.0, 1.0),
            corner(-1.0, 1.0),
        ]);
    }
}

/// Меш-частица эффекта: вершины меша поворачиваются по X, Y и Z
/// (`EffectMesh`-углы частицы) и масштабируются `size`, затем переносятся в
/// позицию. Цвет частицы идёт в вершины, как у билборда.
#[allow(clippy::too_many_arguments)]
fn append_effect_mesh(
    groups: &mut Vec<SceneGroup>,
    index_by_key: &mut HashMap<BatchKey, usize>,
    mesh: &MeshData,
    position: [f32; 3],
    rotation: [f32; 3],
    size: f32,
    color: [f32; 4],
    textures: Option<&TextureCache>,
) {
    let transform = EffectMeshTransform::new(position, rotation, size);
    let channel = |value: f32| (value.clamp(0.0, 1.0) * 255.0) as u8;
    let argb_color = argb(
        channel(color[0]),
        channel(color[1]),
        channel(color[2]),
        channel(color[3]),
    );
    for group in &mesh.groups {
        let tex_name = group_texture(group, TextureVariant::Default, textures, None);
        let key = (
            tex_name.clone().unwrap_or_default(),
            group.alpha_blend,
            group.alpha_additive,
            group.double_sided,
            false,
            false,
            false,
            false,
            false,
            DeformKind::None,
            None,
        );
        let group_idx = *index_by_key.entry(key).or_insert_with(|| {
            groups.push(scene_group(
                tex_name,
                group.alpha_blend,
                group.alpha_additive,
                group.double_sided,
                false,
                false,
                false,
                DeformKind::None,
            ));
            groups.len() - 1
        });
        for idx in &group.indices {
            let Some(p) = group.positions.get(*idx as usize) else {
                continue;
            };
            let uv = group.uvs.get(*idx as usize).copied().unwrap_or([0.0, 0.0]);
            let [x, y, z] = transform.point(*p);
            groups[group_idx].vertices.push(Vertex {
                x,
                y,
                z,
                color: argb_color,
                u: uv[0],
                v: uv[1],
            });
        }
    }
}

/// Материал поверхности воды/лавы: (имя текстуры, цвет вершин, кадр
/// анимированной текстуры). Общий для обычных водоёмов и водоёмов Temple
/// (`TempleConstructor` берёт `GameMap.getWater`).
fn water_surface_material(
    terrain: &ok_assets::kwd::terrain::Terrain,
    textures: Option<&TextureCache>,
    anim_time: f32,
) -> (Option<String>, u32, bool) {
    let is_water = terrain.has_flag(terrain_flag::WATER);
    let top = terrain.top_resource.as_ref();
    let mut tex_name = top
        .map(|res| res.name.clone())
        .filter(|name| textures.map(|cache| cache.has(name)).unwrap_or(false));
    let mut animated = false;
    let mut alpha = 255u8;
    // Water.CLASSIC builds an animated PNG atlas. Its compositing mode is
    // chosen once from the FIRST frame's ColorModel, not from the decoded
    // pixels of whichever frame happens to be displayed at this moment.
    // Water.java's separate lava branch uses only the base texture; its
    // geometry still waves independently in build_surface_animated.
    if is_water {
        if let Some((res, cache)) = top.zip(textures) {
            if res.flags & art_resource_flag::ANIMATING_TEXTURE != 0
                && res.flags & art_resource_flag::USE_ANIMATING_TEXTURE_FOR_SELECTION == 0
            {
                let base = &res.name;
                let frames = water::texture_frame_count(|suffix| cache.has(&format!("{base}{suffix}")));
                if frames > 0 {
                    let first = format!("{base}0");
                    if res.r#type == Some(ArtResourceType::Alpha)
                        && cache.source_alpha_channel(&first) == Some(false)
                    {
                        alpha = 191; // AWT AlphaComposite.SRC, 0.75
                    }
                    let speed = water::texture_animation_speed(res);
                    let frame = water::texture_frame_index(frames, speed, anim_time);
                    tex_name = Some(format!("{base}{frame}"));
                    animated = true;
                }
            }
        }
    }
    let color = if tex_name.is_some() {
        argb(255, 255, 255, alpha)
    } else if is_water {
        argb(40, 90, 190, alpha)
    } else {
        let c = terrain_ambient(terrain, false);
        argb(c[0], c[1], c[2], 255)
    };
    (tex_name, color, animated)
}

// Java ObjectsController.OBJECT_GOLD_PILE_ID (as distinct from loose gold ID 1).
use ok_game::world::STORED_GOLD_OBJECT_ID;

struct StoredGoldVisual<'a> {
    room_index: u32,
    tile: (u16, u16),
    resource: &'a ArtResource,
    position: [f32; 3],
    rotation: f32,
    owner: u8,
}

/// StoredGoldVisuals.update: integer thirds of the *individual* pile capacity.
fn stored_gold_art(definition: &GameObject, amount: i32, capacity: i32) -> Option<&ArtResource> {
    let variant = if capacity <= 0 || !definition.has_flag(object_flag::OBJECT_TYPE_GOLD) {
        None
    } else if amount < capacity / 3 {
        definition.additional_resources.first()
    } else if i64::from(amount) < i64::from(capacity) * 2 / 3 {
        definition.additional_resources.get(1)
    } else {
        None
    };
    variant
        .filter(|resource| !resource.name.is_empty())
        .or(definition.mesh_resource.as_ref())
        .filter(|resource| !resource.name.is_empty())
}

fn stored_gold_visuals<'a>(
    world: &'a ok_game::World,
    definition: &'a GameObject,
) -> impl Iterator<Item = StoredGoldVisual<'a>> + 'a {
    world.treasuries().flat_map(move |(index, storage)| {
        storage.piles().filter_map(move |((x, y), amount)| {
            let room = world.rooms.get(index as usize).filter(|room| !room.destroyed)?;
            if amount <= 0
                || world.tile(x, y)?.room_id != Some(index)
                || !world.is_visible(x, y)
            {
                return None;
            }
            let resource = stored_gold_art(definition, amount, storage.gold_per_tile())?;
            // Java rolls a 2048-step yaw once for each stored pile. Keep
            // the same quantization and a stable visual yaw in the port,
            // without consuming the simulation's gameplay RNG.
            let seed = i64::from(x) * 1_103_515_245
                + i64::from(y) * 1_664_525
                + i64::from(index) * 1_013_904_223;
            let rotation_step = ok_game::navigation::JavaRandom::new(seed).next_int(2048);
            Some(StoredGoldVisual {
                room_index: index,
                tile: (x, y),
                resource,
                position: [f32::from(x), FLOOR_HEIGHT, f32::from(y)],
                rotation: rotation_step as f32 * (std::f32::consts::TAU / 2048.0),
                owner: room.owner_id,
            })
        })
    })
}

/// Построение сцены: меши terrain с UV, батчи по текстуре
/// (`complete_resource`/`top_resource`/`side_resource`, как `handleTop`/`handleSide`).
#[allow(clippy::too_many_arguments)]
fn build_scene(
    world: &ok_game::World,
    kwd: &KwdFile,
    pending_tagged: &PendingTaggedTiles,
    textures: Option<&TextureCache>,
    mut meshes: Option<&mut MeshCache>,
    anim_time: f32,
    shot_subtick: f32,
    heart_construction: &HeartConstructionView,
    camera_eye: [f32; 3],
    ambient: &AmbientGrid,
    // Свет, запекаемый в статику (статические источники + снимок
    // объектных/сущностных на момент перестройки кэша).
    // Комментарий к параметру (doc-комментарии у параметров запрещены).
    baked_lights: &LightField,
    // Только статические источники (террейн/факелы/порталы) — ими
    // динамические модели освещаются каждый кадр.
    static_lights: &LightField,
    // Текущие источники сущностей (объекты/существа).
    dynamic_lights: &LightField,
    part: ScenePart,
    torch_models: &[torch::TorchPlacement],
    creature_views: &CreatureViews,
    effects: &EffectSystem,
    deformer: Option<&Deformer>,
    // Кэш статической части освещения (только для Dynamic-части).
    light_cache: Option<&mut StaticLightCache>,
    ceiling_batches: &mut [ceiling::CeilingBatch],
    // Наведённая сущность (`interactiveControl`): её группы получают
    // `tagged`-подсветку `setModelHighlight(COLOR_FLASH)`.
    hovered: Option<HoverTarget>,
) -> Scene {
    let build_static = part != ScenePart::Dynamic;
    let build_dynamic = part != ScenePart::Static;
    static DETAILED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    let prof = part == ScenePart::Dynamic
        && *DETAILED.get_or_init(|| std::env::var_os("OK_PROFILE_DETAILED").is_some());
    let mut prof_mark = prof.then(Instant::now);
    macro_rules! prof_stage {
        ($name:literal) => {
            if let Some(mark) = prof_mark.as_mut() {
                eprintln!("OK_DYN {} {:.2}ms", $name, mark.elapsed().as_secs_f64() * 1000.0);
                *mark = Instant::now();
            }
        };
    }
    // Преразрешение мешей по ресурсам terrain (один раз на terrain id):
    // (верх/пол, боковая стена).
    let mut resolved: HashMap<u8, (Option<MeshData>, Option<MeshData>)> = HashMap::new();
    if build_static {
    if let Some(meshes) = meshes.as_mut() {
        for tile in &world.tiles {
            // Невидимые туманом тайлы рисуются placeholder-terrain
            // (`MapViewController.getTerrain` -> `World::render_terrain_id`).
            let Some(tid) = world.render_terrain_id(tile.x, tile.y) else {
                continue;
            };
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
                        .cloned()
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
                    .cloned();
                let side = terrain
                    .side_resource
                    .as_ref()
                    .and_then(|res| meshes.get(&res.name))
                    .cloned();
                resolved.insert(tid, (top, side));
            } else {
                let floor = terrain
                    .complete_resource
                    .as_ref()
                    .and_then(|res| meshes.get(&res.name))
                    .cloned();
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
        for (index, room) in world.visible_rooms() {
            for &coordinate in &room.coordinates {
                room_by_coord.insert(coordinate, index);
            }
        }
    }
    let mut missing_wall_models: HashSet<String> = HashSet::new();
    let mut missing_special_models: HashSet<String> = HashSet::new();

    if build_static {
    for tile in &world.tiles {
        // Невидимый тайл — простой камень (`render_terrain_id`), поэтому
        // флаги ROOM/SOLID/вода берутся у отрендеренного terrain.
        let Some(render_terrain_id) = world.render_terrain_id(tile.x, tile.y) else {
            continue;
        };
        let Some(terrain) = kwd
            .terrain_tiles
            .as_ref()
            .and_then(|t| t.get(&render_terrain_id))
        else {
            continue;
        };

        // Порт `AssetUtils.translateToTile`: точка тайла (x, 0, y), без центрирования.
        let tx = tile.x as f32;
        let tz = tile.y as f32;

        let is_solid = terrain.has_flag(terrain_flag::SOLID);
        let is_room = terrain.has_flag(terrain_flag::ROOM);
        let point = (i32::from(tile.x), i32::from(tile.y));
        let tagged = tile.is_selected(LOCAL_PLAYER)
            || pending_tagged.is_pending_tagged(point, |p| world.is_visible_at(p));
        let flashing = tile.is_flashed(LOCAL_PLAYER);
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
        if is_room {
            // R12: комната-мост над водой/лавой — bridge-terrain заменяет
            // terrain тайла, и Java всё равно строит `WaterConstructor`
            // (дно). `build_bed_for_tile` сам разрешает bridge и для обычной
            // комнаты возвращает пусто.
            let bed_terrain = water::effective_terrain(kwd, tile);
            let bed_base = bed_terrain
                .map(|terrain| {
                    let c = terrain_ambient(terrain, false);
                    argb(c[0], c[1], c[2], 255)
                })
                .unwrap_or_else(|| argb(0, 0, 0, 255));
            if let Some(meshes) = meshes.as_mut() {
                for piece in water::build_bed_for_tile(world, kwd, tile) {
                    let Some(mesh) = meshes.get(&piece.model) else {
                        if missing_special_models.insert(piece.model.clone()) {
                            log::warn!("комната-мост: нет меша {}", piece.model);
                        }
                        continue;
                    };
                    append_highlighted_terrain(
                        &mut groups,
                        &mut index_by_key,
                        mesh,
                        piece.rotation,
                        [
                            tx + piece.translation[0],
                            piece.translation[1],
                            tz + piece.translation[2],
                        ],
                        bed_base,
                        textures,
                        tagged,
                        flashing,
                        texture_variant,
                    );
                }
            }
            continue;
        }

        // Ambient — только `ambient_light` при флаге `AMBIENT_LIGHT`
        // (`getVertexAmbient`); owner-tint в Java нет.
        let base = terrain_ambient(terrain, false);
        let base_color = argb(base[0], base[1], base[2], 255);

        // Порт `handleTop` -> `WaterConstructor` / `SingleQuadConstructor`:
        // эти terrain строятся кусками, а не прямым complete_resource.
        if terrain.has_flag(terrain_flag::CONSTRUCTION_TYPE_WATER) {
            for piece in water::build_bed(world, kwd, tile, terrain) {
                let Some(mesh) = meshes.as_deref_mut().and_then(|m| m.get(&piece.model)) else {
                    if missing_special_models.insert(piece.model.clone()) {
                        log::warn!("вода/лава: нет меша {}", piece.model);
                    }
                    continue;
                };
                append_highlighted_terrain(
                    &mut groups,
                    &mut index_by_key,
                    mesh,
                    piece.rotation,
                    [
                        tx + piece.translation[0],
                        piece.translation[1],
                        tz + piece.translation[2],
                    ],
                    base_color,
                    textures,
                    tagged,
                    flashing,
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
                append_highlighted_terrain(
                    &mut groups,
                    &mut index_by_key,
                    mesh,
                    piece.rotation,
                    [
                        tx + piece.translation[0],
                        piece.translation[1],
                        tz + piece.translation[2],
                    ],
                    base_color,
                    textures,
                    tagged,
                    flashing,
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
                        .render_terrain_id(nx as u16, nz as u16)
                        .and_then(|id| {
                            kwd.terrain_tiles
                                .as_ref()
                                .and_then(|tt| tt.get(&id))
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

                // A decorative room wall replaces the normal terrain side only
                // when complete. Fog may render solid rock over an actual
                // open tile (which has no room wall section); don't erase its side.
                if in_bounds && terrain.has_flag(terrain_flag::ALLOW_ROOM_WALLS) {
                    let neighbor = (nx as u16, nz as u16);
                    let room = room_by_coord.get(&neighbor).and_then(|&room_index| {
                        let instance = &world.rooms[room_index];
                        let def = kwd.rooms_by_terrain_id.as_ref()?.get(&instance.terrain_id)?;
                        has_room_walls(def).then_some((instance, def))
                    });
                    if let Some((instance, def)) = room {
                        let pieces = room_wall::build_wall(instance, def, neighbor, direction);
                        let complete = room_wall::replaces_terrain_side(def, &pieces, |model| {
                            let available = meshes.as_deref_mut().and_then(|m| m.get(model)).is_some();
                            if !available && missing_wall_models.insert(model.to_owned()) {
                                log::warn!("стена комнаты: нет меша {model}; рисуем скальную стену");
                            }
                            available
                        });
                        if complete {
                            for piece in pieces {
                                // All pieces were resolved above. MeshCache retains
                                // them for this batch, so this only looks up the key.
                                if let Some(mesh) =
                                    meshes.as_deref_mut().and_then(|m| m.get(&piece.model))
                                {
                                    append_highlighted_terrain(
                                        &mut groups,
                                        &mut index_by_key,
                                        mesh,
                                        piece.rotation,
                                        [
                                            tx + piece.translation[0],
                                            piece.translation[1],
                                            tz + piece.translation[2],
                                        ],
                                        base_color,
                                        textures,
                                        tagged,
                                        flashing,
                                        TextureVariant::Default,
                                    );
                                }
                            }
                            continue;
                        }
                    }
                }

                if let Some(side) = side_mesh {
                    mesh_passes.push((side, *angle));
                }
            }
        }

        for (mesh, rotation) in &mesh_passes {
            append_highlighted_terrain(
                &mut groups,
                &mut index_by_key,
                mesh,
                *rotation,
                [tx, 0.0, tz],
                base_color,
                textures,
                tagged,
                flashing,
                texture_variant,
            );
        }

        // R32: плоского fallback-квада нет — в Java тайл без меша просто
        // не рисуется (`handleTop`/`handleSide` возвращают null).
    }
    }

    // Полы комнат: порт `MapViewController.handleRoom` ->
    // `RoomFactory.constructRoom` -> `RoomConstructor.constructFloor`.
    // Пол строится один раз на инстанс комнаты, а не на тайл.
    let mut missing_floor_models: HashSet<String> = HashSet::new();
    if build_static {
    if let Some(meshes) = meshes.as_mut() {
        if let Some(rooms) = &kwd.rooms_by_terrain_id {
            for (_, room) in world.visible_rooms() {
                let Some(room_def) = rooms.get(&room.terrain_id) else {
                    continue;
                };
                let owner = player_color(room.owner_id);
                let fallback = argb(owner[0], owner[1], owner[2], 255);
                for piece in room_floor::build_floor(room, room_def) {
                    // `RoomConstructor.hideUnexploredFloorTiles`: куски пола
                    // невидимых тайлов не попадают в батч. Куски смещены не
                    // больше чем на полтайла (или на целый тайл у ворот),
                    // поэтому округление перевода даёт тайл куска.
                    let px = piece.translation[0].round() as i32;
                    let pz = piece.translation[2].round() as i32;
                    if let (Ok(x), Ok(y)) = (u16::try_from(px), u16::try_from(pz)) {
                        // Куски, чей перевод попадает вне комнаты (копии
                        // ворот), привязаны в Java к тайлу-якорю — их не
                        // отсекаем по округлённому тайлу.
                        if room.coordinates.contains(&(x, y)) && !world.is_visible(x, y) {
                            continue;
                        }
                    }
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
                        DeformKind::Full,
                        TextureVariant::Default,
                        None,
                    );
                }
            }
        }
    }
    }

    // Объекты карты: порт `PlayerEntityViewState.ObjectModelContainer` +
    // `ObjectViewControl` (модель — ресурс из текущего ObjectViewState).
    let mut has_animations = build_dynamic && (
        !world.shots().is_empty() || !world.shot_visuals().is_empty()
            || effects.effect_count() > 0 || effects.particle_count() > 0
    );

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
                let (tex_name, color, animated_texture) =
                    water_surface_material(terrain, textures, anim_time);
                if animated_texture {
                    has_animations = true;
                }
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
                    false,
                    false,
                    false,
                    false,
                    // `Water.createMesh`: поверхность деформируется только
                    // по X/Z, высота остаётся WATER_LEVEL.
                    DeformKind::SurfaceXz,
                    None,
                );
                let group_idx = *index_by_key.entry(key).or_insert_with(|| {
                    groups.push(scene_group(
                        tex_name,
                        is_water,
                        false,
                        false,
                        false,
                        false,
                        false,
                        DeformKind::SurfaceXz,
                    ));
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
        // R9: водоёмы Temple (`TempleConstructor` добавляет Water.construct
        // для полностью внутренних тайлов). Тайлы — комнатные, поэтому
        // поверхность строится по координатам пула, а материал берётся у
        // `GameMap.getWater` (`kwd.water_terrain`).
        if let (Some(rooms), Some(water_terrain)) =
            (&kwd.rooms_by_terrain_id, kwd.water_terrain())
        {
            let (temple_tex, temple_color, animated_texture) =
                water_surface_material(water_terrain, textures, anim_time);
            if animated_texture {
                has_animations = true;
            }
            for (_, room) in world.visible_rooms() {
                let Some(room_def) = rooms.get(&room.terrain_id) else {
                    continue;
                };
                if !room_def.name.eq_ignore_ascii_case("Temple") {
                    continue;
                }
                for pool in room_floor::build_temple_pools(room) {
                    let surface = water::build_surface_quads(&pool.coordinates, None);
                    if surface.is_empty() {
                        continue;
                    }
                    let key = (
                        temple_tex.clone().unwrap_or_default(),
                        true,
                        false,
                        false,
                        false,
                        false,
                        false,
                        false,
                        false,
                        // Water surface: только X/Z (`Water.createMesh`).
                        DeformKind::SurfaceXz,
                        None,
                    );
                    let group_idx = *index_by_key.entry(key).or_insert_with(|| {
                        groups.push(scene_group(
                            temple_tex.clone(),
                            true,
                            false,
                            false,
                            false,
                            false,
                            false,
                            DeformKind::SurfaceXz,
                        ));
                        groups.len() - 1
                    });
                    let verts = &mut groups[group_idx].vertices;
                    for v in surface {
                        verts.push(Vertex {
                            x: v.position[0],
                            y: v.position[1],
                            z: v.position[2],
                            color: temple_color,
                            u: v.uv[0],
                            v: v.uv[1],
                        });
                    }
                }
            }
        }
    }

    prof_stage!("water");
    let mut missing_object_models: HashSet<String> = HashSet::new();
    // Storage piles are dynamic: depositing/spending gold is not a map
    // change and does not invalidate the static terrain mesh.
    if let (true, Some(meshes), Some(definition)) = (
        build_dynamic,
        meshes.as_mut(),
        kwd.objects.as_ref().and_then(|objects| objects.get(&STORED_GOLD_OBJECT_ID)),
    ) {
        for pile in stored_gold_visuals(world, definition) {
            let Some(mesh) = meshes.get(&pile.resource.name) else {
                if missing_object_models.insert(pile.resource.name.clone()) {
                    log::warn!("хранимое золото: нет меша {}", pile.resource.name);
                }
                continue;
            };
            let owner = player_color(pile.owner);
            let animated_texture = AnimatedTexture::new(pile.resource, anim_time);
            has_animations |= animated_texture.is_some();
            append_mesh_material(
                &mut groups,
                &mut index_by_key,
                mesh,
                pile.rotation,
                pile.position,
                argb(owner[0], owner[1], owner[2], 255),
                textures,
                false,
                DeformKind::None,
                TextureVariant::Default,
                animated_texture,
                false,
                hovered == Some(HoverTarget::StoredGold { room: pile.room_index, tile: pile.tile }),
                None,
            );
        }
    }
    if let Some(meshes) = meshes.as_mut() {
        if let Some(objects) = &kwd.objects {
            for (object_id, object) in world.visible_objects() {
                // Порт `DungeonHeartConstruction`: плаг убирается через 6 с,
                // шаги и арки скрыты до конца строительства (11 с).
                if !heart_construction.object_visible(object.object_id) {
                    if !heart_construction.done() {
                        has_animations = true;
                    }
                    continue;
                }
                let Some(definition) = objects.get(&object.object_id) else { continue };
                let Some(resource) = object.additional_mesh
                    .and_then(|index| definition.additional_resources.get(usize::from(index)))
                    .or(definition.mesh_resource.as_ref())
                else { continue };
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
                // R30: анимированная текстура выбирается по времени сцены,
                // поэтому модель нельзя кешировать в статике.
                let banner_time = world.call_to_arms_animation_time(object_id);
                let object_anim_time = banner_time.unwrap_or(anim_time);
                let texture_animation = AnimatedTexture::new(resource, object_anim_time);
                // Книга может появиться, исчезнуть или сменить позицию даже
                // со статичным KMF. Она не должна попасть в кеш террейна.
                let is_dynamic = banner_time.is_some() || is_animated
                    || texture_animation.is_some()
                    || object.library_item.is_some()
                    || object.loose_gold.is_some()
                    || world.has_crate_component(object_id);
                if !object_in_scene_part(part, definition.flags, is_dynamic) {
                    continue;
                }
                let mut frame_mesh = None;
                if !is_prison_door {
                    if let ArtResourceData::AnimatingMesh { frames, fps, .. } = resource.data {
                        if frames > 0 && fps > 0 {
                            let mut frame = object_anim_time * fps as f32;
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
                // `onHoverStart`: подсветка наведённого объекта.
                let highlighted = hovered == Some(HoverTarget::Object(object_id));
                // `TortureWheelSpinControl`: настенное колесо пыток крутится
                // в своей плоскости (4..7 2048-х оборота за такт, направление
                // от тайла). Лежащее на полу колесо не крутится.
                let rotation = if object.object_id == ok_game::world::OBJECT_TORTURE_WHEEL_ID
                    && object.position[1] > ok_game::world::FLOOR_HEIGHT
                {
                    ok_game::movement::position_tile([object.position[0], object.position[2]])
                        .map_or(object.rotation, |tile| {
                            ok_game::world::torture_wheel_angle(
                                tile,
                                world.logic_time(),
                                f32::from(world.logic_ticks_per_second()),
                            )
                        })
                } else {
                    object.rotation
                };
                append_mesh_material(
                    &mut groups,
                    &mut index_by_key,
                    mesh,
                    rotation,
                    object.position,
                    argb(owner[0], owner[1], owner[2], 255),
                    textures,
                    false,
                    DeformKind::None,
                    TextureVariant::Default,
                    texture_animation,
                    false,
                    highlighted,
                    None,
                );
            }
        }
    }

    prof_stage!("objects");
    // Двери и ловушки карты (порт `MapViewController` → `DoorViewControl` /
    // `TrapViewControl`). Пока — статичные модели из каталога:
    // - дверь: `mesh` для баррикады, иначе `close_resource` (`DoorLoader`);
    //   поворот 0 / -HALF_PI по опоре (`DoorsController.loadDoor`);
    // - ловушка: `mesh_resource` (`TrapLoader`), позиция из `Thing.Trap`.
    // Ловушка видна владельцу всегда, остальным — если не blueprint и не
    // hidden (`TrapViewState.isShownTo`).
    let mut missing_door_models: HashSet<String> = HashSet::new();
    let mut missing_trap_models: HashSet<String> = HashSet::new();
    if let Some(meshes) = meshes.as_mut() {
        if let Some(doors) = &kwd.doors {
            // Двери — динамика: `DoorViewState.open` и кадры анимации
            // открытия/закрытия меняются от логики (`DoorViewControl`).
            let logic_time = world.logic_time();
            for (id, view) in world.door_views() {
                let Some(door) = world.door(id) else {
                    continue;
                };
                let Some(definition) = doors.get(&door.door_id) else {
                    continue;
                };
                if !build_dynamic || !world.is_visible(door.point.0, door.point.1) {
                    continue;
                }
                let is_barricade = definition.flags & door_flag::IS_BARRICADE != 0;
                // `DoorLoader`: баррикада — `mesh`; иначе по состоянию
                // `open_resource`/`close_resource` (`DoorViewControl.setSpatial`).
                let resource = if is_barricade {
                    definition.mesh.as_ref()
                } else if view.open {
                    definition
                        .open_resource
                        .as_ref()
                        .or(definition.close_resource.as_ref())
                } else {
                    definition
                        .close_resource
                        .as_ref()
                        .or(definition.open_resource.as_ref())
                };
                let Some(resource) = resource else { continue };
                if resource.name.is_empty() {
                    continue;
                }
                // R30: анимированная текстура — динамическая часть сцены.
                let texture_animation = AnimatedTexture::new(resource, anim_time);
                // Кадры открытия/закрытия: при `animation_started_at == None`
                // дверь сразу в конечной позе (открыта/закрыта).
                let mut door_animated = false;
                let mut frame_mesh = None;
                if !is_barricade {
                    if let ArtResourceData::AnimatingMesh { frames, fps, .. } = resource.data {
                        if frames > 0 && fps > 0 {
                            let last = (frames - 1) as f32;
                            let elapsed = view.animation_elapsed(logic_time);
                            let duration = f64::from(frames) / f64::from(fps);
                            let (frame, moving) = match elapsed {
                                Some(seconds) if seconds < duration => {
                                    ((seconds as f32 * fps as f32).min(last), true)
                                }
                                _ => (if view.open { last } else { 0.0 }, false),
                            };
                            door_animated = moving;
                            frame_mesh = meshes.get_frame(&resource.name, frame);
                        }
                    }
                }
                let animated = texture_animation.is_some() || door_animated;
                let mesh = match &frame_mesh {
                    Some(mesh) => mesh,
                    None => match meshes.get(&resource.name) {
                        Some(mesh) => mesh,
                        None => {
                            if missing_door_models.insert(resource.name.clone()) {
                                log::warn!("дверь: нет меша {}", resource.name);
                            }
                            continue;
                        }
                    },
                };
                let owner = player_color(door.owner_id);
                let (x, y) = door.point;
                let translation = [f32::from(x), FLOOR_HEIGHT, f32::from(y)];
                let fallback = argb(owner[0], owner[1], owner[2], 255);
                append_mesh_material(
                    &mut groups,
                    &mut index_by_key,
                    mesh,
                    door.rotation(),
                    translation,
                    fallback,
                    textures,
                    false,
                    DeformKind::None,
                    TextureVariant::Default,
                    texture_animation,
                    view.blueprint,
                    !view.blueprint && hovered == Some(HoverTarget::Door(id)),
                    None,
                );
                if view.locked && !is_barricade && !view.blueprint {
                    let lock_resource = kwd.objects.as_ref()
                        .and_then(|objects| objects.get(&definition.key_object_id))
                        .and_then(|object| object.mesh_resource.as_ref());
                    if let Some(lock) = lock_resource.and_then(|resource| meshes.get(&resource.name)) {
                        // Java attaches an unhighlighted lock as a child of the door root.
                        append_mesh(&mut groups, &mut index_by_key, lock, door.rotation(),
                            translation, fallback, textures, false, DeformKind::None,
                            TextureVariant::Default, None);
                    }
                }
                if animated {
                    has_animations = true;
                }
            }
        }
        // Traps may disappear or be revealed without rebuilding the terrain.
        if let Some(traps) = kwd.traps.as_ref().filter(|_| build_dynamic) {
            for (index, trap) in world.traps().iter().enumerate() {
                let Some((x, y)) = trap.point else { continue };
                if !trap.is_shown_to(LOCAL_PLAYER) || !world.is_visible(x, y) {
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
                let texture_animation = (!trap.blueprint).then(|| AnimatedTexture::new(resource, anim_time)).flatten();
                let frame = trap_mesh_frame(resource, world.logic_time() - trap.built_at, trap.blueprint);
                let animated = texture_animation.is_some() || (frame.is_some() && !trap.blueprint);
                let frame_mesh = frame.and_then(|frame| meshes.get_frame(&resource.name, frame));
                let Some(mesh) = frame_mesh.as_ref().or_else(|| meshes.get(&resource.name)) else {
                    if missing_trap_models.insert(resource.name.clone()) {
                        log::warn!("ловушка: нет меша {}", resource.name);
                    }
                    continue;
                };
                let owner = player_color(trap.owner_id);
                append_mesh_material(
                    &mut groups,
                    &mut index_by_key,
                    mesh,
                    0.0,
                    [f32::from(x), FLOOR_HEIGHT, f32::from(y)],
                    argb(owner[0], owner[1], owner[2], 255),
                    textures,
                    false,
                    DeformKind::None,
                    TextureVariant::Default,
                    texture_animation,
                    trap.blueprint,
                    !trap.blueprint && hovered == Some(HoverTarget::Trap(index)),
                    None,
                );
                if animated {
                    has_animations = true;
                }
            }
        }
    }

    // Keep the authoritative tile for fog, but move the visible model along
    // its velocity between world ticks, as Java ShotFlightControl does.
    if let (true, Some(shots)) = (build_dynamic, kwd.shots.as_ref()) {
        let time = world.game_time() + f64::from(shot_subtick) / f64::from(world.logic_ticks_per_second());
        for shot in world.shots() {
            if !shot_visible(world, shot.position) {
                continue;
            }
            let Some(resource) = shots.get(&shot.shot_id).and_then(|s| s.mesh_resource.as_ref()) else { continue };
            append_shot_art(&mut groups, &mut index_by_key, resource,
                shot_draw_position(shot, shot_subtick), shot.rotation,
                (time - shot.rendered_since).max(0.0) as f32,
                textures, meshes.as_deref_mut(), camera_eye);
        }
        for shot in world.shot_visuals() {
            if !shot_visible(world, shot.position) {
                continue;
            }
            let Some(resource) = shots.get(&shot.shot_id).and_then(|s| s.mesh_resource.as_ref()) else { continue };
            append_shot_art(&mut groups, &mut index_by_key, resource, shot.position,
                0.0, (time - shot.rendered_since).max(0.0) as f32,
                textures, meshes.as_deref_mut(), camera_eye);
        }
    }
    if build_dynamic {
        if let Some(meshes) = meshes.as_deref_mut() {
            // Вселённое локальным хранителем существо скрыто из вида
            // (`PossessionCameraState.setEnabled` -> `setHiddenEntity`).
            let local_possessing = world
                .keeper(LOCAL_PLAYER)
                .is_some_and(|keeper| keeper.is_possession());
            for (id, creature) in world.visible_creatures() {
                has_animations = true;
                if local_possessing && creature.possessed_movement().is_some() {
                    continue;
                }
                if let Some(mesh) = creature_views.mesh(id, creature, kwd, meshes) {
                    // Мёртвые тела обожжены (`CharredOverlay.apply`).
                    let mesh = if creature.condition == CreatureCondition::Dead {
                        crate::charred::charred_mesh(&mesh, textures)
                    } else {
                        mesh
                    };
                    // R30: анимированная текстура текущей анимации существа.
                    let texture_animation = creature_views
                        .texture_animation_fps(id, creature, kwd)
                        .map(|fps| AnimatedTexture {
                            fps,
                            time: anim_time,
                        });
                    // `onHoverStart`: подсветка наведённого существа
                    // (`setModelHighlight(COLOR_FLASH)`).
                    let highlighted = hovered == Some(HoverTarget::Creature(id));
                    append_mesh_material(
                        &mut groups,
                        &mut index_by_key,
                        &mesh,
                        creature.pose.rotation,
                        creature.position(),
                        argb(255, 255, 255, 255),
                        textures,
                        false,
                        DeformKind::None,
                        TextureVariant::Default,
                        texture_animation,
                        false,
                        highlighted,
                        None,
                    );
                }
            }
        }
        // R22: UnitFlower — билборд здоровья/уровня над существом.
        // Без кеша текстур оригинала цветок не из чего собрать.
        if let Some(textures) = textures {
            append_creature_flowers(
                &mut groups,
                &mut index_by_key,
                world,
                textures,
                camera_eye,
                creature_views,
                anim_time,
            );
        }
        // R26: частицы эффектов — билборды и меши с вершинным цветом.
        append_effect_particles(
            &mut groups,
            &mut index_by_key,
            effects,
            textures,
            meshes.as_deref_mut(),
            camera_eye,
        );
    }

    prof_stage!("doors_traps");
    // Факелы: порт `MapViewController.handleTorch`/`addTorch`.
    let mut missing_torch_models: HashSet<String> = HashSet::new();
    // Порт `TorchControl.createTexture`: атлас ktorch0..19. Если кадров нет,
    // Java ловит исключение и не создаёт пламя — здесь так же.
    let flame_atlas = textures
        .map(|t| t.has_frames("ktorch", torch_flame::FRAMES))
        .unwrap_or(false);
    let flame_group = if build_dynamic && flame_atlas {
        let key = (
            torch_flame::ATLAS_NAME.to_string(),
            true,
            true,
            true,
            false,
            false,
            false,
            false,
            false,
            DeformKind::None,
            None,
        );
        Some(*index_by_key.entry(key).or_insert_with(|| {
            groups.push(scene_group(
                Some(torch_flame::ATLAS_NAME.to_string()),
                true,
                true,
                // `TorchControl`: `FaceCullMode.Off`.
                true,
                false,
                false,
                false,
                DeformKind::None,
            ));
            groups.len() - 1
        }))
    } else {
        None
    };
    let mut torch_count = 0usize;
    if let Some(meshes) = meshes.as_mut() {
        for torch in torch_models {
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
                    DeformKind::None,
                    TextureVariant::Default,
                    None,
                );
            }
            if build_dynamic {
                if let Some(group_index) = flame_group {
                    torch_flame::append(
                        &mut groups[group_index].vertices,
                        torch,
                        camera_eye,
                        anim_time,
                    );
                }
            }
        }
    }
    prof_stage!("torches");
    // Пламя анимировано (20 кадров/с) и billboard-квады должны поворачиваться
    // за камерой — сцену перестраиваем каждый кадр.
    if flame_group.is_some() && torch_count > 0 {
        has_animations = true;
    }

    prof_stage!("flame_end");
    // Геометрия сохраняется до изменения карты. Свет обновляется вместе
    // с динамическими моделями, включая факелы, существ и курсор.
    if build_dynamic && !ceiling_batches.is_empty() {
        for batch in &mut *ceiling_batches {
            batch.compute_local_brightness(|point| {
                static_lights.ceiling_sources(point)
                    .chain(dynamic_lights.ceiling_sources(point))
                    .map(|source| (
                        (source.position, source.radius, source.intensity, source.color),
                        source.flags & LIGHT_FLAG_SMOOTH_FALLOFF != 0,
                        source.flags & LIGHT_FLAG_TORCH != 0,
                        source.flags & LIGHT_FLAG_YIELDS_TO_TORCHES != 0,
                    ))
            });
        }
        append_ceiling_groups(&mut groups, &mut index_by_key, ceiling_batches);
    }

    // U22/R27: изгиб рельефа. Java деформирует только terrain top/side,
    // полы/стены комнат и дно водоёмов; поверхность воды/лавы — только по
    // X/Z. Поэтому у каждой группы свой DeformKind.
    if let Some(deformer) = deformer {
        for group in groups.iter_mut() {
            deform_group(deformer, group);
        }
    }

    prof_stage!("deform");
    // R1: освещение. Dynamic-часть получает статические источники и текущие
    // источники сущностей; статика — запечённый снимок (см. TODO выше).
    let fields: &[&LightField] = match part {
        ScenePart::Dynamic => &[static_lights, dynamic_lights],
        _ => &[baked_lights],
    };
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
            model_highlight: group.model_highlight,
            flash_phase: group.flash_phase,
            unlit: group.unlit,
            no_depth_test: group.no_depth_test,
        });
    }
    prof_stage!("packing");
    // Освещение применяется к уже упакованному буферу: так его можно
    // ровно разделить между потоками (см. `apply_lighting`).
    apply_lighting(&mut vertices, &batches, fields, ambient, light_cache);
    // Java `applyHighlight`: `TAG_BASE` добавляется к уже освещённому цвету
    // вершины (аддитивный `Tint` шейдера), поэтому только после освещения.
    add_tag_base(&mut vertices, &batches);
    prof_stage!("lighting");
    let _ = prof_mark; // Последняя отметка не читается.
    let static_vertex_count = static_prefix_len(part, vertices.len());
    Scene {
        vertices,
        batches,
        has_animations,
        static_vertex_count,
    }
}

/// Модель 3D-фронтенда (меню/экраны): меш, трансформ и необязательные
/// переопределения текстуры и цвета. `unlit` — модель без освещения.
#[derive(Debug, Clone, Default)]
pub(crate) struct FrontendModel {
    pub name: String,
    pub rotation: f32,
    pub translation: [f32; 3],
    pub texture: Option<String>,
    pub tint: Option<u32>,
    pub unlit: bool,
}

/// Добавить меш фронтенда в группы сцены: поворот вокруг Y, затем перенос
/// (как [`append_mesh`]), с переопределением текстуры/цвета модели.
fn append_frontend_mesh(
    groups: &mut Vec<SceneGroup>,
    index_by_key: &mut HashMap<BatchKey, usize>,
    mesh: &MeshData,
    model: &FrontendModel,
    textures: Option<&TextureCache>,
) {
    let (sin_a, cos_a) = model.rotation.sin_cos();
    // По умолчанию белый, как у `append_mesh`; явный tint не перетирается
    // ни текстурой, ни освещением (освещение к extras не применяется).
    let color = model.tint.unwrap_or(argb(255, 255, 255, 255));
    for group in &mesh.groups {
        let tex_name = model
            .texture
            .clone()
            .or_else(|| group_texture(group, TextureVariant::Default, textures, None));
        // Unlit-модели помечаются tagged: фронтенд-рендер пропускает для них
        // освещение (обычные меши — tagged=false).
        let tagged = model.unlit;
        let key = (
            tex_name.clone().unwrap_or_default(),
            group.alpha_blend,
            group.alpha_additive,
            group.double_sided,
            tagged,
            false,
            false,
            false,
            false,
            DeformKind::None,
            None,
        );
        let group_idx = *index_by_key.entry(key).or_insert_with(|| {
            groups.push(scene_group(
                tex_name,
                group.alpha_blend,
                group.alpha_additive,
                group.double_sided,
                tagged,
                false,
                false,
                DeformKind::None,
            ));
            groups.len() - 1
        });
        for idx in &group.indices {
            let Some(p) = group.positions.get(*idx as usize) else {
                continue;
            };
            let uv = group.uvs.get(*idx as usize).copied().unwrap_or([0.0, 0.0]);
            let rx = p[0] * cos_a + p[2] * sin_a;
            let rz = -p[0] * sin_a + p[2] * cos_a;
            groups[group_idx].vertices.push(Vertex {
                x: rx + model.translation[0],
                y: p[1] + model.translation[1],
                z: rz + model.translation[2],
                color,
                u: uv[0],
                v: uv[1],
            });
        }
    }
}

/// Построить сцену для 3D-фронтенда: обычная сцена мира плюс `extras`
/// (модели меню/экранов) поверх неё. Поведение игрового `run`/`App` не
/// меняется: это отдельная точка входа для фронтенда.
pub(crate) fn build_frontend_scene(
    world: &ok_game::World,
    kwd: &KwdFile,
    textures: Option<&TextureCache>,
    meshes: &mut MeshCache,
    camera_eye: [f32; 3],
    extras: &[FrontendModel],
) -> Scene {
    // Приватные аргументы `build_scene` — дефолтные, как при обычной
    // перестройке статики (`App::rebuild_scene`).
    let pending_tagged = PendingTaggedTiles::default();
    let mut ambient = AmbientGrid::from_world(world, kwd);
    // The frontend room includes the vault several tiles above its floor lights.
    // Keep material detail visible there while preserving stronger tile lighting.
    for color in &mut ambient.colors {
        for (channel, minimum) in color.iter_mut().zip([104, 91, 79]) {
            *channel = (*channel).max(minimum);
        }
    }
    let static_sources = collect_static_lights(world, kwd, crate::menu::DisplaySettings::default().gamma);
    let static_lights = LightField::new(static_sources.clone());
    let mut baked_sources = static_sources;
    let mut light_state = LightState::default();
    baked_sources.extend(collect_entity_lights(
        world,
        kwd,
        &mut light_state,
        false,
    ));
    let baked_lights = LightField::new(baked_sources);
    let dynamic_lights = LightField::new(collect_entity_lights(
        world,
        kwd,
        &mut light_state,
        false,
    ));
    let deformer = build_deformer(world, kwd);
    let creature_views = CreatureViews::default();
    let effects = EffectSystem::new(EffectCatalog::from_kwd(kwd));
    let heart_construction = HeartConstructionView::default();
    let torches = torch::TorchLayout::new(torch::build(world, kwd), |p| deformer.deform(p));
    let mut scene = build_scene(
        world,
        kwd,
        &pending_tagged,
        textures,
        Some(&mut *meshes),
        0.0,
        0.0,
        &heart_construction,
        camera_eye,
        &ambient,
        &baked_lights,
        &static_lights,
        &dynamic_lights,
        ScenePart::Full,
        &torches.models,
        &creature_views,
        &effects,
        Some(&deformer),
        Some(&mut StaticLightCache::default()),
        // Главное меню строит `MapViewController` с `ceilingEnabled = false`
        // (`MainMenuState:197`), тоггла видимости у него нет.
        &mut [],
        // Меню без наведения: подсветки нет.
        None,
    );
    // Lift the vault's diffuse light above the tabletop. Texture modulation
    // keeps dark mortar dark while increasing the contrast of the stone faces.
    for batch in &scene.batches {
        if batch.unlit || batch.alpha_blend || batch.alpha_additive {
            continue;
        }
        for vertex in &mut scene.vertices[batch.start..batch.start + batch.count] {
            let height = ((vertex.y - 1.7) / 0.65).clamp(0.0, 1.0);
            if height > 0.0 {
                let gain = 1.0 + 0.7 * height * height * (3.0 - 2.0 * height);
                let [alpha, red, green, blue] = vertex.color.to_be_bytes();
                let channel = |c: u8| (f32::from(c) * gain).round() as u8;
                vertex.color = argb(channel(red), channel(green), channel(blue), alpha);
            }
        }
    }
    // Extras добавляются после упаковки/освещения обычной сцены.
    let mut groups = Vec::new();
    let mut index_by_key = HashMap::new();
    collect_frontend_groups(&mut groups, &mut index_by_key, meshes, textures, extras);
    push_scene_groups(&mut scene, groups);
    scene
}

/// Собрать группы вершин моделей фронтенда (без изменения сцены).
fn collect_frontend_groups(
    groups: &mut Vec<SceneGroup>,
    index_by_key: &mut HashMap<BatchKey, usize>,
    meshes: &mut MeshCache,
    textures: Option<&TextureCache>,
    extras: &[FrontendModel],
) {
    for model in extras {
        let Some(mesh) = meshes.get(&model.name) else {
            continue;
        };
        append_frontend_mesh(groups, index_by_key, mesh, model, textures);
    }
}

/// Добавить готовые группы в сцену: вершины + батчи (с центром батча).
fn push_scene_groups(scene: &mut Scene, groups: Vec<SceneGroup>) {
    for group in groups {
        let start = scene.vertices.len();
        let count = group.vertices.len();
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
        scene.vertices.extend(group.vertices);
        scene.batches.push(SceneBatch {
            texture: group.texture,
            start,
            count,
            alpha_blend: group.alpha_blend,
            alpha_additive: group.alpha_additive,
            double_sided: group.double_sided,
            center,
            tagged: group.tagged,
            model_highlight: group.model_highlight,
            flash_phase: group.flash_phase,
            unlit: group.unlit,
            no_depth_test: group.no_depth_test,
        });
    }
}

/// Потолок в группы сцены: порт `MapViewController.refreshCeilingSurface`
/// (батчи `CeilingBatch` → геометрия `Ceiling.construct`).
///
/// Индексы батча разворачиваются в triangle list: D3D9-рендер рисует только
/// `DrawPrimitive` (`d3d9.rs:1147`), индексного буфера нет.
///
/// Материал: `Ceiling.construct` берёт `Lighting.j3md` + `Ambient`/
/// `Specular`/`Diffuse` из `setTerrainMaterialLighting`, затем
/// `createVertexMaterial`. Но `Vertex.j3md` (`vVertexColor`) использует
/// только `Ambient`, а его в `createVertexMaterial` перекрывает
/// `AmbientMap` (с `AmbientScale = 0` у потолка), поэтому `Specular`/
/// `Diffuse` материала на итоговый цвет не влияют. В fixed-function D3D9
/// цвет вершины = вклад источников (см. [`ceiling::CeilingBatch::compute_brightness`]).
fn append_ceiling_groups(
    groups: &mut Vec<SceneGroup>,
    index_by_key: &mut HashMap<BatchKey, usize>,
    batches: &[ceiling::CeilingBatch],
) {
    for batch in batches {
        let texture = batch.material.texture.clone();
        // Потолок не входит в общий проход освещения (`apply_lighting`):
        // его цвет уже посчитан из источников, и удвоение ambient нельзя
        // допустить. `unlit` в ключе не даёт слиться с terrain-группой той
        // же текстуры.
        let key = (
            texture.clone().unwrap_or_default(),
            false,
            false,
            false,
            false,
            false,
            false,
            true,
            false,
            DeformKind::None,
            None,
        );
        let group_idx = *index_by_key.entry(key).or_insert_with(|| {
            let mut group = scene_group(
                texture,
                false,
                false,
                false,
                false,
                false,
                false,
                DeformKind::None,
            );
            group.unlit = true;
            groups.push(group);
            groups.len() - 1
        });
        let group = &mut groups[group_idx];
        let vertices = &batch.vertices;
        for index in batch.triangles() {
            let Some(vertex) = vertices.get(index as usize) else {
                continue;
            };
            // `Vertex.vert`: `vVertexColor` = `dkSoftClampFloor(sum, ...)`,
            // где `sum` = ambient карты тайла (у потолка `AmbientScale = 0`,
            // `Ceiling.construct`) + globalAmbient + вклад источников.
            // Ambient-цвет материала потолка нигде не используется: в
            // `createVertexMaterial` его перекрывает `AmbientMap`.
            // Насыщение hue-preserving и по сумме целиком (как `dkSoftClamp`),
            // а не по каналам: иначе оранжевый факел на потолке терял бы
            // оттенок.
            let lit = soft_clamp(vertex.brightness);
            let color = argb(
                byte_channel(lit[0]),
                byte_channel(lit[1]),
                byte_channel(lit[2]),
                255,
            );
            group.vertices.push(Vertex {
                x: vertex.position[0],
                y: vertex.position[1],
                z: vertex.position[2],
                color,
                u: vertex.uv[0],
                v: vertex.uv[1],
            });
        }
    }
}

/// Добавить extras фронтенда в уже построенную сцену (базовая сцена мира
/// строится один раз, extras — каждый кадр).
pub(crate) fn append_frontend_models(
    scene: &mut Scene,
    meshes: &mut MeshCache,
    textures: Option<&TextureCache>,
    extras: &[FrontendModel],
) {
    let mut groups = Vec::new();
    let mut index_by_key = HashMap::new();
    collect_frontend_groups(&mut groups, &mut index_by_key, meshes, textures, extras);
    push_scene_groups(scene, groups);
}

#[cfg(windows)]
impl App {
    /// Загрузить оригинальный HUD или оставить старый `hud_vertices`.
    ///
    /// Старый путь форсируется `OK_LEGACY_HUD` (или `OK_HUD_UI=0`); он же
    /// остаётся fallback, если `GameHUD.xml`/BF4-шрифт/обязательная текстура
    /// недоступны — с предупреждением в лог.
    fn init_hud_assets(&mut self) {
        let force_legacy = std::env::var_os("OK_LEGACY_HUD").is_some()
            || std::env::var("OK_HUD_UI").map(|v| v == "0").unwrap_or(false);
        if force_legacy {
            log::warn!("HUD: старый hud_vertices (OK_LEGACY_HUD/OK_HUD_UI=0)");
            if let Some(renderer) = &mut self.renderer {
                renderer.set_hud_enabled(true);
            }
            return;
        }
        match HudAssets::load(&self.dk2_root, self.textures.as_ref()) {
            Ok(assets) => {
                log::warn!("HUD: GameHUD.xml, шрифтов {}", assets.fonts.len());
                self.hud_assets = Some(assets);
                if let Some(renderer) = &mut self.renderer {
                    renderer.set_hud_enabled(false);
                }
            }
            Err(error) => {
                log::warn!("HUD: {error}; используется старый hud_vertices");
                if let Some(renderer) = &mut self.renderer {
                    renderer.set_hud_enabled(true);
                }
            }
        }
    }

    /// `PlayerInteractionState.isInteractable`: текст подсказки верхней
    /// панели `tooltip`.
    ///
    /// На GUI (курсор над HUD) и вне карты подсказки нет. Иначе контрол под
    /// лучом (существо/объект/дверь/ловушка) даёт свою подсказку, а без него
    /// (или если у контрола её нет, как у кроватей) — подсказку тайла под
    /// указателем. Полная карта в Java заменяет HUD своим экраном, панель
    /// подсказки там не обновляется.
    fn hover_tooltip_text(&self) -> Option<String> {
        let world = self.world.as_ref()?;
        if self.fullscreen_map.is_open() || self.cursor_on_gui() {
            return None;
        }
        // `isOnMap`: луч попал в тайл карты.
        let point = map_point(world, self.pointed_tile()?)?;
        // `isPointedTileUnexplored`: под туманом контрол не наводится,
        // остаётся подсказка тайла (348).
        let hovered = if world.is_explored(point.0, point.1) {
            self.hovered_entity().map(|target| match target {
                HoverTarget::Creature(id) => hover_tooltip::Hovered::Creature(id),
                HoverTarget::Object(id) => hover_tooltip::Hovered::Object(id),
                HoverTarget::StoredGold { room, tile } => hover_tooltip::Hovered::StoredGold { room, tile },
                HoverTarget::Door(id) => hover_tooltip::Hovered::Door(id),
                HoverTarget::Trap(index) => hover_tooltip::Hovered::Trap(index),
            })
        } else {
            None
        };
        if let Some(hovered) = hovered {
            // У контрола с пустой подсказкой (чужое существо) Java
            // оставляет пустую строку, а не подсказку тайла.
            return hover_tooltip::control_tooltip(
                world,
                &self.kwd,
                &self.main_texts,
                hovered,
                LOCAL_PLAYER,
            );
        }
        hover_tooltip::tile_tooltip(world, &self.kwd, &self.main_texts, point, LOCAL_PLAYER)
    }

    /// `CursorIcon.update`: значок режима рядом с рукой и цена.
    ///
    /// Значок (32x32) ставится правее и ниже курсора: `x + OFFSET_X`,
    /// y + OFFSET_Y; при невозможном действии сдвигается влево на
    /// `NO_GO_SHIFT` и поверх рисуется `I-No_Go`. Цифры цены идут от
    /// `PRICE_OFFSET_X` значок-относительно, шаг и кегль масштабируются от
    /// разрешения GUI оригинала (2560x1920, `getDigitSize`/`getDigitStep`).
    fn cursor_icon_commands(&self, size: winit::dpi::PhysicalSize<u32>) -> Vec<ok_ui::DrawCommand> {
        let Some(cursor) = self.pointer_position() else {
            return Vec::new();
        };
        if self.cursor_on_gui() || self.fullscreen_map.is_open() {
            return Vec::new();
        }
        let (Some(world), Some(end), Some(icon)) = (
            self.world.as_ref(), self.to_world_point_at_cursor(), self.interaction_kind.icon(),
        ) else {
            return Vec::new();
        };
        let target = self.tag_drag.start().map_or(InteractionTarget::Point(end), |start| {
            InteractionTarget::drag(start, end)
        });
        let modes = InteractionModes::with_state(InteractionState::new(
            self.interaction_kind, self.interaction_item,
        ));
        let feedback = modes.validate(world, &self.kwd, LOCAL_PLAYER, target);
        let possible = feedback.possible()
            || (self.interaction_kind == InteractionKind::Room && room_drag_tags(world, target));
        let price = feedback.price;
        let (cursor_x, cursor_y) = (cursor.x as f32, cursor.y as f32);
        let mut commands = Vec::new();
        let mut x = cursor_x + CURSOR_ICON_OFFSET_X;
        let y = cursor_y + CURSOR_ICON_OFFSET_Y;
        if !possible {
            x -= CURSOR_ICON_NO_GO_SHIFT;
        }
        commands.push(ok_ui::DrawCommand {
            rect: [x, y, CURSOR_ICON_SIZE, CURSOR_ICON_SIZE],
            kind: ok_ui::DrawKind::Image {
                texture: format!("Textures/GUI/Cursors/{}.png", cursor_icon_texture(icon)),
                uv: [0.0, 0.0, 1.0, 1.0],
                color: 0xFFFF_FFFF,
            },
        });
        if !possible {
            commands.push(ok_ui::DrawCommand {
                rect: [x, y, CURSOR_ICON_SIZE, CURSOR_ICON_SIZE],
                kind: ok_ui::DrawKind::Image {
                    texture: "Textures/GUI/Cursors/I-No_Go.png".to_string(),
                    uv: [0.0, 0.0, 1.0, 1.0],
                    color: 0xFFFF_FFFF,
                },
            });
        }
        if let Some(price) = price {
            let width = size.width.max(1) as f32;
            let height = size.height.max(1) as f32;
            let digit_size = CURSOR_DIGIT_WIDTH * width / CURSOR_GUI_WIDTH;
            let digit_step = CURSOR_DIGIT_HEIGHT * height / CURSOR_GUI_HEIGHT;
            let text = price.amount.to_string();
            let color = match price.kind {
                crate::cursor::PriceKind::Affordable => 0xFFFF_8080,
                crate::cursor::PriceKind::TooExpensive => 0xFFFF_0000,
                crate::cursor::PriceKind::Sale => 0x80FF_FFFF,
            };
            for (index, digit) in text.chars().enumerate() {
                let x = x + CURSOR_PRICE_OFFSET_X + index as f32 * digit_step;
                let y = y + CURSOR_ICON_SIZE - CURSOR_PRICE_OFFSET_Y - digit_size;
                commands.push(ok_ui::DrawCommand {
                    rect: [x, y, digit_size, digit_size],
                    kind: ok_ui::DrawKind::Image {
                        texture: format!("Textures/InGameDigit{digit}.png"),
                        uv: [0.0, 0.0, 1.0, 1.0],
                        color,
                    },
                });
            }
        }
        commands
    }

    /// `KeeperHandState.setSpellIcon`: иконка выбранного заклинания рядом с
    /// рукой (`spellIconNode` в (90, -32) от курсора) и `I-No_Go` поверх,
    /// если каст невозможен.
    fn spell_icon_commands(&self) -> Vec<ok_ui::DrawCommand> {
        if self.interaction_kind != InteractionKind::Spell
            || self.cursor_on_gui() || self.fullscreen_map.is_open()
        {
            return Vec::new();
        }
        let Some(cursor) = self.pointer_position() else {
            return Vec::new();
        };
        let Some(world) = self.world.as_ref() else {
            return Vec::new();
        };
        let spell_id = i16::try_from(self.interaction_item).unwrap_or(0);
        let Some(icon) = ok_game::World::keeper_spell(&self.kwd, spell_id)
            .and_then(|spell| spell.gui_icon.as_ref())
        else {
            return Vec::new();
        };
        let castable = self.spell_cursor_target().and_then(|(tile, target)| {
            world.keeper_spell_cursor(&self.kwd, LOCAL_PLAYER, spell_id, tile, target)
        }).is_some_and(|info| info.castable);
        let texture = format!("Textures/{}.png", icon.name.replace('\\', "/"));
        let (x, y) = (
            cursor.x as f32 + SPELL_ICON_OFFSET_X,
            cursor.y as f32 + SPELL_ICON_OFFSET_Y - CURSOR_ICON_SIZE,
        );
        let mut commands = vec![ok_ui::DrawCommand {
            rect: [x, y, CURSOR_ICON_SIZE, CURSOR_ICON_SIZE],
            kind: ok_ui::DrawKind::Image {
                texture,
                uv: [0.0, 0.0, 1.0, 1.0],
                color: 0xFFFF_FFFF,
            },
        }];
        if !castable {
            commands.push(ok_ui::DrawCommand {
                rect: [x, y, CURSOR_ICON_SIZE, CURSOR_ICON_SIZE],
                kind: ok_ui::DrawKind::Image {
                    texture: "Textures/GUI/Cursors/I-No_Go.png".to_string(),
                    uv: [0.0, 0.0, 1.0, 1.0],
                    color: 0xFFFF_FFFF,
                },
            });
        }
        commands
    }

    /// `MapHoverHint` тумана (`fogHint`): на неисследованном тайле через
    /// `DELAY` 1.5 с у курсора показывается текст 348; уход сбрасывает счёт.
    /// Возвращает команду текста, если подсказка уже видна.
    fn fog_hint_commands(&mut self, dt: f32, placement: Option<CursorHintPlacement>) -> Vec<ok_ui::DrawCommand> {
        // `isPointedTileUnexplored`: на GUI и вне карты подсказки нет.
        let unexplored = !self.cursor_on_gui()
            && self.pointed_tile().is_some_and(|point| {
                self.world.as_ref().is_some_and(|world| {
                    map_point(world, point).is_some_and(|(x, y)| !world.is_explored(x, y))
                })
            });
        if !unexplored {
            self.fog_hint_elapsed = 0.0;
            return Vec::new();
        }
        self.fog_hint_elapsed = (self.fog_hint_elapsed + dt).min(FOG_HINT_DELAY);
        if self.fog_hint_elapsed < FOG_HINT_DELAY {
            return Vec::new();
        }
        placement.map_or_else(Vec::new, |placement| {
            let text = self.main_texts.get(348).unwrap_or_default();
            cursor_hint_draw(placement, text, 250.0, 0xFFBB_BBBB)
        })
    }

    /// `isCursorOnGUI`: курсор над элементом HUD.
    fn cursor_on_gui(&self) -> bool {
        self.hud_state.options_visible || (!self.hud_hidden && !self.widescreen && self.cursor.is_some_and(|cursor| {
            self.hud_assets
                .as_ref()
                .is_some_and(|assets| assets.cursor_over_hud(cursor.x as f32, cursor.y as f32))
        }))
    }

    /// Подсказка иконки вкладки под курсором (`IconTextParser` вкладок):
    /// имя/цена/мана/уровень из `kwd` через `RoomIconText` и соседей.
    fn hud_item_hint_text(&self) -> Option<String> {
        let cursor = self.cursor?;
        let items = self.hud_state.active_items.as_deref()?;
        let assets = self.hud_assets.as_ref()?;
        let HudAction::Item(tab, id, kind) = assets.hit_with_items(
            cursor.x as f32,
            cursor.y as f32,
            Some(items),
            self.hud_state.active_tab,
            self.hud_state.tab_scroll,
        )?
        else {
            return None;
        };
        let item = items.iter().find(|item| item.id == id && item.kind == kind)?;
        let text_id = item.tooltip_string_id.or(item.description_string_id)?;
        let template = self.main_texts.get(u32::from(text_id))?.to_string();
        let mut replacer = hover_tooltip::TooltipReplacer::new("IconTextParser");
        let id = u8::try_from(item.id).unwrap_or(0);
        match tab {
            HudTab::Rooms => {
                let room = self.kwd.rooms.as_ref()?.get(&id)?;
                replacer = replacer
                    .with(TextParameter::Name, room.name_string_id.to_string())
                    .with(TextParameter::Cost, room.cost.to_string())
                    .with(TextParameter::RoomCost, room.cost.to_string())
                    .with(
                        TextParameter::RoomSizeHint,
                        ok_game::world::RoomIconText { room }
                            .replacement(TextParameter::RoomSizeHint),
                    );
            }
            HudTab::Spells => {
                let spell = self.kwd.keeper_spells.as_ref()?.get(&id)?;
                let mana_cost = self.world.as_ref().map_or(
                    i32::from(spell.mana_cost),
                    |world| world.keeper_spell_cost(&self.kwd, LOCAL_PLAYER, spell),
                );
                replacer = replacer
                    .with(TextParameter::Name, spell.name_string_id.to_string())
                    .with(TextParameter::Cost, mana_cost.to_string())
                    .with(
                        TextParameter::SpellLevel,
                        if item.upgraded { "2" } else { "1" },
                    );
            }
            HudTab::Workshop => {
                if kind == crate::hud::HudItemKind::Door {
                    let door = self.kwd.doors.as_ref()?.get(&id)?;
                    let trap = self
                        .kwd
                        .traps
                        .as_ref()
                        .and_then(|traps| traps.get(&door.trap_type_id));
                    let mut door_text = ok_game::world::DoorIconText { door, trap };
                    for parameter in [
                        TextParameter::Name,
                        TextParameter::Cost,
                        TextParameter::ManaUsage,
                        TextParameter::ManaCostToFire,
                    ] {
                        replacer = replacer.with(
                            parameter,
                            ok_game::text_parameters::TextReplacer::get_replacement(
                                &mut door_text,
                                parameter,
                            ),
                        );
                    }
                } else {
                    let trap = self.kwd.traps.as_ref()?.get(&id)?;
                    let mut trap_text = ok_game::world::TrapIconText { trap };
                    for parameter in [
                        TextParameter::Name,
                        TextParameter::Cost,
                        TextParameter::TrapOrDoorCost,
                        TextParameter::ManaUsage,
                        TextParameter::ManaCostToFire,
                    ] {
                        replacer = replacer.with(
                            parameter,
                            ok_game::text_parameters::TextReplacer::get_replacement(
                                &mut trap_text,
                                parameter,
                            ),
                        );
                    }
                }
            }
            HudTab::Creatures => {}
        }
        Some(replacer.parse(&template))
    }

    /// Элемент HUD с подсказкой под курсором (`onHover`).
    fn hud_hint_target(&self) -> Option<crate::hud::TooltipTarget> {
        let cursor = self.cursor?;
        self.hud_assets
            .as_ref()?
            .tooltip_target_at(cursor.x as f32, cursor.y as f32)
    }

    /// Локализация ключа бандла: `menu.N` или голый `N` (у подсказок сердца
    /// и дня выплаты в XML стоит стиль `${menu.2140}` без префикса).
    fn localize_text_key(&self, key: &str) -> String {
        let id = key
            .strip_prefix("menu.")
            .unwrap_or(key)
            .parse::<u32>()
            .ok();
        id.and_then(|id| self.main_texts.get(id))
            .unwrap_or(key)
            .to_string()
    }

    /// `simpleHintEx` элемента HUD под курсором: готовый текст панели
    /// `tooltip` (`HudTooltips::resolve_body` с подстановками сердца и дня
    /// выплаты). `None` — курсор не над подсказываемым элементом.
    fn hud_hint_text(&self, values: &HudValues) -> Option<String> {
        let binding = crate::hud::TooltipBinding::original(self.hud_hint_target()?)?;
        binding.body(values.heart_health_percent, values.pay_day_cost, |key| self.localize_text_key(key))
    }

    /// `hint`-эффект Nifty: короткая подсказка у курсора через `hintDelay`.
    /// Счётчик сбрасывается при уходе с элемента; текст рисуется у руки.
    fn hint_commands(&mut self, dt: f32, placement: Option<CursorHintPlacement>) -> Vec<ok_ui::DrawCommand> {
        let target = self.hud_hint_target();
        if target != self.hint_target {
            self.hint_target = target;
            self.hint_elapsed = 0.0;
        }
        let Some(target) = target else {
            return Vec::new();
        };
        self.hint_elapsed += dt;
        if self.hint_elapsed < HINT_DELAY {
            return Vec::new();
        }
        let key = crate::hud::TooltipBinding::original(target).and_then(|binding| binding.hint_key);
        placement.zip(key).map_or_else(Vec::new, |(placement, key)| {
            cursor_hint_draw(placement, &self.localize_text_key(key), 300.0, 0xFFFF_FFFF)
        })
    }

    /// ПКМ по иконкам верхней панели: `zoomToDungeon()` у сердца
    /// (`heart-bg` -> `onSecondaryClick`), зум миникарты у `mapbf-03`
    /// (`resizeMapDown()`). Возвращает `true`, если клик поглощён HUD.
    fn hud_secondary_click(&mut self) -> bool {
        let Some(cursor) = self.cursor else {
            return false;
        };
        let (x, y) = (cursor.x as f32, cursor.y as f32);
        let Some(target) = self
            .hud_assets
            .as_ref()
            .and_then(|assets| assets.tooltip_target_at(x, y))
        else {
            return false;
        };
        match target {
            crate::hud::TooltipTarget::Heart => {
                // `zoomToDungeon`: мгновенный `setCameraLookAt` на Сердце.
                if let Some((hx, hy)) = self
                    .world
                    .as_ref()
                    .and_then(|world| world.keeper(LOCAL_PLAYER))
                    .and_then(|keeper| keeper.dungeon_heart_location())
                {
                    self.start_pan([hx as f32, hy as f32], false);
                }
                true
            }
            crate::hud::TooltipTarget::Zoom => {
                self.flashing_buttons.remove(&HudFlashTarget::Zoom);
                if let Some(minimap) = self.minimap.as_mut() {
                    minimap.zoom_out();
                }
                true
            }
            crate::hud::TooltipTarget::CallToArms => {
                // Java only zooms to the visible, waving map object.
                let position = self.world.as_ref()
                    .and_then(|world| world.raised_call_to_arms_position(LOCAL_PLAYER));
                if let Some(position) = position {
                    self.start_pan(position, false);
                }
                true
            }
            crate::hud::TooltipTarget::Battle => {
                self.zoom_to_next_battle();
                true
            }
            _ => false,
        }
    }

    /// Shared by the Battle HUD button and the configured keyboard shortcut.
    fn zoom_to_next_battle(&mut self) {
        let next = self.world.as_ref().and_then(|world| {
            let battles = world.player_battles(LOCAL_PLAYER);
            if battles.is_empty() {
                return None;
            }
            self.battle_index = (self.battle_index + 1) % battles.len();
            battles.get(self.battle_index).map(|battle| battle.center)
        });
        if let Some(position) = next {
            self.start_pan(position, false);
        }
    }

    /// `pauseMenu()` при открытии: пауза и главная страница меню.
    fn open_pause_menu(&mut self) {
        // Java disables AmbienceState here. Stop its own layer handles,
        // including pending starts, without pausing music or UI audio.
        if let (Some(audio), Some(mut ambience)) = (self.audio.as_ref(), self.ambience.take()) {
            ambience.stop(audio);
        }
        self.ambience_scan = None;
        self.hud_state.options_visible = true;
        self.middle_drag = false;
        self.minimap_drag = false;
        self.pause_menu = PauseMenu::main();
    }

    /// `pauseMenu()` при закрытии: меню скрыто, игра продолжается.
    fn resume_from_pause_menu(&mut self) {
        self.hud_state.options_visible = false;
    }

    /// `pauseMenuNavigate` для пункта меню: страницы, подтверждения,
    /// выход. `true` — меню осталось открытым (перерисовка нужна).
    fn activate_pause_menu_item(&mut self, action: PauseMenuAction) {
        match action {
            PauseMenuAction::Resume => self.resume_from_pause_menu(),
            PauseMenuAction::Navigate(page) => {
                self.pause_menu = match page {
                    PauseMenuPage::Main => PauseMenu::main(),
                    PauseMenuPage::Objective => PauseMenu::objective(),
                    PauseMenuPage::Game => PauseMenu::game(),
                    PauseMenuPage::Load => PauseMenu::load(),
                    PauseMenuPage::Save => PauseMenu::save(),
                    PauseMenuPage::Graphics => {
                        self.pending_display = self.menu_settings.display;
                        PauseMenu::graphics()
                    }
                    PauseMenuPage::Sound => {
                        self.pending_output = self.menu_settings.output;
                        PauseMenu::sound(&self.menu_settings)
                    }
                    PauseMenuPage::Controls => PauseMenu::controls(),
                    PauseMenuPage::Cameras => PauseMenu::cameras(),
                    PauseMenuPage::Quit => PauseMenu::quit(
                        self.world.as_ref().is_some_and(|world| {
                            !matches!(world.game_result(LOCAL_PLAYER), ok_game::world::GameResult::None)
                        }),
                        cfg!(windows),
                    ),
                    // CAMERA_EDIT и CONFIRMATION открываются только с данными.
                    PauseMenuPage::CameraEdit => PauseMenu::camera_edit(1486),
                    PauseMenuPage::Confirmation => PauseMenu::confirmation(
                        PauseMenuPage::Main,
                        15,
                        ConfirmMethod::QuitToMainMenu,
                    ),
                };
            }
            PauseMenuAction::Confirm {
                back,
                title,
                method,
            } => {
                if self.pause_menu.page == PauseMenuPage::Confirmation {
                    // На странице подтверждения та же кнопка исполняет метод.
                    self.confirm_pause_menu_action(method);
                } else {
                    // Иначе открываем страницу с вопросом и кнопкой-действием.
                    self.pause_menu = PauseMenu::confirmation(back, title, method);
                }
            }
            PauseMenuAction::ApplySound => self.apply_pause_sound_settings(),
            PauseMenuAction::ApplyGraphics => {
                if let Some(renderer) = &mut self.renderer {
                    if let Err(error) = renderer.apply_display(self.pending_display) {
                        log::error!("меню паузы: {error}");
                        return;
                    }
                }
                if let Some(window) = &self.window {
                    self.pending_display.apply_window(window, (960.0, 600.0));
                }
                let mut progress = crate::menu::load_progress();
                self.pending_display.save(&mut progress);
                match progress.save() {
                    Ok(()) => {
                        self.menu_settings.display = self.pending_display;
                        self.pause_menu = PauseMenu::game();
                    }
                    Err(error) => log::error!("меню паузы: сохранить графику: {error}"),
                }
            }
        }
    }

    /// `PauseMenuSettings.applySound`: значения страницы звука — в
    /// настройки пользователя, properties-файл и микшер сразу: громкость
    /// слышна без выхода из меню и переживает перезапуск уровня.
    fn apply_pause_sound_settings(&mut self) {
        self.menu_settings.output = self.pending_output;
        crate::pause_menu::apply_sound_page(&self.pause_menu, &mut self.menu_settings);
        let mut progress = crate::menu::load_progress();
        self.menu_settings.save(&mut progress);
        if let Err(error) = progress.save() {
            log::error!("меню паузы: сохранить настройки: {error}");
        }
        self.settings_volumes = self.menu_settings.volumes();
        if let Some(audio) = &self.audio {
            audio.set_output_mode(self.menu_settings.output);
            audio.set_volumes(self.settings_volumes);
        }
    }

    /// Клик по подтверждению: исполняет метод (`quitToMainMenu()` и т.п.).
    fn confirm_pause_menu_action(&mut self, method: ConfirmMethod) {
        match method {
            ConfirmMethod::QuitToMainMenu | ConfirmMethod::QuitToOS => {
                // Окно закрывается: возврата в главное меню в этой сборке нет.
                self.quit_requested = true;
            }
            ConfirmMethod::QuitToDebriefing => {
                // Экран итогов не перенесён: закрываем окно.
                self.quit_requested = true;
            }
        }
    }

    /// Прямоугольники пунктов меню паузы: (пункт, прямоугольник).
    fn pause_menu_layout(&self, width: f32, height: f32) -> Vec<(PauseMenuItem, [f32; 4])> {
        const ITEM_HEIGHT: f32 = 36.0;
        let mut layout = Vec::new();
        let mut column_one = 0usize;
        let mut column_two = 0usize;
        let top = 110.0;
        for item in &self.pause_menu.items {
            let (x, y) = match item.column {
                PauseColumn::One => {
                    let y = top + column_one as f32 * ITEM_HEIGHT;
                    column_one += 1;
                    (20.0, y)
                }
                PauseColumn::Two => {
                    let y = top + column_two as f32 * ITEM_HEIGHT;
                    column_two += 1;
                    (width / 2.0, y)
                }
                PauseColumn::NavigationOne => (20.0, height - 80.0),
                PauseColumn::NavigationTwo => (width / 2.0, height - 80.0),
            };
            layout.push((item.clone(), [x, y, width / 2.0 - 30.0, ITEM_HEIGHT]));
        }
        layout
    }

    /// Меню паузы поверх HUD (`optionsMenu` в `GameHUD.xml`): затемнение,
    /// заголовок, метки и пункты с иконками.
    fn pause_menu_commands(&self, width: f32, height: f32) -> Vec<ok_ui::DrawCommand> {
        if !self.hud_state.options_visible {
            return Vec::new();
        }
        let mut commands = vec![ok_ui::DrawCommand {
            rect: [0.0, 0.0, width, height],
            kind: ok_ui::DrawKind::Solid {
                color: 0x8800_0000,
            },
        }];
        let title = self
            .main_texts
            .get(self.pause_menu.title)
            .unwrap_or_default()
            .to_string();
        commands.push(ok_ui::DrawCommand {
            rect: [20.0, 40.0, width - 40.0, 40.0],
            kind: ok_ui::DrawKind::Text {
                text: title,
                font: "Ingame28".to_string(),
                size: 28,
                color: 0xFFFF_FFFF,
                halign: ok_ui::HAlign::Left,
                valign: ok_ui::VAlign::Top,
            },
        });
        if self.pause_menu.page == PauseMenuPage::Objective {
            let mut lines = Vec::new();
            for (index, objective) in self.objectives.iter().enumerate() {
                if index == 0 || index == 1 {
                    let key = if index == 0 { 1408 } else { 1409 };
                    if let Some(title) = self.main_texts.get(key) {
                        lines.push(title.to_owned());
                    }
                }
                lines.push(objective.clone());
            }
            commands.push(ok_ui::DrawCommand {
                rect: [32.0, 94.0, width - 64.0, (height - 194.0).max(1.0)],
                kind: ok_ui::DrawKind::Text {
                    text: lines.join("\n\n"),
                    font: "speechText/Ingame18".into(),
                    size: 18,
                    color: 0xffff_e6b0,
                    halign: ok_ui::HAlign::Left,
                    valign: ok_ui::VAlign::Top,
                },
            });
        }
        let mut label_y = 70.0;
        for label in &self.pause_menu.labels {
            if self.pause_menu.page == PauseMenuPage::Objective { break; }
            let text = match label.text {
                crate::pause_menu::LabelText::Id(id) => {
                    self.main_texts.get(id).unwrap_or_default().to_string()
                }
                crate::pause_menu::LabelText::Literal(literal) => literal.to_string(),
            };
            commands.push(ok_ui::DrawCommand {
                rect: [20.0, label_y, width / 2.0 - 30.0, 18.0],
                kind: ok_ui::DrawKind::Text {
                    text,
                    font: "Ingame16".to_string(),
                    size: 16,
                    color: match label.style {
                        LabelStyle::Gold => 0xFFD3_B000,
                        LabelStyle::Text | LabelStyle::Normal => 0xFFBB_BBBB,
                    },
                    halign: ok_ui::HAlign::Left,
                    valign: ok_ui::VAlign::Top,
                },
            });
            label_y += 20.0;
        }
        if self.pause_menu.page == PauseMenuPage::Sound {
            let rect = pause_output_rect(width);
            commands.push(ok_ui::DrawCommand { rect, kind: ok_ui::DrawKind::Solid { color: 0xCC22_2222 } });
            commands.push(ok_ui::DrawCommand { rect, kind: ok_ui::DrawKind::Text {
                text: format!("Spatial audio   < {} >", self.pending_output.label()),
                font: "Ingame16".into(), size: 16, color: 0xFFFF_D778,
                halign: ok_ui::HAlign::Center, valign: ok_ui::VAlign::Center,
            }});
        }
        if self.pause_menu.page == PauseMenuPage::Graphics {
            let names = ["Resolution", "Fullscreen", "Vertical sync", "Antialiasing",
                "Anisotropic filtering", "Gamma correction", "Refresh rate", "Depth precision"];
            for (index, id) in crate::menu::DisplaySettings::CONTROLS.iter().enumerate() {
                let rect = pause_graphics_rect(width, index);
                commands.push(ok_ui::DrawCommand { rect, kind: ok_ui::DrawKind::Solid { color: 0xCC22_2222 } });
                commands.push(ok_ui::DrawCommand { rect, kind: ok_ui::DrawKind::Text {
                    text: format!("{}   < {} >", names[index], self.pending_display.label(id)),
                    font: "Ingame16".into(), size: 16, color: 0xFFFF_D778,
                    halign: ok_ui::HAlign::Center, valign: ok_ui::VAlign::Center,
                }});
            }
        }
        // Строки настроек (`PauseMenuSettings.addSlider`): подпись,
        // дорожка с заполнением и бегунок, справа чекбокс включённости.
        for layout in self.pause_menu_slider_layout(width) {
            let row = &self.pause_menu.slider_rows[layout.index];
            let text = self.main_texts.get(row.text).unwrap_or_default().to_string();
            commands.push(ok_ui::DrawCommand {
                rect: layout.label,
                kind: ok_ui::DrawKind::Text {
                    text,
                    font: "Ingame16".to_string(),
                    size: 16,
                    color: 0xFFFF_FFFF,
                    halign: ok_ui::HAlign::Left,
                    valign: ok_ui::VAlign::Top,
                },
            });
            commands.push(ok_ui::DrawCommand {
                rect: layout.track,
                kind: ok_ui::DrawKind::Solid {
                    color: 0xFF44_4444,
                },
            });
            let mut fill = layout.track;
            fill[2] *= row.value.clamp(0.0, 1.0);
            commands.push(ok_ui::DrawCommand {
                rect: fill,
                kind: ok_ui::DrawKind::Solid {
                    color: 0xFFD3_B000,
                },
            });
            let mut thumb = layout.track;
            thumb[0] += fill[2] - 4.0;
            thumb[2] = 8.0;
            thumb[1] -= 4.0;
            thumb[3] = 14.0;
            commands.push(ok_ui::DrawCommand {
                rect: thumb,
                kind: ok_ui::DrawKind::Solid {
                    color: 0xFFFF_FFFF,
                },
            });
            if let Some(box_rect) = layout.checkbox {
                commands.push(ok_ui::DrawCommand {
                    rect: box_rect,
                    kind: ok_ui::DrawKind::Solid {
                        color: 0xFF22_2222,
                    },
                });
                if row.checkbox.is_some_and(|checkbox| checkbox.checked) {
                    let mut mark = box_rect;
                    mark[0] += 3.0;
                    mark[1] += 3.0;
                    mark[2] = 8.0;
                    mark[3] = 8.0;
                    commands.push(ok_ui::DrawCommand {
                        rect: mark,
                        kind: ok_ui::DrawKind::Solid {
                            color: 0xFFD3_B000,
                        },
                    });
                }
            }
        }
        // MyControls.xml iconText: apply the hover texture only to the
        // image, and brighten the accompanying label independently.
        let pointer = HudPointer {
            position: self.cursor.map(|cursor| [cursor.x as f32, cursor.y as f32]),
            pressed: self.hud_state.pointer.pressed,
        };
        for (item, rect) in self.pause_menu_layout(width, height) {
            let hovered = pointer.over(rect);
            let icon_rect = [rect[0], rect[1], 32.0, 32.0];
            let icon_texture = format!("Textures/GUI/Options/{}.png", item.icon);
            if self.textures.as_ref().is_some_and(|textures| textures.has(&icon_texture)) {
                commands.push(ok_ui::DrawCommand {
                    rect: icon_rect,
                    kind: ok_ui::DrawKind::Image {
                        texture: icon_texture,
                        uv: [0.0, 0.0, 1.0, 1.0],
                        color: 0xFFFF_FFFF,
                    },
                });
            }
            const HILIGHT: &str = "Textures/GUI/Icons/hilight.png";
            if hovered && self.textures.as_ref().is_some_and(|textures| textures.has(HILIGHT)) {
                commands.push(hud_image(icon_rect, HILIGHT));
            }
            let text = self.main_texts.get(item.text).unwrap_or_default().to_string();
            commands.push(ok_ui::DrawCommand {
                rect: [rect[0] + 40.0, rect[1] + 6.0, rect[2] - 40.0, 22.0],
                kind: ok_ui::DrawKind::Text {
                    text,
                    font: "Ingame16".to_string(),
                    size: 16,
                    color: if hovered { 0xFFFF_FFFF } else { 0xFFBB_BCBB },
                    halign: ok_ui::HAlign::Left,
                    valign: ok_ui::VAlign::Top,
                },
            });
        }
        commands
    }

    /// Esc caption hover, cursor and clicks all use the drawn control layout.
    fn pause_control_under_pointer(&self) -> Option<PauseControl> {
        let cursor = self.cursor?;
        let size = self.window.as_ref()?.inner_size();
        let (width, height) = (size.width.max(1) as f32, size.height.max(1) as f32);
        pause_control_at(
            self.pause_menu.page,
            width,
            [cursor.x as f32, cursor.y as f32],
            self.pause_menu_slider_layout(width),
            self.pause_menu_layout(width, height),
        )
    }

    fn pause_menu_click(&mut self) -> bool {
        let Some(control) = self.pause_control_under_pointer() else { return false };
        match control {
            PauseControl::AudioOutput => self.pending_output = self.pending_output.cycle(),
            PauseControl::Graphics(id) => self.pending_display.change(id, self.window.as_ref()),
            PauseControl::Checkbox(index) => {
                if let Some(checkbox) = self.pause_menu.slider_rows[index].checkbox.as_mut() {
                    checkbox.checked = !checkbox.checked;
                }
            }
            PauseControl::Slider(index, value) => {
                self.pause_menu.slider_rows[index].value = value;
                self.pause_slider_drag = Some(index);
            }
            PauseControl::Item(action) => self.activate_pause_menu_item(action),
        }
        true
    }

    /// Прямоугольники строк слайдеров меню паузы: колонка 1 после
    /// меток, каждый контрол на своей строке (`addSlider` в Java).
    fn pause_menu_slider_layout(&self, width: f32) -> Vec<PauseSliderLayout> {
        const TOP: f32 = 110.0;
        const ROW: f32 = 36.0;
        let x = 20.0;
        let track_width = (width / 2.0 - 30.0 - 50.0).max(80.0);
        self.pause_menu
            .slider_rows
            .iter()
            .enumerate()
            .map(|(index, row)| {
                let top = TOP + index as f32 * ROW;
                PauseSliderLayout {
                    index,
                    label: [x, top, width / 2.0 - 30.0, 16.0],
                    track: [x, top + 20.0, track_width, 6.0],
                    checkbox: row
                        .checkbox
                        .map(|_| [x + track_width + 10.0, top + 14.0, 14.0, 14.0]),
                }
            })
            .collect()
    }

    /// Драг слайдера меню паузы: значение по горизонтали дорожки.
    fn pause_menu_drag_slider(&mut self, x: f32) {
        let Some(index) = self.pause_slider_drag else {
            return;
        };
        let Some(window) = &self.window else {
            return;
        };
        let width = window.inner_size().width.max(1) as f32;
        let layout = self
            .pause_menu_slider_layout(width)
            .into_iter()
            .find(|layout| layout.index == index);
        let Some(layout) = layout else {
            return;
        };
        self.pause_menu.slider_rows[index].value =
            ((x - layout.track[0]) / layout.track[2]).clamp(0.0, 1.0);
    }

    /// Побочные действия результата команды консоли: закрытие и показ
    /// сообщений. Мир уже изменён `ConsoleState::submit`.
    fn apply_console_outcome(&mut self, outcome: ok_game::cheat_console::CheatOutcome) {
        use ok_game::cheat_console::CheatOutcome;
        match outcome {
            CheatOutcome::Closed => self.hud_state.console_visible = false,
            CheatOutcome::Executed(cheat) => {
                log::info!("чит {cheat:?} исполнен");
            }
            CheatOutcome::Cleared
            | CheatOutcome::Help
            | CheatOutcome::SpawnedCreature { .. }
            | CheatOutcome::Error(_) => {}
        }
    }

    /// Консоль поверх HUD: фон, строки вывода и строка ввода.
    /// Порт Nifty-консоли `GameHUD.xml` (шрифт `Ingame10`).
    fn console_commands(&self, width: f32, height: f32) -> Vec<ok_ui::DrawCommand> {
        if !self.console.is_open() {
            return Vec::new();
        }
        let mut commands = vec![ok_ui::DrawCommand {
            rect: [0.0, height * 0.25, width, height * 0.5],
            kind: ok_ui::DrawKind::Solid {
                color: 0xC000_0000,
            },
        }];
        let line_height = 14.0;
        // Вывод снизу вверх, последние строки у строки ввода.
        let visible = (((height * 0.5) / line_height) as usize).saturating_sub(2);
        let mut output = self.console.output().iter().rev()
            .flat_map(|entry| entry.lines().rev()).take(visible).collect::<Vec<_>>();
        output.reverse();
        for (index, line) in output.into_iter().enumerate() {
            commands.push(ok_ui::DrawCommand {
                rect: [10.0, height * 0.25 + 8.0 + index as f32 * line_height, width - 20.0, line_height],
                kind: ok_ui::DrawKind::Text {
                    text: line.to_owned(),
                    font: "Ingame10".to_string(),
                    size: 10,
                    color: 0xFFBB_BBBB,
                    halign: ok_ui::HAlign::Left,
                    valign: ok_ui::VAlign::Top,
                },
            });
        }
        commands.push(ok_ui::DrawCommand {
            rect: [
                10.0,
                height * 0.75 - line_height - 8.0,
                width - 20.0,
                line_height,
            ],
            kind: ok_ui::DrawKind::Text {
                text: format!("> {}", self.console.input()),
                font: "Ingame10".to_string(),
                size: 10,
                color: 0xFFFF_FFFF,
                halign: ok_ui::HAlign::Left,
                valign: ok_ui::VAlign::Top,
            },
        });
        commands
    }

    /// ПКМ по иконке Мастерской: камера к следующему экземпляру двери/ловушки
    /// этого типа (`WorkshopCameraCycler` через `cycleDoor`/`cycleTrap`).
    /// Возвращает `true`, если клик поглощён.
    fn hud_right_click(&mut self) -> bool {
        let Some(cursor) = self.cursor else {
            return false;
        };
        let items = self.hud_state.active_items.clone();
        let active_tab = self.hud_state.active_tab;
        let scroll = self.hud_state.tab_scroll;
        let Some(HudAction::Item(tab, id, kind)) = self.hud_assets.as_ref().and_then(|assets| {
            assets.hit_with_items(
                cursor.x as f32,
                cursor.y as f32,
                items.as_deref(),
                active_tab,
                scroll,
            )
        }) else {
            return false;
        };
        // Карточка существа: правый клик зумит к следующему существу типа
        // (с фильтром ярлыка под курсором: `zoomTo(idle)` и т.п.).
        if tab == HudTab::Creatures {
            let state = self.card_state_under_cursor(&items);
            self.card_creature_action(id, state, true);
            return true;
        }
        if tab != HudTab::Workshop {
            return false;
        }
        let item_id = u8::try_from(id).unwrap_or(0);
        let is_door = kind == crate::hud::HudItemKind::Door;
        let target = match self.world.as_ref() {
            Some(world) => {
                if is_door {
                    self.workshop_cycler.next_door(world, LOCAL_PLAYER, item_id)
                } else {
                    self.workshop_cycler.next_trap(world, LOCAL_PLAYER, item_id)
                }
            }
            None => None,
        };
        let Some(position) = target else {
            // Клик по иконке всё равно поглощён HUD.
            return true;
        };
        self.start_pan([position[0], position[2]], true);
        true
    }

    /// Команды экрана `hud` на текущий кадр (значения мира + видимость).
    fn possession_hud_commands(&mut self) -> Option<Vec<ok_ui::DrawCommand>> {
        let size = self.window.as_ref()?.inner_size();
        let world = self.world.as_ref()?;
        let creature = world.creature(self.possession_target?)?;
        let definition = self.kwd.creatures.as_ref()?.get(&creature.creature_id)?;
        let values = HudValues::panel_from_world(world, LOCAL_PLAYER).unwrap_or_default();
        Some(self.hud_assets.as_mut()?.possession_commands(
            size.width.max(1) as f32,
            size.height.max(1) as f32,
            &values,
            crate::hud_assets::PossessionHud {
                creature: definition,
                focus: self.possession_action.focus_id(),
                reveal_filter: self.possession_flight.is_none(),
                health_fraction: creature.health.map_or(0.0, |health| {
                    health.current as f32 / health.maximum.max(1) as f32
                }),
                minimap_live: self.minimap.as_ref().is_some_and(|minimap| minimap.revision() > 0),
            },
        ))
    }

    fn hud_commands(&mut self) -> Option<Vec<ok_ui::DrawCommand>> {
        if self.hud_hidden {
            return Some(Vec::new());
        }
        let size = self.window.as_ref()?.inner_size();
        let world = self.world.as_ref()?;
        let mut values = HudValues::panel_from_world(world, LOCAL_PLAYER).unwrap_or_default();
        if self.hud_state.active_tab == HudTab::Creatures {
            values.creatures = crate::hud::HudCreatures::from_world(world, &self.kwd, LOCAL_PLAYER);
        }
        // `updateSpellRecharge`: остаток перезарядки заклинаний в иконках
        // вкладки (пауза останавливает отсчёт, а игровое время в паузе уже
        // не растёт).
        if self.hud_state.active_tab == HudTab::Spells {
            values.spell_recharge = crate::hud::spell_recharge_from_world(world, &self.kwd, LOCAL_PLAYER);
        }
        // Панель `tooltip`: наведение на кнопку HUD (`simpleHintEx`) важнее
        // подсказки карты. Уход с кнопки (`onEndHover`) очищает текст, а
        // без кнопки под курсором панель показывает подсказку карты.
        let message_hint = self.cursor.and_then(|cursor| {
            let (x, y) = (cursor.x as f32, cursor.y as f32);
            let index = self.system_message_icons().iter().position(|&[rx, ry, w, h]| {
                x >= rx && x < rx + w && y >= ry && y < ry + h
            })?;
            self.system_messages.get(index).map(|message| message.text.clone())
        });
        let hint = message_hint.or_else(|| self.hud_hint_text(&values)).or_else(|| self.hud_item_hint_text());
        let left_hint = hint.is_none() && self.hovered_hint;
        self.hovered_hint = hint.is_some();
        let mut text = match hint {
            Some(text) => Some(text),
            None if left_hint => Some(String::new()),
            // `isInteractable`: подсказка контрола под курсором или тайла карты.
            None => self.hover_tooltip_text(),
        };
        // В отладочном режиме в подсказку добавляются координаты тайла
        // (`getDebugTooltip`, координаты 1-based).
        if self.debug {
            if let Some(point) = self.pointed_tile().and_then(|point| {
                self.world
                    .as_ref()
                    .and_then(|world| map_point(world, point))
            }) {
                text = Some(format!(
                    "({}, {}): {}",
                    point.0 + 1,
                    point.1 + 1,
                    text.unwrap_or_default()
                ));
            }
        }
        values.tooltip_text = text;
        self.hud_state.battle_visible = values.battles > 0;
        self.hud_state.call_to_arms_visible = values.call_to_arms_raised;
        // Use this frame's layout for hover, not hit rectangles cached
        // before a tab switch, resize, panel collapse or changed scroll.
        let message_cover = if self.hud_state.message_box_visible {
            self.message_box_rect()
        } else {
            None
        };
        self.hud_state.pointer.position = self.cursor
            .filter(|_| self.possession_view.is_none() && !self.widescreen
                && !self.hud_state.options_visible)
            .map(|cursor| [cursor.x as f32, cursor.y as f32])
            .filter(|&point| !message_cover.is_some_and(|rect| {
                HudPointer { position: Some(point), pressed: false }.over(rect)
            }));
        self.hud_state.minimap_live = self
            .minimap
            .as_ref()
            .is_some_and(|minimap| minimap.revision() > 0);
        self.hud_state.minimap_yaw = crate::minimap::camera_yaw_radians(
            self.camera.dir[0], self.camera.dir[2],
        );
        let assets = self.hud_assets.as_mut()?;
        Some(assets.commands(
            size.width.max(1) as f32,
            size.height.max(1) as f32,
            &values,
            &self.hud_state,
        ))
    }

    /// Обновить живую миникарту (`MinimapPanelState.update`): ленивая
    /// загрузка палитры/камня, throttle 0.15 с и заливка `TextureCache::put`
    /// под стабильным [`crate::minimap::LIVE_TEXTURE_NAME`].
    fn update_live_minimap(&mut self, dt: f32, _dirty: bool) {
        if self.hud_assets.is_none() || self.minimap_failed {
            return;
        }
        let Some(world) = self.world.as_ref() else {
            return;
        };
        if self.minimap.is_none() {
            let Some(textures) = self.textures.as_ref() else {
                return;
            };
            let misc = |id: i32| {
                self.kwd
                    .vars
                    .variables
                    .get(&id)
                    .map_or(0.0, |variable| variable.value)
            };
            let heart_radius = misc(crate::minimap::MISC_DUNGEON_HEART_REPORTING_DISTANCE);
            let guard_radius = misc(crate::minimap::MISC_GUARD_POST_REPORTING_DISTANCE);
            match crate::minimap::LiveMinimap::from_textures(
                world.width as usize,
                world.height as usize,
                textures,
                LOCAL_PLAYER,
                heart_radius,
                guard_radius,
            ) {
                Ok(minimap) => self.minimap = Some(minimap),
                Err(error) => {
                    log::warn!("миникарта: {error}");
                    self.minimap_failed = true;
                    return;
                }
            }
        }
        // Точка взгляда на полу; при взгляде вдоль горизонта берём позицию
        // камеры (как `getCameraGroundPoint` для possession).
        let ground = if self.camera.dir[1].abs() > 1e-3 {
            self.camera.look_at_point()
        } else {
            [self.camera.eye[0], self.camera.eye[2]]
        };
        let camera_tile = crate::minimap::world_to_tile(ground[0], ground[1]);
        let Some(minimap) = self.minimap.as_mut() else {
            return;
        };
        let changed = minimap.update(dt, world, &self.kwd, camera_tile);
        let yaw = crate::minimap::camera_yaw_radians(self.camera.dir[0], self.camera.dir[2]);
        let mut corners = [(0.0, 0.0); 4];
        let mut visible = false;
        if minimap.zoom == crate::minimap::MIN_ZOOM {
            if let Some(renderer) = &self.renderer {
                let projection = crate::minimap::MarkerProjection::fit(i32::from(world.width), i32::from(world.height));
                let eye = self.camera.eye;
                visible = true;
                for (corner, ndc) in corners.iter_mut().zip([[-1., -1.], [1., -1.], [1., 1.], [-1., 1.]]) {
                    let ray = renderer.cursor_ray(&self.camera, ndc);
                    if ray[1] >= -0.0001 {
                        visible = false;
                        break;
                    }
                    let t = -eye[1] / ray[1];
                    let (x, z) = crate::minimap::world_to_tile(eye[0] + ray[0] * t, eye[2] + ray[2] * t);
                    *corner = (projection.pixel_x(x), projection.pixel_y(z));
                }
            }
        }
        if !changed && self.minimap_view == Some((yaw, corners)) { return; }
        self.minimap_view = Some((yaw, corners));
        let pixels = crate::minimap::disc_pixels(minimap.pixels(), yaw, if visible { &corners } else { &[] });
        let size = crate::minimap::RASTER_SIZE as u32;
        if let Some(textures) = self.textures.as_ref() {
            textures.put(crate::minimap::LIVE_TEXTURE_NAME, size, size, pixels);
        }
        // D3D-текстура кэшируется по имени: явно перезалить кадр.
        if let Some(renderer) = self.renderer.as_mut() {
            renderer.invalidate_texture(crate::minimap::LIVE_TEXTURE_NAME);
        }
    }

    /// Клик/drag по панели миникарты: порт
    /// `MinimapPanelState.jumpCameraToClickedTile`. Точка взгляда камеры
    /// ставится на тайл под курсором (`setCameraLookAt(Point)`:
    /// `pointToVector3f` без `+0.5`, `TILE_WIDTH = 1`). Возвращает `true`,
    /// если курсор на панели: клик поглощён даже по каменистой рамке,
    /// где тайла нет (Java так же держит drag). Угловые кнопки HUD
    /// проверяются раньше (`hud_click`) и свою зону не отдают панели.
    fn minimap_jump_at_cursor(&mut self) -> bool {
        let Some(cursor) = self.cursor else {
            return false;
        };
        let (x, y) = (cursor.x as f32, cursor.y as f32);
        let Some(rect) = self
            .hud_assets
            .as_ref()
            .and_then(|assets| assets.minimap_rect())
        else {
            return false;
        };
        if !crate::minimap::screen_point_in_panel(rect, x, y) {
            return false;
        }
        let tile = {
            let Some(minimap) = self.minimap.as_ref() else {
                return true;
            };
            // Точка на полу — как в `update_live_minimap`.
            let ground = if self.camera.dir[1].abs() > 1e-3 {
                self.camera.look_at_point()
            } else {
                [self.camera.eye[0], self.camera.eye[2]]
            };
            let camera_tile = crate::minimap::world_to_tile(ground[0], ground[1]);
            let u = (x - rect[0]) / rect[2];
            let v = 1.0 - (y - rect[1]) / rect[3];
            if (u - 0.5).powi(2) + (v - 0.5).powi(2) > 0.25 { return true; }
            let yaw = self.minimap_view.map_or(0.0, |view| view.0);
            let (px, py) = crate::minimap::panel_local_to_raster_pixel(u, v, yaw);
            let size = crate::minimap::RASTER_SIZE as f32;
            minimap.tile_at_screen_point([0., 0., size, size], px, py, camera_tile)
        };
        if let Some((tx, ty)) = tile {
            self.camera.set_look_at([
                tx as f32 * crate::minimap::TILE_WIDTH,
                ty as f32 * crate::minimap::TILE_WIDTH,
            ]);
        }
        true
    }

    /// Visible messages share their exact physical rectangles with pointer input.
    fn system_message_icons(&self) -> Vec<[f32; 4]> {
        self.hud_assets.as_ref()
            .map_or_else(Vec::new, |assets| assets.system_message_rects(self.system_messages.len()))
    }

    /// ЛКМ по иконке сообщения: открыть окно (`showMessage`).
    fn open_message_under_cursor(&mut self) -> bool {
        let Some(cursor) = self.cursor else {
            return false;
        };
        let (x, y) = (cursor.x as f32, cursor.y as f32);
        let rects = self.system_message_icons();
        for (index, [rx, ry, rw, rh]) in rects.into_iter().enumerate() {
            if x >= rx && x <= rx + rw && y >= ry && y <= ry + rh {
                let Some(message) = self.system_messages.get_mut(index) else {
                    return false;
                };
                message.unread = false;
                let text = message.text.clone();
                self.message_box = Some(MessageBox {
                    text,
                    source: Some(index),
                });
                self.hud_state.message_box_visible = true;
                return true;
            }
        }
        false
    }

    /// ПКМ по иконке сообщения: убрать (`dismissMessage`).
    fn dismiss_message_under_cursor(&mut self) -> bool {
        let Some(cursor) = self.cursor else {
            return false;
        };
        let (x, y) = (cursor.x as f32, cursor.y as f32);
        let rects = self.system_message_icons();
        for (index, [rx, ry, rw, rh]) in rects.into_iter().enumerate() {
            if x >= rx && x <= rx + rw && y >= ry && y <= ry + rh {
                if index < self.system_messages.len() {
                    self.system_messages.remove(index);
                }
                return true;
            }
        }
        false
    }

    /// ЛКМ по оригинальному HUD: порт `onClick`/`onTabChange` в Nifty.
    /// Возвращает `true`, если клик поглощён HUD (игровые панели — TODO).
    fn hud_click(&mut self) -> bool {
        // Окно сообщения рисуется поверх HUD (`messageBox`): его кнопка
        // Close перехватывает клик первой.
        if self.message_box_click() {
            return true;
        }
        // Иконки очереди сообщений (`onPrimaryClick` у `systemMessage`).
        if self.open_message_under_cursor() {
            return true;
        }
        let Some(cursor) = self.cursor else {
            return false;
        };
        // `workerEqual` вкладки существ: клик по секции меняет режим
        // карточек (`workersAmount(uiState)`), а не выбирает предмет.
        if self.hud_state.active_tab == HudTab::Creatures {
            if let Some(view) = self.hud_assets.as_ref().and_then(|assets| {
                assets.worker_view_at(cursor.x as f32, cursor.y as f32)
            }) {
                self.hud_state.worker_view = view;
                return true;
            }
        }
        let items = self.hud_state.active_items.clone();
        let active_tab = self.hud_state.active_tab;
        let scroll = self.hud_state.tab_scroll;
        let Some(action) = self.hud_assets.as_ref().and_then(|assets| {
            assets.hit_with_items(
                cursor.x as f32,
                cursor.y as f32,
                items.as_deref(),
                active_tab,
                scroll,
            )
        }) else {
            return false;
        };
        if let HudAction::Item(_, id, kind) = action {
            if items.as_deref().is_some_and(|items| items.iter()
                .any(|item| item.id == id && item.kind == kind && !item.enabled))
            {
                return true;
            }
        }
        if let Some(target) = HudFlashTarget::acknowledged_by_primary(action, active_tab) {
            self.flashing_buttons.remove(&target);
        }
        match action {
            HudAction::Tab(tab) => {
                // Звук вкладки (`GlobalCategory.GUI_BUTTON_TAB_*`,
                // `GUI_BUTTON_CKICK`) при смене вкладки.
                if self.hud_state.active_tab != tab {
                    let category = match tab {
                        HudTab::Creatures => "GUI_BUTTON_TAB_CREATURE",
                        HudTab::Rooms => "GUI_BUTTON_TAB_ROOMS",
                        HudTab::Spells => "GUI_BUTTON_TAB_SPELLS",
                        HudTab::Workshop => "GUI_BUTTON_TAB_WORKSHOP",
                    };
                    if let Some(audio) = &self.audio {
                        // `GlobalType.GUI_BUTTON_CKICK` = 260.
                        audio.play(category, 260, None);
                    }
                    // У каждой вкладки свой `CustomScroll`: смещение не
                    // переносится между ними.
                    self.hud_state.tab_scroll = 0;
                    self.hud_state.active_tab = tab;
                    self.refresh_hud_items();
                }
            }
            // `pauseMenu()`/`onPaused`: optionsMenu виден, пока пауза.
            HudAction::PauseMenu => {
                self.open_pause_menu();
            }
            HudAction::Objective => {
                self.open_pause_menu();
                self.pause_menu = PauseMenu::objective();
            }
            // `togglePanel` двигает bottomPanel; здесь — видимость сообщений.
            HudAction::TogglePanel => {
                self.hud_state.bottom_collapsed = !self.hud_state.bottom_collapsed
            }
            // `grabGold()`: взять до 100 золота из сокровищниц в руку.
            HudAction::GrabGold => {
                self.grab_gold(100);
            }
            // Вкладка боя: левый клик ничего не делает (в `fight` только
            // `onSecondaryClick="zoomToBattle()"`, см. hud_secondary_click).
            HudAction::Battle => {}
            // `cancelCallToArms()`: знамя опускается, если оно поднято и
            // волна уже началась (`ObjectsController.cancelCallToArms`).
            HudAction::CallToArms => {
                self.queue_world_input(PlayerWorldAction::CancelCallToArms { player: LOCAL_PLAYER });
            }
            // `mapbf-03` (`resizeMap()`): левый клик — зум внутрь; растровый
            // throttle пересоберёт кадр на следующем `update`.
            HudAction::Zoom => {
                if let Some(minimap) = self.minimap.as_mut() {
                    minimap.zoom_in();
                }
                log::debug!("HUD: миникарта zoom-in");
            }
            // `mapbf-01` (`select(sell,0)`): выделенный кадр кнопки и
            // режим продажи (`InteractionState.setType(SELL, 0)`).
            HudAction::Sell => {
                // `select(sell,0)`: звук `GUI_SELL` (`GUI_BUTTON_CKICK`).
                if let Some(audio) = &self.audio {
                    audio.play("GUI_SELL", 260, None);
                }
                if self.hud_state.selected == Some(HudAction::Sell) {
                    self.cancel_tool_selection();
                } else {
                    self.hud_state.selected = Some(HudAction::Sell);
                    self.interaction_kind = InteractionKind::Sell;
                    self.interaction_item = 0;
                }
            }
            // `mapbf-00`: полноэкранная карта не портирована.
            HudAction::Query => {
                // `playButtonSound(GUI_BUTTON_INFO)`: клик по кнопке запроса
                // миникарты звучит и без открытия карты.
                if let Some(audio) = &self.audio {
                    audio.play("GUI_BUTTON_INFO", 260, None);
                }
                log::debug!("HUD: Query (полноэкранная карта не перенесена)");
            }
            // `select(type, id)` из `PlayerScreenController`: режим руки.
            HudAction::Item(tab, id, item_kind) => {
                use crate::hud::HudItemKind;
                if let Some(sim) = &mut self.simulation {
                    let button = match item_kind {
                        HudItemKind::Room => 1,
                        HudItemKind::Creature => 2,
                        HudItemKind::Door => 3,
                        HudItemKind::Trap => 4,
                        HudItemKind::Spell => 5,
                    };
                    sim.press_gui_button(LOCAL_PLAYER, button, id as u16);
                }
                // Карточка существа: левый клик поднимает следующее существо
                // типа в руку, правый (ниже, в hud_right_click) зумит.
                if tab == HudTab::Creatures {
                    let state = self.card_state_under_cursor(&items);
                    self.card_creature_action(id, state, false);
                    return true;
                }
                let kind = match tab {
                    HudTab::Rooms => InteractionKind::Room,
                    HudTab::Spells => InteractionKind::Spell,
                    HudTab::Workshop if item_kind == HudItemKind::Door => InteractionKind::Door,
                    HudTab::Workshop => InteractionKind::Trap,
                    HudTab::Creatures => InteractionKind::None,
                };
                // Звук выбора иконки (`select(type, id)`): комната,
                // заклинание, Мастерская (`GUI_BUTTON_CKICK`).
                let category = match tab {
                    HudTab::Rooms => Some("GUI_BUTTON_TAB_ROOMS"),
                    HudTab::Spells => Some("GUI_BUTTON_TAB_SPELLS"),
                    HudTab::Workshop => Some("GUI_BUTTON_TAB_WORKSHOP"),
                    HudTab::Creatures => None,
                };
                if let (Some(category), Some(audio)) = (category, &self.audio) {
                    audio.play(category, 260, None);
                }
                self.interaction_kind = kind;
                self.interaction_item = i32::from(id);
                self.hud_state.selected = Some(action);
            }
            // `CustomScroll.back/forward`: сдвиг на колонку, зажат в
            // 0..maxScroll (пустая вкладка не листается: `setEnable(false)`).
            HudAction::TabScrollBack | HudAction::TabScrollForward => {
                // `playClickSound` стрелок прокрутки (`GUI_BUTTON_CKICK`).
                if let Some(audio) = &self.audio {
                    audio.play("GUI_BUTTON_DEFAULT", 260, None);
                }
                let count = self
                    .hud_state
                    .active_items
                    .as_deref()
                    .map_or(0, |items| crate::hud_assets::tab_grid_items(self.hud_state.active_tab, items).len());
                let area = self
                    .hud_assets
                    .as_ref()
                    .and_then(|assets| assets.tab_content_rect(self.hud_state.active_tab));
                let max = area
                    .map(|area| crate::hud_assets::max_scroll_for(self.hud_state.active_tab, area, count))
                    .unwrap_or(0);
                let delta = if action == HudAction::TabScrollForward { 1 } else { -1 };
                self.hud_state.tab_scroll = (self.hud_state.tab_scroll + delta).clamp(0, max);
            }
        }
        true
    }

    /// Ярлык карточки существа под курсором: фильтр `zoomTo`/`pickUp`
    /// (`getNextCreature(creatureId, state)`). У панели бесов фильтр есть
    /// только у idle/busy/fight (total — без фильтра).
    fn card_state_under_cursor(
        &self,
        items: &Option<Vec<crate::hud::HudTabItem>>,
    ) -> Option<crate::hud::CreatureUiState> {
        let cursor = self.cursor?;
        if let Some(state) = self
            .hud_assets
            .as_ref()?
            .worker_state_at(cursor.x as f32, cursor.y as f32)
        {
            return state;
        }
        let items = items.as_deref()?;
        self.hud_assets.as_ref()?.card_state_at(
            cursor.x as f32,
            cursor.y as f32,
            items,
            self.hud_state.worker_view,
            self.hud_state.tab_scroll,
        )
    }

    /// Клик по карточке существа (`CreatureCardManager.EventListener`):
    /// берёт следующее существо этого типа из мира, продвигая выбор
    /// (`selectionIndices`), и либо зумит к нему (`zoomTo`), либо поднимает
    /// его в руку (`pickUp`). `state` — фильтр ярлыка карточки (idle/fight
    /// и т.п., `CreatureUIState.matches`); `None` у `total`.
    fn card_creature_action(
        &mut self,
        creature_type: i16,
        state: Option<crate::hud::CreatureUiState>,
        zoom: bool,
    ) {
        let Some(world) = self.world.as_ref() else { return };
        let creatures: Vec<_> = world.creatures()
            .filter(|(_, creature)| {
                creature.owner_id == LOCAL_PLAYER
                    && crate::hud::card_type_id(&self.kwd, creature.creature_id) == creature_type
            })
            .collect();
        let next = self.hud_creature_selection.get(&creature_type).copied().unwrap_or(0);
        let Some((index, next)) = crate::hud::next_card_selection(creatures.len(), next, |index| {
            let (_, creature) = creatures[index];
            !creature.hand_carried()
                && state.is_none_or(|state| state.matches(
                    creature, crate::hud::creature_mood_state(creature, &self.kwd),
                ))
        }) else {
            return;
        };
        self.hud_creature_selection.insert(creature_type, next);
        let creature = creatures[index].0;
        if zoom {
            if let Some(position) = world.creature(creature).map(|c| c.pose.position) {
                self.start_pan(position, false);
            }
        } else {
            self.pickup_hovered(HoverTarget::Creature(creature));
        }
    }

    /// `PlayerScreenController.grabGold` -> `PlayerState.grabGold(100)` ->
    /// `GameWorldController.getGold(amount, playerId)`: если рука не полна,
    /// из сокровищниц забирается не больше `amount` и не больше
    /// `MAX_GOLD_PILE_OUTSIDE_TREASURY`, куча кладётся в руку.
    fn grab_gold(&mut self, amount: i32) {
        if !self.hand_is_full() {
            self.queue_hand_input(HandInput::GrabGold(amount));
        }
    }

    /// Команды открытой полной карты: растр и оверлей из мира.
    fn fullscreen_map_commands(&self) -> Vec<ok_ui::DrawCommand> {
        let Some(assets) = self.hud_assets.as_ref() else {
            return Vec::new();
        };
        let Some(world) = self.world.as_ref() else {
            return Vec::new();
        };
        let layout = self.fullscreen_map_layout();
        let hover = self.cursor.and_then(|cursor| {
            layout
                .screen_to_tile(
                    cursor.x as f32,
                    cursor.y as f32,
                    world.width as i32,
                    world.height as i32,
                )
        });
        // Иконка комнаты под курсором: GUI-иконка из каталога.
        let room_icon = hover
            .and_then(|(x, y)| {
                let tile = world.tile(x as u16, y as u16)?;
                let room = tile.room_id?;
                let room = world.rooms.get(room as usize)?;
                if room.destroyed {
                    return None;
                }
                let def = self.kwd.rooms.as_ref()?.get(&room.room_id)?;
                def.gui_icon
                    .as_ref()
                    .map(|icon| format!("Textures/{}.png", icon.name.replace('\\', "/")))
            });
        // `FullscreenMapOverlay.updateDots`: точки существ цвета владельца,
        // только видимые туманом и не в руке; нейтральные мигают.
        let dots: Vec<(f32, f32, u32)> = match self.minimap.as_ref() {
            Some(minimap) => {
                let palette = minimap.palette();
                let phase = minimap.rotation_phase();
                world
                    .creatures()
                    .filter(|(_, creature)| !creature.hand_carried())
                    .filter_map(|(_, creature)| {
                        let [x, z] = [creature.position()[0], creature.position()[2]];
                        let (Ok(tx), Ok(ty)) = (u16::try_from(x as i32), u16::try_from(z as i32)) else {
                            return None;
                        };
                        if !world.is_explored(tx, ty) {
                            return None;
                        }
                        let (sx, sy) = layout.tile_to_screen(x, z, world.width as i32, world.height as i32);
                        let argb = if creature.owner_id == ok_game::world::NEUTRAL_PLAYER_ID {
                            crate::minimap::neutral_rotation_colour(phase)
                        } else {
                            palette.argb(
                                crate::minimap::colour_class::OWNED_SOLID_BASE as usize
                                    + creature.owner_id as usize,
                            )
                        };
                        Some((sx, layout.screen_height() as f32 - sy, argb))
                    })
                    .collect()
            }
            None => Vec::new(),
        };
        assets.fullscreen_map_commands(
            &layout,
            world.width as i32,
            world.height as i32,
            hover,
            room_icon.as_deref(),
            &dots,
        )
    }

    /// ПКМ по панели миникарты (`MinimapPanelState.onMouseButtonEvent`):
    /// отмена инструмента и открытие полной карты. `true` — клик поглощён.
    fn open_fullscreen_map_from_minimap(&mut self) -> bool {
        let Some(cursor) = self.cursor else {
            return false;
        };
        let Some(rect) = self
            .hud_assets
            .as_ref()
            .and_then(|assets| assets.minimap_rect())
        else {
            return false;
        };
        if !crate::minimap::screen_point_in_panel(rect, cursor.x as f32, cursor.y as f32) {
            return false;
        }
        if !self.input_scope().regular_hud() {
            return false;
        }
        // `cancelToolAndRecompute`: режим руки сбрасывается в NONE.
        self.cancel_tool_selection();
        if self.fullscreen_map.open(true) {
            self.middle_drag = false;
            self.minimap_drag = false;
        }
        true
    }

    fn input_scope(&self) -> GameplayInputScope {
        GameplayInputScope {
            paused: self.hud_state.options_visible || self.end_game.is_some(),
            map_open: self.fullscreen_map.is_open(),
            cinematic: cinematic_blocks_hand(self.widescreen, self.trigger_camera.as_ref()),
            possessing: self.possession_view.is_some() || self.possession_flight.is_some()
                || self.world.as_ref().and_then(possessed_creature).is_some(),
            hud_hidden: self.hud_hidden,
            console_open: self.console.is_open(),
        }
    }

    /// Раскладка полной карты под текущее окно.
    fn fullscreen_map_layout(&self) -> MapLayout {
        let size = self.window.as_ref().map(|window| window.inner_size());
        MapLayout::new(
            size.map_or(640, |size| size.width as i32),
            size.map_or(480, |size| size.height as i32),
        )
    }

    /// Клик по открытой полной карте: `onMouseButtonEvent`. ЛКМ по тайлу
    /// закрывает карту и наводит камеру, ПКМ просто закрывает.
    fn fullscreen_map_click(&mut self, left: bool) {
        let Some(cursor) = self.cursor else { return };
        let layout = self.fullscreen_map_layout();
        let (width, height) = self
            .world
            .as_ref()
            .map_or((1, 1), |world| (world.width as i32, world.height as i32));
        // winit: начало сверху; `MapLayout` тоже сверху (в отличие от jME).
        let input = self.fullscreen_map.mouse_released(
            left, &layout, cursor.x as f32, cursor.y as f32, width, height,
        );
        apply_fullscreen_map_input(&mut self.camera, input);
    }

    /// Пересобрать иконки активной вкладки из мира (`populateRoomTab` и др.).
    fn refresh_hud_items(&mut self) {
        let Some(world) = self.world.as_ref() else { return };
        if world.keeper(LOCAL_PLAYER).is_some() {
            self.hud_state.active_items = Some(match self.hud_state.active_tab {
                HudTab::Creatures => crate::hud::creature_items_for(
                    &crate::hud::HudCreatures::from_world(world, &self.kwd, LOCAL_PLAYER)
                ),
                HudTab::Rooms => crate::hud::room_items_for(&self.kwd, world, LOCAL_PLAYER),
                HudTab::Spells => crate::hud::spell_items_for(world, &self.kwd, LOCAL_PLAYER),
                HudTab::Workshop => crate::hud::workshop_items_for(&self.kwd, world, LOCAL_PLAYER),
            });
        }
    }

    /// Порт `PlayerCameraState`: слушатель — позиция камеры, а при взгляде
    /// вниз — точка взгляда на полу (`getLookAt`).
    fn update_audio_listener(&self) {
        let Some(audio) = &self.audio else { return };
        let position = if self.camera.dir[1] < -0.01 {
            let [x, y] = self.camera.look_at_point();
            Position::new(x, y)
        } else {
            Position::new(self.camera.eye[0], self.camera.eye[2])
        };
        audio.set_listener(position);
    }

    /// Порт `MusicLevelState.update` + `SoundState.update` для музыки:
    /// бой поднимает уровень, суммарная угроза врагов — выше, Рогатый жнец
    /// сразу до четвёртого; затем уровень публикуется как интенсивность и
    /// откатывается к первому. Интенсивность уходит в звуковой движок.
    fn update_music_level(&mut self) {
        let (Some(audio), Some(world)) = (self.audio.as_ref(), self.world.as_ref()) else {
            return;
        };
        let Some(keeper) = world.keeper(LOCAL_PLAYER) else {
            return;
        };
        // `getVariable(type, default)` в Java: отсутствующая переменная
        // (значение 0) даёт значение по умолчанию.
        let threshold = |kind: ok_assets::kwd::variables::MiscType, default: i32| {
            match world.level_variable(kind.value()) {
                0 => default,
                value => value,
            }
        };
        let state = ok_audio::music::MusicLevelState::new(
            [
                threshold(ok_assets::kwd::variables::MiscType::MusicLevelTwoThreatThreshold, 100),
                threshold(ok_assets::kwd::variables::MiscType::MusicLevelThreeThreatThreshold, 500),
                threshold(ok_assets::kwd::variables::MiscType::MusicLevelFourThreatThreshold, 1500),
            ],
        );
        let creatures = world.music_creatures(&self.kwd);
        state.update(
            &mut self.music_level,
            &creatures,
            |player| keeper.is_ally(player),
            |player| keeper.is_enemy(player),
        );
        self.music_level.update();
        audio.set_music_intensity(self.music_level.intensity());
    }

    /// Порт `AmbienceState.update` + `AmbienceDriver`: сканирует 11x11 вокруг
    /// слушателя не чаще раза в 250 мс (или после переезда), затем ведёт
    /// атмосферные слои. Скан берёт только исследованные тайлы (`getExploredTerrain`).
    fn update_ambience(&mut self, now_ms: u64, possessing: bool) {
        let Some(audio) = self.audio.as_ref() else { return };
        let Some(world) = self.world.as_ref() else { return };
        let listener = if self.camera.dir[1] < -0.01 {
            let [x, y] = self.camera.look_at_point();
            Position::new(x, y)
        } else {
            Position::new(self.camera.eye[0], self.camera.eye[2])
        };
        let listener_tile = (listener.x.round() as i32, listener.y.round() as i32);
        let stale = match &self.ambience_scan {
            Some((tile, at, _, _)) => {
                *tile != listener_tile || now_ms.wrapping_sub(*at) >= ok_audio::ambience::SCAN_INTERVAL_MS
            }
            None => true,
        };
        if stale {
            let mut cells = Vec::with_capacity(ok_audio::ambience::GRID_SIZE * ok_audio::ambience::GRID_SIZE);
            for dy in -ok_audio::ambience::GRID_RADIUS..=ok_audio::ambience::GRID_RADIUS {
                for dx in -ok_audio::ambience::GRID_RADIUS..=ok_audio::ambience::GRID_RADIUS {
                    let (x, y) = (listener_tile.0 + dx, listener_tile.1 + dy);
                    let explored = u16::try_from(x)
                        .ok()
                        .zip(u16::try_from(y).ok())
                        .is_some_and(|(x, y)| world.is_explored(x, y));
                    let category = if !explored {
                        None
                    } else {
                        world
                            .render_terrain(&self.kwd, x as u16, y as u16)
                            .map(|terrain| {
                                let first_person = possessing
                                    && !terrain.sound_category_first_person.is_empty();
                                if first_person {
                                    terrain.sound_category_first_person.clone()
                                } else {
                                    terrain.sound_category.clone()
                                }
                            })
                    };
                    cells.push(category);
                }
            }
            // `findNearestTorch`: факелы в стенах, ищутся через пол под ними,
            // в квадрате радиуса 1 вокруг слушателя.
            let mut nearest: Option<Position> = None;
            let mut nearest_distance = f32::MAX;
            for dy in -ok_audio::ambience::TORCH_RADIUS..=ok_audio::ambience::TORCH_RADIUS {
                for dx in -ok_audio::ambience::TORCH_RADIUS..=ok_audio::ambience::TORCH_RADIUS {
                    let p = (listener_tile.0 + dx, listener_tile.1 + dy);
                    let distance = ((dx * dx + dy * dy) as f32).sqrt();
                    if distance < nearest_distance && torch::has_torch(world, &self.kwd, p) {
                        nearest = Some(Position::new(p.0 as f32, p.1 as f32));
                        nearest_distance = distance;
                    }
                }
            }
            self.ambience_scan = Some((listener_tile, now_ms, cells, nearest));
        }
        let Some((_, _, cells, nearest_torch)) = &self.ambience_scan else { return };
        let nearest_torch = *nearest_torch;
        let driver = self
            .ambience
            .get_or_insert_with(ok_audio::ambience::AmbienceDriver::new);
        driver.update(
            audio,
            now_ms,
            Some(cells.as_slice()),
            listener,
            nearest_torch,
            self.music_level.intensity(),
        );
    }

    /// `SoundState.startLevelBackground` starts only music. The ambient
    /// event belongs to `AmbienceDriver`, which owns and stops its voices.
    fn start_level_audio(&mut self) {
        let Some(audio) = &self.audio else { return };
        // `Main.applySoundSettings`: громкости настроек игры (дефолты Java).
        audio.set_volumes(self.settings_volumes);
        self.update_audio_listener();
        // `SoundState.startLevelBackground`: MusicLevel начинается с SILENT,
        // поэтому интенсивность 0; без события остаётся только ambient.
        let track = self.kwd.level.as_ref().map_or(0, |level| level.soundtrack);
        let event = MUSIC_TRACKS
            .get(track as usize)
            .copied()
            .filter(|event| *event != 0);
        if let Some(event) = event {
            if audio.play_music(event, MUSIC_LEVEL_SILENT).is_none() {
                log::warn!("MUSIC event {event} не найден");
            }
        }
    }

    /// Порт `SoundManager.shutdown`/`stopAll`: снять фоновые голоса уровня.
    /// `AudioEngine::drop` затем шлёт `Shutdown` и глушит остальные голоса.
    fn stop_level_audio(&mut self) {
        let Some(audio) = self.audio.take() else { return };
        audio.stop_all("AMBIENCE");
        audio.stop_all("MUSIC");
    }

    fn rebuild_scene(&mut self) {
        self.refresh_hud_items();
        if let Some(world) = &self.world {
            let phase = self.heart_visibility.visibility_phase();
            // Статика строится один раз (и при смене фазы сердца), динамика —
            // каждый кадр: сердце анимировано, пламя — billboard.
            let static_rebuilt = self.static_scene.flashes.is_none() || self.scene.is_none() || self.static_phase != phase;
            if static_rebuilt {
                // Статическое поле пересобрано — кэш его вклада недействителен.
                self.light_cache.positions.clear();
                // R1: ambient и источники света пересобираются вместе со
                // статикой (террейн мог измениться).
                self.ambient = AmbientGrid::from_world(world, &self.kwd);
                let static_sources = collect_static_lights(world, &self.kwd, self.menu_settings.display.gamma);
                self.static_lights = LightField::new(static_sources.clone());
                self.baked_lights = LightField::new(static_sources);
                // U22/R27: поле деформации пересобирается вместе со статикой.
                let deformer = build_deformer(world, &self.kwd);
                self.torch_layout = torch::TorchLayout::new(torch::build(world, &self.kwd), |p| deformer.deform(p));
                self.deformer = Some(deformer);
                self.ceiling_batches = if self.ceiling_visible {
                    ceiling::build_ceiling_with_visibility(world, &self.kwd,
                        self.textures.as_ref(), self.deformer.as_ref(), |x, y| world.is_visible(x, y))
                } else {
                    Vec::new()
                };
                let static_scene = build_scene(
                    world,
                    &self.kwd,
                    &self.pending_tagged,
                    self.textures.as_ref(),
                    self.meshes.as_mut().map(std::cell::RefCell::get_mut),
                    self.anim_time,
                    self.shot_subtick,
                    &self.heart_visibility,
                    self.camera.eye,
                    &self.ambient,
                    &self.baked_lights,
                    &self.static_lights,
                    &LightField::default(),
                    ScenePart::Static,
                    &self.torch_layout.models,
                    &self.creature_views,
                    &self.effects,
                    self.deformer.as_ref(),
                    None,
                    &mut [],
                    // Подсветка наведения — только в динамике: статика
                    // кешируется и не должна знать о курсоре.
                    None,
                );
                self.static_relight = StaticRelight::new(&static_scene);
                self.static_scene.install(static_scene, &mut self.scene);
                self.static_phase = phase;
            }
            // `LightModulators.update`: часы мерцания/пульсации.
            self.light_state.sync(self.torch_layout.lights.len(), false);
            self.light_state.update(self.last_dt);
            // Свет порталов пульсирует по комнатам; `addPortalLight` заменяет
            // свет комнаты, `removeRoomLight` снимает свет снятой.
            self.light_state.sync_portals(
                world
                    .rooms
                    .iter()
                    .enumerate()
                    .filter(|(_, room)| room.room_id == 3 || room.room_id == 25)
                    .map(|(index, _)| index as u32),
            );
            // Текущие источники сущностей (двигаются каждый кадр) плюс
            // курсорный свет (`updateCursorLight` вызывается каждый кадр).
            let cheap_lighting = self.light_state.cheap_lighting;
            let mut dynamic_sources = collect_entity_lights(
                world,
                &self.kwd,
                &mut self.light_state,
                cheap_lighting,
            );
            // Мерцающие факелы и пульсирующие порталы пересчитываются каждый
            // кадр, поэтому живут в динамике, а не в статической запечке.
            dynamic_sources.extend(collect_modulated_lights(
                world,
                &self.kwd,
                &self.light_state,
                &self.torch_layout.lights,
            ));
            dynamic_sources.extend(collect_effect_lights(&self.effects, &mut self.light_state));
            let cursor_light = self.update_cursor_light();
            self.cursor_light_in_scene = cursor_light.is_some();
            dynamic_sources.extend(cursor_light);
            let dynamic_lights = LightField::new(dynamic_sources);
            // `interactiveControl` этого кадра: наведение (подсветка модели).
            let hovered = if self.cursor_on_gui() || self.fullscreen_map.is_open() {
                None
            } else {
                let pointed = self.pointed_cursor_state();
                pointed.hovered.filter(|_| pointed.own_interactive)
            };
            let dynamic = build_scene(
                world,
                &self.kwd,
                &self.pending_tagged,
                self.textures.as_ref(),
                self.meshes.as_mut().map(std::cell::RefCell::get_mut),
                self.anim_time,
                self.shot_subtick,
                &self.heart_visibility,
                self.camera.eye,
                &self.ambient,
                &self.baked_lights,
                &self.static_lights,
                &dynamic_lights,
                ScenePart::Dynamic,
                &self.torch_layout.models,
                &self.creature_views,
                &self.effects,
                self.deformer.as_ref(),
                Some(&mut self.light_cache),
                &mut self.ceiling_batches,
                hovered,
            );
            // The newly built static buffer, or the same prefix used by the last
            // frame. No need for a copy of the whole level on each terrain/fog edit.
            let mut scene = self.scene.take().expect("static scene was built above");
            let static_vertices = scene.static_vertex_count;
            scene.vertices.truncate(static_vertices);
            let recolored = self.static_relight.update(&mut scene, &self.ambient,
                &self.static_lights, dynamic_lights);
            scene.batches.retain(|batch| batch.start < static_vertices);
            for mut batch in dynamic.batches {
                batch.start += static_vertices;
                scene.batches.push(batch);
            }
            scene.vertices.extend(dynamic.vertices);
            scene.has_animations = dynamic.has_animations;
            // Рендер копирует в D3D9 только хвост после статического префикса.
            scene.static_vertex_count = static_vertices;
            // Порт очередей jME: непрозрачные батчи первыми, прозрачные — последними.
            scene.batches.sort_by_key(|b| (b.alpha_blend, b.alpha_additive));
            self.scene = Some(scene);
            // Статика пересобралась — полная перезаливка; иначе только
            // динамический хвост (главный источник лагов — Lock/Unlock
            // всего буфера каждый кадр).
            if let Some(r) = &mut self.renderer {
                if static_rebuilt {
                    r.invalidate_scene();
                } else {
                    r.invalidate_dynamic();
                    if let Some(range) = recolored {
                        r.invalidate_static_colors(range);
                    }
                }
            }
        }
    }

    /// Забрать и применить триггерные события кадра (`PlayerService` у Java).
    /// Камера и widescreen дополнительно гейтятся вселением здесь, хотя
    /// `triggers_logic` их уже не эмитит вселённому хранителю в Java-паритете.
    fn drain_trigger_events(&mut self) {
        let events = match &mut self.simulation {
            Some(simulation) => simulation.take_trigger_events(),
            None => return,
        };
        if events.is_empty() {
            return;
        }
        let possessing = self
            .world
            .as_ref()
            .is_some_and(|world| possessed_creature(world).is_some());
        for event in events {
            match event {
                TriggerEvent::ShowHealthFlower { player_id, creature_id, value, .. } => {
                    if player_id == LOCAL_PLAYER && self.world.as_ref().is_some_and(|world| {
                        world.visible_creatures().any(|(id, creature)| {
                            id == creature_id && creature.health.is_some()
                        })
                    }) {
                        self.creature_views.show_scripted_flower(
                            creature_id, self.anim_time, value as i32,
                        );
                    }
                }

                TriggerEvent::FlashButton {
                    button_type,
                    target_id,
                    available,
                    value,
                    player_id,
                    ..
                } => {
                    if player_id == LOCAL_PLAYER {
                        if let Some(key) = HudFlashTarget::from_trigger(button_type, target_id) {
                            if available {
                                // `HudButtonFlasher.flash`: 0 секунд — до остановки.
                                let remaining = if value > 0 {
                                    value as f32
                                } else {
                                    f32::INFINITY
                                };
                                self.flashing_buttons.insert(key, remaining);
                            } else {
                                self.flashing_buttons.remove(&key);
                            }
                        }
                    }
                }
                TriggerEvent::FollowCameraPath {
                    path_id,
                    position,
                    player_id,
                    ..
                } => {
                    if player_id == LOCAL_PLAYER && !possessing {
                        self.start_camera_path(path_id, position);
                    }
                }
                TriggerEvent::ZoomToActionPoint {
                    position,
                    player_id,
                    ..
                } => {
                    if player_id == LOCAL_PLAYER && !possessing {
                        self.add_script_pan(position);
                    }
                }
                TriggerEvent::RotateAroundActionPoint {
                    angle,
                    time,
                    player_id,
                    ..
                } => {
                    // Позиция/relative Java-контролом не используются
                    // (вращение вокруг собственной точки взгляда камеры).
                    if player_id == LOCAL_PLAYER && !possessing && time > 0 {
                        self.script_camera_controls.push(ScriptCameraControl::Rotate {
                            radians_per_second: (angle as f32).to_radians(),
                            remaining: time as f32,
                        });
                    }
                }
                TriggerEvent::DisplayObjective {
                    position: Some(position),
                    player_id,
                    ..
                } => {
                    // Java `DISPLAY_OBJECTIVE` — только zoom на AP.
                    if player_id == LOCAL_PLAYER && !possessing {
                        self.add_script_pan(position);
                    }
                }
                TriggerEvent::SetWidescreenMode {
                    available,
                    player_id,
                    ..
                } => {
                    if player_id == LOCAL_PLAYER && !possessing {
                        if available { self.cancel_cinematic_pointer_drag(); }
                        self.widescreen = available;
                    }
                }
                TriggerEvent::ZoomToCreature {
                    creature_id,
                    player_id,
                    ..
                } => {
                    if player_id == LOCAL_PLAYER && !possessing {
                        let target = self
                            .world
                            .as_ref()
                            .and_then(|world| world.creature(creature_id))
                            .map(|creature| creature.pose.position);
                        if let Some(position) = target {
                            self.add_script_pan(position);
                        }
                    }
                }
                TriggerEvent::DisplayTextString { text_id, .. } => {
                    // `PlayerState.showMessage`: шаблон `${level.N}` в очередь
                    // сообщений (`SystemMessageState.addMessageIfAttached`);
                    // Nifty раскрывает ключ при показе текста.
                    let text = self.level_texts.resolve(&format!("${{level.{text_id}}}"));
                    self.push_system_message(MessageType::Info, text);
                }
                TriggerEvent::PlaySpeech { speech_id, show_text, .. } => {
                    self.enqueue_narration(Narration::Level { id: speech_id, show_text });
                }
                // Остальное (например, союз) — мировая часть уже
                // выполнена, рендер-действий у этих событий нет.
                _ => {}
            }
        }
    }

    fn enqueue_narration(&mut self, line: Narration) {
        let level_category = self.kwd.level.as_ref().map_or("", |level| level.sound_category.as_str());
        let enabled = self.menu_settings.voice_enabled;
        let exists = enabled && self.audio.as_ref().is_some_and(|audio| {
            audio.category(line.category(level_category)).is_some()
        });
        self.narration.enqueue(line, enabled, exists);
    }

    fn update_narration(&mut self) {
        let Some(audio) = self.audio.as_ref() else { return };
        let category = self.kwd.level.as_ref().map_or("", |level| level.sound_category.as_str());
        let started = self.narration.update(
            |handle| audio.voice_is_live(handle),
            |line| {
                let category = line.category(category);
                let handle = audio.play_speech_in(category, line.id());
                if handle.is_none() {
                    log::warn!("речь: не удалось начать событие {} из {category}", line.id());
                }
                handle
            },
        );
        if let Some(line) = started {
            let text = line.text(&self.level_texts, &self.mentor_texts);
            if matches!(line, Narration::Level { show_text: true, .. }) {
                self.cinematic_text.clone_from(&text);
            }
            self.push_system_message(MessageType::Info, text);
        }
    }

    /// `SystemMessageState.addMessageIcon`: сообщение в очередь HUD.
    fn push_system_message(&mut self, kind: MessageType, text: String) {
        let created_ms = self.start.elapsed().as_millis() as u64;
        self.message_blink_started_ms = created_ms;
        log::info!("сообщение: {kind:?}: {text}");
        self.system_messages.push(SystemMessage {
            kind,
            text,
            created_ms,
            unread: true,
        });
    }

    /// `SystemMessageState.update`: снять сообщения старше 60 секунд.
    fn expire_system_messages(&mut self) {
        let now_ms = self.start.elapsed().as_millis() as u64;
        self.system_messages
            .retain(|message| now_ms.saturating_sub(message.created_ms) <= MESSAGE_LIFETIME_MS);
    }

    /// Прямоугольник окна сообщения: `messageBox` 450x250, x 45%, y 50%,
    /// снизу справа, отступы 20px (`GameHUD.xml:206`). `ok-ui` не переносит
    /// абсолютные x/y атрибуты, поэтому раскладка считается здесь.
    fn message_box_rect(&self) -> Option<[f32; 4]> {
        let size = self.window.as_ref()?.inner_size();
        let (w, h) = (size.width.max(1) as f32, size.height.max(1) as f32);
        let box_w = 450.0f32.min(w - 40.0).max(0.0);
        let box_h = 250.0f32.min(h - 40.0).max(0.0);
        let x = (w - box_w - 20.0).max(0.0);
        let y = (h - box_h - 20.0).max(0.0);
        Some([x, y, box_w, box_h])
    }

    /// Кнопка Close окна сообщения (`#buttonPanel`, 32px, внизу справа).
    fn message_box_close_rect(&self) -> Option<[f32; 4]> {
        let [x, y, w, h] = self.message_box_rect()?;
        Some([x + w - 50.0, y + h - 45.0, 32.0, 32.0])
    }

    /// Кнопка TICK окна сообщения: просто закрыть окно, оставив иконку
    /// (`closeMessage`, левее EXIT).
    fn message_box_tick_rect(&self) -> Option<[f32; 4]> {
        let [x, y, w, h] = self.message_box_rect()?;
        Some([x + w - 90.0, y + h - 45.0, 32.0, 32.0])
    }

    /// Клик по кнопкам окна сообщения: EXIT удаляет иконку-источник, TICK
    /// только закрывает окно (`MessageBoxControl.dismissMessage`/`closeMessage`).
    fn message_box_click(&mut self) -> bool {
        let Some(cursor) = self.cursor else {
            return false;
        };
        if self.message_box.is_none() {
            return false;
        }
        let (x, y) = (cursor.x as f32, cursor.y as f32);
        let inside =
            |[rx, ry, rw, rh]: [f32; 4]| x >= rx && x <= rx + rw && y >= ry && y <= ry + rh;
        if self.message_box.as_ref().is_some_and(|message| message.source.is_some())
            && self.message_box_close_rect().is_some_and(inside)
        {
            let source = self
                .message_box
                .as_ref()
                .and_then(|message_box| message_box.source);
            if let Some(source) = source {
                if source < self.system_messages.len() {
                    self.system_messages.remove(source);
                }
            }
            self.message_box = None;
            self.hud_state.message_box_visible = false;
            return true;
        }
        if self.message_box_tick_rect().is_some_and(inside) {
            self.message_box = None;
            self.hud_state.message_box_visible = false;
            return true;
        }
        false
    }

    fn add_script_pan(&mut self, to: [f32; 2]) {
        self.script_camera_controls.push(ScriptCameraControl::Pan {
            from: self.camera.look_at_point(),
            to,
            tick: 0.0,
        });
    }

    /// Линейный переход точки взгляда (`PlayerCameraControl`, zoom-to).
    fn start_pan(&mut self, to: [f32; 2], transition: bool) {
        if let Some(TriggerCameraAnim::Path { stored, .. }) = self.trigger_camera.take() {
            self.camera = stored;
            self.widescreen = false;
        }
        self.trigger_camera = Some(TriggerCameraAnim::Pan {
            from: self.camera.look_at_point(),
            to,
            transition,
            tick: 0.0,
            cinematic_fallback: false,
        });
    }

    fn cancel_cinematic_pointer_drag(&mut self) {
        self.tag_drag.cancel();
        self.tagging = false;
        self.minimap_drag = false;
        self.middle_drag = false;
        self.hud_state.pointer.pressed = false;
    }

    /// Старт свипа `EnginePath{path_id}` от AP (`doTransition`); без файла
    /// свипа — обычный pan на точку AP.
    fn start_camera_path(&mut self, path_id: u16, position: [f32; 2]) {
        self.cancel_cinematic_pointer_drag();
        let points = self.load_engine_path(path_id, position);
        if points.len() >= 2 {
            let rail = crate::cinematic_rail::Rail::new(points.iter().map(|p| p.eye).collect());
            self.trigger_camera = Some(TriggerCameraAnim::Path {
                rail, points,
                elapsed: 0.0,
                stored: self.camera.clone(),
            });
            self.widescreen = true;
        } else {
            log::warn!("триггер: свип EnginePath{path_id} недоступен — pan на AP");
            self.start_pan(position, true);
            if let Some(TriggerCameraAnim::Pan { cinematic_fallback, .. }) = &mut self.trigger_camera {
                *cinematic_fallback = true;
            }
        }
    }

    /// Загрузить записи `EnginePath{path_id}.KCS` из `Paths.WAD` и поставить
    /// камеру на каждую от точки AP (как `Cinematic` + `apply_sweep_entry`).
    fn load_engine_path(&self, path_id: u16, start: [f32; 2]) -> Vec<CameraPathPoint> {
        use ok_assets::kcs::KcsFile;
        use ok_assets::wad::WadFile;
        let wad_path = self.dk2_root.join("Data").join("Paths.WAD");
        let wad = match WadFile::open(&wad_path) {
            Ok(wad) => wad,
            Err(error) => {
                log::warn!("триггер: {error}"); 
                return Vec::new();
            }
        };
        let target = format!("EnginePath{path_id}.KCS");
        let Some(name) = wad
            .wad_file_entries()
            .find(|entry| entry.eq_ignore_ascii_case(&target))
        else {
            return Vec::new();
        };
        let Ok(data) = wad.get_file_data(name) else {
            return Vec::new();
        };
        let Ok(kcs) = KcsFile::parse(&data) else {
            return Vec::new();
        };
        let mut scratch = self.camera.clone();
        kcs.entries
            .iter()
            .map(|entry| {
                scratch.apply_game_sweep_entry(entry, start);
                CameraPathPoint {
                    eye: scratch.eye,
                    rotation: crate::player_camera::Quat::from_axes(scratch.left, scratch.up, scratch.dir),
                    fov: entry.lens,
                }
            })
            .collect()
    }

    /// Продвинуть анимацию камеры от триггеров на `dt`.
    fn update_trigger_camera(&mut self, dt: f32) {
        let Some(anim) = self.trigger_camera.take() else {
            return;
        };
        match anim {
            TriggerCameraAnim::Pan { from, to, mut tick, transition, cinematic_fallback } => {
                // `zoomToPosition(position, animate)`: с анимацией —
                // линейный переход `PlayerCameraControl` (скорость 1.5),
                // без неё `setCameraLookAt` сразу ставит точку взгляда.
                if !transition {
                    self.camera.set_look_at(to);
                    return;
                }
                tick += dt * TRIGGER_ZOOM_SPEED;
                let t = tick.min(1.0);
                self.camera.set_look_at([
                    from[0] + (to[0] - from[0]) * t,
                    from[1] + (to[1] - from[1]) * t,
                ]);
                if tick < 1.0 {
                    self.trigger_camera = Some(TriggerCameraAnim::Pan { from, to, tick, transition, cinematic_fallback });
                } else if cinematic_fallback {
                    self.widescreen = false;
                }
            }
            TriggerCameraAnim::Path {
                rail, points,
                mut elapsed,
                stored,
            } => {
                elapsed += dt;
                let duration = points.len() as f32 / TRIGGER_PATH_FPS;
                if elapsed >= duration {
                    // Java на стопе применяет последнюю запись и сразу
                    // восстанавливает сохранённую камеру, widescreen — off.
                    self.camera = stored;
                    self.widescreen = false;
                } else {
                    let (eye, index, t) = rail.sample(elapsed, duration);
                    let a = points[index];
                    let b = points[index + 1];
                    let [left, up, dir] = a.rotation.slerp(b.rotation, t).axes();
                    self.camera.eye = eye;
                    self.camera.dir = dir;
                    self.camera.left = left;
                    self.camera.up = up;
                    self.camera.set_sweep_fov(a.fov + (b.fov - a.fov) * t);
                    self.trigger_camera = Some(TriggerCameraAnim::Path {
                        rail, points,
                        elapsed,
                        stored,
                    });
                }
            }
        }
    }

    /// Тик мигания кнопок (`HudButtonFlasher.update`): обратный отсчёт
    /// оставшегося времени; бесконечные (`value == 0`) живут до остановки.
    fn update_flash_buttons(&mut self, dt: f32) {
        if self.flashing_buttons.is_empty() {
            return;
        }
        self.flash_blink_time += dt;
        self.flashing_buttons.retain(|_, remaining| {
            if remaining.is_infinite() {
                true
            } else {
                *remaining -= dt;
                *remaining > 0.0
            }
        });
    }

    /// Наложить поверх HUD-команд мигание кнопок и widescreen-полосы.
    fn apply_trigger_hud_overlays(&mut self, commands: &mut Option<Vec<ok_ui::DrawCommand>>) {
        let Some(commands) = commands else {
            return;
        };
        let bright = ((self.flash_blink_time / FLASH_BLINK_TIME) as u64).is_multiple_of(2);
        if bright && !self.widescreen && !self.hud_hidden && self.possession_view.is_none() {
            if let Some(assets) = &self.hud_assets {
                commands.extend(self.flashing_buttons.keys().filter_map(|&target| {
                    assets.flash_command(&self.hud_state, target)
                }));
            }
        }
        if self.widescreen {
            // GameHUD.xml переключается на отдельный экран cinematic.
            commands.clear();
            if let Some(window) = &self.window {
                let size = window.inner_size();
                let (w, h) = (size.width.max(1) as f32, size.height.max(1) as f32);
                for rect in widescreen_bars(w, h) {
                    commands.push(ok_ui::DrawCommand {
                        rect,
                        kind: ok_ui::DrawKind::Solid { color: 0xFF00_0000 },
                    });
                }
            }
        }
        if self.widescreen {
            self.push_subtitles(commands);
        } else if !self.hud_hidden && self.possession_view.is_none() {
            self.push_message_commands(commands);
        }
    }

    /// Очередь сообщений (`#systemMessages`), окно `messageBox` и субтитр
    /// `speechText` cinematic-экрана.
    fn push_message_commands(&mut self, commands: &mut Vec<ok_ui::DrawCommand>) {
        // Иконки: не прочитанные мигают кадром 02 (`onActive`), иначе 00.
        let pointer = HudPointer {
            position: self.cursor.filter(|_| !self.hud_state.options_visible
                && !self.hud_state.console_visible && self.possession_view.is_none())
                .map(|cursor| [cursor.x as f32, cursor.y as f32]),
            pressed: self.hud_state.pointer.pressed,
        };
        let message_cover = if self.hud_state.message_box_visible { self.message_box_rect() } else { None };
        let pulse_ms = (self.start.elapsed().as_millis() as u64)
            .saturating_sub(self.message_blink_started_ms);
        let icons = self.system_message_icons();
        for (index, message) in self.system_messages.iter().enumerate() {
            let Some(rect) = icons.get(index).copied() else {
                break;
            };
            let over = pointer.over(rect)
                && !message_cover.is_some_and(|cover| pointer.over(cover));
            let frame = message.icon_frame(over, pulse_ms);
            commands.push(ok_ui::DrawCommand {
                rect,
                kind: ok_ui::DrawKind::Image {
                    texture: message.kind.texture(frame),
                    uv: [0.0, 0.0, 1.0, 1.0],
                    color: 0xFFFF_FFFF,
                },
            });
        }
        if self.hud_state.message_box_visible {
            let box_text = self
                .message_box
                .as_ref()
                .map(|message_box| message_box.text.clone());
            if let (Some(text), Some([x, y, w, h]), Some(close), Some(tick)) = (
                box_text,
                self.message_box_rect(),
                self.message_box_close_rect(),
                self.message_box_tick_rect(),
            ) {
                // Фон `text_box-m.png` (тёмный прямоугольник) и текст.
                commands.push(ok_ui::DrawCommand {
                    rect: [x, y, w, h],
                    kind: ok_ui::DrawKind::Solid { color: 0xC000_0000 },
                });
                commands.push(ok_ui::DrawCommand {
                    rect: [x + 16.0, y + 16.0, w - 32.0, h - 64.0],
                    kind: ok_ui::DrawKind::Text {
                        text,
                        font: "Ingame18".to_string(),
                        size: 18,
                        color: 0xFFBB_BCBB,
                        halign: ok_ui::HAlign::Left,
                        valign: ok_ui::VAlign::Top,
                    },
                });
                // MessageBoxControl creates mt-tick / mt-exit with the
                // normal/hover/pressed frames 00/01/02 in MyControls.xml.
                for (rect, button, label) in [(tick, "tick", "OK"), (close, "exit", "X")] {
                    if button == "exit" && self.message_box.as_ref().is_some_and(|b| b.source.is_none()) {
                        continue;
                    }
                    let texture = format!("Textures/GUI/Tabs/Messages/mt-{button}-{:02}.png",
                        pointer.button_frame(rect));
                    if self.textures.as_ref().is_some_and(|textures| textures.has(&texture)) {
                        commands.push(hud_image(rect, texture));
                        continue;
                    }
                    commands.push(ok_ui::DrawCommand {
                        rect,
                        kind: ok_ui::DrawKind::Solid {
                            color: if pointer.over(rect) { 0xFF55_5555 } else { 0xFF33_3333 },
                        },
                    });
                    commands.push(ok_ui::DrawCommand {
                        rect,
                        kind: ok_ui::DrawKind::Text {
                            text: label.to_string(),
                            font: "Ingame28".to_string(),
                            size: 28,
                            color: 0xFFEE_EEEE,
                            halign: ok_ui::HAlign::Center,
                            valign: ok_ui::VAlign::Center,
                        },
                    });
                }
            }
        }
    }

    fn push_subtitles(&self, commands: &mut Vec<ok_ui::DrawCommand>) {
        // Субтитр (`speechText`): нижняя 12%-полоса cinematic-экрана.
        if !self.cinematic_text.is_empty() && self.widescreen {
            if let Some(window) = &self.window {
                let size = window.inner_size();
                let (w, h) = (size.width.max(1) as f32, size.height.max(1) as f32);
                let band = h * 0.12;
                commands.push(ok_ui::DrawCommand {
                    rect: [w * 0.05, h - band, w * 0.9, band - 8.0],
                    kind: ok_ui::DrawKind::Text {
                        text: self.cinematic_text.clone(),
                        font: "speechText/Ingame18".to_string(),
                        size: 18,
                        color: 0xFFBB_BCBB,
                        halign: ok_ui::HAlign::Center,
                        valign: ok_ui::VAlign::Center,
                    },
                });
            }
        }
    }

    /// Вселение: вход/выход, подача движения в мир, камера в голове
    /// существа. Возвращает `true`, пока локальный хранитель вселился.
    fn update_possession(&mut self, dt: f32) -> bool {
        let current = self
            .world
            .as_ref()
            .and_then(possessed_creature);
        let Some(id) = current else {
            if let Some(previous) = self.possession_target.take() {
                self.possession_view = None;
                self.possession_action = PossessionAction::default();
                self.cancel_tool_selection();
                let mut target = self.camera.clone();
                target.initialize();
                target.set_look_at(self.possession_last_position);
                if let Some(creature) = self.world.as_ref().and_then(|world| world.creature(previous)) {
                    let mut source = self.camera.clone();
                    source.eye = creature.position();
                    let (left, up, dir) = possession_axes(creature.pose.rotation, 0.0);
                    source.left = left;
                    source.up = up;
                    source.dir = dir;
                    self.possession_flight = Some(PossessionFlight::new(&source, &target));
                } else {
                    self.possession_flight = None;
                    self.set_ceiling_visible(false);
                }
                self.camera = target;
            }
            if let Some(flight) = &mut self.possession_flight {
                if !flight.advance(dt, &mut self.camera) {
                    return true;
                }
                self.possession_flight = None;
                self.set_ceiling_visible(false);
            }
            return false;
        };
        if self.possession_target != Some(id) {
            self.possession_target = Some(id);
            self.possession_action = PossessionAction::default();
            let creature = self.world.as_ref().and_then(|world| world.creature(id));
            let yaw = creature.map_or(0.0, |creature| creature.pose.rotation);
            self.possession_flight = creature.map(|creature| {
                let mut subject = self.camera.clone();
                subject.eye = creature.position();
                let (left, up, dir) = possession_axes(yaw, 0.0);
                subject.left = left;
                subject.up = up;
                subject.dir = dir;
                self.possession_last_position = [subject.eye[0], subject.eye[2]];
                PossessionFlight::new(&self.camera, &subject)
            });
            let walk_cycle = creature
                .and_then(|creature| {
                    self.kwd
                        .creatures
                        .as_ref()
                        .and_then(|defs| defs.get(&creature.creature_id))
                })
                .map_or_else(
                    || PossessionWalkCycle::new(1.0, 1.0, 1.0, false, false),
                    |def| {
                        PossessionWalkCycle::new(
                            f32::from(def.first_person_walk_cycle_scale),
                            def.first_person_waddle_scale,
                            def.first_person_oscillate_scale,
                            def.has_flag(creature_flag::CAN_FLY),
                            def.has_flag(creature_flag::CAMERA_ROLLS_WHEN_TURNING),
                        )
                    },
                );
            self.possession_view = Some(PossessionView {
                yaw,
                pitch: 0.0,
                walk_cycle,
            });
            self.trigger_camera = None;
            self.widescreen = false;
            if self.possession_flight.is_none() {
                self.set_ceiling_visible(true);
            }
        }
        if let Some(flight) = &mut self.possession_flight {
            if !flight.advance(dt, &mut self.camera) {
                return true;
            }
            self.possession_flight = None;
            self.set_ceiling_visible(true);
        }
        let Some(view) = self.possession_view else {
            return true;
        };
        // Данные существа и каталога (скорости режимов — `Creature
        // .Attributes`: walk/run/shuffle, как в Java `setPossessedMovement`).
        let (position, eye_height, walk, run_speed, creep_speed) = {
            let Some(world) = self.world.as_ref() else {
                return true;
            };
            let Some(creature) = world.creature(id) else {
                return true;
            };
            let def = self
                .kwd
                .creatures
                .as_ref()
                .and_then(|defs| defs.get(&creature.creature_id));
            let base = creature.base_speed();
            (
                creature.position(),
                def.map_or(creature.height, |d| {
                    if d.attributes.eye_height > 0.0 {
                        d.attributes.eye_height
                    } else {
                        creature.height
                    }
                }),
                def.map_or(base, |d| d.attributes.speed),
                def.map_or(base, |d| d.attributes.run_speed),
                def.map_or(base * 0.5, |d| d.attributes.shuffle_speed),
            )
        };
        let [forward, backward, left, right, run, creep] = self.possession_keys;
        let key = |code: KeyCode| self.pressed.contains(&PhysicalKey::Code(code));
        let direction = possession_direction(view.yaw, key(forward), key(backward), key(left), key(right));
        let mode_speed = if key(run) {
            run_speed
        } else if key(creep) {
            creep_speed
        } else {
            walk
        };
        let speed = possession_speed(mode_speed, direction, view.yaw);
        if let Some(world) = &mut self.world {
            world.set_possessed_movement(id, direction, view.yaw, speed);
        }
        // `PossessionCameraState.update`: часы походки идут при движении
        // (или у летающих всегда), покачивание головы и крен камеры.
        if let Some(view) = self.possession_view.as_mut() {
            let moving = direction != [0.0, 0.0];
            view.walk_cycle.update(dt, moving);
        }
        let Some(view) = self.possession_view else {
            return true;
        };
        // Камера в голове существа (`PossessionCameraState
        // .updateCameraLocation`): глаз на высоте глаз + покачивание, FOV 45°.
        let moving_backward = key(backward) && !key(forward);
        let bob = view.walk_cycle.bob_height(moving_backward);
        self.possession_last_position = [position[0], position[2]];
        self.camera.eye = [position[0], position[1] + eye_height + bob, position[2]];
        apply_possession_orientation(
            &mut self.camera,
            view.yaw,
            view.pitch,
            view.walk_cycle.roll_degrees().to_radians(),
        );
        true
    }

    fn possession_accepts_mouse(&self) -> bool {
        self.possession_view.is_some() && self.possession_flight.is_none()
            && !self.hud_state.options_visible && self.end_game.is_none() && !self.console.is_open()
            && !self.fullscreen_map.is_open()
            && !cinematic_blocks_hand(self.widescreen, self.trigger_camera.as_ref())
    }

    fn sync_possession_mouse(&mut self, focused: bool) {
        let wants_capture = focused && self.possession_accepts_mouse();
        if wants_capture == self.possession_mouse_captured {
            return;
        }
        let Some(window) = &self.window else { return };
        self.possession_mouse_captured = wants_capture;
        if wants_capture {
            // Win32 implements Confined; platforms that support Locked may
            // fall back to it. Raw motion still works with neither grab mode.
            if let Err(error) = window.set_cursor_grab(CursorGrabMode::Confined)
                .or_else(|_| window.set_cursor_grab(CursorGrabMode::Locked))
            {
                log::debug!("Could not confine possession cursor: {error}");
            }
        } else if let Err(error) = window.set_cursor_grab(CursorGrabMode::None) {
            log::debug!("Could not release possession cursor: {error}");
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

    fn init_renderer(&mut self, window: &Window) -> Result<(), String> {
        use raw_window_handle::{HasWindowHandle, RawWindowHandle};
        let size = window.inner_size();
        let handle = window.window_handle()
            .map_err(|error| format!("Не удалось получить дескриптор игрового окна: {error}"))?;
        let RawWindowHandle::Win32(window_handle) = handle.as_raw() else {
            return Err("Игровое окно не поддерживает Win32.".to_string());
        };
        let hwnd = windows::Win32::Foundation::HWND(
            window_handle.hwnd.get() as *mut core::ffi::c_void,
        );
        let mut renderer = d3d9::Renderer::with_display(
            hwnd, size.width.max(1), size.height.max(1), self.menu_settings.display,
        ).map_err(|error| format!(
            "Не удалось запустить Direct3D 9 в игре: {error}\nПроверьте драйвер видеокарты или попробуйте оконный режим."
        ))?;
        renderer.set_hud_enabled(self.hud_assets.is_none() && !self.widescreen);
        log::warn!("D3D9 адаптер: {}", d3d9::adapter_info());
        self.renderer = Some(renderer);
        Ok(())
    }

    fn fail_startup(&mut self, event_loop: &ActiveEventLoop, error: String) {
        if let Some(window) = &self.window {
            window.set_visible(false);
        }
        self.startup_error = Some(error);
        event_loop.exit();
    }
}

/// Прямоугольники строки слайдера меню паузы (`pause_menu_slider_layout`).
struct PauseSliderLayout {
    index: usize,
    label: [f32; 4],
    track: [f32; 4],
    checkbox: Option<[f32; 4]>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum PauseControl {
    AudioOutput,
    Graphics(&'static str),
    Checkbox(usize),
    Slider(usize, f32),
    Item(PauseMenuAction),
}

fn pause_output_rect(width: f32) -> [f32; 4] {
    [20.0, 260.0, width / 2.0 - 30.0, 30.0]
}

fn pause_graphics_rect(width: f32, index: usize) -> [f32; 4] {
    [20.0, 110.0 + index as f32 * 36.0, width / 2.0 - 30.0, 30.0]
}

fn pause_control_at(
    page: PauseMenuPage,
    width: f32,
    point: [f32; 2],
    sliders: impl IntoIterator<Item = PauseSliderLayout>,
    items: impl IntoIterator<Item = (PauseMenuItem, [f32; 4])>,
) -> Option<PauseControl> {
    let pointer = HudPointer { position: Some(point), pressed: false };
    if page == PauseMenuPage::Sound && pointer.over(pause_output_rect(width)) {
        return Some(PauseControl::AudioOutput);
    }
    if page == PauseMenuPage::Graphics {
        for (index, id) in crate::menu::DisplaySettings::CONTROLS.iter().enumerate() {
            if pointer.over(pause_graphics_rect(width, index)) {
                return Some(PauseControl::Graphics(id));
            }
        }
    }
    for layout in sliders {
        if layout.checkbox.is_some_and(|rect| pointer.over(rect)) {
            return Some(PauseControl::Checkbox(layout.index));
        }
        let [x, y, w, h] = layout.track;
        if pointer.over([x, y - 6.0, w, h + 12.0]) {
            return Some(PauseControl::Slider(layout.index, ((point[0] - x) / w).clamp(0.0, 1.0)));
        }
    }
    items.into_iter().find_map(|(item, rect)| {
        pointer.over(rect).then_some(PauseControl::Item(item.action))
    })
}

fn pause_cursor_kind(over_control: bool) -> CursorKind {
    if over_control { CursorKind::Pointer } else { CursorKind::Idle }
}

#[cfg(windows)]
impl ApplicationHandler for App {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.window.is_some() {
            return;
        }
        // Звук не критичен: ошибка архива/устройства не мешает рендеру.
        if self.audio.is_none() {
            self.audio = match AudioEngine::new(&self.dk2_root) {
                Ok(audio) => {
                    audio.set_output_mode(self.menu_settings.output);
                    audio.set_paused(false);
                    Some(audio)
                }
                Err(error) => {
                    log::warn!("звук недоступен: {error}");
                    None
                }
            };
        }
        let attrs = self.menu_settings.display.window("OpenKeeper-rs", (960.0, 600.0));
        match event_loop.create_window(attrs) {
            Ok(window) => {
                if self.menu_settings.display.fullscreen {
                    self.menu_settings.display.apply_window(&window, (960.0, 600.0));
                }
                // Стартовая позиция руки — центр окна (до первого движения мыши).
                let size = window.inner_size();
                self.cursor = Some(winit::dpi::PhysicalPosition::new(
                    size.width as f64 / 2.0,
                    size.height as f64 / 2.0,
                ));
                self.window = Some(window);
                // Этапы честного прогресса загрузки для меню (см. выше).
                let progress_path = load_progress_path();
                write_load_progress(progress_path.as_deref(), 10);
                // Текстурный кеш (runtime-версия AssetsConverter.TEXTURES)
                match TextureCache::open(&self.dk2_root) {
                    Ok(t) => {
                        log::warn!("TextureCache: {} текстур", t.len());
                        self.textures = Some(t);
                    }
                    Err(e) => log::warn!("TextureCache недоступен: {e}"),
                }
                write_load_progress(progress_path.as_deref(), 25);
                // Оригинальный HUD из GameHUD.xml (или старый hud_vertices).
                self.init_hud_assets();
                // Порт `TextTable.getLevelDictFile` + STR-бандл уровня: тексты
                // сообщений и субтитров `${level.N}`.
                self.mentor_texts = LevelTexts::load(&self.dk2_root, Some("Speech"));
                self.level_texts = LevelTexts::load(
                    &self.dk2_root,
                    self.kwd
                        .level
                        .as_ref()
                        .and_then(|level| level.text_table())
                        .and_then(|table| table.level_dict_file()),
                );
                // `Utils.getMainTextResourceBundle`: основной бандл
                // `Interface/Texts/Text.str` (подсказки, имена комнат).
                self.main_texts = MainTexts::load(&self.dk2_root);
                if self.shot.is_some() && std::env::var_os("OPENKEEPER_SHOT_OBJECTIVE").is_some() {
                    self.open_pause_menu();
                    self.pause_menu = PauseMenu::objective();
                }
                if let Some(info) = self.kwd.level.as_ref() {
                    let briefing = LevelTexts::load_briefing(&self.dk2_root, info);
                    self.objectives = (2..=5).filter_map(|i| briefing.text(i))
                        .filter(|s| !s.trim().is_empty()).collect();
                    if self.objectives.is_empty() {
                        self.objectives.push(if info.description.trim().is_empty() {
                            info.name.clone()
                        } else { info.description.clone() });
                    }
                }
                match MeshCache::open(&self.dk2_root.join("Data").join("Meshes.WAD")) {
                    Ok(m) => self.meshes = Some(std::cell::RefCell::new(m)),
                    Err(e) => log::warn!("MeshCache недоступен: {e}"),
                }
                write_load_progress(progress_path.as_deref(), 40);
                // Мир из kwd (порт new MapData + loadRooms)
                let player_ids: Vec<u8> = self
                    .kwd
                    .players
                    .as_ref()
                    .map(|p| p.keys().copied().collect())
                    .unwrap_or_default();
                let keeper_ai = self.menu_settings.computer_player;
                self.world = match std::env::var("OPENKEEPER_OPPONENTS") {
                    Ok(roster) => ok_game::World::skirmish_with_keeper_ai(&self.kwd, &roster, keeper_ai),
                    Err(_) => ok_game::World::new_with_keeper_ai(&self.kwd, &player_ids, keeper_ai),
                };
                if self.world.is_none() {
                    self.fail_startup(event_loop, "Не удалось создать мир уровня. Проверьте файлы карты и каталоги DK2.".to_string());
                    return;
                }
                // Порт `GameClientState`: туман войны включён для локального
                // игрока с начальным раскрытием уровня.
                if let Some(world) = &mut self.world {
                    world.enable_fog_of_war(&self.kwd, LOCAL_PLAYER);
                    // Снимок тайлов: загрузка не повторяет захваты комнат
                    // (`MapTileEffectTracker`).
                    self.tile_effects = Some(MapTileEffectTracker::new(world));
                }

                if let Some(world) = &self.world {
                    self.simulation = Some(LevelSimulation::local_session(
                        world,
                        RandomState::new().hash_one(()) as i64,
                        LOCAL_PLAYER,
                    ));
                    self.creature_views.observe(world, &self.kwd);
                    // Порт PlayerCameraState.initialize:
                    // new PlayerCamera(cam, GAME) -> setLimit -> loadCameraStartLocation.
                    // Java `PlayerCamera` бросает RuntimeException("Very bad")
                    // если в уровне нет камеры GAME — не подменяем пресетом.
                    let Some(preset) = game_camera_preset(&self.kwd) else {
                        self.fail_startup(event_loop, "В файлах уровня не найдена игровая камера (GAME). Проверьте каталоги DK2.".to_string());
                        return;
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
                write_load_progress(progress_path.as_deref(), 65);
                self.rebuild_scene();
                let window = self.window.take().expect("window created above");
                let renderer = self.init_renderer(&window);
                self.window = Some(window);
                if let Err(error) = renderer {
                    self.fail_startup(event_loop, error);
                    return;
                }
                self.camera.constrain_map_view(self.renderer.as_ref().map(d3d9::Renderer::aspect));
                write_load_progress(progress_path.as_deref(), 90);
                // Только представленный кадр мира доказывает, что игра готова.
                // Не оставляем меню скрытым, если не создался VB или отказал Present.
                if let Err(error) = self.draw_world_frame(None, None, None, None) {
                    self.fail_startup(event_loop, format!(
                        "Не удалось вывести первый кадр уровня Direct3D 9: {error}\nПроверьте драйвер или попробуйте оконный режим."
                    ));
                    return;
                }
                // Руку рисуем сами; системный курсор Windows скрыт.
                if let Some(window) = &self.window {
                    window.set_cursor_visible(false);
                }
                // Winit не всегда перебивает ShowCursor-счётчик окна: гасим
                // его до отрицательного значения (как иначе курсор остаётся).
                #[cfg(windows)]
                unsafe {
                    use windows::Win32::UI::WindowsAndMessaging::ShowCursor;
                    // windows-rs 0.61: ShowCursor(bool); счётчик уходит < 0.
                    while ShowCursor(false) >= 0 {}
                }
                self.start = Instant::now();
                self.last_frame = self.start;
                write_load_progress(progress_path.as_deref(), 100);
                self.start_level_audio();
            }
            Err(e) => {
                self.fail_startup(event_loop, format!("Не удалось открыть игровое окно: {e}"));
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
                // EndGameState: Space returns to debriefing; Esc/left Ctrl
                // dismiss the overlay and return control without undoing the result.
                if self.end_game.is_some() {
                    if event.state == ElementState::Pressed && !event.repeat {
                        match end_game_key(event.physical_key) {
                            Some(EndGameAction::Debriefing) => event_loop.exit(),
                            Some(EndGameAction::Resume) => {
                                self.end_game = None;
                                self.pressed.clear();
                            }
                            None => {}
                        }
                    }
                    return;
                }
                // Консоль (F11): открытая перехватывает ввод, как Nifty-
                // консоль в Java (`ConsoleState` выключает взаимодействие).
                if event.state == ElementState::Pressed {
                    // Консоль доступна только в отладочном режиме
                    // (`Main.isDebug`, аргумент `--debug` -> `OK_DEBUG`).
                    if event.physical_key == PhysicalKey::Code(KeyCode::F11)
                        && !event.repeat
                        && self.debug
                    {
                        let open = self.console.toggle();
                        self.hud_state.console_visible = open;
                        return;
                    }
                    if self.console.is_open() {
                        match event.physical_key {
                            PhysicalKey::Code(KeyCode::Enter) => {
                                if let Some(world) = &mut self.world {
                                    let outcome = self.console.submit(world, &self.kwd);
                                    self.apply_console_outcome(outcome);
                                }
                            }
                            PhysicalKey::Code(KeyCode::Backspace) => self.console.backspace(),
                            PhysicalKey::Code(KeyCode::Tab) if !event.repeat => self.console.complete(&self.kwd),
                            PhysicalKey::Code(KeyCode::Tab) => {},
                            PhysicalKey::Code(KeyCode::Escape) => {
                                self.console.toggle();
                                self.hud_state.console_visible = false;
                            }
                            _ => {
                                if let Some(text) = &event.text {
                                    for c in text.chars() {
                                        self.console.push_char(c);
                                    }
                                }
                            }
                        }
                        return;
                    }
                    // The map owns keyboard input while visible. Match Java's
                    // physical Escape fallback even when Pause is remapped.
                    if !event.repeat {
                        let map_key = event.physical_key == PhysicalKey::Code(self.view_keys.map);
                        let escape = event.physical_key == PhysicalKey::Code(KeyCode::Escape);
                        let was_open = self.fullscreen_map.is_open();
                        let can_open = self.input_scope().regular_hud() && !self.cheat_mode;
                        let outcome = self.fullscreen_map.map_key(map_key, escape, can_open);
                        apply_fullscreen_map_input(&mut self.camera, outcome);
                        if was_open || self.fullscreen_map.is_open() {
                            self.middle_drag = false;
                            self.minimap_drag = false;
                            return;
                        }
                    } else if self.fullscreen_map.is_open() {
                        return;
                    }
                    // Space skips authored sweeps, not ordinary pans or
                    // the possession attack handled below.
                    if event.physical_key == PhysicalKey::Code(KeyCode::Space)
                        && !event.repeat
                        && !self.hud_state.options_visible
                        && skip_trigger_cinematic(
                            &mut self.trigger_camera, &mut self.camera, &mut self.widescreen,
                        )
                    {
                        if let Some(simulation) = &mut self.simulation {
                            simulation.transition_end();
                        }
                        self.pressed.remove(&event.physical_key);
                        if let Some(window) = &self.window {
                            window.request_redraw();
                        }
                        return;
                    }
                    // Читы фразами (`CheatState`): режим включается
                    // Ctrl+Alt+C, дальше символы копятся до точной фразы.
                    let ctrl = self.pressed.contains(&PhysicalKey::Code(KeyCode::ControlLeft))
                        || self.pressed.contains(&PhysicalKey::Code(KeyCode::ControlRight));
                    let alt = self.pressed.contains(&PhysicalKey::Code(KeyCode::AltLeft))
                        || self.pressed.contains(&PhysicalKey::Code(KeyCode::AltRight));
                    if event.physical_key == PhysicalKey::Code(KeyCode::KeyC) && ctrl && alt {
                        self.cheat_mode = true;
                    } else if self.cheat_mode {
                        if let Some(text) = &event.text {
                            for c in text.chars() {
                                if let Some(cheat) = self.cheat_typing.press(c) {
                                    self.queue_world_input(PlayerWorldAction::Cheat(cheat));
                                    self.cheat_mode = false;
                                } else if self.cheat_typing.entered().is_empty() {
                                    // Неверная строка: режим закрывается.
                                    self.cheat_mode = false;
                                }
                            }
                        }
                    }
                    self.pressed.insert(event.physical_key);
                    // Вселение: Space — та же атака, что ЛКМ
                    // (`PossessionInteractionState.useAttack`, USE_ATTACK);
                    // повтор зажатой клавиши не считается новым нажатием.
                    if event.physical_key == PhysicalKey::Code(KeyCode::Space)
                        && !event.repeat && !self.hud_state.options_visible
                    {
                        self.possession_attack_input(true);
                    }
                    if !event.repeat {
                        let input = self.input_scope();
                        if let PhysicalKey::Code(key) = event.physical_key {
                            if key == self.view_keys.pause && input.toggle_pause() {
                                if self.hud_state.options_visible {
                                    self.resume_from_pause_menu();
                                } else {
                                    self.open_pause_menu();
                                }
                            } else if input.regular_hud() && key == self.view_keys.next_battle {
                                self.zoom_to_next_battle();
                            } else if input.camera() {
                                match key {
                                    KeyCode::KeyG => {
                                        self.hud_hidden = !self.hud_hidden;
                                        self.minimap_drag = false;
                                        self.hud_state.pointer.position = None;
                                    }
                                    KeyCode::KeyI if !self.hud_hidden => {
                                        self.hud_state.statistics_visible = !self.hud_state.statistics_visible;
                                    }
                                    _ => {
                                        if let Some(mode) = self.view_keys.mode(key) {
                                            self.switch_camera_mode(mode);
                                        }
                                    }
                                }
                            }
                        }
                    }
                } else {
                    self.pressed.remove(&event.physical_key);
                    if event.physical_key == PhysicalKey::Code(KeyCode::Space) {
                        self.possession_attack_input(false);
                    } else if !self.hud_state.options_visible && !self.console.is_open()
                        && self.world.as_ref().and_then(possessed_creature).is_some()
                    {
                        if let Some(action) = PossessionAction::from_key(event.physical_key) {
                            self.possession_action = action;
                        }
                    }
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
                if self.input_scope().camera() {
                    self.camera.zoom(value * ZOOM_SPEED);
                }
            }
            WindowEvent::CursorMoved { position, .. } => {
                // Порт CAMERA_MOUSE_ROTATE: средняя кнопка + движение мыши.
                // Shift запирает только наклон, Ctrl — только вращение.
                if self.middle_drag && self.input_scope().camera() {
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
                            // Порт `CAMERA_MOUSE_PITCH_*` (`PlayerCameraState:556-564`):
                            // движение мыши вниз — `PITCH_DOWN`, т.е.
                            // `pitchAround(+angle)` (смотрит ниже), вверх —
                            // `PITCH_UP`, `pitchAround(-angle)`; `MOUSE_INVERT`
                            // меняет знак `angle` до маппинга. В winit `dy`
                            // положителен вниз, поэтому знак — как в Java.
                            let pitch_angle = if self.camera_settings.mouse_invert {
                                -angle
                            } else {
                                angle
                            };
                            self.camera.pitch_around(dy * pitch_angle);
                        }
                    }
                }
                self.cursor = Some(position);
                // Drag-scroll миникарты (`onMouseMotionEvent` при
                // `leftButtonDown`): каждый шаг курсора — новый прыжок.
                if self.minimap_drag {
                    self.minimap_jump_at_cursor();
                }
                // Драг слайдера меню паузы (в Java слайдер тянется мышью).
                if self.pause_slider_drag.is_some() && self.hud_state.options_visible {
                    self.pause_menu_drag_slider(position.x as f32);
                }
            }
            // Do not deliver invisible hand clicks to the dungeon or the hidden HUD.
            // End-of-game controls keep their own priority. Space is handled in KeyInput.
            WindowEvent::MouseInput { .. } if self.end_game.is_none()
                && self.possession_flight.is_some() && self.possession_view.is_none()
                && !self.hud_state.options_visible => {}
            WindowEvent::MouseInput { .. } if self.end_game.is_none()
                && cinematic_blocks_hand(self.widescreen, self.trigger_camera.as_ref()) => {}
            WindowEvent::MouseInput {
                button: MouseButton::Middle,
                state,
                ..
            } => self.middle_drag = state == ElementState::Pressed && self.input_scope().camera(),
            WindowEvent::CursorLeft { .. } => self.cursor = None,
            WindowEvent::Focused(focused) => {
                self.sync_possession_mouse(focused);
                if !focused {
                    self.hud_state.pointer.pressed = false;
                    self.cursor = None;
                    self.tag_drag.cancel();
                    self.minimap_drag = false;
                    self.middle_drag = false;
                    self.pressed.clear();
                    // Потеря фокуса с зажатой атакой вселения: отпустить её,
                    // иначе существо продолжит махать без кнопки.
                    if let Some(id) = self
                        .world
                        .as_ref()
                        .and_then(possessed_creature)
                    {
                        if let Some(world) = &mut self.world {
                            world.set_possessed_attack(id, false);
                        }
                    }
                }
                // Пауза окна: `SoundState.setEnabled` -> `setPaused`.
                if let Some(audio) = &self.audio {
                    audio.set_paused(!focused);
                }
            }
            WindowEvent::MouseInput { .. } if self.end_game.is_some() => {}
            WindowEvent::MouseInput { button: MouseButton::Left, state, .. } => {
                self.hud_state.pointer.pressed = state == ElementState::Pressed;
                if self.fullscreen_map.is_open() {
                    if state == ElementState::Released {
                        self.fullscreen_map_click(true);
                    }
                    return;
                }
                self.hand_mouse_button(state);
            }
            WindowEvent::MouseInput {
                button: MouseButton::Right,
                state: ElementState::Released,
                ..
            } => {
                if self.hud_state.options_visible {
                    return;
                }
                // Открытая полная карта забирает ПКМ (`FullscreenMapState.
                // onMouseButtonEvent`: правый клик закрывает её).
                if self.fullscreen_map.is_open() {
                    self.fullscreen_map_click(false);
                    return;
                }
                // Nifty поглощает ПКМ над HUD (иконки Мастерской, сердца и
                // зума, панель миникарты); иначе — мировое действие руки.
                if self.hud_hidden || self.world.as_ref().and_then(possessed_creature).is_some()
                    || (!self.hud_right_click()
                        && !self.hud_secondary_click()
                        && !self.open_fullscreen_map_from_minimap())
                {
                    self.right_mouse_button();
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

    fn device_event(&mut self, _event_loop: &ActiveEventLoop, _device: DeviceId, event: DeviceEvent) {
        if self.possession_accepts_mouse() && self.window.as_ref().is_some_and(Window::has_focus) {
            if let DeviceEvent::MouseMotion { delta: (dx, dy) } = event {
                if let Some(view) = &mut self.possession_view {
                    view.apply_mouse_delta(dx, dy, &self.camera_settings);
                }
            }
        }
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        // Меню паузы попросило выйти (`quitToMainMenu`/`quitToOS`).
        if self.quit_requested {
            event_loop.exit();
            return;
        }
        if let Some(w) = &self.window {
            w.request_redraw();
        }
    }

    fn exiting(&mut self, _event_loop: &ActiveEventLoop) {
        // При закрытии пользователем последняя попытка не ждёт таймера.
        self.stop_level_audio();
        if let Err(error) = self.result_publication.flush() {
            log::warn!("Итог уровня передаётся кодом завершения: {error}");
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum EndGameAction {
    Debriefing,
    Resume,
}

fn end_game_key(key: PhysicalKey) -> Option<EndGameAction> {
    match key {
        PhysicalKey::Code(KeyCode::Space) => Some(EndGameAction::Debriefing),
        PhysicalKey::Code(KeyCode::Escape | KeyCode::ControlLeft) => Some(EndGameAction::Resume),
        _ => None,
    }
}

/// Экран итога игры (`EndGameState`): текст уровня и подсказка клавиш.
fn end_game_commands(result: GameResult, text: &str, width: f32, height: f32) -> Vec<ok_ui::DrawCommand> {
    let (title, color) = match result {
        GameResult::Won => ("Победа", 0xffff_d377),
        GameResult::Lost => ("Поражение", 0xffff_8568),
        GameResult::None => return Vec::new(),
    };
    let mut commands = vec![ok_ui::DrawCommand {
        rect: [0.0, 0.0, width, height],
        kind: ok_ui::DrawKind::Solid {
            color: 0xC000_0000,
        },
    }];
    commands.push(ok_ui::DrawCommand {
        rect: [0.0, height * 0.35, width, 100.0],
        kind: ok_ui::DrawKind::Text {
            text: format!("{title}\n[Space] Итоги   [Esc] Остаться"),
            font: "Ingame28".into(), size: 28, color,
            halign: ok_ui::HAlign::Center,
            valign: ok_ui::VAlign::Center,
        },
    });
    if !text.is_empty() && !text.contains("${level.") {
        commands.push(ok_ui::DrawCommand {
            rect: [width * 0.05, height * 0.88, width * 0.9, height * 0.12 - 8.0],
            kind: ok_ui::DrawKind::Text {
                text: text.to_string(),
                font: "speechText/Ingame18".to_string(),
                size: 18,
                color: 0xFFBB_BCBB,
                halign: ok_ui::HAlign::Center,
                valign: ok_ui::VAlign::Center,
            },
        });
    }
    commands
}

/// Первый достигнутый итог неизменен; успешная запись не повторяется.
#[derive(Default)]
struct ResultPublication {
    path: Option<std::path::PathBuf>,
    outcome: Option<&'static str>,
    published: bool,
    elapsed_seconds: i32,
}

impl ResultPublication {
    fn observe(&mut self, result: GameResult, game_time: f64) {
        let text = match result {
            GameResult::Won => "won",
            GameResult::Lost => "lost",
            GameResult::None => return,
        };
        if self.outcome.is_none() {
            self.outcome = Some(text);
            self.elapsed_seconds = game_time.round().max(0.0) as i32;
        }
    }

    fn unpublished_exit_code(&self) -> Option<u8> {
        if self.published || self.path.is_none() {
            return None;
        }
        match self.outcome {
            Some("won") => Some(crate::launch::RESULT_WON_EXIT),
            Some("lost") => Some(crate::launch::RESULT_LOST_EXIT),
            _ => None,
        }
    }

    fn flush(&mut self) -> std::io::Result<()> {
        if self.published {
            return Ok(());
        }
        if let (Some(path), Some(outcome)) = (&self.path, self.outcome) {
            crate::launch::publish(path, &format!("{outcome}\nseconds={}\n", self.elapsed_seconds))?;
            self.published = true;
        }
        Ok(())
    }
}

/// Сообщить меню процент загрузки уровня через `OPENKEEPER_PROGRESS_FILE`
/// (второй временный файл по образцу `OPENKEEPER_RESULT_FILE`): пока
/// дочерний процесс грузит уровень, меню двигает по нему полосу экрана
/// загрузки вместо фиктивного таймера. Ошибки не критичны — полоса
/// просто стоит на месте; без переменной окружения (запуск вне меню)
/// функция ничего не пишет.
fn write_load_progress(path: Option<&std::path::Path>, percent: u8) {
    let Some(path) = path else {
        return;
    };
    if let Err(error) = std::fs::write(path, percent.to_string()) {
        log::warn!("прогресс загрузки: {error}");
    }
}

/// Путь файла этапов загрузки из окружения (`OPENKEEPER_PROGRESS_FILE`).
fn load_progress_path() -> Option<std::path::PathBuf> {
    std::env::var_os("OPENKEEPER_PROGRESS_FILE").map(std::path::PathBuf::from)
}

#[cfg(windows)]
impl App {
    /// Порт `MapViewController.setCeilingVisible` (541-547) /
    /// `PlayerMapViewState.setCeilingVisible`: показать или скрыть потолок.
    ///
    /// В Java тоггл лишь меняет `CullHint` уже построенной поверхности;
    /// в порте скрытый потолок не строится вовсе, поэтому кеш статики
    /// сбрасывается и потолок пересобирается при показе.
    ///
    /// Изначально выключен (`PlayerMapViewState.java:191`), включается при
    /// вселении существа (`PlayerState.java:215`) и снова гасится на выходе
    /// (`PlayerState.java:232`).
    pub fn set_ceiling_visible(&mut self, visible: bool) {
        if self.ceiling_visible == visible {
            return;
        }
        self.ceiling_visible = visible;
        self.static_scene.invalidate();
    }

    /// Порт `InteractionState.setType` в объёме курсорного света: тип
    /// взаимодействия решает, виден ли свет (в режиме ROOM он скрыт,
    /// `PlayerInteractionState.java:602`). Переключение режимов
    /// (`InteractionModes`) в `App` ещё не перенесено — этот сеттер и есть
    /// шов, через который его подключит тот, кто перенесёт режимы.
    #[allow(dead_code)]
    pub fn set_interaction_kind(&mut self, kind: InteractionKind) {
        self.interaction_kind = kind;
    }

    /// Курсорный свет — порт `PlayerInteractionState.updateCursorLight`
    /// (594-627) + `LightRules.updateCursorLight` (415-427).
    ///
    /// Порядок как в Java:
    /// 1. `visible = isOnMap && !isOnGui && type != ROOM` (602);
    /// 2. `onBorder` по указанному тайлу, только если видно (604-610);
    /// 3. `overSolid` (твёрдый или неисследованный тайл) выбирает высоту:
    ///    стена `CURSOR_LIGHT_HEIGHT` (2.5), открытая земля
    ///    `CURSOR_LIGHT_HEIGHT_OPEN` (пол + 0.1) (614-619);
    /// 4. луч указателя пересекается с плоскостью этой высоты
    ///    (`getPointedPositionAtHeight`);
    /// 5. `explored = visible && !onBorder` (626): на границе карты свет
    ///    остаётся включённым, но чёрным; белый (`MAX_COLOUR` 511) — на
    ///    не-граничном тайле. На неисследованном он белый: рука освещает
    ///    туман, на который указывает (отклонение от оригинала), хотя сам
    ///    тайл и получает «каменную» высоту.
    ///
    /// `None` = света в кадре нет (`enabled = false`): не на карте, на GUI,
    /// в режиме ROOM или луч не пересекает плоскость света.
    fn update_cursor_light(&self) -> Option<LightSource> {
        if self.end_game.is_some() || self.hud_state.options_visible || self.fullscreen_map.is_open() {
            return None;
        }
        let world = self.world.as_ref()?;
        let (origin, direction) = self.pointer_ray()?;
        // `isOnGui`: курсор над кнопкой HUD (`isCursorOnGUI`).
        let on_gui = self.cursor_on_gui();
        // `isOnMap` (`PlayerInteractionState.java:630-634`): не на GUI, и
        // пик по карте попал в её тайл. Отсечение туманом (`isBlock`) уже
        // внутри пика; луч за карту даёт тайл вне её границ.
        let pick = if on_gui {
            None
        } else {
            tile_picker::pick(origin, direction, |point| world.is_block(point))
        }?;
        let (x, y) = map_point(world, pick.tile)?;
        // `visible = isOnMap && !isOnGui && type != ROOM`
        // (`PlayerInteractionState.java:602`; `isOnMap` уже включает
        // `!isOnGui`). Скрытый свет в кадр не попадает:
        // `LightRules.updateCursorLight` ставит `enabled=false`
        // (`LightSource.isEnabled`), а `SceneLights.update` такие источники
        // пропускает (`SceneLights.java:152`).
        let visible = self.interaction_kind != InteractionKind::Room;
        if !visible {
            return None;
        }
        // `onBorder` (`PlayerInteractionState.java:604-610`): край карты.
        // Свет там остаётся включённым, но чёрным.
        let on_border =
            x < 1 || y < 1 || x >= world.width - 1 || y >= world.height - 1;
        // `overSolid = !visible || isSolid(p) || !isExplored(p)`
        // (617-618): неисследованный (включая воспринятый claim scan)
        // тайл рисуется камнем, поэтому получает высоту стены.
        let over_solid = world.is_solid(&self.kwd, x, y) || !world.is_explored(x, y);
        let height = if over_solid {
            CURSOR_LIGHT_HEIGHT
        } else {
            CURSOR_LIGHT_HEIGHT_OPEN
        };
        // `getPointedPositionAtHeight` (`SelectionHandler.java:120-128`):
        // луч от камеры до плоскости высоты света. При почти горизонтальном
        // луче Java возвращает прошлую точку; в порте без состояния такой
        // луч просто не даёт света.
        let position = point_ray_at_height(origin, direction, height)?;
        // `explored = visible && !onBorder` (626): белый (`MAX_COLOUR`) на
        // не-граничном тайле, иначе чёрный (свет включён, но не светит).
        // Исследованность здесь не проверяется: рука освещает туман, на
        // который указывает (отклонение от оригинала).
        let explored = !on_border;
        let value = if explored { CURSOR_LIGHT_MAX_COLOUR } else { 0.0 };
        Some(LightSource {
            position,
            color: [value / 255.0, value / 255.0, value / 255.0],
            intensity: CURSOR_LIGHT_INTENSITY,
            radius: CURSOR_LIGHT_RADIUS_TILES,
            // `LightSource.needsSmoothFalloff`: только курсор.
            flags: LIGHT_FLAG_SMOOTH_FALLOFF,
        })
    }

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

    /// Луч из камеры через указатель: `(origin, direction)` в мировых
    /// координатах тайлов.
    fn pointer_ray(&self) -> Option<([f32; 3], [f32; 3])> {
        let cursor = self.pointer_position()?;
        let size = self.window.as_ref()?.inner_size();
        if size.width == 0 || size.height == 0 {
            return None;
        }
        let ndc = [
            (2.0 * cursor.x / f64::from(size.width) - 1.0) as f32,
            (1.0 - 2.0 * cursor.y / f64::from(size.height)) as f32,
        ];
        let ray = self.renderer.as_ref()?.cursor_ray(&self.camera, ndc);
        Some((self.camera.eye, ray))
    }

    /// Попадание луча в карту с точной точкой `Pick.position`
    /// (`SelectionHandler.getActualPointedPosition`).
    fn pointed_pick(&self) -> Option<tile_picker::Pick> {
        let (origin, direction) = self.pointer_ray()?;
        let world = self.world.as_ref()?;
        // U23: `SelectionHandler.isBlock` — за картой, под туманом или на
        // SOLID-тайле луч останавливается.
        tile_picker::pick(origin, direction, |point| world.is_block(point))
    }

    fn pointed_tile(&self) -> Option<TileIndex> {
        self.pointed_pick().map(|pick| pick.tile)
    }

    /// `PointerInteractionState.updateInteractiveObjectOnCursor`: ближайшая
    /// сущность под лучом. Точная точка `Pick.position` используется для
    /// позиции существа в руке (U8/U13).
    fn hovered_entity(&self) -> Option<HoverTarget> {
        let (origin, direction) = self.pointer_ray()?;
        let world = self.world.as_ref()?;
        let mut best: Option<(f32, HoverTarget)> = None;
        let mut consider = |t: f32, target: HoverTarget| {
            if t >= 0.0 && best.is_none_or(|(best_t, _)| t < best_t) {
                best = Some((t, target));
            }
        };

        // Cached authored bounds cull misses before sampling a pose.
        // The old generic AABBs are fallback only when no mesh cache exists.
        let mut mesh_cache = self.meshes.as_ref().map(|cache| cache.borrow_mut());
        let bound = |p: [f32; 3], r: f32, height: f32| {
            ray_aabb(origin, direction,
                [p[0] - r, p[1] - 0.25, p[2] - r],
                [p[0] + r, p[1] + height, p[2] + r])
        };
        let query = |translation, yaw| MeshPickRay { origin, direction, translation, yaw };
        for (id, creature) in world.visible_creatures() {
            if creature.hand_carried() || creature.is_falling() {
                continue;
            }
            let p = creature.position();
            let hit = if let Some(meshes) = mesh_cache.as_deref_mut() {
                let ray = query(p, creature.pose.rotation);
                self.creature_views.mesh_for_pick(id, creature, &self.kwd, meshes, ray)
                    .as_ref().and_then(|mesh| ray.hit(mesh))
            } else {
                bound(p, 1.8, creature.height.max(0.5) + 1.2)
            };
            if let Some(hit) = hit { consider(hit, HoverTarget::Creature(id)); }
        }

        if let Some(definitions) = &self.kwd.objects {
            for (id, object) in world.visible_objects() {
                if !self.heart_visibility.object_visible(object.object_id) { continue; }
                let p = object.position;
                let hit = if let Some(meshes) = mesh_cache.as_deref_mut() {
                    let Some(resource) = definitions.get(&object.object_id).and_then(|definition| {
                        object.additional_mesh.and_then(|i| definition.additional_resources.get(usize::from(i)))
                            .or(definition.mesh_resource.as_ref())
                    }) else { continue };
                    let rotation = if object.object_id == ok_game::world::OBJECT_TORTURE_WHEEL_ID && p[1] > FLOOR_HEIGHT {
                        ok_game::movement::position_tile([p[0], p[2]]).map_or(object.rotation, |tile| {
                            ok_game::world::torture_wheel_angle(tile, world.logic_time(), f32::from(world.logic_ticks_per_second()))
                        })
                    } else {
                        object.rotation
                    };
                    let ray = query(p, rotation);
                    if !meshes.may_pick_resource(&resource.name, ray) { continue; }
                    let frame_mesh = match resource.data {
                        ArtResourceData::AnimatingMesh { frames, fps, .. }
                            if frames > 0 && fps > 0
                                && !matches!(object.object_id, OBJECT_PRISON_DOOR_ID | OBJECT_PRISON_DOORBAR_ID) =>
                        {
                            let frame = self.anim_time * fps as f32;
                            let frame = if resource.flags & art_resource_flag::DOESNT_LOOP != 0 {
                                frame.min((frames - 1) as f32)
                            } else { frame };
                            meshes.get_frame(&resource.name, frame)
                        }
                        _ => None,
                    };
                    frame_mesh.as_ref().or_else(|| meshes.get(&resource.name))
                        .and_then(|mesh| ray.hit(mesh))
                } else {
                    bound(p, 2.5, 3.5)
                };
                if let Some(hit) = hit { consider(hit, HoverTarget::Object(id)); }
            }
            if let Some(definition) = definitions.get(&STORED_GOLD_OBJECT_ID) {
                for pile in stored_gold_visuals(world, definition) {
                    let p = pile.position;
                    let hit = if let Some(meshes) = mesh_cache.as_deref_mut() {
                        let ray = query(p, pile.rotation);
                        if !meshes.may_pick_resource(&pile.resource.name, ray) { continue; }
                        meshes.get(&pile.resource.name).and_then(|mesh| ray.hit(mesh))
                    } else { bound(p, 0.75, 1.0) };
                    if let Some(hit) = hit {
                        consider(hit, HoverTarget::StoredGold { room: pile.room_index, tile: pile.tile });
                    }
                }
            }
        }

        if let Some(definitions) = &self.kwd.doors {
            for (id, view) in world.door_views() {
                let Some(door) = world.door(id) else { continue };
                let (x, y) = door.point;
                if !world.is_visible(x, y) { continue; }
                let p = [f32::from(x), FLOOR_HEIGHT, f32::from(y)];
                let hit = if let Some(meshes) = mesh_cache.as_deref_mut() {
                    let Some(definition) = definitions.get(&door.door_id) else { continue };
                    let barricade = definition.flags & door_flag::IS_BARRICADE != 0;
                    let resource = if barricade { definition.mesh.as_ref() }
                        else if view.open { definition.open_resource.as_ref().or(definition.close_resource.as_ref()) }
                        else { definition.close_resource.as_ref().or(definition.open_resource.as_ref()) };
                    let Some(resource) = resource else { continue };
                    let ray = query(p, door.rotation());
                    let panel_hit = if meshes.may_pick_resource(&resource.name, ray) {
                        let frame_mesh = match resource.data {
                        ArtResourceData::AnimatingMesh { frames, fps, .. } if !barricade && frames > 0 && fps > 0 => {
                            let last = (frames - 1) as f32;
                            let duration = f64::from(frames) / f64::from(fps);
                            let frame = view.animation_elapsed(world.logic_time()).filter(|&elapsed| elapsed < duration)
                                .map_or(if view.open { last } else { 0.0 }, |elapsed| (elapsed as f32 * fps as f32).min(last));
                            meshes.get_frame(&resource.name, frame)
                        }
                        _ => None,
                    };
                        frame_mesh.as_ref().or_else(|| meshes.get(&resource.name))
                            .and_then(|mesh| ray.hit(mesh))
                    } else { None };
                    let lock_hit = if view.locked && !barricade && !view.blueprint {
                        self.kwd.objects.as_ref().and_then(|objects| objects.get(&definition.key_object_id))
                            .and_then(|object| object.mesh_resource.as_ref())
                            .filter(|resource| meshes.may_pick_resource(&resource.name, ray))
                            .and_then(|resource| meshes.get(&resource.name).and_then(|mesh| ray.hit(mesh)))
                    } else { None };
                    match (panel_hit, lock_hit) {
                        (Some(panel), Some(lock)) => Some(panel.min(lock)),
                        (panel, lock) => panel.or(lock),
                    }
                } else { bound(p, 1.25, TOP_HEIGHT + 0.5) };
                if let Some(hit) = hit { consider(hit, HoverTarget::Door(id)); }
            }
        }

        if let Some(definitions) = &self.kwd.traps {
            for (index, trap) in world.traps().iter().enumerate() {
                let Some((x, y)) = trap.point else { continue };
                if !trap.is_shown_to(LOCAL_PLAYER) || !world.is_visible(x, y) {
                    continue;
                }
                let p = [f32::from(x), FLOOR_HEIGHT, f32::from(y)];
                let hit = if let Some(meshes) = mesh_cache.as_deref_mut() {
                    let Some(resource) = definitions.get(&trap.trap_id).and_then(|d| d.mesh_resource.as_ref()) else { continue };
                    let ray = query(p, 0.0);
                    if !meshes.may_pick_resource(&resource.name, ray) { continue; }
                    let frame = trap_mesh_frame(resource, world.logic_time() - trap.built_at, trap.blueprint);
                    let frame_mesh = frame.and_then(|frame| meshes.get_frame(&resource.name, frame));
                    frame_mesh.as_ref().or_else(|| meshes.get(&resource.name)).and_then(|mesh| ray.hit(mesh))
                } else { bound(p, 1.25, 2.0) };
                if let Some(hit) = hit { consider(hit, HoverTarget::Trap(index)); }
            }
        }

        let hit = best.map(|(_, target)| target);
        let device_tile = hit.and_then(|target| match target {
            HoverTarget::Object(_) => hover_target_tile(world, target),
            _ => None,
        });
        // Java first resolves a direct hit on the wheel; then also accepts
        // the pointed tile when the ray missed the suspended victim/model.
        let pointed_tile = self.pointed_tile().filter(|&point| {
            map_point(world, point).is_some_and(|(x, y)| world.is_visible(x, y))
        });
        resolve_torture_hover(hit, device_tile, pointed_tile, |point| {
            self.torture_victim_on(point).map(HoverTarget::Creature)
        })
    }

    /// Приоритет жертвы пыток: если под курсором устройство, а на том же
    /// тайле висит `CreatureTortured`, `interactiveControl` — жертва.
    fn torture_victim_on(&self, point: TileIndex) -> Option<WorldCreatureId> {
        let target = (
            u16::try_from(point.0).ok()?,
            u16::try_from(point.1).ok()?,
        );
        self.world.as_ref()?.creatures().find_map(|(id, creature)| {
            (!creature.hand_carried()
                && creature.is_tortured()
                && ok_game::movement::position_tile(creature.pose.position) == Some(target))
            .then_some(id)
        })
    }

    /// `interactiveControl.isPickable`: флаг `CAN_BE_PICKED_UP`; для объектов
    /// ещё проверяется `EntityPickupValidator.isValidLocation`.
    fn target_is_pickable(&self, target: HoverTarget) -> bool {
        let Some(world) = self.world.as_ref() else {
            return false;
        };
        match target {
            HoverTarget::Creature(id) => world.creature(id).is_some_and(|creature| {
                // `EntityPickupValidator.isValidOwner`: контролёр
                // (`controlId`, у пленника — держатель) или герой-tool
                // для любого хранителя; `Turncoat` не поднимается.
                let owner_ok = creature.control_id() == LOCAL_PLAYER
                    || (creature.is_tool() && LOCAL_PLAYER >= KEEPER1_ID as u8);
                owner_ok
                    && creature.turncoat().is_none()
                    && self
                        .kwd
                        .creatures
                        .as_ref()
                        .and_then(|creatures| creatures.get(&creature.creature_id))
                        .is_some_and(|definition| {
                            definition.flags & creature_flag::CAN_BE_PICKED_UP != 0
                        })
            }),
            HoverTarget::Object(id) => world.hand_object_view_pickable(LOCAL_PLAYER, id),
            HoverTarget::StoredGold { room, tile } => world.is_stored_gold_pickable(LOCAL_PLAYER, room, tile),
            HoverTarget::Door(_) | HoverTarget::Trap(_) => false,
        }
    }

    /// `interactiveControl.isInteractable`: `(interactable || slappable) &&
    /// controlId == player`.
    fn target_is_interactable(&self, target: HoverTarget) -> bool {
        let Some(world) = self.world.as_ref() else {
            return false;
        };
        match target {
            HoverTarget::Creature(id) => world.creature(id).is_some_and(|creature| {
                creature.control_id() == LOCAL_PLAYER && creature.is_slappable()
            }),
            HoverTarget::Object(id) => world.object(id).is_some_and(|object| {
                object.owner_id == LOCAL_PLAYER
                    && self
                        .kwd
                        .objects
                        .as_ref()
                        .and_then(|objects| objects.get(&object.object_id))
                        .is_some_and(|definition| {
                            definition.flags & object_flag::CAN_BE_SLAPPED != 0
                        })
            }),
            HoverTarget::StoredGold { .. } => false,
            HoverTarget::Door(id) => world
                .door(id)
                .is_some_and(|door| door.owner_id == LOCAL_PLAYER),
            HoverTarget::Trap(index) => world
                .traps()
                .get(index)
                .is_some_and(|trap| trap.owner_id == LOCAL_PLAYER),
        }
    }

    /// ЛКМ: поднять наведённую сущность. Шлёпок по существу — только
    /// ПКМ (`PlayerInteractionState`: ЛКМ-`interact` у существа —
    /// view-операция без серверного шлёпка); `isInteractable` поглощает
    /// клик, но не запускает серверное действие или выделение.
    fn pickup_or_interact_hovered(&mut self, target: HoverTarget) -> bool {
        match left_hand_action(self.target_is_pickable(target), self.hand_is_full(), self.target_is_interactable(target)) {
            LeftHandAction::Pickup => {
                let _ = self.pickup_hovered(target);
                true // the Java client consumed the click even if the world rejected it
            }
            LeftHandAction::ConsumeView => true, // EntityViewControl.interact is a no-op, not a slap/door toggle
            LeftHandAction::StartSelection => false,
        }
    }

    /// Максимум руки: `PlayerHandControl(maxQueueSize)`, где размер —
    /// `MiscType.MAX_NUMBER_OF_THINGS_IN_HAND` уровня.
    fn hand_entries(&self) -> &[HandEntry] {
        self.simulation.as_ref().map_or(&[], |simulation| simulation.hand_entries(LOCAL_PLAYER))
    }

    fn hand_top(&self) -> Option<&HandItem> {
        self.hand_entries().first().map(|entry| &entry.item)
    }

    fn hand_is_full(&self) -> bool {
        let limit = self.world.as_ref().and_then(|world| {
            world.explicit_level_variable(MiscType::MaxNumberOfThingsInHand.value())
        });
        self.hand_entries().len() >= hand_capacity(limit)
    }

    fn queue_world_input(&mut self, action: PlayerWorldAction) {
        if let Some(simulation) = &mut self.simulation {
            simulation.queue_player_action(action);
        }
    }

    fn queue_hand_input(&mut self, input: HandInput) {
        self.queue_world_input(PlayerWorldAction::Hand { player: LOCAL_PLAYER, input });
    }

    /// Snapshot the actual pointed identity. The world validates visibility,
    /// ownership and hand capacity again when this command reaches its tick.
    fn pickup_hovered(&mut self, target: HoverTarget) -> bool {
        let target = match target {
            HoverTarget::Creature(id) => PickTarget::Creature(id),
            HoverTarget::Object(id) => PickTarget::Object(id),
            HoverTarget::StoredGold { room, tile } => PickTarget::StoredGold { room, tile },
            HoverTarget::Door(_) | HoverTarget::Trap(_) => return false,
        };
        self.queue_hand_input(HandInput::Pick(target));
        true
    }

    /// Состояние под указателем: тайл, `isTaggable` и `interactiveControl`
    /// из hover-пикинга (U13). GUI и туман не портированы (U10).
    fn pointed_cursor_state(&self) -> PointedCursorState {
        let Some(point) = self.pointed_tile() else {
            return PointedCursorState::default();
        };
        let Some(world) = self.world.as_ref() else {
            return PointedCursorState::default();
        };
        if map_point(world, point).is_none() {
            return PointedCursorState::default();
        }
        // `PlayerInteractionState:561-569`: `isTaggable` — порт
        // `FogOfWarController.isHighlightable`: неисследованный тайл
        // выделяем, исследованный — только с флагом `Terrain.TAGGABLE`.
        let taggable = matches!(self.interaction_kind, InteractionKind::None | InteractionKind::Room)
            && world.is_taggable(&self.kwd, point);
        // `PlayerInteractionState:399-402,429-431`: при taggable (или
        // неисследованном тайле) `interactiveControl` сброшен — указатель
        // не нужен; иначе POINTER по `isPickable`/`isInteractable`.
        let hovered = self.hovered_entity();
        let own_interactive = !taggable
            && hovered.is_some_and(|target| {
                self.target_is_pickable(target) || self.target_is_interactable(target)
            });
        PointedCursorState {
            taggable,
            own_interactive,
            hovered,
        }
    }

    /// `isTaggable` под указателем. При нём Java сбрасывает
    /// `interactiveControl` (`:399-402`), поэтому ЛКМ начинает выделение.
    fn taggable_at_pointer(&self) -> bool {
        self.pointed_tile().is_some_and(|point| {
            self.world
                .as_ref()
                .is_some_and(|world| world.is_taggable(&self.kwd, point))
        })
    }

    /// ЛКМ: порт `onLeftMouseButtonEvent`/`onLeftMouseButtonPressed`.
    fn possession_attack_input(&mut self, pressed: bool) -> bool {
        let Some(id) = self.world.as_ref().and_then(possessed_creature) else {
            return false;
        };
        let action = if self.possession_target == Some(id) {
            self.possession_action
        } else {
            PossessionAction::default()
        };
        if let Some(pressed) = action.melee_input(pressed) {
            if let Some(world) = &mut self.world {
                world.set_possessed_attack(id, pressed);
            }
        }
        true
    }

    fn hand_mouse_button(&mut self, state: ElementState) {
        // Отпускание ЛКМ после drag'а миникарты поглощается здесь
        // (`leftButtonDown = false` в Java), а не завершает выделение
        // тайлов в мире.
        if state == ElementState::Released && self.minimap_drag {
            self.minimap_drag = false;
            return;
        }
        // Отпускание в меню паузы: драг слайдера закончен, в мир
        // клик не уходит (нажатие уже поглотило меню).
        if state == ElementState::Released && self.hud_state.options_visible {
            self.pause_slider_drag = None;
            return;
        }
        // Меню паузы поверх HUD: клик по нему не уходит в мир.
        if state == ElementState::Pressed && self.hud_state.options_visible {
            self.pause_menu_click();
            return;
        }
        // Вселение: ЛКМ — атака (`PossessionInteractionState.useAttack`),
        // рука и HUD кликами не управляются.
        if self.possession_attack_input(state == ElementState::Pressed) {
            return;
        }
        // Режимы руки (`InteractionState.type`): заклинание творится кликом,
        // дверь и ловушка ставятся по валидному тайлу
        // (`onLeftMouseButtonPressed` в PlayerInteractionState).
        // Java `onMouseButtonEvent` сначала выходит при курсоре над GUI или
        // вне карты (731-735), и только потом разбирает режим руки.
        if state == ElementState::Pressed && !self.cursor_on_gui() {
            match self.interaction_kind {
                InteractionKind::Spell => {
                    self.cast_selected_keeper_spell();
                    return;
                }
                InteractionKind::Door => {
                    let door_id = u8::try_from(self.interaction_item).unwrap_or(0);
                    if let Some(point) = self.to_world_point_at_cursor() {
                        if self.placement_valid(InteractionTarget::Point(point)) {
                            self.queue_world_input(PlayerWorldAction::Door {
                                player: LOCAL_PLAYER, id: door_id, tile: point,
                            });
                        }
                    }
                    return;
                }
                InteractionKind::Trap => {
                    let trap_id = u8::try_from(self.interaction_item).unwrap_or(0);
                    if let Some(point) = self.to_world_point_at_cursor() {
                        if self.placement_valid(InteractionTarget::Point(point)) {
                            self.queue_world_input(PlayerWorldAction::Trap {
                                player: LOCAL_PLAYER, id: trap_id, tile: point,
                            });
                        }
                    }
                    return;
                }
                _ => {}
            }
        }
        match state {
            ElementState::Pressed => {
                // Оригинальный HUD рисуется поверх мира: сначала Nifty-клик.
                if !self.hud_hidden && self.hud_click() {
                    return;
                }
                // Панель миникарты — тоже HUD: клик по ней двигает камеру,
                // а не уходит в пикинг/выделение мира под панелью.
                if !self.hud_hidden && self.minimap_jump_at_cursor() {
                    self.minimap_drag = true;
                    return;
                }
                if self.cursor_on_gui() {
                    return;
                }
                // `PlayerInteractionState:768-775`: при `Type.NONE` и
                // наведённой сущности — поднять, если рука не полна и
                // `isPickable`, иначе `interact`. При taggable Java сбрасывает
                // interactiveControl и начинает выделение (`:399-402`).
                let pointed = self.pointed_cursor_state();
                if self.interaction_kind == InteractionKind::None && !pointed.taggable {
                    if let Some(target) = pointed.hovered {
                        if self.pickup_or_interact_hovered(target) {
                            return;
                        }
                    }
                }
                if hand_selection_visible(self.interaction_kind, !self.hand_entries().is_empty(), pointed.taggable, self.tag_drag.start().is_some()) {
                    self.tag_mouse_button(state);
                }
            }
            ElementState::Released => {
                // `onLeftMouseButtonEvent`: выделение завершается, только
                // если оно было активно (`tag_drag` начат на taggable).
                self.tag_mouse_button(state);
            }
        }
    }

    fn cancel_tool_selection(&mut self) {
        reset_tool_selection(
            &mut self.interaction_kind,
            &mut self.interaction_item,
            &mut self.hud_state.selected,
            &mut self.tag_drag,
            &mut self.tagging,
        );
    }

    /// ПКМ: сбросить верхний предмет из руки (`PlayerInteractionState:835-892`).
    /// Если рука пуста — шлепнуть наведённое существо (`isSlappable`).
    fn right_mouse_button(&mut self) {
        // Вселение: отпускание ПКМ завершает вселение
        // (`PossessionInteractionState.onMouseButtonEvent`, BUTTON_RIGHT).
        if let Some(id) = self
            .world
            .as_ref()
            .and_then(possessed_creature)
        {
            self.queue_hand_input(HandInput::ExitPossession(id));
            self.cancel_tool_selection();
            return;
        }
        // The normal HUD does not receive input from possession.
        if !self.hud_hidden && self.dismiss_message_under_cursor() {
            return;
        }
        if self.cursor_on_gui() || self.to_world_point_at_cursor().is_none() {
            return;
        }
        // Tool mode consumes this release without changing the hand stack.
        let had_tool = self.interaction_kind != InteractionKind::None;
        self.cancel_tool_selection();
        if had_tool {
            return;
        }
        if let Some(serial) = self.hand_entries().first().map(|entry| entry.serial) {
            let Some(pick) = self.pointed_pick() else { return };
            let Some(tile) = self.world.as_ref().and_then(|world| map_point(world, pick.tile)) else { return };
            let on = match self.hovered_entity() {
                Some(HoverTarget::Creature(id)) => Some(id),
                _ => None,
            };
            // Retain the same item and precise target even when input waits
            // for the next tick. The authority pops only on successful drop.
            self.queue_hand_input(HandInput::Drop { serial, tile, point: pick.position, on });
            return;
        }

        if !self.taggable_at_pointer() {
            match self.hovered_entity() {
                Some(HoverTarget::Creature(id)) => self.queue_hand_input(HandInput::Slap(SlapTarget::Creature(id))),
                Some(HoverTarget::Object(id)) => self.queue_hand_input(HandInput::Slap(SlapTarget::Object(id))),
                Some(HoverTarget::Door(id)) =>
                    self.queue_world_input(PlayerWorldAction::ToggleDoor { player: LOCAL_PLAYER, id }),
                _ => {}
            }
        }
    }

    /// Проверка размещения для текущего режима (`RoomPlacementValidator`/
    /// `DoorPlacementValidator`/`TrapPlacementValidator` через
    /// `interaction_modes`): синяя рамка/курсор означает, что клик сработает.
    /// Нехватка золота тоже отказ (`Failure.NONE` строго).
    fn placement_valid(&self, target: InteractionTarget) -> bool {
        let Some(world) = self.world.as_ref() else {
            return false;
        };
        let modes = InteractionModes::with_state(InteractionState::new(
            self.interaction_kind,
            self.interaction_item,
        ));
        modes.validate(world, &self.kwd, LOCAL_PLAYER, target).valid()
    }

    /// Тайл мира под курсором (для установки дверей и ловушек).
    fn to_world_point_at_cursor(&self) -> Option<(i32, i32)> {
        let point = self.pointed_tile()?;
        let world = self.world.as_ref()?;
        let (x, y) = map_point(world, point)?;
        Some((i32::from(x), i32::from(y)))
    }

    /// Наведённое существо как цель заклинания и тайл под курсором
    /// (`canCastSpell`): `(tile, target)`, если курсор над картой.
    fn spell_cursor_target(&self) -> Option<((u16, u16), ok_game::world::KeeperSpellTarget)> {
        let tile = self
            .to_world_point_at_cursor()
            .and_then(|(x, y)| u16::try_from(x).ok().zip(u16::try_from(y).ok()))?;
        let world = self.world.as_ref()?;
        use ok_game::world::SpellEntity;
        let target = match self.hovered_entity() {
            Some(hover) => world.keeper_spell_entity(&self.kwd, match hover {
                HoverTarget::Creature(id) => SpellEntity::Creature(id),
                HoverTarget::Object(id) => SpellEntity::Object(id),
                HoverTarget::Door(id) => SpellEntity::Door(id),
                HoverTarget::Trap(id) => SpellEntity::Trap(id),
                HoverTarget::StoredGold { room, tile } => SpellEntity::StoredGold { room, tile },
            })?,
            None => ok_game::world::KeeperSpellTarget::NONE,
        };
        Some((tile, target))
    }

    /// Порт `castSpell` с проверкой `canCastSpell`: наведённое существо как
    /// цель, позиция курсора как точка выстрела.
    fn cast_selected_keeper_spell(&mut self) {
        let spell_id = i16::try_from(self.interaction_item).unwrap_or(0);
        let Some(pick) = self.pointed_pick() else { return };
        let Some((tile, target)) = self.spell_cursor_target() else { return };
        let Some(world) = &self.world else { return };
        if !world.keeper_spell_cursor(&self.kwd, LOCAL_PLAYER, spell_id, tile, target)
            .is_some_and(|info| info.castable)
        {
            return;
        }
        self.queue_world_input(PlayerWorldAction::Cast {
            player: LOCAL_PLAYER, spell: spell_id, point: pick.position, target: target.entity,
        });
    }

    /// Apply the release action; only an actual tag order creates fog tags.
    fn apply_interaction_on_release(&mut self, target: InteractionTarget, order: TileSelection) {
        let Some(world) = self.world.as_ref() else { return };
        let modes = InteractionModes::with_state(InteractionState::new(
            self.interaction_kind,
            self.interaction_item,
        ));
        match modes.release_action(world, &self.kwd, order.player_id, target) {
            ReleaseAction::Tag => {
                if let Some(simulation) = &mut self.simulation {
                    simulation.queue_tile_selection(order);
                }
                let changed = self.pending_tagged.mark(order.tiles.points(), order.select, |p| {
                    world.is_visible_at(p)
                });
                if !changed.is_empty() {
                    self.static_scene.invalidate();
                    self.scene = None;
                }
            }
            ReleaseAction::Build { start, end, room_id } => {
                if let Some(simulation) = &mut self.simulation {
                    simulation.queue_room_build(start, end, room_id, order.player_id);
                }
            }
            ReleaseAction::Sell { start, end } => {
                if let Some(simulation) = &mut self.simulation {
                    simulation.queue_room_sell(start, end, order.player_id);
                }
            }
            ReleaseAction::None => {}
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
                // U19: Java `selectionHandler.setActive(true)` — драг
                // начинается на любом видимом тайле, а не только taggable.
                self.tagging = true;
                self.tag_drag.press(point);
            }
            ElementState::Released => {
                self.tagging = false;
                let Some(start) = self.tag_drag.start() else { return };
                let target = InteractionTarget::drag(start, point);
                if let Some(order) = release_drag_selection(
                    &mut self.tag_drag, world, &self.pending_tagged, point, LOCAL_PLAYER,
                ) {
                    self.apply_interaction_on_release(target, order);
                }
            }
        }
    }

    /// Цвет рамки (`SelectionColor::from_valid`): BLUE — действие возможно,
    /// RED — нет. Порт `InteractionSelectionHandler.getColorIndicator`:
    /// предмет в руке при `Type.NONE` проверяется по сбросу, остальные
    /// режимы — по `interaction_modes`.
    fn selection_color(&self, point: Option<TileIndex>) -> SelectionColor {
        if matches!(self.interaction_kind, InteractionKind::None)
            && self.hand_top().is_some()
        {
            let target_ok = point.is_some_and(|point| self.drop_target_valid(point));
            return SelectionColor::from_valid(target_ok);
        }
        let target = match (point, self.tag_drag.start()) {
            (Some(end), Some(start)) => InteractionTarget::drag(start, end),
            (Some(point), None) => InteractionTarget::Point(point),
            _ => return SelectionColor::from_valid(false),
        };
        let Some(world) = self.world.as_ref() else {
            return SelectionColor::from_valid(false);
        };
        if self.interaction_kind == InteractionKind::Room && room_drag_tags(world, target) {
            return SelectionColor::Blue;
        }
        let modes = InteractionModes::with_state(InteractionState::new(
            self.interaction_kind,
            self.interaction_item,
        ));
        let feedback = modes.validate(world, &self.kwd, LOCAL_PLAYER, target);
        feedback.selection_color()
    }

    /// Java getDropColor: evaluate the actual top item, not only the terrain.
    fn drop_target_valid(&self, point: TileIndex) -> bool {
        let Some(world) = self.world.as_ref() else {
            return false;
        };
        let Some((x, y)) = map_point(world, point) else {
            return false;
        };
        match self.hand_top() {
            Some(HandItem::Creature(id)) => world.hand_creature_drop_valid(*id, (x, y), LOCAL_PLAYER),
            Some(HandItem::Object(object)) => world.hand_object_drop_valid(object, (x, y), LOCAL_PLAYER),
            None => false,
        }
    }

    fn tag_outline(&self) -> Option<TileRect> {
        let point = self.pointed_tile()?;
        let world = self.world.as_ref()?;
        map_point(world, point)?;
        let single_tile = world.is_taggable(&self.kwd, point)
            || matches!(self.interaction_kind,
                InteractionKind::Room | InteractionKind::Sell
                | InteractionKind::Door | InteractionKind::Trap);
        self.tag_drag.outline(point)
            .or_else(|| single_tile.then(|| TileRect::between(point, point)))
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
        self.view_keys.update(&mut self.camera, &self.pressed, dt, self.camera_settings.scroll_speed);
    }

    /// Spawn a world effect only if its tile is visible; return its instance
    /// ID to apply the event yaw.
    fn spawn_visible_effect_id(&mut self, effect_id: u16, position: [f32; 3]) -> Option<u64> {
        let visible = match (
            &self.world,
            ok_game::movement::position_tile([position[0], position[2]]),
        ) {
            (Some(world), Some((x, y))) => world.is_visible(x, y),
            _ => false,
        };
        if !visible {
            return None;
        }
        let cube_gen = self
            .effects
            .catalog()
            .effect(effect_id)
            .is_some_and(|definition| definition.generation_type == 4);
        let world = self.world.as_ref()?;
        let id = self
            .effects
            .spawn_in(world, effect_id, position, NEUTRAL_PLAYER_ID, false)?;
        if cube_gen {
            self.effects.generate_throughout_lifetime(id);
        }
        Some(id)
    }

    /// Порт `RoomActionEffects` через `PlayerMapViewState.newEvent`:
    /// постройка тайла комнаты играет эффект 81, продажа — цифры выручки.
    /// Как и Java, эффект не играет в тумане войны.
    fn spawn_room_action_effects(&mut self, events: &[ok_game::world::GameEvent]) {
        if events.is_empty() {
            return;
        }
        let Some(world) = self.world.as_ref() else { return };
        let mut spawns = Vec::new();
        for event in events {
            let Some(request) = crate::room_action_effects::resolve(event, &self.kwd) else {
                continue;
            };
            let Some(position) = event.position else { continue };
            let visible = match event.tile {
                Some((x, y)) => world.is_visible(x, y),
                None => ok_game::movement::position_tile([position[0], position[2]])
                    .is_some_and(|(x, y)| world.is_visible(x, y)),
            };
            spawns.push((request, position, visible));
        }
        // `camera.getLeft().negate()`: мировой «вправо» камеры.
        let camera_right = [
            -self.camera.left[0],
            -self.camera.left[1],
            -self.camera.left[2],
        ];
        for (request, position, visible) in spawns {
            crate::room_action_effects::spawn_request(
                &mut self.effects,
                &request,
                position,
                visible,
                camera_right,
            );
        }
    }

    fn update_shot_trails(&mut self) {
        let (Some(world), Some(definitions)) = (&self.world, &self.kwd.shots) else { return };
        if world.shots().is_empty() && self.shot_trails.is_empty() {
            return;
        }
        let mut seen = std::collections::HashSet::new();
        let mut placement = HashMap::new();
        for shot in world.shots() {
            let Some(definition) = definitions.get(&shot.shot_id) else { continue };
            if definition.general_effect_id == 0 {
                continue;
            }
            seen.insert(shot.render_id);
            let position = shot_draw_position(shot, self.shot_subtick);
            if let std::collections::hash_map::Entry::Vacant(slot) = self.shot_trails.entry(shot.render_id) {
                if let Some(id) = self.effects.spawn_shot_trail(
                    world, definition.general_effect_id, position,
                ) {
                    slot.insert(id);
                }
            }
            if let Some(&effect) = self.shot_trails.get(&shot.render_id) {
                placement.insert(effect, (position, shot_visible(world, shot.position)));
            }
        }
        let mut removed = std::collections::HashSet::new();
        self.shot_trails.retain(|id, effect| {
            let alive = seen.contains(id);
            if !alive {
                removed.insert(*effect);
            }
            alive
        });
        self.effects.sync_attachments(&placement, &removed);
    }

    /// Порт `showGeneratedEffect` для эффектов такта логики
    /// (`OnFireSystem`, `SpecialIdleEffectSystem`): очередь мира
    /// забирается после `advance_to`, туман войны проверяет
    /// `spawn_visible_effect`.
    fn spawn_generated_effects(&mut self) {
        let generated = match &mut self.world {
            Some(world) => world.take_generated_effects(),
            None => return,
        };
        for effect in generated {
            // `showGeneratedEffect`: эффект поворачивается на `yaw` события.
            if let Some(id) = self.spawn_visible_effect_id(effect.effect_id, effect.position) {
                self.effects.set_instance_yaw(id, effect.yaw);
            }
        }
    }

    fn frame(&mut self, event_loop: &ActiveEventLoop) {
        let now = Instant::now();
        let mut stamp = self.profile.as_ref().and_then(|p| p.start(now));
        let elapsed = now - self.start;
        let t = elapsed.as_secs_f32();
        // Порт jME `tpf`: реальное время кадра, без обрезки (как в Java).
        let dt = (now - self.last_frame).as_secs_f32();
        self.last_frame = now;
        self.last_dt = dt;
        self.anim_time += dt;
        // Пауза оригинала (`GameLoopManager.pause`): логика, руление и
        // анимационные системы стоят, рендер продолжает выводить меню.
        let paused = self.hud_state.options_visible || self.end_game.is_some();
        // R26: симуляция эффектов (тик 20 Гц внутри).
        if let Some(meshes) = self.meshes.as_mut() {
            self.effects.update_with_mesh_clips(dt, |name| meshes.get_mut().effect_clip_frames(name));
        } else {
            self.effects.update(dt);
        }
        // `FullscreenMapState.update`: сброс флага одного кадра.
        self.fullscreen_map.frame_start();

        if !paused && !self.fullscreen_map.is_open() {
            self.camera.update(dt);
        }
        // A trigger controls the pose through its final frame, even when
        // update_trigger_camera consumes the animation in this tick.
        let scripted = self.trigger_camera.is_some() || self.widescreen;
        update_script_camera_controls(&mut self.script_camera_controls, &mut self.camera, dt);
        self.update_trigger_camera(dt);
        self.update_flash_buttons(dt);
        if !paused && self.static_scene.flashes == Some(true) {
            self.tile_flash_time = (self.tile_flash_time + dt) % (2.0 * FLASH_BLINK_TIME);
        }
        // Вселение целиком заменяет камеру (`PossessionCameraState`), а
        // свип свипит сам (`Cinematic` отключает взаимодействие): пока
        // они активны, пользовательская камера молчит.
        let possessing = self.update_possession(dt);
        self.sync_possession_mouse(self.window.as_ref().is_some_and(Window::has_focus));
        if !possessing && self.input_scope().camera() {
            self.update_camera_input(dt);
            // Порт `PlayerCameraState.updateEdgeScroll`.
            self.update_edge_scroll(dt);
        }
        let gameplay_aspect = self.renderer.as_ref()
            .filter(|_| !possessing && !scripted)
            .map(d3d9::Renderer::aspect);
        self.camera.constrain_map_view(gameplay_aspect);
        // Слушатель следует за камерой (позиционные голоса — позже).
        Stamp::mark(&mut stamp, FramePhase::Prep);
        if let Some(audio) = &self.audio { audio.tick_throttle(); }
        self.update_audio_listener();
        // `SoundState.update` каждый кадр пересчитывает уровень музыки.
        self.update_music_level();
        // `AmbienceState.update` каждый кадр после музыки: скан раз в 250 мс.
        // `AmbienceState.isPauseable` — на паузе оригинальный AppState не
        // обновляется.
        if !paused {
            let now_ms = (elapsed.as_secs_f64() * 1000.0) as u64;
            self.update_ambience(now_ms, possessing);
        }

        Stamp::mark(&mut stamp, FramePhase::Events);
        let mut logic_advanced = false;
        let mut first_result_time = None;
        let waiting_for_result = self.result_publication.outcome.is_none();
        let mut tiles_changed = false;
        let mut dirty_tiles: Vec<(u16, u16)> = Vec::new();
        if let (Some(world), Some(simulation)) = (&mut self.world, &mut self.simulation) {
            // До следующего пакета тактов снимаем ожидание завершённого,
            // пропущенного или вытесненного пути. Обычный zoom не блокирует GUI.
            if !matches!(self.trigger_camera, Some(TriggerCameraAnim::Path { .. })
                | Some(TriggerCameraAnim::Pan { transition: true, .. })) {
                simulation.transition_end();
            }
            simulation.set_paused(paused, elapsed);
            let views = &mut self.creature_views;
            simulation.advance_frame(world, &self.kwd, elapsed, |_, world| {
                Stamp::tick(&mut stamp);
                logic_advanced = true;
                if waiting_for_result && first_result_time.is_none()
                    && world.game_result(LOCAL_PLAYER) != GameResult::None
                {
                    first_result_time = Some(world.game_time());
                }
                views.observe(world, &self.kwd);
            });
            self.heart_visibility = simulation.heart_construction_view();
            if !paused {
                views.advance(world, &self.kwd, dt);
                self.shot_subtick = if logic_advanced { 0.0 } else {
                    (self.shot_subtick + dt * f32::from(world.logic_ticks_per_second())).min(1.0)
                };
            }
            for (player, feedback) in simulation.take_hand_feedback() {
                if player != LOCAL_PLAYER { continue; }
                match feedback {
                    HandFeedback::Picked => {
                        self.tagging = false;
                        self.static_scene.invalidate();
                        self.scene = None;
                    }
                    HandFeedback::UpdatedWorld | HandFeedback::Dropped { gold: false } => {
                        self.static_scene.invalidate();
                        self.scene = None;
                    }
                    HandFeedback::Dropped { gold: true } => {
                        self.reaction = Some((CursorKind::DropGold, Instant::now()));
                        self.static_scene.invalidate();
                        self.scene = None;
                    }
                    HandFeedback::Slapped { effect } => {
                        self.reaction = Some((CursorKind::Slap, Instant::now()));
                        if let Some((effect, position, owner)) = effect {
                            self.effects.spawn_in(world, effect, position, i16::from(owner), false);
                        }
                    }
                }
            }
            Stamp::mark(&mut stamp, FramePhase::Sim);
            if !paused {
                // `CreatureViewControl.playFootsteps`: шаг на отметке анимации
                // ходьбы/бега, общий бюджет в `AudioEngine::play_footstep`.
                if let Some(audio) = &self.audio {
                    self.activity_sound.update(dt, views, world, &self.kwd, audio);
                    if let Some(meshes) = self.meshes.as_mut().map(std::cell::RefCell::get_mut) {
                        for (id, creature) in world.creatures() {
                            let tile = crate::creature_view::visible_footstep_tile(
                                creature.pose.position, |x, y| world.is_visible(x, y),
                            );
                            let step = views.footstep(id, creature, &self.kwd, tile.is_some(), meshes);
                            let (Some(step), Some((x, y))) = (step, tile) else { continue };
                            let Some(definition) = self.kwd.creatures.as_ref()
                                .and_then(|definitions| definitions.get(&creature.creature_id))
                                .filter(|definition| !definition.sound_category.is_empty())
                            else { continue };
                            audio.play_footstep(
                                &definition.sound_category, step, world.is_water(&self.kwd, x, y),
                                Some(ok_audio::Position::new(f32::from(x), f32::from(y))),
                            );
                        }
                    }
                }
            }
            dirty_tiles = world.drain_dirty_tiles();
            tiles_changed = !dirty_tiles.is_empty();
        }

        // `MapTileEffectTracker.update`: одноразовые эффекты переходов
        // тайлов (постройка, разрушение, захват комнаты).
        if let (Some(tracker), Some(world)) = (self.tile_effects.as_mut(), self.world.as_ref()) {
            let effects = tracker.update(world, &self.kwd, &dirty_tiles);
            for effect in effects {
                self.effects.spawn(
                    effect.effect_id,
                    [f32::from(effect.x), FLOOR_HEIGHT, f32::from(effect.y)],
                    i16::from(effect.owner_id),
                    false,
                );
            }
        }

        // Триггерные события этого кадра (`PlayerService` у Java):
        // камера, мигание кнопок, widescreen, объектив на существе.
        self.drain_trigger_events();
        // `SystemMessageState.update`: срок жизни иконок сообщений.
        self.expire_system_messages();

        // Эффекты, порождённые тактом логики выше (`emitEffect`):
        // пламя `OnFire` и искры спецпредметов, с проверкой тумана.
        self.spawn_generated_effects();
        self.update_shot_trails();

        // Порт `GameEventSoundPlayer`: события этого такта (после
        // `advance_to`) и разница состояний дверей. Без звукового движка
        // очередь всё равно вычерпывается. Те же события уходят
        // подписчикам эффектов (`PlayerMapViewState.newEvent`).
        let mut frame_events = Vec::new();
        if let Some(world) = self.world.as_mut() {
            self.game_sounds
                .update(world, &self.kwd, self.audio.as_ref(), &mut frame_events);
        }
        // Map event speech and scripted speech share a single FIFO. The message
        // and cinematic caption are published by the successful-start callback.
        if let Some(audio) = self.audio.as_ref() {
            let enabled = self.menu_settings.voice_enabled;
            for id in self.game_sounds.drain_mentor_speeches() {
                let line = Narration::Mentor(id);
                let exists = enabled && audio.category(ok_audio::archive::SPEECH_MENTOR).is_some();
                self.narration.enqueue(line, enabled, exists);
            }
        }
        if !paused {
            self.update_narration();
        }
        self.spawn_room_action_effects(&frame_events);
        if let Some(meshes) = self.meshes.as_mut() {
            self.effects.prepare_mesh_collections(|name| meshes.get_mut().collection_parts(name));
        }
        // `DiscoViewState`: музыка дискотек Казино и приглушение музыки
        // уровня по близости к ним.
        for event in &frame_events {
            if event.event_type == ok_game::world::GameEventType::SpecialActivated
                && event.subject_id == i32::from(ok_game::world::SPECIAL_LOCATE_HIDDEN_LAND)
            {
                if let Some(path) = std::env::var_os("OPENKEEPER_SECRET") {
                    if let Err(error) = std::fs::write(path, b"discovered") {
                        log::error!("Locate Hidden Land: {error}");
                    }
                }
            }
            self.disco_view
                .handle_event(&self.kwd, self.audio.as_ref(), event);
            // `PlayerMapViewState.onCasinoEvent`: эффекты джекпота (91) и
            // фейерверка (320) на позиции события (джекпот на полу,
            // фейерверк на высоте тайла).
            // `PortalEffectState`: подготовка Портала играет третий эффект
            // комнаты (index 2) на позиции события, если комнату ещё не
            // разрушили и id совпадает.
            if event.event_type == ok_game::world::GameEventType::PortalPreparing {
                // `roomId` события сверяется с id живой (не разрушенной) комнаты.
                let room_id = event.subject_id;
                let effect = self
                    .world
                    .as_ref()
                    .and_then(|world| {
                        world.rooms.iter().find(|room| {
                            !room.destroyed && i32::from(room.room_id) == room_id
                        })
                    })
                    .and_then(|room| {
                        self.kwd
                            .rooms
                            .as_ref()
                            .and_then(|rooms| rooms.get(&room.room_id))
                    })
                    .and_then(|definition| definition.effects.get(2).copied())
                    .filter(|effect| *effect != 0);
                if let (Some(effect), Some(position)) = (effect, event.position) {
                    if let Some(world) = self.world.as_ref() {
                        if let Some(id) = self.effects.spawn_in(world, effect, position, 0, false) {
                            self.effects.generate_throughout_lifetime(id);
                        }
                    }
                }
                continue;
            }
            let (effect, height) = match event.event_type {
                ok_game::world::GameEventType::CasinoJackpot => (91, FLOOR_HEIGHT),
                ok_game::world::GameEventType::CasinoFireworks => (320, 1.0),
                _ => continue,
            };
            if let (Some(position), Some(world)) = (event.position, self.world.as_ref()) {
                // `effectManager.load(worldNode, ...)` без проверки тумана:
                // эффект ставится в мир как есть.
                self.effects
                    .spawn_in(world, effect, [position[0], height, position[2]], 0, false);
            }
        }
        // `splashTrough`: раз в секунду, пока жертва на колесе висит вверх
        // ногами, подставка под ней брызгает эффектом углей/воды
        // (`TORTURE_COALS_EFFECT_ID` / `TORTURE_WATER_EFFECT_ID`). Секунда
        // общая на все колёса (`TortureWheelSpinControl` на каждом делят
        // игровой таймер), событие приходит каждый такт.
        if let Some(world) = self.world.as_ref() {
            let second = world.game_time().floor();
            if second != self.last_trough_splash.floor() || self.last_trough_splash.is_infinite() {
                let splashes: Vec<(u16, [f32; 3])> = frame_events
                    .iter()
                    .filter(|event| {
                        event.event_type == ok_game::world::GameEventType::TortureWheel
                    })
                    .filter_map(|event| {
                        let (coals, trough) = crate::game_sound::torture_trough(world, event)?;
                        Some((
                            if coals { 274 } else { 279 },
                            [trough.x, FLOOR_HEIGHT, trough.y],
                        ))
                    })
                    .collect();
                if !splashes.is_empty() {
                    self.last_trough_splash = second;
                    for (effect, position) in splashes {
                        self.effects
                            .spawn_in(world, effect, position, 0, false);
                    }
                }
            }
        }
        // `SoundEngine.getListener`: тайл камеры (точка взгляда на полу,
        // если камера смотрит вниз), округление `WorldUtils.vectorToPoint`.
        let listener_point = if self.camera.dir[1] < -0.01 {
            let [x, y] = self.camera.look_at_point();
            [x, y]
        } else {
            [self.camera.eye[0], self.camera.eye[2]]
        };
        let listener = ok_game::movement::position_tile(listener_point)
            .map(|(x, y)| (i32::from(x), i32::from(y)));
        if let (Some(world), Some(audio)) = (self.world.as_ref(), self.audio.as_ref()) {
            let explored = |x: i32, y: i32| match (u16::try_from(x), u16::try_from(y)) {
                (Ok(x), Ok(y)) => world.is_explored(x, y),
                _ => false,
            };
            self.disco_view.update(Some(audio), listener, explored);
            // `SoundState.setMusicVolumeFactor`: музыка уровня тише ровно на
            // громкость самой слышной дискотеки.
            let factor = self.disco_view.music_volume_factor();
            if factor != self.applied_music_factor {
                self.applied_music_factor = factor;
                // Громкости пользователя с поправкой на дискотеку, а не
                // умолчания: иначе применение настроек в паузе
                // перетирается следующим изменением фактора.
                let base = self.settings_volumes;
                audio.set_volumes(Volumes::new(
                    base.master,
                    base.music * factor,
                    base.voice,
                    base.sfx,
                ));
            }
        }

        // Порт `GameController.endGame`: раз в кадр проверяем итог игры.
        // Результат сохраняется независимо от того, оставлен ли открыт
        // экран итога: Esc/левый Ctrl возвращают управление на карте.
        let game_result = self
            .world
            .as_ref()
            .map(|world| (world.game_result(LOCAL_PLAYER),
                first_result_time.unwrap_or_else(|| world.game_time())));
        if let Some((result, game_time)) = game_result {
            if matches!(result, GameResult::Won | GameResult::Lost) && self.result_publication.outcome.is_none() {
                self.result_publication.observe(result, game_time);
                self.end_game = Some(result);
            }
            if self.result_publication.outcome.is_some() && now >= self.next_result_retry {
                self.next_result_retry = now + std::time::Duration::from_secs(1);
                if let Err(error) = self.result_publication.flush() {
                    log::warn!("передача итога уровня в меню: {error}");
                }
            }
        }
        Stamp::mark(&mut stamp, FramePhase::Events);
        if let Some(result) = self.end_game {
            if self.cursor_light_in_scene {
                self.rebuild_scene();
            }
            // Пока открыт экран, рисуем последний кадр и затемнение.
            if let Some(size) = self.window.as_ref().map(|window| window.inner_size()) {
                let (width, height) = (size.width.max(1) as f32, size.height.max(1) as f32);
                let mut commands = self.hud_commands().unwrap_or_default();
                // EndGameState.setCinematicText(2901) uses the common Text.str.
                let text = self.main_texts.get(2901).unwrap_or_default();
                commands.extend(end_game_commands(result, text, width, height));
                Stamp::mark(&mut stamp, FramePhase::Hud);
                let present = self.render_frame(Some(commands), None, None, None, stamp.is_some());
                Stamp::finish_draw(&mut stamp, present);
                if let Some(window) = &self.window {
                    window.request_redraw();
                }
            }
            if let Some(profile) = &mut self.profile { profile.finish(stamp); }
            return;
        }

        if tiles_changed {
            self.static_scene.invalidate();
        }

        // Анимации и существа перестраиваются каждый кадр, а такт логики
        // может добавить или передвинуть книгу даже при отсутствии анимаций.
        let phase_changed =
            self.static_phase != self.heart_visibility.visibility_phase();
        if phase_changed || logic_advanced || tiles_changed
            || self.effects.particle_count() > 0
            || self.effects.effect_count() > 0
            // Active cursor light follows camera/mouse. On disable, rebuild
            // once so the previous light footprint is erased even while paused.
            || self.cursor_light_in_scene
            || self.update_cursor_light().is_some()
            || self
                .scene
                .as_ref()
                .map(|scene| scene.has_animations)
                .unwrap_or(false)
        {
            self.rebuild_scene();
        }

        Stamp::mark(&mut stamp, FramePhase::Rebuild);
        // U17/R28: цвет рамки по валидности действия (BLUE/RED).
        let outline = self.tag_outline().map(|tiles| {
            SelectionOutline::new(tiles, self.selection_color(self.pointed_tile()))
        });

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
        // `isOnGui` в Java тоже даёт POINTER (`updateCursor:657-658`).
        let cursor_on_gui = self.cursor_on_gui();
        let spell_mode = self.interaction_kind == InteractionKind::Spell;
        let base_kind = cursor_kind(
            self.hand_top().map(HandItemView::in_hand_cursor),
            pointed,
            self.tagging,
            cursor_on_gui || spell_mode,
        );
        let kind = if self.hud_state.options_visible {
            pause_cursor_kind(self.pause_control_under_pointer().is_some()
                || self.pause_slider_drag.is_some())
        } else if self.fullscreen_map.is_open() {
            CursorKind::Idle
        } else {
            reaction.map_or(base_kind, |(kind, _)| kind)
        };
        let cursor_time = reaction.map_or(t, |(_, started)| started.elapsed().as_secs_f32());
        // Автоскриншот без событий мыши: `pointer_position` ставит указатель
        // в центр окна (обычный запуск это не затрагивает).
        // Курсор скрыт при вселении (`setCursorVisible(false)` у Java) и
        // на свипе камеры (`Cinematic.onPlay`).
        let hide_cursor = self.possession_view.is_some()
            || matches!(self.trigger_camera, Some(TriggerCameraAnim::Path { .. }));
        let render_cursor_position = if hide_cursor {
            None
        } else {
            self.pointer_position().map(|p| [p.x, p.y])
        };
        // `Setting.USE_CURSORS`: свои курсоры DK2 из WAD; выключено —
        // обычный указатель системы (рисуем только встроенный POINTER).
        let cursor_kind = if self.settings_use_cursors {
            kind
        } else {
            CursorKind::Pointer
        };
        // Образ курсора копируется: кеш курсоров заимствован из self, а
        // render_frame берёт self мутабельно.
        let cursor_image = self
            .cursors
            .load_with_fallback(cursor_kind)
            .cloned();
        let cursor_draw = match (render_cursor_position, cursor_image.as_ref()) {
            (Some(position), Some(image)) => Some(CursorDraw {
                screen: [position[0] as f32, position[1] as f32],
                frame: cursor::frame_index(image.layout.frames, cursor_time),
                image,
            }),
            _ => None,
        };

        let hand_position = render_cursor_position.filter(|_| {
            !self.fullscreen_map.is_open()
                && !self.widescreen
                && !self.hud_state.options_visible
                && !self.console.is_open()
                && hand_view::held_model_visible(
                    self.settings_use_cursors,
                    reaction.is_some(),
                    cursor_on_gui,
                    spell_mode,
                    matches!(base_kind, CursorKind::HoldThing | CursorKind::HoldGold),
                )
        });
        let hand_position = hand_position.map(|[x, y]| [x as f32, y as f32]);
        self.update_held_creature_voice();
        let hand_overlay = self.held_item_overlay(hand_position);
        let hand_icons = hand_position.zip(self.world.as_ref()).map_or_else(Vec::new, |(cursor, world)| {
            hand_view::queue_icon_commands(cursor, self.hand_entries().iter().map(|entry| {
                entry.item.queue_icon(world, &self.kwd)
            }))
        });
        // R25: живая миникарта (`MinimapPanelState`): пересборка по throttle
        // 0.15 с / грязным тайлам, заливка в TextureCache до сборки HUD.
        self.update_live_minimap(dt, tiles_changed);
        // Оригинальный HUD собираем до заимствования `cursors`/`deformer`:
        // `hud_commands` берёт &mut self.
        // Открытая полная карта заменяет HUD (Java: экран EMPTY); строится до
        // заимствования `cursors` ниже.
        let mut ui_hud = if self.fullscreen_map.is_open() {
            Some(self.fullscreen_map_commands())
        } else if self.possession_view.is_some() {
            Some(self.possession_hud_commands().unwrap_or_default())
        } else {
            self.hud_commands()
        };
        // Put transient labels clear of the cursor quad and tool artwork.
        let (tool, spell, placement) = if let Some(window) = &self.window {
            let size = window.inner_size();
            let tool = self.cursor_icon_commands(size);
            let spell = self.spell_icon_commands();
            let placement = render_cursor_position.map(|[x, y]| {
                let anchor = [x as f32, y as f32];
                let bounds = cursor_image.as_ref().map_or(
                    [anchor[0], anchor[1], 28.0, 28.0],
                    |image| [
                        anchor[0] - image.layout.hotspot_x as f32,
                        anchor[1] - image.layout.hotspot_y as f32,
                        image.layout.frame_width as f32,
                        image.layout.frame_height as f32,
                    ],
                );
                let mut placement = CursorHintPlacement {
                    anchor, bounds, viewport: [size.width as f32, size.height as f32],
                };
                for command in tool.iter().chain(&spell).chain(&hand_icons) {
                    placement.include(command.rect);
                }
                if let Some(overlay) = &hand_overlay {
                    placement.include(overlay.screen_bounds());
                }
                placement
            });
            (tool, spell, placement)
        } else {
            (Vec::new(), Vec::new(), None)
        };
        let fog_hint = self.fog_hint_commands(dt, placement);
        let hint = self.hint_commands(dt, placement);
        if let Some(commands) = &mut ui_hud {
            commands.extend(tool);
            commands.extend(spell);
            commands.extend(hand_icons);
            commands.extend(fog_hint);
            commands.extend(hint);
        }
        self.apply_trigger_hud_overlays(&mut ui_hud);
        // Меню паузы (`optionsMenu`) и консоль читов поверх HUD
        // (Nifty-экраны в Java).
        if let Some(commands) = &mut ui_hud {
            let size = self.window.as_ref().map(|window| window.inner_size());
            if let Some(size) = size {
                let (width, height) = (size.width.max(1) as f32, size.height.max(1) as f32);
                commands.extend(self.pause_menu_commands(width, height));
                commands.extend(self.console_commands(width, height));
            }
        }
        // U22: та же деформация, что и у вершин мира; сам рендер вынесен
        // в render_frame (тот же путь у кадра итога игры).
        Stamp::mark(&mut stamp, FramePhase::Hud);
        let present = self.render_frame(ui_hud, outline, cursor_draw, hand_overlay.as_ref(), stamp.is_some());
        Stamp::finish_draw(&mut stamp, present);
        if let Some(r) = &self.renderer {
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
        if let Some(profile) = &mut self.profile { profile.finish(stamp); }
    }

    fn update_held_creature_voice(&mut self) {
        let entries = self.simulation.as_ref().map_or(&[][..], |sim| sim.hand_entries(LOCAL_PLAYER));
        self.hand_voice_deadlines.retain(|id, _| entries.iter().any(|entry| {
            matches!(&entry.item, HandItem::Creature(held) if held == id)
        }));
        // KeeperHandState updates logical controls even while its viewport
        // is hidden (e.g. when hovering over the HUD).
        let Some(HandItem::Creature(id)) = entries.first().map(|entry| &entry.item) else { return };
        let Some(creature) = self.world.as_ref().and_then(|world| world.creature(*id)) else { return };
        let Some(definition) = self.kwd.creatures.as_ref().and_then(|defs| defs.get(&creature.creature_id)) else { return };
        if definition.animation(ok_assets::kwd::creatures::animation_type::IN_HAND).is_none() {
            return;
        }
        let now = Instant::now();
        let deadline = self.hand_voice_deadlines.entry(*id).or_insert(now);
        if now >= *deadline {
            *deadline = now + std::time::Duration::from_secs(8);
            if let Some(audio) = &self.audio {
                if !definition.sound_category.is_empty() {
                    audio.play(&definition.sound_category, 0xC9, None);
                }
            }
        }
    }

    fn held_item_overlay(&mut self, cursor: Option<[f32; 2]>) -> Option<HandOverlay> {
        let key = match self.hand_entries().first() {
            Some(HandEntry { item: HandItem::Creature(id), .. }) => HeldClip::Creature(*id),
            Some(HandEntry { item: HandItem::Object(obj), serial }) =>
                HeldClip::Object { kind: obj.object_id, serial: *serial },
            None => { self.hand_animation = None; return None; }
        };
        let now = Instant::now();
        let started = match self.hand_animation {
            Some((previous, start)) if previous == key => start,
            _ => { self.hand_animation = Some((key, now)); now }
        };
        let cursor = cursor?;
        let (resource, repeat, unique) = match key {
            HeldClip::Creature(id) => {
                let world = self.world.as_ref()?;
                let model = HandViewModel::from_world(world, &self.kwd, id, cursor, LOCAL_PLAYER, 0)?;
                if model.model.name.is_empty() || matches!(model.model.data, ArtResourceData::None) { return None; }
                let def = self.kwd.creatures.as_ref()?.get(&world.creature(id)?.creature_id)?;
                (model.model, model.repeat, def.has_flag(creature_flag::IS_UNIQUE))
            }
            HeldClip::Object {kind, ..} => {
                // Java: ObjectViewControl.getInHandMesh, not its scene mesh.
                // No original gold object has an in-hand mesh; HOLD_GOLD and
                // the queue icon still render through their dedicated paths.
                (hand_view::held_object_resource(&self.kwd, kind)?.clone(), true, false)
            }
        };
        let mesh = creature_view::animated_resource_mesh(
            &resource, started.elapsed().as_secs_f64(), repeat, self.meshes.as_mut()?.get_mut(), true,
        )?;
        HandOverlay::from_mesh(cursor, mesh, unique)
    }

    /// Отрисовать кадр: сцена мира, контур выделения, рука-курсор и команды
    /// UI (`ui_hud`) поверх. Общий путь обычного кадра и кадра итога игры.
    fn render_frame(
        &mut self,
        ui_hud: Option<Vec<ok_ui::DrawCommand>>,
        outline: Option<SelectionOutline>,
        cursor_draw: Option<CursorDraw>,
        hand: Option<&HandOverlay>,
        measure: bool,
    ) -> std::time::Duration {
        if let Some(r) = self.renderer.as_mut() { r.profile_present = measure.then_some(std::time::Duration::ZERO); }
        if let Err(error) = self.draw_world_frame(ui_hud, outline, cursor_draw, hand) {
            log::error!("render_frame: {error}");
        }
        self.renderer.as_mut().and_then(|r| r.profile_present.take()).unwrap_or_default()
    }

    fn draw_world_frame(
        &mut self,
        ui_hud: Option<Vec<ok_ui::DrawCommand>>,
        outline: Option<SelectionOutline>,
        cursor_draw: Option<CursorDraw>,
        hand: Option<&HandOverlay>,
    ) -> Result<(), String> {
        // U22: та же деформация, что и у вершин мира.
        let deform = {
            let deformer = self.deformer.as_ref();
            move |point: [f32; 3]| deformer.map_or(point, |deformer| deformer.deform(point))
        };
        let render_cursor_position = if self.possession_view.is_some() || self.widescreen
            || matches!(self.trigger_camera, Some(TriggerCameraAnim::Path { .. })) {
            None
        } else {
            self.pointer_position().map(|p| [p.x, p.y])
        };
        let r = self.renderer.as_mut().ok_or("нет устройства Direct3D 9")?;
        let scene = self.scene.as_ref().ok_or("сцена уровня не создана")?;
        if scene.vertices.is_empty() {
            return Err("сцена уровня не содержит геометрии; проверьте файлы карты и Meshes.WAD".to_string());
        }
        r.set_hud_enabled(self.hud_assets.is_none() && !self.widescreen);
        r.tile_flash_bright = self.tile_flash_time >= FLASH_BLINK_TIME;
        if !r.scene_uploaded {
            r.upload_scene(scene)?;
        }
        // U22: контур по деформированному рельефу. Когда оригинальный
        // HUD загружен, его команды рисуются поверх мира и до курсора.
        if let (Some(commands), Some(ui_textures), Some(assets)) =
            (ui_hud.as_ref(), self.textures.as_ref(), self.hud_assets.as_ref())
        {
            r.render_frame_with_ui_deformed(
                &self.camera,
                scene,
                self.textures.as_ref(),
                [0.0, 0.0, 0.0, 1.0],
                outline,
                &deform,
                render_cursor_position,
                cursor_draw,
                commands,
                &assets.fonts,
                ui_textures,
                hand,
            )
        } else {
            r.render_frame_deformed(
                &self.camera,
                scene,
                self.textures.as_ref(),
                [0.0, 0.0, 0.0, 1.0],
                outline,
                &deform,
                render_cursor_position,
                cursor_draw,
                hand,
            )
        }
    }
}

fn resolve_torture_hover(
    hit: Option<HoverTarget>,
    device_tile: Option<TileIndex>,
    pointed_tile: Option<TileIndex>,
    mut victim_at: impl FnMut(TileIndex) -> Option<HoverTarget>,
) -> Option<HoverTarget> {
    if matches!(hit, Some(HoverTarget::Creature(_))) {
        return hit;
    }
    device_tile.and_then(&mut victim_at)
        .or_else(|| pointed_tile.filter(|point| Some(*point) != device_tile).and_then(victim_at))
        .or(hit)
}

fn map_point(world: &ok_game::World, (x, y): TileIndex) -> Option<(u16, u16)> {
    let (x, y) = (u16::try_from(x).ok()?, u16::try_from(y).ok()?);
    (x < world.width && y < world.height).then_some((x, y))
}

/// Пересечение луча с AABB (slab method). Возвращает параметр `t >= 0`.
///
/// Луч не обязан быть единичным: для сравнения ближайших попаданий важна
/// только одна и та же параметризация вдоль `direction`.
pub(crate) fn ray_aabb(
    origin: [f32; 3],
    direction: [f32; 3],
    min: [f32; 3],
    max: [f32; 3],
) -> Option<f32> {
    let mut t_min = 0.0f32;
    let mut t_max = f32::INFINITY;
    for axis in 0..3 {
        let o = origin[axis];
        let d = direction[axis];
        if d.abs() < 1e-8 {
            if o < min[axis] || o > max[axis] {
                return None;
            }
            continue;
        }
        let inv = 1.0 / d;
        let mut t1 = (min[axis] - o) * inv;
        let mut t2 = (max[axis] - o) * inv;
        if t1 > t2 {
            std::mem::swap(&mut t1, &mut t2);
        }
        t_min = t_min.max(t1);
        t_max = t_max.min(t2);
        if t_min > t_max {
            return None;
        }
    }
    (t_max >= 0.0).then_some(t_min)
}

/// Порт `SelectionHandler.getPointedPositionAtHeight`: пересечение луча
/// указателя с горизонтальной плоскостью `height`. `direction` не обязан
/// быть единичным (Java: `far - near`); при почти горизонтальном луче
/// возвращается `None` (Java оставляет прошлую точку).
fn point_ray_at_height(
    origin: [f32; 3],
    direction: [f32; 3],
    height: f32,
) -> Option<[f32; 3]> {
    if direction[1].abs() < 1e-5 {
        return None;
    }
    let t = (height - origin[1]) / direction[1];
    Some([
        origin[0] + direction[0] * t,
        height,
        origin[2] + direction[2] * t,
    ])
}

/// Тайл наведённой сущности (для приоритета жертвы пыток).
fn hover_target_tile(world: &ok_game::World, target: HoverTarget) -> Option<TileIndex> {
    let point = match target {
        HoverTarget::Creature(id) => world
            .creature(id)
            .and_then(|creature| ok_game::movement::position_tile(creature.pose.position)),
        HoverTarget::Object(id) => world.object(id).and_then(|object| {
            ok_game::movement::position_tile([object.position[0], object.position[2]])
        }),
        HoverTarget::StoredGold { tile, .. } => Some(tile),
        HoverTarget::Door(id) => world.door(id).map(|door| door.point),
        HoverTarget::Trap(index) => world.traps().get(index).and_then(|trap| trap.point),
    }?;
    Some((i32::from(point.0), i32::from(point.1)))
}

#[derive(Clone, Copy)]
struct CursorHintPlacement {
    anchor: [f32; 2],
    bounds: [f32; 4],
    viewport: [f32; 2],
}

impl CursorHintPlacement {
    fn include(&mut self, [x, y, width, height]: [f32; 4]) {
        let [left, top, w, h] = self.bounds;
        let min_x = left.min(x);
        let min_y = top.min(y);
        self.bounds = [
            min_x, min_y, (left + w).max(x + width) - min_x,
            (top + h).max(y + height) - min_y,
        ];
    }

    fn label_rect(self, width: f32, height: f32) -> Option<[f32; 4]> {
        const EDGE: f32 = 4.0;
        const GAP: f32 = 6.0;
        let [vw, vh] = self.viewport;
        let [left, top, w, h] = self.bounds;
        let width = width.min(vw - 2.0 * EDGE);
        if width <= 0.0 || height > vh - 2.0 * EDGE {
            return None;
        }
        let x = (self.anchor[0] + 12.0).clamp(EDGE, vw - width - EDGE);
        let y = (self.anchor[1] - height * 0.5).clamp(EDGE, vh - height - EDGE);
        let above = top - height - GAP;
        let below = top + h + GAP;
        let left_of = left - width - GAP;
        let right_of = left + w + GAP;
        if above >= EDGE && above + height <= vh - EDGE {
            Some([x, above, width, height])
        } else if below >= EDGE && below + height <= vh - EDGE {
            Some([x, below, width, height])
        } else if right_of >= EDGE && right_of + width <= vw - EDGE {
            Some([right_of, y, width, height])
        } else if left_of >= EDGE && left_of + width <= vw - EDGE {
            Some([left_of, y, width, height])
        } else {
            None
        }
    }
}

fn cursor_hint_draw(
    placement: CursorHintPlacement, value: &str, max_width: f32, color: u32,
) -> Vec<ok_ui::DrawCommand> {
    const GLYPH_BUDGET: f32 = 9.0;
    let count = value.chars().count();
    if count == 0 {
        return Vec::new();
    }
    let Some(rect) = placement.label_rect((count as f32 * GLYPH_BUDGET + 10.0).min(max_width), 20.0)
    else {
        return Vec::new();
    };
    let capacity = ((rect[2] - 10.0) / GLYPH_BUDGET).max(0.0) as usize;
    let text = if count <= capacity {
        value.to_owned()
    } else if capacity > 3 {
        value.chars().take(capacity - 3).chain("...".chars()).collect()
    } else {
        return Vec::new();
    };
    vec![
        ok_ui::DrawCommand { rect, kind: ok_ui::DrawKind::Solid { color: 0xD018_0F08 } },
        ok_ui::DrawCommand {
            rect: [rect[0] + 5.0, rect[1] + 2.0, rect[2] - 10.0, rect[3] - 4.0],
            kind: ok_ui::DrawKind::Text {
                text, font: "Ingame10".into(), size: 10, color,
                halign: ok_ui::HAlign::Left, valign: ok_ui::VAlign::Center,
            },
        },
    ]
}

/// Состояние тайла под указателем, доступное в порте.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct PointedCursorState {
    taggable: bool,
    own_interactive: bool,
    /// Наведённая сущность (`interactiveControl`), U13.
    hovered: Option<HoverTarget>,
}

/// Clear tool state together with the HUD selection and the drag.
fn reset_tool_selection(
    mode: &mut InteractionKind,
    item: &mut i32,
    selected: &mut Option<HudAction>,
    drag: &mut TagDrag,
    tagging: &mut bool,
) {
    *mode = InteractionKind::None;
    *item = 0;
    *selected = None;
    drag.cancel();
    *tagging = false;
}

/// Java PlayerInteractionState.updateCursor priority after one-shot reactions.
fn cursor_kind(
    hand_cursor: Option<CursorKind>,
    pointed: PointedCursorState,
    tagging: bool,
    gui_or_spell: bool,
) -> CursorKind {
    if gui_or_spell || (pointed.own_interactive && !pointed.taggable) {
        CursorKind::Pointer
    } else if pointed.taggable {
        if tagging {
            CursorKind::HoldPickaxeTagging
        } else {
            CursorKind::HoldPickaxe
        }
    } else {
        hand_cursor.unwrap_or(CursorKind::Idle)
    }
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



/// Запуск сцены мира.
#[cfg(windows)]
pub fn run(
    kwd: Arc<KwdFile>,
    dk2_root: std::path::PathBuf,
    shot: Option<(String, f32)>,
    look: Option<[f32; 2]>,
    zoom: Option<f32>,
) -> Result<u8, String> {
    let event_loop = EventLoop::new().map_err(|error| format!("Не удалось запустить обработчик игрового окна: {error}"))?;
    let cursors = CursorManager::new(&dk2_root);
    let effects = EffectSystem::new(EffectCatalog::from_kwd(&kwd));
    // Настройки пользователя из `~/.OpenKeeper/openkeeper.properties`:
    // в Java `Settings` читается в каждом обработчике ввода и при звуке.
    let progress = crate::menu::load_progress();
    let settings = crate::menu::MenuSettings::load(&progress);
    let mut app = App {
        kwd,
        dk2_root,
        textures: None,
        hud_assets: None,
        hud_state: HudUiState::default(),
        minimap: None,
        minimap_view: None,
        minimap_failed: false,
        minimap_drag: false,
        meshes: None,
        shot,
        look,
        zoom,
        renderer: None,
        window: None,
        audio: None,
        scene: None,
        static_scene: StaticSceneStamp::default(),
        torch_layout: torch::TorchLayout::default(),
        static_phase: (false, false),
        camera: PlayerCamera::new(CameraPreset::default(), [1.0, 1.0]),
        camera_settings: CameraSettings {
            mouse_sensitivity: settings.mouse_sensitivity,
            mouse_invert: settings.mouse_invert,
            scroll_speed: settings.scroll_speed,
        },
        settings_volumes: settings.volumes(),
        settings_use_cursors: settings.use_cursors,
        pending_output: settings.output,
        pending_display: settings.display,
        menu_settings: settings,
        view_keys: ViewKeyBindings::load(&progress),
        pressed: HashSet::new(),
        cursor: None,
        fullscreen_map: ok_game::fullscreen_map::FullscreenMapState::default(),
        cursors,
        tag_drag: TagDrag::default(),
        tagging: false,
        pending_tagged: PendingTaggedTiles::default(),
        middle_drag: false,
        reaction: None,
        hand_animation: None,
        start: Instant::now(),
        shot_taken: false,
        last_frame: Instant::now(),
        profile: std::env::var_os("OK_PROFILE").is_some().then(FrameProfile::new),
        world: None,
        simulation: None,
        creature_views: CreatureViews::default(),
        ambient: AmbientGrid::default(),
        static_lights: LightField::default(),
        baked_lights: LightField::default(),
        static_relight: StaticRelight::default(),
        cursor_light_in_scene: false,
        anim_time: 0.0,
        shot_subtick: 0.0,
        heart_visibility: HeartConstructionView::default(),
        effects,
        shot_trails: HashMap::new(),
        deformer: None,
        light_cache: StaticLightCache::default(),
        // `PlayerMapViewState:191`: потолок скрыт до вселения.
        ceiling_visible: false,
        ceiling_batches: Vec::new(),
        interaction_kind: InteractionKind::None,
        interaction_item: 0,
        startup_error: None,
        result_publication: ResultPublication {
            path: std::env::var_os("OPENKEEPER_RESULT_FILE").map(std::path::PathBuf::from),
            ..ResultPublication::default()
        },
        next_result_retry: Instant::now(),
        end_game: None,
        game_sounds: GameSoundPlayer::default(),
        activity_sound: crate::activity_sound::ActivitySound::default(),
        trigger_camera: None,
        script_camera_controls: Vec::new(),
        widescreen: false,
        flashing_buttons: HashMap::new(),
        flash_blink_time: 0.0,
        tile_flash_time: 0.0,
        message_blink_started_ms: 0,
        possession_view: None,
        possession_target: None,
        possession_action: PossessionAction::default(),
        possession_flight: None,
        possession_mouse_captured: false,
        possession_keys: [
            ("CameraUp", KeyCode::KeyW), ("CameraDown", KeyCode::KeyS),
            ("CameraLeft", KeyCode::KeyA), ("CameraRight", KeyCode::KeyD),
            ("PossessedRun", KeyCode::ShiftLeft), ("PossessedCreep", KeyCode::ControlLeft),
        ].map(|(property, fallback)| configured_key(&progress, property, fallback)),
        hud_hidden: false,
        hand_voice_deadlines: HashMap::new(),
        possession_last_position: [0.0, 0.0],
        level_texts: LevelTexts::default(),
        mentor_texts: LevelTexts::default(),
        narration: NarrationQueue::default(),
        objectives: Vec::new(),
        main_texts: MainTexts::new(HashMap::new()),
        hovered_hint: false,
        disco_view: DiscoView::new(),
        light_state: LightState::default(),
        music_level: ok_audio::music::MusicLevel::new(),
        hud_creature_selection: std::collections::HashMap::new(),
        battle_index: 0,
        ambience: None,
        ambience_scan: None,
        last_dt: 0.0,
        workshop_cycler: WorkshopCameraCycler::default(),
        pause_menu: PauseMenu::default(),
        pause_slider_drag: None,
        quit_requested: false,
        fog_hint_elapsed: 0.0,
        last_trough_splash: f64::NEG_INFINITY,
        hint_target: None,
        hint_elapsed: 0.0,
        tile_effects: None,
        debug: std::env::var_os("OK_DEBUG").is_some(),
        console: ok_game::cheat_console::ConsoleState::default(),
        cheat_typing: ok_game::cheat_console::CheatTyping::default(),
        cheat_mode: false,
        applied_music_factor: 1.0,
        system_messages: Vec::new(),
        message_box: None,
        cinematic_text: String::new(),
    };
    let event_result = event_loop.run_app(&mut app);
    if let Some(error) = app.startup_error {
        return Err(error);
    }
    // Даже при недоступной TEMP родитель узнает уже достигнутый итог.
    if let Some(code) = app.result_publication.unpublished_exit_code() {
        return Ok(code);
    }
    event_result.map(|()| 0).map_err(|error| format!("Ошибка игрового окна: {error}"))
}

#[cfg(test)]
mod tests {
    #[test]
    fn authored_thunderbolt_is_unlit_and_rises_three_tiles() {
        let mut groups = Vec::new();
        let basis = [4.0, 2.0, 7.0];
        append_thunderbolt(&mut groups, &mut HashMap::new(), basis, 0.0, [2.0, 5.0, 10.0]);
        assert_eq!(groups.len(), 1);
        assert!(groups[0].unlit && groups[0].alpha_additive);
        let points = &groups[0].vertices;
        assert_eq!(points.len(), 2 * 12 * 2 * 6);
        assert!(points.iter().any(|v| v.y == 5.0));
        assert!(points.iter().any(|v| v.y == 2.0 && v.x == 4.0 && v.z == 7.0));
        assert!(points.iter().filter(|v| v.y == 5.0).all(|v| v.color & 0xFF_FFFF == 0));
    }

    fn child_art(kind: ArtResourceType, data: ArtResourceData) -> ok_assets::kwd::art::ArtResource {
        ok_assets::kwd::art::ArtResource {
            name: "effect-mesh".into(), flags: 0, type_raw: kind as u8, r#type: Some(kind),
            sometimes_one: 0, start_af: None, end_af: None, unknown_n: None, data,
        }
    }

    fn child_effects(art: ok_assets::kwd::art::ArtResource) -> EffectSystem {
        use ok_assets::kwd::catalog2::{effect_flag, Effect, EffectElement};
        let mut catalog = EffectCatalog::new();
        catalog.insert_effect(Effect {
            effect_id: 1, generation_type: 1, flags: effect_flag::GENERATE_EFFECT_ELEMENTS,
            generate_ids: vec![2], elements_per_turn: 1, min_hp: 40, max_hp: 40,
            ..Effect::default()
        });
        catalog.insert_element(EffectElement {
            effect_element_id: 2, min_hp: 40, max_hp: 40, min_scale: 0.5, max_scale: 0.5,
            art_resource: Some(art), ..EffectElement::default()
        });
        let mut effects = EffectSystem::new(catalog);
        effects.spawn(1, [4.0, 2.0, 7.0], 3, false).unwrap();
        effects
    }

    #[test]
    fn procedural_child_thunderbolt_draws_without_an_archive_mesh() {
        let art = child_art(ArtResourceType::ProceduralMesh,
            ArtResourceData::ProceduralMesh { id: 2, unknown: [0; 2] });
        let effects = child_effects(art);
        assert_eq!(effects.render_data().len(), 1);
        let mut groups = Vec::new();
        append_effect_particles(&mut groups, &mut HashMap::new(), &effects,
            None, None, [2.0, 5.0, 10.0]);
        assert_eq!(groups.len(), 1);
        assert!(groups[0].unlit && groups[0].alpha_additive);
        assert!(groups[0].vertices.iter().any(|v| v.y == 3.5));
        let unsupported = child_effects(child_art(ArtResourceType::ProceduralMesh,
            ArtResourceData::ProceduralMesh { id: 3, unknown: [0; 2] }));
        groups.clear();
        append_effect_particles(&mut groups, &mut HashMap::new(), &unsupported,
            None, None, [2.0, 5.0, 10.0]);
        assert!(groups.is_empty());
    }

    #[test]
    fn moving_mesh_child_uses_its_own_wall_time_since_emission() {
        let art = child_art(ArtResourceType::AnimatingMesh,
            ArtResourceData::AnimatingMesh { frames: 90, fps: 5, start_dist: 0, end_dist: 0 });
        let mut effects = child_effects(art.clone());
        assert_eq!(effects.render_data()[0].age, 0.0);
        assert_eq!(effect_particle_mesh_visual(Some(&art), None),
            Some(EffectParticleMeshVisual::Kmf { name: "effect-mesh" }));
        effects.update_with_mesh_clips(0.10, |name| {
            assert_eq!(name, "effect-mesh");
            std::sync::Arc::from([4u32])
        });
        let snapshot = effects.render_data();
        assert_eq!(snapshot[0].mesh_poses, [(4, 2)]);
        effects.update_with_mesh_clips(0.015, |_| panic!("must not resolve the same particle twice"));
        assert_eq!(effects.render_data()[0].mesh_poses, [(4, 3)]); // crossing is sampled
        effects.update_with_mesh_clips(0.015, |_| panic!("unnecessary re-read"));
        assert_eq!(effects.render_data()[0].mesh_poses, [(4, 0)]); // next update restarts
        assert_eq!(snapshot[0].age, 0.10);
        assert_eq!(effect_particle_mesh_visual(Some(&art), Some("exported-piece")),
            Some(EffectParticleMeshVisual::Kmf { name: "exported-piece" }));
        let mesh = child_art(ArtResourceType::Mesh, ArtResourceData::Mesh { scale: 1.0, frames: 0, unknown: 0 });
        assert_eq!(effect_particle_mesh_visual(Some(&mesh), None),
            Some(EffectParticleMeshVisual::Kmf { name: "effect-mesh" }));
    }

    #[test]
    fn possessed_creature_light_neutralises_and_restores_the_owners_tint() {
        use ok_assets::kwd::{BridgeTerrainType, GameMap, LevelInfo, Tile};
        use ok_assets::kwd::creatures::Creature;
        use ok_assets::kwd::terrain::Terrain;
        use ok_assets::kwd::things::{CreatureThing, KeeperCreature};
        let mut light = Light::default();
        light.color.red = 32;
        light.color.green = 180;
        light.color.blue = 90;
        light.radius = 8.0;
        light.flags = light_flag::PLAYER_COLOURED;
        let kwd = KwdFile {
            level: Some(LevelInfo { ticks_per_sec: 30, ..LevelInfo::default() }),
            map: Some(GameMap { width: 2, height: 2, tiles: vec![
                Tile { terrain_id: 1, player_id: LOCAL_PLAYER, bridge: BridgeTerrainType::None, unknown: 0 };
                4] }),
            terrain_tiles: Some([(1, Terrain { terrain_id: 1, ..Terrain::default() })].into()),
            creatures: Some([(1, Creature { creature_id: 1, light, ..Creature::default() })].into()),
            things: Some(vec![Thing::KeeperCreature(KeeperCreature {
                player_id: LOCAL_PLAYER,
                base: CreatureThing { creature_id: 1, level: 1, initial_health: 100,
                    ..CreatureThing::default() },
                ..KeeperCreature::default()
            })]),
            ..KwdFile::default()
        };
        let mut world = ok_game::World::new(&kwd, &[LOCAL_PLAYER]).unwrap();
        let id = world.creatures().next().unwrap().0;
        let mut state = LightState::default();
        let lit = collect_entity_lights(&world, &kwd, &mut state, false);
        assert_eq!(lit.len(), 1);
        assert!(world.set_possessed_movement(id, [0.0; 2], 0.0, 0.0));
        world.keeper_mut(LOCAL_PLAYER).unwrap().set_possession(true);
        let hidden = collect_entity_lights(&world, &kwd, &mut state, false);
        assert_eq!(hidden.len(), 1);
        assert_ne!(lit[0].color, hidden[0].color);
        assert!(hidden[0].color[1] > hidden[0].color[0]);
        assert_eq!(hidden[0].radius, thing_light_radius(&light, false));
        assert!(world.clear_possessed_movement(id));
        world.keeper_mut(LOCAL_PLAYER).unwrap().set_possession(false);
        let restored = collect_entity_lights(&world, &kwd, &mut state, false);
        assert_eq!(restored[0].color, lit[0].color);
        assert_eq!(restored[0].radius, lit[0].radius);
    }

    #[test]
    fn active_light_only_effect_illuminates_during_its_lifetime() {
        use ok_assets::kwd::catalog2::Effect;
        let mut catalog = EffectCatalog::new();
        let mut effect = Effect { effect_id: 10, min_hp: 20, max_hp: 20, ..Effect::default() };
        effect.light.color.red = 255;
        effect.light.radius = 2.0;
        catalog.insert_effect(effect);
        let mut effects = EffectSystem::new(catalog);
        let mut state = LightState::default();
        effects.spawn(10, [1.0, 2.0, 3.0], 3, false).unwrap();
        let active = collect_effect_lights(&effects, &mut state);
        assert_eq!(active.len(), 1);
        assert_eq!(active[0].position, [1.0, 2.0, 3.0]);
        assert_eq!(active[0].color[0], 1.0);
        effects.update(1.01);
        assert!(collect_effect_lights(&effects, &mut state).is_empty());
        assert!(state.effects.is_empty());
    }

    #[test]
    fn effect_art_frame_phase_wraps_or_stays_on_last_frame() {
        assert_eq!(effect_animation_frame(4, 0.0, 0, true), 0);
        assert_eq!(effect_animation_frame(4, 0.10, 0, true), 2);
        assert_eq!(effect_animation_frame(4, 0.20, 0, true), 0);
        assert_eq!(effect_animation_frame(4, 0.20, 0, false), 3);
    }

    #[test]
    fn flat_particle_stays_in_world_plane_and_takes_precedence() {
        let billboard = ([1.0, 0.0, 0.0], [0.0, 1.0, 0.0]);
        let flat = particle_axes(billboard, true, true, [0.0, 1.0, 0.0], 0.4);
        assert_eq!((flat.0[1], flat.1[1]), (0.0, 0.0));
        let oriented = particle_axes(billboard, false, true, [2.0, 0.0, 0.0], 0.4);
        assert_eq!(oriented.1, [1.0, 0.0, 0.0]);
        let still = particle_axes(billboard, false, true, [0.0; 3], 0.0);
        assert_eq!(still, billboard);
    }

    #[test]
    fn possession_keeps_absolute_roll_and_uses_short_frustum() {
        let mut camera = PlayerCamera::new(CameraPreset::default(), [30.0, 30.0]);
        assert_eq!(camera.clip_planes(), (0.1, 100.0));
        let (_, level_up, _) = possession_axes(0.4, 0.2);
        apply_possession_orientation(&mut camera, 0.4, 0.2, 0.1);
        let rolled_up = camera.up;
        assert_ne!(rolled_up, level_up);
        apply_possession_orientation(&mut camera, 0.4, 0.2, 0.1);
        assert_eq!(camera.up, rolled_up);
        assert_eq!(camera.clip_planes(), (0.01, 15.0));
        assert!((camera.fov().to_degrees() - 45.0).abs() < 1e-5);
        camera.initialize();
        assert_eq!(camera.clip_planes(), (0.1, 100.0));
    }

    #[test]
    fn projectile_model_visibility_uses_authoritative_tile() {
        use ok_assets::kwd::{BridgeTerrainType, GameMap, LevelInfo, Tile};
        let kwd = KwdFile {
            level: Some(LevelInfo::default()),
            map: Some(GameMap { width: 3, height: 3, tiles: vec![Tile {
                terrain_id: 1, player_id: 2, bridge: BridgeTerrainType::None, unknown: 0,
            }; 9] }),
            terrain_tiles: Some([(1, ok_assets::kwd::terrain::Terrain {
                terrain_id: 1, ..Default::default()
            })].into_iter().collect()),
            ..KwdFile::default()
        };
        let mut world = ok_game::World::new(&kwd, &[LOCAL_PLAYER]).unwrap();
        assert!(shot_visible(&world, [1.0, 10.0, 1.0]));
        assert!(!shot_visible(&world, [-1.0, 10.0, 1.0]));
        world.enable_fog_of_war(&kwd, LOCAL_PLAYER);
        assert!(!shot_visible(&world, [1.0, 10.0, 1.0]));
        world.fog_of_war_mut().unwrap().reveal_script_tiles(&[(1, 1)], true);
        assert!(shot_visible(&world, [1.0, 10.0, 1.0]));
        assert!(!shot_visible(&world, [1.5, 10.0, 1.0]));
    }

    #[test]
    fn static_scene_moves_vertex_allocation_into_live_frame_without_cloning() {
        let mut stamp = StaticSceneStamp::default();
        let vertex = Vertex { x: 0.0, y: 0.0, z: 0.0, color: 0xffffffff, u: 0.0, v: 0.0 };
        let scene = Scene { vertices: vec![vertex; 64], batches: vec![], has_animations: false, static_vertex_count: 64 };
        let address = scene.vertices.as_ptr();
        let mut live = None;
        stamp.install(scene, &mut live);
        let live = live.unwrap();
        assert_eq!(address, live.vertices.as_ptr());
        assert_eq!(live.static_vertex_count, 64);
        assert_eq!(stamp.flashes, Some(false));
        stamp.invalidate();
        assert_eq!(stamp.flashes, None);
    }

    #[test]
    fn cursor_hints_stay_on_screen_without_overlapping_hand_or_tool() {
        for position in [[3.0, 3.0], [1022.0, 4.0], [4.0, 765.0],
            [1021.0, 767.0], [510.0, 384.0]]
        {
            let mut placement = CursorHintPlacement {
                anchor: position, bounds: [position[0] - 10.0, position[1] - 14.0, 96.0, 64.0],
                viewport: [1024.0, 768.0],
            };
            placement.include([position[0] + 90.0, position[1], 32.0, 32.0]);
            let commands = cursor_hint_draw(placement, "Туман войны", 250.0, 0xFFFF_FFFF);
            assert_eq!(commands.len(), 2);
            let [x, y, w, h] = commands[0].rect;
            let [cx, cy, cw, ch] = placement.bounds;
            assert!(x >= 0.0 && y >= 0.0 && x + w <= 1024.0 && y + h <= 768.0);
            assert!(x + w <= cx || cx + cw <= x || y + h <= cy || cy + ch <= y);
        }
    }

    #[test]
    fn skipping_scripted_camera_restores_pose_and_hides_cinematic_bars() {
        let mut camera = PlayerCamera::new(CameraPreset::default(), [61.0, 61.0]);
        camera.set_look_at([20.0, 20.0]);
        let restored = camera.clone();
        let mut active = Some(TriggerCameraAnim::Path {
            rail: Default::default(), points: Vec::new(), elapsed: 0.5, stored: restored.clone(),
        });
        let mut widescreen = true;
        camera.set_look_at([30.0, 30.0]);
        assert_ne!(camera.eye, restored.eye);
        assert!(skip_trigger_cinematic(&mut active, &mut camera, &mut widescreen));
        assert!(active.is_none());
        assert!(!widescreen);
        assert_eq!(camera.eye, restored.eye);
        assert_eq!(camera.dir, restored.dir);
        assert_eq!(camera.fov(), restored.fov());
        assert!(!skip_trigger_cinematic(&mut active, &mut camera, &mut widescreen));
    }

    #[test]
    fn scripted_pan_and_rotate_run_together_at_java_speed() {
        let mut camera = PlayerCamera::new(CameraPreset::default(), [61.0, 61.0]);
        camera.set_look_at([30., 30.]);
        let from = camera.look_at_point();
        let yaw = camera.current_yaw();
        let to = [35., 35.];
        let mut controls = vec![
            ScriptCameraControl::Pan { from, to, tick: 0.0 },
            ScriptCameraControl::Rotate { radians_per_second: 90_f32.to_radians(), remaining: 2.0 },
        ];

        // Java initializes a pan at t=0 and integrates rotation as angle * dt.
        update_script_camera_controls(&mut controls, &mut camera, 0.25);
        assert!((camera.look_at_point()[0] - from[0]).abs() < 0.001);
        update_script_camera_controls(&mut controls, &mut camera, 0.25);
        let x = camera.look_at_point()[0];
        assert!(x > from[0] && x < to[0], "pan must move smoothly");
        for _ in 0..6 {
            update_script_camera_controls(&mut controls, &mut camera, 0.25);
        }
        let delta = (camera.current_yaw() - yaw).cos();
        assert!((delta + 1.0).abs() < 0.001, "90°/s over 2s must rotate 180°");
        assert!(camera.look_at_point()[0] > from[0] + 1.0, "rotation did not replace the pan");
        update_script_camera_controls(&mut controls, &mut camera, 0.25);
        assert!(controls.is_empty());
    }

    #[test]
    fn space_skips_missing_path_fallback_but_leaves_ordinary_pan_intact() {
        let mut camera = PlayerCamera::new(CameraPreset::default(), [61.0, 61.0]);
        let mut widescreen = false;
        let from = camera.look_at_point();
        let to = [20.0, 20.0];
        let pan = |cinematic_fallback| TriggerCameraAnim::Pan {
            from, to, tick: 0.0, transition: true, cinematic_fallback,
        };
        let mut active = Some(pan(false));
        let eye = camera.eye;
        assert!(!skip_trigger_cinematic(&mut active, &mut camera, &mut widescreen));
        assert!(matches!(active, Some(TriggerCameraAnim::Pan { cinematic_fallback: false, .. })));
        assert_eq!(camera.eye, eye);
        active = Some(pan(true));
        widescreen = true;
        assert!(skip_trigger_cinematic(&mut active, &mut camera, &mut widescreen));
        assert!(active.is_none());
        assert!(!widescreen);
        let actual = camera.look_at_point();
        assert!(actual.iter().zip(to).all(|(a, b)| (a - b).abs() < 1e-4));
    }

    #[test]
    fn animated_effect_stops_at_first_missing_texture() {
        let cache = super::TextureCache::empty();
        for name in ["mist0", "mist1", "mist3", "static"] {
            cache.put(name, 1, 1, vec![0xffffffff]);
        }
        assert_eq!(super::effect_frames(&cache, "mist", true), ["mist0", "mist1"]);
        assert_eq!(super::effect_frames(&cache, "static", false), ["static"]);
        assert!(super::effect_frames(&cache, "absent", true).is_empty());
    }
    use super::*;

    #[test]
    fn moving_light_recolors_static_mesh_and_removes_the_old_light() {
        let ambient = AmbientGrid::default();
        let base = LightField::default();
        let mut scene = Scene {
            vertices: [0.0, 10.0].map(|x| Vertex {
                x, y: 0.0, z: 0.0, color: 0xff00_0000, u: 0.0, v: 0.0,
            }).into(),
            batches: vec![SceneBatch { count: 2, ..test_batch([0.0, 0.0, 0.0], false) }],
            has_animations: false,
            static_vertex_count: 2,
        };
        let light = |x| LightField::new(vec![LightSource {
            position: [x, 0.0, 0.0], color: [1.0, 0.0, 0.0], intensity: 1.0,
            radius: 1.0, flags: 0,
        }]);
        let mut relight = StaticRelight::new(&scene);
        assert_eq!(relight.update(&mut scene, &ambient, &base, light(0.0)), Some(0..1));
        assert_ne!(scene.vertices[0].color, 0xff00_0000);
        assert_eq!(relight.update(&mut scene, &ambient, &base, light(0.0)), None);
        assert_eq!(relight.update(&mut scene, &ambient, &base, light(10.0)), Some(0..2));
        assert_eq!(scene.vertices[0].color, 0xff00_0000);
        assert_ne!(scene.vertices[1].color, 0xff00_0000);
        assert_eq!(relight.update(&mut scene, &ambient, &base, LightField::default()), Some(1..2));
        assert_eq!(scene.vertices[1].color, 0xff00_0000);
        assert_eq!(relight.update(&mut scene, &ambient, &base, LightField::default()), None);
    }

    #[test]
    fn local_relight_sparse_cells_match_full_recalculation() {
        let ambient = AmbientGrid::default();
        let base = LightField::default();
        let mut scene = Scene {
            vertices: (0..512).map(|i| Vertex {
                x: i as f32, y: 0.0, z: 0.0, color: 0xff00_0000, u: 0.0, v: 0.0,
            }).collect(),
            batches: vec![SceneBatch { count: 512, ..test_batch([0.0, 0.0, 0.0], false) }],
            has_animations: false,
            static_vertex_count: 512,
        };
        let mut relight = StaticRelight::new(&scene);
        for position in [Some(5.0), Some(19.0), Some(19.0), None] {
            let dynamic = LightField::new(position.into_iter().map(|x| LightSource {
                position: [x, 0.0, 0.0], color: [1.0, 0.2, 0.0], intensity: 1.0,
                radius: 2.0, flags: 0,
            }).collect());
            assert!(relight.previous.grid.len() + dynamic.grid.len() < relight.cells.len());
            let mut full = scene.vertices.clone();
            apply_lighting_slice(&mut full, &[&base, &dynamic], &ambient);
            relight.update(&mut scene, &ambient, &base, dynamic);
            assert!(scene.vertices.iter().zip(full).all(|(a,b)| a.color == b.color));
        }
    }

    #[test]
    fn claim_scan_gamma_only_dims_green_and_blue_channels() {
        assert_eq!(claim_scan_light_color([200, 80, 35], true), [200.0 / 255.0, 32.0 / 255.0, 14.0 / 255.0]);
        assert_eq!(claim_scan_light_color([200, 80, 35], false), [200.0 / 255.0, 80.0 / 255.0, 35.0 / 255.0]);
    }

    #[test]
    fn stored_gold_meshes_follow_deposits_in_the_heart_and_treasury() {
        use ok_assets::kwd::catalog::{Room, TileConstruction};
        use ok_assets::kwd::terrain::Terrain;
        use ok_assets::kwd::variables::MiscVariable;
        use ok_assets::kwd::{BridgeTerrainType, GameMap, LevelInfo, Tile};

        const GROUND: u8 = 1;
        const HEART: u8 = 5;
        const TREASURY: u8 = 7;
        let terrain = |terrain_id, flags| Terrain {
            terrain_id,
            flags,
            ..Terrain::default()
        };
        let heart = Room {
            room_id: 5, terrain_id: HEART, name: "Dungeon Heart".into(),
            tile_construction: TileConstruction::FiveByFiveRotated,
            ..Room::default()
        };
        let treasury = Room {
            room_id: 1, terrain_id: TREASURY, name: "Treasury".into(),
            tile_construction: TileConstruction::Normal,
            ..Room::default()
        };
        let mut kwd = KwdFile {
            level: Some(LevelInfo { ticks_per_sec: 30, ..LevelInfo::default() }),
            map: Some(GameMap {
                width: 10,
                height: 7,
                tiles: (0..7).flat_map(|y| (0..10).map(move |x| Tile {
                    terrain_id: if (1..=5).contains(&x) && (1..=5).contains(&y) {
                        HEART
                    } else if (7..=8).contains(&x) && y == 3 {
                        TREASURY
                    } else {
                        GROUND
                    },
                    player_id: LOCAL_PLAYER,
                    bridge: BridgeTerrainType::None,
                    unknown: 0,
                })).collect(),
            }),
            terrain_tiles: Some([
                (GROUND, terrain(GROUND, terrain_flag::OWNABLE)),
                (HEART, terrain(HEART, terrain_flag::OWNABLE | terrain_flag::ROOM)),
                (TREASURY, terrain(TREASURY, terrain_flag::OWNABLE | terrain_flag::ROOM)),
            ].into()),
            rooms: Some([(5, heart.clone()), (1, treasury.clone())].into()),
            rooms_by_terrain_id: Some([(HEART, heart), (TREASURY, treasury)].into()),
            ..KwdFile::default()
        };
        for (variable, value) in [
            (MiscType::MaxGoldPerDungeonHeartTile, 300.0),
            (MiscType::MaxGoldPerTreasuryTile, 1200.0),
        ] {
            let variable_id = variable.value();
            kwd.vars.variables.insert(variable_id, MiscVariable {
                variable_id, value, ..MiscVariable::default()
            });
        }
        let art = |name: &str| ArtResource {
            name: name.into(), flags: 0, type_raw: 0, r#type: None,
            sometimes_one: 0, start_af: None, end_af: None, unknown_n: None,
            data: ArtResourceData::None,
        };
        let definition = GameObject {
            object_id: STORED_GOLD_OBJECT_ID,
            flags: object_flag::OBJECT_TYPE_GOLD,
            mesh_resource: Some(art("full")),
            additional_resources: vec![art("small"), art("medium")],
            ..GameObject::default()
        };
        let mut world = ok_game::World::new(&kwd, &[LOCAL_PLAYER]).unwrap();
        assert_eq!(stored_gold_visuals(&world, &definition).count(), 0);
        assert_eq!(world.add_gold(&kwd, LOCAL_PLAYER, Some((1, 1)), 99), 0);
        assert_eq!(world.add_gold(&kwd, LOCAL_PLAYER, Some((7, 3)), 300), 0);

        let visuals: Vec<_> = stored_gold_visuals(&world, &definition).collect();
        assert_eq!(visuals.len(), 2);
        let heart = visuals.iter().find(|pile| pile.position == [1.0, FLOOR_HEIGHT, 1.0]).unwrap();
        let treasury = visuals.iter().find(|pile| pile.position == [7.0, FLOOR_HEIGHT, 3.0]).unwrap();
        assert_eq!((heart.resource.name.as_str(), treasury.resource.name.as_str()), ("small", "small"));
        let yaw = heart.rotation;
        let heart_mesh = |world: &ok_game::World| {
            let pile = stored_gold_visuals(world, &definition)
                .find(|pile| pile.position == [1.0, FLOOR_HEIGHT, 1.0]).unwrap();
            assert_eq!(pile.rotation, yaw);
            pile.resource.name.clone()
        };
        assert_eq!(world.add_gold(&kwd, LOCAL_PLAYER, Some((1, 1)), 1), 0);
        assert_eq!(heart_mesh(&world), "medium");
        assert_eq!(world.add_gold(&kwd, LOCAL_PLAYER, Some((1, 1)), 100), 0);
        assert_eq!(heart_mesh(&world), "full");
        assert_eq!(world.substract_gold(500, LOCAL_PLAYER), 0);
        assert_eq!(stored_gold_visuals(&world, &definition).count(), 0);
    }

    #[test]
    fn trap_mesh_respects_authored_rate_and_non_looping_or_blueprint_state() {
        use ok_assets::kwd::art::ArtResource;
        let mut resource = ArtResource {
            name: "test".into(), flags: 0, type_raw: 0, r#type: None,
            sometimes_one: 0, start_af: None, end_af: None, unknown_n: None,
            data: ArtResourceData::AnimatingMesh { frames: 8, fps: 4, start_dist: 0, end_dist: 0 },
        };
        assert_eq!(trap_mesh_frame(&resource, 2.5, false), Some(2.0));
        resource.flags |= art_resource_flag::DOESNT_LOOP;
        assert_eq!(trap_mesh_frame(&resource, 2.5, false), Some(7.0));
        assert_eq!(trap_mesh_frame(&resource, 2.5, true), Some(0.0));
    }

    #[test]
    fn torture_hover_can_resolve_victim_when_no_model_is_hit() {
        // Sentinel: the actual world lookup wraps the tortured creature ID.
        let found = HoverTarget::Trap(7);
        let lookup = |point| (point == (3, 4)).then_some(found);
        assert_eq!(resolve_torture_hover(None, None, Some((3, 4)), lookup), Some(found));
        assert_eq!(resolve_torture_hover(None, None, Some((4, 3)), lookup), None);
        assert_eq!(resolve_torture_hover(None, Some((3, 4)), Some((4, 3)), lookup), Some(found));
    }

    #[test]
    fn end_game_only_space_leaves_and_escape_or_left_ctrl_resume() {
        let key = |key| end_game_key(PhysicalKey::Code(key));
        assert_eq!(key(KeyCode::Space), Some(EndGameAction::Debriefing));
        assert_eq!(key(KeyCode::Escape), Some(EndGameAction::Resume));
        assert_eq!(key(KeyCode::ControlLeft), Some(EndGameAction::Resume));
        assert_eq!(key(KeyCode::ControlRight), None);
        assert_eq!(key(KeyCode::Enter), None);
        assert_eq!(key(KeyCode::KeyX), None);
    }

    #[test]
    fn result_publication_retries_without_overwriting_attained_win() {
        let directory = std::env::temp_dir().join(format!("openkeeper-result-retry-{}", std::process::id()));
        let path = directory.join("result.txt");
        let mut result = ResultPublication { path: Some(path.clone()), ..ResultPublication::default() };
        result.observe(GameResult::Won, 42.25);
        assert!(result.flush().is_err());
        assert!(!result.published);
        result.observe(GameResult::Lost, 72.25);
        assert_eq!(result.unpublished_exit_code(), Some(crate::launch::RESULT_WON_EXIT));
        std::fs::create_dir(&directory).unwrap();
        result.flush().unwrap();
        assert!(result.published);
        assert_eq!(result.unpublished_exit_code(), None);
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "won\nseconds=42\n");
        std::fs::remove_file(&path).unwrap();
        result.flush().unwrap();
        assert!(!path.exists());
        std::fs::remove_dir(directory).unwrap();
    }

    /// Файл этапов загрузки: перезапись новым процентом; без пути
    /// (запуск вне меню) — ничего не пишет и не падает.
    #[test]
    fn load_progress_writes_percent_to_file() {
        let path = std::env::temp_dir().join(format!(
            "openkeeper-scene-load-progress-{}.txt",
            std::process::id()
        ));
        let _ = std::fs::remove_file(&path);
        write_load_progress(None, 40);
        write_load_progress(Some(&path), 40);
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "40");
        write_load_progress(Some(&path), 90);
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "90");
        let _ = std::fs::remove_file(&path);
    }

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
    fn possession_direction_follows_yaw_and_keys() {
        // yaw 0: вперёд — +Z, влево — +X (камера jME, `computeMovementDirection`).
        assert_eq!(possession_direction(0.0, true, false, false, false), [0.0, 1.0]);
        assert_eq!(possession_direction(0.0, false, true, false, false), [0.0, -1.0]);
        assert_eq!(possession_direction(0.0, false, false, true, false), [1.0, 0.0]);
        assert_eq!(possession_direction(0.0, false, false, false, true), [-1.0, 0.0]);
        // Диагональ нормализуется.
        let diag = possession_direction(0.0, true, false, true, false);
        let len = (diag[0] * diag[0] + diag[1] * diag[1]).sqrt();
        assert!((len - 1.0).abs() < 1e-6, "{diag:?}");
        // Противоположные клавиши гасят друг друга; без клавиш — ноль.
        assert_eq!(possession_direction(0.0, true, true, false, false), [0.0, 0.0]);
        assert_eq!(possession_direction(1.0, false, false, false, false), [0.0, 0.0]);
        // yaw π/2: вперёд — +X.
        let right = possession_direction(std::f32::consts::FRAC_PI_2, true, false, false, false);
        assert!((right[0] - 1.0).abs() < 1e-6 && right[1].abs() < 1e-6, "{right:?}");
    }

    #[test]
    fn possession_speed_applies_java_factors() {
        // Вперёд: только множитель ×2.
        assert!((possession_speed(3.0, [0.0, 1.0], 0.0) - 6.0).abs() < 1e-6);
        // Назад: ×0.5, затем ×2 — базовая скорость.
        assert!((possession_speed(3.0, [0.0, -1.0], 0.0) - 3.0).abs() < 1e-6);
        // Стрейф влево: ×0.667, затем ×2.
        let strafe = possession_speed(3.0, [1.0, 0.0], 0.0);
        assert!((strafe - 3.0 * 0.667 * 2.0).abs() < 1e-5, "{strafe}");
        // Стоя: скорость режима ×2 (движения нет, решает только направление).
        assert!((possession_speed(3.0, [0.0, 0.0], 0.0) - 6.0).abs() < 1e-6);
    }

    #[test]
    fn possession_axes_are_orthonormal() {
        for (yaw, pitch) in [(0.0, 0.0), (1.2, 0.4), (-2.0, -0.7)] {
            let (left, up, dir) = possession_axes(yaw, pitch);
            let dot = |a: [f32; 3], b: [f32; 3]| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
            for v in [left, up, dir] {
                assert!((dot(v, v) - 1.0).abs() < 1e-5, "{v:?}");
            }
            assert!(dot(left, up).abs() < 1e-5 && dot(left, dir).abs() < 1e-5);
            assert!(dot(up, dir).abs() < 1e-5);
            // dir совпадает с facing и укладывается в предел ±0.8 по Y.
            assert_eq!(dir, possession_facing(yaw, pitch));
            assert!(dir[1].abs() <= POSSESSION_MAX_DIR_Y + 1e-6);
        }
    }

    #[test]
    fn flash_button_keys_match_hud_button_flasher() {
        use crate::hud::HudItemKind::{Door, Room, Spell, Trap};
        use HudFlashTarget::{Card, CreatureTab, Gold, Mana, Sell, TogglePanel, Zoom};
        for (type_id, target_id, target) in [
            (0, 248, CreatureTab), (0, 253, Zoom), (0, 255, Sell), (0, 247, TogglePanel),
            (0, 243, Gold), (0, 242, Mana), (1, 7, Card(Room, 7)), (5, 3, Card(Spell, 3)),
            (3, 2, Card(Door, 2)), (4, 9, Card(Trap, 9)),
        ] {
            assert_eq!(HudFlashTarget::from_trigger(type_id, target_id), Some(target));
        }
        assert_eq!(HudFlashTarget::from_trigger(2, 1), None);
        assert_eq!(HudFlashTarget::from_trigger(0, 246), None);
    }


    #[test]
    fn widescreen_bars_are_twelve_percent() {
        let bars = widescreen_bars(800.0, 600.0);
        assert_eq!(bars[0], [0.0, 0.0, 800.0, 72.0]);
        assert_eq!(bars[1], [0.0, 528.0, 800.0, 72.0]);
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
    fn pause_cursor_points_only_at_interactive_drawn_regions() {
        for width in [960.0, 1366.0] {
            let item = PauseMenuItem { icon: "i-continue", text: 0,
                action: PauseMenuAction::Resume, column: PauseColumn::One };
            let rect = [20.0, 110.0, width / 2.0 - 30.0, 36.0];
            let hit = |point| pause_control_at(PauseMenuPage::Main, width, point,
                [], [(item.clone(), rect)]);
            assert_eq!(hit([22.0, 112.0]), Some(PauseControl::Item(PauseMenuAction::Resume)));
            assert_eq!(pause_cursor_kind(hit([22.0, 112.0]).is_some()), CursorKind::Pointer);
            assert_eq!(pause_cursor_kind(hit([22.0, 146.0]).is_some()), CursorKind::Idle);
            assert!(matches!(pause_control_at(PauseMenuPage::Graphics, width,
                [22.0, 111.0], [], []), Some(PauseControl::Graphics(_))));
            assert_eq!(pause_control_at(PauseMenuPage::Sound, width,
                [22.0, 264.0], [], []), Some(PauseControl::AudioOutput));
        }
    }

    #[test]
    fn cursor_follows_interaction_state() {
        let empty = PointedCursorState::default();
        assert_eq!(cursor_kind(None, empty, false, false), CursorKind::Idle);
        // `PlayerInteractionState:664-665` — HOLD_PICKAXE над taggable.
        let taggable = PointedCursorState {
            taggable: true,
            ..empty
        };
        assert_eq!(
            cursor_kind(None, taggable, false, false),
            CursorKind::HoldPickaxe
        );
        // `PlayerInteractionState:662-663` — вариант с активным выделением.
        assert_eq!(
            cursor_kind(None, taggable, true, false),
            CursorKind::HoldPickaxeTagging
        );
        // `PlayerInteractionState:657-658` — POINTER над своим
        // интерактивным объектом (дверь/ловушка/объект с Interaction).
        let interactive = PointedCursorState {
            own_interactive: true,
            ..empty
        };
        assert_eq!(cursor_kind(None, interactive, false, false), CursorKind::Pointer);
        // `PlayerInteractionState:399-402`: при isTaggable интерактивный
        // контрол сбрасывается, поэтому pickaxe важнее POINTER.
        let both = PointedCursorState {
            taggable: true,
            own_interactive: true,
            ..empty
        };
        assert_eq!(cursor_kind(None, both, false, false), CursorKind::HoldPickaxe);
        // Pickaxe/pointer temporarily hide the held-item cursor.
        assert_eq!(
            cursor_kind(Some(CursorKind::HoldThing), taggable, true, false),
            CursorKind::HoldPickaxeTagging
        );
        assert_eq!(
            cursor_kind(Some(CursorKind::HoldGold), empty, false, false),
            CursorKind::HoldGold
        );
        assert_eq!(cursor_kind(Some(CursorKind::HoldThing), interactive, false, false),
            CursorKind::Pointer);
        assert_eq!(cursor_kind(None, taggable, false, true), CursorKind::Pointer);
        assert_eq!(cursor_kind(None, empty, false, true), CursorKind::Pointer);
        // `ObjectViewControl:239-244`.
        assert_eq!(object_in_hand_cursor(true), CursorKind::HoldGold);
        assert_eq!(object_in_hand_cursor(false), CursorKind::HoldThing);
    }

    #[test]
    fn cancelling_room_tool_clears_preview_drag_and_hud_selection() {
        let mut mode = InteractionKind::Room;
        let mut item = 2;
        let mut selection = Some(HudAction::Item(HudTab::Rooms, 2, crate::hud::HudItemKind::Room));
        let mut drag = TagDrag::default();
        drag.press((4, 7));
        let mut tagging = true;
        reset_tool_selection(&mut mode, &mut item, &mut selection, &mut drag, &mut tagging);
        assert_eq!(mode, InteractionKind::None);
        assert_eq!(item, 0);
        assert_eq!(selection, None);
        assert_eq!(drag.start(), None);
        assert!(!tagging);
    }

    #[test]
    fn full_hand_does_not_mutate_world_before_rejecting_pickup() {
        let mut hand = HandStack::<u32>::default();
        assert!(hand.try_pick_with(1, || Some(1)));
        assert!(!hand.try_pick_with(1, || panic!("would remove the entity from the world")));
        assert_eq!(hand.take_top(), Some(1));
        assert!(hand.try_pick_with(1, || Some(2)));
        assert_eq!(hand.take_top(), Some(2));
    }

    #[test]
    fn cinematic_blocks_hidden_hand_but_normal_objective_pan_does_not() {
        let pan = |fallback| TriggerCameraAnim::Pan { from:[0.,0.],to:[1.,1.],tick:0.,
            transition:true,cinematic_fallback:fallback };
        assert!(cinematic_blocks_hand(true, None));
        assert!(cinematic_blocks_hand(false, Some(&pan(true))));
        assert!(!cinematic_blocks_hand(false, Some(&pan(false))));
        assert!(!cinematic_blocks_hand(false,None));
        assert!(GameplayInputScope::default().toggle_pause());
        assert!(!GameplayInputScope { cinematic: true, ..Default::default() }.toggle_pause());
        assert!(!GameplayInputScope { possessing: true, ..Default::default() }.toggle_pause());
        assert!(GameplayInputScope { paused: true, ..Default::default() }.toggle_pause());
    }

    #[test]
    fn lmb_interactable_consumes_without_pickup_or_world_selection() {
        use LeftHandAction::*;
        // A slappable creature under a full hand must not get slapped by LMB,
        // and dragging from it must not tag adjacent rock on release.
        assert_eq!(left_hand_action(true, true, true), ConsumeView);
        // A non-pickable own door: never toggle its lock or start digging on LMB.
        assert_eq!(left_hand_action(false, false, true), ConsumeView);
        assert_eq!(left_hand_action(true, false, true), Pickup);
        assert_eq!(left_hand_action(true, true, false), StartSelection);
        assert_eq!(left_hand_action(false, true, false), StartSelection);
    }

    #[test]
    fn empty_hand_drag_must_start_on_a_taggable_tile() {
        assert!(!hand_selection_visible(InteractionKind::None,false,false,false));
        assert!(hand_selection_visible(InteractionKind::None,false,true,false));
        assert!(hand_selection_visible(InteractionKind::None,true,false,false));
        assert!(hand_selection_visible(InteractionKind::Room,false,false,false));
    }

    #[test]
    fn possession_flight_crosses_halfway_at_one_second() {
        let mut from = PlayerCamera::new(CameraPreset::default(), [64.0, 64.0]);
        from.eye = [2.0, 9.0, 15.0];
        let mut to = from.clone();
        to.eye = [4.0, 1.0, 17.0];
        let (left, up, dir) = possession_axes(1.0, 0.0);
        to.left = left;
        to.up = up;
        to.dir = dir;
        let mut camera = from.clone();
        let mut flight = PossessionFlight::new(&from, &to);
        assert!(!flight.advance(1.0, &mut camera));
        assert_eq!(camera.eye, [3.0, 5.0, 16.0]);
        assert!(flight.advance(1.0, &mut camera));
        assert_eq!(camera.eye, to.eye);
        assert!(camera.dir.iter().zip(to.dir).all(|(a,b)| (a-b).abs() < 1e-5));
    }

    #[test]
    fn possession_hotkeys_change_attack_mode_and_never_swallow_release() {
        use PossessionAction::*;
        let keys = [
            (KeyCode::Digit1, Melee), (KeyCode::Digit2, Spell1),
            (KeyCode::Digit3, Spell2), (KeyCode::Digit4, Spell3),
            (KeyCode::Digit5, Ability1), (KeyCode::Digit6, Ability2),
            (KeyCode::Digit7, Group),
        ];
        for (key, action) in keys {
            assert_eq!(PossessionAction::from_key(PhysicalKey::Code(key)), Some(action));
            assert_eq!(action.melee_input(true), (action == Melee).then_some(true));
            assert_eq!(action.melee_input(false), Some(false));
        }
        assert_eq!(PossessionAction::from_key(PhysicalKey::Code(KeyCode::Digit8)), None);
        assert_eq!(PossessionAction::default(), Melee);
    }

    #[test]
    fn hand_is_a_lifo_stack_limited_by_max() {
        // `PlayerHandControl`: push кладёт наверх, pop снимает верх.
        let mut hand: HandStack<u32> = HandStack::default();
        assert!(hand.push(1, 3));
        assert!(hand.push(2, 3));
        assert_eq!(hand.top(), Some(&2));
        assert_eq!(hand.take_top(), Some(2));
        assert_eq!(hand.top(), Some(&1));
        // Максимум — `MAX_NUMBER_OF_THINGS_IN_HAND`.
        assert!(hand.push(3, 3));
        assert!(hand.push(4, 3));
        assert!(hand.is_full(3));
        assert!(!hand.push(5, 3));
        assert_eq!(hand.len(), 3);
        assert_eq!(hand.take_top(), Some(4));
        assert_eq!(hand.take_top(), Some(3));
        assert_eq!(hand.take_top(), Some(1));
        assert!(hand.is_empty());
        assert_eq!(hand.take_top(), None);
        // Неудачный сброс возвращается наверх.
        hand.restore_top(9);
        assert_eq!(hand.top(), Some(&9));
        // Нулевой размер: рука полна сразу (как `queue.size() == 0` в Java).
        let mut zero: HandStack<u32> = HandStack::default();
        assert!(zero.is_full(0));
        assert!(!zero.push(1, 0));
    }

    #[test]
    fn ordinary_camera_and_hud_actions_share_the_modal_gate() {
        for input in [
            GameplayInputScope { paused: true, ..Default::default() },
            GameplayInputScope { map_open: true, ..Default::default() },
            GameplayInputScope { cinematic: true, ..Default::default() },
            GameplayInputScope { possessing: true, ..Default::default() },
            GameplayInputScope { console_open: true, ..Default::default() },
        ] {
            assert!(!input.camera());
            assert!(!input.regular_hud());
        }
        let hidden = GameplayInputScope { hud_hidden: true, ..Default::default() };
        assert!(hidden.camera(), "G hides the HUD, not normal camera controls");
        assert!(!hidden.regular_hud());
    }

    #[test]
    fn fullscreen_map_keyboard_and_mouse_close_share_north_reset() {
        let mut camera = PlayerCamera::new(CameraPreset::default(), [100.0, 100.0]);
        camera.set_look_at([50.0, 50.0]);
        camera.rotate_around(1.2);
        let mut map = ok_game::fullscreen_map::FullscreenMapState::default();
        assert!(map.open(true));
        map.frame_start();
        let outcome = map.map_key(false, true, true);
        assert_eq!(outcome, FullscreenMapInput::Close);
        apply_fullscreen_map_input(&mut camera, outcome);
        assert!(camera.dir[0].abs() < 1e-5 && camera.dir[2] < 0.0);
        let [x, z] = camera.look_at_point();
        assert!((x - 50.0).abs() < 1e-4 && (z - 50.0).abs() < 1e-4);
        camera.rotate_around(0.8);
        apply_fullscreen_map_input(&mut camera, FullscreenMapInput::CloseTo { x: 12, y: 16 });
        assert!(camera.dir[0].abs() < 1e-5 && camera.dir[2] < 0.0);
        let [x, z] = camera.look_at_point();
        assert!((x - 12.5).abs() < 1e-4 && (z - 16.5).abs() < 1e-4);
    }

    #[test]
    fn saved_java_keys_drive_gameplay_and_fixed_camera_keys_survive_remaps() {
        let mut progress = crate::campaign::CampaignProgress::new("unused.properties");
        for (name, value) in [("CameraUp","200"), ("CameraZoomIn","23"),
            ("IsometricCamera","62"), ("Map","49"), ("PauseOrOptions","25"),
            ("ZoomToNextFight","35")] {
            progress.set(name, value.to_owned());
        }
        let keys = ViewKeyBindings::load(&progress);
        assert_eq!(keys.map, KeyCode::KeyN);
        assert_eq!(keys.pause, KeyCode::KeyP);
        assert_eq!(keys.next_battle, KeyCode::KeyH);
        assert_eq!(keys.mode(KeyCode::F4), Some(camera_mode::GAME));
        assert_eq!(keys.mode(KeyCode::F1), None);
        let mut camera = PlayerCamera::new(CameraPreset::default(), [100.0, 100.0]);
        camera.set_look_at([50.0, 50.0]);
        let position = camera.eye;
        let inputs = |codes: &[KeyCode]| codes.iter().copied().map(PhysicalKey::Code).collect();
        keys.update(&mut camera, &inputs(&[KeyCode::KeyW]), 0.1, 1.0);
        assert_eq!(camera.eye, position);
        keys.update(&mut camera, &inputs(&[KeyCode::ArrowUp]), 0.1, 1.0);
        assert_ne!(camera.eye, position);
        let height = camera.get_height();
        keys.update(&mut camera, &inputs(&[KeyCode::KeyI, KeyCode::ControlLeft]), 0.1, 1.0);
        assert_ne!(camera.get_height(), height);
        let height = camera.get_height();
        keys.update(&mut camera, &inputs(&[KeyCode::End]), 0.1, 1.0);
        assert_ne!(camera.get_height(), height);
    }

    #[test]
    fn possession_raw_motion_is_unbounded_by_screen_position_and_respects_invert() {
        let new = || PossessionView {
            yaw: 0.0,
            pitch: 0.0,
            walk_cycle: PossessionWalkCycle::new(1.0, 1.0, 1.0, false, true),
        };
        let mut regular = new();
        let mut inverse = new();
        let settings = CameraSettings { mouse_sensitivity: 1.0, mouse_invert: false, scroll_speed: 1.0 };
        let inverted = CameraSettings { mouse_invert: true, ..settings };
        for _ in 0..120 {
            regular.apply_mouse_delta(300.0, 300.0, &settings);
            inverse.apply_mouse_delta(300.0, 300.0, &inverted);
        }
        assert!(regular.yaw < -std::f32::consts::TAU && regular.yaw == inverse.yaw);
        assert_eq!(regular.pitch, -POSSESSION_MAX_DIR_Y.asin());
        assert_eq!(inverse.pitch, POSSESSION_MAX_DIR_Y.asin());
        inverse.apply_mouse_delta(f64::NAN, 1.0, &inverted);
        assert_eq!(inverse.pitch, POSSESSION_MAX_DIR_Y.asin());
    }

    #[test]
    fn possession_keys_use_lwjgl_profile_values() {
        let mut progress = crate::campaign::CampaignProgress::new("unused.properties");
        progress.set("CameraUp", "200".to_string());
        progress.set("PossessedRun", "54".to_string());
        progress.set("PossessedCreep", "garbage".to_string());
        assert_eq!(configured_key(&progress, "CameraUp", KeyCode::KeyW), KeyCode::ArrowUp);
        assert_eq!(configured_key(&progress, "PossessedRun", KeyCode::ShiftLeft), KeyCode::ShiftRight);
        assert_eq!(configured_key(&progress, "PossessedCreep", KeyCode::ControlLeft), KeyCode::ControlLeft);
    }

    #[test]
    fn hand_max_falls_back_to_java_default() {
        // `Variable.MAX_NUMBER_OF_THINGS_IN_HAND` // value=64.
        assert_eq!(hand_capacity(None), 64);
        assert_eq!(hand_capacity(Some(0)), 0);
        assert_eq!(hand_capacity(Some(-3)), 64);
        assert_eq!(hand_capacity(Some(7)), 7);
    }

    #[test]
    fn ray_aabb_hits_the_nearest_box() {
        // Луч вниз из (5, 10, 5): верхняя грань коробки на y = 2.
        let t = ray_aabb([5.0, 10.0, 5.0], [0.0, -1.0, 0.0], [4.5, 1.0, 4.5], [5.5, 2.0, 5.5])
            .unwrap();
        assert!((t - 8.0).abs() < 1e-6, "{t}");
        // Мимо коробки.
        assert!(ray_aabb([0.0, 10.0, 0.0], [0.0, -1.0, 0.0], [4.5, 1.0, 4.5], [5.5, 2.0, 5.5])
            .is_none());
        // Коробка позади луча не попадает.
        assert!(ray_aabb([5.0, 10.0, 5.0], [0.0, 1.0, 0.0], [4.5, 1.0, 4.5], [5.5, 2.0, 5.5])
            .is_none());
    }

    #[test]
    #[allow(clippy::field_reassign_with_default)]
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

    #[test]
    fn scene_vertices_follow_the_deformer() {
        // U22/R27: `deform::DeformVertex` для `scene::Vertex` — сцена и
        // контур используют одно и то же поле.
        use crate::deform::{self, DeformPins, Deformer, TileShape};
        let tiles = |x: i32, _y: i32| {
            TileShape::new(
                x == 0,
                0.1875,
                0.094,
                [0.0; 3],
                [0.0; 3],
            )
        };
        let deformer = Deformer::new(2, 2, tiles, &DeformPins::new());
        let mut vertex = Vertex {
            x: 0.5,
            y: 1.0,
            z: 0.5,
            color: 0,
            u: 0.0,
            v: 0.0,
        };
        let expected = deformer.deform([0.5, 1.0, 0.5]);
        deform::deform_vertices(&deformer, std::slice::from_mut(&mut vertex));
        assert_eq!([vertex.x, vertex.y, vertex.z], expected);
    }

    fn deform_test_group(kind: DeformKind) -> SceneGroup {
        let mut group = scene_group(None, false, false, false, false, false, false, kind);
        group.vertices = vec![Vertex {
            x: 1.0,
            y: 1.0,
            z: 1.0,
            color: 0,
            u: 0.0,
            v: 0.0,
        }];
        group
    }

    #[test]
    fn only_terrain_groups_are_deformed() {
        // (1): Java деформирует terrain/полы/стены/дно, но не существ/объекты.
        use crate::deform::{DeformPins, Deformer, TileShape};
        let shape = TileShape::new(true, 0.25, 0.125, [0.0; 3], [0.0; 3]);
        let deformer = Deformer::new(3, 3, move |_, _| shape, &DeformPins::new());

        let mut full = deform_test_group(DeformKind::Full);
        deform_group(&deformer, &mut full);
        let expected = deformer.deform([1.0, 1.0, 1.0]);
        assert_eq!(
            [full.vertices[0].x, full.vertices[0].y, full.vertices[0].z],
            expected
        );

        // Объекты/существа/эффекты не двигаются.
        let mut none = deform_test_group(DeformKind::None);
        deform_group(&deformer, &mut none);
        assert_eq!(
            [none.vertices[0].x, none.vertices[0].y, none.vertices[0].z],
            [1.0, 1.0, 1.0]
        );

        // (2) Поверхность воды: X/Z от поля на FLOOR_Y, Y не меняется.
        let mut surface = deform_test_group(DeformKind::SurfaceXz);
        surface.vertices[0].y = crate::water::WATER_LEVEL;
        deform_group(&deformer, &mut surface);
        let bank = deformer.deform([1.0, deform::FLOOR_Y, 1.0]);
        assert_eq!(surface.vertices[0].y, crate::water::WATER_LEVEL);
        assert!((surface.vertices[0].x - bank[0]).abs() < 1e-6);
        assert!((surface.vertices[0].z - bank[2]).abs() < 1e-6);
    }

    #[test]
    fn tagged_batch_adds_tag_base_after_lighting() {
        // (6): tagged тайл получает TAG_BASE поверх освещённого цвета.
        let base = TAG_TINT.base;
        let mut vertices = vec![Vertex {
            x: 0.0,
            y: 1.0,
            z: 0.0,
            color: argb(10, 20, 30, 255),
            u: 0.0,
            v: 0.0,
        }];
        let mut batch = test_batch([0.0, 0.0, 0.0], false);
        batch.count = 1;
        batch.tagged = true;
        add_tag_base(&mut vertices, &[batch]);
        let color = vertices[0].color;
        assert_eq!((color >> 24) & 0xff, 255);
        assert_eq!((color >> 16) & 0xff, 10 + ((base >> 16) & 0xff));
        assert_eq!((color >> 8) & 0xff, 20 + ((base >> 8) & 0xff));
        assert_eq!(color & 0xff, 30 + (base & 0xff));
    }

    #[test]
    fn gold_delivery_uses_the_original_activity_icon() {
        assert_eq!(flower_center_icon(2, true, true), "GUI/moods/SJ-Take_Gold");
        assert_eq!(flower_center_icon(2, true, false), "GUI/moods/SL-02");
        assert_eq!(flower_center_icon(2, false, true), "GUI/moods/SL-02");
    }

    #[test]
    fn unit_flower_batch_is_not_scene_lit() {
        // UnitFlower: unlit + no_depth_test, в отличие от tagged-тайлов.
        let mut vertices = vec![Vertex {
            x: 0.0,
            y: 1.0,
            z: 0.0,
            color: argb(1, 2, 3, 255),
            u: 0.0,
            v: 0.0,
        }];
        let mut batch = test_batch([0.0, 0.0, 0.0], false);
        batch.count = 1;
        batch.unlit = true;
        batch.no_depth_test = true;
        apply_lighting(
            &mut vertices,
            &[batch],
            &[],
            &AmbientGrid::default(),
            None,
        );
        // Цвет готовой текстуры не перезаписан сценой.
        assert_eq!(vertices[0].color, argb(1, 2, 3, 255));
    }

    #[test]
    fn even_static_crate_art_is_rebuilt_in_the_dynamic_scene() {
        use ok_assets::kwd::catalog::object_flag::OBJECT_TYPE_CRATE;
        assert!(!object_in_scene_part(ScenePart::Static, OBJECT_TYPE_CRATE, false));
        assert!(object_in_scene_part(ScenePart::Dynamic, OBJECT_TYPE_CRATE, false));
        assert!(object_in_scene_part(ScenePart::Full, OBJECT_TYPE_CRATE, false));
        assert!(object_in_scene_part(ScenePart::Static, 0, false));
        assert!(!object_in_scene_part(ScenePart::Dynamic, 0, false));
        assert!(object_in_scene_part(ScenePart::Dynamic, 0, true));
    }

    #[test]
    fn static_prefix_len_by_scene_part() {
        // Static — все вершины статические; Dynamic — только хвост;
        // Full — 0, рендер грузит всё.
        assert_eq!(static_prefix_len(ScenePart::Static, 500), 500);
        assert_eq!(static_prefix_len(ScenePart::Dynamic, 500), 0);
        assert_eq!(static_prefix_len(ScenePart::Full, 500), 0);
    }

    #[test]
    fn selection_indicator_color_follows_validity() {
        // U17/R28: `SelectionColor::from_valid`.
        assert_eq!(
            SelectionColor::from_valid(selection_valid(false, false)),
            SelectionColor::Blue
        );
        assert_eq!(
            SelectionColor::from_valid(selection_valid(true, true)),
            SelectionColor::Blue
        );
        assert_eq!(
            SelectionColor::from_valid(selection_valid(true, false)),
            SelectionColor::Red
        );
    }

    #[test]
    fn scripted_flash_tints_real_rock_top_and_side_and_restores_tag() {
        let mesh = |positions| MeshData { groups: vec![MeshGroup {
            positions,
            indices: vec![0, 1, 2],
            ..Default::default()
        }] };
        let top = mesh(vec![[0.0, 2.0, 0.0], [1.0, 2.0, 0.0], [0.0, 2.0, 1.0]]);
        let side = mesh(vec![[0.0, 1.0, 0.0], [0.0, 2.0, 0.0], [0.0, 1.0, 1.0]]);
        let mut groups = Vec::new();
        let mut index = HashMap::new();
        for (model, tagged, flashing) in [(&top, true, true), (&side, true, true), (&top, false, false)] {
            append_highlighted_terrain(&mut groups, &mut index, model, 0.0, [0.0; 3],
                argb(20, 20, 20, 255), None, tagged, flashing, TextureVariant::Default);
        }
        assert_eq!(groups.len(), 3);
        let bright = groups.iter().find(|g| g.flash_phase == Some(true)).unwrap();
        assert!(bright.model_highlight && !bright.tagged);
        assert_eq!(bright.vertices.len(), 6);
        assert_eq!(bright.vertices[0].y, 2.0);
        assert_eq!(bright.vertices[3].y, 1.0);
        let dim = groups.iter().find(|g| g.flash_phase == Some(false)).unwrap();
        assert!(dim.tagged && !dim.model_highlight);
        assert_eq!(dim.vertices.len(), 6);
        let neighbor = groups.iter().find(|g| g.flash_phase.is_none()).unwrap();
        assert!(!neighbor.tagged && !neighbor.model_highlight);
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
            model_highlight: false,
        flash_phase: None,
            unlit: false,
            no_depth_test: false,
        }
    }

    #[test]
    fn dk_falloff_matches_dk2_table() {
        // F(n) = 0.25 + 16/n для 0<n<256; n-256 за пределами таблицы.
        assert_eq!(dk_falloff(1.0), 16.25);
        assert_eq!(dk_falloff(16.0), 1.25);
        assert_eq!(dk_falloff(256.0), 0.0);
        assert_eq!(dk_falloff(300.0), 44.0);
        assert_eq!(dk_falloff(0.4), 1e6);
        // Monotonic-вариант не имеет второго «яркого» плеча.
        assert_eq!(dk_falloff_monotonic(256.0), 0.3125);
        assert_eq!(dk_falloff_monotonic(0.4), 1e6);
    }

    fn test_light(position: [f32; 3], color: [f32; 3], intensity: f32, radius: f32) -> LightSource {
        LightSource {
            position,
            color,
            intensity,
            radius,
            flags: 0,
        }
    }

    #[test]
    fn light_contribution_falls_off_with_distance() {
        let light = test_light([0.0, 0.0, 0.0], [1.0, 0.5, 0.0], 1.0, 1.5);
        // В самом источнике — полная насыпь (k клампится к 1).
        assert_eq!(light_contribution(&light, [0.0, 0.0, 0.0]), [1.0, 0.5, 0.0]);
        // Ровно на (radius + tail) — уже вне досягаемости.
        assert_eq!(light_contribution(&light, [1.6, 0.0, 0.0]), [0.0, 0.0, 0.0]);
        // 1.5 тайла: n=36, F=0.6944…, k=(2.56-2.25)*F/2.56 ≈ 0.08409.
        let far = light_contribution(&light, [1.5, 0.0, 0.0]);
        assert!((far[0] - 0.084092).abs() < 1e-4, "{far:?}");
        assert!((far[1] - 0.042046).abs() < 1e-4, "{far:?}");
        assert_eq!(far[2], 0.0);
        // Интенсивность масштабирует вклад.
        let dim = LightSource { intensity: 0.5, ..light };
        let half = light_contribution(&dim, [1.5, 0.0, 0.0]);
        assert!((half[0] - far[0] * 0.5).abs() < 1e-5);
    }

    #[test]
    fn no_lights_means_no_light() {
        // R1: без источников и без ambient всё чёрное.
        let field = LightField::default();
        assert_eq!(field.contribution([3.0, 1.0, 4.0]), [0.0, 0.0, 0.0]);
        let ambient = AmbientGrid::default();
        assert_eq!(ambient.at(3.0, 4.0), [0.0, 0.0, 0.0]);
    }

    #[test]
    fn thing_light_color_uses_flags_and_player_colour() {
        use ok_assets::kwd::art::{light_flag, Color, Light};
        let mut light = Light {
            pos: [0.0; 3],
            radius: 3.0,
            flags: 0,
            color: Color { red: 200, green: 100, blue: 50, alpha: 255 },
        };
        // Обычный цвет: каналы /255.
        let color = thing_light_color(&light, 0, true).unwrap();
        assert!((color[0] - 200.0 / 255.0).abs() < 1e-6);
        assert!((color[2] - 50.0 / 255.0).abs() < 1e-6);

        // COLOR_RED добавляет over-bright бонус 256.
        light.flags = light_flag::COLOR_RED;
        let color = thing_light_color(&light, 0, true).unwrap();
        assert!((color[0] - 456.0 / 255.0).abs() < 1e-6);

        // PLAYER_COLOURED: slot 3 = (230, 50, 50), пол max(32, c*p/255).
        light.flags = light_flag::PLAYER_COLOURED;
        let color = thing_light_color(&light, 3, true).unwrap();
        // 200 * 230 / 255 = 180 (целочисленно, как в Java).
        assert!((color[0] - 180.0 / 255.0).abs() < 1e-6);
        assert!((color[1] - 32.0 / 255.0).abs() < 1e-6);
        assert!((color[2] - 32.0 / 255.0).abs() < 1e-6);
        // Без применения цвета владельца — исходный цвет.
        let neutral = thing_light_color(&light, 3, false).unwrap();
        assert!((neutral[0] - 200.0 / 255.0).abs() < 1e-6);

        // Нулевой цвет = света нет (isLightEnabled).
        light.color = Color { red: 0, green: 0, blue: 0, alpha: 255 };
        assert!(thing_light_color(&light, 0, true).is_none());

        // Радиус: 2/3 от файлового, для player-coloured — не больше 0.8.
        light.color = Color { red: 1, green: 0, blue: 0, alpha: 255 };
        light.flags = 0;
        assert!((thing_light_radius(&light, false) - 2.0).abs() < 1e-6);
        assert!((thing_light_radius(&light, true) - 0.8).abs() < 1e-6);
    }

    #[test]
    fn torch_light_uses_room_colour_or_defaults() {
        // Чистая проверка формул цвета факела без мира: over-bright бонус и
        // ограничение TORCH_MAX_CHANNEL.
        let channel = |value: u8, flag: bool| -> u32 {
            with_bonus(value as u32, flag, TORCH_OVER_BRIGHT_BONUS).min(TORCH_MAX_CHANNEL)
        };
        assert_eq!(channel(44, true), 299);
        assert_eq!(channel(244, true), TORCH_MAX_CHANNEL); // 244+255 = 499 -> 300
        assert_eq!(channel(0, false), 0);
        // Нулевые каналы — сигнал «взять DEFAULT_TORCH_LIGHT_*».
        assert_eq!(channel(0, false) + channel(0, false) + channel(0, false), 0);
    }

    #[test]
    fn ceiling_sees_nearby_lights_except_object_sources() {
        let torch = LightSource {
            position: [2.0, 1.0, 3.0], color: [1.0; 3], intensity: 1.0,
            radius: 4.0, flags: LIGHT_FLAG_TORCH,
        };
        let field = LightField::new(vec![
            torch,
            LightSource { flags: LIGHT_FLAG_OBJECT, ..torch },
            LightSource { flags: LIGHT_FLAG_SMOOTH_FALLOFF, ..torch },
        ]);
        assert_eq!(field.ceiling_sources([2.0, 3.0, 3.0]).count(), 2);
        assert_eq!(field.ceiling_sources([80.0, 3.0, 3.0]).count(), 0);
    }

    #[test]
    fn torch_edge_tint_reddens_the_edge() {
        let color = [1.0, 1.0, 1.0];
        let center = torch_edge_tint([1.0, 1.0, 1.0], color);
        assert_eq!(center, [1.0, 1.0, 1.0]);
        let edge = torch_edge_tint([0.25, 0.25, 0.25], color);
        assert!(edge[0] > edge[1], "{edge:?}");
        assert!(edge[1] > edge[2], "{edge:?}");
    }

    #[test]
    fn ambient_grid_samples_bilinearly() {
        let grid = AmbientGrid {
            width: 2,
            height: 1,
            colors: vec![[255, 0, 0], [0, 255, 0]],
        };
        assert_eq!(grid.at(0.0, 0.0), [1.0, 0.0, 0.0]);
        assert_eq!(grid.at(1.0, 0.0), [0.0, 1.0, 0.0]);
        // На границе тайлов — 50/50.
        let middle = grid.at(0.5, 0.0);
        assert!((middle[0] - 0.5).abs() < 1e-6);
        assert!((middle[1] - 0.5).abs() < 1e-6);
    }

    #[test]
    fn soft_clamp_compresses_only_above_knee() {
        assert_eq!(soft_clamp([0.5, 0.2, 0.1]), [0.5, 0.2, 0.1]);
        let clamped = soft_clamp([2.0, 1.0, 0.5]);
        // Самая яркая компонента сжимается к 1.0, оттенок сохраняется.
        assert!(clamped[0] < 1.0 && clamped[0] > 0.85);
        assert!(clamped[0] > clamped[1] && clamped[1] > clamped[2]);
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
            test_batch([6.0, 0.0, 0.0], true),   // 4: equal distance
            test_batch([0.0, 0.0, 9.0], false),  // 5: opaque far
        ];
        assert_eq!(batch_draw_order(&batches, eye), vec![0, 5, 2, 3, 4, 1]);
    }

    #[test]
    fn alpha_effect_models_sort_individually_even_with_the_same_texture() {
        use ok_assets::kwd::catalog2::Effect;
        let mut textures = TextureCache::empty();
        textures.put_test_engine_texture("mist", true, 0x4000_00ff);
        textures.put_test_engine_texture("smoke", true, 0x4080_8080);
        let mut catalog = EffectCatalog::new();
        for (effect_id, name) in [(1, "mist"), (2, "smoke")] {
            catalog.insert_effect(Effect {
                effect_id, min_hp: 40, max_hp: 40, min_scale: 1.0, max_scale: 1.0,
                art_resource: Some(ok_assets::kwd::art::ArtResource {
                    name: name.into(), flags: 0, type_raw: ArtResourceType::Alpha as u8,
                    r#type: Some(ArtResourceType::Alpha), sometimes_one: 0,
                    start_af: None, end_af: None, unknown_n: None,
                    data: ArtResourceData::Sprite { width: 1.0, height: 1.0, frames: 1 },
                }),
                ..Effect::default()
            });
        }
        let mut effects = EffectSystem::new(catalog);
        for (id, z) in [(1, 4.0), (1, 10.0), (2, 6.0)] {
            effects.spawn(id, [0.0, 0.0, z], LOCAL_PLAYER.into(), false).unwrap();
        }
        let mut groups = Vec::new();
        append_effect_models(&mut groups, &mut HashMap::new(), &effects,
            Some(&textures), None, [0.0; 3]);
        let mut scene = Scene { vertices: Vec::new(), batches: Vec::new(),
            has_animations: false, static_vertex_count: 0 };
        push_scene_groups(&mut scene, groups);
        assert_eq!(scene.batches.len(), 3);
        assert_eq!(batch_draw_order(&scene.batches, [0.0; 3]), [1, 2, 0]);
        assert_eq!(scene.batches[0].texture, scene.batches[1].texture);
        assert_eq!(scene.batches[2].texture.as_deref(), Some("smoke"));
    }

    #[test]
    fn water_alpha_uses_first_atlas_frames_format_instead_of_current_pixels() {
        use ok_assets::kwd::terrain::Terrain;
        let terrain = |name: &str, flags: u32| Terrain {
            flags, top_resource: Some(ok_assets::kwd::art::ArtResource {
                name: name.into(), flags: art_resource_flag::ANIMATING_TEXTURE,
                type_raw: ArtResourceType::Alpha as u8, r#type: Some(ArtResourceType::Alpha),
                sometimes_one: 0, start_af: None, end_af: None, unknown_n: None,
                data: ArtResourceData::Sprite { width: 1.0, height: 1.0, frames: 2 },
            }),
            ..Terrain::default()
        };
        let mut textures = TextureCache::empty();
        // RGB first followed by a translucent RGBA frame: same opacity multiplier
        // on both. RGBA first can be fully opaque but still contains an alpha channel.
        textures.put_test_engine_texture("rgb0", false, 0xff44_4499);
        textures.put_test_engine_texture("rgb1", true, 0x8044_4499);
        textures.put_test_engine_texture("rgba0", true, 0xff44_4499);
        textures.put_test_engine_texture("rgba1", false, 0xff44_4499);
        textures.put_test_engine_texture("lava", false, 0xffaa_2200);
        textures.put_test_engine_texture("lava0", false, 0xff44_4499);
        textures.put_test_engine_texture("lava1", false, 0xff88_4499);
        for (name, alpha) in [("rgb", 191), ("rgba", 255)] {
            for (time, frame) in [(0.0, 0), (0.04, 1)] {
                let (texture, color, animated) =
                    water_surface_material(&terrain(name, terrain_flag::WATER), Some(&textures), time);
                assert_eq!(texture, Some(format!("{name}{frame}")));
                assert_eq!(color >> 24, alpha);
                assert!(animated);
            }
        }
        let (texture, color, animated) =
            water_surface_material(&terrain("lava", terrain_flag::LAVA), Some(&textures), 0.04);
        assert_eq!(texture.as_deref(), Some("lava"));
        assert_eq!(color >> 24, 255);
        assert!(!animated);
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
        names.sort_by(|a, b| crate::mesh_cache::texture_sorter(a, b));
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
        numeric.sort_by(|a, b| crate::mesh_cache::texture_sorter(a, b));
        assert_eq!(numeric, vec!["top2".to_string(), "top10".to_string()]);
    }
}
