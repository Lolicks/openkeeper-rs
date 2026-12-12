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

/// Разделяемый producers-стороне доступ к очереди действий.
///
/// Нужен, чтобы действие, уже выполняемое в такте, могло поставить новое
/// действие, не блокируя `GameLogicManager` (в Java очередь — concurrent
/// `LinkedBlockingQueue`, а `enqueueAction` не блокируется).
#[derive(Clone)]
pub struct GameActionQueue(Arc<crossbeam_queue::SegQueue<Box<dyn FnOnce() + Send>>>);

impl GameActionQueue {
    pub fn enqueue(&self, action: Box<dyn FnOnce() + Send>) {
        self.0.push(action);
    }
}

/// Порт `GameLogicManager`: диспетчер упорядоченных систем.
///
/// Действия игроков из рендер/сетевого потока попадают в очередь
/// `enqueue_action` и выполняются в начале следующего тика.
pub struct GameLogicManager {
    systems: Vec<Box<dyn GameLogicUpdatable>>,
    queue: Arc<crossbeam_queue::SegQueue<Box<dyn FnOnce() + Send>>>,
}

impl GameLogicManager {
    pub fn new(systems: Vec<Box<dyn GameLogicUpdatable>>) -> Self {
        Self {
            systems,
            queue: Arc::new(crossbeam_queue::SegQueue::new()),
        }
    }

    pub fn enqueue_action(&self, action: Box<dyn FnOnce() + Send>) {
        self.queue.push(action);
    }

    /// Клон очереди для постановки действий из другого потока.
    pub fn action_queue(&self) -> GameActionQueue {
        GameActionQueue(self.queue.clone())
    }

    /// Порт `processTick(tpf)`: очередь действий, затем все системы по порядку.
    ///
    /// `GameLogicManager.runQueuedActions` сначала `drainTo` в снимок и лишь
    /// потом выполняет его. Действия, добавленные во время выполнения, ждут
    /// следующего такта — поэтому очередь вычерпывается в локальный `Vec`
    /// до запуска первого действия.
    pub fn process_tick(&mut self, tpf: f32) {
        let mut actions = Vec::new();
        while let Some(action) = self.queue.pop() {
            actions.push(action);
        }
        for action in actions {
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

/// Порт `GameLoop`: поток с точным планированием тиков.
///
/// Как и Java-`GameLoop`, конструктор только собирает раннер: поток
/// создаётся и `GameLogicManager.start()` вызывается в `start()`.
struct LoopRunner {
    /// Скорость обновления в наносекундах.
    update_rate_nanos: u64,
    name: String,
    paused: Arc<AtomicBool>,
    stopped: Arc<AtomicBool>,
    ticks: Arc<AtomicU64>,
    /// Менеджер отдаётся потоку при старте (как `gameLoopManager` в Runner).
    manager: Option<Arc<std::sync::Mutex<GameLogicManager>>>,
    handle: Option<JoinHandle<()>>,
}

/// Один шаг планировщика `GameLoop.Runner.run`: `Some(tpf)` — на этой
/// итерации пора вызвать `processTick`, `None` — ещё рано.
///
/// Java копит `frameRate = delta - updateRate`: при отставании условие
/// `delta + frameRate >= updateRate` срабатывает на нескольких следующих
/// итерациях подряд, и каждый такт получает свой `delta`, а не весь долг
/// одним вызовом. Возвращаемый `tpf` — фактическое время с прошлого
/// обработанного такта.
fn schedule_step(delta_nanos: i64, frame_rate: &mut i64, update_rate_nanos: u64) -> Option<f32> {
    let update_rate_nanos = update_rate_nanos as i64;
    if delta_nanos + *frame_rate >= update_rate_nanos {
        *frame_rate += delta_nanos - update_rate_nanos;
        Some((delta_nanos as f64 / 1_000_000_000.0) as f32)
    } else {
        None
    }
}

fn run_loop(
    manager: Arc<std::sync::Mutex<GameLogicManager>>,
    update_rate_nanos: u64,
    paused: Arc<AtomicBool>,
    stopped: Arc<AtomicBool>,
    ticks: Arc<AtomicU64>,
) {
    let mut manager = match manager.lock() {
        Ok(m) => m,
        Err(_) => return,
    };
    manager.start();

    let mut frame_rate: i64 = 0;
    let mut last_time = Instant::now();
    while !stopped.load(Ordering::Relaxed) {
        if paused.load(Ordering::Relaxed) {
            // Java ждёт на `pauseFlag` и после resume начинает отсчёт delta заново.
            std::thread::sleep(Duration::from_millis(1));
            last_time = Instant::now();
            continue;
        }

        let time = Instant::now();
        let delta = time.duration_since(last_time).as_nanos() as i64;
        if let Some(tpf) = schedule_step(delta, &mut frame_rate, update_rate_nanos) {
            last_time = time;
            manager.process_tick(tpf);
            ticks.fetch_add(1, Ordering::Relaxed);
        }

        // Java спит `updateRate - frameRate`; пока отстаём — не спит вовсе.
        let sleep_nanos = update_rate_nanos as i64 - frame_rate;
        if sleep_nanos > 0 {
            std::thread::sleep(Duration::from_nanos(sleep_nanos as u64));
        } else {
            std::thread::yield_now();
        }
    }

    manager.stop();
}

impl LoopRunner {
    fn new(
        update_rate_nanos: u64,
        name: &str,
        manager: Arc<std::sync::Mutex<GameLogicManager>>,
    ) -> Self {
        LoopRunner {
            update_rate_nanos,
            name: name.to_string(),
            paused: Arc::new(AtomicBool::new(false)),
            stopped: Arc::new(AtomicBool::new(false)),
            ticks: Arc::new(AtomicU64::new(0)),
            manager: Some(manager),
            handle: None,
        }
    }

    /// Порт `GameLoop.start()`: запустить поток (один раз).
    fn start(&mut self) {
        if self.handle.is_some() {
            return;
        }
        let Some(manager) = self.manager.take() else {
            return;
        };
        let paused = self.paused.clone();
        let stopped = self.stopped.clone();
        let ticks = self.ticks.clone();
        let update_rate_nanos = self.update_rate_nanos;
        let thread_name = format!("Game {}", self.name);
        self.handle = Some(
            std::thread::Builder::new()
                .name(thread_name)
                .spawn(move || run_loop(manager, update_rate_nanos, paused, stopped, ticks))
                .expect("не удалось запустить поток GameLoop"),
        );
    }

    /// Порт `GameLoop.close()`: остановить и дождаться потока.
    fn stop(&mut self) {
        self.stopped.store(true, Ordering::Relaxed);
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

impl Drop for LoopRunner {
    fn drop(&mut self) {
        self.stop();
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
    runners: Vec<LoopRunner>,
    started: bool,
}

impl GameLoopManager {
    /// Порт конструктора `GameLoopManager`: логика с тикрейтом уровня,
    /// анимация и стееринг — 60 FPS.
    ///
    /// `logic_systems`, `animation_systems`, `steering_systems` — упорядоченные
    /// списки систем соответствующего `GameLogicManager` (порядок = оригинал).
    /// В Java в animation лежат `DungeonHeartConstruction` и `CreatureFallSystem`,
    /// в steering — `MovementSystem` и `PossessedMovementSystem`; конкретные
    /// реализации передаёт вызывающий, как и в Java.
    ///
    /// Потоки, как и в Java-`GameLoopManager`, не запускаются здесь: для
    /// старта нужен `start()`.
    pub fn new(
        ticks_per_sec: u16,
        logic_systems: Vec<Box<dyn GameLogicUpdatable>>,
        animation_systems: Vec<Box<dyn GameLogicUpdatable>>,
        steering_systems: Vec<Box<dyn GameLogicUpdatable>>,
    ) -> Self {
        const INTERVAL_FPS_60: u64 = 16_666_667;

        let logic_rate = 1_000_000_000u64 / ticks_per_sec.max(1) as u64;

        let logic = Arc::new(std::sync::Mutex::new(GameLogicManager::new(logic_systems)));
        let animation = Arc::new(std::sync::Mutex::new(GameLogicManager::new(
            animation_systems,
        )));
        let steering = Arc::new(std::sync::Mutex::new(GameLogicManager::new(
            steering_systems,
        )));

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
            runners: vec![r_logic, r_anim, r_steer],
            started: false,
        }
    }

    /// Порт `GameLoopManager.start()`: запустить потоки и системы.
    pub fn start(&mut self) {
        if self.started {
            return;
        }
        self.started = true;
        for runner in &mut self.runners {
            runner.start();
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

    /// Останов всех циклов с ожиданием потоков, как `GameLoop.close()`.
    pub fn stop(&mut self) {
        self.logic.stop();
        self.animation.stop();
        self.steering.stop();
        for runner in &mut self.runners {
            runner.stop();
        }
    }
}

/// Порядок систем логики оригинала (для документации и контрольного теста):
/// `GameLoopManager.java:127-200`, первым идёт `MapController`.
pub const LOGIC_SYSTEM_ORDER: &[&str] = &[
    "MapController",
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
        // Java: GameLoopManager.java:127-200, первый в списке — MapController.
        assert_eq!(LOGIC_SYSTEM_ORDER.first().unwrap(), &"MapController");
        assert_eq!(LOGIC_SYSTEM_ORDER.get(1).unwrap(), &"DecaySystem");
        assert_eq!(LOGIC_SYSTEM_ORDER.last().unwrap(), &"TaskManager");
        assert_eq!(LOGIC_SYSTEM_ORDER.len(), 45);
    }

    struct Recorder {
        seq: Arc<AtomicU64>,
        recorded: Arc<AtomicU64>,
    }

    impl GameLogicUpdatable for Recorder {
        fn process_tick(&mut self, _tpf: f32) {
            self.recorded
                .store(self.seq.fetch_add(1, Ordering::Relaxed) + 1, Ordering::Relaxed);
        }
    }

    /// `GameLogicManager.processTick`: действия из очереди идут до систем.
    #[test]
    fn queued_actions_run_before_systems() {
        let seq = Arc::new(AtomicU64::new(0));
        let recorded = Arc::new(AtomicU64::new(0));
        let mut m = GameLogicManager::new(vec![Box::new(Recorder {
            seq: seq.clone(),
            recorded: recorded.clone(),
        })]);
        let action_seq = seq.clone();
        m.enqueue_action(Box::new(move || {
            action_seq.fetch_add(1, Ordering::Relaxed);
        }));

        m.process_tick(0.016);

        // Действие получило номер 1, система — 2.
        assert_eq!(recorded.load(Ordering::Relaxed), 2);
    }

    /// `GameLogicManager.runQueuedActions`: очередь вычерпывается снимком,
    /// действие, добавленное во время выполнения, ждёт следующего такта.
    #[test]
    fn action_queued_during_tick_waits_for_next_tick() {
        let mut m = GameLogicManager::new(Vec::new());
        let queue = m.action_queue();
        let first = Arc::new(AtomicU64::new(0));
        let second = Arc::new(AtomicU64::new(0));
        let first_tick = first.clone();
        let second_tick = second.clone();
        m.enqueue_action(Box::new(move || {
            first_tick.fetch_add(1, Ordering::Relaxed);
            let nested = second_tick.clone();
            queue.enqueue(Box::new(move || {
                nested.fetch_add(1, Ordering::Relaxed);
            }));
        }));

        m.process_tick(0.016);
        assert_eq!(first.load(Ordering::Relaxed), 1);
        assert_eq!(
            second.load(Ordering::Relaxed),
            0,
            "действие, добавленное в такте, должно ждать следующего"
        );

        m.process_tick(0.016);
        assert_eq!(second.load(Ordering::Relaxed), 1);
    }

    /// `GameLoop.Runner`: отставание догоняется несколькими тактами, каждый
    /// со своим `delta`, а не одним вызовом `processTick` с накопленным tpf.
    #[test]
    fn scheduler_catches_up_with_several_ticks() {
        let update = 16_666_667u64;
        let mut frame_rate = 0i64;
        // Кадр 50 мс при интервале ~16.7 мс.
        let mut ticks = 0;
        if schedule_step(50_000_000, &mut frame_rate, update).is_some() {
            ticks += 1;
        }
        // Следующие итерации не спят (frame_rate > 0) и добирают долг.
        while schedule_step(0, &mut frame_rate, update).is_some() {
            ticks += 1;
            assert!(ticks <= 10, "планировщик не должен крутиться вечно");
        }
        assert_eq!(ticks, 2, "долг 50 мс покрывается двумя тактами по 16.7 мс");
        assert_eq!(frame_rate, 16_666_666, "остаток копится, а не теряется");
    }
}
