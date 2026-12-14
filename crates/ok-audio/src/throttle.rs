//! Дроссели звука: порт `SoundThrottle` и бюджета шагов `FootstepSounds`
//! (OpenKeeper, GPL-3.0-or-later).
//!
//! [`SoundThrottle`] — медленный кадр: при просадке частоты кадров часть
//! частых событий (шаги, копание, куры, боевые выдохи) отбрасывается
//! вращающимся шаблоном, чтобы игра оставалась отзывчивой. При нормальном
//! кадре дроссель инертен. [`FootstepThrottle`] — жёсткий лимит 3 шага за
//! 200 мс, не зависящий от частоты кадров.
//!
//! Не подключено (следует за `scene`/`AmbienceDriver`): ambient beds
//! (`0x2EA`/`0x2EB`, 11x11 сетка вокруг слушателя), отложенные события
//! (`SoundEventFlag.DEFERRED`) и `ONE_SHOT_ATMOS`. Эксклюзивные события уже
//! реализованы в `ok-render::game_sound` (`exclusive`).

/// Частые события, которые режет [`SoundThrottle`]; все ниже `0x400`.
pub const THROTTLED_EVENTS: [u32; 29] = [
    0xE5, 0x314, 0x332, 0x315, 0x333, 0x331, 0x337, 0x338, 0x147, 0x33F, 0xDC, 0x150, 0xD6, 0xDB,
    0x114, 0x1BB, 0x1BC, 0xD7, 0xD8, 0x334, 0x109, 0xF1, 0xF4, 0x110, 0xCB, 0xCC, 0xCA, 0xD0,
    0x30F,
];

/// Сколько тиков событие молчит после пропуска; значения чередуются.
const ROT: [u8; 17] = [4, 1, 5, 2, 6, 3, 1, 3, 5, 4, 2, 4, 5, 2, 6, 2, 1];

/// Кадры короче — нормальные, до [`HEAVY_FRAME_MS`] — медленные, дальше —
/// очень медленные.
const SLOW_FRAME_MS: u64 = 300;
const HEAVY_FRAME_MS: u64 = 500;
/// Размер таблицы счётчиков (все id событий ниже `0x400`).
const COUNTER_LEN: usize = 0x400;

/// Порт `SoundThrottle`.
#[derive(Debug, Clone)]
pub struct SoundThrottle {
    counter: [u8; COUNTER_LEN],
    last_tick_ms: u64,
    reference_established: bool,
    load_level: u8,
    rotation: usize,
    enabled: bool,
}

impl Default for SoundThrottle {
    fn default() -> Self {
        Self::new()
    }
}

impl SoundThrottle {
    pub fn new() -> Self {
        let mut throttle = Self {
            counter: [0; COUNTER_LEN],
            last_tick_ms: 0,
            reference_established: false,
            load_level: 0,
            rotation: 0,
            enabled: true,
        };
        throttle.clear();
        throttle
    }

    /// `SoundThrottle.isThrottled`.
    pub fn is_throttled(event_id: u32) -> bool {
        THROTTLED_EVENTS.contains(&event_id)
    }

    /// Дроссель можно выключить, например вокруг проигрывания речи.
    pub fn set_enabled(&mut self, enabled: bool) {
        self.enabled = enabled;
    }

    pub fn is_enabled(&self) -> bool {
        self.enabled
    }

    /// Раз за игровой такт: уровень нагрузки по длительности такта и старение
    /// счётчиков.
    pub fn tick(&mut self, now_ms: u64) {
        if !self.reference_established {
            self.reference_established = true;
            self.last_tick_ms = now_ms;
            self.load_level = 0;
            return;
        }
        let elapsed = now_ms.saturating_sub(self.last_tick_ms);
        self.last_tick_ms = now_ms;
        self.load_level = if elapsed < SLOW_FRAME_MS {
            0
        } else if elapsed < HEAVY_FRAME_MS {
            1
        } else {
            2
        };
        for event in THROTTLED_EVENTS {
            let counter = &mut self.counter[event as usize];
            if *counter > 1 {
                *counter -= 1;
            }
        }
    }

    /// `true`, если запрос можно играть.
    pub fn allow(&mut self, event_id: u32) -> bool {
        let index = event_id as usize;
        if !self.enabled || self.load_level == 0 || index >= COUNTER_LEN || self.counter[index] == 0
        {
            return true;
        }
        if self.load_level == 2 || self.counter[index] > 1 {
            return false;
        }
        self.rotation = (self.rotation + 1) % ROT.len();
        self.counter[index] = 1 + ROT[self.rotation];
        true
    }

    /// `SoundThrottle.clear`.
    pub fn clear(&mut self) {
        self.counter = [0; COUNTER_LEN];
        for event in THROTTLED_EVENTS {
            self.counter[event as usize] = 1;
        }
        self.last_tick_ms = 0;
        self.reference_established = false;
        self.load_level = 0;
        self.rotation = 0;
    }
}

/// `FootstepSounds.WINDOW_MS`: окно бюджета шагов.
pub const FOOTSTEP_WINDOW_MS: u64 = 200;
/// `FootstepSounds.MAX_STEPS_PER_WINDOW`.
pub const MAX_FOOTSTEPS_PER_WINDOW: u32 = 3;

/// Общий бюджет шагов: толпа существ не должна затопить движок.
///
/// Порт `FootstepSounds.tryAcquire`; вызовы из разных существ делят одно окно.
#[derive(Debug, Clone, Default)]
pub struct FootstepThrottle {
    window_start: u64,
    window_steps: u32,
}

impl FootstepThrottle {
    /// `true`, если шаг в пределах бюджета текущего окна.
    pub fn try_acquire(&mut self, now_ms: u64) -> bool {
        if now_ms.saturating_sub(self.window_start) >= FOOTSTEP_WINDOW_MS {
            self.window_start = now_ms;
            self.window_steps = 0;
        }
        if self.window_steps >= MAX_FOOTSTEPS_PER_WINDOW {
            return false;
        }
        self.window_steps += 1;
        true
    }

    pub fn reset(&mut self) {
        self.window_start = 0;
        self.window_steps = 0;
    }
}

/// Какой шаг (`FootstepSounds.STEP_A`/`STEP_B`) играть; в воде шаг
/// заменяется всплеском (`WADING_A`/`WADING_B`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Footstep {
    A,
    B,
}

impl Footstep {
    /// `FootstepSounds.STEP_A`.
    pub const STEP_A: u32 = 0x314;
    /// `FootstepSounds.STEP_B`.
    pub const STEP_B: u32 = 0x315;
    /// `FootstepSounds.WADING_A`.
    pub const WADING_A: u32 = 0x337;
    /// `FootstepSounds.WADING_B`.
    pub const WADING_B: u32 = 0x338;

    pub fn event(self) -> u32 {
        match self {
            Footstep::A => Self::STEP_A,
            Footstep::B => Self::STEP_B,
        }
    }

    /// `FootstepSounds.getEvent(step, inWater)`: событие шага, в воде —
    /// всплеск.
    pub fn event_in_water(self, in_water: bool) -> u32 {
        if !in_water {
            return self.event();
        }
        match self {
            Footstep::A => Self::WADING_A,
            Footstep::B => Self::WADING_B,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn footstep_budget_is_three_per_window() {
        let mut throttle = FootstepThrottle::default();
        assert!(throttle.try_acquire(1_000));
        assert!(throttle.try_acquire(1_000));
        assert!(throttle.try_acquire(1_000));
        assert!(!throttle.try_acquire(1_000));
        // Окно ещё не истекло.
        assert!(!throttle.try_acquire(1_199));
        // Новое окно через 200 мс снова даёт три шага.
        assert!(throttle.try_acquire(1_200));
        assert!(throttle.try_acquire(1_200));
        assert!(throttle.try_acquire(1_200));
        assert!(!throttle.try_acquire(1_200));
    }

    #[test]
    fn footstep_reset_opens_the_window() {
        let mut throttle = FootstepThrottle::default();
        for _ in 0..MAX_FOOTSTEPS_PER_WINDOW {
            assert!(throttle.try_acquire(50));
        }
        assert!(!throttle.try_acquire(50));
        throttle.reset();
        assert!(throttle.try_acquire(50));
    }

    #[test]
    fn sound_throttle_knows_its_events() {
        assert!(SoundThrottle::is_throttled(0xE5));
        assert!(SoundThrottle::is_throttled(0x30F));
        assert!(SoundThrottle::is_throttled(Footstep::STEP_A));
        assert!(!SoundThrottle::is_throttled(0x1C5));
    }

    #[test]
    fn sound_throttle_is_inert_at_normal_frame_rates() {
        let mut throttle = SoundThrottle::new();
        throttle.tick(0);
        throttle.tick(20);
        for _ in 0..100 {
            assert!(throttle.allow(0xE5));
        }
    }

    #[test]
    fn sound_throttle_drops_most_requests_of_a_slow_frame() {
        let mut throttle = SoundThrottle::new();
        throttle.tick(0);
        throttle.tick(400);
        let allowed = (0..100).filter(|_| throttle.allow(0xE5)).count();
        assert!(allowed > 0, "первый запрос медленного кадра должен пройти");
        assert!(allowed < 20, "медленный кадр должен резать большинство");
    }

    #[test]
    fn sound_throttle_drops_everything_of_a_very_slow_frame() {
        let mut throttle = SoundThrottle::new();
        throttle.tick(0);
        throttle.tick(900);
        for _ in 0..100 {
            assert!(!throttle.allow(0xE5));
        }
    }

    #[test]
    fn sound_throttle_recovers_on_the_next_normal_tick() {
        let mut throttle = SoundThrottle::new();
        throttle.tick(0);
        throttle.tick(900);
        assert!(!throttle.allow(0xE5));
        throttle.tick(1900);
        throttle.tick(1920);
        assert!(throttle.allow(0xE5));
    }

    #[test]
    fn sound_throttle_never_throttles_when_disabled() {
        let mut throttle = SoundThrottle::new();
        throttle.set_enabled(false);
        throttle.tick(0);
        throttle.tick(900);
        for _ in 0..100 {
            assert!(throttle.allow(0xE5));
        }
    }
}
