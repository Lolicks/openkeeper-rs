//! Bounded detached level runtime. It owns the only World on its thread.
//! The ordinary level window starts LiveLevelClient. Only immutable scene
//! observations and reliable commands or one-shot events cross the boundary.
use std::{
    collections::VecDeque,
    io,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU8, Ordering},
        mpsc::{self, Receiver, SyncSender, TrySendError},
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

use ok_assets::kwd::KwdFile;

use crate::{
    GameResult, TriggerEvent, World,
    map_scene_snapshot::{MapSceneSnapshot, MapTileChange},
    cheat_console::ConsoleReply,
    world::WorldCreatureId,
    keeper_cards_snapshot::{CardScope, KeeperCardsSnapshot, HudPanelSnapshot},
    scene_entities::{SceneEntities,CreatureVisuals},
    input_preview::{PickTargets,InputProbe,InputFeedback},
    hover_tooltip::MainTexts,
    dungeon_heart::HeartConstructionView,
    level_simulation::{LevelBootstrap, LevelPhase, LevelSimulation, PlayerWorldAction, PossessionInputSnapshot},
    player_hand_input::{HandEntry, HandFeedback},
    presentation_snapshot::{capture_presentation_doors, PresentedDoor, PresentedEvents},
};

const ACTION_CAPACITY: usize = 64;
/// At most one ordered batch is emitted per logic, animation or steering phase.
/// One second of all three at the level's rate absorbs normal window stalls,
/// including an event on every phase. Cap pathological modded levels: at the
/// high-water mark we pause phase production, never drop or reorder notices.
fn event_capacity(kwd: &KwdFile) -> usize {
    let logic_hz = kwd.level.as_ref().map_or(30, |level| level.ticks_per_sec);
    (usize::from(logic_hz) + 2 * 60 + 1).min(1024)
}
const RECHECK: Duration = Duration::from_millis(4);
const PAUSED_RECHECK: Duration = Duration::from_millis(100);

#[repr(u8)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WorkerLifecycle {
    Starting,
    Running,
    Unavailable,
    Stopped,
    Failed,
}

impl WorkerLifecycle {
    fn load(state: &AtomicU8) -> Self {
        match state.load(Ordering::Acquire) {
            0 => Self::Starting,
            1 => Self::Running,
            2 => Self::Unavailable,
            3 => Self::Stopped,
            _ => Self::Failed,
        }
    }

    fn store(self, state: &AtomicU8) {
        state.store(self as u8, Ordering::Release);
    }
}

struct PublishPanic(Arc<Shared>);
impl Drop for PublishPanic {
    fn drop(&mut self) {
        if thread::panicking() {
            WorkerLifecycle::Failed.store(&self.0.lifecycle);
        }
    }
}

/// Latest view is replaceable; events are not. Readers may hold the old Arc
/// through any number of worker deadlines without locking game state.
#[derive(Debug)]
pub struct SceneSnapshot {
    pub generation: u64,
    pub phase_sequence: u64,
    pub phase: Option<LevelPhase>,
    pub level_elapsed: Duration,
    pub game_time: f64,
    pub result: GameResult,
    pub gem_chase_target: Option<GemChaseTarget>,
    pub gold_mana: Option<(i32, i32)>,
    pub hand: Box<[HandEntry]>,
    pub heart: HeartConstructionView,
    /// The completion time is the first authoritative logic tick with a
    /// terminal result, not the later frame that happened to read it.
    pub first_result: Option<(GameResult, f64)>,
    pub cards: Option<Arc<KeeperCardsSnapshot>>,
    pub entities: Arc<SceneEntities>,
    pub visuals:Arc<CreatureVisuals>,
    pub pick_targets:Arc<PickTargets>,
    pub map: Arc<MapSceneSnapshot>,
    pub hud_panel: Option<Arc<HudPanelSnapshot>>,
    pub possession: Option<PossessionInputSnapshot>,
    pub music: Option<Arc<MusicScene>>,

    /// Continuous view data, not reliable one-shot notices.
    pub presentation_doors: Arc<[PresentedDoor]>,
}

/// Authoritative state of this keeper's gem collector. Films on other maps,
/// losses and victories without a gem need no marker or camera target.
#[derive(Debug, Clone, Copy)]
pub struct GemChaseTarget {
    pub id: WorldCreatureId,
    pub feet: [f32;3],
    pub height: f32,
    pub collected: bool,
    pub beams_ready: bool,
}

/// Immutable sound input; dynamic alliances are sampled at the same boundary
/// as the subjects referenced by the score. No audio device is used here.
#[derive(Debug)]
pub struct MusicScene {
    pub creatures: Vec<(i16, i32, bool, Option<usize>, bool)>,
    pub allies: std::collections::BTreeSet<i16>,
    pub enemies: std::collections::BTreeSet<i16>,
}
impl MusicScene {
    fn capture(world:&World, kwd:&KwdFile, viewer:u8) -> Option<Arc<Self>> {
        let keeper=world.keeper(viewer)?;
        let creatures=world.music_creatures(kwd);
        let owners:std::collections::BTreeSet<_> = creatures.iter().map(|c|c.0).collect();
        let allies=owners.iter().copied().filter(|&id|keeper.is_ally(id)).collect();
        let enemies=owners.iter().copied().filter(|&id|keeper.is_enemy(id)).collect();
        Some(Arc::new(Self {creatures,allies,enemies}))
    }
}

/// Facts for one-shot camera/flower effects must describe the phase that
/// generated them even if the creature has moved or disappeared meanwhile.
#[derive(Debug, Default)]
pub struct TriggerFacts {
    pub possessing: bool,
    pub flowers: Vec<WorldCreatureId>,
    pub targets: Vec<(WorldCreatureId,[f32;2])>,
}
impl TriggerFacts {
    fn capture(events:&[TriggerEvent], world:&World, viewer:u8) -> Self {
        if events.is_empty() {return Self::default()}
        let mut s=Self {possessing: PossessionInputSnapshot::capture(world, viewer).is_some(), ..Self::default()};
        for e in events {
            match e {
                TriggerEvent::ShowHealthFlower{creature_id:id,..} =>
                    if world.visible_creatures().any(|(x,c)| x==*id && c.health.is_some()) {s.flowers.push(*id)},
                TriggerEvent::ZoomToCreature{creature_id:id,..} =>
                    if let Some(c)=world.creature(*id) {s.targets.push((*id,c.pose.position))},
                _=>{}
            }
        }
        s
    }
}

#[derive(Debug)]
pub struct EventBatch {
    pub generation: u64,
    pub phase_sequence: u64,
    pub trigger: Vec<TriggerEvent>,
    pub trigger_facts: TriggerFacts,
    pub pending_transition:Option<u64>,
    pub map_changes: Vec<MapTileChange>,
    pub console: Vec<ConsoleReply>,
    pub visuals:Option<Arc<CreatureVisuals>>,
    pub slap_flags: Vec<u32>,

    /// Owner facts captured after the producing phase. Never use the
    /// independently updated latest view to re-filter these one-shots.
    pub presentation: PresentedEvents,
    pub hand: Vec<(u8, HandFeedback)>,
    /// Recorded at the producing phase so a skipped view never loses a room
    /// rebuild or a reveal/conceal notification. Preserve original dirty order.
    pub dirty_tiles: Vec<(u16, u16)>,
}

impl EventBatch {
    fn drain(
        generation: u64, phase_sequence: u64, world: &mut World, sim: &mut LevelSimulation,
        kwd: &KwdFile, viewer: u8,
    ) -> Self {
        let drained = world.take_presentation_events();
        let trigger=sim.take_trigger_events();
        let trigger_facts=TriggerFacts::capture(&trigger,world,viewer);
        let hand=sim.take_hand_feedback();
        let slap_flags=hand.iter().map(|(_,e)| match e {
            HandFeedback::Slapped{effect:Some((_,p,_))}=>crate::presentation_snapshot::terrain_flags_at(world,kwd,*p),
            _=>0,
        }).collect();
        Self {
            generation, phase_sequence, trigger, trigger_facts, slap_flags, pending_transition:sim.pending_transition(),
            console: sim.take_console_outcomes(), map_changes:Vec::new(),visuals:None,
            presentation: PresentedEvents::capture(world, kwd, viewer, drained),
            hand,
            dirty_tiles: world.drain_dirty_tiles(),
        }
    }

    fn is_empty(&self) -> bool {
        self.trigger.is_empty() && self.presentation.is_empty() && self.hand.is_empty() && self.dirty_tiles.is_empty() && self.map_changes.is_empty() && self.console.is_empty() && self.visuals.is_none()
    }
}

#[derive(Default)]
struct Shared {
    lifecycle: AtomicU8,
    stop: AtomicBool,
    pause_requested: AtomicBool,
    pause_applied: AtomicBool,
    backpressured: AtomicBool,
    view: Mutex<Option<Arc<SceneSnapshot>>>,
    probe:Mutex<(u64,Option<InputProbe>)>,
    feedback:Mutex<Option<(u64,Arc<InputFeedback>)>>,

}

impl Shared {
    fn publish(&self, value: SceneSnapshot) {
        let view = Arc::new(value);
        // An old, potentially large snapshot must not be destroyed under the
        // publication lock.
        let old = {
            let mut latest = self.view.lock().expect("latest scene read-model mutex");
            latest.replace(view)
        };
        drop(old);
    }
}

struct Outbox {
    sender: SyncSender<EventBatch>,
    pending: Option<EventBatch>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Delivery { Ready, Blocked, Closed }

impl Outbox {
    fn flush(&mut self) -> Delivery {
        let Some(next) = self.pending.take() else { return Delivery::Ready };
        match self.sender.try_send(next) {
            Ok(()) => Delivery::Ready,
            Err(TrySendError::Full(next)) => {
                self.pending = Some(next);
                Delivery::Blocked
            }
            Err(TrySendError::Disconnected(_)) => Delivery::Closed,
        }
    }
}


pub struct LiveLevelWorker {
    shared: Arc<Shared>,
    actions: SyncSender<PlayerWorldAction>,
    ready: Option<Receiver<()>>,
    events: Receiver<EventBatch>,
    thread: Option<JoinHandle<()>>,
}

impl LiveLevelWorker {
    pub fn start(generation: u64, kwd: Arc<KwdFile>, setup: LevelBootstrap) -> io::Result<Self> {
        let viewer = setup.viewer;
        let capacity = event_capacity(&kwd);
        Self::spawn_paused(generation, kwd, viewer, capacity, false, MainTexts::default(),move |kwd| setup.build_local(kwd))
    }

    #[cfg(test)]
    fn spawn(
        generation: u64, kwd: Arc<KwdFile>, viewer: u8, event_capacity: usize,
        initialize: impl FnOnce(&KwdFile) -> Option<(World, LevelSimulation)> + Send + 'static,
    ) -> io::Result<Self> {
        Self::spawn_paused(generation, kwd, viewer, event_capacity, false, MainTexts::default(),initialize)
    }

    fn spawn_paused(
        generation: u64, kwd: Arc<KwdFile>, viewer: u8, event_capacity: usize, initially_paused: bool,texts:MainTexts,
        initialize: impl FnOnce(&KwdFile) -> Option<(World, LevelSimulation)> + Send + 'static,
    ) -> io::Result<Self> {
        let shared = Arc::new(Shared::default());
        shared.pause_requested.store(initially_paused, Ordering::Release);
        let inner = Arc::clone(&shared);
        let (actions, action_rx) = mpsc::sync_channel(ACTION_CAPACITY);
        let (ready_tx, ready) = mpsc::sync_channel(1);
        let (outbound, events) = mpsc::sync_channel(event_capacity);
        let thread = thread::Builder::new().name("openkeeper-level-simulation".into()).spawn(move || {
            let _guard = PublishPanic(Arc::clone(&inner));
            // World is not Send (among other things, legacy breach handlers).
            // It is constructed and destroyed on the same authority thread.
            let Some((mut world, sim)) = initialize(&kwd) else {
                WorkerLifecycle::Unavailable.store(&inner.lifecycle);
                return;
            };
            let presentation_doors = capture_presentation_doors(&world, viewer).into();
            let cards = KeeperCardsSnapshot::capture(&world, &kwd, viewer, CardScope::All).map(Arc::new);
            let entities = Arc::new(SceneEntities::capture(&world, viewer));
            let visuals=Arc::new(CreatureVisuals::capture(&world,&kwd));
            let pick_targets=Arc::new(PickTargets::capture(&world,&kwd,viewer));
            let map=Arc::new(MapSceneSnapshot::start(&mut world,&kwd,viewer));
            let hud_panel=HudPanelSnapshot::capture(&world,viewer).map(Arc::new);
            let music=MusicScene::capture(&world,&kwd,viewer);
            WorkerCore {map, hud_panel, music,texts,visuals,pick_targets,
                world, sim, kwd, generation, viewer, presentation_doors, cards, entities, first_result: None,
                action_rx, ready_tx, shared: Arc::clone(&inner),
                outbox: Outbox { sender: outbound, pending: None },
            }.run();
            WorkerLifecycle::Stopped.store(&inner.lifecycle);
        })?;
        Ok(Self { shared, actions, ready: Some(ready), events, thread: Some(thread) })
    }

    pub fn lifecycle(&self) -> WorkerLifecycle { WorkerLifecycle::load(&self.shared.lifecycle) }

    pub fn latest(&self) -> Option<Arc<SceneSnapshot>> {
        self.shared.view.lock().expect("latest scene read-model mutex").clone()
    }

    /// Full is observable so the window can keep/retry the input, not silently lose it.
    pub fn try_action(&self, action: PlayerWorldAction) -> Result<(), TrySendError<PlayerWorldAction>> {
        let result = self.actions.try_send(action);
        self.wake();
        result
    }

    /// Consume once in FIFO order. Keeping/dropping/reusing a scene view
    /// has no bearing on whether a reliable batch is still unread.
    pub fn try_event(&self) -> Option<EventBatch> {
        let event = self.events.try_recv().ok()?;
        self.wake();
        Some(event)
    }

    pub fn request_pause(&self, paused: bool) {
        if self.shared.pause_requested.swap(paused, Ordering::AcqRel)!=paused {self.wake();}

    }

    pub fn pause_applied(&self) -> bool { self.shared.pause_applied.load(Ordering::Acquire) }
    pub fn backpressured(&self) -> bool { self.shared.backpressured.load(Ordering::Acquire) }

    fn wake(&self) {
        if let Some(worker) = &self.thread { worker.thread().unpark(); }
    }

    pub fn stop(&mut self) {
        self.shared.stop.store(true, Ordering::Release);
        self.wake();
        if let Some(worker) = self.thread.take() { let _ = worker.join(); }
    }
}

impl Drop for LiveLevelWorker {
    fn drop(&mut self) { self.stop(); }
}

/// Frame-facing owner of exactly one active worker. Commands have one FIFO,
/// including transition acknowledgements. A full worker queue never drops a click.
pub struct LiveLevelClient {
    worker: LiveLevelWorker,
    pending: VecDeque<PlayerWorldAction>,
    next_event: Option<EventBatch>,
    last_event_seq: u64,
}

pub struct ClientFrame {
    pub view: Arc<SceneSnapshot>,
    pub events: Vec<EventBatch>,
}

impl LiveLevelClient {
    /// Startup matches the old synchronous initial world construction, but takes
    /// place on the sole writer. No simulation time elapses while D3D loads.
    pub fn open(generation: u64, kwd: Arc<KwdFile>, setup: LevelBootstrap)
        -> io::Result<(Self, Arc<SceneSnapshot>)> {
        Self::open_with_texts(generation,kwd,setup,MainTexts::default())
    }

    pub fn open_with_texts(generation:u64,kwd:Arc<KwdFile>,setup:LevelBootstrap,texts:MainTexts)
        -> io::Result<(Self, Arc<SceneSnapshot>)> {
        let viewer = setup.viewer;
        let capacity = event_capacity(&kwd);
        let mut worker = LiveLevelWorker::spawn_paused(generation, kwd, viewer, capacity, true,texts,
            move |kwd| setup.build_local(kwd))?;
        let ready = worker.ready.take().expect("worker initialization receiver");
        if ready.recv().is_err() {
            return Err(io::Error::other(format!("initial world unavailable ({:?})", worker.lifecycle())));
        }
        let first = worker.latest().ok_or_else(|| io::Error::other("no initial world view"))?;
        Ok((Self { worker, pending: VecDeque::new(), next_event: None, last_event_seq: 0 }, first))
    }

    /// Hover has latest-wins semantics, unlike clicks. Changing the key
    /// invalidates a previous answer even for a quick A->B->A movement.
    pub fn request_preview(&self,probe:Option<InputProbe>){
        let mut entry=self.worker.shared.probe.lock().expect("hover probe");
        if entry.1!=probe {entry.0=entry.0.wrapping_add(1);entry.1=probe; drop(entry);self.worker.wake();}
    }

    pub fn preview(&self)->Option<Arc<InputFeedback>>{
        let probe=*self.worker.shared.probe.lock().expect("hover probe");
        let answer=self.worker.shared.feedback.lock().expect("hover feedback");
        answer.as_ref().filter(|(id,value)|*id==probe.0 && Some(value.probe)==probe.1).map(|(_,value)|Arc::clone(value))
    }

    pub fn set_paused(&self, paused: bool) { self.worker.request_pause(paused); }

    /// A full channel applies backpressure to this client FIFO. Only a terminal
    /// worker rejects input; the scene must surface that error and stop.
    pub fn queue(&mut self, action: PlayerWorldAction) -> Result<(), WorkerLifecycle> {
        self.pending.push_back(action);
        self.flush()
    }

    fn flush(&mut self) -> Result<(), WorkerLifecycle> {
        let state = self.worker.lifecycle();
        if state != WorkerLifecycle::Running { return Err(state); }
        while let Some(action) = self.pending.pop_front() {
            match self.worker.try_action(action) {
                Ok(()) => (),
                Err(TrySendError::Full(action)) => {
                    self.pending.push_front(action);
                    break;
                }
                Err(TrySendError::Disconnected(action)) => {
                    self.pending.push_front(action);
                    return Err(self.worker.lifecycle());
                }
            }
        }
        Ok(())
    }

    /// Poll once per render frame. An event published concurrently ahead of
    /// this immutable view stays pending; no one-shot can precede its world.
    pub fn poll(&mut self) -> Result<ClientFrame, WorkerLifecycle> {
        self.flush()?;
        let view = self.worker.latest().ok_or(WorkerLifecycle::Unavailable)?;
        let mut events = Vec::new();
        while let Some(event) = self.next_event.take().or_else(|| self.worker.try_event()) {
            if event.phase_sequence > view.phase_sequence {
                self.next_event = Some(event);
                break;
            }
            if event.generation != view.generation || event.phase_sequence <= self.last_event_seq {
                return Err(WorkerLifecycle::Failed);
            }
            self.last_event_seq = event.phase_sequence;
            events.push(event);
        }
        Ok(ClientFrame { view, events })
    }
}

/// Keep the cadence under normal jitter. After a stall, rebase to the next
/// ordinary interval rather than run a burst of historical phase deadlines.
/// No logical phases are skipped and their order cannot change.
fn next_wall_deadline(current: Instant, phase_gap: Duration, now: Instant) -> Instant {
    let regular = current + phase_gap;
    if !phase_gap.is_zero() && regular <= now {
        now + phase_gap
    } else {
        regular
    }
}

struct WorkerCore {
    world: World,
    sim: LevelSimulation,
    kwd: Arc<KwdFile>,
    generation: u64,
    viewer: u8,
    cards: Option<Arc<KeeperCardsSnapshot>>,
    entities: Arc<SceneEntities>,
    map: Arc<MapSceneSnapshot>,
    visuals:Arc<CreatureVisuals>,
    pick_targets:Arc<PickTargets>,
    texts:MainTexts,
    hud_panel: Option<Arc<HudPanelSnapshot>>,
    music: Option<Arc<MusicScene>>,
    first_result: Option<(GameResult, f64)>,
    presentation_doors: Arc<[PresentedDoor]>,
    action_rx: Receiver<PlayerWorldAction>,
    ready_tx: SyncSender<()>,
    shared: Arc<Shared>,
    outbox: Outbox,
}

impl WorkerCore {
    fn publish(&self, phase_sequence: u64, phase: Option<LevelPhase>, level_elapsed: Duration) {
        let result = self.world.game_result(self.viewer);
        let gem_chase_target = if result == GameResult::Won {
            self.world.portal_gem_fetcher(self.viewer)
                .and_then(|id| {
                    let c = self.world.creature(id)?;
                    (c.condition == crate::world::CreatureCondition::Mobile && !c.hand_carried())
                        .then(|| GemChaseTarget {id, feet:c.position(), height:c.height,
                            collected:self.world.portal_gem_collected_by(id),
                            beams_ready:self.world.portal_gem_beams_ready(id)})
                })
        } else { None };
        self.shared.publish(SceneSnapshot {
            generation: self.generation,
            phase_sequence,
            phase,
            level_elapsed,
            game_time: self.world.game_time(),
            result, gem_chase_target,
            gold_mana: self.world.keeper(self.viewer).map(|keeper| (keeper.gold(), keeper.mana())),
            hand: self.sim.hand_entries(self.viewer).into(),
            heart: self.sim.heart_construction_view(),
            presentation_doors: Arc::clone(&self.presentation_doors),
            cards: self.cards.clone(),
            entities: Arc::clone(&self.entities),
            visuals:Arc::clone(&self.visuals),pick_targets:Arc::clone(&self.pick_targets),
            map: Arc::clone(&self.map), hud_panel: self.hud_panel.clone(), music:self.music.clone(),
            possession:PossessionInputSnapshot::capture(&self.world,self.viewer),
            first_result: self.first_result,
        });
    }

    fn run(mut self) {
        let mut seq = 0;
        let mut last_elapsed = Duration::ZERO;
        let mut paused = false;
        let mut pause_remaining = Duration::ZERO;
        let mut blocked = false;
        let mut deferred_view=None;
        let mut last_probe=None;
        let mut due = Instant::now() + self.sim.next_live_phase().0;
        self.publish(seq, None, last_elapsed);
        WorkerLifecycle::Running.store(&self.shared.lifecycle);
        let _ = self.ready_tx.try_send(());

        while !self.shared.stop.load(Ordering::Acquire) {
            let probe=*self.shared.probe.lock().expect("hover probe");
            if last_probe!=Some((probe.0,self.world.game_time().to_bits())) {
                let answer=probe.1.map(|p|(probe.0,Arc::new(InputFeedback::capture(p,&self.world,&self.sim,&self.kwd,&self.texts,self.viewer))));
                *self.shared.feedback.lock().expect("hover feedback")=answer;
                last_probe=Some((probe.0,self.world.game_time().to_bits()));
            }
            let requested = self.shared.pause_requested.load(Ordering::Acquire);
            if requested != paused {
                paused = requested;
                let now = Instant::now();
                if paused {
                    pause_remaining = due.saturating_duration_since(now);
                } else {
                    due = now + pause_remaining;
                }
                self.shared.pause_applied.store(paused, Ordering::Release);
            }

            match self.outbox.flush() {
                Delivery::Closed => break,
                Delivery::Blocked => {
                    blocked = true;
                    self.shared.backpressured.store(true, Ordering::Release);
                    thread::park_timeout(RECHECK);
                    continue;
                }
                Delivery::Ready => {
                    self.shared.backpressured.store(false,Ordering::Release);
                    if let Some((number,phase,time))=deferred_view.take() {self.publish(number,Some(phase),time);}
                }
            }

            let (elapsed, expected_phase) = self.sim.next_live_phase();
            if blocked {
                due = Instant::now() + elapsed.saturating_sub(last_elapsed);
                blocked = false;
            }
            if paused {
                thread::park_timeout(PAUSED_RECHECK);
                continue;
            }
            let now = Instant::now();
            if now < due {
                thread::park_timeout(due - now);
                continue;
            }

            if matches!(expected_phase, LevelPhase::Logic(_)) {
                // Bound work even if input is produced concurrently faster than
                // the worker consumes it. Preserve the FIFO at the next logic boundary.
                for _ in 0..ACTION_CAPACITY {
                    match self.action_rx.try_recv() {
                        Ok(action) => self.sim.queue_player_action(action),
                        Err(_) => break,
                    }
                }
            }
            let phase = self.sim.run_live_phase(&mut self.world, &self.kwd);
            debug_assert_eq!(phase, expected_phase);
            seq += 1;
            last_elapsed = elapsed;
            let mut events = EventBatch::drain(
                self.generation, seq, &mut self.world, &mut self.sim, &self.kwd, self.viewer,
            );
            events.map_changes=Arc::make_mut(&mut self.map).observe(&mut self.world,&self.kwd,self.viewer,&events.dirty_tiles,phase);
            // Door states and fog change at the world logic boundary. Do
            // not scan all doors in animation and steering-only publications.
            if matches!(phase, LevelPhase::Logic(_)) {
                self.hud_panel=HudPanelSnapshot::capture(&self.world,self.viewer).map(Arc::new);
                self.visuals=Arc::new(CreatureVisuals::capture(&self.world,&self.kwd));
                events.visuals=Some(Arc::clone(&self.visuals));
                self.pick_targets=Arc::new(PickTargets::capture(&self.world,&self.kwd,self.viewer));
                self.music=MusicScene::capture(&self.world,&self.kwd,self.viewer);
                self.presentation_doors = capture_presentation_doors(&self.world, self.viewer).into();
                self.cards = KeeperCardsSnapshot::capture(&self.world, &self.kwd, self.viewer, CardScope::All).map(Arc::new);
                if self.first_result.is_none() {
                    let result = self.world.game_result(self.viewer);
                    if result != GameResult::None {
                        self.first_result = Some((result, self.world.game_time()));
                    }
                }
            }
            // A viewer only needs the final pose of tied phases. No boresight,
            // movement logic or simulation RNG is owned by this projection.
            if self.sim.next_live_phase().0 > elapsed {
                self.entities = Arc::new(SceneEntities::capture(&self.world, self.viewer));
            }
            if !events.is_empty() {
                debug_assert!(self.outbox.pending.is_none());
                self.outbox.pending = Some(events);
                // Normally the reliable payload is visible before the associated
                // view. A full outbox retains this payload without advancing again.
                match self.outbox.flush() {
                    Delivery::Closed=>break,
                    Delivery::Blocked=>{deferred_view=Some((seq,phase,elapsed));blocked=true;continue;},
                    Delivery::Ready=>{}
                }
            }
            self.publish(seq, Some(phase), elapsed);
            due = next_wall_deadline(due, self.sim.next_live_phase().0.saturating_sub(elapsed), Instant::now());
        }
        self.shared.backpressured.store(false, Ordering::Release);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ok_assets::kwd::{terrain::{terrain_flag, Terrain}, BridgeTerrainType, GameMap, Tile};
    use crate::world::{GameEvent, GameEventType};


    fn fixture() -> Arc<KwdFile> {
        Arc::new(presentation_fixture())
    }

    fn setup() -> LevelBootstrap {
        LevelBootstrap { viewer: 3, room_seed: 22, lobby_roster: None,computer_player:false }
    }

    fn wait_until(condition: impl Fn() -> bool) {
        let begin = Instant::now();
        while !condition() {
            assert!(begin.elapsed() < Duration::from_secs(3), "worker did not reach expected state");
            thread::sleep(Duration::from_millis(1));
        }
    }

    #[test]
    fn idle_worker_publishes_without_window_and_pause_freezes_sequence() {
        let mut worker = LiveLevelWorker::start(7, fixture(), setup()).unwrap();
        wait_until(|| worker.latest().is_some_and(|snapshot| snapshot.phase_sequence >= 2));
        let before = worker.latest().unwrap();
        worker.request_pause(true);
        wait_until(|| worker.pause_applied());
        let paused = worker.latest().unwrap();
        assert_eq!(paused.generation, 7);
        assert!(paused.phase_sequence >= before.phase_sequence);
        thread::sleep(Duration::from_millis(50));
        assert_eq!(worker.latest().unwrap().phase_sequence, paused.phase_sequence);
        worker.request_pause(false);
        wait_until(|| worker.latest().unwrap().phase_sequence > paused.phase_sequence);
        assert!(worker.latest().unwrap().level_elapsed >= paused.level_elapsed);
        worker.stop();
        assert_eq!(worker.lifecycle(), WorkerLifecycle::Stopped);
    }

    #[test]
    fn invalid_start_and_panic_are_terminal_without_fallback() {
        let mut unavailable = LiveLevelWorker::start(5, Arc::new(KwdFile::default()), setup()).unwrap();
        wait_until(|| unavailable.lifecycle() == WorkerLifecycle::Unavailable);
        assert!(unavailable.latest().is_none());
        unavailable.stop();
        let mut broken = LiveLevelWorker::spawn(5, fixture(), 3, 8, |_| panic!("test initializer")).unwrap();
        wait_until(|| broken.lifecycle() == WorkerLifecycle::Failed);
        assert!(broken.latest().is_none());
        broken.stop();
    }

    fn presentation_fixture() -> KwdFile {
        // Fog always masks the outer border; both cells below are interior.
        KwdFile {
            map: Some(GameMap {
                width: 4, height: 3,
                tiles: (0..12).map(|index| Tile {
                    terrain_id: 1, player_id: if index == 5 { 3 } else { 2 },
                    bridge: BridgeTerrainType::None, unknown: 0,
                }).collect(),
            }),
            players: Some([2, 3].map(|id| (id, ok_assets::kwd::catalog::Player { player_id: id, ..Default::default() })).into()),
            terrain_tiles: Some([(1, Terrain {
                terrain_id: 1, flags: terrain_flag::SOLID | terrain_flag::OWNABLE,
                ..Terrain::default()
            })].into()),
            ..KwdFile::default()
        }
    }

    fn emit_pair(world: &mut World, x: u16, effect: u16) {
        world.emit_game_event(GameEvent::new(GameEventType::CreatureLand)
            .at_tile((x, 1)).to_player(3));
        world.emit_generated_effect(effect, [f32::from(x), 1.0, 1.0], 0.25);
    }

    fn assert_cue(events: &PresentedEvents, index: usize, x: u16, effect: u16, visible: bool) {
        let sound = &events.gameplay[index];
        assert_eq!(sound.event.event_type, GameEventType::CreatureLand);
        assert_eq!(sound.event.player, Some(3));
        assert_eq!(sound.tile, Some((x, 1)));
        assert_eq!(sound.visible, Some(visible));
        assert_eq!(sound.landing.unwrap().terrain_id, Some(1));
        let effect_cue = &events.effects[index];
        assert_eq!(effect_cue.event.effect_id, effect);
        assert_eq!(effect_cue.event.yaw, 0.25);
        assert_eq!(effect_cue.terrain_flags, terrain_flag::SOLID | terrain_flag::OWNABLE);
        assert_eq!(effect_cue.visible, visible);
    }

    #[test]
    fn newer_and_reused_views_neither_consume_nor_repeat_one_shots() {
        let mut worker = LiveLevelWorker::spawn(5, Arc::new(presentation_fixture()), 3, 8, |kwd| {
            let mut world = World::new(kwd, &[2, 3])?;
            world.enable_fog_of_war(kwd, 3);
            assert!(world.is_visible(1, 1));
            assert!(!world.is_visible(2, 1));
            emit_pair(&mut world, 1, 100);
            emit_pair(&mut world, 2, 101);
            let simulation = LevelSimulation::local_session(&world, 5, 3);
            Some((world, simulation))
        }).unwrap();
        wait_until(|| worker.latest().is_some_and(|view| view.phase_sequence >= 4));
        worker.request_pause(true);
        wait_until(|| worker.pause_applied());
        let latest = worker.latest().unwrap();
        assert!(Arc::ptr_eq(&latest, &worker.latest().unwrap()));
        let emitted = worker.try_event().unwrap();
        assert!(emitted.phase_sequence < latest.phase_sequence);
        assert_eq!(emitted.generation, latest.generation);
        assert_eq!(emitted.presentation.viewer, 3);
        assert_eq!(emitted.presentation.gameplay.len(), 2);
        assert_eq!(emitted.presentation.effects.len(), 2);
        assert_cue(&emitted.presentation, 0, 1, 100, true);
        assert_cue(&emitted.presentation, 1, 2, 101, false);
        // Other notices (e.g. fog dirties) are valid; only the original
        // effects and CreatureLand cues must not be replayed from a reused view.
        while let Some(batch) = worker.try_event() {
            assert!(batch.presentation.effects.iter().all(|e| !matches!(e.event.effect_id, 100 | 101)));
            assert!(batch.presentation.gameplay.iter().all(|e| e.event.event_type != GameEventType::CreatureLand));
        }
        assert!(Arc::ptr_eq(&latest, &worker.latest().unwrap()));
        worker.stop();
    }

    #[test]
    fn outbox_keeps_order_and_authoritative_fog_through_backpressure() {
        let kwd = presentation_fixture();
        let mut world = World::new(&kwd, &[2, 3]).unwrap();
        world.enable_fog_of_war(&kwd, 3);
        assert!(world.is_visible(1, 1));
        assert!(!world.is_visible(2, 1));
        let mut sim = LevelSimulation::local_session(&world, 5, 3);
        let (sender, receiver) = mpsc::sync_channel(1);
        emit_pair(&mut world, 1, 100);
        let batch = EventBatch::drain(4, 2, &mut world, &mut sim, &kwd, 3);
        let mut outbox = Outbox { sender, pending: Some(batch) };
        assert_eq!(outbox.flush(), Delivery::Ready);
        emit_pair(&mut world, 2, 101);
        outbox.pending = Some(EventBatch::drain(4, 3, &mut world, &mut sim, &kwd, 3));
        assert_eq!(outbox.flush(), Delivery::Blocked);
        assert_eq!(outbox.flush(), Delivery::Blocked);
        let first = receiver.try_recv().unwrap();
        assert_eq!(first.phase_sequence, 2);
        assert_cue(&first.presentation, 0, 1, 100, true);
        assert_eq!(outbox.flush(), Delivery::Ready);
        // Consumer still hasn't taken phase 3. Phase 4 uses newer fog;
        // retry cannot retroactively reveal phase 3's audio/visual event.
        world.disable_fog_of_war();
        assert!(world.is_visible(2, 1));
        emit_pair(&mut world, 2, 102);
        outbox.pending = Some(EventBatch::drain(4, 4, &mut world, &mut sim, &kwd, 3));
        assert_eq!(outbox.flush(), Delivery::Blocked);
        let hidden = receiver.try_recv().unwrap();
        assert_eq!(hidden.phase_sequence, 3);
        assert_cue(&hidden.presentation, 0, 2, 101, false);
        assert_eq!(outbox.flush(), Delivery::Ready);
        let revealed = receiver.try_recv().unwrap();
        assert_eq!(revealed.phase_sequence, 4);
        assert_cue(&revealed.presentation, 0, 2, 102, true);
        assert!(receiver.try_recv().is_err());
        assert!(EventBatch::drain(4, 5, &mut world, &mut sim, &kwd, 3).is_empty());
    }

    fn eventful_fixture() -> Arc<KwdFile> {
        use ok_assets::kwd::things::{EffectGenerator, Thing};
        let mut kwd = presentation_fixture();
        kwd.terrain_tiles.as_mut().unwrap().get_mut(&1).unwrap().flags = terrain_flag::OWNABLE;
        kwd.things = Some(vec![Thing::EffectGenerator(EffectGenerator {
            id: 1, pos_x: 1, pos_y: 1, effect_ids: [55; 4], frequency: 0,
            ..EffectGenerator::default()
        })]);
        Arc::new(kwd)
    }

    #[test]
    fn paused_consumer_does_not_freeze_an_eventful_world_or_lose_events() {
        let mut worker = LiveLevelWorker::start(73, eventful_fixture(), setup()).unwrap();
        wait_until(|| worker.lifecycle() == WorkerLifecycle::Running);
        // No frame, snapshot read, receive or wake for the duration of a bad frame.
        thread::sleep(Duration::from_millis(500));
        // A starved CI worker may take longer to schedule. Never poll its event queue here.
        wait_until(|| worker.latest().is_some_and(|view| view.game_time >= 0.34));
        worker.request_pause(true);
        wait_until(|| worker.pause_applied());
        let frozen = worker.latest().unwrap();
        assert!(!worker.backpressured());
        let mut seq = 0;
        let mut ticks = Vec::new();
        while let Some(batch) = worker.try_event() {
            assert_eq!(batch.generation, 73);
            assert!(batch.phase_sequence > seq && batch.phase_sequence <= frozen.phase_sequence);
            seq = batch.phase_sequence;
            if !batch.presentation.effects.is_empty() {
                assert_eq!(batch.presentation.effects.len(), 1);
                assert_eq!(batch.presentation.effects[0].event.effect_id, 55);
                ticks.push((batch.presentation.game_time * 30.0).round() as u64);
            }
        }
        let expected = (frozen.game_time * 30.0).round() as u64;
        assert!(expected > 8, "must actually overflow the old eight-slot queue");
        assert_eq!(ticks, (1..=expected).collect::<Vec<_>>());
        worker.stop();
        assert_eq!(worker.lifecycle(), WorkerLifecycle::Stopped);
    }

    #[test]
    fn ordinary_client_boot_leaves_simulation_frozen_until_window_is_ready() {
        let (mut client, initial) = LiveLevelClient::open(12, eventful_fixture(), setup()).unwrap();
        assert_eq!(initial.generation, 12);
        thread::sleep(Duration::from_millis(64));
        assert_eq!(client.poll().unwrap().view.phase_sequence, 0);
        // More actions than one channel can hold. They must survive without
        // blocking the window until the worker is ready for subsequent batches.
        for _ in 0..(ACTION_CAPACITY + 11) {
            client.queue(PlayerWorldAction::TransitionFinished).unwrap();
        }
        assert_eq!(client.pending.len(), 11);
        client.set_paused(false);
        let begin = Instant::now();
        loop {
            let frame = client.poll().unwrap();
            assert!(frame.events.iter().all(|batch| batch.phase_sequence <= frame.view.phase_sequence));
            if client.pending.is_empty() && frame.view.game_time >= 0.1 { break; }
            assert!(begin.elapsed() < Duration::from_secs(3));
            thread::sleep(Duration::from_millis(1));
        }
    }

    #[test]
    fn ordinary_client_retries_saturated_console_input_and_retires_level_state() {
        use crate::cheat_console::{CheatOutcome,ConsoleState};
        let (mut session, before)=LiveLevelClient::open(80,fixture(),setup()).unwrap();
        let mut console=ConsoleState::default();
        console.toggle();
        // Two queues fill while no logic is running. Each echoed outcome
        // distinguishes accepted order from a retry, a repeat or a silent loss.
        let count=ACTION_CAPACITY*2+5;
        for i in 0..count {
            for ch in (if i%2==0 {"help"} else {"clear"}).chars(){console.push_char(ch);}
            session.queue(PlayerWorldAction::Console(console.take_submission().unwrap())).unwrap();
        }
        assert_eq!(session.pending.len(),count-ACTION_CAPACITY);
        session.set_paused(false);
        let mut replies=Vec::new();
        let start=Instant::now();
        while replies.len()<count {
            let frame=session.poll().unwrap();
            for e in frame.events {
                assert_eq!(e.generation,80);
                replies.extend(e.console.into_iter().map(|r|console.accept_result(r)));
            }
            assert!(start.elapsed()<Duration::from_secs(4));
            thread::sleep(Duration::from_millis(2));
        }
        assert_eq!(replies.len(),count);
        for (i,v) in replies.into_iter().enumerate(){assert_eq!(v,if i%2==0 {CheatOutcome::Help} else {CheatOutcome::Cleared});}
        session.set_paused(true);
        wait_until(||session.worker.pause_applied());
        for ch in "help".chars(){console.push_char(ch);}
        session.queue(PlayerWorldAction::Console(console.take_submission().unwrap())).unwrap();
        // Window teardown waits for the old thread; the old generation's queued command
        // cannot run in the next map. A retained immutable view remains valid.
        drop(session);
        assert_eq!((before.generation,before.phase_sequence),(80,0));
        let (mut replacement,initial)=LiveLevelClient::open(81,fixture(),setup()).unwrap();
        assert_eq!((initial.generation,initial.phase_sequence),(81,0));
        replacement.set_paused(false);
        wait_until(||replacement.worker.latest().is_some_and(|v|v.game_time>0.1));
        let frame=replacement.poll().unwrap();
        assert!(frame.events.iter().all(|e|e.generation==81 && e.console.is_empty()));
    }

    #[test]
    fn paused_preview_is_latest_wins_and_level_scoped_without_triggering_actions() {
        use crate::input_preview::PreviewTool;
        let (session,initial)=LiveLevelClient::open(89,fixture(),setup()).unwrap();
        let a=InputProbe{tile:(1,1),start:(1,1),end:(1,1),hovered:None,tool:PreviewTool::None,hand_serial:None};
        let b=InputProbe{tile:(0,0),..a};
        session.request_preview(Some(a));
        wait_until(||session.preview().is_some_and(|f|f.probe==a));
        session.request_preview(Some(b));session.request_preview(Some(a));
        wait_until(||session.preview().is_some_and(|f|f.probe==a));
        session.request_preview(None);
        assert!(session.preview().is_none());
        assert_eq!(session.worker.latest().unwrap().phase_sequence,initial.phase_sequence);
        drop(session);
        let (other,_)=LiveLevelClient::open(90,fixture(),setup()).unwrap();
        assert!(other.preview().is_none());
    }

    #[test]
    fn saturation_still_accepts_pause_and_shutdown() {
        let mut worker = LiveLevelWorker::spawn(8, eventful_fixture(), 3, 1,
            |kwd| setup().build_local(kwd)).unwrap();
        wait_until(|| worker.backpressured());
        let last = worker.latest().unwrap();
        worker.request_pause(true);
        wait_until(|| worker.pause_applied());
        assert_eq!(worker.latest().unwrap().phase_sequence, last.phase_sequence);
        worker.stop();
        assert_eq!(worker.lifecycle(), WorkerLifecycle::Stopped);
    }

    #[test]
    fn late_worker_rebases_without_skipping_a_logical_phase() {
        let due = Instant::now();
        let period = Duration::from_millis(16);
        assert_eq!(next_wall_deadline(due, period, due + Duration::from_millis(2)), due + period);
        let stalled = due + Duration::from_secs(3600);
        assert_eq!(next_wall_deadline(due, period, stalled), stalled + period);
        assert_eq!(next_wall_deadline(due, Duration::ZERO, stalled), due, "tied phases keep their common deadline");
    }
}
