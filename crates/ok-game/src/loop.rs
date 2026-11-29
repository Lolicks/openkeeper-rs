//! Порт `GameLoopManager`, `GameLogicManager`, `GameLoop`
//! (`toniarts.openkeeper.game.state.loop`, `utils.GameLoop`).
//!
//! Три независимых потока-цикла с точным планированием сна:
//! Logic (1_000_000_000 / ticksPerSec), Animation (60 FPS), Steering (60 FPS).
//! Порядок систем существенен и сохранён 1:1 с оригинала.
//!
//! Оригинал: Copyright (C) 2014-2015 OpenKeeper, GPL-3.0-or-later.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

/// Порт `IGameLogicUpdatable`.
pub trait GameLogicUpdatable: Send {
    /// Вызывается при старте цикла.
    fn start(&mut self) {}
    /// Вызывается при остановке цикла.
    fn stop(&mut self) {}
    /// Тик логики. tpf — доля секунды с прошлого тика.
    fn process_tick(&mut self, tpf: f32);
}

/// Порт `GameLogicManager`: диспетчер упорядоченных систем.
///
/// Действия игроков из рендер/сетевого потока попадают в очередь
/// `enqueue_action` и выполняются в начале следующего тика.
pub struct GameLogicManager {
    systems: Vec<Box<dyn GameLogicUpdatable>>,
    queue: crossbeam_queue::SegQueue<Box<dyn FnOnce() + Send>>,
}

impl GameLogicManager {
    pub fn new(systems: Vec<Box<dyn GameLogicUpdatable>>) -> Self {
        Self {
            systems,
            queue: crossbeam_queue::SegQueue::new(),
        }
    }

    pub fn enqueue_action(&self, action: Box<dyn FnOnce() + Send>) {
        self.queue.push(action);
    }

    /// Порт `processTick(tpf)`: очередь действий, затем все системы по порядку.
    pub fn process_tick(&mut self, tpf: f32) {
        while let Some(action) = self.queue.pop() {
            action();
        }
        for system in &mut self.systems {
            system.process_tick(tpf);
        }
    }

    pub fn start(&mut self) {
        for system in &mut self.systems {
            system.start();
        }
    }

    pub fn stop(&mut self) {
        for system in &mut self.systems {
            system.stop();
        }
    }
}

/// Порт `GameLoop`: поток с точным планированием тиков (дроп кадров).
struct LoopRunner {
    /// Скорость обновления в наносекундах.
    update_rate_nanos: u64,
    name: String,
    paused: Arc<AtomicBool>,
    stopped: Arc<AtomicBool>,
    ticks: Arc<AtomicU64>,
    handle: Option<JoinHandle<()>>,
}

impl LoopRunner {
    fn new(
        update_rate_nanos: u64,
        name: &str,
        manager: Arc<std::sync::Mutex<GameLogicManager>>,
    ) -> Self {
        let paused = Arc::new(AtomicBool::new(false));
        let stopped = Arc::new(AtomicBool::new(false));
        let ticks = Arc::new(AtomicU64::new(0));
        let p2 = paused.clone();
        let s2 = stopped.clone();
        let t2 = ticks.clone();
        let n2 = name.to_string();
        let handle = std::thread::Builder::new()
            .name(format!("Game {name}"))
            .spawn(move || {
                let mut manager = match manager.lock() {
                    Ok(m) => m,
                    Err(_) => return,
                };
                manager.start();
                let mut last = Instant::now();
                let mut next = last + Duration::from_nanos(update_rate_nanos);
                while !s2.load(Ordering::Relaxed) {
                    let now = Instant::now();
                    if now < next {
                        // Точный сон до следующего тика
                        std::thread::sleep(next - now);
                        continue;
                    }
                    // Дроп кадров, если не успеваем (как в оригинале)
                    while next <= now {
                        next += Duration::from_nanos(update_rate_nanos);
                    }
                    let tpf = now.duration_since(last).as_secs_f32();
                    last = now;
                    if p2.load(Ordering::Relaxed) {
                        continue;
                    }
                    manager.process_tick(tpf);
                    t2.fetch_add(1, Ordering::Relaxed);
                }
                manager.stop();
                let _ = n2;
            })
            .expect("не удалось запустить поток GameLoop");

        LoopRunner {
            update_rate_nanos,
            name: name.to_string(),
            paused,
            stopped,
            ticks,
            handle: Some(handle),
        }
    }
}

impl Drop for LoopRunner {
    fn drop(&mut self) {
        self.stopped.store(true, Ordering::Relaxed);
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
    }
}

/// Публичный цикл: управление паузой/стопом и статистика тиков.
pub struct GameLoopHandle {
    paused: Arc<AtomicBool>,
    stopped: Arc<AtomicBool>,
    ticks: Arc<AtomicU64>,
    pub name: String,
    pub update_rate_nanos: u64,
}

impl GameLoopHandle {
    pub fn pause(&self) {
        self.paused.store(true, Ordering::Relaxed);
    }

    pub fn resume(&self) {
        self.paused.store(false, Ordering::Relaxed);
    }

    pub fn stop(&self) {
        self.stopped.store(true, Ordering::Relaxed);
    }

    pub fn tick_count(&self) -> u64 {
        self.ticks.load(Ordering::Relaxed)
    }
}

/// Порт `GameLoopManager`: три потока логики уровня.
pub struct GameLoopManager {
    pub logic: GameLoopHandle,
    pub animation: GameLoopHandle,
    pub steering: GameLoopHandle,
    _runners: Vec<LoopRunner>,
}

impl GameLoopManager {
    /// Порт конструктора: логика с тикрейтом уровня, анимация/стееринг — 60 FPS.
    ///
    /// `logic_systems` — упорядоченный список систем логики (порядок = оригинал).
    pub fn new(ticks_per_sec: u16, logic_systems: Vec<Box<dyn GameLogicUpdatable>>) -> Self {
        const INTERVAL_FPS_60: u64 = 16_666_667;

        let logic_rate = 1_000_000_000u64 / ticks_per_sec.max(1) as u64;

        let logic = Arc::new(std::sync::Mutex::new(GameLogicManager::new(logic_systems)));
        let animation = Arc::new(std::sync::Mutex::new(GameLogicManager::new(Vec::new())));
        let steering = Arc::new(std::sync::Mutex::new(GameLogicManager::new(Vec::new())));

        let r_logic = LoopRunner::new(logic_rate, "Logic", logic);
        let r_anim = LoopRunner::new(INTERVAL_FPS_60, "Animation", animation);
        let r_steer = LoopRunner::new(INTERVAL_FPS_60, "Steering", steering);

        let logic_handle = GameLoopHandle {
            paused: r_logic.paused.clone(),
            stopped: r_logic.stopped.clone(),
            ticks: r_logic.ticks.clone(),
            name: "Logic".into(),
            update_rate_nanos: logic_rate,
        };
        let anim_handle = GameLoopHandle {
            paused: r_anim.paused.clone(),
            stopped: r_anim.stopped.clone(),
            ticks: r_anim.ticks.clone(),
            name: "Animation".into(),
            update_rate_nanos: INTERVAL_FPS_60,
        };
        let steer_handle = GameLoopHandle {
            paused: r_steer.paused.clone(),
            stopped: r_steer.stopped.clone(),
            ticks: r_steer.ticks.clone(),
            name: "Steering".into(),
            update_rate_nanos: INTERVAL_FPS_60,
        };

        GameLoopManager {
            logic: logic_handle,
            animation: anim_handle,
            steering: steer_handle,
            _runners: vec![r_logic, r_anim, r_steer],
        }
    }

    pub fn pause(&self) {
        self.logic.pause();
        self.animation.pause();
        self.steering.pause();
    }

    pub fn resume(&self) {
        self.logic.resume();
        self.animation.resume();
        self.steering.resume();
    }

    /// Останов всех циклов (джойны в Drop).
    pub fn stop(&self) {
        self.logic.stop();
        self.animation.stop();
        self.steering.stop();
    }
}

/// Порядок систем логики оригинала (для документации и контрольного теста):
pub const LOGIC_SYSTEM_ORDER: &[&str] = &[
    "DecaySystem",
    "WoodenBridgeDecaySystem",
    "TremorSystem",
    "CreatureExperienceSystem",
    "CreatureSleepSystem",
    "CreatureMoodSystem",
    "CreatureDisturbanceSystem",
    "PayDaySystem",
    "SlapSystem",
    "TurncoatSystem",
    "HealthSystem",
    "InfernoSystem",
    "CreatureTorturingSystem",
    "PrisonOvercrowdingSystem",
    "KeeperDefeatSystem",
    "DeathSystem",
    "GraveyardSystem",
    "PlayerCreatureSystem",
    "PlayerSpellbookSystem",
    "PlayerManufactureSystem",
    "GameController",
    "KeeperAiSystem",
    "CreatureSpawnSystem",
    "ChickenSpawnSystem",
    "ManaCalculatorLogic",
    "PossessedSystem",
    "SummonedReaperSystem",
    "CallToArmsSystem",
    "CreatureAiSystem",
    "CasinoSystem",
    "ChickenAiSystem",
    "TrainingDummySystem",
    "CreatureViewSystem",
    "DoorViewSystem",
    "BattleSystem",
    "SpinSystem",
    "LooseObjectSystem",
    "HaulingSystem",
    "SpecialIdleEffectSystem",
    "TrapSystem",
    "FreezeSystem",
    "ShotSystem",
    "OnFireSystem",
    "TaskManager",
];

#[cfg(test)]
mod tests {
    use super::*;

    struct Counter(Arc<AtomicU64>);
    impl GameLogicUpdatable for Counter {
        fn process_tick(&mut self, _tpf: f32) {
            self.0.fetch_add(1, Ordering::Relaxed);
        }
    }

    #[test]
    fn manager_order() {
        let a = Arc::new(AtomicU64::new(0));
        let b = Arc::new(AtomicU64::new(10));
        let mut m = GameLogicManager::new(vec![
            Box::new(Counter(a.clone())),
            Box::new(Counter(b.clone())),
        ]);
        m.process_tick(0.016);
        assert_eq!(a.load(Ordering::Relaxed), 1);
        assert_eq!(b.load(Ordering::Relaxed), 11);
    }

    #[test]
    fn system_order_matches_original() {
        assert_eq!(LOGIC_SYSTEM_ORDER.first().unwrap(), &"DecaySystem");
        assert_eq!(LOGIC_SYSTEM_ORDER.last().unwrap(), &"TaskManager");
        assert_eq!(LOGIC_SYSTEM_ORDER.len(), 44);
    }
}
