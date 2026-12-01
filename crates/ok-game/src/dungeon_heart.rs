//! Порт `toniarts.openkeeper.game.logic.DungeonHeartConstruction`.
//!
//! Строительство сердца: пока идёт постройка, центральную яму закрывает
//! плаг (`OBJECT_PLUG_ID`). Через 6 секунд после начала строительства плаг
//! убирается, а через 11 секунд показываются шаги и арки.
//!
//! Эффекты (статику на плаге, разлёт кусков, появление арок) пока не
//! портированы — здесь только видимость объектов, как `ObjectViewState.visible`
//! и удаление сущности плага в оригинале.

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
    /// Порт `GameTimeCounter.timeElapsed`.
    time_elapsed: f32,
    /// Порт `plugsRemoved`.
    plugs_removed: bool,
    /// Порт `done` (шаги и арки показаны).
    done: bool,
}

impl DungeonHeartConstruction {
    pub fn new(delay: f32) -> Self {
        Self {
            delay,
            time_elapsed: 0.0,
            plugs_removed: false,
            done: false,
        }
    }

    /// Порт `processTick`: без эффектов, только видимость объектов.
    pub fn process_tick(&mut self, tpf: f32) {
        if self.done {
            return;
        }
        self.time_elapsed += tpf;

        // Шаги строительства считаются от начала строительства; уровень
        // может задержать его (`delay`).
        let construction_time_elapsed = self.time_elapsed as f64 - self.delay as f64;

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
