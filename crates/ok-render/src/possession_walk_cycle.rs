//! Порт `PossessionWalkCycle`: покачивание головы и крен камеры при
//! вселении. Чистая функция времени ходьбы; часы идут, только пока существо
//! движется (у летающих — всегда, они парят).
//!
//! Оригинал: Copyright (C) 2014-2026 OpenKeeper, GPL-3.0-or-later.

/// `BASE_HZ`: циклов походки в секунду на единицу масштаба.
const BASE_HZ: f32 = 0.3125;
/// `BOB_FREQUENCY_MULTIPLIER`: покачивание вдвое чаще качания (раз на шаг).
const BOB_FREQUENCY_MULTIPLIER: f32 = 2.0;
/// `ROLL_DEG_PER_WADDLE`: крен переваливания в градусах при масштабе 1.
const ROLL_DEG_PER_WADDLE: f32 = 2.8;
/// `BOB_HEIGHT_PER_OSCILLATE`: высота покачивания в тайлах при масштабе 1.
const BOB_HEIGHT_PER_OSCILLATE: f32 = 0.125;
/// `BACKWARD_BOB_FACTOR`: покачивание при движении назад.
const BACKWARD_BOB_FACTOR: f32 = 0.5;
/// `TURN_ROLL_MAX_DEG`: предел крена от поворота.
const TURN_ROLL_MAX_DEG: f32 = 11.25;
/// `TURN_ROLL_DECAY_HALF_LIFE`: крен поворота гаснет вдвое за 1/30 с.
const TURN_ROLL_DECAY_HALF_LIFE: f32 = 1.0 / 30.0;
/// `FastMath.TWO_PI` от float-PI.
const TWO_PI: f32 = 2.0 * std::f32::consts::PI;

/// Порт `PossessionWalkCycle`.
#[derive(Debug, Clone, Copy)]
pub struct PossessionWalkCycle {
    walk_cycle_scale: f32,
    waddle_scale: f32,
    oscillate_scale: f32,
    flying: bool,
    rolls_when_turning: bool,
    time: f32,
    turn_roll: f32,
}

impl PossessionWalkCycle {
    pub fn new(
        walk_cycle_scale: f32,
        waddle_scale: f32,
        oscillate_scale: f32,
        flying: bool,
        rolls_when_turning: bool,
    ) -> Self {
        Self {
            walk_cycle_scale,
            waddle_scale,
            oscillate_scale,
            flying,
            rolls_when_turning,
            time: 0.0,
            turn_roll: 0.0,
        }
    }

    /// `update(tpf, moving)`: часы ходьбы и затухание крена поворота.
    pub fn update(&mut self, tpf: f32, moving: bool) {
        if moving || self.flying {
            self.time += tpf;
        } else {
            self.time = 0.0;
        }
        self.turn_roll *= 0.5f32.powf(tpf / TURN_ROLL_DECAY_HALF_LIFE);
    }

    /// `addTurnRoll`: добавка крена при повороте (только для существ,
    /// камера которых кренится на повороте).
    pub fn add_turn_roll(&mut self, degrees: f32) {
        if self.rolls_when_turning {
            self.turn_roll = (self.turn_roll + degrees).clamp(-TURN_ROLL_MAX_DEG, TURN_ROLL_MAX_DEG);
        }
    }

    /// `getSwayPhase`: фаза качания в радианах.
    pub fn sway_phase(&self) -> f32 {
        TWO_PI * BASE_HZ * self.walk_cycle_scale * self.time
    }

    /// `getSway`: качание -1..1.
    pub fn sway(&self) -> f32 {
        self.sway_phase().sin()
    }

    /// `getRollDegrees`: крен камеры в градусах (качание + поворот).
    pub fn roll_degrees(&self) -> f32 {
        let walk_roll = if self.flying {
            0.0
        } else {
            self.sway() * self.waddle_scale * ROLL_DEG_PER_WADDLE
        };
        walk_roll + self.turn_roll
    }

    /// `getBobHeight`: вертикальное смещение от высоты глаз в тайлах.
    pub fn bob_height(&self, moving_backward: bool) -> f32 {
        let bob = (self.sway_phase() * BOB_FREQUENCY_MULTIPLIER).sin()
            * self.oscillate_scale
            * BOB_HEIGHT_PER_OSCILLATE;
        if moving_backward {
            bob * BACKWARD_BOB_FACTOR
        } else {
            bob
        }
    }

    /// `reset`.
    pub fn reset(&mut self) {
        self.time = 0.0;
        self.turn_roll = 0.0;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Стоя на месте цикл сбрасывается (у летающих часы идут всегда).
    #[test]
    fn standing_resets_unless_flying() {
        let mut walk = PossessionWalkCycle::new(1.0, 1.0, 1.0, false, false);
        walk.update(0.5, true);
        assert!(walk.time > 0.0);
        walk.update(0.1, false);
        assert_eq!(walk.time, 0.0);

        let mut flyer = PossessionWalkCycle::new(1.0, 1.0, 1.0, true, false);
        flyer.update(0.5, false);
        assert!(flyer.time > 0.0);
        // Летающий не кренится от качания.
        assert_eq!(flyer.roll_degrees(), 0.0);
    }

    /// Крен поворота ограничен и затухает вдвое за 1/30 с.
    #[test]
    fn turn_roll_is_clamped_and_decays() {
        let mut walk = PossessionWalkCycle::new(1.0, 0.0, 0.0, true, true);
        walk.add_turn_roll(100.0);
        assert_eq!(walk.turn_roll, TURN_ROLL_MAX_DEG);
        walk.update(TURN_ROLL_DECAY_HALF_LIFE, true);
        assert!((walk.turn_roll - TURN_ROLL_MAX_DEG / 2.0).abs() < 1e-4);
        // Без флага крен не добавляется.
        let mut still = PossessionWalkCycle::new(1.0, 0.0, 0.0, true, false);
        still.add_turn_roll(5.0);
        assert_eq!(still.turn_roll, 0.0);
    }

    /// Покачивание назад вдвое меньше, фаза не зависит от скорости.
    #[test]
    fn bob_halves_moving_backward() {
        let mut walk = PossessionWalkCycle::new(1.0, 1.0, 1.0, false, false);
        walk.update(0.4, true);
        let forward = walk.bob_height(false);
        let backward = walk.bob_height(true);
        assert!((backward - forward * BACKWARD_BOB_FACTOR).abs() < 1e-6);
    }
}
