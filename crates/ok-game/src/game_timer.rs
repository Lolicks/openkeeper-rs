//! Порт `GameTimer` (`toniarts.openkeeper.game.data.GameTimer`).
//!
//! Игровой таймер: накапливает время, пока активен; при переполнении
//! (отрицательное время) насыщается `Float.MAX_VALUE` и выключается.
//!
//! Оригинал: Copyright (C) 2014-2015 OpenKeeper, GPL-3.0-or-later.

/// Порт `GameTimer`.
#[derive(Debug, Clone, Default)]
pub struct GameTimer {
    time: f32,
    active: bool,
}

impl GameTimer {
    pub fn new() -> Self {
        Self::default()
    }

    /// Порт `initialize`: активирует и сбрасывает таймер.
    pub fn initialize(&mut self) {
        self.active = true;
        self.time = 0.0;
    }

    /// Порт `isActive`.
    pub fn is_active(&self) -> bool {
        self.active
    }

    /// Порт `update(float tpf)`.
    pub fn update(&mut self, tpf: f32) {
        if self.active {
            self.time += tpf;

            // Защита от переполнения, как в Java.
            if self.time < 0.0 {
                self.time = f32::MAX;
                self.active = false;
            }
        }
    }

    /// Порт `getTime`.
    pub fn time(&self) -> f32 {
        self.time
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn starts_inactive_at_zero() {
        let timer = GameTimer::new();
        assert!(!timer.is_active());
        assert_eq!(timer.time(), 0.0);

        // Неактивный таймер не накапливает время.
        let mut timer = timer;
        timer.update(1.5);
        assert_eq!(timer.time(), 0.0);
    }

    #[test]
    fn initialize_activates_and_resets() {
        let mut timer = GameTimer::new();
        timer.update(10.0);
        timer.initialize();

        assert!(timer.is_active());
        assert_eq!(timer.time(), 0.0);

        timer.update(0.25);
        timer.update(0.75);
        assert_eq!(timer.time(), 1.0);
    }

    #[test]
    fn overflow_saturates_and_stops() {
        let mut timer = GameTimer::new();
        timer.initialize();
        timer.update(-1.0);

        assert!(!timer.is_active());
        assert_eq!(timer.time(), f32::MAX);

        // Дальнейшие обновления игнорируются.
        timer.update(5.0);
        assert_eq!(timer.time(), f32::MAX);
    }
}
