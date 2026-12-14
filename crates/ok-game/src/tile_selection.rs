//! Прямоугольник `SelectionArea` и команда `MapController.selectTiles`.
//!
//! Здесь же клиентская часть выделения, которой не нужен рендер:
//! цвет индикатора (`SelectionHandler.ColorIndicator`), подсветка
//! tagged/flashing (`MapViewController.applyHighlight`), «pending»-метки
//! неисследованных тайлов (`FogOfWarController`), `flashTile` и логика
//! протяжки рамки (`SelectionHandler.setActive`/`setPos`).

use std::collections::HashSet;

use ok_assets::kwd::{terrain::terrain_flag, KwdFile};

use crate::{world::tile_work, World};

/// Индексы под курсором могут выходить за карту; сервер обрезает область.
pub type TileIndex = (i32, i32);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TileRect {
    pub min: TileIndex,
    pub max: TileIndex,
}

impl TileRect {
    pub fn between(start: TileIndex, end: TileIndex) -> Self {
        Self {
            min: (start.0.min(end.0), start.1.min(end.1)),
            max: (start.0.max(end.0), start.1.max(end.1)),
        }
    }

    /// Точки прямоугольника в порядке Java `getRectPoints`:
    /// внешний цикл по X, внутренний по Y.
    pub fn points(&self) -> impl Iterator<Item = TileIndex> + '_ {
        (self.min.0..=self.max.0)
            .flat_map(move |x| (self.min.1..=self.max.1).map(move |y| (x, y)))
    }

    pub fn contains(&self, point: TileIndex) -> bool {
        (self.min.0..=self.max.0).contains(&point.0)
            && (self.min.1..=self.max.1).contains(&point.1)
    }
}

/// Порт `SelectionHandler.ColorIndicator`: цвет рамки и подсветки тайлов.
///
/// Java: `BLUE(MapViewController.TAG_OVERLAY)` и
/// `RED(MapViewController.FLASH_OVERLAY)`. Цвет хранится как D3DCOLOR
/// (`0xAARRGGBB`), чтобы ok-render мог рисовать его без отдельного маппинга.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SelectionColor {
    #[default]
    Blue,
    Red,
}

impl SelectionColor {
    /// Плоский аддитивный слой (`TintOverlay`).
    pub const fn overlay(self) -> u32 {
        match self {
            Self::Blue => TAG_OVERLAY,
            Self::Red => FLASH_OVERLAY,
        }
    }

    /// База, добавляемая к освещению тайла (`Tint`).
    pub const fn base(self) -> u32 {
        match self {
            Self::Blue => TAG_BASE,
            Self::Red => FLASH_BASE,
        }
    }

    /// Цвет по валидности действия: BLUE — можно, RED — нельзя.
    /// Порт решения `InteractionSelectionHandler.getColorIndicator`.
    pub const fn from_valid(valid: bool) -> Self {
        if valid {
            Self::Blue
        } else {
            Self::Red
        }
    }
}

/// Рамка выделения: прямоугольник и цвет индикатора.
///
/// `From<TileRect>` даёт синюю рамку — обратная совместимость со старым
/// API рендера, где цвет был зашит.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SelectionOutline {
    pub tiles: TileRect,
    pub color: SelectionColor,
}

impl SelectionOutline {
    pub const fn new(tiles: TileRect, color: SelectionColor) -> Self {
        Self { tiles, color }
    }

    pub const fn blue(tiles: TileRect) -> Self {
        Self::new(tiles, SelectionColor::Blue)
    }

    pub const fn red(tiles: TileRect) -> Self {
        Self::new(tiles, SelectionColor::Red)
    }

    pub const fn overlay_color(&self) -> u32 {
        self.color.overlay()
    }
}

impl From<TileRect> for SelectionOutline {
    fn from(tiles: TileRect) -> Self {
        Self::blue(tiles)
    }
}

impl From<(TileRect, SelectionColor)> for SelectionOutline {
    fn from((tiles, color): (TileRect, SelectionColor)) -> Self {
        Self::new(tiles, color)
    }
}

/// Java `MapViewController.TAG_OVERLAY` (63, 64, 255).
pub const TAG_OVERLAY: u32 = 0xFF3F_40FF;
/// Java `MapViewController.TAG_BASE` (128, 128, 200).
pub const TAG_BASE: u32 = 0xFF80_80C8;
/// Java `MapViewController.FLASH_OVERLAY` (255, 64, 65).
pub const FLASH_OVERLAY: u32 = 0xFFFF_4041;
/// Java `MapViewController.FLASH_BASE` (255, 0, 0).
pub const FLASH_BASE: u32 = 0xFFFF_0000;

/// Пара цветов материала тайла: база (`Tint`) и аддитивный слой
/// (`TintOverlay`), как у vertex-материалов Java.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TileTint {
    pub base: u32,
    pub overlay: u32,
}

pub const TAG_TINT: TileTint = TileTint {
    base: TAG_BASE,
    overlay: TAG_OVERLAY,
};
pub const FLASH_TINT: TileTint = TileTint {
    base: FLASH_BASE,
    overlay: FLASH_OVERLAY,
};

/// Порт `MapViewController.applyHighlight`: мигание перекрывает tagged
/// (в оригинале «A flashing tile overrides a tagged one»).
pub fn tile_tint(flashing: bool, tagged: bool) -> Option<TileTint> {
    if flashing {
        Some(FLASH_TINT)
    } else if tagged {
        Some(TAG_TINT)
    } else {
        None
    }
}

#[derive(Debug, Clone, Copy)]
pub struct TileSelection {
    pub tiles: TileRect,
    pub select: bool,
    pub player_id: u8,
}

/// Клиентский набор мигающих тайлов — порт `MapViewController.flashTile`.
///
/// Рендер хранит такой набор у себя; методы возвращают затронутые тайлы,
/// чтобы вызывающий мог отправить их в `notifyTileChange`/перестроить сцену.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FlashedTiles {
    tiles: HashSet<TileIndex>,
}

impl FlashedTiles {
    /// Включить/выключить мигание. Возвращает все переданные тайлы (как
    /// Java `updateTiles(points)`); дубликаты схлопываются.
    pub fn flash(
        &mut self,
        enabled: bool,
        points: impl IntoIterator<Item = TileIndex>,
    ) -> Vec<TileIndex> {
        let mut updated = Vec::new();
        for point in points {
            if updated.contains(&point) {
                continue;
            }
            if enabled {
                self.tiles.insert(point);
            } else {
                self.tiles.remove(&point);
            }
            updated.push(point);
        }
        updated
    }

    pub fn is_flashing(&self, point: TileIndex) -> bool {
        self.tiles.contains(&point)
    }

    pub fn iter(&self) -> impl Iterator<Item = TileIndex> + '_ {
        self.tiles.iter().copied()
    }

    pub fn is_empty(&self) -> bool {
        self.tiles.is_empty()
    }

    pub fn clear(&mut self) {
        self.tiles.clear();
    }
}

/// Порт `FogOfWarController.markPendingTagged`/`isPendingTagged`.
///
/// «Pending» — локальная отметка тайла, который ещё не исследован: он
/// должен выглядеть tagged, даже если сервер не смог отметить его
/// (скрытый террейн может быть не taggable). Как только тайл становится
/// видимым, его настоящее состояние важнее pending-метки.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PendingTaggedTiles {
    tiles: HashSet<TileIndex>,
}

impl PendingTaggedTiles {
    /// Отметить/снять pending на точках драга. `is_visible` — порт
    /// `FogOfWarInformation.isVisible`: видимые тайлы не трогаем, у них
    /// есть серверное состояние. Возвращает реально изменённые тайлы.
    pub fn mark(
        &mut self,
        points: impl IntoIterator<Item = TileIndex>,
        tagged: bool,
        is_visible: impl Fn(TileIndex) -> bool,
    ) -> Vec<TileIndex> {
        let mut changed = Vec::new();
        for point in points {
            if is_visible(point) {
                continue;
            }
            let was_pending = self.tiles.contains(&point);
            if tagged {
                self.tiles.insert(point);
            } else {
                self.tiles.remove(&point);
            }
            if was_pending != tagged {
                changed.push(point);
            }
        }
        changed
    }

    /// Порт `FogOfWarInformation.isPendingTagged`.
    pub fn is_pending_tagged(
        &self,
        point: TileIndex,
        is_visible: impl Fn(TileIndex) -> bool,
    ) -> bool {
        !is_visible(point) && self.tiles.contains(&point)
    }

    /// Туман раскрылся: забыть pending-метки ставших видимыми тайлов.
    /// Возвращает изменённые точки для перерисовки.
    pub fn clear_visible(
        &mut self,
        points: impl IntoIterator<Item = TileIndex>,
        is_visible: impl Fn(TileIndex) -> bool,
    ) -> Vec<TileIndex> {
        let mut changed = Vec::new();
        for point in points {
            if is_visible(point) && self.tiles.remove(&point) {
                changed.push(point);
            }
        }
        changed
    }

    pub fn clear(&mut self) {
        self.tiles.clear();
    }

    pub fn is_empty(&self) -> bool {
        self.tiles.is_empty()
    }
}

/// Клиентская протяжка рамки — порт `SelectionHandler.setActive`/`setPos`.
///
/// В отличие от серверного `MapController.selectTiles` (который всё равно
/// отбрасывает не-taggable тайлы), драг начинается на любом тайле: Java
/// активирует выделение по `selectionHandler.isVisible()`, а не по
/// `isTaggable`. Решение select/deselect принимается на отпускании по
/// реальному стартовому тайлу с учётом pending-метки.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SelectionDrag {
    start: Option<TileIndex>,
}

impl SelectionDrag {
    /// Начать драг. `taggable` намеренно не участвует: стартовать можно
    /// и на не-taggable тайле (U19).
    pub fn press(&mut self, point: TileIndex) {
        if self.start.is_none() {
            self.start = Some(point);
        }
    }

    pub fn is_active(&self) -> bool {
        self.start.is_some()
    }

    pub fn start(&self) -> Option<TileIndex> {
        self.start
    }

    /// Рамка от реального старта до текущей точки — видна на любом тайле.
    pub fn outline(&self, point: TileIndex) -> Option<TileRect> {
        self.start.map(|start| TileRect::between(start, point))
    }

    /// Порт `PlayerInteractionState.onLeftMouseButtonReleased`: выбор
    /// инвертируется, если стартовый тайл уже tagged — серверно или
    /// pending-меткой тумана.
    pub fn release(
        &mut self,
        point: TileIndex,
        player_id: u8,
        is_selected: impl FnOnce(TileIndex) -> bool,
        is_pending_tagged: impl FnOnce(TileIndex) -> bool,
    ) -> Option<TileSelection> {
        let start = self.start.take()?;
        Some(TileSelection {
            tiles: TileRect::between(start, point),
            select: !(is_selected(start) || is_pending_tagged(start)),
            player_id,
        })
    }

    /// Рамка от старта драга до точки (для проверок до отпускания).
    pub fn rect_to(&self, point: TileIndex) -> Option<TileRect> {
        self.start.map(|start| TileRect::between(start, point))
    }

    pub fn cancel(&mut self) {
        self.start = None;
    }
}

impl World {
    /// Порт `FogOfWarController.isHighlightable` (её же использует
    /// `PlayerInteractionState.isTaggable`): неисследованный тайл можно
    /// выделить (pending-метка), исследованный — только с флагом
    /// террейна `TAGGABLE`. Семантика «выделяемости» под курсором,
    /// а не чистый серверный `MapController.selectTiles`.
    pub fn is_taggable(&self, kwd: &KwdFile, point: TileIndex) -> bool {
        let (Ok(x), Ok(y)) = (u16::try_from(point.0), u16::try_from(point.1)) else {
            return false;
        };
        let Some(tile) = self.tile(x, y) else {
            return false;
        };
        if !self.is_explored(x, y) {
            return true;
        }
        self.terrain(kwd, tile)
            .is_some_and(|terrain| terrain.has_flag(terrain_flag::TAGGABLE))
    }

    /// Порт `MapViewController.flashTile`: включить/выключить мигание
    /// тайлов у игрока. Возвращает затронутые тайлы для dirty-уведомления.
    pub fn flash_tile(
        &mut self,
        player_id: u8,
        enabled: bool,
        points: impl IntoIterator<Item = TileIndex>,
    ) -> Vec<TileIndex> {
        if 1u16.checked_shl(u32::from(player_id)).is_none() {
            return Vec::new();
        }
        let mut updated = Vec::new();
        for point in points {
            let (Ok(x), Ok(y)) = (u16::try_from(point.0), u16::try_from(point.1)) else {
                continue;
            };
            let Some(tile) = self.tile_mut(x, y) else {
                continue;
            };
            tile.set_flashed(enabled, player_id);
            updated.push(point);
        }
        for point in &updated {
            self.mark_tag_changed((point.0 as u16, point.1 as u16));
        }
        updated
    }

    /// Порт `MapViewController.applyHighlight` для тайла: мигание важнее
    /// tagged. Возвращает готовую пару цветов материала (`Tint`/`TintOverlay`).
    pub fn tint_at(&self, point: TileIndex, player_id: u8) -> Option<TileTint> {
        let (Ok(x), Ok(y)) = (u16::try_from(point.0), u16::try_from(point.1)) else {
            return None;
        };
        let tile = self.tile(x, y)?;
        tile_tint(tile.is_flashed(player_id), tile.is_selected(player_id))
    }

    /// Порт `MapController.selectTiles` без слушателя событий.
    /// Возвращает `true`, если Java-контроллер эмитил бы
    /// `GameEventType.TILES_TAGGED` (был хотя бы один taggable тайл).
    pub fn select_tiles(&mut self, kwd: &KwdFile, order: TileSelection) -> bool {
        self.select_tiles_notifying(kwd, order, |_| {})
    }

    /// Порт `MapController.selectTiles` вместе с `TILES_TAGGED`.
    ///
    /// Шины `GameEventType` в порте ещё нет (U34), поэтому событие отдаётся
    /// колбэком: вызывающий (игровой цикл/событийная шина) получает id
    /// игрока после записи всех отметок прямоугольника.
    pub fn select_tiles_notifying<F>(
        &mut self,
        kwd: &KwdFile,
        order: TileSelection,
        mut on_tiles_tagged: F,
    ) -> bool
    where
        F: FnMut(u8),
    {
        let TileSelection {
            tiles,
            select,
            player_id,
        } = order;
        if 1u16.checked_shl(u32::from(player_id)).is_none() {
            return false;
        }
        let mut notified = Vec::new();
        // Порядок Java MapController: сначала X, затем Y в каждом столбце.
        for x in tiles.min.0.max(0)..=tiles.max.0.min(i32::from(self.width) - 1) {
            for y in tiles.min.1.max(0)..=tiles.max.1.min(i32::from(self.height) - 1) {
                let (x, y) = (x as u16, y as u16);
                let Some(tile) = self.tile(x, y) else {
                    continue;
                };
                let Some(terrain) = self.terrain(kwd, tile) else {
                    continue;
                };
                if !terrain.has_flag(terrain_flag::TAGGABLE)
                    || (select
                        && !tile_work::can_damage_tile(
                            Some(terrain),
                            tile.owner_id,
                            player_id,
                        ))
                {
                    continue;
                }
                notified.push((x, y));
                if tile.is_selected(player_id) == select {
                    continue;
                }
                let tile = self.tile_mut(x, y).unwrap();
                // Порт `MapTileController.setSelected`.
                tile.set_selected(select, player_id);
                self.mark_tag_changed((x, y));
            }
        }
        // Java уведомляет TaskManager после записи всех отметок прямоугольника.
        self.sync_dig_tasks(kwd, &notified);
        if notified.is_empty() {
            false
        } else {
            on_tiles_tagged(player_id);
            true
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ok_assets::kwd::{
        terrain::Terrain, BridgeTerrainType, GameMap, KwdFile, Tile,
    };

    fn test_kwd() -> KwdFile {
        KwdFile {
            terrain_tiles: Some(
                [
                    (1, terrain_flag::SOLID | terrain_flag::TAGGABLE),
                    (2, terrain_flag::SOLID),
                    (3, terrain_flag::OWNABLE | terrain_flag::TAGGABLE),
                    (4, 0),
                ]
                .into_iter()
                .map(|(terrain_id, flags)| {
                    (
                        terrain_id,
                        Terrain {
                            terrain_id,
                            flags,
                            starting_health: 8,
                            max_health: 8,
                            destroyed_type_terrain_id: 4,
                            ..Terrain::default()
                        },
                    )
                })
                .collect(),
            ),
            map: Some(GameMap {
                width: 4,
                height: 2,
                tiles: [1, 2, 3, 4, 4, 1, 1, 4]
                    .into_iter()
                    .map(|terrain_id| Tile {
                        terrain_id,
                        player_id: 3,
                        bridge: BridgeTerrainType::None,
                        unknown: 0,
                    })
                    .collect(),
            }),
            ..KwdFile::default()
        }
    }

    fn test_world() -> World {
        World::new(&test_kwd(), &[3, 4]).unwrap()
    }

    #[test]
    fn rect_points_follow_java_order_and_cover_edges() {
        let rect = TileRect::between((2, 3), (0, 1));
        assert_eq!(rect.min, (0, 1));
        assert_eq!(rect.max, (2, 3));
        assert_eq!(
            rect.points().collect::<Vec<_>>(),
            vec![
                (0, 1), (0, 2), (0, 3),
                (1, 1), (1, 2), (1, 3),
                (2, 1), (2, 2), (2, 3),
            ]
        );
        assert!(rect.contains((1, 2)));
        assert!(!rect.contains((3, 2)));
    }

    #[test]
    fn selection_colors_match_java_overlays() {
        // Java MapViewController.TAG_OVERLAY / FLASH_OVERLAY.
        assert_eq!(SelectionColor::Blue.overlay(), 0xFF3F_40FF);
        assert_eq!(SelectionColor::Red.overlay(), 0xFFFF_4041);
        assert_eq!(SelectionColor::Blue.base(), 0xFF80_80C8);
        assert_eq!(SelectionColor::Red.base(), 0xFFFF_0000);

        let rect = TileRect::between((0, 0), (2, 2));
        let outline = SelectionOutline::from(rect);
        assert_eq!(outline.color, SelectionColor::Blue);
        assert_eq!(outline.overlay_color(), TAG_OVERLAY);
        assert_eq!(
            SelectionOutline::from((rect, SelectionColor::Red)).color,
            SelectionColor::Red
        );
        // R28: валидное действие — синяя рамка, невалидное — красная.
        assert_eq!(SelectionColor::from_valid(true), SelectionColor::Blue);
        assert_eq!(SelectionColor::from_valid(false), SelectionColor::Red);
    }

    #[test]
    fn flashing_overrides_tagged_tint() {
        assert_eq!(tile_tint(false, false), None);
        assert_eq!(tile_tint(false, true), Some(TAG_TINT));
        // Оригинал: «A flashing tile overrides a tagged one».
        assert_eq!(tile_tint(true, false), Some(FLASH_TINT));
        assert_eq!(tile_tint(true, true), Some(FLASH_TINT));
        assert_eq!(FLASH_TINT.overlay, FLASH_OVERLAY);
    }

    #[test]
    fn flash_state_toggles_and_reports_updated_tiles() {
        let mut flashed = FlashedTiles::default();
        assert_eq!(flashed.flash(true, [(1, 2), (2, 2), (1, 2)]), vec![(1, 2), (2, 2)]);
        assert!(flashed.is_flashing((1, 2)));
        assert_eq!(flashed.iter().count(), 2);
        assert_eq!(flashed.flash(false, [(1, 2)]), vec![(1, 2)]);
        assert!(!flashed.is_flashing((1, 2)));
        assert!(flashed.is_flashing((2, 2)));
        flashed.clear();
        assert!(flashed.is_empty());
    }

    #[test]
    fn pending_tags_skip_visible_tiles_and_clear_when_explored() {
        let mut pending = PendingTaggedTiles::default();
        // Видимый тайл (0,0) не получает pending-метку.
        let visible = |p: TileIndex| p.0 == 0;
        assert_eq!(
            pending.mark([(0, 0), (1, 1), (2, 1)], true, visible),
            vec![(1, 1), (2, 1)]
        );
        assert!(!pending.is_pending_tagged((0, 0), visible));
        assert!(pending.is_pending_tagged((1, 1), visible));
        // Повторная отметка не считается изменением.
        assert!(pending.mark([(1, 1)], true, visible).is_empty());
        // Тайл стал видимым — pending снимается.
        assert_eq!(
            pending.clear_visible([(1, 1), (2, 1)], |p| p.0 >= 1),
            vec![(1, 1), (2, 1)]
        );
        assert!(pending.is_empty());
    }

    #[test]
    fn pending_tags_can_be_cleared_by_a_deselect_drag() {
        let mut pending = PendingTaggedTiles::default();
        let visible = |_| false;
        pending.mark([(3, 3)], true, visible);
        assert!(pending.is_pending_tagged((3, 3), visible));
        assert_eq!(pending.mark([(3, 3)], false, visible), vec![(3, 3)]);
        assert!(!pending.is_pending_tagged((3, 3), visible));
    }

    #[test]
    fn drag_starts_on_a_non_taggable_tile() {
        let mut drag = SelectionDrag::default();
        // Старт на не-taggable тайле — Java активирует выделение по
        // видимости, а не по Terrain.TAGGABLE.
        drag.press((8, 9));
        assert!(drag.is_active());
        assert_eq!(drag.outline((4, 5)), Some(TileRect::between((8, 9), (4, 5))));
        let order = drag
            .release((4, 5), 3, |_| false, |_| false)
            .expect("рамка была активна");
        assert!(order.select);
        assert_eq!(order.player_id, 3);
        assert_eq!(order.tiles, TileRect::between((8, 9), (4, 5)));
        assert!(!drag.is_active());
    }

    #[test]
    fn release_uses_selected_or_pending_tag_of_the_start() {
        let start = (8, 9);
        let rect = TileRect::between(start, (4, 5));

        let mut drag = SelectionDrag::default();
        drag.press(start);
        let order = drag.release((4, 5), 3, |p| p == start, |_| false).unwrap();
        assert!(!order.select);
        assert_eq!(order.tiles, rect);

        // Неисследованный, но уже «выглядящий tagged» старт — тоже deselect.
        let mut drag = SelectionDrag::default();
        drag.press(start);
        let order = drag.release((4, 5), 3, |_| false, |p| p == start).unwrap();
        assert!(!order.select);

        // Без нажатия заказ не создаётся.
        let mut drag = SelectionDrag::default();
        assert!(drag.release((4, 5), 3, |_| false, |_| false).is_none());
        drag.press(start);
        drag.cancel();
        assert!(drag.outline((4, 5)).is_none());
    }

    #[test]
    fn select_tiles_notifies_tiles_tagged_once_per_player() {
        let kwd = test_kwd();
        let mut world = test_world();
        let mut players = Vec::new();
        let order = TileSelection {
            tiles: TileRect::between((-2, -2), (12, 12)),
            select: true,
            player_id: 3,
        };
        assert!(world.select_tiles_notifying(&kwd, order, |player| players.push(player)));
        assert_eq!(players, vec![3]);
        // Солid-тайлы (0,0), (1,1), (2,1) стали selected.
        assert!(world.tile(0, 0).unwrap().is_selected(3));
        assert!(world.tile(1, 1).unwrap().is_selected(3));
        assert!(world.tile(2, 1).unwrap().is_selected(3));
        // Non-taggable (1,0) не выделен.
        assert!(!world.tile(1, 0).unwrap().is_selected(3));
        assert_eq!(world.tint_at((0, 0), 3), Some(TAG_TINT));
        assert_eq!(world.tint_at((1, 0), 3), None);
    }

    #[test]
    fn select_tiles_does_not_notify_without_taggable_tiles() {
        let kwd = test_kwd();
        let mut world = test_world();
        let mut notified = 0;
        let order = TileSelection {
            // (1,0) — SOLID без TAGGABLE.
            tiles: TileRect::between((1, 0), (1, 0)),
            select: true,
            player_id: 3,
        };
        assert!(!world.select_tiles_notifying(&kwd, order, |_| notified += 1));
        assert_eq!(notified, 0);

        // Невалидный игрок и пустая (за пределами карты) область.
        let order = TileSelection {
            tiles: TileRect::between((0, 0), (0, 0)),
            select: true,
            player_id: 16,
        };
        assert!(!world.select_tiles_notifying(&kwd, order, |_| notified += 1));
        let order = TileSelection {
            tiles: TileRect::between((20, 20), (30, 30)),
            select: true,
            player_id: 3,
        };
        assert!(!world.select_tiles_notifying(&kwd, order, |_| notified += 1));
        assert_eq!(notified, 0);
    }

    #[test]
    fn flash_tile_marks_only_valid_tiles() {
        let mut world = test_world();
        let updated = world.flash_tile(3, true, [(-1, 0), (0, 0), (3, 1), (99, 99)]);
        assert_eq!(updated, vec![(0, 0), (3, 1)]);
        assert!(world.tile(0, 0).unwrap().is_flashed(3));
        assert!(world.tile(3, 1).unwrap().is_flashed(3));
        assert!(!world.tile(1, 0).unwrap().is_flashed(3));
        assert_eq!(world.tint_at((0, 0), 3), Some(FLASH_TINT));
        assert_eq!(world.tint_at((1, 0), 3), None);

        let dirty = world.drain_dirty_tiles();
        assert!(dirty.contains(&(0, 0)));
        assert!(dirty.contains(&(3, 1)));

        assert_eq!(world.flash_tile(3, false, [(0, 0)]), vec![(0, 0)]);
        assert!(!world.tile(0, 0).unwrap().is_flashed(3));
        // Невалидный игрок ничего не меняет.
        assert!(world.flash_tile(16, true, [(1, 0)]).is_empty());
    }

    #[test]
    fn is_taggable_is_highlightable_unexplored_or_taggable_terrain() {
        let kwd = test_kwd();
        let mut world = test_world();
        // Без тумана всё исследовано: только флаг TAGGABLE.
        assert!(world.is_taggable(&kwd, (0, 0)));
        assert!(!world.is_taggable(&kwd, (1, 0)));
        assert!(!world.is_taggable(&kwd, (3, 0)));
        assert!(!world.is_taggable(&kwd, (-1, 0)));

        // Туман: неисследованный тайл выделяем даже без TAGGABLE
        // (pending-метка), исследованный — по флагу террейна.
        world.enable_fog_of_war(&kwd, 3);
        world.fog_of_war_mut().expect("fog").clear();
        assert!(world.is_taggable(&kwd, (1, 0)), "неисследованный — выделяем");
        world.fog_of_war_mut().expect("fog").explore(1, 0);
        assert!(!world.is_taggable(&kwd, (1, 0)), "исследованный без TAGGABLE — нет");
    }

    #[test]
    fn select_tiles_can_still_be_called_without_a_listener() {
        let kwd = test_kwd();
        let mut world = test_world();
        let order = TileSelection {
            tiles: TileRect::between((1, 1), (1, 1)),
            select: true,
            player_id: 4,
        };
        assert!(world.select_tiles(&kwd, order));
        assert!(world.tile(1, 1).unwrap().is_selected(4));
    }
}
