//! Порт `TilePicker`: луч может попасть в верх стены, бок стены или пол.

use ok_game::tile_selection::{TileIndex, TileRect, TileSelection};
use ok_game::world::{FLOOR_HEIGHT, TOP_HEIGHT};

#[derive(Debug, Clone, Copy)]
pub(crate) struct Pick {
    pub tile: TileIndex,
    /// Фактическая точка попадания (не обязательно центр тайла).
    #[allow(dead_code)] // Пригодится для сброса из руки и заклинаний.
    pub position: [f32; 2],
}

pub(crate) fn pick(
    origin: [f32; 3],
    direction: [f32; 3],
    mut is_block: impl FnMut(TileIndex) -> bool,
) -> Option<Pick> {
    if direction[1] >= 0.0 || !origin.iter().chain(&direction).all(|v| v.is_finite()) {
        return None;
    }
    let t_top = ((TOP_HEIGHT - origin[1]) / direction[1]).max(0.0);
    let t_floor = (FLOOR_HEIGHT - origin[1]) / direction[1];
    if t_floor <= t_top {
        return None;
    }
    let top = [origin[0] + direction[0] * t_top, origin[2] + direction[2] * t_top];
    let floor = [origin[0] + direction[0] * t_floor, origin[2] + direction[2] * t_floor];
    let start = top.map(|v| v + 0.5);
    let delta = [floor[0] + 0.5 - start[0], floor[1] + 0.5 - start[1]];
    let mut tile = start.map(|v| v.floor() as i32);
    let last = std::array::from_fn::<_, 2, _>(|i| (start[i] + delta[i]).floor() as i32);
    let step = delta.map(|v| if v > 0.0 { 1 } else { -1 });
    let mut next = std::array::from_fn::<_, 2, _>(|i| {
        if delta[i] == 0.0 {
            f32::INFINITY
        } else {
            let border = tile[i] as f32 + if step[i] > 0 { 1.0 } else { 0.0 };
            (border - start[i]) / delta[i]
        }
    });
    let stride = delta.map(|v| (1.0 / v).abs());
    let crossings = u64::from(tile[0].abs_diff(last[0])) + u64::from(tile[1].abs_diff(last[1]));
    let mut fraction = 0.0;
    for crossing in 0..=crossings {
        let point = (tile[0], tile[1]);
        if is_block(point) {
            return Some(Pick {
                tile: point,
                position: std::array::from_fn(|i| top[i] + (floor[i] - top[i]) * fraction),
            });
        }
        if crossing == crossings {
            return Some(Pick { tile: point, position: floor });
        }
        // В углу Java сначала пересекает границу Z (строгое <).
        let axis = if next[0] < next[1] { 0 } else { 1 };
        fraction = next[axis];
        next[axis] += stride[axis];
        tile[axis] = tile[axis].checked_add(step[axis])?;
    }
    None
}

/// `SelectionHandler` без режима строительства и без тумана войны.
#[derive(Default)]
pub(crate) struct TagDrag {
    start: Option<TileIndex>,
}

impl TagDrag {
    pub fn press(&mut self, point: TileIndex, taggable: bool) {
        if taggable && self.start.is_none() {
            self.start = Some(point);
        }
    }

    pub fn outline(&self, point: TileIndex, taggable: bool) -> Option<TileRect> {
        self.start
            .or(taggable.then_some(point))
            .map(|start| TileRect::between(start, point))
    }

    pub fn release(
        &mut self,
        point: TileIndex,
        player_id: u8,
        is_selected: impl FnOnce(TileIndex) -> bool,
    ) -> Option<TileSelection> {
        let start = self.start.take()?;
        // Проверяется реальное начало, а не нормализованный угол прямоугольника.
        Some(TileSelection {
            tiles: TileRect::between(start, point),
            select: !is_selected(start),
            player_id,
        })
    }

    pub fn cancel(&mut self) {
        self.start = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn agrees_with_java_tile_picker() {
        let vector = |text: &str| {
            let values: Vec<f32> = text.split(',').map(|n| n.parse().unwrap()).collect();
            [values[0], values[1], values[2]]
        };
        for line in include_str!("../tests/fixtures/tile_picker.trace").lines() {
            let fields: Vec<_> = line.split_whitespace().collect();
            let result = pick(vector(fields[0]), vector(fields[1]), |(x, z)| {
                fields[2].split(';').any(|tile| tile == format!("{x},{z}"))
            });
            if fields[3] == "-" {
                assert!(result.is_none(), "{line}");
                continue;
            }
            let pick = result.expect(line);
            assert_eq!(format!("{},{}", pick.tile.0, pick.tile.1), fields[3], "{line}");
            for (actual, expected) in pick.position.into_iter().zip(fields[4].split(',')) {
                assert!((actual - expected.parse::<f32>().unwrap()).abs() < 0.00001, "{line}");
            }
        }
    }

    #[test]
    fn release_uses_the_current_tag_of_the_unsorted_start() {
        let mut drag = TagDrag::default();
        assert!(drag.outline((8, 9), false).is_none());
        drag.press((8, 9), false);
        assert!(drag.release((4, 5), 3, |_| false).is_none());
        drag.press((8, 9), true);
        let rect = TileRect { min: (4, 5), max: (8, 9) };
        assert_eq!(drag.outline((4, 5), false), Some(rect));
        let order = drag.release((4, 5), 3, |point| point == (8, 9)).unwrap();
        assert_eq!(order.tiles, rect);
        assert!(!order.select);
        assert!(drag.outline((4, 5), false).is_none());
        drag.press((8, 9), true);
        drag.cancel();
        assert!(drag.release((4, 5), 3, |_| false).is_none());
    }
}
