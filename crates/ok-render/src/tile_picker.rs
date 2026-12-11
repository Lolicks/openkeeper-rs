//! Порт `TilePicker`: луч может попасть в верх стены, бок стены или пол.

use ok_game::tile_selection::{SelectionDrag, TileIndex};
use ok_game::world::{FLOOR_HEIGHT, TOP_HEIGHT};

#[derive(Debug, Clone, Copy)]
pub(crate) struct Pick {
    pub tile: TileIndex,
    /// Фактическая точка попадания (не обязательно центр тайла).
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

/// `SelectionHandler` без режима строительства (туман передаётся
/// предикатом `is_block`, см. `World::is_block`).
///
/// Семантика — `ok_game::tile_selection::SelectionDrag` (U19): драг
/// начинается на любом видимом тайле, гейта `Terrain.TAGGABLE` нет, а
/// решение select/deselect на отпускании учитывает pending-метку тумана.
pub(crate) type TagDrag = SelectionDrag;

#[cfg(test)]
mod tests {
    use super::*;
    use ok_game::tile_selection::{TileRect, TileSelection};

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
    fn drag_starts_without_taggable_and_uses_pending_on_release() {
        // U19: гейта по taggable нет — драг стартует на любом тайле.
        let mut drag = TagDrag::default();
        assert!(drag.outline((8, 9)).is_none());
        drag.press((8, 9));
        assert!(drag.is_active());
        let rect = TileRect { min: (4, 5), max: (8, 9) };
        assert_eq!(drag.outline((4, 5)), Some(rect));

        // Старт уже selected — драг снимает выделение.
        let order = drag.release((4, 5), 3, |p| p == (8, 9), |_| false).unwrap();
        assert_eq!(order.tiles, rect);
        assert!(!order.select);

        // Старт не selected, но pending-tagged — тоже снятие.
        drag.press((8, 9));
        let order = drag.release((4, 5), 3, |_| false, |p| p == (8, 9)).unwrap();
        assert!(!order.select);

        // Обычный старт — выделение.
        drag.press((8, 9));
        let order = drag.release((4, 5), 3, |_| false, |_| false).unwrap();
        assert!(order.select);
        assert_eq!(order.player_id, 3);

        // Без нажатия заказа нет; cancel сбрасывает драг.
        assert!(drag.release((4, 5), 3, |_| false, |_| false).is_none());
        drag.press((8, 9));
        drag.cancel();
        assert!(drag.outline((4, 5)).is_none());
    }
}
