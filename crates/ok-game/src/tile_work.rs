//! Порт `TileWork` (`toniarts.openkeeper.game.controller.TileWork`):
//! правила и арифметика работы с тайлами — копание, добыча, захват,
//! укрепление и ремонт. Сверено с оригиналом 1.70 (issue #559).
//!
//! Оригинал: Copyright (C) 2014-2026 OpenKeeper, GPL-3.0-or-later.

use ok_assets::kwd::terrain::{terrain_flag, Terrain};

/// Порт `FULL_EFFICIENCY`: эффективность рабочего без собственной
/// эффективности.
pub const FULL_EFFICIENCY: i32 = 100;

/// Порт `perApplication`: сколько делает одно применение работы.
///
/// Переменные работы в данных уровня — скорость в секунду; эффективность
/// рабочего масштабирует её (у свежего импа 80%). Оригинал применяет
/// четверть скорости четыре раза в секунду, а задачи тайлов — раз в
/// секунду, поэтому одно применение равно полной скорости.
pub fn per_application(rate_per_second: f32, efficiency_percentage: i32) -> i32 {
    // Java `Math.round(float)` — округление половины вверх; для
    // неотрицательных значений совпадает с Rust `round`.
    (rate_per_second.abs() * efficiency_percentage as f32 / 100.0).round() as i32
}

/// Порт `perSwing`: сколько делает один удар копания или добычи.
///
/// Оригинал хранит переменные работы, поделённые на тики в секунду, целыми
/// числами (0x51CB80), и каждый удар добавляет порцию за тик, умноженную на
/// эффективность рабочего с округлением вверх (0x496E00, 0x4971D0).
pub fn per_swing(rate_per_tick: i32, efficiency_percentage: i32) -> i32 {
    // Java int-арифметика переполняется по модулю 2^32; повторяем.
    rate_per_tick
        .wrapping_abs()
        .wrapping_mul(efficiency_percentage)
        .wrapping_add(99)
        / 100
}

/// Порт `goldReleased`: сколько золота жила отдала к моменту, когда её
/// здоровье упало до заданного.
///
/// Добыча повреждает здоровье жилы как обычное копание, а золото выходит
/// пропорционально. Золото за удар — разность двух таких значений, поэтому
/// итог точный: жила на 3000 золота отдаёт ровно 3000.
pub fn gold_released(total_gold: i32, max_health: i32, health: i32) -> i32 {
    if max_health <= 0 {
        return total_gold;
    }
    ((total_gold as i64) * max_health.wrapping_sub(health) as i64 / max_health as i64) as i32
}

/// Порт `TileWork.Mining`: жила после одного удара добычи.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Mining {
    pub health: i32,
    pub gold: i32,
    pub released: i32,
}

impl Mining {
    /// Порт `isExhausted`.
    pub fn is_exhausted(&self) -> bool {
        self.health == 0
    }
}

/// Порт `mine`: добывает жилу за один удар.
///
/// Удар повреждает жилу и освобождает золото пропорционально (см.
/// [`gold_released`]), независимо от того, сколько несёт добытчик. Как в
/// оригинале, золото, которое полный добытчик не может унести, падает на пол,
/// а жила обрушивается, когда здоровье кончилось.
pub fn mine(total_gold: i32, max_health: i32, health: i32, gold: i32, damage: i32) -> Mining {
    let new_health = health.wrapping_sub(damage).max(0);
    let new_gold = gold.min(total_gold.wrapping_sub(gold_released(
        total_gold,
        max_health,
        new_health,
    )));

    Mining {
        health: new_health,
        gold: new_gold,
        released: gold.wrapping_sub(new_gold),
    }
}

/// Порт `canDamageTile`: может ли игрок повредить этот террейн приказом
/// копания.
///
/// Твёрдый террейн может копать любой игрок; владеемый тайл может атаковать
/// другой игрок. Открытый террейн, включая помечаемую земляную тропу,
/// повредить нельзя.
pub fn can_damage_tile(terrain: Option<&Terrain>, owner_id: i16, player_id: i16) -> bool {
    let Some(terrain) = terrain else {
        return false;
    };

    terrain.has_flag(terrain_flag::SOLID)
        || terrain.has_flag(terrain_flag::OWNABLE) && owner_id != player_id
}

/// Порт `convertsAtFullHealth`: превращается ли террейн в другой при
/// восстановлении здоровья до максимума.
///
/// Это восходящая работа бесхозного террейна: скала укрепляется в стену,
/// земляная тропа или хранилище маны захватываются. Уже принадлежащий
/// террейн при полном здоровье только ремонтируется. Например, у
/// захваченной тропы полное здоровье указывает на скалу, и следование этому
/// превратило бы отремонтированный пол в скалу.
pub fn converts_at_full_health(terrain: &Terrain) -> bool {
    !terrain.has_flag(terrain_flag::OWNABLE)
        && terrain.max_health_type_terrain_id != 0
        && terrain.max_health_type_terrain_id != terrain.terrain_id
}

/// Порт `perTick`: сколько делает один тик захвата, укрепления или ремонта.
///
/// Оригинал хранит переменные работы, поделённые на тики в секунду, целыми
/// числами (0x51CB80), и каждый тик добавляет эту величину, умноженную на
/// модификатор работы рабочего, с отбрасыванием дроби (0x4974C0, 0x497960,
/// 0x497AC0). Модификатор — 12-битное число с фиксированной точкой,
/// 0xCCC для 80%.
pub fn per_tick(rate_per_tick: i32, efficiency_percentage: i32) -> i32 {
    let modifier = efficiency_percentage.wrapping_mul(4096) / 100;
    rate_per_tick.wrapping_abs().wrapping_mul(modifier) >> 12
}

#[cfg(test)]
mod tests {
    use super::*;

    fn terrain(flags: u32, max_health_type: u8) -> Terrain {
        Terrain {
            terrain_id: 7,
            flags,
            max_health_type_terrain_id: max_health_type,
            ..Default::default()
        }
    }

    #[test]
    fn per_application_scales_by_efficiency() {
        assert_eq!(per_application(825.0, FULL_EFFICIENCY), 825);
        assert_eq!(per_application(825.0, 80), 660);
        assert_eq!(per_application(-825.0, 80), 660); // знак игнорируется
        assert_eq!(per_application(1.0, 50), 1); // 0.5 округляется вверх
        assert_eq!(per_application(0.0, 80), 0);
    }

    #[test]
    fn per_swing_rounds_up() {
        assert_eq!(per_swing(100, 100), 100);
        assert_eq!(per_swing(100, 80), 80);
        assert_eq!(per_swing(1, 80), 1); // (80 + 99) / 100
        assert_eq!(per_swing(0, 80), 0);
        assert_eq!(per_swing(-100, 80), 80); // знак игнорируется
    }

    #[test]
    fn gold_released_is_proportional() {
        assert_eq!(gold_released(3000, 3000, 3000), 0);
        assert_eq!(gold_released(3000, 3000, 1500), 1500);
        assert_eq!(gold_released(3000, 3000, 0), 3000);
        assert_eq!(gold_released(3000, 0, 100), 3000); // защита от деления на 0
        assert_eq!(gold_released(1, 3, 1), 0); // целочисленное усечение
    }

    #[test]
    fn mining_releases_exactly_the_seam_gold() {
        // Жила 3000 золота, 3000 здоровья: удар на 300.
        let mining = mine(3000, 3000, 3000, 3000, 300);
        assert_eq!(
            mining,
            Mining {
                health: 2700,
                gold: 2700,
                released: 300
            }
        );
        assert!(!mining.is_exhausted());

        // Добивающий удар: жила отдаёт остаток и обрушивается.
        let mining = mine(3000, 3000, mining.health, mining.gold, 3000);
        assert_eq!(
            mining,
            Mining {
                health: 0,
                gold: 0,
                released: 2700
            }
        );
        assert!(mining.is_exhausted());
    }

    #[test]
    fn mining_never_returns_more_than_the_seam_holds() {
        // Жила уже частично выработана: золото не уходит в минус.
        let mining = mine(3000, 3000, 1000, 500, 100);
        assert_eq!(mining.health, 900);
        assert_eq!(mining.gold, 500);
        assert_eq!(mining.released, 0);

        // Урон больше здоровья: здоровье не отрицательное.
        let mining = mine(3000, 3000, 100, 100, 500);
        assert_eq!(mining.health, 0);
        assert_eq!(mining.gold, 0);
        assert_eq!(mining.released, 100);
    }

    #[test]
    fn can_damage_rules() {
        let rock = terrain(terrain_flag::SOLID, 0);
        let path = terrain(terrain_flag::OWNABLE, 0);
        let open = terrain(0, 0);

        // Твёрдый террейн копает любой, даже владелец.
        assert!(can_damage_tile(Some(&rock), 1, 1));
        // Владеемый тайл атакует другой игрок.
        assert!(can_damage_tile(Some(&path), 1, 2));
        assert!(!can_damage_tile(Some(&path), 1, 1));
        // Открытый террейн повредить нельзя.
        assert!(!can_damage_tile(Some(&open), 1, 2));
        assert!(!can_damage_tile(None, 1, 2));
    }

    #[test]
    fn full_health_conversion_rules() {
        // Бесхозный террейн с другим полным типом превращается.
        assert!(converts_at_full_health(&terrain(0, 9)));
        // Владеемый — только ремонтируется.
        assert!(!converts_at_full_health(&terrain(terrain_flag::OWNABLE, 9)));
        // Нет полного типа или он совпадает с текущим — не превращается.
        assert!(!converts_at_full_health(&terrain(0, 0)));
        assert!(!converts_at_full_health(&terrain(0, 7)));
    }

    #[test]
    fn per_tick_uses_fixed_point_modifier() {
        // 80% = 0xCCC (3276), дробь отбрасывается.
        assert_eq!(per_tick(100, 80), 79);
        assert_eq!(per_tick(825, 80), 659);
        assert_eq!(per_tick(100, 100), 100);
        assert_eq!(per_tick(0, 80), 0);
        assert_eq!(per_tick(-100, 80), 79); // знак игнорируется
    }
}
