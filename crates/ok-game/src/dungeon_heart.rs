//! Порт `toniarts.openkeeper.game.logic.DungeonHeartConstruction`.
//!
//! Строительство сердца: пока идёт постройка, центральную яму закрывает
//! плаг (`OBJECT_PLUG_ID`). Через 6 секунд после начала строительства плаг
//! убирается, а через 11 секунд показываются шаги и арки.
//!
//! Эффекты (статику на плаге, разлёт кусков, появление арок) пока не
//! портированы — здесь только видимость объектов, как `ObjectViewState.visible`
//! и удаление сущности плага в оригинале.

use crate::game_time::GameTimeCounter;
use crate::world::{OBJECT_ARCHES_ID, OBJECT_BIG_STEPS_ID, OBJECT_PLUG_ID};

/// Порт `DungeonHeartConstruction.PLUG_REMOVAL_TIME`.
pub const PLUG_REMOVAL_TIME: f64 = 6.0;
/// Порт `PLUG_PIECES_FALL_TIME`.
pub const PLUG_PIECES_FALL_TIME: f64 = 9.0;
/// Порт `CONSTRUCTION_TIME`.
pub const CONSTRUCTION_TIME: f64 = 11.0;
/// Порт `ARCHES_FADE_IN_TIME`.
pub const ARCHES_FADE_IN_TIME: f64 = 7.0;

/// Порт `DungeonHeartConstruction`.
pub struct DungeonHeartConstruction {
    /// Порт `delay` — `TIME_BEFORE_DUNGEON_HEART_CONSTRUCTION_BEGINS`.
    delay: f32,
    /// Порт `GameTimeCounter.timeElapsed` (`double` в Java).
    time: GameTimeCounter,
    /// Порт `plugsRemoved`.
    plugs_removed: bool,
    /// Порт `done` (шаги и арки показаны).
    done: bool,
}

impl DungeonHeartConstruction {
    pub fn new(delay: f32) -> Self {
        Self {
            delay,
            time: GameTimeCounter::new(),
            plugs_removed: false,
            done: false,
        }
    }

    /// Порт `processTick`: без эффектов, только видимость объектов.
    pub fn process_tick(&mut self, tpf: f32) {
        // Java вызывает super.processTick(tpf) до проверки done: время
        // продолжает идти и после завершения строительства.
        self.time.process_tick(tpf);

        if self.done {
            return;
        }

        // Шаги строительства считаются от начала строительства; уровень
        // может задержать его (`delay`).
        let construction_time_elapsed = self.time.time_elapsed() - self.delay as f64;

        // Плаг всегда исчезает до появления шагов и арок, даже если тик
        // перескочил его время.
        if !self.plugs_removed && construction_time_elapsed > PLUG_REMOVAL_TIME {
            self.plugs_removed = true;
        }

        if construction_time_elapsed > CONSTRUCTION_TIME {
            self.done = true;
        }
    }

    /// Порт `ObjectViewState.visible` для объектов сердца.
    ///
    /// Плаг виден до удаления; шаги и арки скрыты, пока строительство не
    /// закончится; остальные объекты не затрагиваются.
    pub fn object_visible(&self, object_id: u8) -> bool {
        match object_id {
            OBJECT_PLUG_ID => !self.plugs_removed,
            OBJECT_ARCHES_ID | OBJECT_BIG_STEPS_ID => self.done,
            _ => true,
        }
    }

    /// Строительство завершено — сцену больше не нужно перестраивать
    /// из-за смены видимости.
    pub fn done(&self) -> bool {
        self.done
    }

    /// Фаза видимости объектов сердца (плаг убран, строительство завершено) —
    /// ключ кеша статической геометрии.
    pub fn visibility_phase(&self) -> (bool, bool) {
        (self.plugs_removed, self.done)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::world::{OBJECT_ARCHES_ID, OBJECT_BIG_STEPS_ID, OBJECT_PLUG_ID};

    #[test]
    fn construction_visibility_times_match_original() {
        let mut heart = DungeonHeartConstruction::new(0.0);
        assert!(heart.object_visible(OBJECT_PLUG_ID));
        assert!(!heart.object_visible(OBJECT_BIG_STEPS_ID));
        assert!(!heart.object_visible(OBJECT_ARCHES_ID));
        assert_eq!(heart.visibility_phase(), (false, false));

        // PLUG_REMOVAL_TIME = 6, сравнение строгое: ровно 6.0 ещё не убирает.
        heart.process_tick(6.0);
        assert!(heart.object_visible(OBJECT_PLUG_ID));
        heart.process_tick(0.1);
        assert!(!heart.object_visible(OBJECT_PLUG_ID));
        assert_eq!(heart.visibility_phase(), (true, false));

        // CONSTRUCTION_TIME = 11, шаги и арки появляются после него.
        heart.process_tick(5.0);
        assert!(heart.done());
        assert!(heart.object_visible(OBJECT_BIG_STEPS_ID));
        assert!(heart.object_visible(OBJECT_ARCHES_ID));
        assert_eq!(heart.visibility_phase(), (true, true));
    }

    #[test]
    fn delay_shifts_construction_start() {
        let mut heart = DungeonHeartConstruction::new(2.0);

        heart.process_tick(8.0);
        assert!(heart.object_visible(OBJECT_PLUG_ID));

        heart.process_tick(0.1);
        assert!(!heart.object_visible(OBJECT_PLUG_ID));
    }
}
