//! Звук игровых событий: порт `GameEventSounds`, `GameEventSoundPlayer`,
//! `ThingSounds`, `CombatSounds` и `SoundThrottle` (OpenKeeper, GPL-3.0-or-later).
//!
//! Клиент забирает события из [`World::take_game_events`] после шага логики,
//! отбрасывает чужие и невидимые события, дубли одного кадра и играет клипы
//! через [`AudioEngine`]. Позиция звука — тайл события (`position_tile`).
//!
//! Очередь событий вычерпывается всегда, даже без звукового устройства:
//! иначе она росла бы безгранично.

use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};

use ok_assets::kwd::catalog2::door_flag;
use ok_assets::kwd::KwdFile;
use ok_audio::{AudioEngine, Position, SoundHandle};
use ok_game::movement::position_tile;
use ok_game::world::{
    GameEvent, GameEventEntity, GameEventType, ThingFlag, World, WorldDoorId,
};

use crate::scene::LOCAL_PLAYER;

// `ThingSounds`
const PICK_UP: u32 = 0xC3;
const DROP: u32 = 0xC4;
const SLAP: u32 = 0xC5;
const CREATURE_HIT: u32 = 0xDB;
const CREATURE_DIE: u32 = 0xDA;
const OBJECT_SLAPPED: u32 = 0x111;
const TAG: u32 = 0xEC;
const CREATURE_LEVEL_UP: u32 = 0x349;
const ROOM_SELL: u32 = 0xF5;
const SHOT_LAUNCH: u32 = 0xEF;
const DOOR_OPEN: u32 = 0xE7;
const DOOR_CLOSE: u32 = 0xE8;
const DOOR_LOCK: u32 = 0xE9;
const DOOR_UNLOCK: u32 = 0xEA;
const MANUFACTURED: u32 = 0x10F;

// `GlobalCategory`
const HAND: &str = "HAND";

/// `RoomCaptureSpeech`: ROOMA080..ROOMA095 (MentorType id 141..156).
const ROOM_CAPTURE_BASE: u32 = 141;
const ROOM_CAPTURE_DEFAULT: u32 = 156;

/// `SoundThrottle`: события, которые не повторяются чаще, чем раз в 100 мс.
const THROTTLE_MS: u64 = 100;
const THROTTLED_EVENTS: [u32; 2] = [0xDB, 0x114];

/// Один клип события: категория, id события и позиция (None — глобальный).
enum EventSound {
    Clip {
        category: String,
        event: u32,
        position: Option<Position>,
    },
    /// Речь ментора (`SPEECH_MENTOR`), играется `AudioEngine::play_speech`.
    Speech(u32),
}

/// Ключ дедупликации в пределах кадра: сущность, иначе тайл, иначе тип.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum FrameKey {
    Entity(GameEventType, GameEventEntity),
    Tile(GameEventType, u16, u16),
    Bare(GameEventType),
}

/// Звуковое состояние двери, которое сравнивается между кадрами
/// (`DoorViewState.open/locked/blueprint`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct DoorState {
    open: bool,
    locked: bool,
    blueprint: bool,
}

/// Порт `GameEventSoundPlayer`: играет звуки событий и дверей.
#[derive(Default)]
pub struct GameSoundPlayer {
    /// Уже увиденные в этом кадре события.
    seen: HashSet<FrameKey>,
    /// `isExclusive`: событие не перезапускается, пока звучит предыдущее.
    exclusive: HashMap<(GameEventEntity, GameEventType), SoundHandle>,
    /// Время последнего запуска для [`THROTTLED_EVENTS`].
    last_played: HashMap<u32, Instant>,
    /// Снимок состояний дверей с прошлого кадра.
    doors: HashMap<WorldDoorId, DoorState>,
}

impl GameSoundPlayer {
    /// Раз за кадр после `simulation.advance_to`: вычерпывает события и
    /// сравнивает состояния дверей. Без звука очередь всё равно очищается.
    pub fn update(
        &mut self,
        world: &mut World,
        kwd: &KwdFile,
        audio: Option<&AudioEngine>,
        now: Instant,
    ) {
        self.seen.clear();
        if let Some(audio) = audio {
            // `exclusiveSounds.values().removeIf(handle -> !isPlaying(handle))`.
            self.exclusive.retain(|_, handle| audio.is_playing(*handle));
        }
        let events = world.take_game_events();
        for event in &events {
            self.play_event(world, kwd, audio, event, now);
        }
        self.sync_doors(world, kwd, audio);
    }

    fn play_event(
        &mut self,
        world: &World,
        kwd: &KwdFile,
        audio: Option<&AudioEngine>,
        event: &GameEvent,
        now: Instant,
    ) {
        let Some(audio) = audio else { return };
        // Только события для всех или для локального хранителя.
        if event.player.is_some_and(|player| player != LOCAL_PLAYER) {
            return;
        }
        if let Some((x, y)) = event_tile(event) {
            if !world.is_visible(x, y) {
                return;
            }
        }
        if !self.seen.insert(frame_key(event)) {
            return;
        }
        let exclusive_key = if is_exclusive(event.event_type) {
            event
                .entity
                .map(|entity| (entity, event.event_type))
        } else {
            None
        };
        if let Some(key) = exclusive_key {
            if self.exclusive.contains_key(&key) {
                return; // ещё звучит
            }
        }
        for sound in sounds_for(event, kwd) {
            match sound {
                EventSound::Speech(id) => {
                    audio.play_speech(id);
                }
                EventSound::Clip {
                    category,
                    event: event_id,
                    position,
                } => {
                    if !self.throttle_allow(event_id, now) {
                        continue;
                    }
                    let handle = audio.play(&category, event_id, position);
                    self.last_played.insert(event_id, now);
                    if let Some(key) = exclusive_key {
                        if !handle.is_none() {
                            self.exclusive.insert(key, handle);
                        }
                    }
                }
            }
        }
    }

    /// `SoundThrottle`: 0xDB/0x114 не чаще раза в 100 мс.
    fn throttle_allow(&self, event_id: u32, now: Instant) -> bool {
        if !THROTTLED_EVENTS.contains(&event_id) {
            return true;
        }
        self.last_played.get(&event_id).is_none_or(|last| {
            now.saturating_duration_since(*last) >= Duration::from_millis(THROTTLE_MS)
        })
    }

    /// Порт `DoorViewControl.setState`: open/close и lock/unlock по разнице
    /// состояний, blueprint -> built играет `MANUFACTURED`. Новые двери
    /// получают снимок без звука (как `current == null` в Java).
    fn sync_doors(&mut self, world: &World, kwd: &KwdFile, audio: Option<&AudioEngine>) {
        let mut current = HashMap::with_capacity(self.doors.len());
        for (id, view) in world.door_views() {
            let state = DoorState {
                open: view.open,
                locked: view.locked,
                blueprint: view.blueprint,
            };
            if let Some(previous) = self.doors.get(&id) {
                let Some(door) = world.door(id) else { continue };
                let (x, y) = door.point;
                let definition = kwd
                    .doors
                    .as_ref()
                    .and_then(|doors| doors.get(&door.door_id));
                let barricade = definition
                    .is_some_and(|door| door.flags & door_flag::IS_BARRICADE != 0);
                let category = definition
                    .map(|door| door.sound_category.as_str())
                    .filter(|category| !category.is_empty());
                if let (Some(audio), Some(category)) = (audio, category) {
                    if world.is_visible(x, y) {
                        let play = |event_id: u32| {
                            audio.play(
                                category,
                                event_id,
                                Some(Position::new(f32::from(x), f32::from(y))),
                            );
                        };
                        if !barricade {
                            if previous.open != state.open {
                                play(if state.open { DOOR_OPEN } else { DOOR_CLOSE });
                            }
                            if previous.locked != state.locked {
                                play(if state.locked { DOOR_LOCK } else { DOOR_UNLOCK });
                            }
                        }
                        if previous.blueprint && !state.blueprint {
                            play(MANUFACTURED);
                        }
                    }
                }
            }
            current.insert(id, state);
        }
        self.doors = current;
    }
}

/// `GameEventSounds.isExclusive`: не перезапускать, пока звучит предыдущее.
fn is_exclusive(event_type: GameEventType) -> bool {
    matches!(
        event_type,
        GameEventType::CreatureHurt | GameEventType::TortureWheel
    )
}

/// Тайл события: явный `tile` или `position_tile` от мировой позиции.
fn event_tile(event: &GameEvent) -> Option<(u16, u16)> {
    event
        .tile
        .or_else(|| event.position.and_then(|p| position_tile([p[0], p[2]])))
}

fn frame_key(event: &GameEvent) -> FrameKey {
    if let Some(entity) = event.entity {
        return FrameKey::Entity(event.event_type, entity);
    }
    if let Some((x, y)) = event_tile(event) {
        return FrameKey::Tile(event.event_type, x, y);
    }
    FrameKey::Bare(event.event_type)
}

/// Какие звуки делает событие, в порядке проигрывания. Только события из
/// порта `GameEventSounds`; остальные молчат.
fn sounds_for(event: &GameEvent, kwd: &KwdFile) -> Vec<EventSound> {
    let mut sounds = Vec::with_capacity(2);
    let subject = category(kwd, event.subject_kind, event.subject_id);
    let position = event_tile(event).map(|(x, y)| Position::new(f32::from(x), f32::from(y)));

    match event.event_type {
        // `addMeleeHit`: грант атакующего (без impact-слоёв).
        GameEventType::MeleeHit | GameEventType::CreatureHurt => {
            add(&mut sounds, subject, CREATURE_HIT, position);
        }
        GameEventType::CreatureDie => {
            add(&mut sounds, subject, CREATURE_DIE, position);
        }
        GameEventType::PickedUp => {
            add(&mut sounds, subject, PICK_UP, position);
        }
        GameEventType::Dropped => {
            add(&mut sounds, subject, DROP, position);
        }
        GameEventType::Slapped => {
            // Шлепок и собственный звук предмета (курица кудахчет).
            add(&mut sounds, subject.clone(), SLAP, position);
            if event.subject_kind == Some(ThingFlag::Object) {
                add(&mut sounds, subject, OBJECT_SLAPPED, position);
            }
        }
        GameEventType::HandSlap => {
            add(&mut sounds, Some(HAND.to_string()), SLAP, None);
        }
        GameEventType::TilesTagged => {
            add(&mut sounds, Some(HAND.to_string()), TAG, None);
        }
        GameEventType::CreatureLevelUp => {
            add(&mut sounds, subject, CREATURE_LEVEL_UP, position);
        }
        GameEventType::RoomSold => {
            add(&mut sounds, subject, ROOM_SELL, position);
        }
        GameEventType::RoomCaptured => {
            // `RoomCaptureSpeech.forRoom`: речь ментора, не позиционная.
            if event.subject_kind == Some(ThingFlag::Room) {
                let speech = u8::try_from(event.subject_id)
                    .ok()
                    .and_then(|id| kwd.rooms.as_ref()?.get(&id))
                    .map_or(ROOM_CAPTURE_DEFAULT, |room| {
                        room_capture_speech(&room.sound_category)
                    });
                sounds.push(EventSound::Speech(speech));
            }
        }
        GameEventType::ShotLaunch => {
            add(&mut sounds, subject, SHOT_LAUNCH, position);
        }
        _ => {}
    }
    sounds
}

/// `GameEventSounds.add`: пустая/отсутствующая категория — звука нет.
fn add(
    sounds: &mut Vec<EventSound>,
    category: Option<String>,
    event: u32,
    position: Option<Position>,
) {
    if let Some(category) = category {
        if !category.is_empty() {
            sounds.push(EventSound::Clip {
                category,
                event,
                position,
            });
        }
    }
}

/// `GameEventSounds.getCategory`: категория типа вещи по её id.
fn category(kwd: &KwdFile, kind: Option<ThingFlag>, id: i32) -> Option<String> {
    let kind = kind?;
    let id = u8::try_from(id).ok()?;
    let category = match kind {
        ThingFlag::Creature => kwd.creatures.as_ref()?.get(&id)?.sound_category.clone(),
        ThingFlag::Object => kwd.objects.as_ref()?.get(&id)?.sound_category.clone(),
        ThingFlag::Door => kwd.doors.as_ref()?.get(&id)?.sound_category.clone(),
        ThingFlag::Trap => kwd.traps.as_ref()?.get(&id)?.sound_category.clone(),
        ThingFlag::Room => kwd.rooms.as_ref()?.get(&id)?.sound_category.clone(),
        ThingFlag::Terrain => kwd.terrain_tiles.as_ref()?.get(&id)?.sound_category.clone(),
        ThingFlag::Shot => kwd.shots.as_ref()?.get(&id)?.sound_category.clone(),
        ThingFlag::KeeperSpell => kwd.keeper_spells.as_ref()?.get(&id)?.sound_category.clone(),
    };
    (!category.trim().is_empty()).then_some(category)
}

/// `RoomCaptureSpeech.forRoom`: категория комнаты -> id речи ментора.
fn room_capture_speech(sound_category: &str) -> u32 {
    let offset = match sound_category {
        "ROOM_TREASURE" => 0,
        "ROOM_LAIR" => 1,
        "ROOM_HATCHERY" => 2,
        "ROOM_TRAINING" => 3,
        "ROOM_PIT" => 4,
        "ROOM_TEMPLE" => 5,
        "ROOM_WORKSHOP" => 6,
        "ROOM_CASINO" => 7,
        "ROOM_GRAVEYARD" => 8,
        "ROOM_PORTAL" => 9,
        "ROOM_TORTURE" => 10,
        "ROOM_PRISON" => 11,
        "ROOM_LIBRARY" => 12,
        "ROOM_GUARD_POST" => 13,
        "ROOM_BRIDGE" => 14,
        _ => return ROOM_CAPTURE_DEFAULT,
    };
    ROOM_CAPTURE_BASE + offset
}
