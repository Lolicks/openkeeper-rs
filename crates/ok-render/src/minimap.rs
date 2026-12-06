//! Порт `toniarts.openkeeper.view.minimap.*` — растеризация миникарты.
//!
//! Java-версия работает с 128×128 B,G,R буфером и jME-мешами. Здесь вся
//! математика вынесена в чистые функции:
//! * `ColourGrid` / `Palette` — вход (классы тайлов и палитра `MapColours.png`);
//! * `rebuild_fit_mode` / `rebuild_zoomed_mode` — растеризация тайлов и
//!   владельцев в RGBA (ровно то, что Java кладёт в `BGR8`-текстуру);
//! * `paint_markers` — маркеры (сердце, существа, ловушки, двери) поверх
//!   тайлов в тех же пиксельных координатах;
//! * yaw-функции (`disc_uv`, `panel_local_to_raster_pixel`, северный
//!   указатель) — поворот диска и попадание клика в тайл.
//!
//! Интеграция в `scene.rs` намеренно не сделана: корень рисует мир своим
//! путём, а этот модуль пока предоставляет только чистый API и тесты.

use std::f32::consts::{FRAC_PI_2, PI, TAU};

/// Порт `MinimapRasteriser.RASTER_SIZE`.
pub const RASTER_SIZE: usize = 128;
/// Байт на пиксель: RGBA. Java хранит BGR (3 байта); сцена сама решит,
/// какой формат ей нужен, здесь же канонический RGBA.
pub const RGBA_BYTES: usize = RASTER_SIZE * RASTER_SIZE * 4;
/// Порт `MinimapRasteriser.FIT_AXIS_PIXELS`.
pub const FIT_AXIS_PIXELS: i32 = 90;
/// Порт `MinimapRasteriser.FIT_AXIS_OFFSET`.
pub const FIT_AXIS_OFFSET: i32 = 20;
/// Порт `Player.NEUTRAL_PLAYER_ID`.
pub const NEUTRAL_PLAYER_ID: i16 = 2;
/// Порт `MinimapPalette.SIZE`.
pub const PALETTE_SIZE: usize = 549;
/// Порт `WorldUtils.TILE_WIDTH` (в DK2 = 1.0).
pub const TILE_WIDTH: f32 = 1.0;
/// Порт `MinimapView.DISC_RADIUS_PX`.
pub const DISC_RADIUS_PX: f32 = RASTER_SIZE as f32 / 2.0;
/// Порт `MinimapView.NORTH_INDICATOR_MARGIN_PX`.
pub const NORTH_INDICATOR_MARGIN_PX: f32 = 5.0;
/// Порт `MinimapView.NORTH_INDICATOR_HALF_SIZE_PX`.
pub const NORTH_INDICATOR_HALF_SIZE_PX: f32 = 4.0;
/// Порт `MinimapView.NORTH_INDICATOR_ORBIT_RADIUS`.
pub const NORTH_INDICATOR_ORBIT_RADIUS: f32 =
    (DISC_RADIUS_PX - NORTH_INDICATOR_MARGIN_PX - NORTH_INDICATOR_HALF_SIZE_PX) / RASTER_SIZE as f32;
/// Порт `MinimapDisc.SEGMENTS`.
pub const DISC_SEGMENTS: usize = 32;

/// Порт `MapColourClass`: 16-битные классы, которые эмитит
/// `MapColourClassifier`.
pub mod colour_class {
    pub const NEUTRAL_OWNED_SENTINEL: u16 = 0x00;
    pub const UNEXPLORED_OR_IMPENETRABLE: u16 = 0x01;
    pub const CLAIMABLE_FLOOR: u16 = 0x02;
    pub const DIGGABLE_ROCK: u16 = 0x04;
    pub const GEMS: u16 = 0x05;
    pub const GOLD: u16 = 0x07;
    pub const WATER: u16 = 0x09;
    pub const LAVA: u16 = 0x0B;
    pub const HIGHLIGHT: u16 = 0x0D;
    pub const OWNED_SOLID_BASE: u16 = 0x11;
    pub const OWNED_FLOOR_BASE: u16 = 0x1A;
    pub const DUNGEON_HEART_BASE: u16 = 0x23;

    /// Порт `MapColourRasteriser.neutralRoomColourClass`: `None` — вне
    /// диапазона 1..=7 (аналог Java `-1`).
    pub fn neutral_room_colour_class(neutral_player_number: i16) -> Option<u16> {
        if (1..=7).contains(&neutral_player_number) {
            Some(OWNED_FLOOR_BASE + neutral_player_number as u16)
        } else {
            None
        }
    }
}

use colour_class as cc;

/// Цвет в формате 0xAARRGGBB, как Java `int[] argb`.
pub type Argb = u32;
/// Непрозрачный белый, которым заполняется палитра по умолчанию.
pub const OPAQUE_WHITE: Argb = 0xFFFF_FFFF;
pub const BLACK: Argb = 0xFF00_0000;
pub const WHITE: Argb = 0xFFFF_FFFF;
/// Порт `MinimapMarkerPainter.OWN_HEART_RING_COLOUR`.
pub const OWN_HEART_RING_COLOUR: Argb = 0xFFAD_D8E6;
/// Порт `MinimapMarkerPainter.HEART_LINE_COLOUR`.
pub const HEART_LINE_COLOUR: Argb = 0xFFFF_FFFF;
/// Порт `MinimapMarkerPainter.POSSESSION_PULSE_STEPS`.
pub const POSSESSION_PULSE_STEPS: i32 = 10;

/// Порт `MinimapMarkers.NEUTRAL_ROTATION_COLOURS`.
pub const NEUTRAL_ROTATION_COLOURS: [Argb; 6] = [
    0xFFFF_0000,
    0xFFFF_8000,
    0xFFFF_FF00,
    0xFF00_FF00,
    0xFF00_FFFF,
    0xFF00_00FF,
];

/// `argb` (A,R,G,B в старшем..младшем) -> байты RGBA.
#[inline]
pub fn argb_to_rgba(argb: Argb) -> [u8; 4] {
    [
        (argb >> 16) as u8,
        (argb >> 8) as u8,
        argb as u8,
        (argb >> 24) as u8,
    ]
}

/// `[r,g,b]` 0..=255 -> непрозрачный ARGB.
#[inline]
pub fn opaque_rgb(rgb: [u8; 3]) -> Argb {
    0xFF00_0000 | ((rgb[0] as Argb) << 16) | ((rgb[1] as Argb) << 8) | rgb[2] as Argb
}

/// Порт `MapColourGrid`: кэш классов тайлов, индекс `y * width + x`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ColourGrid {
    width: usize,
    height: usize,
    classes: Vec<u16>,
}

impl ColourGrid {
    /// Порт конструктора: изначально всё «неисследовано/непроходимо».
    pub fn new(width: usize, height: usize) -> Self {
        Self {
            width,
            height,
            classes: vec![cc::UNEXPLORED_OR_IMPENETRABLE; width * height],
        }
    }

    pub fn width(&self) -> usize {
        self.width
    }

    pub fn height(&self) -> usize {
        self.height
    }

    /// Порт `MapColourGrid.get`: за границами — `UNEXPLORED_OR_IMPENETRABLE`.
    pub fn get(&self, x: i32, y: i32) -> u16 {
        if x < 0 || y < 0 || x >= self.width as i32 || y >= self.height as i32 {
            return cc::UNEXPLORED_OR_IMPENETRABLE;
        }
        self.classes[y as usize * self.width + x as usize]
    }

    /// Порт `MapColourGrid` прямого доступа. За границами — no-op.
    pub fn set(&mut self, x: i32, y: i32, class: u16) {
        if x >= 0 && y >= 0 && x < self.width as i32 && y < self.height as i32 {
            self.classes[y as usize * self.width + x as usize] = class;
        }
    }

    pub fn classes(&self) -> &[u16] {
        &self.classes
    }

    /// Порт `MapColourGrid.recomputeRect`.
    pub fn recompute_rect<F>(&mut self, x: i32, y: i32, w: i32, h: i32, mut classify: F)
    where
        F: FnMut(usize, usize) -> u16,
    {
        let start_x = x.max(0);
        let start_y = y.max(0);
        let end_x = (x + w).min(self.width as i32);
        let end_y = (y + h).min(self.height as i32);
        for ty in start_y..end_y {
            for tx in start_x..end_x {
                self.classes[ty as usize * self.width + tx as usize] =
                    classify(tx as usize, ty as usize);
            }
        }
    }

    /// Порт `MapColourGrid.setHighlight`: включение ставит `HIGHLIGHT`
    /// только на подсвечиваемый тайл; выключение пересчитывает обычным
    /// правилом (здесь — снова помечает «неисследованным», так как
    /// `MapColourClassifier` в этом модуле не нужен).
    pub fn set_highlight(&mut self, x: i32, y: i32, on: bool, highlightable: bool) {
        if on {
            if highlightable {
                self.set(x, y, cc::HIGHLIGHT);
            }
        } else {
            self.set(x, y, cc::UNEXPLORED_OR_IMPENETRABLE);
        }
    }
}

/// Порт `MinimapPalette`. Таблица ARGB по индексу класса.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Palette {
    argb: [Argb; PALETTE_SIZE],
}

impl Default for Palette {
    fn default() -> Self {
        Self {
            argb: [OPAQUE_WHITE; PALETTE_SIZE],
        }
    }
}

impl Palette {
    pub fn new() -> Self {
        Self::default()
    }

    /// Порт `MinimapPalette.load` для уже декодированной строки 0
    /// `MapColours.png` (64 пикселя). Как и Java, индекс 1 остаётся белым:
    /// `pixels[i]` кладётся в `argb[i + 1]`.
    pub fn from_rgb_row(pixels: &[[u8; 3]]) -> Self {
        assert!(
            pixels.len() >= 37,
            "MapColours row must have at least 37 pixels, got {}",
            pixels.len()
        );
        let mut palette = Self::default();
        palette.argb[0] = opaque_rgb(pixels[0]);
        for i in 1..=15 {
            palette.argb[i + 1] = opaque_rgb(pixels[i]);
        }
        for n in 1..=7usize {
            palette.argb[cc::OWNED_SOLID_BASE as usize + n] = opaque_rgb(pixels[15 + n]);
            palette.argb[cc::OWNED_FLOOR_BASE as usize + n] = opaque_rgb(pixels[22 + n]);
            palette.argb[cc::DUNGEON_HEART_BASE as usize + n] = opaque_rgb(pixels[29 + n]);
        }
        palette
    }

    pub fn set_argb(&mut self, index: usize, argb: Argb) {
        if index < PALETTE_SIZE {
            self.argb[index] = argb;
        }
    }

    pub fn argb(&self, index: usize) -> Argb {
        self.argb.get(index).copied().unwrap_or(OPAQUE_WHITE)
    }

    /// Порт `MinimapPalette.applyNeutralGuard`: нейтральные слоты
    /// алиасятся на `n % 7` (баг-в-баг: для `n == 7` это слот 0).
    pub fn apply_neutral_guard(&mut self, neutral_player_number: i16) {
        if !(1..=7).contains(&neutral_player_number) {
            return;
        }
        let n = neutral_player_number as usize;
        let wrapped = n % 7;
        for base in [
            cc::DUNGEON_HEART_BASE as usize,
            cc::OWNED_SOLID_BASE as usize,
            cc::OWNED_FLOOR_BASE as usize,
        ] {
            self.argb[base + n] = self.argb[base + wrapped];
        }
    }

    /// Немутирующий эквивалент `applyNeutralGuard` + чтения `argb[class]`.
    pub fn colour_index_for_class(&self, class: u16, neutral_player_number: i16) -> Argb {
        if (1..=7).contains(&neutral_player_number) {
            let n = neutral_player_number as u16;
            let wrapped = (neutral_player_number % 7) as u16;
            for base in [
                cc::DUNGEON_HEART_BASE,
                cc::OWNED_SOLID_BASE,
                cc::OWNED_FLOOR_BASE,
            ] {
                if class == base + n {
                    return self.argb((base + wrapped) as usize);
                }
            }
        }
        self.argb(class as usize)
    }

    /// Порт `MinimapPalette.colourFor` (полноэкранная карта): класс 1
    /// читается белым, остальное — как `colour_index_for_class`.
    pub fn colour_for(&self, class: u16, neutral_player_number: i16) -> Argb {
        if class == cc::UNEXPLORED_OR_IMPENETRABLE {
            return OPAQUE_WHITE;
        }
        self.colour_index_for_class(class, neutral_player_number)
    }
}

/// Порт `MinimapRasteriser.FitGeometry`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FitGeometry {
    pub big: i32,
    pub origin_x: i32,
    pub end_x: i32,
    pub origin_y: i32,
    pub end_y: i32,
}

impl FitGeometry {
    pub fn new(width: i32, height: i32) -> Self {
        let big = width.max(height).max(1);
        let small = width.min(height).max(0);
        let off_small = FIT_AXIS_OFFSET + ((big - small) / 2) * FIT_AXIS_PIXELS / big;
        let small_span = small * FIT_AXIS_PIXELS / big;
        if width >= height {
            Self {
                big,
                origin_x: FIT_AXIS_OFFSET,
                end_x: FIT_AXIS_OFFSET + FIT_AXIS_PIXELS,
                origin_y: off_small,
                end_y: off_small + small_span,
            }
        } else {
            Self {
                big,
                origin_x: off_small,
                end_x: off_small + small_span,
                origin_y: FIT_AXIS_OFFSET,
                end_y: FIT_AXIS_OFFSET + FIT_AXIS_PIXELS,
            }
        }
    }

    /// Порт `pixelX`: тайловые координаты -> пиксели fit-режима.
    pub fn pixel_x(&self, tile_x: f32) -> f32 {
        self.origin_x as f32 + tile_x * FIT_AXIS_PIXELS as f32 / self.big as f32
    }

    pub fn pixel_y(&self, tile_y: f32) -> f32 {
        self.origin_y as f32 + tile_y * FIT_AXIS_PIXELS as f32 / self.big as f32
    }

    /// Порт `tileX` — обратное преобразование для клика.
    pub fn tile_x(&self, pixel_x: f32) -> f32 {
        (pixel_x - self.origin_x as f32) / self.pixels_per_tile_scale()
    }

    pub fn tile_y(&self, pixel_y: f32) -> f32 {
        (pixel_y - self.origin_y as f32) / self.pixels_per_tile_scale()
    }

    pub fn pixels_per_tile_scale(&self) -> f32 {
        FIT_AXIS_PIXELS as f32 / self.big as f32
    }
}

/// Порт `MinimapMarkers.neutralRotationColour`.
pub fn neutral_rotation_colour(rotation_phase: i32) -> Argb {
    NEUTRAL_ROTATION_COLOURS[rotation_phase.rem_euclid(NEUTRAL_ROTATION_COLOURS.len() as i32) as usize]
}

/// Записать `argb` в RGBA-буфер с клиппингом по краям растра.
#[inline]
fn set_pixel_argb(out: &mut [u8], x: i32, y: i32, argb: Argb) {
    if x < 0 || y < 0 || x >= RASTER_SIZE as i32 || y >= RASTER_SIZE as i32 {
        return;
    }
    let i = (y as usize * RASTER_SIZE + x as usize) * 4;
    out[i..i + 4].copy_from_slice(&argb_to_rgba(argb));
}

#[inline]
fn write_rgba(out: &mut [u8], px: i32, py: i32, rgba: [u8; 4]) {
    if px < 0 || py < 0 || px >= RASTER_SIZE as i32 || py >= RASTER_SIZE as i32 {
        return;
    }
    let i = (py as usize * RASTER_SIZE + px as usize) * 4;
    out[i..i + 4].copy_from_slice(&rgba);
}

/// Порт `MinimapRasteriser.rebuildFitMode`.
///
/// `rock_rgba` — 128×128 RGBA (Java: B,G,R). `out` — 128×128 RGBA.
pub fn rebuild_fit_mode(
    grid: &ColourGrid,
    palette: &Palette,
    rock_rgba: &[u8],
    neutral_player_number: i16,
    rotation_phase: i32,
    out: &mut [u8],
) {
    assert_eq!(rock_rgba.len(), RGBA_BYTES, "rock texture must be 128x128 RGBA");
    assert_eq!(out.len(), RGBA_BYTES, "minimap raster must be 128x128 RGBA");

    let width = grid.width() as i32;
    let height = grid.height() as i32;
    let neutral_room_class = cc::neutral_room_colour_class(neutral_player_number);
    let neutral_room_colour = neutral_rotation_colour(rotation_phase);

    // Весь растр стартует как камень. Класс 1 остаётся нетронутым, а
    // «за пределами прямоугольника карты» автоматически получает камень:
    // полосы fit-режима всегда сэмплируют texX=texY=0.
    out.copy_from_slice(rock_rgba);

    let fit = FitGeometry::new(width, height);
    let origin_x = fit.origin_x;
    let end_x = fit.end_x;
    let origin_y = fit.origin_y;
    let end_y = fit.end_y;

    for py in origin_y.max(0)..end_y.min(RASTER_SIZE as i32) {
        let ty = (py - origin_y) * fit.big / FIT_AXIS_PIXELS;
        if ty < 0 || ty >= height {
            continue;
        }
        for px in origin_x.max(0)..end_x.min(RASTER_SIZE as i32) {
            let tx = (px - origin_x) * fit.big / FIT_AXIS_PIXELS;
            if tx < 0 || tx >= width {
                continue;
            }
            let class = grid.get(tx, ty);
            if class == cc::UNEXPLORED_OR_IMPENETRABLE {
                continue; // уже камень
            }
            let colour = if Some(class) == neutral_room_class {
                neutral_room_colour
            } else {
                palette.colour_index_for_class(class, neutral_player_number)
            };
            write_rgba(out, px, py, argb_to_rgba(colour));
        }
    }
}

/// Порт `MinimapRasteriser.rebuildZoomedMode`.
pub fn rebuild_zoomed_mode(
    grid: &ColourGrid,
    palette: &Palette,
    rock_rgba: &[u8],
    neutral_player_number: i16,
    camera_tile_x: f32,
    camera_tile_y: f32,
    zoom: i32,
    rotation_phase: i32,
    out: &mut [u8],
) {
    assert_eq!(rock_rgba.len(), RGBA_BYTES, "rock texture must be 128x128 RGBA");
    assert_eq!(out.len(), RGBA_BYTES, "minimap raster must be 128x128 RGBA");
    assert!(zoom >= 0, "zoomed mode requires zoom >= 0");

    let width = grid.width() as i32;
    let height = grid.height() as i32;
    let neutral_room_class = cc::neutral_room_colour_class(neutral_player_number);
    let neutral_room_colour = neutral_rotation_colour(rotation_phase);

    let pixels_per_tile = 1i32 << zoom;
    let half_raster = RASTER_SIZE as f32 / 2.0;
    let origin_xf = half_raster - camera_tile_x * pixels_per_tile as f32;
    let origin_yf = half_raster - camera_tile_y * pixels_per_tile as f32;
    let origin_x = origin_xf.floor() as i32;
    let origin_y = origin_yf.floor() as i32;
    let end_x = (origin_xf + width as f32 * pixels_per_tile as f32).floor() as i32;
    let end_y = (origin_yf + height as f32 * pixels_per_tile as f32).floor() as i32;
    let map_pixel_height = end_y - origin_y;

    // Полосы камня вокруг карты; texX/texY = отрицательные origins,
    // поэтому текстура камня «скроллится» вместе с картой.
    fill_rock(out, rock_rgba, 0, 0, RASTER_SIZE as i32, origin_y, -origin_x, -origin_y);
    fill_rock(
        out,
        rock_rgba,
        0,
        origin_y,
        origin_x,
        map_pixel_height,
        -origin_x,
        -origin_y,
    );
    fill_rock(
        out,
        rock_rgba,
        end_x,
        origin_y,
        RASTER_SIZE as i32 - end_x,
        map_pixel_height,
        -origin_x,
        -origin_y,
    );
    fill_rock(
        out,
        rock_rgba,
        0,
        end_y,
        RASTER_SIZE as i32,
        RASTER_SIZE as i32 - end_y,
        -origin_x,
        -origin_y,
    );

    let tiles_per_pixel = 1.0 / pixels_per_tile as f32;
    for py in origin_y.max(0)..end_y.min(RASTER_SIZE as i32) {
        let ty = ((py - origin_y) as f32 * tiles_per_pixel).floor() as i32;
        if ty < 0 || ty >= height {
            continue;
        }
        for px in origin_x.max(0)..end_x.min(RASTER_SIZE as i32) {
            let tx = ((px - origin_x) as f32 * tiles_per_pixel).floor() as i32;
            if tx < 0 || tx >= width {
                continue;
            }
            let class = grid.get(tx, ty);
            if class == cc::UNEXPLORED_OR_IMPENETRABLE {
                // В отличие от fit-режима, полосы не покрывают внутренность
                // прямоугольника карты — копируем тайлящийся камень.
                let rock_index = ((py as usize & (RASTER_SIZE - 1)) * RASTER_SIZE
                    + (px as usize & (RASTER_SIZE - 1)))
                    * 4;
                let out_index = (py as usize * RASTER_SIZE + px as usize) * 4;
                out[out_index..out_index + 4]
                    .copy_from_slice(&rock_rgba[rock_index..rock_index + 4]);
                continue;
            }
            let colour = if Some(class) == neutral_room_class {
                neutral_room_colour
            } else {
                palette.colour_index_for_class(class, neutral_player_number)
            };
            write_rgba(out, px, py, argb_to_rgba(colour));
        }
    }
}

/// Порт `MinimapRasteriser.fillRock`: клип к растру, затем попиксельно
/// `rock[((y+texY) & 127)][((x+texX) & 127)]`.
fn fill_rock(
    out: &mut [u8],
    rock: &[u8],
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    tex_x: i32,
    tex_y: i32,
) {
    let start_x = x.max(0);
    let start_y = y.max(0);
    let end_x = (x + w).min(RASTER_SIZE as i32);
    let end_y = (y + h).min(RASTER_SIZE as i32);
    for py in start_y..end_y {
        let rock_y = (py + tex_y).rem_euclid(RASTER_SIZE as i32) as usize;
        for px in start_x..end_x {
            let rock_x = (px + tex_x).rem_euclid(RASTER_SIZE as i32) as usize;
            let out_index = (py as usize * RASTER_SIZE + px as usize) * 4;
            let rock_index = (rock_y * RASTER_SIZE + rock_x) * 4;
            out[out_index..out_index + 4].copy_from_slice(&rock[rock_index..rock_index + 4]);
        }
    }
}

/// Порт `MinimapMarkers.zoomedPixelX` (камера всегда в центре растра).
pub fn zoomed_pixel_x(tile_x: f32, camera_tile_x: f32, pixels_per_tile: i32) -> f32 {
    RASTER_SIZE as f32 / 2.0 + (tile_x - camera_tile_x) * pixels_per_tile as f32
}

pub fn zoomed_pixel_y(tile_y: f32, camera_tile_y: f32, pixels_per_tile: i32) -> f32 {
    RASTER_SIZE as f32 / 2.0 + (tile_y - camera_tile_y) * pixels_per_tile as f32
}

/// Порт `MinimapMarkers.zoomedTileX` — обратное преобразование.
pub fn zoomed_tile_x(pixel_x: f32, camera_tile_x: f32, pixels_per_tile: i32) -> f32 {
    (pixel_x - RASTER_SIZE as f32 / 2.0) / pixels_per_tile as f32 + camera_tile_x
}

pub fn zoomed_tile_y(pixel_y: f32, camera_tile_y: f32, pixels_per_tile: i32) -> f32 {
    (pixel_y - RASTER_SIZE as f32 / 2.0) / pixels_per_tile as f32 + camera_tile_y
}

/// Порт `MinimapMarkers.blink`: `a` на «нечётной» половине цикла, `b` — на чётной.
pub fn blink(colour_a: Argb, colour_b: Argb, odd_parity: bool) -> Argb {
    if odd_parity {
        colour_a
    } else {
        colour_b
    }
}

/// Порт `MinimapMarkers.dot`.
pub fn dot(out: &mut [u8], cx: i32, cy: i32, argb: Argb) {
    disc(out, cx, cy, 1, argb);
}

/// Порт `MinimapMarkers.disc`.
pub fn disc(out: &mut [u8], cx: i32, cy: i32, radius: i32, argb: Argb) {
    let r2 = radius * radius;
    for dy in -radius..=radius {
        for dx in -radius..=radius {
            if dx * dx + dy * dy <= r2 {
                set_pixel_argb(out, cx + dx, cy + dy, argb);
            }
        }
    }
}

/// Порт `MinimapMarkers.circleOutline` — только граница круга.
pub fn circle_outline(out: &mut [u8], cx: i32, cy: i32, radius: i32, argb: Argb) {
    let outer2 = radius * radius;
    let inner2 = (radius - 1) * (radius - 1);
    for dy in -radius..=radius {
        for dx in -radius..=radius {
            let d2 = dx * dx + dy * dy;
            if d2 <= outer2 && d2 > inner2 {
                set_pixel_argb(out, cx + dx, cy + dy, argb);
            }
        }
    }
}

/// Порт `MinimapMarkers.line` (алгоритм Брезенхема).
pub fn line(out: &mut [u8], x0: i32, y0: i32, x1: i32, y1: i32, argb: Argb) {
    let dx = (x1 - x0).abs();
    let dy = -(y1 - y0).abs();
    let sx = if x0 < x1 { 1 } else { -1 };
    let sy = if y0 < y1 { 1 } else { -1 };
    let mut err = dx + dy;
    let mut x = x0;
    let mut y = y0;
    loop {
        set_pixel_argb(out, x, y, argb);
        if x == x1 && y == y1 {
            break;
        }
        let e2 = 2 * err;
        if e2 >= dy {
            err += dy;
            x += sx;
        }
        if e2 <= dx {
            err += dx;
            y += sy;
        }
    }
}

/// Порт `MinimapMarkers.dottedLine` — пунктир с «марширующей» фазой.
pub fn dotted_line(
    out: &mut [u8],
    x0: i32,
    y0: i32,
    x1: i32,
    y1: i32,
    argb: Argb,
    dash_length: i32,
    phase_offset: i32,
) {
    let dash_length = dash_length.max(1);
    let dx = (x1 - x0).abs();
    let dy = -(y1 - y0).abs();
    let sx = if x0 < x1 { 1 } else { -1 };
    let sy = if y0 < y1 { 1 } else { -1 };
    let mut err = dx + dy;
    let mut x = x0;
    let mut y = y0;
    let mut step = 0;
    loop {
        if ((step + phase_offset).div_euclid(dash_length)).rem_euclid(2) == 0 {
            set_pixel_argb(out, x, y, argb);
        }
        if x == x1 && y == y1 {
            break;
        }
        let e2 = 2 * err;
        if e2 >= dy {
            err += dy;
            x += sx;
        }
        if e2 <= dx {
            err += dx;
            y += sy;
        }
        step += 1;
    }
}

/// Порт `MinimapMarkers.rectOutline`.
pub fn rect_outline(out: &mut [u8], x0: i32, y0: i32, x1: i32, y1: i32, argb: Argb) {
    line(out, x0, y0, x1, y0, argb);
    line(out, x1, y0, x1, y1, argb);
    line(out, x1, y1, x0, y1, argb);
    line(out, x0, y1, x0, y0, argb);
}

/// Порт `MinimapMarkers.doorGlyphH` — горизонтальный штрих.
pub fn door_glyph_h(out: &mut [u8], cx: i32, cy: i32, argb: Argb) {
    line(out, cx - 2, cy, cx + 2, cy, argb);
}

/// Порт `MinimapMarkers.doorGlyphV` — вертикальный штрих.
pub fn door_glyph_v(out: &mut [u8], cx: i32, cy: i32, argb: Argb) {
    line(out, cx, cy - 2, cx, cy + 2, argb);
}

/// Порт `MinimapMarkers.clipToEdge`: точка выхода луча из квадрата
/// `[0,size]`.
pub fn clip_to_edge(cx: f32, cy: f32, dx: f32, dy: f32, size: i32) -> (f32, f32) {
    let mut t = f32::MAX;
    let size = size as f32;
    if dx > 0.0 {
        t = t.min((size - cx) / dx);
    } else if dx < 0.0 {
        t = t.min(-cx / dx);
    }
    if dy > 0.0 {
        t = t.min((size - cy) / dy);
    } else if dy < 0.0 {
        t = t.min(-cy / dy);
    }
    (cx + t * dx, cy + t * dy)
}

/// Проекция тайловых координат в пиксели растра: fit либо zoomed.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum MarkerProjection {
    Fit(FitGeometry),
    Zoomed {
        camera_tile_x: f32,
        camera_tile_y: f32,
        pixels_per_tile: i32,
    },
}

impl MarkerProjection {
    pub fn fit(width: i32, height: i32) -> Self {
        Self::Fit(FitGeometry::new(width, height))
    }

    pub fn zoomed(camera_tile_x: f32, camera_tile_y: f32, zoom: i32) -> Self {
        Self::Zoomed {
            camera_tile_x,
            camera_tile_y,
            pixels_per_tile: 1i32 << zoom,
        }
    }

    pub fn pixel_x(&self, tile_x: f32) -> f32 {
        match *self {
            Self::Fit(fit) => fit.pixel_x(tile_x),
            Self::Zoomed {
                camera_tile_x,
                pixels_per_tile,
                ..
            } => zoomed_pixel_x(tile_x, camera_tile_x, pixels_per_tile),
        }
    }

    pub fn pixel_y(&self, tile_y: f32) -> f32 {
        match *self {
            Self::Fit(fit) => fit.pixel_y(tile_y),
            Self::Zoomed {
                camera_tile_y,
                pixels_per_tile,
                ..
            } => zoomed_pixel_y(tile_y, camera_tile_y, pixels_per_tile),
        }
    }

    pub fn pixels_per_tile(&self) -> f32 {
        match *self {
            Self::Fit(fit) => fit.pixels_per_tile_scale(),
            Self::Zoomed {
                pixels_per_tile, ..
            } => pixels_per_tile as f32,
        }
    }

    pub fn tile_x(&self, pixel_x: f32) -> f32 {
        match *self {
            Self::Fit(fit) => fit.tile_x(pixel_x),
            Self::Zoomed {
                camera_tile_x,
                pixels_per_tile,
                ..
            } => zoomed_tile_x(pixel_x, camera_tile_x, pixels_per_tile),
        }
    }

    pub fn tile_y(&self, pixel_y: f32) -> f32 {
        match *self {
            Self::Fit(fit) => fit.tile_y(pixel_y),
            Self::Zoomed {
                camera_tile_y,
                pixels_per_tile,
                ..
            } => zoomed_tile_y(pixel_y, camera_tile_y, pixels_per_tile),
        }
    }
}

/// Цвет стены/юнита владельца: `OWNED_SOLID_BASE + playerNumber`.
pub fn owner_wall_colour(
    palette: &Palette,
    owner_id: i16,
    neutral_player_number: i16,
) -> Argb {
    if !(1..=7).contains(&owner_id) {
        return WHITE;
    }
    palette.colour_index_for_class(
        cc::OWNED_SOLID_BASE + owner_id as u16,
        neutral_player_number,
    )
}

/// Маркер, который рисуется поверх тайлов.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum MarkerKind {
    /// Собственное сердце: кольцо радиуса `radius_tiles`.
    HeartRing { radius_tiles: f32 },
    /// Существо/юнит. `possessed` мерцает белым и получает пульс.
    Creature {
        possessed: bool,
        pulse_max_radius_tiles: f32,
    },
    /// Ловушка; у своей guard post дополнительно кольцо радиуса.
    Trap {
        guard_post: bool,
        guard_post_radius_tiles: f32,
    },
    /// Дверь; `rotation` — jME-поворот (радианы).
    Door { rotation: f32 },
}

/// Маркер с координатами в дробных тайлах (как `position.x/z` в Java).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Marker {
    pub kind: MarkerKind,
    pub tile_x: f32,
    pub tile_y: f32,
    pub owner_id: i16,
    /// Видимость решает вызывающий (туман войны / `TrapViewState.isShownTo`).
    pub visible: bool,
}

impl Marker {
    pub fn new(kind: MarkerKind, tile_x: f32, tile_y: f32, owner_id: i16) -> Self {
        Self {
            kind,
            tile_x,
            tile_y,
            owner_id,
            visible: true,
        }
    }
}

/// Порт `MinimapMarkerPainter.paint`: сердце, существа, ловушки и двери.
pub fn paint_markers(
    out: &mut [u8],
    palette: &Palette,
    projection: MarkerProjection,
    markers: &[Marker],
    neutral_player_number: i16,
    rotation_phase: i32,
    blink_parity: bool,
) {
    let scale = projection.pixels_per_tile();
    for marker in markers.iter().filter(|m| m.visible) {
        let px = projection.pixel_x(marker.tile_x);
        let py = projection.pixel_y(marker.tile_y);
        let rx = px.round() as i32;
        let ry = py.round() as i32;
        let wall = owner_wall_colour(palette, marker.owner_id, neutral_player_number);
        match marker.kind {
            MarkerKind::HeartRing { radius_tiles } => {
                let radius = (radius_tiles * scale).round() as i32;
                circle_outline(out, rx, ry, radius, OWN_HEART_RING_COLOUR);
            }
            MarkerKind::Creature {
                possessed,
                pulse_max_radius_tiles,
            } => {
                let base = if marker.owner_id == NEUTRAL_PLAYER_ID {
                    neutral_rotation_colour(rotation_phase)
                } else {
                    wall
                };
                let blink_colour = if possessed { WHITE } else { BLACK };
                let colour = blink(base, blink_colour, blink_parity);
                dot(out, rx, ry, colour);
                if possessed {
                    let step = rotation_phase.rem_euclid(POSSESSION_PULSE_STEPS) + 1;
                    let radius =
                        (pulse_max_radius_tiles * scale * step as f32 / POSSESSION_PULSE_STEPS as f32)
                            .round() as i32;
                    circle_outline(out, rx, ry, radius, WHITE);
                }
            }
            MarkerKind::Trap {
                guard_post,
                guard_post_radius_tiles,
            } => {
                if guard_post {
                    let radius = (guard_post_radius_tiles * scale).round() as i32;
                    circle_outline(out, rx, ry, radius, OWN_HEART_RING_COLOUR);
                }
                let colour = blink(wall, BLACK, blink_parity);
                dot(out, rx, ry, colour);
            }
            MarkerKind::Door { rotation } => {
                let colour = blink(BLACK, wall, blink_parity);
                // DoorsController поворачивает дверь на -HALF_PI, когда
                // север и юг — стены; тогда глиф вертикальный.
                let walls_north_south = (rotation - (-FRAC_PI_2)).abs() < 0.01;
                if walls_north_south {
                    door_glyph_v(out, rx, ry, colour);
                } else {
                    door_glyph_h(out, rx, ry, colour);
                }
            }
        }
    }
}

/// Порт `MinimapMarkerPainter.paintHeartDirectionLine`: только zoomed,
/// только если сердце за пределами растра. Линия идёт из центра к краю.
pub fn paint_heart_direction_line(
    out: &mut [u8],
    projection: MarkerProjection,
    heart_tile: Option<(f32, f32)>,
    dash_phase: i32,
) {
    let MarkerProjection::Zoomed { .. } = projection else {
        return;
    };
    let Some((tile_x, tile_y)) = heart_tile else {
        return;
    };
    let px = projection.pixel_x(tile_x);
    let py = projection.pixel_y(tile_y);
    let size = RASTER_SIZE as i32;
    if px >= 0.0 && py >= 0.0 && px < size as f32 && py < size as f32 {
        return;
    }
    let centre = size as f32 / 2.0;
    let dx = px - centre;
    let dy = py - centre;
    let length = (dx * dx + dy * dy).sqrt();
    if length <= 0.0001 {
        return;
    }
    let (ex, ey) = clip_to_edge(centre, centre, dx / length, dy / length, size);
    dotted_line(
        out,
        centre.round() as i32,
        centre.round() as i32,
        ex.round() as i32,
        ey.round() as i32,
        HEART_LINE_COLOUR,
        3,
        dash_phase,
    );
}

/// Порт `MinimapCoordinates.worldToTile` (Y мира игнорируется).
pub fn world_to_tile(world_x: f32, world_z: f32) -> (f32, f32) {
    (world_x / TILE_WIDTH, world_z / TILE_WIDTH)
}

/// Порт `MinimapCoordinates.cameraYawRadians`: непрерывный yaw из XZ
/// направления камеры, с `+PI` (проверено в Java против игры).
pub fn camera_yaw_radians(direction_x: f32, direction_z: f32) -> f32 {
    direction_x.atan2(direction_z) + PI
}

/// Порт `MinimapDisc.updateUv`: UV центра (0.5, 0.5) и SEGMENTS точек
/// периметра; V инвертирован относительно `perimeterAngle`'s sin.
pub fn disc_uv(yaw_radians: f32) -> Vec<(f32, f32)> {
    let mut uv = Vec::with_capacity(DISC_SEGMENTS + 1);
    uv.push((0.5, 0.5));
    for k in 0..DISC_SEGMENTS {
        let base = k as f32 * TAU / DISC_SEGMENTS as f32;
        let phi = base + yaw_radians;
        uv.push((0.5 + 0.5 * phi.cos(), 0.5 - 0.5 * phi.sin()));
    }
    uv
}

/// Порт `MinimapView.updateNorthIndicator`: позиция квада на ободе
/// (0..1 локальное пространство). Сам квад не вращается.
pub fn north_indicator_position(yaw_radians: f32) -> (f32, f32) {
    (
        0.5 + NORTH_INDICATOR_ORBIT_RADIUS * yaw_radians.sin(),
        0.5 + NORTH_INDICATOR_ORBIT_RADIUS * yaw_radians.cos(),
    )
}

/// Порт `MinimapClickResolver.panelLocalToRasterPixel`: снимает поворот
/// диска (`+yaw`) и переводит локальные 0..1 в пиксели растра.
pub fn panel_local_to_raster_pixel(local_x: f32, local_y: f32, yaw_radians: f32) -> (f32, f32) {
    let displayed_dx = local_x - 0.5;
    let displayed_dy = local_y - 0.5;
    let (sin, cos) = yaw_radians.sin_cos();
    let raw_dx = displayed_dx * cos - displayed_dy * sin;
    let raw_dy = displayed_dx * sin + displayed_dy * cos;
    let raw_local_x = 0.5 + raw_dx;
    let raw_local_y = 0.5 + raw_dy;
    let size = RASTER_SIZE as f32;
    (raw_local_x * size, (1.0 - raw_local_y) * size)
}

/// Обратное к `panel_local_to_raster_pixel`: пиксель растра -> локальные
/// 0..1 координаты панели с учётом yaw.
pub fn raster_pixel_to_panel_local(pixel_x: f32, pixel_y: f32, yaw_radians: f32) -> (f32, f32) {
    let size = RASTER_SIZE as f32;
    let raw_local_x = pixel_x / size;
    let raw_local_y = 1.0 - pixel_y / size;
    let displayed_dx = raw_local_x - 0.5;
    let displayed_dy = raw_local_y - 0.5;
    let (sin, cos) = yaw_radians.sin_cos();
    // Обратный поворот на -yaw.
    (
        0.5 + displayed_dx * cos + displayed_dy * sin,
        0.5 - displayed_dx * sin + displayed_dy * cos,
    )
}

/// Порт `MinimapClickResolver.resolveTile`.
pub fn resolve_tile(
    projection: MarkerProjection,
    pixel_x: f32,
    pixel_y: f32,
    map_width: i32,
    map_height: i32,
) -> Option<(i32, i32)> {
    let tile_x = projection.tile_x(pixel_x).floor() as i32;
    let tile_y = projection.tile_y(pixel_y).floor() as i32;
    if tile_x < 0 || tile_y < 0 || tile_x >= map_width || tile_y >= map_height {
        return None;
    }
    Some((tile_x, tile_y))
}

/// Порт `MinimapFrustum.clipToCircle`: режет контур многоугольника по
/// окружности. Возвращает quadruplets `x1,y1,x2,y2`.
pub fn clip_to_circle(xy: &[f32], cx: f32, cy: f32, radius: f32) -> Vec<f32> {
    let n = xy.len() / 2;
    let mut out = Vec::new();
    if n == 0 {
        return out;
    }
    for i in 0..n {
        let j = (i + 1) % n;
        let ax = xy[i * 2];
        let ay = xy[i * 2 + 1];
        let dx = xy[j * 2] - ax;
        let dy = xy[j * 2 + 1] - ay;

        let fx = ax - cx;
        let fy = ay - cy;
        let qa = dx * dx + dy * dy;
        if qa == 0.0 {
            continue;
        }
        let qb = 2.0 * (fx * dx + fy * dy);
        let qc = fx * fx + fy * fy - radius * radius;
        let disc = qb * qb - 4.0 * qa * qc;
        if disc <= 0.0 {
            continue;
        }
        let root = disc.sqrt();
        let t0 = 0.0f32.max((-qb - root) / (2.0 * qa));
        let t1 = 1.0f32.min((-qb + root) / (2.0 * qa));
        if t0 >= t1 {
            continue;
        }
        out.push(ax + t0 * dx);
        out.push(ay + t0 * dy);
        out.push(ax + t1 * dx);
        out.push(ay + t1 * dy);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const ROCK: [u8; 4] = [10, 20, 30, 255];

    fn rock_buffer() -> Vec<u8> {
        let mut rock = vec![0u8; RGBA_BYTES];
        for px in rock.chunks_exact_mut(4) {
            px.copy_from_slice(&ROCK);
        }
        rock
    }

    fn palette_with_class_colours() -> Palette {
        let mut palette = Palette::default();
        for class in 0..=0x2Au16 {
            // R = класс, G = 2*класс, B = 3*класс, A = 255.
            let argb = 0xFF00_0000
                | ((class as u32 & 0xFF) << 16)
                | ((class as u32 * 2 & 0xFF) << 8)
                | (class as u32 * 3 & 0xFF);
            palette.set_argb(class as usize, argb);
        }
        palette
    }

    fn pixel(out: &[u8], x: usize, y: usize) -> [u8; 4] {
        let i = (y * RASTER_SIZE + x) * 4;
        [out[i], out[i + 1], out[i + 2], out[i + 3]]
    }

    #[test]
    fn fit_geometry_matches_java_horizontal_and_vertical() {
        let h = FitGeometry::new(128, 64);
        assert_eq!((h.big, h.origin_x, h.end_x), (128, 20, 110));
        // offSmall = 20 + ((128-64)/2)*90/128 = 42; span = 64*90/128 = 45
        assert_eq!((h.origin_y, h.end_y), (42, 87));

        let v = FitGeometry::new(64, 128);
        assert_eq!((v.big, v.origin_y, v.end_y), (128, 20, 110));
        assert_eq!((v.origin_x, v.end_x), (42, 87));
    }

    #[test]
    fn fit_raster_starts_as_rock_and_paints_classes() {
        let mut grid = ColourGrid::new(2, 2);
        grid.set(0, 0, cc::CLAIMABLE_FLOOR);
        grid.set(1, 0, cc::OWNED_SOLID_BASE + 1);
        let palette = palette_with_class_colours();
        let rock = rock_buffer();
        let mut out = vec![0u8; RGBA_BYTES];

        rebuild_fit_mode(&grid, &palette, &rock, NEUTRAL_PLAYER_ID, 0, &mut out);

        let fit = FitGeometry::new(2, 2);
        let x0 = fit.origin_x as usize;
        let y0 = fit.origin_y as usize;
        // (0,0) -> класс 2.
        assert_eq!(pixel(&out, x0, y0), argb_to_rgba(palette.argb(2)));
        // (1,0) -> класс 0x12.
        assert_eq!(pixel(&out, x0 + 45, y0), argb_to_rgba(palette.argb(0x12)));
        // Вне прямоугольника — камень.
        assert_eq!(pixel(&out, 0, 0), ROCK);
        assert_eq!(pixel(&out, x0, 127), ROCK);
    }

    #[test]
    fn zoomed_raster_centres_camera_and_scales_tiles() {
        let mut grid = ColourGrid::new(4, 4);
        for y in 0..4 {
            for x in 0..4 {
                grid.set(x, y, cc::CLAIMABLE_FLOOR);
            }
        }
        let palette = palette_with_class_colours();
        let rock = rock_buffer();
        let mut out = vec![0u8; RGBA_BYTES];

        rebuild_zoomed_mode(&grid, &palette, &rock, NEUTRAL_PLAYER_ID, 1.5, 1.5, 2, 0, &mut out);

        let red = argb_to_rgba(palette.argb(cc::CLAIMABLE_FLOOR as usize));
        // Камера в центре: пиксель (64,64) попадает в тайл (1,1).
        assert_eq!(pixel(&out, 64, 64), red);
        assert_eq!(pixel(&out, 63, 63), red);
        // За пределами 4×4 тайлов (16 px при zoom=2) — камень.
        assert_eq!(pixel(&out, 0, 0), ROCK);
        assert_eq!(pixel(&out, 127, 127), ROCK);
    }

    #[test]
    fn zoomed_inside_unexplored_tiles_use_tiled_rock() {
        // Растр 1×1, тайл неисследован — внутри прямоугольника должен быть
        // тайлящийся камень, а не нулевой кадр текстуры.
        let grid = ColourGrid::new(1, 1);
        let palette = palette_with_class_colours();
        let mut rock = vec![0u8; RGBA_BYTES];
        for y in 0..RASTER_SIZE {
            for x in 0..RASTER_SIZE {
                let i = (y * RASTER_SIZE + x) * 4;
                rock[i..i + 4].copy_from_slice(&[
                    x as u8,
                    y as u8,
                    0x40,
                    255,
                ]);
            }
        }
        let mut out = vec![0u8; RGBA_BYTES];
        // Камера в центре единственного тайла, zoom 0: origin=63.5 -> 63,
        // end=64.5 -> 64; внутри цикла ровно пиксель (63,63).
        rebuild_zoomed_mode(&grid, &palette, &rock, NEUTRAL_PLAYER_ID, 0.5, 0.5, 0, 0, &mut out);
        assert_eq!(pixel(&out, 63, 63), [63, 63, 0x40, 255]);
    }

    #[test]
    fn neutral_guard_aliases_seven_to_slot_zero_like_java() {
        let mut palette = Palette::default();
        palette.set_argb(cc::OWNED_SOLID_BASE as usize, 0xFF11_1111);
        palette.set_argb(cc::OWNED_SOLID_BASE as usize + 1, 0xFF22_2222);
        palette.set_argb(cc::OWNED_SOLID_BASE as usize + 7, 0xFF77_7777);

        // Баг-в-баг: 7 % 7 == 0, поэтому слот 7 получает цвет слота 0.
        palette.apply_neutral_guard(7);
        assert_eq!(
            palette.argb(cc::OWNED_SOLID_BASE as usize + 7),
            0xFF11_1111
        );
        assert_eq!(
            palette.colour_index_for_class(cc::OWNED_SOLID_BASE + 7, 7),
            0xFF11_1111
        );
        // Для n = 1 алиас совпадает с самим слотом.
        assert_eq!(
            palette.colour_index_for_class(cc::OWNED_SOLID_BASE + 1, 1),
            0xFF22_2222
        );
    }

    #[test]
    fn neutral_room_colour_rotates() {
        assert_eq!(neutral_rotation_colour(0), NEUTRAL_ROTATION_COLOURS[0]);
        assert_eq!(neutral_rotation_colour(6), NEUTRAL_ROTATION_COLOURS[0]);
        assert_eq!(neutral_rotation_colour(-1), NEUTRAL_ROTATION_COLOURS[5]);
    }

    #[test]
    fn drawing_primitives_clip_to_raster() {
        let mut out = vec![0u8; RGBA_BYTES];
        dot(&mut out, -5, -5, WHITE);
        line(&mut out, -10, -10, 200, 200, WHITE);
        circle_outline(&mut out, 64, 64, 10, WHITE);
        rect_outline(&mut out, 2, 2, 6, 6, WHITE);
        // Никаких паник; линия прошла через центр.
        assert_eq!(pixel(&out, 10, 10), argb_to_rgba(WHITE));
        assert_eq!(pixel(&out, 64, 54), argb_to_rgba(WHITE));
    }

    #[test]
    fn markers_paint_owner_colours_and_blink() {
        let palette = palette_with_class_colours();
        let mut out = vec![0u8; RGBA_BYTES];
        let projection = MarkerProjection::fit(2, 2);
        let owner_wall = palette.argb((cc::OWNED_SOLID_BASE + 3) as usize);

        // Нечётная фаза: обычное существо рисуется wall-цветом.
        paint_markers(
            &mut out,
            &palette,
            projection,
            &[Marker::new(MarkerKind::Creature { possessed: false, pulse_max_radius_tiles: 0.0 }, 0.0, 0.0, 3)],
            NEUTRAL_PLAYER_ID,
            0,
            true,
        );
        let fit = FitGeometry::new(2, 2);
        assert_eq!(
            pixel(&out, fit.origin_x as usize, fit.origin_y as usize),
            argb_to_rgba(owner_wall)
        );

        // Чётная фаза: possessed мерцает белым.
        let mut out = vec![0u8; RGBA_BYTES];
        paint_markers(
            &mut out,
            &palette,
            projection,
            &[Marker::new(MarkerKind::Creature { possessed: true, pulse_max_radius_tiles: 1.0 }, 0.0, 0.0, 3)],
            NEUTRAL_PLAYER_ID,
            0,
            false,
        );
        assert_eq!(
            pixel(&out, fit.origin_x as usize, fit.origin_y as usize),
            argb_to_rgba(WHITE)
        );
        // Пульс: шаг 1 -> радиус round(45/10) = 5 px.
        let pulse_pixel_x = fit.origin_x + 5;
        let pulse_pixel_y = fit.origin_y;
        assert_ne!(
            pixel(&out, pulse_pixel_x as usize, pulse_pixel_y as usize),
            [0, 0, 0, 0]
        );
    }

    #[test]
    fn door_glyph_orientation_follows_rotation() {
        let palette = palette_with_class_colours();
        let projection = MarkerProjection::fit(2, 2);
        let fit = FitGeometry::new(2, 2);
        let cx = fit.origin_x;
        let cy = fit.origin_y;

        let mut out = vec![0u8; RGBA_BYTES];
        paint_markers(
            &mut out,
            &palette,
            projection,
            &[Marker::new(MarkerKind::Door { rotation: -FRAC_PI_2 }, 0.0, 0.0, 1)],
            NEUTRAL_PLAYER_ID,
            0,
            true,
        );
        assert_ne!(pixel(&out, cx as usize, (cy + 2) as usize), [0, 0, 0, 0]);
        assert_eq!(pixel(&out, (cx + 2) as usize, cy as usize), [0, 0, 0, 0]);

        let mut out = vec![0u8; RASTER_SIZE * RASTER_SIZE * 4];
        paint_markers(
            &mut out,
            &palette,
            projection,
            &[Marker::new(MarkerKind::Door { rotation: 0.0 }, 0.0, 0.0, 1)],
            NEUTRAL_PLAYER_ID,
            0,
            true,
        );
        assert_ne!(pixel(&out, (cx + 2) as usize, cy as usize), [0, 0, 0, 0]);
        assert_eq!(pixel(&out, cx as usize, (cy + 2) as usize), [0, 0, 0, 0]);
    }

    #[test]
    fn heart_direction_line_only_when_heart_offscreen() {
        let projection = MarkerProjection::zoomed(50.0, 50.0, 0);
        let mut out = vec![0u8; RGBA_BYTES];
        paint_heart_direction_line(&mut out, projection, Some((50.0, 50.0)), 0);
        // Сердце в центре — линия не нужна.
        assert_eq!(pixel(&out, 64, 64), [0, 0, 0, 0]);

        paint_heart_direction_line(&mut out, projection, Some((150.0, 50.0)), 0);
        assert_eq!(pixel(&out, 64, 64), argb_to_rgba(HEART_LINE_COLOUR));
    }

    #[test]
    fn yaw_uv_matches_disc_formula() {
        let uv = disc_uv(0.0);
        assert_eq!(uv.len(), DISC_SEGMENTS + 1);
        assert_eq!(uv[0], (0.5, 0.5));
        // k=0: phi=0 -> (1.0, 0.5).
        assert!((uv[1].0 - 1.0).abs() < 1e-6);
        assert!((uv[1].1 - 0.5).abs() < 1e-6);
        // k=8: phi=PI/2 -> (0.5, 0.0) — V инвертирован.
        assert!((uv[9].0 - 0.5).abs() < 1e-6);
        assert!(uv[9].1.abs() < 1e-6);
    }

    #[test]
    fn panel_click_roundtrip_and_centre() {
        let yaw = 0.73f32;
        assert_eq!(panel_local_to_raster_pixel(0.5, 0.5, yaw), (64.0, 64.0));
        let (px, py) = panel_local_to_raster_pixel(0.25, 0.8, yaw);
        let (lx, ly) = raster_pixel_to_panel_local(px, py, yaw);
        assert!((lx - 0.25).abs() < 1e-5);
        assert!((ly - 0.8).abs() < 1e-5);
    }

    #[test]
    fn north_indicator_orbit_matches_constants() {
        let (x, y) = north_indicator_position(0.0);
        assert!((x - 0.5).abs() < 1e-6);
        assert!((y - (0.5 + NORTH_INDICATOR_ORBIT_RADIUS)).abs() < 1e-6);
        // 55/128 из Java.
        assert!((NORTH_INDICATOR_ORBIT_RADIUS - 55.0 / 128.0).abs() < 1e-6);
    }

    #[test]
    fn resolve_tile_uses_projection_inverse() {
        let fit = MarkerProjection::fit(2, 2);
        let geom = FitGeometry::new(2, 2);
        assert_eq!(
            resolve_tile(fit, geom.origin_x as f32 + 1.0, geom.origin_y as f32 + 1.0, 2, 2),
            Some((0, 0))
        );
        assert_eq!(
            resolve_tile(fit, geom.origin_x as f32 + 46.0, geom.origin_y as f32 + 1.0, 2, 2),
            Some((1, 0))
        );
        assert_eq!(resolve_tile(fit, 0.0, 0.0, 2, 2), None);
    }

    #[test]
    fn clip_to_circle_returns_inside_segments() {
        // Квадрат, стороны которого лежат внутри окружности r=10,
        // а углы — снаружи: каждая сторона пересекает окружность.
        let square = [-8.0, -8.0, 8.0, -8.0, 8.0, 8.0, -8.0, 8.0];
        let clipped = clip_to_circle(&square, 0.0, 0.0, 10.0);
        assert!(!clipped.is_empty());
        for pair in clipped.chunks_exact(2) {
            let dx = pair[0];
            let dy = pair[1];
            assert!((dx * dx + dy * dy - 100.0).abs() < 1e-3);
        }
        // Полностью снаружи — пусто.
        let far = [0.0, 0.0, 1.0, 0.0, 1.0, 1.0];
        assert!(clip_to_circle(&far, 64.0, 64.0, 10.0).is_empty());
    }

    #[test]
    fn zoomed_pixel_and_tile_are_inverse() {
        let px = zoomed_pixel_x(12.25, 10.0, 8);
        let tx = zoomed_tile_x(px, 10.0, 8);
        assert!((tx - 12.25).abs() < 1e-5);
        let py = zoomed_pixel_y(7.5, 10.0, 8);
        let ty = zoomed_tile_y(py, 10.0, 8);
        assert!((ty - 7.5).abs() < 1e-5);
    }
}



