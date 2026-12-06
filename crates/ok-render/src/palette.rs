//! Палитра игроков — порт `toniarts.openkeeper.utils.PlayerColors`.
//!
//! В DK II палитра хранится одной фиксированной таблицей по адресу
//! `0x006E5058`, заполняется в `0x004C04C0`. По номеру игрока её читают
//! источники света с флагом `PLAYER_COLOURED`, цветные эффекты и цветы,
//! список лобби, чат и полосы загрузки.
//!
//! Слот — это номер игрока: `0` — ничейный, `1` — добрый (он же запасной),
//! `2` — нейтральный, `3..=7` — хранители. Индексация полностью совпадает
//! с Java-таблицей `PlayerColors.COLORS`; это код оригинала, а не данные.
//!
//! Интеграция в `scene` (замена приближённой палитры и локальной
//! `light_player_color`) — TODO(R31).

/// Число слотов палитры (`PlayerColors.COLORS.length`).
pub const PLAYER_COLOR_SLOTS: usize = 8;

/// Слот, на который откатываются отсутствующий или неизвестный игрок
/// (`PlayerColors.FALLBACK_SLOT`). Это светлый сине-серый, а не чёрный.
pub const FALLBACK_SLOT: usize = 1;

/// Точная палитра `PlayerColors.COLORS`, оттенок 0: `{r, g, b}`, 0..255.
///
/// * `0` — ничейный (чёрный);
/// * `1` — добрый / запасной (светлый сине-серый);
/// * `2` — нейтральный (белый);
/// * `3..=7` — хранители (красный, синий, зелёный, жёлтый, пурпурный).
pub const PLAYER_COLORS: [[u8; 3]; PLAYER_COLOR_SLOTS] = [
    [0, 0, 0],
    [191, 213, 224],
    [255, 255, 255],
    [230, 50, 50],
    [50, 78, 230],
    [50, 230, 51],
    [226, 230, 50],
    [230, 50, 212],
];

/// RGB-цвет игрока, `{r, g, b}` в диапазоне 0..255.
///
/// Точный порт `PlayerColors.getRgb(Short)`: отсутствующий (в Rust —
/// отрицательный) или вышедший за диапазон номер откатывается на слот
/// [`FALLBACK_SLOT`], а не на чёрный.
pub fn player_color(slot: i16) -> [u8; 3] {
    PLAYER_COLORS[resolve_slot(slot)]
}

/// Цвет игрока в формате `0xAARRGGBB`, как Java `new Color(r, g, b).getRGB()`.
///
/// Альфа всегда непрозрачная (`0xFF`): палитра задаёт только RGB, а
/// прозрачность приходит из материала/эффекта. Цвет слота `0` — чёрный
/// `0xFF00_0000`, а не нулевое значение «нет цвета».
pub fn player_colour_argb(slot: i16) -> u32 {
    let [r, g, b] = player_color(slot);
    0xFF00_0000 | ((r as u32) << 16) | ((g as u32) << 8) | b as u32
}

/// Индекс слота с откатом на [`FALLBACK_SLOT`] (порт проверки
/// `playerId == null || playerId < 0 || playerId >= COLORS.length`).
fn resolve_slot(slot: i16) -> usize {
    if slot < 0 || slot as usize >= PLAYER_COLOR_SLOTS {
        FALLBACK_SLOT
    } else {
        slot as usize
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Таблица обязана совпадать с `PlayerColors.COLORS` из
    /// `utils/PlayerColors.java:39-46` элемент в элемент.
    #[test]
    fn table_matches_java_player_colors() {
        assert_eq!(
            PLAYER_COLORS,
            [
                [0, 0, 0],         // 0 — ничейный
                [191, 213, 224],   // 1 — добрый / запасной
                [255, 255, 255],   // 2 — нейтральный
                [230, 50, 50],     // 3 — хранитель, красный
                [50, 78, 230],     // 4 — хранитель, синий
                [50, 230, 51],     // 5 — хранитель, зелёный
                [226, 230, 50],    // 6 — хранитель, жёлтый
                [230, 50, 212],    // 7 — хранитель, пурпурный
            ]
        );
    }

    #[test]
    fn player_color_maps_every_slot() {
        for (slot, expected) in PLAYER_COLORS.iter().enumerate() {
            assert_eq!(
                player_color(slot as i16),
                *expected,
                "слот {slot} должен совпадать с Java"
            );
        }
    }

    #[test]
    fn absent_or_out_of_range_falls_back_to_slot_one() {
        let fallback = [191, 213, 224];
        assert_eq!(player_color(-1), fallback);
        assert_eq!(player_color(i16::MIN), fallback);
        assert_eq!(player_color(PLAYER_COLOR_SLOTS as i16), fallback);
        assert_eq!(player_color(99), fallback);
        assert_eq!(player_color(i16::MAX), fallback);
    }

    #[test]
    fn player_colour_argb_packs_opaque_argb() {
        assert_eq!(player_colour_argb(0), 0xFF00_0000);
        assert_eq!(player_colour_argb(1), 0xFFBF_D5E0);
        assert_eq!(player_colour_argb(2), 0xFFFF_FFFF);
        assert_eq!(player_colour_argb(3), 0xFFE6_3232);
        assert_eq!(player_colour_argb(4), 0xFF32_4EE6);
        assert_eq!(player_colour_argb(5), 0xFF32_E633);
        assert_eq!(player_colour_argb(6), 0xFFE2_E632);
        assert_eq!(player_colour_argb(7), 0xFFE6_32D4);
    }

    #[test]
    fn player_colour_argb_uses_fallback_too() {
        assert_eq!(player_colour_argb(-5), 0xFFBF_D5E0);
        assert_eq!(player_colour_argb(8), 0xFFBF_D5E0);
    }
}
