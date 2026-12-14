//! Порт `MapLayout` и состояния полноэкранной карты
//! (`view/minimap/FullscreenMapState.java`): экранные прямоугольники,
//! перевод координат тайл <-> экран и открытие/закрытие карты по клавише.
//!
//! Оригинал: Copyright (C) 2014-2026 OpenKeeper, GPL-3.0-or-later.

/// Прямоугольник экрана (`MapLayout.Rect`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MapRect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl MapRect {
    pub const fn new(x: f32, y: f32, w: f32, h: f32) -> Self {
        Self { x, y, w, h }
    }

    pub fn contains(&self, x: f32, y: f32) -> bool {
        x >= self.x && y >= self.y && x <= self.x + self.w && y <= self.y + self.h
    }
}

/// Раскладка полноэкранной карты по опорному окну 640x480
/// (`MapLayout`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MapLayout {
    screen_width: i32,
    screen_height: i32,
    scale_x: f32,
    scale_y: f32,
    pub backdrop: MapRect,
    pub map: MapRect,
    pub preview: MapRect,
    pub legend: MapRect,
}

const REFERENCE_WIDTH: f32 = 640.0;
const REFERENCE_HEIGHT: f32 = 480.0;
/// `MinimapRasteriser.RASTER_SIZE`.
const RASTER_SIZE: f32 = 128.0;

impl MapLayout {
    pub fn new(screen_width: i32, screen_height: i32) -> Self {
        let scale_x = screen_width as f32 / REFERENCE_WIDTH;
        let scale_y = screen_height as f32 / REFERENCE_HEIGHT;
        let at = |x: f32, y: f32, w: f32, h: f32| {
            MapRect::new(x * scale_x, y * scale_y, w * scale_x, h * scale_y)
        };
        Self {
            screen_width,
            screen_height,
            scale_x,
            scale_y,
            backdrop: at(0.0, 0.0, REFERENCE_WIDTH, REFERENCE_HEIGHT),
            map: at(41.0, 33.0, 384.0, 384.0),
            preview: at(466.0, 33.0, 128.0, 192.0),
            legend: at(466.0, 266.0, 106.0, 151.0),
        }
    }

    pub fn screen_width(&self) -> i32 {
        self.screen_width
    }

    pub fn screen_height(&self) -> i32 {
        self.screen_height
    }

    /// Экранных пикселей на опорный пиксель: для квадратных размеров
    /// (текст, точки, иконки), растущих с разрешением.
    pub fn scale(&self) -> f32 {
        self.scale_x.min(self.scale_y)
    }

    /// Дробные координаты тайла под экранной точкой; `None` вне карты.
    pub fn screen_to_tile(
        &self,
        screen_x: f32,
        screen_y: f32,
        map_width: i32,
        map_height: i32,
    ) -> Option<(f32, f32)> {
        let fit = FitGeometry::new(map_width, map_height);
        let tile_x = fit.tile_x((screen_x - self.map.x) / self.map.w * RASTER_SIZE);
        let tile_y = fit.tile_y((screen_y - self.map.y) / self.map.h * RASTER_SIZE);
        if tile_x < 0.0 || tile_y < 0.0 || tile_x >= map_width as f32 || tile_y >= map_height as f32 {
            return None;
        }
        Some((tile_x, tile_y))
    }

    /// Экранная позиция дробных координат тайла (обратное к
    /// [`Self::screen_to_tile`], без ограничения картой).
    pub fn tile_to_screen(
        &self,
        tile_x: f32,
        tile_y: f32,
        map_width: i32,
        map_height: i32,
    ) -> (f32, f32) {
        let fit = FitGeometry::new(map_width, map_height);
        (
            self.map.x + fit.pixel_x(tile_x) / RASTER_SIZE * self.map.w,
            self.map.y + fit.pixel_y(tile_y) / RASTER_SIZE * self.map.h,
        )
    }

    /// Целый тайл под экранной точкой.
    pub fn pick_tile(
        &self,
        screen_x: f32,
        screen_y: f32,
        map_width: i32,
        map_height: i32,
    ) -> Option<(i32, i32)> {
        self.screen_to_tile(screen_x, screen_y, map_width, map_height)
            .map(|(x, y)| (x as i32, y as i32))
    }
}

/// Мини-копия `MinimapRasteriser.FitGeometry` (целочисленная геометрия
/// карты в растре). Живёт здесь, чтобы раскладка не зависела от рендера.
#[derive(Debug, Clone, Copy)]
struct FitGeometry {
    big: i32,
    origin_x: i32,
    origin_y: i32,
}

const FIT_AXIS_PIXELS: i32 = 90;
const FIT_AXIS_OFFSET: i32 = 20;

impl FitGeometry {
    fn new(width: i32, height: i32) -> Self {
        let big = width.max(height).max(1);
        let small = width.min(height).max(0);
        let off_small = FIT_AXIS_OFFSET + ((big - small) / 2) * FIT_AXIS_PIXELS / big;
        let small_span = small * FIT_AXIS_PIXELS / big;
        if width >= height {
            Self {
                big,
                origin_x: FIT_AXIS_OFFSET,
                origin_y: off_small,
            }
        } else {
            let _ = small_span;
            Self {
                big,
                origin_x: off_small,
                origin_y: FIT_AXIS_OFFSET,
            }
        }
    }

    fn pixel_x(&self, tile_x: f32) -> f32 {
        self.origin_x as f32 + tile_x * FIT_AXIS_PIXELS as f32 / self.big as f32
    }

    fn pixel_y(&self, tile_y: f32) -> f32 {
        self.origin_y as f32 + tile_y * FIT_AXIS_PIXELS as f32 / self.big as f32
    }

    fn tile_x(&self, pixel_x: f32) -> f32 {
        (pixel_x - self.origin_x as f32) / self.pixels_per_tile_scale()
    }

    fn tile_y(&self, pixel_y: f32) -> f32 {
        (pixel_y - self.origin_y as f32) / self.pixels_per_tile_scale()
    }

    fn pixels_per_tile_scale(&self) -> f32 {
        FIT_AXIS_PIXELS as f32 / self.big as f32
    }
}

/// Состояние полноэкранной карты (`FullscreenMapState` без jME-узлов):
/// открыта ли, какой тайл под курсором и что выбрал клик.
#[derive(Debug, Clone, Copy, Default)]
pub struct FullscreenMapState {
    open: bool,
    /// Открыта или закрыта в этом кадре: несколько слушателей видят один клик.
    changed_this_frame: bool,
}

/// Итог нажатия на полноэкранной карте.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FullscreenMapInput {
    /// Карта осталась в прежнем состоянии.
    None,
    /// ПКМ или клавиша карты/Esc: закрыть, камеру не двигать.
    Close,
    /// ЛКМ по тайлу: закрыть и перевести камеру на тайл.
    CloseTo { x: i32, y: i32 },
}

impl FullscreenMapState {
    pub const fn is_open(&self) -> bool {
        self.open
    }

    /// `FullscreenMapState.open`: открыть, если можно.
    pub fn open(&mut self, can_open: bool) -> bool {
        if self.open || self.changed_this_frame || !can_open {
            return false;
        }
        self.open = true;
        self.changed_this_frame = true;
        true
    }

    /// `FullscreenMapState.close(jumpTo)`.
    pub fn close(&mut self) -> bool {
        if !self.open {
            return false;
        }
        self.open = false;
        self.changed_this_frame = true;
        true
    }

    /// В начале кадра (`update(tpf)`): сброс флага одного кадра.
    pub fn frame_start(&mut self) {
        self.changed_this_frame = false;
    }

    /// Клавиша карты или Esc: `onKeyEvent`. Открытую карту закрывают обе
    /// клавиши; закрытую открывает только клавиша карты (если можно).
    pub fn map_key(
        &mut self,
        map_key: bool,
        escape: bool,
        can_open: bool,
    ) -> FullscreenMapInput {
        if self.changed_this_frame {
            return FullscreenMapInput::None;
        }
        if self.open {
            if map_key || escape {
                self.close();
                return FullscreenMapInput::Close;
            }
        } else if map_key {
            self.open(can_open);
        }
        FullscreenMapInput::None
    }

    /// Клик мышью по карте: ПКМ закрывает, ЛКМ закрывает на тайле.
    pub fn mouse_released(
        &mut self,
        left: bool,
        layout: &MapLayout,
        x: f32,
        y: f32,
        map_width: i32,
        map_height: i32,
    ) -> FullscreenMapInput {
        if !self.open || self.changed_this_frame {
            return FullscreenMapInput::None;
        }
        if !left {
            self.close();
            return FullscreenMapInput::Close;
        }
        match layout.pick_tile(x, y, map_width, map_height) {
            Some((x, y)) => {
                self.close();
                FullscreenMapInput::CloseTo { x, y }
            }
            None => FullscreenMapInput::None,
        }
    }

    /// `FullscreenMapState.canOpen`: не пауза, не катсцена, не вселение,
    /// и на экране HUD.
    pub fn can_open(
        &self,
        paused: bool,
        in_cinematic: bool,
        possessing: bool,
        on_hud_screen: bool,
    ) -> bool {
        !paused && !in_cinematic && !possessing && on_hud_screen
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn layout_matches_reference_rects() {
        let layout = MapLayout::new(640, 480);
        assert_eq!(layout.map, MapRect::new(41.0, 33.0, 384.0, 384.0));
        assert_eq!(layout.preview, MapRect::new(466.0, 33.0, 128.0, 192.0));
        assert_eq!(layout.legend, MapRect::new(466.0, 266.0, 106.0, 151.0));
        assert_eq!(layout.scale(), 1.0);
        let double = MapLayout::new(1280, 960);
        assert_eq!(double.map, MapRect::new(82.0, 66.0, 768.0, 768.0));
        assert_eq!(double.scale(), 2.0);
    }

    #[test]
    fn screen_and_tile_coordinates_round_trip() {
        let layout = MapLayout::new(640, 480);
        let (sx, sy) = layout.tile_to_screen(10.0, 12.0, 70, 70);
        let (tx, ty) = layout.screen_to_tile(sx, sy, 70, 70).expect("tile");
        assert!((tx - 10.0).abs() < 1e-3, "tx={tx}");
        assert!((ty - 12.0).abs() < 1e-3, "ty={ty}");
        assert_eq!(layout.pick_tile(sx, sy, 70, 70), Some((10, 12)));
        // Вне карты.
        assert_eq!(layout.screen_to_tile(0.0, 0.0, 70, 70), None);
    }

    #[test]
    fn state_opens_closes_and_picks() {
        let mut state = FullscreenMapState::default();
        assert!(state.open(true));
        assert!(!state.open(true), "повторно не открывается");
        state.frame_start();
        let layout = MapLayout::new(640, 480);
        let (sx, sy) = layout.tile_to_screen(5.0, 6.0, 70, 70);
        assert_eq!(
            state.mouse_released(true, &layout, sx, sy, 70, 70),
            FullscreenMapInput::CloseTo { x: 5, y: 6 }
        );
        assert!(!state.is_open());
    }

    #[test]
    fn can_open_requires_plain_hud() {
        let state = FullscreenMapState::default();
        assert!(state.can_open(false, false, false, true));
        assert!(!state.can_open(true, false, false, true));
        assert!(!state.can_open(false, true, false, true));
        assert!(!state.can_open(false, false, true, true));
        assert!(!state.can_open(false, false, false, false));
    }
}
