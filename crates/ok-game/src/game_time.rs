//! Порт `GameTimeCounter` (`toniarts.openkeeper.utils`) и
//! `GameTimeController`/`IGameTimer` (`toniarts.openkeeper.game.controller`).
//!
//! `GameTimeController` в Java наследует `GameTimeCounter`; в Rust время
//! вложено композицией, а `processTick` контроллера делегирует счётчику.
//!
//! Оригинал: Copyright (C) 2014-2025 OpenKeeper, GPL-3.0-or-later.

use crate::game_loop::GameLogicUpdatable;

/// Порт `IGameTimer`: источник игрового времени.
pub trait IGameTimer {
    /// Порт `getGameTime`.
    fn game_time(&self) -> f64;
}

/// Порт `GameTimeCounter`: накопление времени игры.
///
/// В Java класс абстрактный: `start`/`stop` остаются за наследниками,
/// поэтому здесь реализован только `processTick`.
#[derive(Debug, Clone, Default)]
pub struct GameTimeCounter {
    /// Порт `timeElapsed` (protected в Java).
    time_elapsed: f64,
}

impl GameTimeCounter {
    pub fn new() -> Self {
        Self::default()
    }

    /// Порт `processTick`: `timeElapsed += tpf`. Java расширяет `float` до
    /// `double` без потери точности, поэтому `tpf as f64` эквивалентен.
    pub fn process_tick(&mut self, tpf: f32) {
        self.time_elapsed += tpf as f64;
    }

    /// Доступ к `timeElapsed` вместо protected-поля Java.
    pub fn time_elapsed(&self) -> f64 {
        self.time_elapsed
    }
}

/// Порт `GameTimeController`.
#[derive(Debug, Clone, Default)]
pub struct GameTimeController {
    counter: GameTimeCounter,
    ticks: i64,
}

impl GameTimeController {
    pub fn new() -> Self {
        Self::default()
    }
}

impl GameLogicUpdatable for GameTimeController {
    /// Порт `start`: сбрасывает и время, и счётчик тиков.
    fn start(&mut self) {
        self.ticks = 0;
        self.counter.time_elapsed = 0.0;
    }

    /// Порт `stop`: в оригинале пусто.
    fn stop(&mut self) {}

    /// Порт `processTick`: сначала время, затем `ticks++`.
    fn process_tick(&mut self, tpf: f32) {
        self.counter.process_tick(tpf);
        // Java `long++` переполняется по модулю 2^64; повторяем.
        self.ticks = self.ticks.wrapping_add(1);
    }
}

impl IGameTimer for GameTimeController {
    /// Порт `getGameTime`.
    fn game_time(&self) -> f64 {
        self.counter.time_elapsed()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::game_loop::GameLogicUpdatable;

    #[test]
    fn counter_accumulates_double_time() {
        let mut counter = GameTimeCounter::new();
        counter.process_tick(0.5);
        counter.process_tick(0.25);
        assert_eq!(counter.time_elapsed(), 0.75);

        // float 0.1 расширяется до double точно так же, как в Java.
        counter.process_tick(0.1);
        assert_eq!(counter.time_elapsed(), 0.75 + 0.1_f32 as f64);
    }

    #[test]
    fn controller_starts_at_zero() {
        let controller = GameTimeController::new();
        assert_eq!(controller.game_time(), 0.0);
        assert_eq!(controller.ticks, 0);
    }

    #[test]
    fn controller_accumulates_and_counts_ticks() {
        let mut controller = GameTimeController::new();
        controller.process_tick(0.5);
        controller.process_tick(0.25);

        assert_eq!(controller.game_time(), 0.75);
        assert_eq!(controller.ticks, 2);

        // Время идёт и при нулевом tpf, тик всё равно считается.
        controller.process_tick(0.0);
        assert_eq!(controller.game_time(), 0.75);
        assert_eq!(controller.ticks, 3);
    }

    #[test]
    fn start_resets_time_and_ticks() {
        let mut controller = GameTimeController::new();
        controller.process_tick(1.5);
        controller.start();

        assert_eq!(controller.game_time(), 0.0);
        assert_eq!(controller.ticks, 0);
    }

    #[test]
    fn stop_keeps_running_like_java() {
        let mut controller = GameTimeController::new();
        controller.start();
        controller.stop();
        controller.process_tick(1.0);

        assert_eq!(controller.game_time(), 1.0);
        assert_eq!(controller.ticks, 1);
    }

    #[test]
    fn implements_igame_timer() {
        fn game_time(timer: &impl IGameTimer) -> f64 {
            timer.game_time()
        }

        let mut controller = GameTimeController::new();
        controller.process_tick(2.0);
        assert_eq!(game_time(&controller), 2.0);
    }
}
