//! Positional entity sounds that are driven by view state, not GameEvent.
use std::collections::HashMap;

use ok_assets::kwd::{KwdFile, creatures::animation_type as anim};
use ok_audio::{AudioEngine, Position, SoundHandle};
use ok_game::{
    scene_entities::CreatureVisuals,
    world::{CreatureCondition, RoomInstance, WorldCreatureId},
};

use crate::creature_view::CreatureViews;

const DIG: u32 = 0x334;
const DRAG: u32 = 0x10D;
const LIBRARY_PAPER: u32 = 0x2FD;
const WORKSHOP_AIR: u32 = 0x2E8;
const WORKSHOP_STEAM: u32 = 0x2E9;
const HEART_BEAT: u32 = 0x150;
const DIG_RETRY: f64 = 0.250;

trait PositionalAudio {
    fn play(&self, category: &str, event: u32, pos: Position) -> SoundHandle;
    fn stop(&self, handle: SoundHandle);
    fn live(&self, handle: SoundHandle) -> bool;
    fn move_voice(&self, handle: SoundHandle, pos: Position);
}

impl PositionalAudio for AudioEngine {
    fn play(&self, category: &str, event: u32, pos: Position) -> SoundHandle {
        self.play(category, event, Some(pos))
    }
    fn stop(&self, handle: SoundHandle) { self.stop(handle); }
    fn live(&self, handle: SoundHandle) -> bool { self.voice_is_live(handle) }
    fn move_voice(&self, handle: SoundHandle, pos: Position) { self.move_voice(handle, pos); }
}

#[derive(Default)]
pub(crate) struct ActivitySound {
    creatures: HashMap<WorldCreatureId, CreatureAudio>,
    haulers: HashMap<WorldCreatureId, HaulerAudio>,
    rooms: HashMap<usize, RoomAudio>,
    elapsed: f64,
    rng: u64,
}

impl ActivitySound {
    pub(crate) fn update_from(
        &mut self, dt: f32, views: &CreatureViews, visuals: &CreatureVisuals,
        rooms: &[RoomInstance], kwd: &KwdFile, audio: &AudioEngine,
    ) {
        self.apply_snapshot(dt, views, visuals, rooms, kwd, audio);
    }

    fn apply_snapshot(
        &mut self, dt: f32, views: &CreatureViews, visuals: &CreatureVisuals,
        rooms: &[RoomInstance], kwd: &KwdFile, audio: &impl PositionalAudio,
    ) {
        self.elapsed += f64::from(dt.max(0.0));
        let now = self.elapsed;
        self.creatures.retain(|&id, state| {
            if visuals.get(id).is_some() {
                true
            } else {
                state.hide(audio);
                false
            }
        });
        let request_interval = 1.0 / f64::from(visuals.logic_hz.max(1));

        for creature in &visuals.rows {
            let id = creature.id;
            let subject = kwd.creatures.as_ref().and_then(|defs| defs.get(&creature.creature_id));
            let category = subject.map_or("", |def| def.sound_category.as_str());
            let position = creature.visible_tile.filter(|_| !creature.animation.hand_carried)
                .map(|(x, y)| Position::new(f32::from(x), f32::from(y)));

            if let Some(animation) = views.animation(id) {
                let animation_audio = self.creatures.entry(id).or_default();
                if let Some(pos) = position {
                    animation_audio.update(audio, category, animation, pos, now);
                } else {
                    animation_audio.hide(audio);
                    // Reappearance is not a new animation transition.
                    animation_audio.last_animation = Some(animation);
                }
            }

            if creature.hauling {
                let voice = self.haulers.entry(id).or_default();
                if let Some(pos) = position
                    .filter(|_| creature.animation.condition == CreatureCondition::Mobile)
                {
                    voice.update(audio, creature.creature_id, category, pos, now, request_interval);
                } else {
                    voice.stop(audio);
                }
            }
        }
        self.haulers.retain(|&id, state| {
            if visuals.get(id).is_some_and(|creature| creature.hauling) {
                true
            } else {
                state.stop(audio);
                false
            }
        });

        let definitions = kwd.rooms.as_ref();
        self.rooms.retain(|&i, _| rooms.get(i).is_some_and(|room| !room.destroyed));
        for (i, room) in rooms.iter().enumerate().filter(|(_, room)| !room.destroyed) {
            let Some((x, y)) = room.center() else { continue };
            let Some(def) = definitions.and_then(|defs| defs.get(&room.room_id)) else { continue };
            let category = &def.sound_category;
            if category.eq_ignore_ascii_case("ROOM_WORKSHOP") {
                let timer = self.rooms.entry(i).or_insert_with(|| RoomAudio {
                    next_at: now + workshop_delay(&mut self.rng), handle: SoundHandle::NONE,
                });
                timer.workshop(audio, now, category, Position::new(x as f32, y as f32), &mut self.rng);
            } else if category.eq_ignore_ascii_case("ROOM_DUNGEON_HEART") {
                let timer = self.rooms.entry(i).or_insert(RoomAudio { next_at: now, handle: SoundHandle::NONE });
                timer.heartbeat(audio, now, category, Position::new(x as f32, y as f32));
            }
        }
    }
}

fn animation_event(animation: u8) -> Option<u32> {
    Some(match animation {
        anim::DIG => DIG,
        anim::MELEE_ATTACK | anim::SWIPE => 0xD7,
        anim::CAST_SPELL => 0xD8,
        anim::SLEEPING => 0xCE,
        anim::EATING => 0xCD,
        anim::PRAYING => 0xD4,
        anim::ENTRANCE => 0xE0,
        anim::RESEARCHING => 0xD1,
        anim::MANUFACTURING => 0xD2,
        anim::TRAINING => 0xD3,
        anim::HAPPY => 0xCA,
        anim::ANGRY => 0xCC,
        anim::DRINKING => 0xE1,
        anim::RECOIL_FORWARDS | anim::RECOIL_BACKWARDS => 0xDB,
        anim::FALLBACK => 0xE6,
        _ => return None,
    })
}

struct CreatureAudio {
    last_animation: Option<u8>,
    dig: SoundHandle,
    next_dig_at: f64,
    paper: SoundHandle,
}

impl Default for CreatureAudio {
    fn default() -> Self { Self { last_animation: None, dig: SoundHandle::NONE, next_dig_at: 0.0, paper: SoundHandle::NONE } }
}

impl CreatureAudio {
    fn update(&mut self, audio: &impl PositionalAudio, category: &str, animation: u8, pos: Position, now: f64) {
        if self.last_animation != Some(animation) {
            self.last_animation = Some(animation);
            let handle = animation_event(animation)
                .filter(|_| !category.is_empty())
                .map_or(SoundHandle::NONE, |event| audio.play(category, event, pos));
            self.dig = if animation == anim::DIG { handle } else { SoundHandle::NONE };
            self.next_dig_at = now + DIG_RETRY;
            stop_voice(audio, &mut self.paper);
            if animation == anim::RESEARCHING {
                self.paper = audio.play("ROOM_LIBRARY", LIBRARY_PAPER, pos);
            }
        } else if animation == anim::DIG && !category.is_empty()
            && now >= self.next_dig_at && !audio.live(self.dig)
        {
            self.dig = audio.play(category, DIG, pos);
            self.next_dig_at = now + DIG_RETRY;
        }
    }

    fn hide(&mut self, audio: &impl PositionalAudio) {
        // Java lets the last dig sample finish normally.
        self.dig = SoundHandle::NONE;
        stop_voice(audio, &mut self.paper);
    }
}

struct HaulerAudio {
    kind: Option<i16>,
    next_at: f64,
    handle: SoundHandle,
}

impl Default for HaulerAudio {
    fn default() -> Self { Self { kind: None, next_at: 0.0, handle: SoundHandle::NONE } }
}

impl HaulerAudio {
    fn update(
        &mut self, audio: &impl PositionalAudio, kind: i16, category: &str,
        pos: Position, now: f64, interval: f64,
    ) {
        if self.kind != Some(kind) {
            self.stop(audio);
            self.kind = Some(kind);
            self.next_at = 0.0;
        }
        if !self.handle.is_none() && audio.live(self.handle) {
            audio.move_voice(self.handle, pos);
        } else if now >= self.next_at && !category.is_empty() {
            self.next_at = now + interval;
            self.handle = audio.play(category, DRAG, pos);
        }
    }

    fn stop(&mut self, audio: &impl PositionalAudio) {
        stop_voice(audio, &mut self.handle);
    }
}

struct RoomAudio {
    next_at: f64,
    handle: SoundHandle,
}

impl RoomAudio {
    fn workshop(&mut self, audio: &impl PositionalAudio, now: f64, category: &str, pos: Position, rng: &mut u64) {
        if now < self.next_at { return; }
        self.next_at = now + workshop_delay(rng);
        if !audio.live(self.handle) {
            let event = if random(rng) & 1 == 0 { WORKSHOP_AIR } else { WORKSHOP_STEAM };
            self.handle = audio.play(category, event, pos);
        }
    }

    fn heartbeat(&mut self, audio: &impl PositionalAudio, now: f64, category: &str, pos: Position) {
        if now >= self.next_at {
            self.next_at = now + 2.0;
            audio.play(category, HEART_BEAT, pos);
        }
    }
}

fn stop_voice(audio: &impl PositionalAudio, handle: &mut SoundHandle) {
    if !handle.is_none() {
        audio.stop(*handle);
        *handle = SoundHandle::NONE;
    }
}

fn random(state: &mut u64) -> u64 {
    if *state == 0 { *state = 0x7d53_acba_9f16_bdd1; }
    *state ^= *state << 13;
    *state ^= *state >> 7;
    *state ^= *state << 17;
    *state
}

fn workshop_delay(rng: &mut u64) -> f64 {
    8.0 + 16.0 * ((random(rng) >> 11) as f64 / (1u64 << 53) as f64)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{cell::{Cell, RefCell}, collections::HashSet};

    #[derive(Default)]
    struct Audio {
        requests: RefCell<Vec<u32>>,
        live: RefCell<HashSet<SoundHandle>>,
        moved: Cell<u32>,
    }

    impl PositionalAudio for Audio {
        fn play(&self, _: &str, event: u32, _: Position) -> SoundHandle {
            let mut requests = self.requests.borrow_mut();
            requests.push(event);
            let handle = SoundHandle(requests.len() as u64, 0);
            self.live.borrow_mut().insert(handle);
            handle
        }
        fn stop(&self, handle: SoundHandle) { self.live.borrow_mut().remove(&handle); }
        fn live(&self, handle: SoundHandle) -> bool { self.live.borrow().contains(&handle) }
        fn move_voice(&self, _: SoundHandle, _: Position) { self.moved.set(self.moved.get() + 1); }
    }

    #[test]
    fn digging_retries_only_after_timer_and_research_releases_library_paper() {
        let audio = Audio::default();
        let mut state = CreatureAudio::default();
        let pos = Position::new(1., 2.);
        state.update(&audio, "IMP", anim::DIG, pos, 0.0);
        assert_eq!(*audio.requests.borrow(), [DIG]);
        audio.stop(state.dig);
        state.update(&audio, "IMP", anim::DIG, pos, 0.249);
        assert_eq!(audio.requests.borrow().len(), 1);
        state.update(&audio, "IMP", anim::DIG, pos, 0.25);
        state.update(&audio, "IMP", anim::RESEARCHING, pos, 1.0);
        assert_eq!(*audio.requests.borrow(), [DIG, DIG, 0xD1, LIBRARY_PAPER]);
        let paper = state.paper;
        state.update(&audio, "IMP", anim::SLEEPING, pos, 1.5);
        assert!(!audio.live(paper));
        assert_eq!(audio.requests.borrow().last(), Some(&0xCE));
    }

    #[test]
    fn snapshot_hides_a_carried_load_voice_and_cleans_it_when_the_carrier_goes_away() {
        use ok_assets::kwd::{
            creatures::Creature, terrain::Terrain, things::{CreatureThing, KeeperCreature, Thing},
            BridgeTerrainType, GameMap, KwdFile, LevelInfo, Tile,
        };
        let kwd = KwdFile {
            map: Some(GameMap { width: 1, height: 1, tiles: vec![Tile {
                terrain_id: 1, player_id: 3, bridge: BridgeTerrainType::None, unknown: 0,
            }] }),
            terrain_tiles: Some([(1, Terrain { terrain_id: 1, ..Default::default() })].into()),
            level: Some(LevelInfo { ticks_per_sec: 20, ..Default::default() }),
            creatures: Some([(1, Creature {
                creature_id: 1, sound_category: "IMP".into(), ..Default::default()
            })].into()),
            things: Some(vec![Thing::KeeperCreature(KeeperCreature { player_id: 3,
                base: CreatureThing { creature_id: 1, level: 1, initial_health: 100,
                    ..Default::default() }, ..Default::default()
            })]),
            ..Default::default()
        };
        let world = ok_game::World::new(&kwd, &[3]).unwrap();
        let mut visuals = CreatureVisuals::capture(&world, &kwd);
        drop(world);
        let row = &mut visuals.rows[0];
        let id = row.id;
        row.hauling = true;
        let audio = Audio::default();
        let mut state = ActivitySound::default();
        let mut views = CreatureViews::default();
        views.observe_from(&visuals, &kwd);
        state.apply_snapshot(0.05, &views, &visuals, &[], &kwd, &audio);
        let handle = state.haulers[&id].handle;
        assert!(audio.live(handle));
        visuals.rows[0].visible_tile = None;
        state.apply_snapshot(0.05, &views, &visuals, &[], &kwd, &audio);
        assert!(!audio.live(handle));
        state.apply_snapshot(0.05, &views, &CreatureVisuals::default(), &[], &kwd, &audio);
        assert!(!state.haulers.contains_key(&id));
        assert!(!state.creatures.contains_key(&id));
        assert_eq!(*audio.requests.borrow(), [DRAG]);
    }

    #[test]
    fn dragging_moves_the_live_voice_instead_of_layering_it_and_can_stop() {
        let audio = Audio::default();
        let mut state = HaulerAudio::default();
        state.update(&audio, 12, "IMP", Position::new(1., 2.), 0.0, 0.1);
        let handle = state.handle;
        state.update(&audio, 12, "IMP", Position::new(2., 3.), 0.1, 0.1);
        assert_eq!(*audio.requests.borrow(), [DRAG]);
        assert_eq!(audio.moved.get(), 1);
        state.stop(&audio);
        assert!(!audio.live(handle));
    }

    #[test]
    fn room_periods_start_heart_immediately_but_dont_layer_workshop_events() {
        let audio = Audio::default();
        let pos = Position::new(1., 2.);
        let mut room = RoomAudio { next_at: 0.0, handle: SoundHandle::NONE };
        room.heartbeat(&audio, 0.0, "ROOM_DUNGEON_HEART", pos);
        room.heartbeat(&audio, 1.99, "ROOM_DUNGEON_HEART", pos);
        room.heartbeat(&audio, 2.0, "ROOM_DUNGEON_HEART", pos);
        assert_eq!(*audio.requests.borrow(), [HEART_BEAT, HEART_BEAT]);

        let mut rng = 8;
        room.workshop(&audio, 10.0, "ROOM_WORKSHOP", pos, &mut rng);
        assert!((18.0..34.0).contains(&room.next_at));
        room.workshop(&audio, 35.0, "ROOM_WORKSHOP", pos, &mut rng);
        assert_eq!(audio.requests.borrow().len(), 3);
        assert!([WORKSHOP_AIR, WORKSHOP_STEAM].contains(&audio.requests.borrow()[2]));
    }
}
