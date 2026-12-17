//! Такты уже подключённых систем уровня. Общие для окна игры и офлайн-прогона.

use std::time::Duration;

use ok_assets::kwd::KwdFile;

use crate::{
    navigation::JavaRandom, tile_selection::TileSelection,
    world::RoomSelection,
    triggers_logic::{TriggerEvent, TriggerState, TriggerSystem}, GameEvent, GameEventType, World,
};

const STEERING_HZ: u16 = 60;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LevelPhase {
    Logic(u64),
    Steering,
}

struct Clock {
    // У живой сессии первый шаг после полного периода. Эталонные
    // офлайн-трассы задают первый шаг в нуле и используют полуинтервал.
    live: bool,
    logic_hz: u16,
    logic: u64,
    steering: u64,
}

impl Clock {
    // GameLoopManager: период логики усечён до нс; INTERVAL_FPS_60 округлён.
    fn deadlines(&self) -> (u128, u128) {
        let logic_ns = 1_000_000_000 / u128::from(self.logic_hz);
        ((u128::from(self.logic) + 1) * logic_ns,
         (u128::from(self.steering) + 1) * 16_666_667)
    }

    fn next(&self) -> LevelPhase {
        if self.live {
            let (logic, steering) = self.deadlines();
            return if logic <= steering {
                LevelPhase::Logic(self.logic + 1)
            } else {
                LevelPhase::Steering
            };
        }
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
        if self.live {
            let (logic, steering) = self.deadlines();
            return logic.min(steering) <= elapsed.as_nanos();
        }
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
    /// Заявки стройки/продажи от клиента, применяются перед логикой такта.
    room_selections: Vec<RoomSelection>,
    research_only: bool,
    /// Тикать ли `CreatureFallSystem`. Java-прогоны, записавшие эталонные
    /// трассы без этой системы (например, `MoodParityTest`), отключают её,
    /// иначе уход через портал удаляет существо и сдвигает индексы.
    falls: bool,
    /// Движок триггеров (`TriggerControl` + `PlayerTriggerLogicController`).
    /// Загружается при первом такте, когда доступен `KwdFile`.
    triggers: TriggerSystem,
    /// Пауза оригинала (`GameLoopManager.pause`): абсолютное время
    /// замораживается на момент постановки, после снятия паузы часы
    /// продолжаются со сдвигом — без залпа навёрстывающих тактов.
    paused_at: Option<Duration>,
    /// Суммарное время, проведённое на паузе до текущего отрезка.
    paused_total: Duration,
}

impl LevelSimulation {
    /// Живая локальная сессия: адресат GUI и подтверждение камеры от клиента.
    pub fn local_session(world: &World, room_seed: i64, player: u8) -> Self {
        let mut simulation = Self::new(world, room_seed);
        simulation.clock.live = true;
        simulation.triggers.state_mut().attach_local_player(player);
        simulation
    }

    /// Клиент завершил или отменил переход. Повторный вызов безопасен.
    pub fn transition_end(&mut self) {
        self.triggers.state_mut().transition_end();
    }

    /// Офлайн-прогон без GUI и подтверждений от рендера.
    pub fn new(world: &World, room_seed: i64) -> Self {
        Self {
            clock: Clock {
                live: false,
                logic_hz: world.logic_ticks_per_second(),
                logic: 0,
                steering: 0,
            },
            room_rng: JavaRandom::new(room_seed),
            tile_orders: Vec::new(),
            room_selections: Vec::new(),
            research_only: false,
            falls: true,
            triggers: TriggerSystem::new(),
            paused_at: None,
            paused_total: Duration::ZERO,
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

    /// Как `GameServerState.onBuild`: заявка на стройку комнаты.
    pub fn queue_room_build(&mut self, start: (i32, i32), end: (i32, i32), room_id: u8) {
        self.room_selections
            .push(RoomSelection::build(start, end, room_id));
    }

    /// Как `GameServerState.onSell`: заявка на продажу рамки.
    pub fn queue_room_sell(&mut self, start: (i32, i32), end: (i32, i32)) {
        self.room_selections
            .push(RoomSelection::sell(start, end));
    }

    /// Состояние триггеров уровня: флаги, таймеры, лимит, счёт.
    pub fn trigger_state(&self) -> &TriggerState {
        self.triggers.state()
    }

    /// Забрать события действий триггеров, накопленные с прошлого вызова.
    pub fn take_trigger_events(&mut self) -> Vec<TriggerEvent> {
        self.triggers.take_events()
    }

    /// Забрать игровые события (`GameEventType`), накопленные миром с
    /// прошлого вызова. Удобно клиенту, который не держит `World`.
    pub fn take_game_events(&mut self, world: &mut World) -> Vec<GameEvent> {
        world.take_game_events()
    }

    fn step(&mut self, world: &mut World, kwd: &KwdFile) -> LevelPhase {
        let phase = self.clock.step();
        match phase {
            LevelPhase::Logic(tick) => {
                for selection in self.room_selections.drain(..) {
                    world.queue_room_selection(selection);
                }
                for order in self.tile_orders.drain(..) {
                    // `MapController.selectTiles`: `true`, если был хотя бы
                    // один taggable тайл — Java шлёт `TILES_TAGGED` игроку.
                    let tagged = world.select_tiles(kwd, order);
                    if tagged {
                        world.emit_game_event(
                            GameEvent::new(GameEventType::TilesTagged)
                                .to_player(order.player_id),
                        );
                    }
                }
                let hz = f64::from(self.clock.logic_hz);
                let time = tick as f64 / hz;
                let tpf = (1.0 / hz) as f32;
                // `NavigationService.processTick`: области достижимости
                // живут один логический такт.
                world.begin_navigation_tick();
                if self.research_only {
                    world.tick_research_logic(kwd, time, tpf, &mut self.room_rng);
                    self.triggers.tick(kwd, world, time, tpf);
                } else {
                    world.tick_level_logic(kwd, time, tpf, &mut self.room_rng, &mut self.triggers);
                }
            }
            LevelPhase::Steering => {
                let tpf = 1.0 / f32::from(STEERING_HZ);
                if self.falls {
                    world.tick_creature_fall(kwd, tpf);
                }
                // `GameLoopManager` кладёт в steering-`GameLogicManager` сначала
                // `MovementSystem`, затем `PossessedMovementSystem`. Первый
                // пропускает вселённых существ, поэтому их двигает второй —
                // сразу после обычного руления, в том же такте.
                world.tick_creature_steering(kwd, tpf);
                world.tick_possessed(kwd, tpf);
                world.tick_chicken_steering(kwd, tpf);
            }
        }
        phase
    }

    /// Пауза/возобновление (`GameLoopManager.pause`/`resume`): `elapsed` —
    /// то же абсолютное время, что получает `advance_to`. Повторная
    /// постановка на паузу начало отрезка не сдвигает.
    pub fn set_paused(&mut self, paused: bool, elapsed: Duration) {
        if paused {
            if self.paused_at.is_none() {
                self.paused_at = Some(elapsed);
            }
        } else if let Some(since) = self.paused_at.take() {
            self.paused_total += elapsed.saturating_sub(since);
        }
    }

    pub fn is_paused(&self) -> bool {
        self.paused_at.is_some()
    }

    fn effective_elapsed(&self, elapsed: Duration) -> Duration {
        match self.paused_at {
            Some(since) => since.saturating_sub(self.paused_total),
            None => elapsed.saturating_sub(self.paused_total),
        }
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
        let elapsed = self.effective_elapsed(elapsed);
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
            live: false,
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
                live: false,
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

    /// At exact 8 Hz a named TIMER updates before LEVEL_TIME observes the
    /// pre-controller clock. Both trees take another tick to execute the action.
    #[test]
    fn trigger_level_time_and_named_timer_keep_distinct_phases() {
        use ok_assets::kwd::terrain::Terrain;
        use ok_assets::kwd::triggers::{
            action_type, comparison_type, target_type, Trigger, TriggerAction, TriggerCommon,
            TriggerGeneric,
        };
        use ok_assets::kwd::{BridgeTerrainType, GameMap, LevelInfo, Tile};

        let condition = |kind, keys: &[(&str, u32)]| {
            Trigger::Generic(TriggerGeneric {
                common: TriggerCommon {
                    id: 1,
                    id_next: 0,
                    id_child: 2,
                    repeat_times: 1,
                    data: keys.iter().map(|&(k, v)| (k.to_owned(), v)).collect(),
                },
                trigger_type: kind,
                comparison: Some(comparison_type::EQUAL_TO),
            })
        };
        let flag = Trigger::Action(TriggerAction {
            common: TriggerCommon {
                id: 2,
                id_next: 0,
                id_child: 0,
                repeat_times: 255,
                data: [
                    ("flagId".to_owned(), 5),
                    ("flag".to_owned(), 0x8),
                    ("value".to_owned(), 42),
                ]
                .into_iter()
                .collect(),
            },
            action_type: action_type::FLAG,
        });
        let mut cases = 0;
        for line in include_str!("../tests/fixtures/trigger_clock_phase.trace")
            .lines()
            .map(str::trim)
            .filter(|s| !s.is_empty() && !s.starts_with('#'))
        {
            let (mode, expected) = line.split_once(' ').unwrap();
            let expected: u64 = expected.trim().parse().unwrap();
            let predicate = match mode {
                "level" => condition(target_type::LEVEL_TIME, &[("value", 1)]),
                "timer" => condition(target_type::TIMER, &[("targetId", 5), ("flag", 1), ("value", 1)]),
                _ => panic!("unknown comparison: {mode}"),
            };
            cases += 1;
            for live in [false, true] {
                for chunked in [false, true] {
                    let kwd = KwdFile {
                        level: Some(LevelInfo {
                            trigger_id: 1, ticks_per_sec: 8, ..LevelInfo::default()
                        }),
                        map: Some(GameMap {
                            width: 1, height: 1,
                            tiles: vec![Tile {
                                terrain_id: 1, player_id: 0,
                                bridge: BridgeTerrainType::None, unknown: 0,
                            }],
                        }),
                        terrain_tiles: Some([(1, Terrain { terrain_id: 1, ..Default::default() })].into()),
                        triggers: Some(vec![predicate.clone(), flag.clone()]),
                        ..KwdFile::default()
                    };
                    let mut world = World::new(&kwd, &[]).expect("world");
                    let mut sim = if live {
                        LevelSimulation::local_session(&world, 0, 3)
                    } else {
                        LevelSimulation::new(&world, 0)
                    };
                    sim.triggers.state_mut().initialize_timer(5);
                    let mut records = Vec::new();
                    let mut observe = |tick: u64, world: &World| {
                        records.push((tick, world.game_time()));
                    };
                    let until = |tick: u64| Duration::from_nanos(
                        if live { tick * 125_000_000 } else { (tick - 1) * 125_000_000 + 1 }
                    );
                    let paused_at = until(7);
                    if chunked {
                        sim.advance_to(&mut world, &kwd, paused_at, &mut observe);
                    } else {
                        for tick in 1..=7 {
                            sim.advance_to(&mut world, &kwd, until(tick), &mut observe);
                        }
                    }
                    sim.set_paused(true, paused_at);
                    let paused_for = Duration::from_secs(2);
                    sim.advance_to(&mut world, &kwd, paused_at + paused_for, &mut observe);
                    assert_eq!(sim.trigger_state().flag(5), 0, "paused; {line}");
                    assert_eq!(sim.trigger_state().timer_time(5), 7.0 / 8.0, "paused; {line}");
                    sim.set_paused(false, paused_at + paused_for);
                    for tick in 8..=11 {
                        sim.advance_to(&mut world, &kwd, until(tick) + paused_for, &mut observe);
                        assert_eq!(sim.trigger_state().timer_time(5), tick as f32 / 8.0, "{line}");
                        let flag = sim.trigger_state().flag(5);
                        assert_eq!(flag, if tick < expected { 0 } else { 42 },
                            "{line}, tick={tick}, live={live}, chunked={chunked}");
                    }
                    let expected_times: Vec<_> = (1..=11).map(|t| (t, t as f64 / 8.0)).collect();
                    assert_eq!(records, expected_times, "after-step observer: {line}");
                }
            }
        }
        assert_eq!(cases, 2);
    }

    /// Движок триггеров подключён к логическому такту: условие
    /// `FLAG == 0` срабатывает на первом такте, действие — на втором.
    #[test]
    fn trigger_engine_runs_once_per_logic_tick() {
        use ok_assets::kwd::terrain::Terrain;
        use ok_assets::kwd::triggers::{
            action_type, comparison_type, target_type, Trigger, TriggerAction, TriggerCommon,
            TriggerGeneric,
        };
        use ok_assets::kwd::{BridgeTerrainType, GameMap, LevelInfo, Tile};

        let condition = Trigger::Generic(TriggerGeneric {
            common: TriggerCommon {
                id: 1,
                id_next: 0,
                id_child: 2,
                repeat_times: 255,
                data: [
                    ("targetId".to_owned(), 0),
                    ("flag".to_owned(), 1),
                    ("value".to_owned(), 0),
                ]
                .into_iter()
                .collect(),
            },
            trigger_type: target_type::FLAG,
            comparison: Some(comparison_type::EQUAL_TO),
        });
        let action = Trigger::Action(TriggerAction {
            common: TriggerCommon {
                id: 2,
                id_next: 0,
                id_child: 0,
                repeat_times: 255,
                // Уровневое дерево — `TriggerControl`: DISPLAY_TEXT_STRING
                // там no-op (`PlayerTriggerControl` только в деревьях
                // игроков), срабатывание проверяем действием FLAG:
                // флаг 5 = 42 (`flag` 0x8 — EQUAL).
                data: [
                    ("flagId".to_owned(), 5),
                    ("flag".to_owned(), 0x8),
                    ("value".to_owned(), 42),
                ]
                .into_iter()
                .collect(),
            },
            action_type: action_type::FLAG,
        });
        let kwd = KwdFile {
            level: Some(LevelInfo {
                trigger_id: 1,
                ticks_per_sec: 30,
                ..LevelInfo::default()
            }),
            map: Some(GameMap {
                width: 1,
                height: 1,
                tiles: vec![Tile {
                    terrain_id: 1,
                    player_id: 2,
                    bridge: BridgeTerrainType::None,
                    unknown: 0,
                }],
            }),
            terrain_tiles: Some(
                [(
                    1,
                    Terrain {
                        terrain_id: 1,
                        ..Terrain::default()
                    },
                )]
                .into(),
            ),
            triggers: Some(vec![condition, action]),
            ..KwdFile::default()
        };
        let mut world = World::new(&kwd, &[]).expect("world");
        let mut simulation = LevelSimulation::new(&world, 0);
        // 100 мс при 30 Гц — три такта логики; действие на втором.
        simulation.advance_to(
            &mut world,
            &kwd,
            Duration::from_nanos(100_000_000),
            |_, _| {},
        );
        assert_eq!(simulation.trigger_state().flag(5), 42);
        assert!(simulation.take_trigger_events().is_empty());
    }

    /// Ровная карта 4x3 из земли игрока 3 для проверки фазы `Steering`.
    fn flat_world() -> (KwdFile, World) {
        use ok_assets::kwd::terrain::{terrain_flag, Terrain};
        use ok_assets::kwd::{BridgeTerrainType, GameMap, KwdFile, Tile};

        let tiles = (0..3u16)
            .flat_map(|_| {
                (0..4u16).map(|_| Tile {
                    terrain_id: 1,
                    player_id: 3,
                    bridge: BridgeTerrainType::None,
                    unknown: 0,
                })
            })
            .collect();
        let kwd = KwdFile {
            map: Some(GameMap {
                width: 4,
                height: 3,
                tiles,
            }),
            terrain_tiles: Some(
                [(
                    1,
                    Terrain {
                        terrain_id: 1,
                        flags: terrain_flag::OWNABLE,
                        ..Terrain::default()
                    },
                )]
                .into(),
            ),
            ..KwdFile::default()
        };
        let world = World::new(&kwd, &[3]).expect("world");
        (kwd, world)
    }

    /// `MovementSystem` пропускает вселённое существо, поэтому фаза
    /// `Steering` обязана сразу за ним вызывать `PossessedMovementSystem`
    /// (`GameLoopManager.java:216-218`), иначе существо не двигается.
    #[test]
    fn possessed_creature_moves_in_steering_phase() {
        let (kwd, mut world) = flat_world();
        let id = world.push_test_creature([1.0, 1.0], 3, false, true);
        assert!(world.set_possessed_movement(id, [1.0, 0.0], 0.0, 1.0));
        let mut simulation = LevelSimulation::research_only(&world, 0);

        // Первый такт — логика: вселённое существо не двигается.
        assert!(matches!(
            simulation.step(&mut world, &kwd),
            LevelPhase::Logic(_)
        ));
        assert!(
            (world.creature(id).expect("creature").pose.position[0] - 1.0).abs() < 1e-6
        );

        // Второй такт — Steering: один шаг на 1/60 с.
        assert_eq!(simulation.step(&mut world, &kwd), LevelPhase::Steering);
        let expected = 1.0 + 1.0 / f32::from(STEERING_HZ);
        let x = world.creature(id).expect("creature").pose.position[0];
        assert!(
            (x - expected).abs() < 1e-5,
            "x={x}, expected={expected}: PossessedMovementSystem не тикает"
        );
    }

    /// Пауза (`GameLoopManager.pause`) замораживает часы: за время паузы
    /// тактов нет, после снятия — без залпа навёрстывания.
    #[test]
    fn pause_freezes_clock_and_resume_continues_without_burst() {
        let (kwd, mut world) = flat_world();
        let mut simulation = LevelSimulation::new(&world, 0);
        let mut logic_ticks = 0u64;

        simulation.advance_to(&mut world, &kwd, Duration::from_millis(100), |_, _| logic_ticks += 1);
        let before_pause = logic_ticks;
        assert!(before_pause > 0);
        assert!(!simulation.is_paused());

        simulation.set_paused(true, Duration::from_millis(100));
        assert!(simulation.is_paused());
        // Повторная постановка начало паузы не двигает.
        simulation.set_paused(true, Duration::from_millis(400));
        simulation.advance_to(&mut world, &kwd, Duration::from_millis(5_000), |_, _| logic_ticks += 1);
        assert_eq!(logic_ticks, before_pause);

        simulation.set_paused(false, Duration::from_millis(5_100));
        assert!(!simulation.is_paused());
        // Сразу после возобновления — только такты за прошедшие 100 мс
        // эффективного времени, без навёрстывания 5 секунд паузы.
        simulation.advance_to(&mut world, &kwd, Duration::from_millis(5_200), |_, _| logic_ticks += 1);
        let resumed = logic_ticks - before_pause;
        assert!(resumed > 0 && resumed <= 4, "resumed={resumed}");
    }
}
