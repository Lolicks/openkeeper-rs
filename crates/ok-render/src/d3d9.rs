//! Direct3D 9 рендер (как оригинальный DK2): работает на оборудовании эпохи
//! игры — Intel HD Graphics, любые карты с D3D9. Fixed-function T&L,
//! вершинные цвета, ортографическая камера.
//!
//! Оригинальный DK2 использовал DirectX 6/7-эру; D3D9 покрывает всё железо,
//! на котором играл оригинал.

#![cfg(windows)]

use std::cell::RefCell;
use windows::Win32::Foundation::{FALSE, TRUE, HWND};
use windows_numerics::Matrix4x4;
use windows::Win32::Graphics::Direct3D9::*;

use ok_assets::font::FontAsset;
use ok_game::tile_selection::{SelectionColor, SelectionOutline, TileIndex, TileRect};
use ok_game::world::{FLOOR_HEIGHT, TOP_HEIGHT};

use crate::player_camera::PlayerCamera;
use crate::scene::{batch_draw_order, Scene, Vertex, TAG_BLUE};

/// Вершинный формат: XYZ + DIFFUSE + TEX1 (24 байта, вершина из scene.rs).
pub const FVF: u32 = D3DFVF_XYZ | D3DFVF_DIFFUSE | D3DFVF_TEX1;

/// Экранный текстурированный квад курсора: XYZRHW + DIFFUSE + TEX1.
const FVF_CURSOR: u32 = D3DFVF_XYZRHW | D3DFVF_DIFFUSE | D3DFVF_TEX1;

/// `D3DTS_WORLD` (в windows-rs константа не сгенерирована, значение D3D — 256).
const D3DTS_WORLD: D3DTRANSFORMSTATETYPE = D3DTRANSFORMSTATETYPE(256);
const NEAR: f32 = 0.1;
const FAR: f32 = 100.0;
/// Порт `SelectionHandler.OUTLINE_STEP`: шаг деформации контура.
const OUTLINE_STEP: f32 = 0.25;
/// Порт `SelectionHandler.FLOOR_CLEARANCE`: контур над изогнутым полом.
const FLOOR_CLEARANCE: f32 = 0.04;
/// Порт Java `AlphaDiscardThreshold = 0.1` для HAS_ALPHA/ADDITIVE:
/// D3D `GREATEREQUAL` с ref 26 отбрасывает alpha < 0.1.
const ALPHA_DISCARD_REF: u32 = 26;

/// Alpha-test только для Transparent-батчей; opaque рисуется без discard
/// (R17). Возвращает (enable, ALPHAREF).
fn alpha_test_state(alpha_blend: bool) -> (bool, u32) {
    (alpha_blend, ALPHA_DISCARD_REF)
}

/// Пройдёт ли пиксель с данным alpha D3D alpha-test (R17).
#[cfg(test)]
fn alpha_test_keeps(pixel_alpha: u8, alpha_blend: bool) -> bool {
    let (enabled, reference) = alpha_test_state(alpha_blend);
    !enabled || u32::from(pixel_alpha) >= reference
}

/// `D3DRS_ZENABLE` для батча: глубина отключается только у билбордов
/// (UnitFlower, Java `setDepthTest(false)`), а не у tagged-тайлов.
fn z_enable(no_depth_test: bool) -> u32 {
    if no_depth_test {
        FALSE.0 as u32
    } else {
        TRUE.0 as u32
    }
}

/// Порт `KmfModelLoader.setMaterialFlags`: cull off только для
/// `MaterialFlag.DOUBLE_SIDED`, иначе обычное отсечение задних граней (R16).
fn cull_mode(double_sided: bool) -> u32 {
    if double_sided {
        D3DCULL_NONE.0 as u32
    } else {
        D3DCULL_CW.0 as u32
    }
}

/// Что копировать в вершинный буфер в `upload_scene`.
///
/// Главный источник лагов — заливка всего буфера (~281k вершин) каждый кадр.
/// Если статический префикс не менялся, достаточно переписать хвост.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum UploadPlan {
    /// Полная перезаливка (буфер пересоздан/статика изменилась/нужна загрузка).
    Full,
    /// Только динамический хвост начиная с `start`.
    Tail { start: usize, count: usize },
    /// Нечего копировать: сцена пуста или состоит только из статики.
    None,
}

fn upload_plan(
    scene_len: usize,
    static_count: usize,
    uploaded_static: usize,
    force_full: bool,
    needs_recreate: bool,
) -> UploadPlan {
    let static_count = static_count.min(scene_len);
    // `static_count == 0` — порт `ScenePart::Full`: грузить всё.
    if force_full || needs_recreate || static_count == 0 || static_count != uploaded_static {
        return UploadPlan::Full;
    }
    let count = scene_len - static_count;
    if count == 0 {
        UploadPlan::None
    } else {
        UploadPlan::Tail {
            start: static_count,
            count,
        }
    }
}

#[repr(C)]
#[derive(Clone, Copy)]
struct OutlineVertex {
    x: f32,
    y: f32,
    z: f32,
    rhw: f32,
    color: u32,
}

/// Экранная вершина HUD/курсора. Аналог GUI-слоя Nifty, но без зависимости
/// от конкретного UI-фреймворка: HUD должен работать поверх D3D9-сцены.
#[repr(C)]
#[derive(Clone, Copy)]
struct UiVertex {
    x: f32,
    y: f32,
    z: f32,
    rhw: f32,
    color: u32,
}

/// Экранная вершина текстурированного курсора.
#[repr(C)]
#[derive(Clone, Copy)]
struct CursorVertex {
    x: f32,
    y: f32,
    z: f32,
    rhw: f32,
    color: u32,
    u: f32,
    v: f32,
}

/// Что нарисовать курсором в текущем кадре.
#[derive(Clone, Copy)]
pub struct CursorDraw<'a> {
    pub image: &'a crate::cursor::CursorImage,
    /// Позиция мыши в пикселях окна (левый верхний угол).
    pub screen: [f32; 2],
    pub frame: u32,
}

/// Экранный UI-слой кадра: команды `ok-ui`, шрифты и оригинальные текстуры.
///
/// Рисуется поверх мира и HUD, под курсором (см. `render_frame_with_ui`).
#[derive(Clone, Copy)]
pub struct UiFrame<'a> {
    pub commands: &'a [ok_ui::DrawCommand],
    pub fonts: &'a [FontAsset],
    pub textures: &'a crate::tex_cache::TextureCache,
}

/// `SelectionHandler.createOutline`: 12 рёбер, 6 пикселей поперёк каждого.
/// D3D9 не поддерживает широкие линии, поэтому разворачиваем их в треугольники
/// в экранных координатах, сохраняя глубину относительно карты.
fn outline_vertices(
    rect: TileRect,
    color: u32,
    view: &Matrix,
    projection: &Matrix,
    width: u32,
    height: u32,
) -> Vec<OutlineVertex> {
    outline_vertices_impl(rect, color, view, projection, width, height, None)
}

/// Порт `SelectionHandler.createOutline` с деформацией рельефа
/// (`TerrainDeformer.deform`): линия режется на шаги `OUTLINE_STEP` и
/// приподнимается над изогнутым полом на `FLOOR_CLEARANCE`.
///
/// TODO(scene.rs): сцена пока не передаёт деформацию в `render_frame`;
/// когда `TerrainDeformer` станет доступен, вызывать
/// `Renderer::render_frame_deformed`.
fn outline_vertices_deformed(
    rect: TileRect,
    color: u32,
    view: &Matrix,
    projection: &Matrix,
    width: u32,
    height: u32,
    deform: &dyn Fn([f32; 3]) -> [f32; 3],
) -> Vec<OutlineVertex> {
    outline_vertices_impl(rect, color, view, projection, width, height, Some(deform))
}

fn project_outline_point(
    [x, y, z]: [f32; 3],
    projection: &Matrix,
    width: u32,
    height: u32,
    color: u32,
) -> OutlineVertex {
    let rhw = 1.0 / z;
    OutlineVertex {
        x: (1.0 + x * projection.m[0] * rhw) * width as f32 * 0.5,
        y: (1.0 - y * projection.m[5] * rhw) * height as f32 * 0.5,
        z: (projection.m[10] + projection.m[14] * rhw).clamp(0.0, 1.0),
        rhw,
        color,
    }
}

fn outline_vertices_impl(
    rect: TileRect,
    color: u32,
    view: &Matrix,
    projection: &Matrix,
    width: u32,
    height: u32,
    deform: Option<&dyn Fn([f32; 3]) -> [f32; 3]>,
) -> Vec<OutlineVertex> {
    let (x0, z0) = (rect.min.0 as f32 - 0.5, rect.min.1 as f32 - 0.5);
    let (x1, z1) = (rect.max.0 as f32 + 0.5, rect.max.1 as f32 + 0.5);
    let corners = [(x0, z0), (x1, z0), (x1, z1), (x0, z1)];
    let corner = |i: usize, y: f32| [corners[i].0, y, corners[i].1];
    let to_view = |p: [f32; 3]| {
        std::array::from_fn::<_, 3, _>(|c| {
            p[0] * view.m[c] + p[1] * view.m[4 + c] + p[2] * view.m[8 + c] + view.m[12 + c]
        })
    };
    let mut vertices = Vec::with_capacity(72);
    {
        let mut ribbon = |mut a: [f32; 3], mut b: [f32; 3]| {
            for (plane, far) in [(NEAR, false), (FAR, true)] {
                let outside = |p: [f32; 3]| if far { p[2] > plane } else { p[2] < plane };
                let clip = |a: [f32; 3], b: [f32; 3]| {
                    let t = (plane - a[2]) / (b[2] - a[2]);
                    [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t, plane]
                };
                match (outside(a), outside(b)) {
                    (true, true) => return,
                    (true, false) => a = clip(a, b),
                    (false, true) => b = clip(b, a),
                    _ => {}
                }
            }
            let (a, b) = (
                project_outline_point(a, projection, width, height, color),
                project_outline_point(b, projection, width, height, color),
            );
            let (dx, dy) = (b.x - a.x, b.y - a.y);
            let length = dx.hypot(dy);
            if length < 0.001 || !length.is_finite() {
                return;
            }
            let (nx, ny) = (-dy * 3.0 / length, dx * 3.0 / length);
            let side = |v: OutlineVertex, sign: f32| OutlineVertex {
                x: v.x + nx * sign,
                y: v.y + ny * sign,
                ..v
            };
            let (a0, a1, b0, b1) = (side(a, -1.0), side(a, 1.0), side(b, -1.0), side(b, 1.0));
            vertices.extend([a0, a1, b0, b0, a1, b1]);
        };
        let mut add_line = |a: [f32; 3], b: [f32; 3]| {
            // Без деформации режем линию одним отрезком (как раньше);
            // с деформацией — шагами Java `OUTLINE_STEP`.
            let steps = match deform {
                None => 1,
                Some(_) => {
                    let span = ((b[0] - a[0]).abs() + (b[2] - a[2]).abs())
                        .max((b[1] - a[1]).abs());
                    ((span / OUTLINE_STEP).ceil() as usize).max(1)
                }
            };
            let mut previous: Option<[f32; 3]> = None;
            for i in 0..=steps {
                let t = i as f32 / steps as f32;
                let mut point = [
                    a[0] + (b[0] - a[0]) * t,
                    a[1] + (b[1] - a[1]) * t,
                    a[2] + (b[2] - a[2]) * t,
                ];
                if let Some(deform) = deform {
                    // Пол между вершинами меша может оказаться выше гладкого
                    // поля — держим линию над полом под ней.
                    let floor = deform([point[0], FLOOR_HEIGHT, point[2]]);
                    point = deform(point);
                    point[1] = point[1].max(floor[1] + FLOOR_CLEARANCE);
                }
                point[1] += 0.01;
                if let Some(previous) = previous {
                    ribbon(to_view(previous), to_view(point));
                }
                previous = Some(point);
            }
        };
        for i in 0..4 {
            for y in [FLOOR_HEIGHT, TOP_HEIGHT] {
                add_line(corner(i, y), corner((i + 1) % 4, y));
            }
            add_line(corner(i, FLOOR_HEIGHT), corner(i, TOP_HEIGHT));
        }
    }
    vertices
}

/// Порт аддитивного `FLASH_OVERLAY` (`MapViewController.applyHighlight`).
/// Плоские квады на полу тайлов; при деформации рельефа это приближение.
fn flash_overlay_vertices(
    tiles: impl Iterator<Item = TileIndex>,
    color: u32,
    view: &Matrix,
    projection: &Matrix,
    width: u32,
    height: u32,
) -> Vec<OutlineVertex> {
    let to_view = |p: [f32; 3]| {
        std::array::from_fn::<_, 3, _>(|c| {
            p[0] * view.m[c] + p[1] * view.m[4 + c] + p[2] * view.m[8 + c] + view.m[12 + c]
        })
    };
    let y = FLOOR_HEIGHT + 0.01;
    let mut vertices = Vec::new();
    for (tile_x, tile_z) in tiles {
        let (x, z) = (tile_x as f32, tile_z as f32);
        let world = [
            [x - 0.5, y, z - 0.5],
            [x + 0.5, y, z - 0.5],
            [x - 0.5, y, z + 0.5],
            [x + 0.5, y, z + 0.5],
        ];
        let projected: [[f32; 3]; 4] = std::array::from_fn(|i| to_view(world[i]));
        // Тайлы за пределами near/far просто не рисуем.
        if projected
            .iter()
            .any(|p| p[2] < NEAR || p[2] > FAR || !p[2].is_finite())
        {
            continue;
        }
        let v: [OutlineVertex; 4] = std::array::from_fn(|i| {
            project_outline_point(projected[i], projection, width, height, color)
        });
        vertices.extend([v[0], v[1], v[2], v[2], v[1], v[3]]);
    }
    vertices
}

fn ui_rect(vertices: &mut Vec<UiVertex>, x: f32, y: f32, w: f32, h: f32, color: u32) {
    let (x0, y0, x1, y1) = (x, y, x + w, y + h);
    let v = |x: f32, y: f32| UiVertex { x, y, z: 0.0, rhw: 1.0, color };
    vertices.extend([v(x0, y0), v(x1, y0), v(x0, y1), v(x0, y1), v(x1, y0), v(x1, y1)]);
}

/// Минимальный рабочий HUD: верхняя панель ресурсов, нижняя панель команд
/// и рука-курсор. Это геометрический слой, поэтому он не зависит от наличия
/// GUI-текстур и уже виден на старых D3D9-устройствах.
fn hud_vertices(width: u32, height: u32, cursor: Option<[f64; 2]>) -> Vec<UiVertex> {
    let w = width as f32;
    let h = height as f32;
    let mut vertices = Vec::new();
    ui_rect(&mut vertices, 0.0, 0.0, w, 68.0, argb(18, 25, 20, 235));
    ui_rect(&mut vertices, 12.0, 10.0, 210.0, 48.0, argb(25, 65, 45, 245));
    ui_rect(&mut vertices, 232.0, 10.0, 210.0, 48.0, argb(80, 62, 20, 245));
    ui_rect(&mut vertices, 0.0, h - 178.0, w, 178.0, argb(12, 17, 14, 238));
    ui_rect(&mut vertices, 12.0, h - 166.0, 190.0, 154.0, argb(25, 35, 28, 245));
    ui_rect(&mut vertices, 220.0, h - 166.0, (w - 232.0).max(160.0), 154.0, argb(35, 40, 32, 245));

    if let Some([cx, cy]) = cursor {
        let (cx, cy) = (cx as f32, cy as f32);
        // Белая ладонь/указатель с тёмной окантовкой: кликабельный курсор
        // остаётся виден и на светлых, и на тёмных тайлах.
        ui_rect(&mut vertices, cx + 2.0, cy + 2.0, 5.0, 27.0, argb(0, 0, 0, 220));
        ui_rect(&mut vertices, cx + 7.0, cy + 18.0, 13.0, 6.0, argb(0, 0, 0, 220));
        ui_rect(&mut vertices, cx, cy, 5.0, 27.0, argb(235, 235, 220, 255));
        ui_rect(&mut vertices, cx + 5.0, cy + 16.0, 13.0, 6.0, argb(235, 235, 220, 255));
    }
    vertices
}

/// Конверсия row-major матрицы в windows_numerics::Matrix4x4.
fn to_matrix4x4(m: &Matrix) -> Matrix4x4 {
    Matrix4x4 {
        M11: m.m[0], M12: m.m[1], M13: m.m[2], M14: m.m[3],
        M21: m.m[4], M22: m.m[5], M23: m.m[6], M24: m.m[7],
        M31: m.m[8], M32: m.m[9], M33: m.m[10], M34: m.m[11],
        M41: m.m[12], M42: m.m[13], M43: m.m[14], M44: m.m[15],
    }
}

/// D3DCOLOR: 0xAARRGGBB.
pub fn argb(r: u8, g: u8, b: u8, a: u8) -> u32 {
    ((a as u32) << 24) | ((r as u32) << 16) | ((g as u32) << 8) | b as u32
}

/// Матрица 4×4 (row-major, как D3DMATRIX).
#[derive(Debug, Clone, Copy)]
pub struct Matrix {
    pub m: [f32; 16],
}

impl Matrix {
    pub fn identity() -> Self {
        Matrix {
            m: [
                1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0,
            ],
        }
    }

    /// Ортографическая проекция (left-handed).
    pub fn ortho(l: f32, r: f32, b: f32, t: f32, zn: f32, zf: f32) -> Self {
        let mut m = Self::identity();
        m.m[0] = 2.0 / (r - l);
        m.m[5] = 2.0 / (t - b);
        m.m[10] = 1.0 / (zf - zn);
        m.m[12] = -(r + l) / (r - l);
        m.m[13] = -(t + b) / (t - b);
        m.m[14] = -zn / (zf - zn);
        m
    }

    /// Порт D3DXMatrixPerspectiveFovLH (row-major).
    pub fn perspective(fov_y: f32, aspect: f32, zn: f32, zf: f32) -> Self {
        let y_scale = 1.0 / (fov_y / 2.0).tan();
        let x_scale = y_scale / aspect;
        Matrix {
            m: [
                x_scale, 0.0, 0.0, 0.0, 0.0, y_scale, 0.0, 0.0, 0.0, 0.0, zf / (zf - zn), 1.0,
                0.0, 0.0, -zn * zf / (zf - zn), 0.0,
            ],
        }
    }

    /// Порт D3DXMatrixLookAtLH (row-major).
    pub fn look_at(eye: [f32; 3], at: [f32; 3], up: [f32; 3]) -> Self {
        let sub = [at[0] - eye[0], at[1] - eye[1], at[2] - eye[2]];
        let len = (sub[0] * sub[0] + sub[1] * sub[1] + sub[2] * sub[2]).sqrt();
        let zaxis = [sub[0] / len, sub[1] / len, sub[2] / len];
        let cross = |a: [f32; 3], b: [f32; 3]| -> [f32; 3] {
            [
                a[1] * b[2] - a[2] * b[1],
                a[2] * b[0] - a[0] * b[2],
                a[0] * b[1] - a[1] * b[0],
            ]
        };
        let mut xaxis = cross(up, zaxis);
        let xl = (xaxis[0] * xaxis[0] + xaxis[1] * xaxis[1] + xaxis[2] * xaxis[2]).sqrt();
        xaxis = [xaxis[0] / xl, xaxis[1] / xl, xaxis[2] / xl];
        let mut yaxis = cross(zaxis, xaxis);
        let yl = (yaxis[0] * yaxis[0] + yaxis[1] * yaxis[1] + yaxis[2] * yaxis[2]).sqrt();
        yaxis = [yaxis[0] / yl, yaxis[1] / yl, yaxis[2] / yl];
        let dot = |a: [f32; 3], b: [f32; 3]| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
        Matrix {
            m: [
                xaxis[0], yaxis[0], zaxis[0], 0.0, xaxis[1], yaxis[1], zaxis[1], 0.0, xaxis[2],
                yaxis[2], zaxis[2], 0.0, -dot(xaxis, eye), -dot(yaxis, eye), -dot(zaxis, eye),
                1.0,
            ],
        }
    }

    /// Перенос.
    pub fn translation(x: f32, y: f32, z: f32) -> Self {
        let mut m = Self::identity();
        m.m[12] = x;
        m.m[13] = y;
        m.m[14] = z;
        m
    }
}

/// D3D9-рендер.
pub struct Renderer {
    display: crate::menu::DisplaySettings,
    d3d: Option<IDirect3D9>,
    device: Option<IDirect3DDevice9>,
    /// Окно устройства: нужно для `DeviceReset` при изменении размера.
    hwnd: HWND,
    vertex_buffer: Option<IDirect3DVertexBuffer9>,
    vertex_count: usize,
    width: u32,
    height: u32,
    /// Сцена успешно залита (для повторных попыток в scene.rs).
    pub scene_uploaded: bool,
    /// `static_vertex_count` последней полной заливки: при совпадении можно
    /// копировать только динамический хвост.
    uploaded_static: usize,
    /// Требуется полная перезаливка (статический префикс изменился).
    full_upload: bool,
    static_colors_dirty: Option<std::ops::Range<usize>>,
    /// Кеш D3D-текстур по имени.
    textures: RefCell<std::collections::HashMap<String, IDirect3DTexture9>>,
    /// Тайлы с включённым `flashTile` (красное мигание, U21/R29).
    flashed_tiles: ok_game::tile_selection::FlashedTiles,
    /// HUD мира (верх/низ экрана); в главном меню выключен.
    hud_enabled: bool,
}

impl Renderer {
    /// Обратная проекция курсора через те же оси и аспект, что и у кадра.
    pub(crate) fn cursor_ray(&self, camera: &PlayerCamera, ndc: [f32; 2]) -> [f32; 3] {
        let view = Matrix::look_at(camera.eye, camera.look_at_3d(), camera.up);
        let tan_half = (camera.fov() * 0.5).tan();
        let x = ndc[0] * tan_half * self.width as f32 / self.height as f32;
        let y = ndc[1] * tan_half;
        std::array::from_fn(|i| view.m[i * 4] * x + view.m[i * 4 + 1] * y + view.m[i * 4 + 2])
    }

    /// Создание устройства (порт этапа инициализации).
    #[allow(clippy::field_reassign_with_default)]
    pub fn new(hwnd: HWND, width: u32, height: u32) -> Result<Renderer, String> {
        Self::with_display(hwnd, width, height, Default::default())
    }

    #[allow(clippy::field_reassign_with_default)]
    pub(crate) fn with_display(hwnd: HWND, width: u32, height: u32,
        mut display: crate::menu::DisplaySettings) -> Result<Renderer, String> {
        unsafe {
            let d3d = Direct3DCreate9(D3D_SDK_VERSION).ok_or("Direct3DCreate9 failed")?;

            let mut pp = D3DPRESENT_PARAMETERS::default();
            pp.BackBufferWidth = width;
            pp.BackBufferHeight = height;
            // Формат бэкбуфера = формат рабочего стола (требование оконного режима)
            let mut mode = D3DDISPLAYMODE::default();
            if d3d.GetAdapterDisplayMode(D3DADAPTER_DEFAULT, &mut mode).is_err() {
                mode.Format = D3DFMT_X8R8G8B8;
            }
            pp.BackBufferFormat = mode.Format;
            pp.BackBufferCount = 1;
            pp.SwapEffect = D3DSWAPEFFECT_DISCARD;
            pp.Windowed = TRUE;
            pp.hDeviceWindow = hwnd;
            pp.EnableAutoDepthStencil = TRUE;
            pp.AutoDepthStencilFormat = D3DFMT_D16;
            if display.samples > 0 {
                let samples = D3DMULTISAMPLE_TYPE(display.samples as i32);
                if [mode.Format, D3DFMT_D16].into_iter().all(|format|
                    d3d.CheckDeviceMultiSampleType(D3DADAPTER_DEFAULT, D3DDEVTYPE_HAL,
                        format, true, samples, std::ptr::null_mut()).is_ok())
                {
                    pp.MultiSampleType = samples;
                } else {
                    log::warn!("MSAA {}x unavailable", display.samples);
                    display.samples = 0;
                }
            }
            pp.PresentationInterval = if display.vsync { D3DPRESENT_INTERVAL_DEFAULT }
                else { D3DPRESENT_INTERVAL_IMMEDIATE } as u32;

            // Лестница vertex processing: HW -> SW (старые драйверы Intel
            // могут криво сообщать поддержку HW VP)
            let vp_ladder: &[(u32, &str)] = &[
                ((D3DCREATE_HARDWARE_VERTEXPROCESSING | D3DCREATE_MULTITHREADED | D3DCREATE_FPU_PRESERVE) as u32, "HW VP"),
                ((D3DCREATE_MIXED_VERTEXPROCESSING | D3DCREATE_MULTITHREADED | D3DCREATE_FPU_PRESERVE) as u32, "MIXED VP"),
                ((D3DCREATE_SOFTWARE_VERTEXPROCESSING | D3DCREATE_MULTITHREADED | D3DCREATE_FPU_PRESERVE) as u32, "SW VP"),
            ];
            let mut device_out: Option<IDirect3DDevice9> = None;
            let mut last_err = String::new();
            for (flags, name) in vp_ladder {
                match d3d.CreateDevice(D3DADAPTER_DEFAULT, D3DDEVTYPE_HAL, hwnd, *flags, &mut pp, &mut device_out) {
                    Ok(()) => {
                        log::warn!("CreateDevice ok: {name}");
                        break;
                    }
                    Err(e) => {
                        last_err = format!("{name}: {e}");
                        log::warn!("CreateDevice fail {last_err}");
                    }
                }
            }
            let device = device_out.ok_or(format!("CreateDevice не удался ни в одном режиме ({last_err})"))?;

            Ok(Renderer {
                display,
                d3d: Some(d3d),
                device: Some(device),
                hwnd,
                vertex_buffer: None,
                vertex_count: 0,
                width,
                height,
                scene_uploaded: false,
                uploaded_static: 0,
                full_upload: true,
                static_colors_dirty: None,
                textures: RefCell::new(std::collections::HashMap::new()),
                flashed_tiles: ok_game::tile_selection::FlashedTiles::default(),
                hud_enabled: true,
            })
        }
    }

    /// Порт обработки `Resized`: пересоздать backbuffer под новый размер окна.
    ///
    /// В jME `RenderManager` на resize обновляет viewport и проекцию; D3D9
    /// аналог — `IDirect3DDevice9::Reset` с новыми `BackBufferWidth/Height`.
    /// Аспект и `cursor_ray` берутся из сохранённых `width/height`, поэтому
    /// после успешного Reset обновляются автоматически.
    /// Включает/выключает HUD мира (в главном меню он не нужен).
    pub fn set_hud_enabled(&mut self, enabled: bool) {
        self.hud_enabled = enabled;
    }

    pub(crate) fn apply_display(&mut self, display: crate::menu::DisplaySettings) -> Result<(), String> {
        let previous = self.display;
        self.display = display;
        if previous.samples != display.samples || previous.vsync != display.vsync {
            if let Err(error) = self.reset(self.width, self.height) {
                self.display = previous;
                self.reset(self.width, self.height)?;
                return Err(error);
            }
        }
        Ok(())
    }
    pub fn resize(&mut self, width: u32, height: u32) -> Result<(), String> {
        let width = width.max(1);
        let height = height.max(1);
        if (width, height) == (self.width, self.height) {
            return Ok(());
        }
        self.reset(width, height)
    }

    #[allow(clippy::field_reassign_with_default)]
    fn reset(&mut self, width: u32, height: u32) -> Result<(), String> {
        let device = self.device.clone().ok_or("no device")?;
        let d3d = self.d3d.clone();
        unsafe {
            // Буфер мог быть создан в D3DPOOL_DEFAULT (третий вариант
            // лестницы в upload_scene) — его обязательно освободить до Reset.
            self.vertex_buffer = None;
            self.scene_uploaded = false;

            let mut pp = D3DPRESENT_PARAMETERS::default();
            pp.BackBufferWidth = width;
            pp.BackBufferHeight = height;
            // Формат бэкбуфера = формат рабочего стола (оконный режим).
            let mut mode = D3DDISPLAYMODE::default();
            match &d3d {
                Some(d3d) => {
                    if d3d.GetAdapterDisplayMode(D3DADAPTER_DEFAULT, &mut mode).is_err() {
                        mode.Format = D3DFMT_X8R8G8B8;
                    }
                }
                None => mode.Format = D3DFMT_X8R8G8B8,
            }
            pp.BackBufferFormat = mode.Format;
            pp.BackBufferCount = 1;
            pp.SwapEffect = D3DSWAPEFFECT_DISCARD;
            pp.Windowed = TRUE;
            pp.hDeviceWindow = self.hwnd;
            pp.EnableAutoDepthStencil = TRUE;
            pp.AutoDepthStencilFormat = D3DFMT_D16;
            let samples = D3DMULTISAMPLE_TYPE(self.display.samples as i32);
            if self.display.samples != 0 && d3d.as_ref().is_some_and(|api|
                [mode.Format, D3DFMT_D16].into_iter().all(|format|
                    api.CheckDeviceMultiSampleType(D3DADAPTER_DEFAULT, D3DDEVTYPE_HAL,
                        format, true, samples, std::ptr::null_mut()).is_ok()))
            {
                pp.MultiSampleType = samples;
            } else {
                self.display.samples = 0;
            }
            pp.PresentationInterval = if self.display.vsync { D3DPRESENT_INTERVAL_DEFAULT }
                else { D3DPRESENT_INTERVAL_IMMEDIATE } as u32;

            device
                .Reset(&mut pp)
                .map_err(|e| format!("Reset {width}x{height}: {e}"))?;
            // Как и в jME после resize, viewport = весь новый backbuffer.
            let viewport = D3DVIEWPORT9 {
                X: 0,
                Y: 0,
                Width: width,
                Height: height,
                MinZ: 0.0,
                MaxZ: 1.0,
            };
            device
                .SetViewport(&viewport)
                .map_err(|e| format!("SetViewport {width}x{height}: {e}"))?;
        }
        self.width = width;
        self.height = height;
        log::warn!("D3D9 resize: backbuffer {width}x{height}");
        Ok(())
    }

    /// Загрузка геометрии сцены в вершинный буфер.
    pub fn upload_scene(&mut self, scene: &Scene) -> Result<(), String> {
        let device = self.device.as_ref().ok_or("no device")?;
        unsafe {
            // Пересоздать буфер под размер сцены
            let bytes_needed = (scene.vertices.len() * std::mem::size_of::<Vertex>()) as u32;
            let recreate = match &self.vertex_buffer {
                None => true,
                Some(vb) => {
                    let mut desc = D3DVERTEXBUFFER_DESC::default();
                    vb.GetDesc(&mut desc).ok();
                    desc.Size < bytes_needed
                }
            };
            if recreate {
                self.vertex_buffer = None;
                let mut caps = D3DCAPS9::default();
                if device.GetDeviceCaps(&mut caps).is_ok() {
                    log::warn!(
                        "D3D9 caps: DevCaps=0x{:08X} MaxPrimitiveCount={}",
                        caps.DevCaps,
                        caps.MaxPrimitiveCount
                    );
                }
                let size = bytes_needed.max(64 * 1024);
                let mut vb_out: Option<IDirect3DVertexBuffer9> = None;
                // Лестница совместимости: MANAGED -> SYSTEMMEM -> DEFAULT+DYNAMIC
                let ladder: &[(D3DPOOL, u32)] = &[
                    (D3DPOOL_MANAGED, 0),
                    (D3DPOOL_SYSTEMMEM, 0),
                    (D3DPOOL_DEFAULT, (D3DUSAGE_DYNAMIC | D3DUSAGE_WRITEONLY) as u32),
                ];
                let mut last_err = String::new();
                for (pool, usage) in ladder {
                    match device.CreateVertexBuffer(size, *usage, FVF, *pool, &mut vb_out, std::ptr::null_mut()) {
                        Ok(()) => {
                            log::warn!("CreateVertexBuffer ok: pool={pool:?}");
                            break;
                        }
                        Err(e) => {
                            last_err = format!("pool={pool:?}: {e}");
                            log::warn!("CreateVertexBuffer fail {last_err}");
                        }
                    }
                }
                self.vertex_buffer = vb_out;
                if self.vertex_buffer.is_none() {
                    return Err(format!("ни один пул не сработал ({last_err}, {size} байт)"));
                }
            }

            let vertex_size = std::mem::size_of::<Vertex>();
            let static_count = scene.static_vertex_count.min(scene.vertices.len());
            let plan = upload_plan(
                scene.vertices.len(),
                static_count,
                self.uploaded_static,
                self.full_upload,
                recreate,
            );
            let vb = self.vertex_buffer.as_ref().unwrap();
            if !matches!(plan, UploadPlan::Full) {
                if let Some(dirty) = &self.static_colors_dirty {
                    let start = dirty.start.min(static_count);
                    let end = dirty.end.min(static_count);
                    if start < end {
                        let bytes = ((end - start) * vertex_size) as u32;
                        let mut data = std::ptr::null_mut();
                        vb.Lock((start * vertex_size) as u32, bytes, &mut data, 0)
                            .map_err(|error| format!("Lock static colours: {error}"))?;
                        let src = scene.vertices[start..end].as_ptr().cast::<u8>();
                        std::ptr::copy_nonoverlapping(src, data.cast::<u8>(), bytes as usize);
                        vb.Unlock().map_err(|error| format!("Unlock static colours: {error}"))?;
                    }
                }
            }
            match plan {
                UploadPlan::Full => {
                    let mut data = std::ptr::null_mut();
                    vb.Lock(0, 0, &mut data, 0)
                        .map_err(|e| format!("Lock failed: {e}"))?;
                    let bytes: &[u8] = std::slice::from_raw_parts(
                        scene.vertices.as_ptr() as *const u8,
                        scene.vertices.len() * vertex_size,
                    );
                    std::ptr::copy_nonoverlapping(bytes.as_ptr(), data as *mut u8, bytes.len());
                    vb.Unlock().map_err(|e| format!("Unlock failed: {e}"))?;
                    self.uploaded_static = static_count;
                }
                UploadPlan::Tail { start, count } => {
                    // Lock с offset и длиной хвоста: статический префикс
                    // остаётся в буфере как есть.
                    let offset = (start * vertex_size) as u32;
                    let tail_bytes = (count * vertex_size) as u32;
                    let mut data = std::ptr::null_mut();
                    vb.Lock(offset, tail_bytes, &mut data, 0)
                        .map_err(|e| format!("Lock tail failed: {e}"))?;
                    let src = scene.vertices[start..start + count].as_ptr() as *const u8;
                    std::ptr::copy_nonoverlapping(src, data as *mut u8, tail_bytes as usize);
                    vb.Unlock().map_err(|e| format!("Unlock tail failed: {e}"))?;
                }
                UploadPlan::None => {}
            }
            self.static_colors_dirty = None;
            self.vertex_count = scene.vertices.len();
            self.scene_uploaded = true;
            self.full_upload = false;
        }
        Ok(())
    }

    /// Порт `MapViewController.flashTile` на стороне рендера.
    ///
    /// `enabled=true` включает красное мигание тайлов, `false` — снимает.
    /// Возвращает затронутые тайлы для dirty-уведомлений. Вызывающий
    /// (сцена/триггеры) синхронизирует набор с `TileState.flashed_by`.
    pub fn flash_tile(
        &mut self,
        enabled: bool,
        points: impl IntoIterator<Item = TileIndex>,
    ) -> Vec<TileIndex> {
        self.flashed_tiles.flash(enabled, points)
    }

    /// Снять всё мигание (перезагрузка уровня/смена игрока).
    pub fn clear_flash_tiles(&mut self) {
        self.flashed_tiles.clear();
    }

    /// Кадр: очистка, матрицы, батчи по текстурам, Present.
    ///
    /// Совместимая обёртка: рамка всегда синяя (`TAG_OVERLAY`).
    #[allow(clippy::too_many_arguments)]
    pub fn render_frame(
        &mut self,
        camera: &crate::player_camera::PlayerCamera,
        scene: &Scene,
        textures: Option<&crate::tex_cache::TextureCache>,
        clear: [f32; 4],
        outline: Option<TileRect>,
        cursor_position: Option<[f64; 2]>,
        cursor_image: Option<CursorDraw<'_>>,
    ) -> Result<(), String> {
        self.render_frame_impl(
            camera,
            scene,
            textures,
            clear,
            outline.map(SelectionOutline::from),
            None,
            cursor_position,
            cursor_image,
            None,
        )
    }

    /// Кадр с цветом рамки (`SelectionHandler.ColorIndicator`): RED —
    /// невалидное действие (sell/room/door/trap), BLUE — валидное (U17/R28).
    #[allow(clippy::too_many_arguments)]
    pub fn render_frame_with_outline(
        &mut self,
        camera: &crate::player_camera::PlayerCamera,
        scene: &Scene,
        textures: Option<&crate::tex_cache::TextureCache>,
        clear: [f32; 4],
        outline: Option<SelectionOutline>,
        cursor_position: Option<[f64; 2]>,
        cursor_image: Option<CursorDraw<'_>>,
    ) -> Result<(), String> {
        self.render_frame_impl(
            camera,
            scene,
            textures,
            clear,
            outline,
            None,
            cursor_position,
            cursor_image,
            None,
        )
    }

    /// Кадр с деформацией контура по рельефу (U22). `deform` — порт
    /// `TerrainDeformer.deform`; пока `scene.rs` не передаёт деформер,
    /// используется плоский контур.
    #[allow(clippy::too_many_arguments)]
    pub fn render_frame_deformed(
        &mut self,
        camera: &crate::player_camera::PlayerCamera,
        scene: &Scene,
        textures: Option<&crate::tex_cache::TextureCache>,
        clear: [f32; 4],
        outline: Option<SelectionOutline>,
        deform: &dyn Fn([f32; 3]) -> [f32; 3],
        cursor_position: Option<[f64; 2]>,
        cursor_image: Option<CursorDraw<'_>>,
    ) -> Result<(), String> {
        self.render_frame_impl(
            camera,
            scene,
            textures,
            clear,
            outline,
            Some(deform),
            cursor_position,
            cursor_image,
            None,
        )
    }

    /// Кадр с экранным UI (`ok_ui::DrawCommand`) поверх мира и HUD.
    ///
    /// UI рисуется после HUD и до курсора, между `BeginScene`/`EndScene`.
    /// `ui_textures` — оригинальные EngineTextures, `ui_fonts` — шрифты,
    /// сгенерированные из BF4 (`FontAsset`).
    #[allow(clippy::too_many_arguments)]
    pub fn render_frame_with_ui(
        &mut self,
        camera: &crate::player_camera::PlayerCamera,
        scene: &Scene,
        textures: Option<&crate::tex_cache::TextureCache>,
        clear: [f32; 4],
        outline: Option<SelectionOutline>,
        cursor_position: Option<[f64; 2]>,
        cursor_image: Option<CursorDraw<'_>>,
        ui_commands: &[ok_ui::DrawCommand],
        ui_fonts: &[FontAsset],
        ui_textures: &crate::tex_cache::TextureCache,
    ) -> Result<(), String> {
        self.render_frame_impl(
            camera,
            scene,
            textures,
            clear,
            outline,
            None,
            cursor_position,
            cursor_image,
            Some(UiFrame {
                commands: ui_commands,
                fonts: ui_fonts,
                textures: ui_textures,
            }),
        )
    }

    /// Кадр с экранным UI и деформацией контура по рельефу.
    ///
    /// Это `render_frame_with_ui` + порт `TerrainDeformer.deform`, который
    /// использует сцена мира: HUD-команды рисуются поверх мира, курсор —
    /// последним. Нужен, чтобы переход на оригинальный `GameHUD.xml` не
    /// терял деформированный контур выделения.
    #[allow(clippy::too_many_arguments)]
    pub fn render_frame_with_ui_deformed(
        &mut self,
        camera: &crate::player_camera::PlayerCamera,
        scene: &Scene,
        textures: Option<&crate::tex_cache::TextureCache>,
        clear: [f32; 4],
        outline: Option<SelectionOutline>,
        deform: &dyn Fn([f32; 3]) -> [f32; 3],
        cursor_position: Option<[f64; 2]>,
        cursor_image: Option<CursorDraw<'_>>,
        ui_commands: &[ok_ui::DrawCommand],
        ui_fonts: &[FontAsset],
        ui_textures: &crate::tex_cache::TextureCache,
    ) -> Result<(), String> {
        self.render_frame_impl(
            camera,
            scene,
            textures,
            clear,
            outline,
            Some(deform),
            cursor_position,
            cursor_image,
            Some(UiFrame {
                commands: ui_commands,
                fonts: ui_fonts,
                textures: ui_textures,
            }),
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn render_frame_impl(
        &mut self,
        camera: &crate::player_camera::PlayerCamera,
        scene: &Scene,
        textures: Option<&crate::tex_cache::TextureCache>,
        clear: [f32; 4],
        outline: Option<SelectionOutline>,
        deform: Option<&dyn Fn([f32; 3]) -> [f32; 3]>,
        cursor_position: Option<[f64; 2]>,
        cursor_image: Option<CursorDraw<'_>>,
        ui: Option<UiFrame<'_>>,
    ) -> Result<(), String> {
        let device = self.device.as_ref().ok_or("no device")?;
        unsafe {
            let color = argb(
                (clear[0] * 255.0) as u8,
                (clear[1] * 255.0) as u8,
                (clear[2] * 255.0) as u8,
                255,
            );
            device
                .Clear(
                    0,
                    std::ptr::null(),
                    (D3DCLEAR_TARGET | D3DCLEAR_ZBUFFER) as u32,
                    color,
                    1.0,
                    0,
                )
                .map_err(|e| format!("Clear failed: {e}"))?;

            device.BeginScene().map_err(|e| format!("BeginScene: {e}"))?;

            // Порт PlayerCamera: eye/at/up и FOV из линзы.
            // Java: setFrustumPerspective(2*atan(LENS_FOV_SCALE/lens), aspect, 0.1f, 100f).
            let eye = camera.eye;
            let at = camera.look_at_3d();
            let up = camera.up;
            let aspect = self.width as f32 / self.height as f32;
            let view = Matrix::look_at(eye, at, up);
            let proj = Matrix::perspective(camera.fov(), aspect, NEAR, FAR);

            let view_matrix = to_matrix4x4(&view);
            let proj_matrix = to_matrix4x4(&proj);
            let world_matrix = to_matrix4x4(&Matrix::identity());
            device
                .SetTransform(D3DTS_WORLD, &world_matrix)
                .map_err(|e| format!("SetTransform WORLD: {e}"))?;
            device
                .SetTransform(D3DTS_VIEW, &view_matrix)
                .map_err(|e| format!("SetTransform VIEW: {e}"))?;
            device
                .SetTransform(D3DTS_PROJECTION, &proj_matrix)
                .map_err(|e| format!("SetTransform PROJECTION: {e}"))?;

            device.SetRenderState(D3DRS_LIGHTING, FALSE.0 as u32).ok();
            let gamma = u32::from(self.display.gamma);
            device.SetRenderState(D3DRS_SRGBWRITEENABLE, gamma).ok();
            device.SetSamplerState(0, D3DSAMP_SRGBTEXTURE, gamma).ok();
            // Cull-режим для мира задаётся на батч по `DOUBLE_SIDED`
            // (`KmfModelLoader.setMaterialFlags`); по умолчанию — без
            // отсечения, чтобы экранные HUD/курсор-квады не пропали.
            device.SetRenderState(D3DRS_CULLMODE, D3DCULL_NONE.0 as u32).ok();
            device.SetRenderState(D3DRS_ZENABLE, TRUE.0 as u32).ok();

            // Текстурные стейты: MODULATE(текстура, diffuse), альфатест для вырезов
            device
                .SetTextureStageState(0, D3DTSS_COLOROP, D3DTOP_MODULATE.0 as u32)
                .ok();
            device
                .SetTextureStageState(0, D3DTSS_COLORARG1, D3DTA_TEXTURE)
                .ok();
            device
                .SetTextureStageState(0, D3DTSS_COLORARG2, D3DTA_DIFFUSE)
                .ok();
            device
                .SetTextureStageState(0, D3DTSS_ALPHAOP, D3DTOP_MODULATE.0 as u32)
                .ok();
            device
                .SetTextureStageState(0, D3DTSS_ALPHAARG1, D3DTA_TEXTURE)
                .ok();
            device
                .SetTextureStageState(0, D3DTSS_ALPHAARG2, D3DTA_DIFFUSE)
                .ok();
            // Порт `SetSamplerState` bilinear (`TorchControl.createTexture`,
            // jME default): MIN/MAG/MIP = LINEAR. Общий stage 0 — линейная
            // фильтрация применяется и к атласу пламени, и к текстурам мира.
            // HUD/курсор задают только render/texture stage states, поэтому
            // фильтрация их не ломает.
            let anisotropic = self.display.anisotropy > 1
                && device.SetSamplerState(0, D3DSAMP_MAXANISOTROPY, self.display.anisotropy).is_ok()
                && device.SetSamplerState(0, D3DSAMP_MINFILTER, D3DTEXF_ANISOTROPIC.0 as u32).is_ok();
            if !anisotropic {
                device.SetSamplerState(0, D3DSAMP_MINFILTER, D3DTEXF_LINEAR.0 as u32).ok();
            }
            device
                .SetSamplerState(0, D3DSAMP_MAGFILTER, D3DTEXF_LINEAR.0 as u32)
                .ok();
            device
                .SetSamplerState(0, D3DSAMP_MIPFILTER, D3DTEXF_LINEAR.0 as u32)
                .ok();
            device.SetRenderState(D3DRS_TEXTUREFACTOR, TAG_BLUE).ok();
            // Alpha discard включается только для Transparent-батчей
            // (HAS_ALPHA/ADDITIVE, порог 0.1). Opaque не тестируется:
            // иначе ALPHAREF=128 резал бы обычные текстуры.
            device
                .SetRenderState(D3DRS_ALPHATESTENABLE, FALSE.0 as u32)
                .ok();
            device
                .SetRenderState(D3DRS_ALPHAFUNC, D3DCMP_GREATEREQUAL.0 as u32)
                .ok();
            // Alpha blending для прозрачных батчей (вода). Сортировка
            // непрозрачные → прозрачные — в build_scene.
            device
                .SetRenderState(D3DRS_SRCBLEND, D3DBLEND_SRCALPHA.0 as u32)
                .ok();
            device
                .SetRenderState(D3DRS_DESTBLEND, D3DBLEND_INVSRCALPHA.0 as u32)
                .ok();
            device
                .SetRenderState(D3DRS_ZWRITEENABLE, TRUE.0 as u32)
                .ok();

            if self.vertex_count > 0 {
                if let Some(vb) = &self.vertex_buffer {
                    device
                        .SetStreamSource(0, vb, 0, std::mem::size_of::<Vertex>() as u32)
                        .map_err(|e| format!("SetStreamSource: {e}"))?;
                    device.SetFVF(FVF).map_err(|e| format!("SetFVF: {e}"))?;

                    // Диагностика только по RUST_LOG=debug: warn на каждый
                    // кадр сам по себе ронял FPS.
                    log::debug!(
                        "draw: вершин={} батчей={}",
                        self.vertex_count,
                        scene.batches.len()
                    );
                    // Непрозрачные — в порядке сцены, Transparent — far-to-near
                    // (jME `RenderQueue.Bucket.Transparent`, R18).
                    for index in batch_draw_order(&scene.batches, camera.eye) {
                        let batch = &scene.batches[index];
                        let additive_sprite = batch.unlit && batch.alpha_additive;
                        let source = if additive_sprite { D3DBLEND_ONE } else { D3DBLEND_SRCALPHA };
                        device.SetRenderState(D3DRS_SRCBLEND, source.0 as u32).ok();
                        let tex_name = &batch.texture;
                        let (start, count) = (batch.start, batch.count);
                        // Порт `RenderQueue.Bucket.Transparent`: blending и
                        // без записи Z; для непрозрачных — alpha test.
                        device
                            .SetRenderState(
                                D3DRS_ALPHABLENDENABLE,
                                if batch.alpha_blend {
                                    TRUE.0 as u32
                                } else {
                                    FALSE.0 as u32
                                },
                            )
                            .ok();
                        device
                            .SetRenderState(
                                D3DRS_DESTBLEND,
                                if batch.alpha_additive {
                                    D3DBLEND_ONE.0 as u32
                                } else {
                                    D3DBLEND_INVSRCALPHA.0 as u32
                                },
                            )
                            .ok();
                        device
                            .SetRenderState(
                                D3DRS_ZWRITEENABLE,
                                if batch.alpha_blend {
                                    FALSE.0 as u32
                                } else {
                                    TRUE.0 as u32
                                },
                            )
                            .ok();
                        // R16: cull off только для DOUBLE_SIDED.
                        device
                            .SetRenderState(D3DRS_CULLMODE, cull_mode(batch.double_sided))
                            .ok();
                        // R17: alpha discard только для Transparent;
                        // у opaque тест выключен (иначе ref 128 резал бы пиксели).
                        // Transparent solid colours (construction blueprints) use
                        // alpha blending without discarding their constant alpha.
                        let solid_unlit = batch.unlit && tex_name.is_none();
                        let (alpha_test, alpha_ref) = alpha_test_state(batch.alpha_blend && !additive_sprite && !solid_unlit);
                        device
                            .SetRenderState(
                                D3DRS_ALPHATESTENABLE,
                                if alpha_test { TRUE.0 as u32 } else { FALSE.0 as u32 },
                            )
                            .ok();
                        if alpha_test {
                            device
                                .SetRenderState(D3DRS_ALPHAREF, alpha_ref)
                                .ok();
                        }
                        // Ленивое создание D3D-текстуры из кеша
                        let tex = tex_name.as_ref().and_then(|name| {
                            if !self.textures.borrow().contains_key(name) {
                                if let Some((w, h, px)) = textures.and_then(|c| c.get(name)) {
                                    if let Err(e) = self.ensure_texture(name, w, h, &px) {
                                        log::error!("ensure_texture {name} ({w}x{h}): {e}");
                                    }
                                }
                            }
                            self.textures.borrow().get(name).cloned()
                        });
                        match &tex {
                            Some(t) => {
                                let base: &IDirect3DBaseTexture9 = t;
                                device
                                    .SetTexture(0, base)
                                    .map_err(|e| format!("SetTexture: {e}"))?;
                            }
                            None => {
                                device.SetTexture(0, None).ok();
                            }
                        }
                        // R22: UnitFlower в Java создан с
                        // `setDepthTest(false)` — цветок всегда поверх мира.
                        // Это отдельный флаг: tagged-тайлы глубину не
                        // отключают (`applyHighlight` не трогает ZENABLE).
                        device
                            .SetRenderState(D3DRS_ZENABLE, z_enable(batch.no_depth_test))
                            .ok();
                        // Базовая стадия: MODULATE(текстура, освещённый
                        // diffuse). У tagged-тайлов к diffuse уже прибавлен
                        // TAG_BASE (`add_tag_base`), а здесь аддитивная
                        // стадия 1 добавляет постоянный TAG_OVERLAY (TFACTOR)
                        // поверх текстуры — порт `TintOverlay`.
                        device
                            .SetTextureStageState(0, D3DTSS_COLOROP, D3DTOP_MODULATE.0 as u32)
                            .ok();
                        device
                            .SetTextureStageState(0, D3DTSS_COLORARG2, D3DTA_DIFFUSE)
                            .ok();
                        if batch.tagged || batch.model_highlight {
                            let tint = if batch.model_highlight { ok_game::tile_selection::FLASH_OVERLAY } else { TAG_BLUE };
                            device.SetRenderState(D3DRS_TEXTUREFACTOR, tint).ok();
                            device
                                .SetTextureStageState(1, D3DTSS_COLOROP, D3DTOP_ADD.0 as u32)
                                .ok();
                            device
                                .SetTextureStageState(1, D3DTSS_COLORARG1, D3DTA_CURRENT)
                                .ok();
                            device
                                .SetTextureStageState(1, D3DTSS_COLORARG2, D3DTA_TFACTOR)
                                .ok();
                            device
                                .SetTextureStageState(1, D3DTSS_ALPHAOP, D3DTOP_DISABLE.0 as u32)
                                .ok();
                        }
                        device
                            .DrawPrimitive(
                                D3DPT_TRIANGLELIST,
                                start as u32,
                                (count / 3) as u32,
                            )
                            .map_err(|e| format!("DrawPrimitive: {e}"))?;
                        if batch.tagged || batch.model_highlight {
                            // Стадия 1 общая на кадр — после tagged-батча
                            // вернуть её выключенной.
                            device
                                .SetTextureStageState(1, D3DTSS_COLOROP, D3DTOP_DISABLE.0 as u32)
                                .ok();
                        }
                    }
                    device.SetTexture(0, None).ok();
                    device
                        .SetRenderState(D3DRS_ALPHABLENDENABLE, FALSE.0 as u32)
                        .ok();
                    device
                        .SetRenderState(D3DRS_ZWRITEENABLE, TRUE.0 as u32)
                        .ok();
                    // Вернуть экранный cull-режим для HUD/курсора.
                    device
                        .SetRenderState(D3DRS_CULLMODE, D3DCULL_NONE.0 as u32)
                        .ok();
                    device
                        .SetRenderState(D3DRS_ALPHATESTENABLE, FALSE.0 as u32)
                        .ok();
                }
            }

            // U21/R29: красный аддитивный FLASH_OVERLAY поверх мигающих
            // тайлов. Java рисует его через Tint материала; здесь — плоский
            // экранный квад на полу тайла.
            if !self.flashed_tiles.is_empty() {
                let color = SelectionColor::Red.overlay();
                let vertices = flash_overlay_vertices(
                    self.flashed_tiles.iter(),
                    color,
                    &view,
                    &proj,
                    self.width,
                    self.height,
                );
                if !vertices.is_empty() {
                    device.SetTexture(0, None).ok();
                    device
                        .SetRenderState(D3DRS_ALPHABLENDENABLE, TRUE.0 as u32)
                        .ok();
                    device
                        .SetRenderState(D3DRS_SRCBLEND, D3DBLEND_ONE.0 as u32)
                        .ok();
                    device
                        .SetRenderState(D3DRS_DESTBLEND, D3DBLEND_ONE.0 as u32)
                        .ok();
                    device
                        .SetRenderState(D3DRS_ZWRITEENABLE, FALSE.0 as u32)
                        .ok();
                    device
                        .SetRenderState(D3DRS_ALPHATESTENABLE, FALSE.0 as u32)
                        .ok();
                    device
                        .SetTextureStageState(0, D3DTSS_COLOROP, D3DTOP_SELECTARG1.0 as u32)
                        .ok();
                    device
                        .SetTextureStageState(0, D3DTSS_COLORARG1, D3DTA_DIFFUSE)
                        .ok();
                    device
                        .SetTextureStageState(0, D3DTSS_ALPHAOP, D3DTOP_SELECTARG1.0 as u32)
                        .ok();
                    device
                        .SetTextureStageState(0, D3DTSS_ALPHAARG1, D3DTA_DIFFUSE)
                        .ok();
                    device
                        .SetFVF(D3DFVF_XYZRHW | D3DFVF_DIFFUSE)
                        .map_err(|e| format!("SetFVF flash: {e}"))?;
                    device
                        .DrawPrimitiveUP(
                            D3DPT_TRIANGLELIST,
                            (vertices.len() / 3) as u32,
                            vertices.as_ptr().cast(),
                            std::mem::size_of::<OutlineVertex>() as u32,
                        )
                        .map_err(|e| format!("DrawPrimitiveUP flash: {e}"))?;
                    device
                        .SetRenderState(D3DRS_ALPHABLENDENABLE, FALSE.0 as u32)
                        .ok();
                    device
                        .SetRenderState(D3DRS_DESTBLEND, D3DBLEND_INVSRCALPHA.0 as u32)
                        .ok();
                    device
                        .SetRenderState(D3DRS_ZWRITEENABLE, TRUE.0 as u32)
                        .ok();
                }
            }

            if let Some(outline) = outline {
                let color = outline.overlay_color();
                let vertices = match deform {
                    Some(deform) => outline_vertices_deformed(
                        outline.tiles,
                        color,
                        &view,
                        &proj,
                        self.width,
                        self.height,
                        deform,
                    ),
                    None => outline_vertices(
                        outline.tiles,
                        color,
                        &view,
                        &proj,
                        self.width,
                        self.height,
                    ),
                };
                if !vertices.is_empty() {
                    device.SetTextureStageState(0, D3DTSS_COLOROP, D3DTOP_SELECTARG1.0 as u32).ok();
                    device.SetTextureStageState(0, D3DTSS_COLORARG1, D3DTA_DIFFUSE).ok();
                    device.SetTextureStageState(0, D3DTSS_ALPHAOP, D3DTOP_SELECTARG1.0 as u32).ok();
                    device.SetTextureStageState(0, D3DTSS_ALPHAARG1, D3DTA_DIFFUSE).ok();
                    device.SetRenderState(D3DRS_ALPHATESTENABLE, FALSE.0 as u32).ok();
                    device.SetFVF(D3DFVF_XYZRHW | D3DFVF_DIFFUSE)
                        .map_err(|e| format!("SetFVF outline: {e}"))?;
                    device.DrawPrimitiveUP(D3DPT_TRIANGLELIST, (vertices.len() / 3) as u32,
                        vertices.as_ptr().cast(), std::mem::size_of::<OutlineVertex>() as u32)
                        .map_err(|e| format!("DrawPrimitiveUP outline: {e}"))?;
                }
            }

            // HUD/рука рисуются в экранных координатах поверх мира.
            // Геометрический курсор — только fallback, если PNG из Sprite.WAD
            // недоступен. Текстурированный курсор рисуется последним.
            let geometric_cursor = if cursor_image.is_some() {
                None
            } else {
                cursor_position
            };
            let hud = if self.hud_enabled {
                hud_vertices(self.width, self.height, geometric_cursor)
            } else {
                Vec::new()
            };
            if !hud.is_empty() {
                device.SetTexture(0, None).ok();
                device.SetRenderState(D3DRS_ZENABLE, FALSE.0 as u32).ok();
                device.SetRenderState(D3DRS_ZWRITEENABLE, FALSE.0 as u32).ok();
                device.SetRenderState(D3DRS_ALPHABLENDENABLE, TRUE.0 as u32).ok();
                device.SetRenderState(D3DRS_SRCBLEND, D3DBLEND_SRCALPHA.0 as u32).ok();
                device.SetRenderState(D3DRS_DESTBLEND, D3DBLEND_INVSRCALPHA.0 as u32).ok();
                device.SetRenderState(D3DRS_ALPHATESTENABLE, FALSE.0 as u32).ok();
                device.SetTextureStageState(0, D3DTSS_COLOROP, D3DTOP_SELECTARG1.0 as u32).ok();
                device.SetTextureStageState(0, D3DTSS_COLORARG1, D3DTA_DIFFUSE).ok();
                device.SetTextureStageState(0, D3DTSS_ALPHAOP, D3DTOP_SELECTARG1.0 as u32).ok();
                device.SetTextureStageState(0, D3DTSS_ALPHAARG1, D3DTA_DIFFUSE).ok();
                device.SetFVF(D3DFVF_XYZRHW | D3DFVF_DIFFUSE)
                    .map_err(|e| format!("SetFVF HUD: {e}"))?;
                device.DrawPrimitiveUP(
                    D3DPT_TRIANGLELIST,
                    (hud.len() / 3) as u32,
                    hud.as_ptr().cast(),
                    std::mem::size_of::<UiVertex>() as u32,
                ).map_err(|e| format!("DrawPrimitiveUP HUD: {e}"))?;
                device.SetRenderState(D3DRS_ALPHABLENDENABLE, FALSE.0 as u32).ok();
                device.SetRenderState(D3DRS_ZWRITEENABLE, TRUE.0 as u32).ok();
            }

            // UI поверх мира и HUD, но под курсором.
            if let Some(ui) = ui {
                self.draw_ui_device(device, ui.commands, ui.fonts, ui.textures)?;
            }

            if let Some(draw) = cursor_image {
                self.draw_cursor(device, &draw)?;
            }
            device.EndScene().map_err(|e| format!("EndScene: {e}"))?;
            device
                .Present(
                    std::ptr::null(),
                    std::ptr::null(),
                    windows::Win32::Foundation::HWND::default(),
                    std::ptr::null(),
                )
                .map_err(|e| format!("Present: {e}"))?;
        }
        Ok(())
    }

    /// Нарисовать экранный UI (`ok_ui::DrawCommand`) текущим устройством.
    ///
    /// Вызывать между `BeginScene`/`EndScene`. Внутри кадра это делает
    /// `render_frame_with_ui` — после HUD и до курсора. Текстуры берутся из
    /// оригинального `TextureCache` (EngineTextures), страницы шрифта — из
    /// `fonts` (`FontAsset.pages`), D3D-текстуры кешируются в `Renderer`.
    pub fn draw_ui(
        &self,
        commands: &[ok_ui::DrawCommand],
        fonts: &[FontAsset],
        textures: &crate::tex_cache::TextureCache,
    ) -> Result<(), String> {
        let device = self.device.clone().ok_or("no device")?;
        self.draw_ui_device(&device, commands, fonts, textures)
    }

    /// Пометить D3D-текстуру устаревшей: следующий кадр загрузит её заново.
    ///
    /// `ensure_texture` кеширует текстуры по имени, поэтому кадры видео с
    /// постоянным именем нужно явно перезаливать (`TextureCache::put`).
    pub fn invalidate_texture(&self, name: &str) {
        self.textures.borrow_mut().remove(name);
    }

    /// Общая отрисовка UI с уже полученным устройством.
    fn draw_ui_device(
        &self,
        device: &IDirect3DDevice9,
        commands: &[ok_ui::DrawCommand],
        fonts: &[FontAsset],
        textures: &crate::tex_cache::TextureCache,
    ) -> Result<(), String> {
        let batches = crate::ui_draw::build(commands, fonts, textures);
        if batches.is_empty() {
            return Ok(());
        }
        unsafe {
            device.SetRenderState(D3DRS_ZENABLE, FALSE.0 as u32).ok();
            device.SetRenderState(D3DRS_ZWRITEENABLE, FALSE.0 as u32).ok();
            device.SetRenderState(D3DRS_ALPHABLENDENABLE, TRUE.0 as u32).ok();
            device.SetRenderState(D3DRS_SRCBLEND, D3DBLEND_SRCALPHA.0 as u32).ok();
            device.SetRenderState(D3DRS_DESTBLEND, D3DBLEND_INVSRCALPHA.0 as u32).ok();
            device.SetRenderState(D3DRS_ALPHATESTENABLE, FALSE.0 as u32).ok();
            device.SetRenderState(D3DRS_CULLMODE, D3DCULL_NONE.0 as u32).ok();
            // Тинт/цвет текста: diffuse модулирует текстуру.
            device
                .SetTextureStageState(0, D3DTSS_COLOROP, D3DTOP_MODULATE.0 as u32)
                .ok();
            device
                .SetTextureStageState(0, D3DTSS_COLORARG1, D3DTA_TEXTURE)
                .ok();
            device
                .SetTextureStageState(0, D3DTSS_COLORARG2, D3DTA_DIFFUSE)
                .ok();
            device
                .SetTextureStageState(0, D3DTSS_ALPHAOP, D3DTOP_MODULATE.0 as u32)
                .ok();
            device
                .SetTextureStageState(0, D3DTSS_ALPHAARG1, D3DTA_TEXTURE)
                .ok();
            device
                .SetTextureStageState(0, D3DTSS_ALPHAARG2, D3DTA_DIFFUSE)
                .ok();
            device
                .SetFVF(crate::ui_draw::FVF)
                .map_err(|e| format!("SetFVF UI: {e}"))?;

            for batch in &batches {
                let texture: Option<IDirect3DTexture9> = match &batch.texture {
                    crate::ui_draw::BatchTexture::Solid => None,
                    crate::ui_draw::BatchTexture::Image(name) => {
                        let Some((w, h, pixels)) = textures.get(name) else {
                            log::warn!("UI: текстура {name:?} не декодировалась");
                            continue;
                        };
                        Some(self.ensure_texture(name, w, h, pixels.as_slice())?)
                    }
                    crate::ui_draw::BatchTexture::FontPage { font, page } => {
                        let Some(font_asset) = fonts.get(*font) else {
                            continue;
                        };
                        let Some((w, h, pixels)) = font_asset.pages.get(*page as usize) else {
                            continue;
                        };
                        let key = format!("ui-font:{font}:{page}");
                        Some(self.ensure_texture(&key, *w, *h, pixels.as_slice())?)
                    }
                };
                let base: Option<&IDirect3DBaseTexture9> = match texture.as_ref() {
                    Some(texture) => {
                        let base: &IDirect3DBaseTexture9 = texture;
                        Some(base)
                    }
                    None => None,
                };
                device.SetTexture(0, base).ok();
                device
                    .DrawPrimitiveUP(
                        D3DPT_TRIANGLELIST,
                        (batch.vertices.len() / 3) as u32,
                        batch.vertices.as_ptr().cast(),
                        std::mem::size_of::<crate::ui_draw::UiVertex>() as u32,
                    )
                    .map_err(|e| format!("DrawPrimitiveUP UI: {e}"))?;
            }

            device.SetTexture(0, None).ok();
            device.SetRenderState(D3DRS_ALPHABLENDENABLE, FALSE.0 as u32).ok();
            device.SetRenderState(D3DRS_ZWRITEENABLE, TRUE.0 as u32).ok();
            device.SetRenderState(D3DRS_ZENABLE, TRUE.0 as u32).ok();
        }
        Ok(())
    }

    /// Нарисовать руку-курсор поверх мира и HUD.
    ///
    /// Квад — экранные координаты (XYZRHW), текстура — вертикальная лента
    /// кадров. Позиция = мышь минус hotspot (от левого верхнего угла кадра).
    fn draw_cursor(
        &self,
        device: &IDirect3DDevice9,
        draw: &CursorDraw<'_>,
    ) -> Result<(), String> {
        let image = draw.image;
        let layout = image.layout;
        let key = format!("cursor:{}", image.file);
        let texture = self.ensure_texture(
            &key,
            layout.frame_width,
            layout.texture_height(),
            &image.pixels,
        )?;
        let ([u0, u1], [v0, v1]) = image.uv(draw.frame);

        let x0 = draw.screen[0] - layout.hotspot_x as f32;
        let y0 = draw.screen[1] - layout.hotspot_y as f32;
        let x1 = x0 + layout.frame_width as f32;
        let y1 = y0 + layout.frame_height as f32;
        let vertex = |x: f32, y: f32, u: f32, v: f32| CursorVertex {
            x,
            y,
            z: 0.0,
            rhw: 1.0,
            color: 0xFFFF_FFFF,
            u,
            v,
        };
        let vertices = [
            vertex(x0, y0, u0, v0),
            vertex(x1, y0, u1, v0),
            vertex(x0, y1, u0, v1),
            vertex(x0, y1, u0, v1),
            vertex(x1, y0, u1, v0),
            vertex(x1, y1, u1, v1),
        ];

        unsafe {
            let base: &IDirect3DBaseTexture9 = &texture;
            device
                .SetTexture(0, base)
                .map_err(|e| format!("курсор SetTexture: {e}"))?;
            device.SetRenderState(D3DRS_ZENABLE, FALSE.0 as u32).ok();
            device.SetRenderState(D3DRS_ZWRITEENABLE, FALSE.0 as u32).ok();
            device.SetRenderState(D3DRS_ALPHABLENDENABLE, TRUE.0 as u32).ok();
            device.SetRenderState(D3DRS_SRCBLEND, D3DBLEND_SRCALPHA.0 as u32).ok();
            device.SetRenderState(D3DRS_DESTBLEND, D3DBLEND_INVSRCALPHA.0 as u32).ok();
            device.SetRenderState(D3DRS_ALPHATESTENABLE, FALSE.0 as u32).ok();
            device.SetTextureStageState(0, D3DTSS_COLOROP, D3DTOP_SELECTARG1.0 as u32).ok();
            device.SetTextureStageState(0, D3DTSS_COLORARG1, D3DTA_TEXTURE).ok();
            device.SetTextureStageState(0, D3DTSS_ALPHAOP, D3DTOP_SELECTARG1.0 as u32).ok();
            device.SetTextureStageState(0, D3DTSS_ALPHAARG1, D3DTA_TEXTURE).ok();
            device.SetFVF(FVF_CURSOR).map_err(|e| format!("SetFVF курсор: {e}"))?;
            device
                .DrawPrimitiveUP(
                    D3DPT_TRIANGLELIST,
                    (vertices.len() / 3) as u32,
                    vertices.as_ptr().cast(),
                    std::mem::size_of::<CursorVertex>() as u32,
                )
                .map_err(|e| format!("DrawPrimitiveUP курсор: {e}"))?;
            device.SetTexture(0, None).ok();
            device.SetRenderState(D3DRS_ALPHABLENDENABLE, FALSE.0 as u32).ok();
            device.SetRenderState(D3DRS_ZWRITEENABLE, TRUE.0 as u32).ok();
            device.SetRenderState(D3DRS_ZENABLE, TRUE.0 as u32).ok();
        }
        Ok(())
    }

    /// D3D-текстура по имени (создаётся лениво из кеша EngineTextures).
    fn ensure_texture(
        &self,
        name: &str,
        w: u32,
        h: u32,
        pixels: &[u32],
    ) -> Result<IDirect3DTexture9, String> {
        if let Some(t) = self.textures.borrow().get(name) {
            return Ok(t.clone());
        }
        let device = self.device.as_ref().ok_or("no device")?;
        unsafe {
            let mut tex_out: Option<IDirect3DTexture9> = None;
            device
                .CreateTexture(w, h, 1, 0, D3DFMT_A8R8G8B8, D3DPOOL_MANAGED, &mut tex_out, std::ptr::null_mut())
                .map_err(|e| format!("CreateTexture {name}: {e}"))?;
            let tex = tex_out.ok_or("CreateTexture не вернул текстуру")?;
            let mut rect = D3DLOCKED_RECT::default();
            tex.LockRect(0, &mut rect, std::ptr::null(), 0)
                .map_err(|e| format!("LockRect {name}: {e}"))?;
            let pitch = rect.Pitch as usize;
            let dst = rect.pBits as *mut u8;
            for y in 0..h as usize {
                let row = dst.add(y * pitch) as *mut u32;
                let src_row = &pixels[y * w as usize..(y + 1) * w as usize];
                for (x, px) in src_row.iter().enumerate() {
                    *row.add(x) = *px;
                }
            }
            tex.UnlockRect(0).ok();
            self.textures.borrow_mut().insert(name.to_string(), tex.clone());
            Ok(tex)
        }
    }

    /// Сброс заливки сцены: статика пересобралась, нужна полная перезаливка.
    pub fn invalidate_scene(&mut self) {
        self.scene_uploaded = false;
        self.full_upload = true;
    }

    /// Перестроилась только динамика: переписать хвост после статики.
    pub fn invalidate_dynamic(&mut self) {
        self.scene_uploaded = false;
    }

    /// Merge colour changes across frames if the last upload did not succeed.
    pub(crate) fn invalidate_static_colors(&mut self, range: std::ops::Range<usize>) {
        self.scene_uploaded = false;
        self.static_colors_dirty = Some(match self.static_colors_dirty.take() {
            Some(old) => old.start.min(range.start)..old.end.max(range.end),
            None => range,
        });
    }

    /// Скриншот: GetRenderTargetData → PNG-совместимые RGBA пиксели.
    pub fn screenshot_rgba(&self) -> Result<(u32, u32, Vec<u8>), String> {
        let device = self.device.as_ref().ok_or("no device")?;
        unsafe {
            let rt = device
                .GetRenderTarget(0)
                .map_err(|e| format!("GetRenderTarget: {e}"))?;

            let mut desc = D3DSURFACE_DESC::default();
            rt.GetDesc(&mut desc)
                .map_err(|e| format!("RT GetDesc: {e}"))?;
            let (w, h) = (desc.Width, desc.Height);

            // GetRenderTargetData не принимает мультисэмплированный буфер.
            let rt = if desc.MultiSampleType.0 != 0 {
                let mut resolved = None;
                device.CreateRenderTarget(w, h, desc.Format, D3DMULTISAMPLE_TYPE(0), 0,
                    false, &mut resolved, std::ptr::null_mut()).map_err(|e| e.to_string())?;
                let surface = resolved.ok_or("MSAA resolve failed")?;
                device.StretchRect(&rt, std::ptr::null(), &surface, std::ptr::null(), D3DTEXF_NONE)
                    .map_err(|e| e.to_string())?;
                surface
            } else { rt };

            // Поверхность должна СОВПАДАТЬ по формату с рендер-таргетом
            let mut surface_out: Option<IDirect3DSurface9> = None;
            device
                .CreateOffscreenPlainSurface(
                    w,
                    h,
                    desc.Format,
                    D3DPOOL_SYSTEMMEM,
                    &mut surface_out,
                    std::ptr::null_mut(),
                )
                .map_err(|e| format!("CreateOffscreenPlainSurface: {e}"))?;
            let sysmem = surface_out.ok_or("не создана offscreen-поверхность")?;
            device
                .GetRenderTargetData(&rt, &sysmem)
                .map_err(|e| format!("GetRenderTargetData: {e}"))?;

            let mut rect = D3DLOCKED_RECT::default();
            sysmem
                .LockRect(&mut rect, std::ptr::null(), 0)
                .map_err(|e| format!("LockRect: {e}"))?;
            let pitch = rect.Pitch as usize;
            let data = rect.pBits as *const u8;
            let mut rgba = Vec::with_capacity((w * h * 4) as usize);
            for y in 0..h as usize {
                let row = data.add(y * pitch);
                for x in 0..w as usize {
                    let b = *row.add(x * 4);
                    let g = *row.add(x * 4 + 1);
                    let r = *row.add(x * 4 + 2);
                    let a = *row.add(x * 4 + 3);
                    rgba.extend_from_slice(&[r, g, b, a]);
                }
            }
            sysmem.UnlockRect().ok();
            Ok((w, h, rgba))
        }
    }
}

/// Проверка доступности D3D9 (для диагностики).
pub fn adapter_info() -> String {
    unsafe {
        let Some(d3d) = Direct3DCreate9(D3D_SDK_VERSION) else {
            return "D3D9 недоступен".into();
        };
        let mut id = D3DADAPTER_IDENTIFIER9::default();
        if d3d.GetAdapterIdentifier(D3DADAPTER_DEFAULT, 0, &mut id).is_err() {
            return "адаптер не найден".into();
        }
        let name_bytes: Vec<u8> = id.Description.iter().map(|&c| c as u8).collect();
        let name = String::from_utf8_lossy(&name_bytes)
            .trim_end_matches(char::from(0))
            .to_string();
        name.to_owned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn opaque_has_no_alpha_discard() {
        // R17: Java ставит AlphaDiscardThreshold 0.1 только для
        // HAS_ALPHA/ADDITIVE. Opaque с ALPHAREF=128 не должен резать пиксели.
        assert!(alpha_test_keeps(128, false), "opaque alpha=128 проходит");
        assert!(alpha_test_keeps(0, false), "opaque вообще без discard");
        assert!(alpha_test_keeps(128, true), "transparent alpha=128 проходит");
        assert!(!alpha_test_keeps(20, true), "transparent alpha<0.1 режется");

        let (enabled, reference) = alpha_test_state(true);
        assert!(enabled);
        assert_eq!(reference, ALPHA_DISCARD_REF);
        assert_eq!(ALPHA_DISCARD_REF, 26); // 0.1 * 255, Java threshold
    }

    #[test]
    fn depth_test_only_off_for_billboards() {
        // (6): UnitFlower — единственный no_depth_test; tagged-тайлы
        // выделяются тинтом и глубину не отключают (как Java).
        assert_eq!(z_enable(false), TRUE.0 as u32);
        assert_eq!(z_enable(true), FALSE.0 as u32);
    }

    #[test]
    fn upload_plan_copies_only_the_dynamic_tail() {
        // Статика не менялась — копируется только хвост [static..].
        assert_eq!(
            upload_plan(100, 80, 80, false, false),
            UploadPlan::Tail { start: 80, count: 20 }
        );
        // Только статика — копировать нечего.
        assert_eq!(upload_plan(80, 80, 80, false, false), UploadPlan::None);
        // Пустая сцена — `static_count == 0`, по контракту Full.
        assert_eq!(upload_plan(0, 0, 0, false, false), UploadPlan::Full);
        // Полная перезаливка: флаг, пересоздание буфера, смена статики.
        assert_eq!(upload_plan(100, 80, 80, true, false), UploadPlan::Full);
        assert_eq!(upload_plan(100, 80, 80, false, true), UploadPlan::Full);
        assert_eq!(upload_plan(100, 70, 80, false, false), UploadPlan::Full);
        // `ScenePart::Full` (static_count == 0) всегда грузит всё.
        assert_eq!(upload_plan(100, 0, 0, false, false), UploadPlan::Full);
    }

    #[test]
    fn cull_off_only_for_double_sided() {
        // R16: D3DCULL_NONE только при MaterialFlag.DOUBLE_SIDED. Лицевые грани
        // в данных — CCW, поэтому D3D отсекает CW-сторону (иначе пропадают тайлы).
        assert_eq!(cull_mode(true), D3DCULL_NONE.0 as u32);
        assert_eq!(cull_mode(false), D3DCULL_CW.0 as u32);
        assert_ne!(cull_mode(false), D3DCULL_NONE.0 as u32);
    }

    fn test_view_projection() -> (Matrix, Matrix) {
        // View = identity: world (x, height, z) -> view space. Ортопроекция
        // смотрит вдоль Z, поэтому высота тайла — вертикаль экрана.
        (
            Matrix::identity(),
            Matrix::ortho(-2.0, 2.0, -2.0, 2.0, NEAR, FAR),
        )
    }

    #[test]
    fn outline_uses_the_requested_indicator_color() {
        // R28/U17: цвет рамки — параметр, а не зашитый TAG_BLUE.
        let rect = TileRect {
            min: (0, 1),
            max: (0, 1),
        };
        let (view, proj) = test_view_projection();
        let blue = outline_vertices(rect, SelectionColor::Blue.overlay(), &view, &proj, 640, 480);
        let red = outline_vertices(rect, SelectionColor::Red.overlay(), &view, &proj, 640, 480);
        assert_eq!(blue.len(), 72);
        assert_eq!(red.len(), 72);
        assert!(blue.iter().all(|v| v.color == 0xFF3F_40FF));
        assert!(red.iter().all(|v| v.color == 0xFFFF_4041));
        assert_eq!(SelectionOutline::red(rect).overlay_color(), 0xFFFF_4041);
    }

    #[test]
    fn deformed_outline_subdivides_and_rides_above_the_floor() {
        // U22: контур режется шагами OUTLINE_STEP и поднимается деформером.
        let rect = TileRect {
            min: (0, 1),
            max: (0, 1),
        };
        let (view, proj) = test_view_projection();
        let color = SelectionColor::Blue.overlay();
        let flat = outline_vertices(rect, color, &view, &proj, 640, 480);
        let deform = |mut p: [f32; 3]| {
            p[1] += 0.5;
            p
        };
        let lifted = outline_vertices_deformed(rect, color, &view, &proj, 640, 480, &deform);
        assert!(
            lifted.len() > flat.len(),
            "деформация должна дать больше сегментов: {} vs {}",
            lifted.len(),
            flat.len()
        );
        let average_y = |vertices: &[OutlineVertex]| {
            vertices.iter().map(|v| v.y).sum::<f32>() / vertices.len() as f32
        };
        // Поднятый мир проецируется выше по экрану (меньше Y).
        assert!(average_y(&lifted) < average_y(&flat));
    }

    #[test]
    fn flash_overlay_draws_red_quads_per_tile() {
        // U21/R29: FLASH_OVERLAY — красный аддитивный слой.
        let (view, proj) = test_view_projection();
        let tiles = [(1, 1), (2, 3)];
        let vertices = flash_overlay_vertices(
            tiles.iter().copied(),
            SelectionColor::Red.overlay(),
            &view,
            &proj,
            640,
            480,
        );
        assert_eq!(vertices.len(), tiles.len() * 6);
        assert!(vertices.iter().all(|v| v.color == 0xFFFF_4041));
        // За пределами near/far тайл пропускается.
        let far = flash_overlay_vertices(
            std::iter::once((0, 10_000)),
            SelectionColor::Red.overlay(),
            &view,
            &proj,
            640,
            480,
        );
        assert!(far.is_empty());
    }
}

