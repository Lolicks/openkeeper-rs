//! Такты уже подключённых систем уровня. Общие для окна игры и офлайн-прогона.

use std::time::Duration;

use ok_assets::kwd::KwdFile;

use crate::{navigation::JavaRandom, tile_selection::TileSelection, World};

const STEERING_HZ: u16 = 60;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LevelPhase {
    Logic(u64),
    Steering,
}

struct Clock {
    logic_hz: u16,
    logic: u64,
    steering: u64,
}

impl Clock {
    fn next(&self) -> LevelPhase {
        // Тики начинаются с t=0. На общей границе логика видит состояние
        // от предыдущего шага руления и ставит задания для следующего.
        if u128::from(self.logic) * u128::from(STEERING_HZ)
            <= u128::from(self.steering) * u128::from(self.logic_hz)
        {
            LevelPhase::Logic(self.logic + 1)
        } else {
            LevelPhase::Steering
        }
    }

    fn due(&self, elapsed: Duration) -> bool {
        let (completed, rate) = match self.next() {
            LevelPhase::Logic(_) => (self.logic, self.logic_hz),
            LevelPhase::Steering => (self.steering, STEERING_HZ),
        };
        u128::from(completed) * 1_000_000_000 < elapsed.as_nanos() * u128::from(rate)
    }

    fn step(&mut self) -> LevelPhase {
        let phase = self.next();
        match phase {
            LevelPhase::Logic(tick) => self.logic = tick,
            LevelPhase::Steering => self.steering += 1,
        }
        phase
    }
}

pub struct LevelSimulation {
    clock: Clock,
    room_rng: JavaRandom,
    tile_orders: Vec<TileSelection>,
    research_only: bool,
    /// Тикать ли `CreatureFallSystem`. Java-прогоны, записавшие эталонные
    /// трассы без этой системы (например, `MoodParityTest`), отключают её,
    /// иначе уход через портал удаляет существо и сдвигает индексы.
    falls: bool,
}

impl LevelSimulation {
    pub fn new(world: &World, room_seed: i64) -> Self {
        Self {
            clock: Clock {
                logic_hz: world.logic_ticks_per_second(),
                logic: 0,
                steering: 0,
            },
            room_rng: JavaRandom::new(room_seed),
            tile_orders: Vec::new(),
            research_only: false,
            falls: true,
        }
    }

    /// Для сверки с Java-прогоном, который тикает только исследователей.
    pub fn research_only(world: &World, seed: i64) -> Self {
        Self { research_only: true, ..Self::new(world, seed) }
    }

    /// Для сверки с Java-прогоном, который не тикал `CreatureFallSystem`.
    pub fn without_falls(world: &World, seed: i64) -> Self {
        Self { falls: false, ..Self::new(world, seed) }
    }

    /// Как `GameServerState.onSelectTiles`: применить действие перед логикой,
    /// не менять карту из обработчика мыши.
    pub fn queue_tile_selection(&mut self, order: TileSelection) {
        self.tile_orders.push(order);
    }

    fn step(&mut self, world: &mut World, kwd: &KwdFile) -> LevelPhase {
        let phase = self.clock.step();
        match phase {
            LevelPhase::Logic(tick) => {
                for order in self.tile_orders.drain(..) {
                    world.select_tiles(kwd, order);
                }
                let hz = f64::from(self.clock.logic_hz);
                let time = tick as f64 / hz;
                let tpf = (1.0 / hz) as f32;
                if self.research_only {
                    world.tick_research_logic(kwd, time, tpf, &mut self.room_rng);
                } else {
                    world.tick_level_logic(kwd, time, tpf, &mut self.room_rng);
                }
            }
            LevelPhase::Steering => {
                let tpf = 1.0 / f32::from(STEERING_HZ);
                if self.falls {
                    world.tick_creature_fall(kwd, tpf);
                }
                world.tick_creature_steering(kwd, tpf);
                world.tick_chicken_steering(kwd, tpf);
            }
        }
        phase
    }

    /// Обновляет мир до абсолютного времени уровня, не завися от частей,
    /// которыми время поступило от рендера. Обработчик видит конец такта логики.
    pub fn advance_to(
        &mut self,
        world: &mut World,
        kwd: &KwdFile,
        elapsed: Duration,
        mut after_logic: impl FnMut(u64, &World),
    ) {
        while self.clock.due(elapsed) {
            if let LevelPhase::Logic(tick) = self.step(world, kwd) {
                after_logic(tick, world);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn logic_precedes_steering_at_shared_boundary() {
        let mut clock = Clock {
            logic_hz: 25,
            logic: 0,
            steering: 0,
        };
        use LevelPhase::{Logic, Steering};
        assert_eq!(
            (0..8).map(|_| clock.step()).collect::<Vec<_>>(),
            [
                Logic(1),
                Steering,
                Steering,
                Steering,
                Logic(2),
                Steering,
                Steering,
                Logic(3)
            ],
        );
    }

    #[test]
    fn rates_are_independent_of_frame_times() {
        for logic_hz in [20, 25, 30, 60, 120] {
            let mut clock = Clock {
                logic_hz,
                logic: 0,
                steering: 0,
            };
            for elapsed in [0, 22, 100, 145, 315, 517, 950, 1_000, 5_000] {
                while clock.due(Duration::from_millis(elapsed)) {
                    clock.step();
                }
                assert_eq!(clock.logic, (elapsed * u64::from(logic_hz)).div_ceil(1000));
                assert_eq!(
                    clock.steering,
                    (elapsed * u64::from(STEERING_HZ)).div_ceil(1000)
                );
            }
        }
    }
}
