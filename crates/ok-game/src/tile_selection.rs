//! Прямоугольник `SelectionArea` и команда `MapController.selectTiles`.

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
}

#[derive(Debug, Clone, Copy)]
pub struct TileSelection {
    pub tiles: TileRect,
    pub select: bool,
    pub player_id: u8,
}

impl World {
    pub fn is_taggable(&self, kwd: &KwdFile, point: TileIndex) -> bool {
        let (Ok(x), Ok(y)) = (u16::try_from(point.0), u16::try_from(point.1)) else {
            return false;
        };
        self.tile(x, y)
            .and_then(|tile| self.terrain(kwd, tile))
            .is_some_and(|terrain| terrain.has_flag(terrain_flag::TAGGABLE))
    }

    pub fn select_tiles(&mut self, kwd: &KwdFile, order: TileSelection) {
        let TileSelection {
            tiles,
            select,
            player_id,
        } = order;
        let Some(bit) = 1u16.checked_shl(u32::from(player_id)) else {
            return;
        };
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
                    || (select && !tile_work::can_damage_tile(Some(terrain), tile.owner_id, player_id))
                {
                    continue;
                }
                notified.push((x, y));
                if tile.is_selected(player_id) == select {
                    continue;
                }
                let tile = self.tile_mut(x, y).unwrap();
                if select {
                    tile.selected_by |= bit;
                } else {
                    tile.selected_by &= !bit;
                }
                self.mark_tag_changed((x, y));
            }
        }
        // Java уведомляет TaskManager после записи всех отметок прямоугольника.
        self.sync_dig_tasks(kwd, &notified);
    }
}
