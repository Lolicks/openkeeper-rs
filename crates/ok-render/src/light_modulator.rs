//! Порт `Modulator` и мерцания `LightSource`/`LightModulators`: временная
//! поправка цвета источника света (пульсация портала, затухание/вспышка,
//! случайное мерцание факелов).
//!
//! Оригинал: Copyright (C) 2014-2026 OpenKeeper, GPL-3.0-or-later.

use ok_game::navigation::JavaRandom;

/// `LightConstants.MAX_COLOUR`.
pub const MAX_COLOUR: i32 = 511;
/// `LightConstants.COLOUR_SCALE`: делитель целых каналов при выводе цвета.
pub const COLOUR_SCALE: f32 = 255.0;
/// `LightConstants.SIMULATION_TICKS_PER_SECOND`.
pub const SIMULATION_TICKS_PER_SECOND: f32 = 30.0;
/// `LightConstants.FLICKER_HZ`.
pub const FLICKER_HZ: f32 = 10.0;
/// `LightConstants.FLICKER_STEP`.
pub const FLICKER_STEP: f32 = 0.15;
/// `LightConstants.FLICKER_MIN`/`FLICKER_MAX`.
pub const FLICKER_MIN: f32 = 0.75;
pub const FLICKER_MAX: f32 = 1.25;

const PULSE_STEP: i32 = 10;
const PULSE_MIN_PHASE: i32 = 10;
const PULSE_MAX_PHASE: i32 = 250;
const PULSE_PHASE_RANGE: i32 = 256;

/// `Modulator.Type`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ModulatorType {
    #[default]
    None,
    Pulse,
    FadeIn,
    FadeOut,
    Flash,
}

/// Порт `Modulator`: множитель/замена цвета источника.
#[derive(Debug, Clone, Default)]
pub struct Modulator {
    kind: ModulatorType,
    duration: i32,
    counter: i32,
    phase: i32,
    rising: bool,
    pulse_period_ticks: i32,
    pulse_elapsed_seconds: f32,
    pulse_dip_ticks: i32,
    pulse_minimum_scale: i32,
}

impl Modulator {
    /// Новый модулятор без эффекта (`phase = PULSE_MIN_PHASE`).
    pub fn new() -> Self {
        Self {
            kind: ModulatorType::None,
            duration: 0,
            counter: 0,
            phase: PULSE_MIN_PHASE,
            rising: true,
            pulse_period_ticks: 0,
            pulse_elapsed_seconds: 0.0,
            pulse_dip_ticks: 0,
            pulse_minimum_scale: 0,
        }
    }

    pub fn kind(&self) -> ModulatorType {
        self.kind
    }

    /// `pulse()`: бесконечная пульсация яркости.
    pub fn pulse(&mut self) {
        self.kind = ModulatorType::Pulse;
        self.pulse_period_ticks = 0;
        self.phase = PULSE_MIN_PHASE;
        self.rising = true;
    }

    /// `pulse(periodTicks, dipTicks, minimumBrightness)`: ровный свет, затем
    /// короткое затухание и восстановление в конце периода.
    pub fn pulse_timed(&mut self, period_ticks: i32, dip_ticks: i32, minimum_brightness: f32) {
        self.kind = ModulatorType::Pulse;
        self.pulse_period_ticks = period_ticks.max(2);
        self.pulse_elapsed_seconds = 0.0;
        self.pulse_dip_ticks = dip_ticks.clamp(2, self.pulse_period_ticks);
        self.pulse_minimum_scale =
            (minimum_brightness.clamp(0.0, 1.0) * PULSE_PHASE_RANGE as f32).round() as i32;
    }

    pub fn fade_in(&mut self, ticks: i32) {
        self.kind = ModulatorType::FadeIn;
        self.duration = ticks.max(0);
        self.counter = 0;
    }

    pub fn fade_out(&mut self, ticks: i32) {
        self.kind = ModulatorType::FadeOut;
        self.duration = ticks.max(0);
        self.counter = self.duration;
    }

    /// `flash(ticks)`: в течение `ticks / 2` вверх, затем вниз.
    pub fn flash(&mut self, ticks: i32) {
        self.kind = ModulatorType::Flash;
        self.duration = (ticks / 2).max(0);
        self.counter = 0;
    }

    /// `apply(base, out)`: один такт симуляции, цвет `[r, g, b]`.
    pub fn apply(&mut self, base: [i32; 3], out: &mut [i32; 3]) {
        match self.kind {
            ModulatorType::Pulse => self.apply_pulse(base, out),
            ModulatorType::FadeIn | ModulatorType::Flash => self.apply_fade_in(base, out),
            ModulatorType::FadeOut => self.apply_fade_out(base, out),
            ModulatorType::None => *out = base,
        }
    }

    /// `updatePresentation(tpf)`: пульсация с заданным периодом идёт по
    /// времени кадра, независимо от тактов.
    pub fn update_presentation(&mut self, tpf: f32, base: [i32; 3], out: &mut [i32; 3]) {
        if self.kind != ModulatorType::Pulse || self.pulse_period_ticks <= 0 {
            return;
        }
        let period = self.pulse_period_ticks as f32 / SIMULATION_TICKS_PER_SECOND;
        let dip = self.pulse_dip_ticks as f32 / SIMULATION_TICKS_PER_SECOND;
        self.pulse_elapsed_seconds = (self.pulse_elapsed_seconds + tpf) % period;
        let progress = (self.pulse_elapsed_seconds - (period - dip)).max(0.0) / dip;
        let amount = (1.0 - (2.0 * std::f32::consts::PI * progress).cos()) * 0.5;
        let scale =
            1.0 - (1.0 - self.pulse_minimum_scale as f32 / PULSE_PHASE_RANGE as f32) * amount;
        for (i, value) in out.iter_mut().enumerate() {
            *value = (base[i] as f32 * scale).round() as i32;
        }
    }

    fn apply_pulse(&mut self, base: [i32; 3], out: &mut [i32; 3]) {
        if self.pulse_period_ticks > 0 {
            return;
        }
        // Пульсация только усиливает базовый цвет (до ~двух раз).
        let scale = PULSE_PHASE_RANGE + self.phase;
        for (i, value) in out.iter_mut().enumerate() {
            *value = (base[i] * scale / PULSE_PHASE_RANGE).min(MAX_COLOUR);
        }
        // Отражение от границ вместо зажима: ровный 48-тактовый период.
        let mut raw = self.phase + if self.rising { PULSE_STEP } else { -PULSE_STEP };
        if raw > PULSE_MAX_PHASE {
            raw = PULSE_MAX_PHASE - (raw - PULSE_MAX_PHASE);
            self.rising = false;
        } else if raw < PULSE_MIN_PHASE {
            raw = PULSE_MIN_PHASE + (PULSE_MIN_PHASE - raw);
            self.rising = true;
        }
        self.phase = raw;
    }

    fn apply_fade_in(&mut self, base: [i32; 3], out: &mut [i32; 3]) {
        if self.duration <= 0 {
            *out = base;
            self.kind = ModulatorType::None;
            return;
        }
        self.scale_colour(base, out);
        if self.counter < self.duration {
            self.counter += 1;
        } else if self.kind == ModulatorType::Flash {
            self.kind = ModulatorType::FadeOut;
            self.counter = self.duration;
        } else {
            self.kind = ModulatorType::None;
        }
    }

    fn apply_fade_out(&mut self, base: [i32; 3], out: &mut [i32; 3]) {
        if self.duration <= 0 {
            *out = [0; 3];
            self.kind = ModulatorType::None;
            return;
        }
        self.scale_colour(base, out);
        if self.counter > 0 {
            self.counter -= 1;
        } else {
            self.kind = ModulatorType::None;
        }
    }

    fn scale_colour(&self, base: [i32; 3], out: &mut [i32; 3]) {
        for (i, value) in out.iter_mut().enumerate() {
            *value = base[i] * self.counter / self.duration;
        }
    }
}

/// Живое состояние источника (`LightSource` в Java): базовый и текущий цвет,
/// модулятор и мерцание. Цвет хранится здесь, а не в `Modulator`, как в
/// оригинале: `LightSource.colour` обновляют и `tick()`, и
/// `updatePresentation(tpf)`.
#[derive(Debug, Default)]
pub struct LightSourceState {
    base_colour: [i32; 3],
    colour: [i32; 3],
    modulator: Modulator,
    flicker: Flicker,
}

impl LightSourceState {
    /// Источник с базовым цветом `base` (целые каналы) и возможностью
    /// мерцать.
    pub fn new(base: [i32; 3], flicker_capable: bool) -> Self {
        Self {
            base_colour: base,
            colour: base,
            modulator: Modulator::new(),
            flicker: Flicker::new(flicker_capable),
        }
    }

    /// `setBaseColour`: переписать базовый цвет; без активного модулятора
    /// текущий цвет меняется сразу.
    pub fn set_base_colour(&mut self, base: [i32; 3]) {
        self.base_colour = base;
        if self.modulator.kind() == ModulatorType::None {
            self.colour = base;
        }
    }

    pub fn modulator_mut(&mut self) -> &mut Modulator {
        &mut self.modulator
    }

    /// `applyCheapLighting`.
    pub fn apply_cheap_lighting(&mut self, cheap: bool) {
        self.flicker.apply_cheap_lighting(cheap);
    }

    /// `getEffectiveIntensity`: множитель мерцания (1.0, если не мерцает).
    pub fn flicker_scale(&self) -> f32 {
        self.flicker.scale()
    }

    /// `flickerStep(random)`.
    pub fn flicker_step(&mut self, random: &mut JavaRandom) {
        self.flicker.step(random);
    }

    /// `tick()`: один такт симуляции, `modulator.apply(baseColour, colour)`.
    pub fn tick(&mut self) {
        self.modulator.apply(self.base_colour, &mut self.colour);
    }

    /// `updatePresentation(tpf)`: пульсация по времени кадра.
    pub fn update_presentation(&mut self, tpf: f32) {
        self.modulator
            .update_presentation(tpf, self.base_colour, &mut self.colour);
    }

    /// Текущий цвет в единицах 0..1 (`getRed()/getGreen()/getBlue()`, делённые
    /// на `COLOUR_SCALE`).
    pub fn colour(&self) -> [f32; 3] {
        [
            self.colour[0] as f32 / COLOUR_SCALE,
            self.colour[1] as f32 / COLOUR_SCALE,
            self.colour[2] as f32 / COLOUR_SCALE,
        ]
    }
}

/// Мерцание источника (`LightSource.flickerScale`): случайное блуждание
/// множителя интенсивности на часах `FLICKER_HZ`.
#[derive(Debug)]
pub struct Flicker {
    capable: bool,
    flickers: bool,
    scale: f32,
}

impl Default for Flicker {
    fn default() -> Self {
        Self {
            capable: false,
            flickers: false,
            scale: 1.0,
        }
    }
}

impl Flicker {
    pub fn new(capable: bool) -> Self {
        Self {
            capable,
            flickers: capable,
            scale: 1.0,
        }
    }

    /// `applyCheapLighting`: дешёвое освещение выключает мерцание.
    pub fn apply_cheap_lighting(&mut self, cheap: bool) {
        self.flickers = self.capable && !cheap;
    }

    pub fn is_flickering(&self) -> bool {
        self.flickers
    }

    /// Множитель интенсивности (`getEffectiveIntensity`).
    pub fn scale(&self) -> f32 {
        self.scale
    }

    /// `flickerStep(random)`: один шаг случайного блуждания. Поток
    /// случайности общий для всех источников (`LightModulators.random`),
    /// поэтому он передаётся снаружи.
    pub fn step(&mut self, random: &mut JavaRandom) {
        if !self.flickers {
            return;
        }
        self.scale += (random.next_float() * 2.0 - 1.0) * FLICKER_STEP;
        self.scale = self.scale.clamp(FLICKER_MIN, FLICKER_MAX);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Пульсация усиливает цвет и за 48 тактов возвращается к началу
    /// (на нижней границе направление только что сменилось на рост).
    #[test]
    fn pulse_brightens_then_returns() {
        let mut modulator = Modulator::new();
        modulator.pulse();
        let mut out = [0; 3];
        modulator.apply([100, 100, 100], &mut out);
        assert!(out[0] > 100);
        assert!(out[0] <= MAX_COLOUR);
        // Всего 48 тактов: после них фаза снова 10.
        for _ in 0..47 {
            modulator.apply([100, 100, 100], &mut out);
        }
        assert_eq!(modulator.phase, PULSE_MIN_PHASE);
        // Отражение от нижней границы уже переключило направление вверх.
        assert!(!modulator.rising || modulator.phase == PULSE_MIN_PHASE);
        let before = modulator.phase;
        modulator.apply([100, 100, 100], &mut out);
        assert_eq!(modulator.phase, before + PULSE_STEP);
    }

    /// Таймерная пульсация держит полный цвет и в конце периода кратко
    /// затемняется; текущий цвет источника читается из `LightSourceState`.
    #[test]
    fn timed_pulse_dims_at_the_end_of_the_period() {
        let mut source = LightSourceState::new([200, 100, 50], false);
        // Период 30 тактов = 1 с, затухание 6 тактов = 0.2 с, минимум 0.5.
        source.modulator_mut().pulse_timed(30, 6, 0.5);
        // Середина периода: полная яркость.
        source.update_presentation(0.4);
        assert_eq!(source.colour(), [200.0 / 255.0, 100.0 / 255.0, 50.0 / 255.0]);
        // Половина затухания: ровно половина яркости.
        source.update_presentation(0.5);
        assert_eq!(source.colour(), [100.0 / 255.0, 50.0 / 255.0, 25.0 / 255.0]);
        // Конец затухания: снова полная яркость.
        source.update_presentation(0.1);
        assert_eq!(source.colour(), [200.0 / 255.0, 100.0 / 255.0, 50.0 / 255.0]);
    }

    /// Затухание идёт от полного цвета к нулю и снимается; после снятия
    /// цвет снова базовый.
    #[test]
    fn fade_out_ends_at_zero() {
        let mut modulator = Modulator::new();
        modulator.fade_out(4);
        let mut out = [0; 3];
        modulator.apply([100, 100, 100], &mut out);
        assert_eq!(out, [100, 100, 100]);
        for _ in 0..4 {
            modulator.apply([100, 100, 100], &mut out);
        }
        assert_eq!(out, [0, 0, 0]);
        modulator.apply([100, 100, 100], &mut out);
        assert_eq!(modulator.kind(), ModulatorType::None);
        assert_eq!(out, [100, 100, 100]);
    }

    /// Мерцание ограничено пределами, дешёвое освещение его гасит.
    #[test]
    fn flicker_is_bounded_and_cheap_lighting_stops_it() {
        let mut random = JavaRandom::new(0);
        let mut flicker = Flicker::new(true);
        assert!(flicker.is_flickering());
        for _ in 0..1000 {
            flicker.step(&mut random);
            assert!((FLICKER_MIN..=FLICKER_MAX).contains(&flicker.scale()));
        }
        flicker.apply_cheap_lighting(true);
        assert!(!flicker.is_flickering());
        let frozen = flicker.scale();
        flicker.step(&mut random);
        assert_eq!(flicker.scale(), frozen);
    }
}
