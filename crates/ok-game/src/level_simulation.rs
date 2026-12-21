//! Такты уже подключённых систем уровня. Общие для окна игры и офлайн-прогона.

use std::time::{Duration, Instant};

use ok_assets::kwd::{variables::MiscType, KwdFile};

use crate::{
    cheat_console::{CheatType, ConsoleReply, ConsoleSubmission},
    movement::Health,
    dungeon_heart::{DungeonHeartConstruction, HeartConstructionView, HeartPlug},
    navigation::JavaRandom, tile_selection::TileSelection,
    player_hand_input::{HandEntry, HandFeedback, HandInput, PlayerHands},
    world::{KeeperSpellTarget, RoomSelection, SpellEntity, WorldCreatureId, WorldDoorId, FLOOR_HEIGHT, OBJECT_PLUG_ID},
    triggers_logic::{TriggerEvent, TriggerState, TriggerSystem}, GameEvent, GameEventType, World,
};

const STEERING_HZ: u16 = 60;
const ANIMATION_HZ: u16 = 60;
const PHASE_60_HZ_NS: u128 = 16_666_667;

/// Leave time for input and drawing when several phases are overdue. The
/// hard cap also applies if all phases are cheap or timer resolution is poor.
const LIVE_MAX_PHASES_PER_FRAME: usize = 12;
const LIVE_SIMULATION_CPU_BUDGET: Duration = Duration::from_millis(4);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LevelPhase {
    Logic(u64),
    Animation,
    Steering,
}

struct Clock {
    // У живой сессии первый шаг после полного периода. Эталонные
    // офлайн-трассы задают первый шаг в нуле и используют полуинтервал.
    live: bool,
    logic_hz: u16,
    logic: u64,
    animation: u64,
    steering: u64,
}

impl Clock {
    // GameLoopManager: период логики усечён до нс; INTERVAL_FPS_60 округлён.
    fn deadlines(&self) -> (u128, u128, u128) {
        let logic_ns = 1_000_000_000 / u128::from(self.logic_hz);
        (
            (u128::from(self.logic) + 1) * logic_ns,
            (u128::from(self.animation) + 1) * PHASE_60_HZ_NS,
            (u128::from(self.steering) + 1) * PHASE_60_HZ_NS,
        )
    }

    fn next(&self) -> LevelPhase {
        if self.live {
            let (logic, animation, steering) = self.deadlines();
            // Keep logic first and process falling before steering when due
            // together. Java runs both 60 Hz streams independently.
            return if logic <= animation.min(steering) {
                LevelPhase::Logic(self.logic + 1)
            } else if animation <= steering {
                LevelPhase::Animation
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
            let (logic, animation, steering) = self.deadlines();
            return logic.min(animation).min(steering) <= elapsed.as_nanos();
        }
        let (completed, rate) = match self.next() {
            LevelPhase::Logic(_) => (self.logic, self.logic_hz),
            LevelPhase::Animation => unreachable!("only live sessions schedule animation"),
            LevelPhase::Steering => (self.steering, STEERING_HZ),
        };
        u128::from(completed) * 1_000_000_000 < elapsed.as_nanos() * u128::from(rate)
    }

    fn step(&mut self) -> LevelPhase {
        let phase = self.next();
        match phase {
            LevelPhase::Logic(tick) => self.logic = tick,
            LevelPhase::Animation => self.animation += 1,
            LevelPhase::Steering => self.steering += 1,
        }
        phase
    }
}

/// Commands targeting the authoritative world, in the order received from
/// the local player. The render snapshot is used for pointing only; entity
/// position, eligibility, ownership and costs are read again when applied.
#[derive(Debug, Clone)]
pub enum PlayerWorldAction {
    TransitionFinished,
    TransitionAck(u64),
    Tiles(TileSelection),
    Room(RoomSelection),
    RoomDrag { order: TileSelection, start: (i32, i32), end: (i32, i32), room_id: u8 },
    SellDrag { player: u8, start: (i32, i32), end: (i32, i32) },
    GuiButton { player: u8, category: u16, id: u16 },
    Door { player: u8, id: u8, tile: (i32, i32) },
    Trap { player: u8, id: u8, tile: (i32, i32) },
    ToggleDoor { player: u8, id: WorldDoorId },
    Cast { player: u8, spell: i16, point: [f32; 2], target: Option<SpellEntity> },
    CancelCallToArms { player: u8 },
    Hand { player: u8, input: HandInput },
    Console(ConsoleSubmission),
    Cheat(CheatType),
    PossessionMove { player: u8, id: WorldCreatureId, direction: [f32; 2], yaw: f32, speed: f32 },
    PossessionAttack { player: u8, id: WorldCreatureId, pressed: bool },
    /// Losing focus/modal control cancels a held attack, without turning
    /// that interruption into a new click.
    PossessionCancel { player: u8, id: WorldCreatureId },
}

/// Authoritative local possession facts needed by the camera, HUD and
/// command producer. Do not infer control from the visible creature list.
#[derive(Clone, Copy, Debug)]
pub struct PossessionInputSnapshot {
    pub id: WorldCreatureId,
    pub creature_id: i16,
    pub position: [f32; 3],
    pub rotation: f32,
    pub height: f32,
    pub base_speed: f32,
    pub health: Option<Health>,
}

impl PossessionInputSnapshot {
    pub fn capture(world: &World, player: u8) -> Option<Self> {
        if !world.keeper(player).is_some_and(|keeper|keeper.is_possession()) {return None;}
        let (id, creature) = world.creatures().find(|(id, _)| world.can_control_possessed(*id, player))?;
        Some(Self {
            id,
            creature_id: creature.creature_id,
            position: creature.position(),
            rotation: creature.pose.rotation,
            height: creature.height,
            base_speed: creature.base_speed(),
            health: creature.health,
        })
    }
}

/// Common setup for the ordinary level window and a detached simulation.
#[derive(Clone, Debug)]
pub struct LevelBootstrap {
    pub viewer: u8,
    pub room_seed: i64,
    pub lobby_roster: Option<String>,
    pub computer_player: bool,
}

impl LevelBootstrap {
    pub fn build_local(&self, kwd: &KwdFile) -> Option<(World, LevelSimulation)> {
        let mut world = match self.lobby_roster.as_deref() {
            Some(roster) => World::skirmish_with_keeper_ai(kwd, roster, self.computer_player),
            None => {
                let players = kwd.players.as_ref()
                    .map(|players| players.keys().copied().collect::<Vec<_>>())
                    .unwrap_or_default();
                World::new_with_keeper_ai(kwd, &players, self.computer_player)
            }
        }?;
        world.enable_fog_of_war(kwd, self.viewer);
        let simulation = LevelSimulation::local_session(&world, self.room_seed, self.viewer);
        Some((world, simulation))
    }
}

pub struct LevelSimulation {
    clock: Clock,
    room_rng: JavaRandom,
    player_actions: Vec<PlayerWorldAction>,
    hands: PlayerHands,
    hand_feedback: Vec<(u8, HandFeedback)>,
    console_outcomes: Vec<ConsoleReply>,
    research_only: bool,
    /// Тикать ли `CreatureFallSystem`. Java-прогоны, записавшие эталонные
    /// трассы без этой системы (например, `MoodParityTest`), отключают её,
    /// иначе уход через портал удаляет существо и сдвигает индексы.
    falls: bool,
    heart_construction: Option<DungeonHeartConstruction>,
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
    pub fn pending_transition(&self)->Option<u64> { self.triggers.state().pending_transition() }
    pub fn transition_end(&mut self) {
        self.triggers.state_mut().transition_end();
    }

    pub fn press_gui_button(&mut self, player: u8, category: u16, id: u16) {
        self.queue_player_action(PlayerWorldAction::GuiButton { player, category, id });
    }

    /// Офлайн-прогон без GUI и подтверждений от рендера.
    pub fn new(world: &World, room_seed: i64) -> Self {
        Self {
            clock: Clock {
                live: false,
                logic_hz: world.logic_ticks_per_second(),
                logic: 0,
                animation: 0,
                steering: 0,
            },
            room_rng: JavaRandom::new(room_seed),
            player_actions: Vec::new(),
            hands: PlayerHands::default(),
            hand_feedback: Vec::new(),
            console_outcomes: Vec::new(),
            research_only: false,
            falls: true,
            heart_construction: None,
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

    pub fn queue_player_action(&mut self, action: PlayerWorldAction) {
        self.player_actions.push(action);
    }

    /// Как `GameServerState.onSelectTiles`: передать действие логике.
    pub fn queue_tile_selection(&mut self, order: TileSelection) {
        self.queue_player_action(PlayerWorldAction::Tiles(order));
    }

    pub fn queue_room_build(&mut self, start: (i32, i32), end: (i32, i32), room_id: u8, player_id: u8) {
        self.queue_player_action(PlayerWorldAction::Room(RoomSelection::build(start, end, room_id, player_id)));
    }

    pub fn queue_room_sell(&mut self, start: (i32, i32), end: (i32, i32), player_id: u8) {
        self.queue_player_action(PlayerWorldAction::Room(RoomSelection::sell(start, end, player_id)));
    }

    pub fn hand_entries(&self, player: u8) -> &[HandEntry] {
        self.hands.entries(player)
    }

    pub fn take_hand_feedback(&mut self) -> Vec<(u8, HandFeedback)> {
        std::mem::take(&mut self.hand_feedback)
    }

    pub fn take_console_outcomes(&mut self) -> Vec<ConsoleReply> {
        std::mem::take(&mut self.console_outcomes)
    }

    fn process_player_actions(&mut self, world: &mut World, kwd: &KwdFile) {
        self.hands.retain_existing(world);
        for action in self.player_actions.drain(..) {
            match action {
                PlayerWorldAction::TransitionAck(epoch) => self.triggers.state_mut().acknowledge_transition(epoch),
                PlayerWorldAction::TransitionFinished => self.triggers.state_mut().transition_end(),
                PlayerWorldAction::Room(selection) => world.queue_room_selection(selection),
                PlayerWorldAction::RoomDrag { order, start, end, room_id } => {
                    let tag_origin = crate::input_preview::as_tile(start)
                        .is_some_and(|(x, y)| world.is_highlightable(x, y));
                    if tag_origin {
                        if world.select_tiles(kwd, order) {
                            world.emit_game_event(GameEvent::new(GameEventType::TilesTagged)
                                .to_player(order.player_id));
                            self.hand_feedback.push((order.player_id, HandFeedback::Tagged));
                        }
                    } else {
                        world.queue_room_selection(RoomSelection::build(start, end, room_id, order.player_id));
                    }
                }
                PlayerWorldAction::SellDrag { player, start, end } => {
                    let one_device = crate::input_preview::as_tile(start)
                        .is_some_and(|point| crate::input_preview::sellable_device(world, player, point));
                    world.queue_room_selection(RoomSelection::sell(start, if one_device { start } else { end }, player));
                }
                PlayerWorldAction::Tiles(order) => {
                    if world.select_tiles(kwd, order) {
                        world.emit_game_event(GameEvent::new(GameEventType::TilesTagged)
                            .to_player(order.player_id));
                        self.hand_feedback.push((order.player_id, HandFeedback::Tagged));
                    }
                }
                PlayerWorldAction::GuiButton { player, category, id } =>
                    self.triggers.state_mut().press_gui_button(player, category, id),
                PlayerWorldAction::Door { player, id, tile } => {
                    world.place_door(kwd, id, tile, player);
                }
                PlayerWorldAction::Trap { player, id, tile } => {
                    world.place_trap(kwd, id, tile, player);
                }
                PlayerWorldAction::ToggleDoor { player, id } => {
                    world.toggle_door_lock(id, player);
                }
                PlayerWorldAction::Cast { player, spell, point, target } => {
                    let target = match target {
                        Some(id) => {
                            let Some(current) = world.keeper_spell_entity(kwd, id) else { continue };
                            current
                        }
                        None => KeeperSpellTarget::NONE,
                    };
                    if world.cast_keeper_spell_at_position(kwd, player, spell, target, point, world.game_time()) {
                        self.hand_feedback.push((player, HandFeedback::Cast));
                    }
                }
                PlayerWorldAction::CancelCallToArms { player } => {
                    world.cancel_call_to_arms(kwd, player, world.game_time());
                }
                PlayerWorldAction::Console(submission) => {
                    self.console_outcomes.push(submission.execute(world, kwd));
                }
                PlayerWorldAction::Cheat(cheat) => {
                    crate::cheat_console::execute_cheat(world, kwd, cheat);
                }
                PlayerWorldAction::PossessionMove { player, id, direction, yaw, speed } => {
                    if world.can_control_possessed(id, player) && yaw.is_finite() && speed.is_finite()
                        && speed >= 0.0 && direction.into_iter().all(f32::is_finite)
                    {
                        world.set_possessed_movement(id, direction, yaw, speed);
                    }
                }
                PlayerWorldAction::PossessionAttack { player, id, pressed } => {
                    if world.can_control_possessed(id, player) {
                        world.set_possessed_attack(id, pressed);
                    }
                }
                PlayerWorldAction::PossessionCancel { player, id } => {
                    world.cancel_possessed_input(id, player);
                }
                PlayerWorldAction::Hand { player, input } => {
                    if let Some(feedback) = self.hands.apply(world, kwd, player, input) {
                        self.hand_feedback.push((player, feedback));
                    }
                }
            }
        }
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

    pub fn heart_construction_view(&self) -> HeartConstructionView {
        self.heart_construction.as_ref().map(DungeonHeartConstruction::view).unwrap_or_default()
    }

    fn animate(&mut self, world: &mut World, kwd: &KwdFile) {
        let tpf = 1.0 / f32::from(ANIMATION_HZ);
        let heart = self.heart_construction.get_or_insert_with(|| {
            let delay = world.level_variable(MiscType::TimeBeforeDungeonHeartConstructionBegins.value());
            let effect_id = kwd.objects.as_ref()
                .and_then(|objects| objects.get(&OBJECT_PLUG_ID))
                .map_or(0, |object| object.misc_effect_id);
            let plugs = world.objects()
                .filter(|(_, object)| object.object_id == OBJECT_PLUG_ID)
                .map(|(id, object)| HeartPlug {
                    position: [object.position[0], FLOOR_HEIGHT, object.position[2]],
                    owner_id: object.owner_id,
                    object: id,
                }).collect();
            DungeonHeartConstruction::new(delay as f32, world.logic_ticks_per_second(), effect_id, plugs)
        });
        heart.process_tick(tpf);
        for plug in heart.take_removed_plugs() {
            world.remove_world_object(kwd, plug);
        }
        for effect in heart.take_effects() {
            world.emit_generated_effect(effect.effect_id, effect.position, 0.0);
        }
        if self.falls {
            world.tick_creature_fall(kwd, tpf);
        }
    }

    fn step(&mut self, world: &mut World, kwd: &KwdFile) -> LevelPhase {
        let phase = self.clock.step();
        match phase {
            LevelPhase::Logic(tick) => {
                self.process_player_actions(world, kwd);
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
                    world.tick_level_logic(
                        kwd, time, tpf, &mut self.room_rng, &mut self.triggers, &self.hands,
                    );
                }
                self.hands.retain_existing(world);
            }
            LevelPhase::Animation => self.animate(world, kwd),
            LevelPhase::Steering => {
                let tpf = 1.0 / f32::from(STEERING_HZ);
                if !self.clock.live && self.falls {
                    // Preserve the legacy headless trace schedule.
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

    /// The detached runtime uses the same phase clocks as the window without
    /// using its per-render catch-up budget or its offline trace schedule.
    pub(crate) fn next_live_phase(&self) -> (Duration, LevelPhase) {
        debug_assert!(self.clock.live);
        let (logic, animation, steering) = self.clock.deadlines();
        let nanos = logic.min(animation).min(steering);
        (Duration::from_nanos(u64::try_from(nanos).unwrap_or(u64::MAX)), self.clock.next())
    }

    pub(crate) fn run_live_phase(&mut self, world: &mut World, kwd: &KwdFile) -> LevelPhase {
        debug_assert!(self.clock.live);
        self.step(world, kwd)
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

    /// Drain all overdue work in chronological order. Offline callers use a
    /// deterministic clock: host performance never determines their results.
    pub fn advance_to(
        &mut self,
        world: &mut World,
        kwd: &KwdFile,
        elapsed: Duration,
        after_logic: impl FnMut(u64, &World),
    ) {
        self.advance_budgeted(world, kwd, elapsed, usize::MAX, || true, after_logic);
    }

    /// Advance a displayed game without processing an unbounded backlog in
    /// a single frame. Complete at least one due phase while unpaused; the
    /// CPU budget cannot interrupt an individual logic or steering phase.
    /// Pending phases remain due, in the same order, on subsequent frames.
    pub fn advance_frame(
        &mut self,
        world: &mut World,
        kwd: &KwdFile,
        elapsed: Duration,
        after_logic: impl FnMut(u64, &World),
    ) {
        if self.is_paused() {
            return;
        }
        let start = Instant::now();
        self.advance_budgeted(
            world, kwd, elapsed, LIVE_MAX_PHASES_PER_FRAME,
            || start.elapsed() < LIVE_SIMULATION_CPU_BUDGET, after_logic,
        );
    }

    fn advance_budgeted(
        &mut self,
        world: &mut World,
        kwd: &KwdFile,
        elapsed: Duration,
        max_phases: usize,
        mut can_continue: impl FnMut() -> bool,
        mut after_logic: impl FnMut(u64, &World),
    ) {
        let elapsed = self.effective_elapsed(elapsed);
        for phase in 0..max_phases {
            if !self.clock.due(elapsed) || (phase > 0 && !can_continue()) {
                break;
            }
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
    fn shared_bootstrap_seeds_a_live_clock_and_viewer() {
        use ok_assets::kwd::{BridgeTerrainType, GameMap, Tile};
        let kwd = KwdFile {
            map: Some(GameMap { width: 1, height: 1, tiles: vec![Tile {
                terrain_id: 1, player_id: 3, bridge: BridgeTerrainType::None, unknown: 0,
            }] }),
            terrain_tiles:Some([(1,ok_assets::kwd::terrain::Terrain {
                terrain_id:1, ..Default::default()
            })].into()),
            ..KwdFile::default()
        };
        let config = LevelBootstrap { viewer: 3, room_seed: 12, lobby_roster: None, computer_player: false };
        let (world, simulation) = config.build_local(&kwd).expect("campaign level");
        assert_eq!(world.fog_of_war().unwrap().viewer_id(), 3);
        assert!(simulation.clock.live);
        assert!(config.build_local(&KwdFile::default()).is_none());
    }

    #[test]
    fn logic_precedes_steering_at_shared_boundary() {
        let mut clock = Clock {
            live: false,
            logic_hz: 25,
            logic: 0,
            animation: 0,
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
                animation: 0,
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

    #[test]
    fn phrase_cheat_runs_on_first_unpaused_logic_tick() {
        use crate::cheat_console::CheatType;
        use crate::world::GameResult;

        let (kwd, mut world) = flat_world();
        let mut sim = LevelSimulation::local_session(&world, 0, 3);
        sim.queue_player_action(PlayerWorldAction::Cheat(CheatType::WinLevel));
        sim.set_paused(true, Duration::ZERO);
        sim.advance_frame(&mut world, &kwd, Duration::from_secs(1), |_, _| {});
        assert_eq!(world.game_result(3), GameResult::None);
        sim.set_paused(false, Duration::from_secs(1));
        let mut observed = None;
        sim.advance_to(&mut world, &kwd, Duration::from_secs(2), |tick, world| {
            if observed.is_none() && world.game_result(3) != GameResult::None {
                observed = Some(tick);
            }
        });
        assert_eq!(observed, Some(1));
        assert_eq!(world.game_result(3), GameResult::Won);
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

    #[test]
    fn stale_and_foreign_possession_inputs_do_not_create_or_control_possession() {
        let (kwd, mut world) = flat_world();
        let id = world.push_test_creature([1.0, 1.0], 3, false, true);
        let mut sim = LevelSimulation::local_session(&world, 0, 3);
        let movement = |player| PlayerWorldAction::PossessionMove {
            player, id, direction: [1.0, 0.0], yaw: 0.2, speed: 2.0,
        };
        // An old direction packet must not re-create possession after a release.
        sim.queue_player_action(movement(3));
        sim.process_player_actions(&mut world, &kwd);
        assert!(world.possessed_movement(id).is_none());

        world.keeper_mut(3).unwrap().set_possession(true);
        world.set_possessed_movement(id, [0.0, 0.0], 0.0, 0.0);
        assert_eq!(PossessionInputSnapshot::capture(&world, 3).unwrap().id, id);
        sim.queue_player_action(movement(4));
        sim.queue_player_action(PlayerWorldAction::PossessionAttack { player: 4, id, pressed: true });
        sim.process_player_actions(&mut world, &kwd);
        assert_eq!(world.possessed_movement(id).unwrap().direction, [0.0, 0.0]);
        assert!(!world.possessed_movement(id).unwrap().is_attack_pending());

        sim.queue_player_action(movement(3));
        sim.queue_player_action(PlayerWorldAction::PossessionAttack { player: 3, id, pressed: true });
        sim.queue_player_action(PlayerWorldAction::PossessionCancel { player: 3, id });
        sim.process_player_actions(&mut world, &kwd);
        let movement_state = world.possessed_movement(id).unwrap();
        assert_eq!(movement_state.direction, [0.0, 0.0]);
        assert_eq!(movement_state.rotation, 0.2, "controls arrived in FIFO order");
        assert!(!movement_state.is_attack_pending(), "focus loss must not commit a click");

        assert!(world.end_possession(id));
        sim.queue_player_action(movement(3));
        sim.process_player_actions(&mut world, &kwd);
        assert!(world.possessed_movement(id).is_none());
    }

    #[test]
    fn console_replies_are_ordered_and_exit_does_not_close_a_reopened_session() {
        use crate::cheat_console::{CheatOutcome, ConsoleState};

        let (kwd, mut world) = flat_world();
        let mut sim = LevelSimulation::local_session(&world, 0, 3);
        let mut console = ConsoleState::default();
        console.toggle();
        for (line, expected_submit) in [("help", true), ("clear", true), ("exit", true), ("help", false)] {
            for c in line.chars() {
                console.push_char(c);
            }
            let input = console.take_submission();
            assert_eq!(input.is_some(), expected_submit);
            if let Some(input) = input {
                sim.queue_player_action(PlayerWorldAction::Console(input));
            }
        }
        assert_eq!(console.output(), &[crate::cheat_console::help_text()]);
        assert!(!console.toggle());
        assert!(console.toggle());
        sim.advance_to(&mut world, &kwd, Duration::ZERO, |_, _| {});
        assert!(sim.take_console_outcomes().is_empty());
        sim.advance_to(&mut world, &kwd, Duration::from_secs(1), |_, _| {});
        let replies = sim.take_console_outcomes();
        assert_eq!(replies.len(), 3);
        let observed = replies.into_iter().map(|reply| console.accept_result(reply)).collect::<Vec<_>>();
        assert_eq!(observed, [CheatOutcome::Help, CheatOutcome::Cleared, CheatOutcome::Closed]);
        assert_eq!(console.output(), &["> exit"]);
        assert!(console.is_open());
    }

    #[test]
    fn competing_player_devices_are_applied_in_arrival_order_at_logic_boundary() {
        use crate::researchable::{ResearchableEntity, ResearchableType};
        use ok_assets::kwd::catalog2::{door_flag, Door};

        let (mut kwd, mut world) = flat_world();
        kwd.doors = Some([1, 2].into_iter().map(|id| (id, Door {
            door_id: id, flags: door_flag::IS_BARRICADE, ..Door::default()
        })).collect());
        let keeper = world.keeper_mut(3).unwrap();
        for id in [1, 2] {
            keeper.add_available_researchable(ResearchableEntity::with_discovered(
                id, true, ResearchableType::Door,
            ));
        }
        let mut simulation = LevelSimulation::local_session(&world, 0, 3);
        for id in [2, 1] {
            simulation.queue_player_action(PlayerWorldAction::Door { player: 3, id, tile: (1, 1) });
        }
        assert!(world.doors_at((1, 1)).next().is_none());
        simulation.advance_to(&mut world, &kwd, Duration::ZERO, |_, _| {});
        assert!(world.doors_at((1, 1)).next().is_none());
        simulation.advance_to(&mut world, &kwd, Duration::from_secs(1), |_, _| {});
        let mut placed = world.doors_at((1, 1));
        assert_eq!(placed.next().map(|(_, door)| door.door_id), Some(2));
        assert!(placed.next().is_none());
    }

    #[test]
    fn authoritative_hand_waits_for_tick_and_never_drops_the_next_item_on_retry() {
        use crate::player_hand_input::{HandItem, PickTarget};

        let (kwd, mut world) = flat_world();
        let older = world.push_test_creature([0.0, 0.0], 3, false, true);
        let newer = world.push_test_creature([2.0, 1.0], 3, false, true);
        let mut simulation = LevelSimulation::local_session(&world, 0, 3);
        for id in [older, newer] {
            simulation.queue_player_action(PlayerWorldAction::Hand {
                player: 3,
                input: HandInput::Pick(PickTarget::Creature(id)),
            });
        }
        simulation.advance_to(&mut world, &kwd, Duration::ZERO, |_, _| {});
        assert!(simulation.hand_entries(3).is_empty());
        assert!(!world.creature_is_hand_carried(newer));
        assert!(simulation.take_hand_feedback().is_empty());

        let period = Duration::from_secs_f64(1.0 / f64::from(world.logic_ticks_per_second()));
        simulation.advance_to(&mut world, &kwd, period, |_, _| {});
        let hand = simulation.hand_entries(3);
        assert_eq!(hand.len(), 2);
        assert!(matches!(hand[0].item, HandItem::Creature(id) if id == newer));
        assert!(world.creature_is_hand_carried(newer));
        assert_eq!(simulation.take_hand_feedback(), vec![(3, HandFeedback::Picked); 2]);

        let serial = simulation.hand_entries(3)[0].serial;
        for tile in [(999, 999), (1, 1), (1, 1)] {
            simulation.queue_player_action(PlayerWorldAction::Hand {
                player: 3,
                input: HandInput::Drop { serial, tile, point: [1.25, 0.9], on: None },
            });
        }
        assert_eq!(simulation.hand_entries(3).len(), 2);
        simulation.advance_to(&mut world, &kwd, period * 2, |_, _| {});
        let hand = simulation.hand_entries(3);
        assert_eq!(hand.len(), 1);
        assert!(matches!(hand[0].item, HandItem::Creature(id) if id == older));
        assert!(world.creature_is_hand_carried(older));
        assert!(!world.creature_is_hand_carried(newer));
        let position = world.creature(newer).unwrap().position();
        assert_eq!([position[0], position[2]], [1.25, 0.9]);
        assert_eq!(simulation.take_hand_feedback(), vec![(3, HandFeedback::Dropped { gold: false })]);
    }

    #[test]
    fn keeper_hand_cast_feedback_is_only_sent_for_an_accepted_local_cast() {
        use crate::researchable::ResearchableEntity;
        use ok_assets::kwd::catalog2::{KeeperSpell, Shot};
        let (mut kwd, mut world) = flat_world();
        kwd.keeper_spells = Some([(7, KeeperSpell {
            keeper_spell_id: 7, shot_type_id: 1, mana_cost: 100, cast_rule: 5,
            target_rule: 5, recharge_time: 3.0, ..KeeperSpell::default()
        })].into());
        kwd.shots = Some([(1, Shot::default())].into());
        let keeper = world.keeper_mut(3).unwrap();
        keeper.set_mana(1000);
        keeper.add_available_researchable(ResearchableEntity::player_spell(7, true));
        let mut sim = LevelSimulation::local_session(&world, 0, 3);
        for (player, spell) in [(3, 99), (4, 7), (3, 7), (3, 7)] {
            sim.queue_player_action(PlayerWorldAction::Cast { player, spell, point: [1.,1.], target: None });
        }
        sim.process_player_actions(&mut world, &kwd);
        assert_eq!(sim.take_hand_feedback(), vec![(3, HandFeedback::Cast)]);
        assert!(sim.take_hand_feedback().is_empty());
        assert_eq!(world.keeper(3).unwrap().mana(), 900);
    }

    #[test]
    fn hand_pick_earlier_in_fifo_invalidates_a_targeted_cast() {
        use crate::player_hand_input::PickTarget;
        use crate::researchable::ResearchableEntity;
        use ok_assets::kwd::catalog2::{KeeperSpell, Shot};

        let (mut kwd, mut world) = flat_world();
        let selected = world.push_test_creature([1.0, 1.0], 3, false, true);
        kwd.keeper_spells = Some([(7, KeeperSpell {
            keeper_spell_id: 7, shot_type_id: 1, mana_cost: 100, cast_rule: 5,
            target_rule: 5, ..KeeperSpell::default()
        })].into());
        kwd.shots = Some([(1, Shot::default())].into());
        let keeper = world.keeper_mut(3).unwrap();
        keeper.set_mana(1000);
        keeper.add_available_researchable(ResearchableEntity::player_spell(7, true));

        let mut simulation = LevelSimulation::local_session(&world, 0, 3);
        simulation.queue_player_action(PlayerWorldAction::Hand {
            player: 3, input: HandInput::Pick(PickTarget::Creature(selected)),
        });
        simulation.queue_player_action(PlayerWorldAction::Cast {
            player: 3, spell: 7, point: [1.0, 1.0], target: Some(SpellEntity::Creature(selected)),
        });
        let period = Duration::from_secs_f64(1.0 / f64::from(world.logic_ticks_per_second()));
        simulation.advance_to(&mut world, &kwd, period, |_, _| {});
        assert!(world.creature_is_hand_carried(selected));
        assert_eq!(world.keeper(3).unwrap().mana(), 1000);
        assert!(!world.spell_casts.contains_key(&(3, 7)));
        assert_eq!(simulation.take_hand_feedback(), vec![(3, HandFeedback::Picked)]);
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

    #[test]
    fn live_animation_owns_heart_visibility_and_removes_plugs() {
        use crate::dungeon_heart::{ARCHES_FADE_IN_EFFECT_ID, START_LEVEL_EFFECT_ID};
        use crate::world::OBJECT_ARCHES_ID;
        use ok_assets::kwd::catalog::GameObject;
        use ok_assets::kwd::things::{ObjectThing, Thing};

        let (mut kwd, _) = flat_world();
        kwd.objects = Some([(OBJECT_PLUG_ID, GameObject {
            object_id: OBJECT_PLUG_ID, misc_effect_id: 249, ..GameObject::default()
        })].into());
        kwd.things = Some(vec![Thing::Object(ObjectThing {
            object_id: OBJECT_PLUG_ID, player_id: 3, pos_x: 1, pos_y: 1,
            ..ObjectThing::default()
        })]);
        let mut world = World::new(&kwd, &[3]).unwrap();
        let plug = world.objects().find(|(_, object)| object.object_id == OBJECT_PLUG_ID).unwrap().0;
        let mut simulation = LevelSimulation::local_session(&world, 0, 3);

        assert!(simulation.heart_construction_view().object_visible(OBJECT_PLUG_ID));
        assert!(!simulation.heart_construction_view().object_visible(OBJECT_ARCHES_ID));
        assert_eq!(simulation.step(&mut world, &kwd), LevelPhase::Animation);
        assert!(world.take_generated_effects().iter().any(|e| e.effect_id == START_LEVEL_EFFECT_ID));
        assert_eq!(simulation.step(&mut world, &kwd), LevelPhase::Steering);

        simulation.advance_to(&mut world, &kwd, Duration::from_secs(8), |_, _| {});
        assert!(world.object(plug).is_none());
        assert!(!simulation.heart_construction_view().object_visible(OBJECT_PLUG_ID));
        assert!(!simulation.heart_construction_view().object_visible(OBJECT_ARCHES_ID));
        let effects = world.take_generated_effects();
        assert_eq!(effects.iter().filter(|e| e.effect_id == 249).count(), 1);
        assert!(effects.iter().any(|e| e.effect_id == ARCHES_FADE_IN_EFFECT_ID));

        simulation.advance_to(&mut world, &kwd, Duration::from_secs(12), |_, _| {});
        assert!(simulation.heart_construction_view().object_visible(OBJECT_ARCHES_ID));
        assert!(!world.take_generated_effects().iter().any(|e| e.effect_id == 249));
    }

    #[test]
    fn live_frame_limits_catch_up_but_eventually_runs_every_due_phase() {
        let (kwd, mut world) = flat_world();
        let elapsed = Duration::from_secs(1);
        let mut simulation = LevelSimulation::local_session(&world, 0, 3);
        let mut reference_world = World::new(&kwd, &[3]).unwrap();
        let mut reference = LevelSimulation::local_session(&reference_world, 0, 3);
        let mut expected = Vec::new();
        reference.advance_to(&mut reference_world, &kwd, elapsed, |tick, world| {
            expected.push((tick, world.game_time()));
        });

        let mut actual = Vec::new();
        let mut frames = 0;
        while simulation.clock.due(elapsed) {
            let before = simulation.clock.logic + simulation.clock.animation + simulation.clock.steering;
            simulation.advance_frame(&mut world, &kwd, elapsed, |tick, world| {
                actual.push((tick, world.game_time()));
            });
            let added = simulation.clock.logic + simulation.clock.animation + simulation.clock.steering - before;
            assert!(added > 0 && added <= LIVE_MAX_PHASES_PER_FRAME as u64);
            frames += 1;
            assert!(frames < 200, "the render budget must not starve the clock");
        }
        assert!(frames > 1);
        assert_eq!(actual, expected);
        assert_eq!(simulation.clock.animation, reference.clock.animation);
        assert_eq!(simulation.clock.steering, reference.clock.steering);
    }

    #[test]
    fn live_cpu_budget_always_retires_one_phase_without_skipping_order() {
        let (kwd, mut world) = flat_world();
        let mut simulation = LevelSimulation::local_session(&world, 0, 3);
        let elapsed = Duration::from_millis(500);
        let mut reference = Clock {
            live: true, logic_hz: simulation.clock.logic_hz, logic: 0, animation: 0, steering: 0,
        };

        for _ in 0..8 {
            simulation.advance_budgeted(&mut world, &kwd, elapsed, 12, || false, |_, _| {});
            reference.step();
            assert_eq!((simulation.clock.logic, simulation.clock.animation, simulation.clock.steering), (reference.logic, reference.animation, reference.steering));
        }
        assert!(simulation.clock.due(elapsed), "budget exhaustion preserves the remaining debt");
    }

    #[test]
    fn live_pause_freezes_existing_debt_without_counting_paused_time() {
        let (kwd, mut world) = flat_world();
        let mut simulation = LevelSimulation::local_session(&world, 0, 3);
        let before_pause = Duration::from_millis(500);
        simulation.advance_frame(&mut world, &kwd, before_pause, |_, _| {});
        assert!(simulation.clock.due(before_pause), "the test needs a pre-pause backlog");
        let before = (simulation.clock.logic, simulation.clock.animation, simulation.clock.steering);

        simulation.set_paused(true, before_pause);
        let resume = Duration::from_secs(10);
        simulation.advance_frame(&mut world, &kwd, resume, |_, _| panic!("logic ran while paused"));
        assert_eq!((simulation.clock.logic, simulation.clock.animation, simulation.clock.steering), before);

        simulation.set_paused(false, resume);
        assert_eq!(simulation.effective_elapsed(resume), before_pause);
        while simulation.clock.due(before_pause) {
            simulation.advance_frame(&mut world, &kwd, resume, |_, _| {});
        }
        assert!(!simulation.clock.due(simulation.effective_elapsed(resume)));
        assert!(simulation.clock.logic > before.0);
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
