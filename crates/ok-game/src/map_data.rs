//! Помощники, оставшиеся от порта `MapData`/`MapTileController`
//! (`toniarts.openkeeper.game.map`).
//!
//! N16: каноническая (и единственная) модель тайлов порта — [`crate::world::World`]
//! и [`crate::world::TileState`]. Дублирующие `MapData`, `MapTileController` и
//! компоненты `MapTile`/`Owner`/`Health`/`Gold`/`Mana` удалены: они нигде не
//! использовались, кроме собственных тестов, и расходились с `World` при
//! правках. Интеграционные проверки на реальной карте перенесены на
//! `World`/`TileState` (`tests/alcatraz_world_tiles.rs`).
//!
//! Здесь остались только два помощника, на которые ещё ссылается `World`:
//! - [`BRIDGE_MANA_GAIN`] — `world::mana::tile_mana_gain`;
//! - [`fast_math_next_random_int`] — инициализация `TileState.random_texture_index`.
//!
//! Новую логику тайлов сюда не добавлять.
//!
//! Оригинал: Copyright (C) 2014-2020 OpenKeeper, GPL-3.0-or-later.

use std::cell::RefCell;
use std::time::{SystemTime, UNIX_EPOCH};

use crate::navigation::JavaRandom;

/// Порт `MapTileController.BRIDGE_MANA_GAIN`: мана, которую мост уровня даёт
/// владельцу каждую секунду (число зашито в DK II, DKII.EXE 0x455B90).
pub const BRIDGE_MANA_GAIN: i32 = 1;

/// Сид `new Random()`: текущее время в наносекундах, как `System.nanoTime()`.
pub(crate) fn time_seed() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_nanos() as i64)
        .unwrap_or(0)
}

thread_local! {
    /// Порт статического `FastMath.rand`.
    static FAST_MATH_RANDOM: RefCell<JavaRandom> = RefCell::new(JavaRandom::new(time_seed()));
}

/// Порт `FastMath.nextRandomInt(min, max)` — обе границы включительно.
pub(crate) fn fast_math_next_random_int(min: i32, max: i32) -> i32 {
    let bound = (max - min + 1).max(1) as u32;
    FAST_MATH_RANDOM.with(|rng| rng.borrow_mut().next_int(bound) as i32 + min)
}

/// Порт `FastMath.nextRandomFloat` (`FastMath.rand.nextFloat()`).
pub(crate) fn fast_math_next_random_float() -> f32 {
    FAST_MATH_RANDOM.with(|rng| rng.borrow_mut().next_float())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bridge_mana_gain_matches_java() {
        assert_eq!(BRIDGE_MANA_GAIN, 1);
    }

    #[test]
    fn random_texture_index_stays_in_frame_range() {
        for _ in 0..1000 {
            let value = fast_math_next_random_int(0, 3);
            assert!((0..4).contains(&value), "random texture index {value}");
        }
        // Вырожденный диапазон (textureFrames == 1) не падает.
        assert_eq!(fast_math_next_random_int(0, 0), 0);
    }

    #[test]
    fn java_random_is_deterministic_for_a_seed() {
        let mut a = JavaRandom::new(123);
        let mut b = JavaRandom::new(123);
        for _ in 0..100 {
            assert_eq!(a.next_int(100), b.next_int(100));
        }
    }
}
