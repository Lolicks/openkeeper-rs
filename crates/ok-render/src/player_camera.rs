//! Порт `PlayerCamera` (`toniarts.openkeeper.view.PlayerCamera`), 1:1.
//!
//! В оригинале камера — это jME `Camera`: позиция `location` + поворот
//! `rotation` (оси left/up/dir). `PlayerCamera` хранит только фокусную
//! плоскость `focusHeight` и линзу, а всё движение делает через `Camera`.
//! Поэтому и здесь состояние — позиция и три оси, а не «yaw/tilt/lookAt»:
//! так `pitch`, `roll`, `pitchAround`, `rotateAround`, `zoom` и `move`
//! повторяют оригинал без приближений.
//!
//! Оси jME: Y-up, плоскость карты X/Z, `TILE_WIDTH = 1`.
//!
//! Оригинал: Copyright (C) 2014-2015 OpenKeeper, GPL-3.0-or-later.

use ok_assets::kcs::KcsEntry;
use ok_assets::kwd::things::{CameraThing, Thing};
use ok_assets::kwd::KwdFile;

/// Порт `PlayerCamera.MIN_PITCH_DIRECTION_Y`.
const MIN_PITCH_DIRECTION_Y: f32 = -0.98;
/// Порт `PlayerCamera.MAX_PITCH_DIRECTION_Y`.
const MAX_PITCH_DIRECTION_Y: f32 = -0.2;
/// Порт `WorldUtils.TILE_WIDTH`.
const TILE_WIDTH: f32 = 1.0;
/// Camera-space far plane shared by the bounds calculation and the D3D projection.
pub(crate) const VIEW_FAR: f32 = 100.0;
pub(crate) const VIEW_NEAR: f32 = 0.1;
const POSSESSION_VIEW_FAR: f32 = 15.0 * TILE_WIDTH;
const POSSESSION_VIEW_NEAR: f32 = 0.01;

/// Порт `FastMath.clamp`: в отличие от `f32::clamp` не паникует, если
/// `min > max` (безусловная замена из `PlayerCameraState`).
#[inline]
fn fast_math_clamp(value: f32, min: f32, max: f32) -> f32 {
    if value < min {
        min
    } else if value > max {
        max
    } else {
        value
    }
}

/// Порт пользовательских настроек `PlayerCameraState` (`Settings.java`).
///
/// Пока в порте нет экрана/файла настроек, поэтому значения — дефолты Java:
/// `MOUSE_SENSITIVITY = 1.0`, `MOUSE_INVERT = false`, `SCROLL_SPEED = 1.0`
/// (`Settings.java:163-166`). Все формулы движения/обзора берут их отсюда.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CameraSettings {
    /// `Setting.MOUSE_SENSITIVITY`.
    pub mouse_sensitivity: f32,
    /// `Setting.MOUSE_INVERT`: инвертирует наклон и колесо зума.
    pub mouse_invert: bool,
    /// `Setting.SCROLL_SPEED`: множитель скорости edge-scroll и клавиш.
    pub scroll_speed: f32,
}

impl Default for CameraSettings {
    fn default() -> Self {
        Self {
            mouse_sensitivity: 1.0,
            mouse_invert: false,
            scroll_speed: 1.0,
        }
    }
}

/// Порт `PlayerCamera.LENS_FOV_SCALE`:
/// `FastMath.tan(0.25f) * 2f`. В Rust `f32::tan` не const, поэтому функция.
#[inline]
fn lens_fov_scale() -> f32 {
    0.25f32.tan() * 2.0
}

/// Порт `Thing.Camera.CameraFlag`.
pub mod camera_flag {
    pub const DISABLE_YAW: u32 = 0x01;
    pub const DISABLE_ROLL: u32 = 0x02;
    pub const DISABLE_PITCH: u32 = 0x04;
    pub const DISABLE_ZOOM: u32 = 0x08;
    pub const DISABLE_VIEW_DISTANCE: u32 = 0x10;
    pub const DISABLE_LENS: u32 = 0x20;
    pub const DISABLE_MOVE: u32 = 0x40;
    pub const DISABLE_CHANGE: u32 = 0x80;
}

/// Порт `Thing.Camera.CameraMode` (сырые значения enum).
pub mod camera_mode {
    pub const UNKNOWN_1: u16 = 1;
    pub const POSSESSION: u16 = 2;
    pub const GAME: u16 = 3;
    pub const FAR: u16 = 4;
    pub const OVERHEAD: u16 = 5;
    pub const UNKNOWN_6: u16 = 6;
    pub const UNKNOWN_7: u16 = 7;
    pub const UNKNOWN_8: u16 = 8;
    pub const UNKNOWN_9: u16 = 9;
    pub const UNKNOWN_10: u16 = 10;
    pub const UNKNOWN_11: u16 = 11;
    pub const UNKNOWN_12: u16 = 12;
    pub const UNKNOWN_13: u16 = 13;
    pub const UNKNOWN_14: u16 = 14;
    pub const UNKNOWN_15: u16 = 15;
    pub const UNKNOWN_16: u16 = 16;
    pub const UNKNOWN_17: u16 = 17;
    pub const UNKNOWN_18: u16 = 18;
    pub const DEFAULT: u16 = u16::MAX;
}

/// Пресет камеры уровня (порт `Thing.Camera`).
///
/// В Java `PlayerCamera` хранит сам `Thing.Camera` и читает поля на лету.
/// Здесь те же поля, уже приведённые к величинам камеры.
#[derive(Debug, Clone, PartialEq)]
pub struct CameraPreset {
    /// Порт `focusHeightOf`: `position.z` записи (не `position.y`!).
    pub focus_height: f32,
    /// Порт `tiltOf`: `PI * anglePitch / 1024`.
    pub tilt: f32,
    /// Исходные углы записи (доли 1024), нужны `initialize()`.
    pub angle_yaw: u16,
    pub angle_roll: u16,
    pub angle_pitch: u16,
    pub zoom_min: f32,
    pub zoom_max: f32,
    /// Порт `setLens`: `lensValue`.
    pub lens: f32,
    /// Порт `initialize`: `cam.location.y = zoomValue`.
    pub height: f32,
    pub flags: u32,
}

impl CameraPreset {
    /// Порт `focusHeightOf`, `tiltOf` и полей `Thing.Camera`.
    pub fn from_thing(cam: &CameraThing) -> Self {
        Self {
            focus_height: cam.position[2],
            tilt: std::f32::consts::PI * cam.angle_pitch as f32 / 1024.0,
            angle_yaw: cam.angle_yaw,
            angle_roll: cam.angle_roll,
            angle_pitch: cam.angle_pitch,
            zoom_min: cam.zoom_value_min,
            zoom_max: cam.zoom_value_max,
            lens: cam.lens_value,
            height: cam.zoom_value,
            flags: cam.flags,
        }
    }

    /// Порт `EnumSet.contains`.
    pub fn has_flag(&self, flag: u32) -> bool {
        (self.flags & flag) != 0
    }
}

impl Default for CameraPreset {
    /// Аварийный пресет приложения, если в уровне нет камеры GAME.
    ///
    /// N12: Java `PlayerCamera(Camera, Thing.Camera)` бросает
    /// `RuntimeException("Very bad")`, если пресет `null`, — молчаливая
    /// подстановка этого пресета при загрузке уровня расходится с оригиналом.
    /// Оставлен только для placeholder камеры в `scene::run` (до загрузки
    /// уровня) и тестов. Загрузку уровня делать через
    /// [`PlayerCamera::new_for_level`] или [`PlayerCamera::try_for_level`].
    fn default() -> Self {
        Self {
            focus_height: 1.0,
            tilt: std::f32::consts::PI * 220.0 / 1024.0,
            angle_yaw: 0,
            angle_roll: 0,
            angle_pitch: 220,
            zoom_min: 0.0,
            zoom_max: 50.0,
            lens: 2.0,
            height: 10.0,
            flags: camera_flag::DISABLE_ROLL
                | camera_flag::DISABLE_PITCH
                | camera_flag::DISABLE_LENS,
        }
    }
}

/// Ошибка загрузки камеры уровня: в `Thing`-ах нет записи `CameraMode.GAME`.
///
/// Порт `RuntimeException("Very bad")` из конструктора Java
/// `PlayerCamera(Camera, Thing.Camera)` при `presets == null` (N12).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MissingGameCamera;

impl std::fmt::Display for MissingGameCamera {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // Текст исключения Java.
        f.write_str("Very bad")
    }
}

impl std::error::Error for MissingGameCamera {}

/// Порт `PlayerCameraState.getCameraPresets(Thing.CameraMode.GAME)`:
/// последняя запись GAME заменяет раннюю (обход с конца списка).
pub fn game_camera_preset(kwd: &KwdFile) -> Option<CameraPreset> {
    kwd.things.as_ref()?.iter().rev().find_map(|thing| match thing {
        Thing::Camera(cam) if cam.id == camera_mode::GAME => Some(CameraPreset::from_thing(cam)),
        _ => None,
    })
}

/// Порт полей перехода режимов камеры (`transitioning`, `transitionTime`, ...).
#[derive(Debug, Clone, Copy)]
struct CameraTransition {
    time: f32,
    duration: f32,
    from_tilt: f32,
    to_tilt: f32,
    from_lens: f32,
    to_lens: f32,
    from_height: f32,
    to_height: f32,
    from_focus_height: f32,
    to_focus_height: f32,
}

/// Порт `PlayerCamera`.
#[derive(Debug, Clone)]
pub struct PlayerCamera {
    /// Порт `Camera.location`.
    pub eye: [f32; 3],
    /// Порт `Camera.getLeft()` (колонка 0 поворота).
    pub left: [f32; 3],
    /// Порт `Camera.getUp()` (колонка 1).
    pub up: [f32; 3],
    /// Порт `Camera.getDirection()` (колонка 2).
    pub dir: [f32; 3],
    /// Высота фокусной плоскости из режима камеры.
    pub focus_height: f32,
    /// Порт поля `lens` (линза, не FOV).
    pub lens: f32,
    pub presets: CameraPreset,
    /// Границы карты в тайлах (порт `limit`).
    pub limit: [f32; 2],
    transition: Option<CameraTransition>,
    // Only the free keeper view can need a narrower projection on a small map.
    // Do not overwrite the mode lens (or leak this into a sweep or possession).
    map_fov_tan: Option<f32>,
    possession_projection: bool,
}

// --- Векторная математика jME (только используемые операции) ---

#[inline]
fn add(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}

#[inline]
fn sub(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

#[inline]
fn mul(a: [f32; 3], s: f32) -> [f32; 3] {
    [a[0] * s, a[1] * s, a[2] * s]
}

#[inline]
fn dot(a: [f32; 3], b: [f32; 3]) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

#[inline]
fn cross(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

#[inline]
fn length(a: [f32; 3]) -> f32 {
    dot(a, a).sqrt()
}

/// Порт `Matrix3f.fromAngleNormalAxis(angle, axis)` + `mult(vector, vector)`.
/// Ось должна быть единичной.
#[inline]
fn rotate_axis(v: [f32; 3], axis: [f32; 3], angle: f32) -> [f32; 3] {
    let (sin, cos) = angle.sin_cos();
    add(
        add(mul(v, cos), mul(cross(axis, v), sin)),
        mul(axis, dot(axis, v) * (1.0 - cos)),
    )
}

/// Порт `Quaternion.fromAngles` (x-z-y extrinsic, y-z'-x" intrinsic).
#[derive(Debug, Clone, Copy)]
pub(crate) struct Quat {
    x: f32,
    y: f32,
    z: f32,
    w: f32,
}

impl Quat {
    fn from_angles(x_angle: f32, y_angle: f32, z_angle: f32) -> Self {
        let sin_z_half = (z_angle * 0.5).sin();
        let cos_z_half = (z_angle * 0.5).cos();
        let sin_y_half = (y_angle * 0.5).sin();
        let cos_y_half = (y_angle * 0.5).cos();
        let sin_x_half = (x_angle * 0.5).sin();
        let cos_x_half = (x_angle * 0.5).cos();

        let cos_yx_cos_z = cos_y_half * cos_z_half;
        let sin_yx_sin_z = sin_y_half * sin_z_half;
        let cos_yx_sin_z = cos_y_half * sin_z_half;
        let sin_yx_cos_z = sin_y_half * cos_z_half;

        let mut q = Self {
            w: cos_yx_cos_z * cos_x_half - sin_yx_sin_z * sin_x_half,
            x: cos_yx_cos_z * sin_x_half + sin_yx_sin_z * cos_x_half,
            y: sin_yx_cos_z * cos_x_half + cos_yx_sin_z * sin_x_half,
            z: cos_yx_sin_z * cos_x_half - sin_yx_cos_z * sin_x_half,
        };
        q.normalize();
        q
    }

    fn normalize(&mut self) {
        let n = (self.x * self.x + self.y * self.y + self.z * self.z + self.w * self.w).sqrt();
        self.x /= n;
        self.y /= n;
        self.z /= n;
        self.w /= n;
    }

    /// jME's Quaternion.fromRotationMatrix, given its three rotation columns.
    pub(crate) fn from_axes(left: [f32; 3], up: [f32; 3], dir: [f32; 3]) -> Self {
        let unit = |v| {
            let n = length(v);
            if n > 0.0 && n != 1.0 { mul(v, 1.0 / n) } else { v }
        };
        let [m00, m10, m20] = unit(left);
        let [m01, m11, m21] = unit(up);
        let [m02, m12, m22] = unit(dir);
        let trace = m00 + m11 + m22;
        let (x, y, z, w) = if trace >= 0.0 {
            let s = (1.0 + trace).sqrt() * 2.0;
            ((m21-m12)/s, (m02-m20)/s, (m10-m01)/s, s*0.25)
        } else if m00 > m11 && m00 > m22 {
            let s = (1.0 + m00 - m11 - m22).sqrt() * 2.0;
            (s*0.25, (m01+m10)/s, (m02+m20)/s, (m21-m12)/s)
        } else if m11 > m22 {
            let s = (1.0 + m11 - m00 - m22).sqrt() * 2.0;
            ((m01+m10)/s, s*0.25, (m12+m21)/s, (m02-m20)/s)
        } else {
            let s = (1.0 + m22 - m00 - m11).sqrt() * 2.0;
            ((m02+m20)/s, (m12+m21)/s, s*0.25, (m10-m01)/s)
        };
        let mut q = Self { x, y, z, w };
        q.normalize();
        q
    }

    /// Shortest arc, with jME's 0.9 threshold for close keyframes.
    pub(crate) fn slerp(self, b: Self, t: f32) -> Self {
        let dot = self.x * b.x + self.y * b.y + self.z * b.z + self.w * b.w;
        let cos = dot.abs().min(1.0);
        let (a, b_weight) = if cos < 0.9 {
            let theta = cos.acos();
            (((1.0-t)*theta).sin()/theta.sin(), (t*theta).sin()/theta.sin())
        } else {
            (1.0 - t, t)
        };
        let b_weight = if dot < 0.0 { -b_weight } else { b_weight };
        let mut q = Self {
            x: a*self.x + b_weight*b.x,
            y: a*self.y + b_weight*b.y,
            z: a*self.z + b_weight*b.z,
            w: a*self.w + b_weight*b.w,
        };
        q.normalize();
        q
    }

    pub(crate) fn axes(self) -> [[f32; 3]; 3] {
        [self.column0(), self.column1(), self.column2()]
    }

    /// Порт `Quaternion.getRotationColumn(0)`.
    fn column0(&self) -> [f32; 3] {
        let (x, y, z, w) = (self.x, self.y, self.z, self.w);
        [
            1.0 - 2.0 * (y * y + z * z),
            2.0 * (x * y + z * w),
            2.0 * (x * z - y * w),
        ]
    }

    /// Порт `Quaternion.getRotationColumn(1)`.
    fn column1(&self) -> [f32; 3] {
        let (x, y, z, w) = (self.x, self.y, self.z, self.w);
        [
            2.0 * (x * y - z * w),
            1.0 - 2.0 * (x * x + z * z),
            2.0 * (y * z + x * w),
        ]
    }

    /// Порт `Quaternion.getRotationColumn(2)`.
    fn column2(&self) -> [f32; 3] {
        let (x, y, z, w) = (self.x, self.y, self.z, self.w);
        [
            2.0 * (x * z + y * w),
            2.0 * (y * z - x * w),
            1.0 - 2.0 * (x * x + y * y),
        ]
    }
}

impl PlayerCamera {
    /// Порт `PlayerCamera(Camera, Thing.Camera)` + `initialize()`.
    pub fn new(presets: CameraPreset, limit: [f32; 2]) -> Self {
        let mut cam = Self {
            eye: [0.0; 3],
            left: [1.0, 0.0, 0.0],
            up: [0.0, 1.0, 0.0],
            dir: [0.0, 0.0, 1.0],
            focus_height: 0.0,
            lens: 1.0,
            presets,
            limit,
            transition: None,
            map_fov_tan: None,
            possession_projection: false,
        };
        cam.initialize();
        cam
    }

    /// Загрузка камеры уровня: порт `new PlayerCamera(cam, Thing.Camera GAME)`.
    ///
    /// N12: в Java отсутствие камеры GAME (`presets == null`) сразу бросает
    /// `RuntimeException("Very bad")`. Это непроверяемое исключение, и
    /// продолжать без камеры нельзя, поэтому Rust-аналог — паника с тем же
    /// текстом. Там, где нужен контролируемый выход, используйте
    /// [`Self::try_for_level`].
    #[track_caller]
    pub fn new_for_level(kwd: &KwdFile, limit: [f32; 2]) -> Self {
        match Self::try_for_level(kwd, limit) {
            Ok(camera) => camera,
            Err(error) => panic!("{error}"),
        }
    }

    /// Проверяемый вариант [`Self::new_for_level`]: `Err`, если камеры GAME нет.
    pub fn try_for_level(kwd: &KwdFile, limit: [f32; 2]) -> Result<Self, MissingGameCamera> {
        let preset = game_camera_preset(kwd).ok_or(MissingGameCamera)?;
        Ok(Self::new(preset, limit))
    }

    /// Порт `initialize()`: ориентация из углов записи камеры, позиция
    /// `(0, zoomValue, 0)`, фокус и линза из пресета.
    pub fn initialize(&mut self) {
        let q = Quat::from_angles(
            std::f32::consts::PI * (0.5 - self.presets.angle_pitch as f32 / 1024.0),
            std::f32::consts::PI * (0.75 + self.presets.angle_yaw as f32 / 1024.0),
            std::f32::consts::PI * (self.presets.angle_roll as f32 / 1024.0),
        );
        self.left = q.column0();
        self.up = q.column1();
        self.dir = q.column2();
        self.eye = [0.0, self.presets.height, 0.0];
        self.focus_height = self.presets.focus_height;
        self.lens = self.presets.lens;
        self.map_fov_tan = None;
        self.possession_projection = false;
    }

    /// In-game Cinematic(Main, ..., start) raises the action-point centre to
    /// floor level before applying the KCS offset. Menu sweeps already provide
    /// their own 3D origin and must not receive this offset twice.
    pub(crate) fn apply_game_sweep_entry(&mut self, entry: &KcsEntry, action_point: [f32; 2]) {
        self.apply_sweep_entry(entry, [action_point[0], ok_game::world::FLOOR_HEIGHT, action_point[1]]);
    }

    /// Порт `Cinematic.applyCameraSweepEntry` вместе с конверсией записи
    /// `ConvertPaths`: оси KCS переводятся в jME-систему
    /// (`ConversionUtils.convertVector`: `(x, -z, y)`), из них собирается
    /// та же матрица, что Java превращает в кватернион камеры; здесь
    /// кватернион не нужен — в поля ложатся её колонки, как в
    /// [`Self::initialize`]. Камера ставится на `start_location` плюс
    /// позиция записи (`MainMenuState` передаёт туда стартовую точку
    /// игрока с `FLOOR_HEIGHT` по Y). FOV записи — в радианах (Java
    /// хранит градусы `RAD_TO_DEG*lens` и отдаёт их в
    /// `setFrustumPerspective`); поле линзы восстанавливается из него.
    pub fn apply_sweep_entry(&mut self, entry: &KcsEntry, start_location: [f32; 3]) {
        fn convert(v: [f32; 3]) -> [f32; 3] {
            [v[0], -v[2], v[1]]
        }
        let direction = convert(entry.direction);
        let left = convert(entry.left);
        let up = convert(entry.up);
        self.left = [-direction[0], direction[1], direction[2]];
        self.up = [left[0], -left[1], -left[2]];
        self.dir = [-up[0], up[1], up[2]];
        let position = convert(entry.position);
        self.eye = [
            start_location[0] + position[0],
            start_location[1] + position[1],
            start_location[2] + position[2],
        ];
        self.set_sweep_fov(entry.lens);
    }

    /// KCS interpolates the angle of view, not the derived focal length.
    /// Java PossessionCameraState uses a separate 45-degree, 15-tile frustum.
    pub(crate) fn set_possession_fov(&mut self) {
        self.set_sweep_fov(45.0_f32.to_radians());
        self.possession_projection = true;
    }

    pub(crate) fn clip_planes(&self) -> (f32, f32) {
        if self.possession_projection {
            (POSSESSION_VIEW_NEAR, POSSESSION_VIEW_FAR)
        } else {
            (VIEW_NEAR, VIEW_FAR)
        }
    }

    pub(crate) fn set_sweep_fov(&mut self, radians: f32) {
        self.possession_projection = false;
        self.lens = lens_fov_scale() / (radians * 0.5).tan();
        self.map_fov_tan = None;
    }

    /// Порт `focusHeightOf` для переключения режима.
    pub fn focus_height_of(&self) -> f32 {
        self.focus_height
    }

    /// Порт `tiltOf(mode)`.
    fn tilt_of(mode: &CameraPreset) -> f32 {
        mode.tilt
    }

    /// D3D9's view uses up × forward for positive screen X. Pass its
    /// X/Z components to audio so panning follows the visible world.
    pub(crate) fn audio_right(&self) -> [f32; 2] {
        let right = cross(self.up, self.dir);
        let l = length(right);
        if !l.is_finite() || l <= f32::EPSILON { return [1.0, 0.0] }
        [right[0] / l, right[2] / l]
    }

    /// Порт `setLens`: FOV в радианах (Java переводит в градусы для jME).
    pub fn fov(&self) -> f32 {
        2.0 * self.map_fov_tan.unwrap_or_else(|| lens_fov_scale() / self.lens).atan()
    }

    /// Порт `setLens`: FOV в градусах (как уходит в `cam.setFrustumPerspective`).
    pub fn fov_degrees(&self) -> f32 {
        self.fov().to_degrees()
    }

    /// ReaperChaseCamera: retain the viewing axis and ease toward the chest.
    /// Translating the current eye toward the framed eye is equivalent to
    /// Java's separate interpolation of the chest-plane intersection and height.
    pub(crate) fn chase_gem_reaper(&mut self, feet: [f32; 3], height: f32, dt: f32) {
        let half_visible = (self.fov() * 0.5).tan() * 0.75;
        if !height.is_finite() || height <= 0.0 || !dt.is_finite() || dt <= 0.0
            || !half_visible.is_finite() || half_visible <= 0.0
            || feet.iter().chain(self.dir.iter()).any(|v| !v.is_finite()) {
            return;
        }
        let chase = (2.0 * dt).min(1.0);
        let distance = height / half_visible;
        let chest = [feet[0], feet[1] + 0.5 * height, feet[2]];
        for (i, coordinate) in chest.into_iter().enumerate() {
            let framed = coordinate - distance * self.dir[i];
            self.eye[i] += chase * (framed - self.eye[i]);
        }
    }

    /// Keep the entire *interactive keeper view* over the map, not just the
    /// focus point that Java's move() clips. Re-evaluate after input, including
    /// map jumps, zoom, roll, camera-mode blends and viewport changes. None
    /// releases the projection for authored cameras without touching their pose.
    pub(crate) fn constrain_map_view(&mut self, aspect: Option<f32>) {
        self.map_fov_tan = None;
        let Some(aspect) = aspect.filter(|a| a.is_finite() && *a > 0.0) else { return };
        if self.limit.iter().any(|n| !n.is_finite() || *n < 1.0)
            || !self.lens.is_finite() || self.lens <= 0.0
        {
            return;
        }
        let requested = lens_fov_scale() / self.lens;
        // Tile i is centred at i, not i + 0.5. Stay half a tile inside the
        // outer edge so the viewer cannot see around displaced rock geometry.
        // Retain a finite interior even for a one-tile map.
        let inset = self.limit.map(|n| 0.5f32.min(n * 0.25));
        let low = inset.map(|m| m - 0.5);
        let high = std::array::from_fn(|i| self.limit[i] - 0.5 - inset[i]);
        let bounds = |cam: &Self, tan: f32| cam.map_eye_bounds(aspect, tan, low, high);
        let ranges = if let Some(ranges) = bounds(self, requested) {
            ranges
        } else {
            // A translation alone cannot fit an oversized or horizon-crossing
            // frustum. Keep the orientation and tighten only the effective FOV.
            // If even the centre ray cannot span the terrain before the far
            // plane, fall back to looking down at the same point (tiny/custom maps).
            if bounds(self, 0.0).is_none() {
                let focus = self.look_at_point();
                if !focus.into_iter().all(f32::is_finite) {
                    return;
                }
                let min_height = self.focus_height.max(0.0) + 0.1;
                if min_height > VIEW_FAR - 0.1 { return; }
                let height = self.eye[1].clamp(min_height, VIEW_FAR - 0.1);
                self.place(focus, self.current_yaw(), 0.0, height);
            }
            let Some(mut fit) = bounds(self, 0.0) else { return };
            let (mut good, mut bad) = (0.0, requested);
            for _ in 0..18 {
                let mid = (good + bad) * 0.5;
                if let Some(ranges) = bounds(self, mid) {
                    good = mid;
                    fit = ranges;
                } else {
                    bad = mid;
                }
            }
            if good <= 0.0 { return; }
            self.map_fov_tan = Some(good);
            fit
        };
        self.eye[0] = self.eye[0].clamp(ranges[0][0], ranges[0][1]);
        self.eye[2] = self.eye[2].clamp(ranges[1][0], ranges[1][1]);
    }

    /// Feasible eye X/Z intervals: all four perspective corner rays must land
    /// within both the underfloor and the top of the (deformed) perimeter.
    /// For downward rays the corner extrema bound the whole projected quad;
    /// checking both planes covers the intermediate terrain heights as well.
    fn map_eye_bounds(&self, aspect: f32, tan: f32, low: [f32; 2], high: [f32; 2])
        -> Option<[[f32; 2]; 2]>
    {
        use ok_game::world::{TOP_HEIGHT, UNDERFLOOR_HEIGHT};
        let mut ranges = [[f32::NEG_INFINITY, f32::INFINITY]; 2];
        for sx in [-tan * aspect, tan * aspect] {
            for sy in [-tan, tan] {
                // D3D's look_at frame is (up × dir, up, dir). Interactive
                // PlayerCamera maintains this orthonormal basis, including roll.
                let ray = add(self.dir, add(mul(self.left, sx), mul(self.up, sy)));
                if ray[1] >= -1.0e-6 {
                    return None;
                }
                let t_floor = (UNDERFLOOR_HEIGHT - self.eye[1]) / ray[1];
                if !(0.0..VIEW_FAR).contains(&t_floor) {
                    return None;
                }
                let t_top = ((TOP_HEIGHT + 0.5 - self.eye[1]) / ray[1]).max(0.0);
                for t in [t_floor, t_top] {
                    for (axis, component) in [0, 2].into_iter().enumerate() {
                        let offset = ray[component] * t;
                        ranges[axis][0] = ranges[axis][0].max(low[axis] - offset);
                        ranges[axis][1] = ranges[axis][1].min(high[axis] - offset);
                    }
                }
            }
        }
        ranges.iter().all(|r| r[0] <= r[1]).then_some(ranges)
    }

    /// Порт `currentTilt()`.
    pub fn current_tilt(&self) -> f32 {
        (-self.dir[1]).clamp(-1.0, 1.0).acos()
    }

    /// Порт `currentYaw()`.
    pub fn current_yaw(&self) -> f32 {
        let mut facing = self.dir;
        if facing[0] * facing[0] + facing[2] * facing[2] < 1e-4 {
            // Смотрим строго вниз — верх экрана задаёт направление.
            facing = self.up;
        }
        facing[0].atan2(facing[2])
    }

    /// Порт `place(lookAt, yaw, tilt, height)` (без крена).
    fn place(&mut self, look_at: [f32; 2], yaw: f32, tilt: f32, height: f32) {
        let (sin_tilt, cos_tilt) = tilt.sin_cos();
        let forward = [yaw.sin(), 0.0, yaw.cos()];

        let dir = add(mul(forward, sin_tilt), [0.0, -cos_tilt, 0.0]);
        let up = add(mul(forward, cos_tilt), [0.0, sin_tilt, 0.0]);
        let left = cross(up, dir);

        let distance = (height - self.focus_height) / cos_tilt;
        self.left = left;
        self.up = up;
        self.dir = dir;
        self.eye = sub([look_at[0], self.focus_height, look_at[1]], mul(dir, distance));
    }

    /// Порт `switchTo(mode, seconds)`.
    pub fn switch_to(&mut self, mode: CameraPreset, seconds: f32) {
        let from_tilt = self.current_tilt();
        let to_tilt = Self::tilt_of(&mode);
        let from_lens = self.lens;
        let to_lens = mode.lens;
        let from_height = self.eye[1];
        // Порт `FastMath.clamp`: при `zoom_min > zoom_max` Java не падает.
        let to_height = fast_math_clamp(
            from_height * to_lens / from_lens,
            mode.zoom_min,
            mode.zoom_max,
        );
        let from_focus_height = self.focus_height;
        let to_focus_height = mode.focus_height;

        self.presets = mode;
        self.transition = Some(CameraTransition {
            time: 0.0,
            duration: seconds,
            from_tilt,
            to_tilt,
            from_lens,
            to_lens,
            from_height,
            to_height,
            from_focus_height,
            to_focus_height,
        });
        // Порт: `update(0f)` сразу применяет начальное состояние перехода.
        self.update(0.0);
    }

    /// Порт `update(tpf)`: продвигает переход режимов камеры.
    pub fn update(&mut self, tpf: f32) {
        let Some(mut transition) = self.transition else {
            return;
        };
        transition.time += tpf;
        let t = if transition.duration > 0.0 {
            (transition.time / transition.duration).min(1.0)
        } else {
            1.0
        };
        let transitioning = t < 1.0;

        let look_at = self.look_at_point();
        let yaw = self.current_yaw();
        let lerp = |a: f32, b: f32| a + (b - a) * t;

        self.focus_height = lerp(transition.from_focus_height, transition.to_focus_height);
        self.lens = lerp(transition.from_lens, transition.to_lens);
        self.place(
            look_at,
            yaw,
            lerp(transition.from_tilt, transition.to_tilt),
            lerp(transition.from_height, transition.to_height),
        );

        self.transition = if transitioning {
            Some(transition)
        } else {
            None
        };
    }

    /// Порт `zoom(value)`: движение вдоль направления взгляда.
    pub fn zoom(&mut self, value: f32) {
        if self.presets.has_flag(camera_flag::DISABLE_ZOOM) {
            return;
        }
        let cos_tilt = Self::tilt_of(&self.presets).cos().max(1e-3);
        let min_distance = ((self.presets.zoom_min - self.focus_height) / cos_tilt).max(0.0);
        let max_distance = min_distance.max(
            (self.presets.zoom_max - self.focus_height) / cos_tilt,
        );
        let distance = length(sub(self.look_at_3d(), self.eye));

        let requested = value;
        let value = if value > 0.0 {
            value.min(distance - min_distance)
        } else {
            value.max(distance - max_distance)
        };
        if value == 0.0 || value.signum() != requested.signum() {
            return;
        }
        self.eye = add(self.eye, mul(self.dir, value));
    }

    /// Порт `move(dx, dz)`: стрейф по плоскости карты.
    ///
    /// Как и оригинал, применяет либо `dx`, либо `dz`, но не оба сразу.
    pub fn r#move(&mut self, dx: f32, dz: f32) {
        let mut vel = self.left;
        if dx != 0.0 {
            vel = mul(vel, dx);
        } else if dz != 0.0 {
            // Порт `vel.crossLocal(Vector3f.UNIT_Y).multLocal(dz)`.
            vel = mul(cross(vel, [0.0, 1.0, 0.0]), dz);
        }

        let mut look = self.look_at_3d();
        look = add(look, vel);

        // Порт проверки `limit`.
        if look[0] > self.limit[0] * TILE_WIDTH {
            look[0] = self.limit[0] * TILE_WIDTH;
        } else if look[0] < 0.0 {
            look[0] = 0.0;
        }
        if look[2] > self.limit[1] * TILE_WIDTH {
            look[2] = self.limit[1] * TILE_WIDTH;
        } else if look[2] < 0.0 {
            look[2] = 0.0;
        }

        // Порт `setLookAt(Vector3f)`: сдвигаем камеру так, чтобы точка взгляда
        // попала в новую позицию; ориентация не меняется.
        // Java's setLookAt(Vector3f) discards Y. With roll, left.y is
        // nonzero: applying it would lift or sink the camera on side-scroll.
        self.set_look_at_3d(look);
    }

    /// Порт `rotateAround(value)`.
    pub fn rotate_around(&mut self, value: f32) {
        let axis = [0.0, 1.0, 0.0];
        let look = self.look_at_3d();
        let pos = sub(self.eye, look);

        self.up = rotate_axis(self.up, axis, value);
        self.left = rotate_axis(self.left, axis, value);
        self.dir = rotate_axis(self.dir, axis, value);
        let pos = rotate_axis(pos, axis, value);

        self.eye = add(look, pos);
    }

    /// Порт `resetYawToNorth()` (`PlayerCamera.java:292-295`): поворот вокруг
    /// точки взгляда до yaw 0 в `MinimapCoordinates.cameraYawRadians`
    /// (`atan2(dir.x, dir.z) + PI`, `MinimapCoordinates.java:64-67`).
    /// Наклон и точка взгляда сохраняются (`rotateAround` их не меняет).
    /// В Java вызывается при закрытии полноэкранной карты
    /// (`FullscreenMapState.close`).
    pub fn reset_yaw_to_north(&mut self) {
        // Rotating by +a about Y adds a to the yaw (см. `current_yaw`).
        let yaw = self.dir[0].atan2(self.dir[2]) + std::f32::consts::PI;
        self.rotate_around(-yaw);
    }

    /// Порт `pitch(value)`: поворот вокруг левой оси, если режим не запрещает.
    pub fn pitch(&mut self, value: f32) {
        if !self.presets.has_flag(camera_flag::DISABLE_PITCH) {
            self.rotate(value, self.left);
        }
    }

    /// Порт `pitchAround(value)`: наклон вокруг точки взгляда.
    ///
    /// Положительное значение смотрит ниже; если `dir.y` выходит за
    /// `[-0.98, -0.2]`, поворот отбрасывается целиком.
    pub fn pitch_around(&mut self, value: f32) {
        let look = self.look_at_3d();
        let pos = sub(self.eye, look);
        let axis = self.left;

        let up = rotate_axis(self.up, axis, value);
        let left = rotate_axis(self.left, axis, value);
        let dir = rotate_axis(self.dir, axis, value);

        if dir[1] > MAX_PITCH_DIRECTION_Y || dir[1] < MIN_PITCH_DIRECTION_Y {
            return;
        }
        let pos = rotate_axis(pos, axis, value);

        self.up = up;
        self.left = left;
        self.dir = dir;
        self.eye = add(look, pos);
    }

    /// Порт `rollFree(value)`: крен без проверки флагов режима.
    pub fn roll_free(&mut self, value: f32) {
        self.rotate(value, self.dir);
    }

    /// Порт `roll(value)`: крен, если режим не запрещает.
    pub fn roll(&mut self, value: f32) {
        if !self.presets.has_flag(camera_flag::DISABLE_ROLL) {
            self.rotate(value, self.dir);
        }
    }

    /// Порт `rotate(value, axis)`: поворот осей на месте (позиция не меняется).
    fn rotate(&mut self, value: f32, axis: [f32; 3]) {
        self.up = rotate_axis(self.up, axis, value);
        self.left = rotate_axis(self.left, axis, value);
        self.dir = rotate_axis(self.dir, axis, value);
    }

    /// Порт `getLookAtPoint()`.
    pub fn look_at_point(&self) -> [f32; 2] {
        let t = (self.focus_height - self.eye[1]) / self.dir[1];
        let p = add(self.eye, mul(self.dir, t));
        [p[0], p[2]]
    }

    /// Порт `getLookAt()`.
    pub fn look_at_3d(&self) -> [f32; 3] {
        // Вселение (`PossessionCameraState`): направление может быть
        // горизонтальным или вверх — пересечение с фокусной плоскостью
        // уходит в бесконечность/за спину. Для таких направлений точка
        // взгляда — на фиксированной дистанции вдоль направления
        // (`VIEW_DISTANCE_TILES = 15` у Java). Обычная GAME-камера всегда
        // смотрит вниз (`dir.y` заметно отрицателен), поэтому её путь
        // не меняется.
        if self.dir[1] >= -0.01 {
            return [
                self.eye[0] + self.dir[0] * 15.0,
                self.eye[1] + self.dir[1] * 15.0,
                self.eye[2] + self.dir[2] * 15.0,
            ];
        }
        let l = self.look_at_point();
        [l[0], self.focus_height, l[1]]
    }

    /// Порт `setLookAt(Vector2f)`: сдвиг камеры к новой точке взгляда.
    pub fn set_look_at(&mut self, position: [f32; 2]) {
        let current = self.look_at_point();
        self.eye[0] += position[0] - current[0];
        self.eye[2] += position[1] - current[1];
    }

    /// Порт `setLookAt(Vector3f)`.
    pub fn set_look_at_3d(&mut self, position: [f32; 3]) {
        self.set_look_at([position[0], position[2]]);
    }

    /// Порт `getHeight()`.
    pub fn get_height(&self) -> f32 {
        self.eye[1]
    }

    /// Порт `setHeight(height)` (оригинал именно добавляет высоту).
    pub fn set_height(&mut self, height: f32) {
        self.eye[1] += height;
    }

    /// Порт `setLimit(Vector2f)`.
    pub fn set_limit(&mut self, limit: [f32; 2]) {
        self.limit = limit;
    }

    /// Порт `getLimit()`.
    pub fn get_limit(&self) -> [f32; 2] {
        self.limit
    }

    /// Удобный доступ к точке взгляда на фокусной плоскости.
    pub fn look_at(&self) -> [f32; 2] {
        self.look_at_point()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Пресет как у камеры GAME в Alcatraz.kwd:
    /// position=(0,0,1), zoom=10, lens=2, pitch=220, roll=0.
    fn alcatraz_preset() -> CameraPreset {
        CameraPreset {
            focus_height: 1.0,
            tilt: std::f32::consts::PI * 220.0 / 1024.0,
            angle_yaw: 0,
            angle_roll: 0,
            angle_pitch: 220,
            zoom_min: 3.0,
            zoom_max: 29.0,
            lens: 2.0,
            height: 10.0,
            flags: camera_flag::DISABLE_ROLL
                | camera_flag::DISABLE_PITCH
                | camera_flag::DISABLE_LENS,
        }
    }

    #[test]
    fn gem_chase_tracks_world_height_and_is_independent_of_zoom_and_map_edges() {
        let mut cam = PlayerCamera::new(alcatraz_preset(), [61.0, 61.0]);
        let feet = [12.0, 3.0, 44.0];
        let (start, axis) = (cam.eye, cam.dir);
        cam.chase_gem_reaper(feet, 2.0, 0.25);
        let middle = cam.eye;
        cam.chase_gem_reaper(feet, 2.0, 1.0);
        let distance = 2.0 / (0.75 * (cam.fov() * 0.5).tan());
        for i in 0..3 {
            assert!((middle[i] - 0.5*(start[i]+cam.eye[i])).abs() < 1e-4);
            assert!((cam.eye[i]+axis[i]*distance-[12.0,4.0,44.0][i]).abs() < 1e-4);
        }
        assert_eq!(axis, cam.dir);
        let before = cam.eye;
        cam.chase_gem_reaper(feet, f32::NAN, 1.0);
        assert_eq!(before, cam.eye);
    }

    #[test]
    fn audio_right_tracks_camera_yaw_in_the_rendered_coordinate_system() {
        let mut cam = PlayerCamera::new(alcatraz_preset(), [61.0,61.0]);
        cam.up = [0.,1.,0.];
        cam.dir = [0.,0.,1.];
        assert_eq!(cam.audio_right(),[1.,0.]);
        cam.dir = [1.,0.,0.];
        assert_eq!(cam.audio_right(),[0.,-1.]);
        cam.dir = [0.,0.,-1.];
        assert_eq!(cam.audio_right(),[-1.,0.]);
    }

    #[test]
    fn fov_at_lens_two_is_half_radian() {
        // 2 * atan(tan(0.25)) == 0.5 рад.
        let cam = PlayerCamera::new(alcatraz_preset(), [61.0, 61.0]);
        assert!((cam.fov() - 0.5).abs() < 1e-6);
    }

    #[test]
    fn initialize_matches_jme_angles() {
        let cam = PlayerCamera::new(alcatraz_preset(), [61.0, 61.0]);
        // Для pitch=220, yaw=0, roll=0 у jME получается такой direction:
        // x = 0.4418, y = -0.7807, z = -0.4418 (проверено формулой
        // Quaternion.fromAngles + getRotationColumn(2)).
        assert!((cam.dir[0] - 0.4418).abs() < 1e-3, "dir={:?}", cam.dir);
        assert!((cam.dir[1] + 0.7807).abs() < 1e-3, "dir={:?}", cam.dir);
        assert!((cam.dir[2] + 0.4418).abs() < 1e-3, "dir={:?}", cam.dir);
        assert!((cam.eye[1] - 10.0).abs() < 1e-5);
        assert!((cam.focus_height - 1.0).abs() < 1e-5);
    }

    #[test]
    fn cinematic_rotation_matches_jme_slerp_with_roll() {
        // Numeric oracle: jme3-core 3.9.0-stable Quaternion.slerp/getRotationColumn.
        let [al, au, ad] = Quat::from_angles(0.2, -0.4, 0.8).axes();
        let [bl, bu, bd] = Quat::from_angles(-2.0, 0.9, -0.7).axes();
        let a = Quat::from_axes(al, au, ad);
        let b = Quat::from_axes(bl, bu, bd);
        let expected = [[0.67695856, 0.5556777, -0.4826483],
                        [-0.73168343, 0.43698657, -0.52314633],
                        [-0.07978986, 0.70729417, 0.702402]];
        for (axis, java) in a.slerp(b, 0.37).axes().iter().zip(expected) {
            assert!(length(sub(*axis, java)) < 2e-6);
        }
    }

    #[test]
    fn scripted_sweep_preserves_authored_height_above_floor_at_different_action_points() {
        let mut cam = PlayerCamera::new(alcatraz_preset(), [80.0, 80.0]);
        for (ap, dz) in [([3.5, 12.0], -0.25), ([55.0, 1.5], -3.0)] {
            let entry = KcsEntry {
                position: [0.125, -0.25, dz],
                direction: [-1.0, 0.0, 0.0], left: [0.0, 0.0, 1.0],
                up: [0.0, 1.0, 0.0], lens: 1.1, near: 0.0,
            };
            cam.apply_game_sweep_entry(&entry, ap);
            assert_eq!(cam.eye, [ap[0] + 0.125, 1.0 - dz, ap[1] - 0.25]);
            assert_eq!([cam.left, cam.up, cam.dir], [[1.,0.,0.], [0.,1.,0.], [0.,0.,1.]]);
        }
    }

    #[test]
    fn sweep_entry_matches_engine_path_251_last() {
        // Последняя запись EnginePath251.kcs из Paths.WAD (как в файле).
        let entry = KcsEntry {
            position: [-0.00039703, -1.5049565, -0.86223626],
            direction: [0.999_999_8, -0.000_661, 0.0],
            left: [0.000_519_06, 0.785_265_45, 0.619_158_9],
            up: [-0.000_409_26, -0.619_158_8, 0.785_265_7],
            lens: 1.3247049,
            near: 3600.0,
        };
        let mut cam = PlayerCamera::new(alcatraz_preset(), [7.0, 14.0]);
        // Стартовая точка FrontEnd3DLevel: (3, FLOOR_HEIGHT=1, 12).
        cam.apply_sweep_entry(&entry, [3.0, 1.0, 12.0]);
        assert!((cam.eye[0] - 2.99960).abs() < 1e-4, "eye={:?}", cam.eye);
        assert!((cam.eye[1] - 1.86224).abs() < 1e-4, "eye={:?}", cam.eye);
        assert!((cam.eye[2] - 10.49504).abs() < 1e-4, "eye={:?}", cam.eye);
        // Направление — вниз и на −Z (на север карты от стартовой точки).
        assert!(cam.dir[1] < -0.78 && cam.dir[2] < -0.61, "dir={:?}", cam.dir);
        assert!((cam.fov_degrees() - 75.9).abs() < 0.01, "fov={}", cam.fov_degrees());
    }

    #[test]
    fn set_look_at_points_camera_at_tile() {
        let mut cam = PlayerCamera::new(alcatraz_preset(), [61.0, 61.0]);
        cam.set_look_at([12.0, 34.0]);
        let look = cam.look_at_point();
        assert!((look[0] - 12.0).abs() < 1e-4, "look={look:?}");
        assert!((look[1] - 34.0).abs() < 1e-4, "look={look:?}");
        // Высота при сдвиге не меняется.
        assert!((cam.eye[1] - 10.0).abs() < 1e-5);
    }

    #[test]
    fn place_straight_down_uses_height() {
        let mut cam = PlayerCamera::new(alcatraz_preset(), [61.0, 61.0]);
        cam.place([10.0, 20.0], 0.0, 0.0, 10.0);
        assert!((cam.eye[0] - 10.0).abs() < 1e-5);
        assert!((cam.eye[1] - 10.0).abs() < 1e-5);
        assert!((cam.eye[2] - 20.0).abs() < 1e-5);
        assert!((cam.dir[1] + 1.0).abs() < 1e-5);
        // up при взгляде вниз — +Z.
        assert!((cam.up[2] - 1.0).abs() < 1e-5);
    }

    #[test]
    fn pitch_around_rejects_out_of_range() {
        let mut cam = PlayerCamera::new(alcatraz_preset(), [61.0, 61.0]);
        cam.place([0.0, 0.0], 0.0, std::f32::consts::FRAC_PI_3, 10.0);
        let before = cam.dir;
        // Сильно вниз: dir.y станет меньше -0.98 — поворот отбрасывается.
        cam.pitch_around(1.2);
        assert_eq!(before, cam.dir);
    }

    #[test]
    fn zoom_in_lowers_height_and_keeps_look_at() {
        let mut cam = PlayerCamera::new(alcatraz_preset(), [61.0, 61.0]);
        cam.set_look_at([12.0, 34.0]);
        let before_height = cam.eye[1];
        let before_look = cam.look_at_point();
        cam.zoom(1.0);
        assert!(cam.eye[1] < before_height);
        let after_look = cam.look_at_point();
        assert!((after_look[0] - before_look[0]).abs() < 1e-4);
        assert!((after_look[1] - before_look[1]).abs() < 1e-4);
    }

    // Independent oracle: build the same look-at frame as the GPU from
    // eye/target/up, NOT the extents or left vector used by the clamp.
    fn assert_view_on_terrain(cam: &PlayerCamera, aspect: f32) {
        let norm = |v| mul(v, 1.0 / length(v));
        let forward = norm(sub(cam.look_at_3d(), cam.eye));
        let right = norm(cross(cam.up, forward));
        let up = cross(forward, right);
        let tan = (cam.fov() / 2.0).tan();
        for u in [-1.0, 0.0, 1.0] {
            for v in [-1.0, 0.0, 1.0] {
                let ray = add(forward, add(mul(right, u * aspect * tan), mul(up, v * tan)));
                assert!(ray[1] < 0.0);
                for plane in [0.0, 1.0, 2.5_f32.min(cam.eye[1])] {
                    let depth = (plane - cam.eye[1]) / ray[1];
                    assert!((0.0..=VIEW_FAR + 1e-3).contains(&depth));
                    let hit = add(cam.eye, mul(ray, depth));
                    for (coord, size) in [(hit[0], cam.limit[0]), (hit[2], cam.limit[1])] {
                        // The bare geometry edge lies half a tile further out.
                        let inset = 0.5f32.min(0.25 * size);
                        assert!(coord >= -0.5 + inset - 1e-3 && coord <= size - 0.5 - inset + 1e-3,
                            "out of map: hit={hit:?} size={:?} eye={:?}", cam.limit, cam.eye);
                    }
                }
            }
        }
    }

    #[test]
    fn free_view_never_crosses_edges_after_scroll_jump_zoom_rotate_and_resize() {
        for aspect in [4.0 / 3.0, 1366.0 / 705.0, 32.0 / 9.0] {
            for yaw in [0.0, 0.65, 1.57, 2.81] {
                for height in [3.0, 10.0, 29.0] {
                    let mut cam = PlayerCamera::new(alcatraz_preset(), [61.0, 47.0]);
                    cam.place([30.0, 23.0], yaw, 0.675, height);
                    cam.roll_free(0.18);
                    for target in [[0.0, 0.0], [60.0, 0.0], [60.0, 46.0], [0.0, 46.0]] {
                        cam.set_look_at(target);
                        cam.r#move(-260.0, 0.0);
                        assert!((cam.eye[1] - height).abs() < 1e-4);
                        cam.constrain_map_view(Some(aspect));
                        assert_view_on_terrain(&cam, aspect);
                        cam.set_look_at(target);
                        cam.constrain_map_view(Some(aspect));
                        assert_view_on_terrain(&cam, aspect);
                    }
                }
            }
        }
    }

    #[test]
    fn regular_interior_view_is_unchanged_and_does_not_drift() {
        let mut cam = PlayerCamera::new(alcatraz_preset(), [61.0, 61.0]);
        cam.set_look_at([31.0, 31.0]);
        let before = (cam.eye, cam.dir, cam.fov());
        for _ in 0..30 { cam.constrain_map_view(Some(16.0 / 9.0)); }
        assert_eq!((cam.eye, cam.dir, cam.fov()), before);
    }

    #[test]
    fn minuscule_map_or_horizon_uses_fitted_view_without_overwriting_preset() {
        for limit in [[1.0, 1.0], [61.0, 45.0]] {
            let aspect = 32.0 / 9.0;
            let mut cam = PlayerCamera::new(alcatraz_preset(), limit);
            let lens = cam.lens;
            cam.place([0.0, 0.0], 1.24, 1.36, 10.0);
            cam.roll_free(0.42);
            cam.constrain_map_view(Some(aspect));
            assert_view_on_terrain(&cam, aspect);
            assert!(cam.fov() < 0.5);
            assert_eq!(cam.lens, lens);
            // A script/possession takes ownership: no bound on its authored
            // pose or projection (in particular it can look up).
            cam.eye = [-2.0, 2.0, -10.0];
            cam.dir = [0.0, 1.0, 0.0];
            cam.constrain_map_view(None);
            assert_eq!(cam.eye, [-2.0, 2.0, -10.0]);
            assert_eq!(cam.dir, [0.0, 1.0, 0.0]);
            assert!((cam.fov() - 0.5).abs() < 1e-6);
        }
    }

    #[test]
    fn move_is_limited_to_map() {
        let mut cam = PlayerCamera::new(alcatraz_preset(), [61.0, 61.0]);
        cam.set_look_at([1.0, 1.0]);
        cam.r#move(-100.0, 0.0);
        let look = cam.look_at_point();
        assert!(look[0] >= 0.0 && look[0] <= 61.0);
        assert!(look[1] >= 0.0 && look[1] <= 61.0);
    }

    #[test]
    fn switch_to_blends_and_finishes() {
        let mut cam = PlayerCamera::new(alcatraz_preset(), [61.0, 61.0]);
        cam.set_look_at([30.0, 30.0]);
        let mut overhead = alcatraz_preset();
        overhead.tilt = 0.0;
        overhead.lens = 1.0;
        overhead.height = 20.0;
        overhead.zoom_min = 5.0;
        overhead.zoom_max = 40.0;
        cam.switch_to(overhead, 0.5);
        cam.update(0.5);
        assert!((cam.lens - 1.0).abs() < 1e-4);
        assert!(cam.dir[1] < -0.99);
        let look = cam.look_at_point();
        assert!((look[0] - 30.0).abs() < 1e-3);
        assert!((look[1] - 30.0).abs() < 1e-3);
    }

    #[test]
    fn clamp_does_not_panic_when_zoom_bounds_are_inverted() {
        // N13: Java `FastMath.clamp(value, min, max)` не бросает исключение
        // при min > max; Rust `f32::clamp` паниковал.
        assert_eq!(fast_math_clamp(10.0, 30.0, 3.0), 30.0);
        assert_eq!(fast_math_clamp(50.0, 30.0, 3.0), 3.0);

        let mut cam = PlayerCamera::new(alcatraz_preset(), [61.0, 61.0]);
        let mut inverted = alcatraz_preset();
        inverted.zoom_min = 30.0;
        inverted.zoom_max = 3.0;
        // Не должно паниковать.
        cam.switch_to(inverted, 0.5);
        cam.update(0.5);
        assert!(cam.get_height().is_finite());
    }

    #[test]
    fn diagonal_requires_separate_move_calls() {
        // N5: `move(dx, dz)` применяет только одну ось; диагональ — два вызова.
        let mut cam = PlayerCamera::new(alcatraz_preset(), [61.0, 61.0]);
        cam.set_look_at([30.0, 30.0]);
        let before = cam.look_at_point();

        let mut diagonal = cam.clone();
        diagonal.r#move(2.0, 0.0);
        diagonal.r#move(0.0, 1.0);

        let mut single = cam.clone();
        single.r#move(2.0, 1.0);

        assert_ne!(diagonal.look_at_point(), before);
        assert_ne!(diagonal.look_at_point(), single.look_at_point());
        assert!(
            (diagonal.look_at_point()[0] - before[0]).abs() > 1e-4
                && (diagonal.look_at_point()[1] - before[1]).abs() > 1e-4,
            "диагональ должна менять обе координаты: {:?}",
            diagonal.look_at_point()
        );
    }

    fn camera_thing(id: u16, focus_height: f32) -> CameraThing {
        CameraThing {
            id,
            position: [0.0, 0.0, focus_height],
            zoom_value: 10.0,
            zoom_value_min: 0.0,
            zoom_value_max: 50.0,
            lens_value: 2.0,
            angle_pitch: 220,
            ..CameraThing::default()
        }
    }

    fn kwd_with_cameras(cameras: &[CameraThing]) -> KwdFile {
        KwdFile {
            things: Some(cameras.iter().cloned().map(Thing::Camera).collect()),
            ..KwdFile::default()
        }
    }

    #[test]
    fn game_camera_preset_prefers_last_game_entry() {
        // `PlayerCameraState.getCameraPresets`: более поздняя запись заменяет.
        let kwd = kwd_with_cameras(&[
            camera_thing(camera_mode::GAME, 1.0),
            camera_thing(camera_mode::POSSESSION, 2.0),
            camera_thing(camera_mode::GAME, 3.0),
        ]);
        let preset = game_camera_preset(&kwd).expect("GAME camera");
        assert_eq!(preset.focus_height, 3.0);
    }

    #[test]
    fn missing_game_camera_is_an_error_not_a_silent_default() {
        // N12: Java бросает `RuntimeException("Very bad")`.
        let kwd = kwd_with_cameras(&[camera_thing(camera_mode::POSSESSION, 5.0)]);
        let error = PlayerCamera::try_for_level(&kwd, [61.0, 61.0]).unwrap_err();
        assert_eq!(error, MissingGameCamera);
        assert_eq!(error.to_string(), "Very bad");
    }

    #[test]
    #[should_panic(expected = "Very bad")]
    fn new_for_level_panics_like_java_without_game_camera() {
        let kwd = kwd_with_cameras(&[]);
        let _ = PlayerCamera::new_for_level(&kwd, [61.0, 61.0]);
    }

    #[test]
    fn horizontal_look_at_stays_along_direction() {
        // Вселённая камера: dir горизонтальна — точка взгляда не улетает
        // в бесконечность и остаётся впереди глаза.
        let mut cam = PlayerCamera::new(alcatraz_preset(), [61.0, 61.0]);
        cam.eye = [10.0, 2.0, 10.0];
        cam.dir = [0.0, 0.0, 1.0];
        let at = cam.look_at_3d();
        assert!((at[2] - 25.0).abs() < 1e-4, "at={at:?}");
        assert!((at[1] - 2.0).abs() < 1e-4, "at={at:?}");
        // Взгляд вверх: точка тоже впереди, а не за спиной.
        cam.dir = [0.0, 0.5, 0.866];
        let up_at = cam.look_at_3d();
        assert!(up_at[1] > cam.eye[1] && up_at[2] > cam.eye[2], "at={up_at:?}");
    }

    #[test]
    fn new_for_level_builds_camera_from_game_camera() {
        let kwd = kwd_with_cameras(&[camera_thing(camera_mode::GAME, 1.0)]);
        let cam = PlayerCamera::new_for_level(&kwd, [61.0, 61.0]);
        assert_eq!(cam.focus_height, 1.0);
    }

    /// Пресет из записи `Thing.Camera` с произвольными (как в
    /// `PlayerCameraTest` у Java) значениями режима.
    fn mode_preset(
        pitch: u16,
        zoom: f32,
        zoom_min: f32,
        zoom_max: f32,
        lens: f32,
        focus: f32,
    ) -> CameraPreset {
        CameraPreset::from_thing(&CameraThing {
            position: [0.0, 0.0, focus],
            zoom_value: zoom,
            zoom_value_min: zoom_min,
            zoom_value_max: zoom_max,
            lens_value: lens,
            angle_pitch: pitch,
            ..CameraThing::default()
        })
    }

    #[test]
    fn game_preset_matches_java_standard_record() {
        // Java `PlayerCameraTest.mode(220, 10, 4, 13, 2, 1)` — стандартный
        // режим GAME; `tiltOf` = `PI * pitch / 1024` (`PlayerCamera.java:78-81`),
        // фокус — `position.z` (`:73-76`), старт — `initialize()` (`:185-195`).
        let preset = mode_preset(220, 10.0, 4.0, 13.0, 2.0, 1.0);
        assert!((preset.tilt - std::f32::consts::PI * 220.0 / 1024.0).abs() < 1e-6);
        assert_eq!(preset.focus_height, 1.0);
        assert_eq!(preset.height, 10.0);
        assert_eq!((preset.zoom_min, preset.zoom_max, preset.lens), (4.0, 13.0, 2.0));

        let cam = PlayerCamera::new(preset, [61.0, 61.0]);
        // Наклон от вертикали вниз при старте равен наклону пресета.
        assert!((cam.current_tilt() - std::f32::consts::PI * 220.0 / 1024.0).abs() < 1e-3);
        assert!((cam.eye[1] - 10.0).abs() < 1e-5);
        assert!((cam.fov() - 0.5).abs() < 1e-6);
    }

    #[test]
    fn switching_to_far_and_overhead_follows_records() {
        // Порт `PlayerCameraTest.switchingModeKeepsLookAtAndRotationAndFollowsTheRecord`:
        // GAME(220,10,4,13,lens2) -> FAR(240,29,4,52,lens10) -> OVERHEAD(0,6,4,13,lens2).
        let mut cam = PlayerCamera::new(mode_preset(220, 10.0, 4.0, 13.0, 2.0, 1.0), [61.0, 61.0]);
        cam.set_look_at([20.5, 30.5]);
        cam.rotate_around(1.234);
        let yaw = cam.dir[0].atan2(cam.dir[2]) + std::f32::consts::PI;
        let height = cam.eye[1];

        cam.switch_to(mode_preset(240, 29.0, 4.0, 52.0, 10.0, 1.0), 0.0);
        let look = cam.look_at_point();
        assert!((look[0] - 20.5).abs() < 1e-3 && (look[1] - 30.5).abs() < 1e-3, "look={look:?}");
        let yaw_after = cam.dir[0].atan2(cam.dir[2]) + std::f32::consts::PI;
        assert!((yaw_after - yaw).abs() < 1e-3, "yaw {yaw} -> {yaw_after}");
        assert!(
            (cam.current_tilt() - std::f32::consts::PI * 240.0 / 1024.0).abs() < 1e-3,
            "tilt={}",
            cam.current_tilt()
        );
        // Высота масштабируется с линзой 2 -> 10, в пределах [4, 52].
        assert!((cam.eye[1] - height * 5.0).abs() < 1e-2, "eye.y={}", cam.eye[1]);

        cam.switch_to(mode_preset(0, 6.0, 4.0, 13.0, 2.0, 0.0), 0.0);
        assert!((cam.dir[1] + 1.0).abs() < 1e-3, "dir={:?}", cam.dir);
        assert_eq!(cam.focus_height, 0.0);
        // 50 * 2 / 10 = 10, в пределах [4, 13] — исходная высота.
        assert!((cam.eye[1] - height).abs() < 1e-2, "eye.y={}", cam.eye[1]);
    }

    #[test]
    fn zoom_clamps_at_preset_min_and_max_height() {
        // `zoom` (`PlayerCamera.java:197-225`): дистанция до точки взгляда
        // упирается в `(zoomMin/Max - focus) / cos(tilt)` пресета.
        let mut cam = PlayerCamera::new(alcatraz_preset(), [61.0, 61.0]); // min 3, max 29, focus 1
        cam.set_look_at([12.0, 34.0]);
        let look = cam.look_at_point();

        cam.zoom(1000.0);
        assert!((cam.eye[1] - 3.0).abs() < 1e-3, "zoom-in eye.y={}", cam.eye[1]);
        let at_min = cam.eye;
        cam.zoom(1.0);
        assert_eq!(cam.eye, at_min);

        cam.zoom(-1000.0);
        assert!((cam.eye[1] - 29.0).abs() < 1e-3, "zoom-out eye.y={}", cam.eye[1]);
        let at_max = cam.eye;
        cam.zoom(-1.0);
        assert_eq!(cam.eye, at_max);

        // Точка взгляда при зумe не двигается.
        let after = cam.look_at_point();
        assert!((after[0] - look[0]).abs() < 1e-3 && (after[1] - look[1]).abs() < 1e-3);
    }

    #[test]
    fn pitch_around_positive_looks_further_down() {
        // `PlayerCamera.java:311`: «positive looks further down».
        let mut cam = PlayerCamera::new(alcatraz_preset(), [61.0, 61.0]);
        cam.place([0.0, 0.0], 0.0, 0.6, 10.0);
        let before = cam.current_tilt();
        cam.pitch_around(0.1);
        // Ниже — значит ближе к вертикали вниз: tilt от прямого вниз меньше.
        assert!(cam.current_tilt() < before - 0.09, "tilt {} -> {}", before, cam.current_tilt());
        cam.pitch_around(-0.1);
        assert!((cam.current_tilt() - before).abs() < 1e-5);
    }

    #[test]
    fn reset_yaw_to_north_faces_north_keeping_pitch_and_look_at() {
        // Порт `PlayerCameraTest.resetYawToNorthFacesNorthKeepingPitchAndLookAt`.
        let mut cam = PlayerCamera::new(alcatraz_preset(), [61.0, 61.0]);
        cam.set_look_at([20.5, 30.5]);
        cam.rotate_around(1.234);
        let pitch_y = cam.dir[1];
        let look = cam.look_at_point();

        cam.reset_yaw_to_north();

        let yaw = cam.dir[0].atan2(cam.dir[2]) + std::f32::consts::PI;
        assert!(yaw.sin().abs() < 1e-4, "sin(yaw)={}", yaw.sin());
        assert!((yaw.cos() - 1.0).abs() < 1e-4, "cos(yaw)={}", yaw.cos());
        assert!((cam.dir[1] - pitch_y).abs() < 1e-4);
        let after = cam.look_at_point();
        assert!((after[0] - look[0]).abs() < 1e-3 && (after[1] - look[1]).abs() < 1e-3);
    }

    #[test]
    fn reset_yaw_to_north_works_from_every_direction() {
        // Порт `PlayerCameraTest.resetYawToNorthWorksFromEveryDirection`.
        for angle in [-3.0f32, -1.7, -0.4, 0.9, 2.2, 3.0] {
            let mut cam = PlayerCamera::new(alcatraz_preset(), [61.0, 61.0]);
            cam.set_look_at([20.5, 30.5]);
            cam.rotate_around(angle);
            cam.reset_yaw_to_north();
            let yaw = cam.dir[0].atan2(cam.dir[2]) + std::f32::consts::PI;
            assert!((yaw.cos() - 1.0).abs() < 1e-4, "angle={angle} yaw={yaw}");
            assert!(yaw.sin().abs() < 1e-4, "angle={angle} yaw={yaw}");
        }
    }
}
