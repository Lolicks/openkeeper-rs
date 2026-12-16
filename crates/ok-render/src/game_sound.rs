//! Звук игровых событий: порт `GameEventSounds`, `GameEventSoundPlayer`,
//! `ThingSounds`, `CombatSounds` и `SoundThrottle` (OpenKeeper, GPL-3.0-or-later).
//!
//! Клиент забирает события из [`World::take_game_events`] после шага логики,
//! отбрасывает чужие и невидимые события, дубли одного кадра и играет клипы
//! через [`AudioEngine`]. Позиция звука — тайл события (`position_tile`).
//!
//! Очередь событий вычерпывается всегда, даже без звукового устройства:
//! иначе она росла бы безгранично.
//!
//! Что подключено: [`SoundThrottle`] тикает раз за кадр и режет 29 частых
//! событий на медленных кадрах; `exclusive` не даёт перезапускать
//! `CREATURE_HURT`/`TORTURE_WHEEL`, пока звучит предыдущий голос;
//! `CreatureLand` играет шаг по материалу тайла (`AudioEngine::play_footstep`).
//!
//! Циклные звуки — тоже здесь: [`GameSoundPlayer::sync_rooms`] — порт
//! `RoomSoundState` (пар и поток воздуха Мастерской раз в 8..24 c, один
//! клип за раз; биение Сердца раз в 2 c, слышно из центра комнаты),
//! [`GameSoundPlayer::sync_hauling`] — порт `HaulingSoundState` (голос
//! `CREATURE_DRAG` у тащащей твари, новый запрос не чаще `1 / ticksPerSec`).
//! HRTF-свёртка режима наушников — осознанное отступление (спека OD-3 §4).
//!
//! Не подключено (нет `scene`/`AmbienceDriver` в разрешённых файлах): ambient
//! beds `AMBIENCE`/`ONE_SHOT_ATMOS` (0x155/0x2EA) и `SoundEventFlag.DEFERRED`
//! (очередь отложенных голосов). Шаги ходьбы
//! (`CreatureViewControl.playFootsteps`) запускает окно игры
//! (`scene.rs`), а не этот модуль.

use std::collections::{HashMap, HashSet};
use std::time::Instant;

use ok_assets::kwd::catalog::Material;
use ok_assets::kwd::catalog2::{door_flag, shot_flag};
use ok_assets::kwd::KwdFile;
use ok_audio::{AudioEngine, Footstep, Position, SoundHandle, SoundThrottle};
use ok_game::movement::position_tile;
use ok_game::world::{
    CreatureCondition, GameEvent, GameEventEntity, GameEventType, ThingFlag, World,
    WorldCreatureId, WorldDoorId,
};

use crate::effects::Rng;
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
// `CombatSounds`: импакт выстрела по существу, по материалу жертвы.
const IMPACT_FLESH: u32 = 0x114;
const IMPACT_METAL1: u32 = 0x1BB;
const DOOR_OPEN: u32 = 0xE7;
const DOOR_CLOSE: u32 = 0xE8;
const DOOR_LOCK: u32 = 0xE9;
const DOOR_UNLOCK: u32 = 0xEA;
const MANUFACTURED: u32 = 0x10F;
const CREATURE_CLAIM: u32 = 0x10A;
const CREATURE_REINFORCE: u32 = 0x33D;
const CREATURE_SULK: u32 = 0xDE;
const ROOM_LAY_TILE: u32 = 0x2F8;
const OBJECT_CREATE: u32 = 0xF1;
const DESTROYED: u32 = 0xF4;
const ELECTRIC_CHAIR_ZAP: u32 = 0xFB;
const CREATURE_ELECTROCUTED: u32 = 0x156;
const CREATURE_TORTURED: u32 = 0xCF;
// `ThingSounds.CREATURE_TORTURE_FIRE/WATER`: жертва вверх ногами на колесе
// над углями/водой.
const CREATURE_TORTURE_FIRE: u32 = 0x31B;
const CREATURE_TORTURE_WATER: u32 = 0x31C;
const CREATURE_SACRIFICE: u32 = 0xE2;
const ROOM_CASINO_DISCO_MUSIC: u32 = 0x316;
const ROOM_CASINO_DISCO_OVER: u32 = 0x33E;
const FIREWORKS: u32 = 0x344;
const MENTOR_TORTC004: u32 = 381;
const MENTOR_TORTC006: u32 = 383;
const MENTOR_CASIN001: u32 = 366;
/// `MentorType.TEMPL001`: первая речь рецептов Храма.
const MENTOR_TEMPL001: u32 = 400;
/// `MentorType.MISC075`: жертва без рецепта.
const MENTOR_MISC075: u32 = 1344;
/// `MentorType.MISC054`: знамя призыва недостижимо.
const MENTOR_MISC054: u32 = 1323;
/// `MentorType.MISC077`: сработала тревога (Alarm Trap).
const MENTOR_MISC077: u32 = 1346;

// `ThingSounds`: циклные звуки комнат.
const ROOM_WORKSHOP_AIR: u32 = 0x2E8;
const ROOM_WORKSHOP_STEAM: u32 = 0x2E9;
const ROOM_HEART_BEAT: u32 = 0x150;
/// `GlobalType.CREATURE_DRAG`: голос тащащей твари.
const CREATURE_DRAG: u32 = 269;
/// `ThingSounds.CATEGORY_WORKSHOP`/`CATEGORY_DUNGEON_HEART`.
const CATEGORY_WORKSHOP: &str = "ROOM_WORKSHOP";
const CATEGORY_DUNGEON_HEART: &str = "ROOM_DUNGEON_HEART";
/// `RoomSoundState`: Мастерская шумит раз в 8..24 c, Сердце бьётся раз в 2 c.
const WORKSHOP_MIN_INTERVAL: f64 = 8.0;
const WORKSHOP_INTERVAL_RANGE: f64 = 16.0;
const HEART_BEAT_INTERVAL: f64 = 2.0;

// `GlobalCategory`
const HAND: &str = "HAND";

/// `GameEventSounds.MAIDEN_OF_THE_NEST_ID`: уходит без слов ментора.
const MAIDEN_OF_THE_NEST_ID: u16 = 45;
// `MentorType` для речей без места.
const MENTOR_MOODS004: u32 = 507;
const MENTOR_GRAVE001: u32 = 374;
const MENTOR_PRISN004: u32 = 388;

/// `RoomCaptureSpeech`: ROOMA080..ROOMA095 (MentorType id 141..156).
const ROOM_CAPTURE_BASE: u32 = 141;
const ROOM_CAPTURE_DEFAULT: u32 = 156;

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

/// Порт `RoomSoundState.RoomTimers`: срок следующего клипа комнаты и
/// звучащий голос (нужен Мастерской — «один клип за раз»).
#[derive(Debug, Clone, Copy)]
struct RoomTimers {
    next_sound: f64,
    handle: SoundHandle,
}

/// Порт `HaulingSoundState.Hauler`: звучащий голос тащащей твари и срок
/// следующего запроса.
#[derive(Debug, Clone, Copy)]
struct HaulerSound {
    handle: SoundHandle,
    next_request: f64,
}

/// Порт `GameEventSoundPlayer`: играет звуки событий, дверей и комнат.
pub struct GameSoundPlayer {
    /// Уже увиденные в этом кадре события.
    seen: HashSet<FrameKey>,
    /// `isExclusive`: событие не перезапускается, пока звучит предыдущее.
    exclusive: HashMap<(GameEventEntity, GameEventType), SoundHandle>,
    /// Медленные кадры: [`SoundThrottle`] отбрасывает часть частых событий.
    throttle: SoundThrottle,
    /// Начало отсчёта для `tick` дросселя; первый кадр только ставит точку.
    throttle_origin: Option<Instant>,
    /// Снимок состояний дверей с прошлого кадра.
    doors: HashMap<WorldDoorId, DoorState>,
    /// Порт `RoomSoundState`: таймеры циклных звуков комнат по индексу
    /// `World.rooms`.
    room_timers: HashMap<usize, RoomTimers>,
    /// Время комнат: стоит на паузе (`AbstractPauseAwareState`).
    room_time: f64,
    /// Порт `HaulingSoundState`: голоса тащащих тварей по id тащащей.
    haulers: HashMap<WorldCreatureId, HaulerSound>,
    /// Время тащащих тварей: течёт всегда (состояние не pause-aware).
    haul_time: f64,
    /// `RoomSoundState.random`: интервалы Мастерской.
    rng: Rng,
    /// Прошлый кадр для дельты времени; первый кадр даёт 0.
    last_update: Option<Instant>,
}

impl Default for GameSoundPlayer {
    /// Как derive, но `Rng` засеян временем: интервалы Мастерской в Java
    /// берёт из незакреплённого `Random`.
    fn default() -> Self {
        let seed = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|since| since.as_nanos() as u64)
            .unwrap_or(0);
        Self {
            seen: HashSet::new(),
            exclusive: HashMap::new(),
            throttle: SoundThrottle::default(),
            throttle_origin: None,
            doors: HashMap::new(),
            room_timers: HashMap::new(),
            room_time: 0.0,
            haulers: HashMap::new(),
            haul_time: 0.0,
            rng: Rng::new(seed),
            last_update: None,
        }
    }
}

impl GameSoundPlayer {
    /// Раз за кадр после `simulation.advance_to`: вычерпывает события и
    /// сравнивает состояния дверей и комнат. Без звука очередь всё равно
    /// очищается. `events_out` получает те же события для других подписчиков
    /// кадра (порт рассылки `GameEventService` всем слушателям), чтобы никто
    /// не вычерпывал очередь дважды. `paused` — пауза окна: время комнат
    /// стоит (`RoomSoundState.isPauseable`), время тащащих тварей течёт.
    pub fn update(
        &mut self,
        world: &mut World,
        kwd: &KwdFile,
        audio: Option<&AudioEngine>,
        now: Instant,
        paused: bool,
        events_out: &mut Vec<GameEvent>,
    ) {
        self.seen.clear();
        let now_ms = match self.throttle_origin {
            Some(origin) => now.saturating_duration_since(origin).as_millis() as u64,
            None => {
                self.throttle_origin = Some(now);
                0
            }
        };
        self.throttle.tick(now_ms);
        if let Some(audio) = audio {
            // `exclusiveSounds.values().removeIf(handle -> !isPlaying(handle))`.
            self.exclusive.retain(|_, handle| audio.is_playing(*handle));
        }
        let events = world.take_game_events();
        for event in &events {
            self.play_event(world, kwd, audio, event);
        }
        events_out.extend(events);
        self.sync_doors(world, kwd, audio);
        // Дельта кадра; первый кадр даёт 0.
        let dt = match self.last_update {
            Some(origin) => now.saturating_duration_since(origin).as_secs_f64(),
            None => 0.0,
        };
        self.last_update = Some(now);
        self.haul_time += dt;
        if !paused {
            self.room_time += dt;
        }
        self.sync_rooms(world, kwd, audio);
        self.sync_hauling(world, kwd, audio);
    }

    fn play_event(
        &mut self,
        world: &World,
        kwd: &KwdFile,
        audio: Option<&AudioEngine>,
        event: &GameEvent,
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
        for sound in sounds_for(world, event, kwd) {
            match sound {
                EventSound::Speech(id) => {
                    audio.play_speech(id);
                }
                EventSound::Clip {
                    category,
                    event: event_id,
                    position,
                } => {
                    if !self.throttle.allow(event_id) {
                        continue;
                    }
                    let handle = audio.play(&category, event_id, position);
                    if let Some(key) = exclusive_key {
                        if !handle.is_none() {
                            self.exclusive.insert(key, handle);
                        }
                    }
                }
            }
        }
        self.play_landing_footstep(world, kwd, audio, event);
    }

    /// `CreatureLand` — шаг по материалу тайла (существо/террейн), общий
    /// бюджет 3 шага за 200 мс держит [`AudioEngine::play_footstep`].
    fn play_landing_footstep(
        &self,
        world: &World,
        kwd: &KwdFile,
        audio: &AudioEngine,
        event: &GameEvent,
    ) {
        if event.event_type != GameEventType::CreatureLand {
            return;
        }
        let Some((x, y)) = event_tile(event) else {
            return;
        };
        let category = terrain_category(world, kwd, x, y)
            .or_else(|| category(kwd, event.subject_kind, event.subject_id));
        if let Some(category) = category {
            let in_water = world.is_water(kwd, x, y);
            audio.play_footstep(
                &category,
                Footstep::A,
                in_water,
                Some(Position::new(f32::from(x), f32::from(y))),
            );
        }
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

    /// Порт `RoomSoundState`: циклные звуки комнат — пар Мастерской и
    /// биение Сердца, слышные из центра комнаты. Без звукового движка
    /// время замерзает (как `!SoundManager.isInitialized()` в Java).
    fn sync_rooms(&mut self, world: &World, kwd: &KwdFile, audio: Option<&AudioEngine>) {
        let Some(audio) = audio else { return };
        // `timers.keySet().retainAll(roomEntities)`.
        self.room_timers
            .retain(|index, _| world.rooms.get(*index).is_some());
        for (index, room) in world.rooms.iter().enumerate() {
            if room.destroyed {
                continue;
            }
            // `RoomComponent.location`: центр комнаты (`RoomInstance.getCenter`).
            let Some((x, y)) = room.center().and_then(|(x, y)| {
                Some((u16::try_from(x).ok()?, u16::try_from(y).ok()?))
            }) else {
                continue;
            };
            let category = kwd
                .rooms
                .as_ref()
                .and_then(|rooms| rooms.get(&room.room_id))
                .map(|room| room.sound_category.clone())
                .unwrap_or_default();
            if category.eq_ignore_ascii_case(CATEGORY_WORKSHOP) {
                self.tick_workshop(index, &category, x, y, audio);
            } else if category.eq_ignore_ascii_case(CATEGORY_DUNGEON_HEART) {
                self.tick_heart(index, &category, x, y, audio);
            }
        }
    }

    /// Тик Мастерской (`RoomSoundState.tickWorkshop`): раз в случайный
    /// интервал пар или поток воздуха, один клип за раз.
    fn tick_workshop(
        &mut self,
        index: usize,
        category: &str,
        x: u16,
        y: u16,
        audio: &AudioEngine,
    ) {
        if !self.room_timers.contains_key(&index) {
            // Первый тик ставит первый интервал, но звук сразу не играет.
            let interval = next_workshop_interval(&mut self.rng);
            self.room_timers.insert(
                index,
                RoomTimers {
                    next_sound: self.room_time + interval,
                    handle: SoundHandle::NONE,
                },
            );
        }
        let Some(timers) = self.room_timers.get_mut(&index) else {
            return;
        };
        let playing = !timers.handle.is_none() && audio.is_playing(timers.handle);
        let Some(clip) = workshop_tick(timers, self.room_time, &mut self.rng, playing) else {
            return;
        };
        timers.handle = audio.play(
            category,
            clip,
            Some(Position::new(f32::from(x), f32::from(y))),
        );
    }

    /// Тик Сердца (`RoomSoundState.tickHeart`): `ROOM_HEART_BEAT` раз в
    /// `HEART_BEAT_INTERVAL`. Голос не запоминается: Java играет без
    /// проверки «один клип за раз».
    fn tick_heart(&mut self, index: usize, category: &str, x: u16, y: u16, audio: &AudioEngine) {
        if !self.room_timers.contains_key(&index) {
            // `RoomTimers(timeElapsed)`: первое биение сразу.
            self.room_timers.insert(
                index,
                RoomTimers {
                    next_sound: self.room_time,
                    handle: SoundHandle::NONE,
                },
            );
        }
        let Some(timers) = self.room_timers.get_mut(&index) else {
            return;
        };
        if !heart_tick(timers, self.room_time) {
            return;
        }
        audio.play(
            category,
            ROOM_HEART_BEAT,
            Some(Position::new(f32::from(x), f32::from(y))),
        );
    }

    /// Порт `HaulingSoundState`: голос `CREATURE_DRAG` (0x10D) у каждой
    /// тащащей твари. Тела с `HauledBy` ссылаются на рабочего; звучащий
    /// голос переезжает на новую позицию, а не наслаивается, новый запрос —
    /// не чаще `1 / ticksPerSec`. Без голоса, в руке, без сознания, мёртв
    /// или невидим — тишина.
    fn sync_hauling(&mut self, world: &World, kwd: &KwdFile, audio: Option<&AudioEngine>) {
        let Some(audio) = audio else { return };
        let interval = 1.0 / f64::from(world.logic_ticks_per_second());
        let mut active: HashSet<WorldCreatureId> = HashSet::new();
        for (_, load) in world.creatures() {
            let Some(hauler_id) = load.hauled_by() else {
                continue;
            };
            // Один голос на тащащую тварь (`carrying.add(id)` в Java).
            if !active.insert(hauler_id) {
                continue;
            }
            self.update_hauler(world, kwd, audio, hauler_id, interval);
        }
        // Тащащие без груза: голос остановлен, состояние снято.
        self.haulers.retain(|&hauler, state| {
            if active.contains(&hauler) {
                return true;
            }
            if !state.handle.is_none() {
                audio.stop(state.handle);
            }
            false
        });
    }

    /// `HaulingSoundState.Hauler.update` для одной тащащей твари.
    fn update_hauler(
        &mut self,
        world: &World,
        kwd: &KwdFile,
        audio: &AudioEngine,
        hauler_id: WorldCreatureId,
        interval: f64,
    ) {
        let stop = |haulers: &mut HashMap<WorldCreatureId, HaulerSound>| {
            if let Some(state) = haulers.remove(&hauler_id) {
                if !state.handle.is_none() {
                    audio.stop(state.handle);
                }
            }
        };
        let Some(creature) = world.creature(hauler_id) else {
            // Тащащая тварь исчезла: голос остановлен, состояние снято.
            stop(&mut self.haulers);
            return;
        };
        // `WorldCreature.position()` — [x, высота, z]: руление даёт тайл.
        let Some((x, y)) = position_tile([creature.position()[0], creature.position()[2]]) else {
            stop(&mut self.haulers);
            return;
        };
        // `stop()` в Java: в руке, мёртв, без сознания или невидим.
        if creature.hand_carried()
            || creature.condition != CreatureCondition::Mobile
            || !world.is_visible(x, y)
        {
            stop(&mut self.haulers);
            return;
        }
        let state = self.haulers.entry(hauler_id).or_insert(HaulerSound {
            handle: SoundHandle::NONE,
            next_request: 0.0,
        });
        // Звучащий голос переезжает на новую позицию (`engine.move`),
        // слои не наслаиваются.
        if !state.handle.is_none() {
            audio.move_voice(state.handle, Position::new(f32::from(x), f32::from(y)));
            if audio.is_playing(state.handle) {
                return;
            }
            state.handle = SoundHandle::NONE;
        }
        let category = kwd
            .creatures
            .as_ref()
            .and_then(|creatures| creatures.get(&creature.creature_id))
            .map(|definition| definition.sound_category.clone())
            .unwrap_or_default();
        // Запрос не чаще `1 / ticksPerSec`; без категории тишина
        // (`sounds != null` в Java), счётчик всё же тикает.
        if hauler_request(state, self.haul_time, interval) && !category.is_empty() {
            state.handle = audio.play(
                &category,
                CREATURE_DRAG,
                Some(Position::new(f32::from(x), f32::from(y))),
            );
        }
    }
}

/// `GameEventSounds.isExclusive`: не перезапускать, пока звучит предыдущее.
fn is_exclusive(event_type: GameEventType) -> bool {
    matches!(
        event_type,
        GameEventType::CreatureHurt | GameEventType::TortureWheel
    )
}

/// `RoomSoundState.nextWorkshopTime`: 8..24 c.
fn next_workshop_interval(rng: &mut Rng) -> f64 {
    WORKSHOP_MIN_INTERVAL + f64::from(rng.next_f32()) * WORKSHOP_INTERVAL_RANGE
}

/// `RoomSoundState.tickWorkshop`, чистое решение тика Мастерской: пора ли
/// играть и какой клип; `None` — тишина. Следующий интервал назначается до
/// проверки «один клип за раз», как в Java (`roomTimers.nextSound =
/// nextWorkshopTime()` до проверки `isPlaying`).
fn workshop_tick(
    timers: &mut RoomTimers,
    time: f64,
    rng: &mut Rng,
    previous_playing: bool,
) -> Option<u32> {
    if time < timers.next_sound {
        return None;
    }
    timers.next_sound = time + next_workshop_interval(rng);
    if previous_playing {
        return None;
    }
    Some(if rng.next_f32() < 0.5 {
        ROOM_WORKSHOP_AIR
    } else {
        ROOM_WORKSHOP_STEAM
    })
}

/// `RoomSoundState.tickHeart`, чистое решение тика Сердца: пора ли биение.
/// В Java `RoomTimers(timeElapsed)` — первое биение сразу.
fn heart_tick(timers: &mut RoomTimers, time: f64) -> bool {
    if time < timers.next_sound {
        return false;
    }
    timers.next_sound = time + HEART_BEAT_INTERVAL;
    true
}

/// `HaulingSoundState.Hauler.update`, чистое решение: пора ли запрашивать
/// новый голос тащащей твари — не чаще `requestInterval` (`1 /
/// ticksPerSec`); звучащий голос не перезапрашивается.
fn hauler_request(state: &mut HaulerSound, time: f64, interval: f64) -> bool {
    if time < state.next_request {
        return false;
    }
    state.next_request = time + interval;
    true
}

/// Тайл события: явный `tile` или `position_tile` от мировой позиции.
fn event_tile(event: &GameEvent) -> Option<(u16, u16)> {
    event
        .tile
        .or_else(|| event.position.and_then(|p| position_tile([p[0], p[2]])))
}

/// Категория материала тайла (`Terrain.sound_category`), если она есть.
fn terrain_category(world: &World, kwd: &KwdFile, x: u16, y: u16) -> Option<String> {
    let tile = world.tile(x, y)?;
    let terrain = world.terrain(kwd, tile)?;
    let category = terrain.sound_category.trim();
    (!category.is_empty()).then(|| category.to_string())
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
fn sounds_for(world: &World, event: &GameEvent, kwd: &KwdFile) -> Vec<EventSound> {
    let mut sounds = Vec::with_capacity(2);
    let subject = category(kwd, event.subject_kind, event.subject_id);
    let position = event_tile(event).map(|(x, y)| Position::new(f32::from(x), f32::from(y)));

    match event.event_type {
        // Речи ментора без места: бунт существа, вампир из Кладбища, скелет
        // из тюрьмы (id `MentorType`).
        GameEventType::CreatureRebelled => {
            sounds.push(EventSound::Speech(MENTOR_MOODS004));
        }
        GameEventType::GraveyardVampireRisen => {
            sounds.push(EventSound::Speech(MENTOR_GRAVE001));
        }
        GameEventType::PrisonSkeletonRisen => {
            sounds.push(EventSound::Speech(MENTOR_PRISN004));
        }
        // `addMeleeHit`: импакт оружия по материалу жертвы (если у типа атаки
        // есть категория оружия) и всегда грант атакующего.
        GameEventType::MeleeHit => {
            let attacker = event
                .subject_kind
                .filter(|&kind| kind == ThingFlag::Creature)
                .and_then(|_| i16::try_from(event.subject_id).ok())
                .and_then(|id| kwd.creatures.as_ref()?.get(&id));
            if let Some(attacker) = attacker {
                let weapon = weapon_category(attacker.melee_attack_type);
                if let Some(weapon) = weapon {
                    let impact = melee_impact(event.target_material);
                    if impact >= 0 {
                        add(&mut sounds, Some(weapon.to_string()), impact as u32, position);
                    }
                    add(&mut sounds, Some(attacker.sound_category.clone()), CREATURE_HIT, position);
                }
            }
        }
        GameEventType::CreatureHurt => {
            add(&mut sounds, subject, CREATURE_HIT, position);
        }
        GameEventType::CreatureDie => {
            add(&mut sounds, subject, CREATURE_DIE, position);
        }
        // `ThingSounds.getSpecialActivationEvent`: звук по типу спецпредмета.
        GameEventType::SpecialActivated => {
            if event.subject_kind == Some(ThingFlag::Object) {
                if let Some(sound) = u8::try_from(event.subject_id)
                    .ok()
                    .and_then(special_activation_event)
                {
                    add(&mut sounds, subject, sound, position);
                }
            }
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
        // Бесы из портала/заклинания: звук выстрела категории создания беса.
        GameEventType::ImpsCreated => {
            let category = kwd.keeper_spells.as_ref().and_then(|spells| {
                spells
                    .values()
                    .find(|spell| {
                        spell.flags & ok_assets::kwd::catalog2::keeper_spell_flag::CREATE_WORKER
                            != 0
                    })
                    .map(|spell| spell.sound_category.clone())
            });
            add(&mut sounds, category, SHOT_LAUNCH, position);
        }
        // Слова ментора: знамя недостижимо и тревога ловушки.
        GameEventType::CallToArmsUnreachable => {
            sounds.push(EventSound::Speech(MENTOR_MISC054));
        }
        GameEventType::AlarmRaised => {
            sounds.push(EventSound::Speech(MENTOR_MISC077));
        }
        // Потайловые события комнат: укладка и постройка тайла.
        GameEventType::RoomTilesLaid => {
            add(&mut sounds, subject.clone(), ROOM_LAY_TILE, position);
        }
        GameEventType::RoomTileBuilt => {
            add(&mut sounds, subject.clone(), OBJECT_CREATE, position);
        }
        GameEventType::TerrainDestroyed => {
            add(&mut sounds, subject.clone(), DESTROYED, position);
        }
        // Пыточная: разряд кресла и крик жертвы, скрип колеса, речи ментора
        // о переходе на службу.
        GameEventType::TortureElectrocuted => {
            add(&mut sounds, subject.clone(), ELECTRIC_CHAIR_ZAP, position);
            add(
                &mut sounds,
                category(kwd, event.target_kind, event.target_id),
                CREATURE_ELECTROCUTED,
                position,
            );
        }
        GameEventType::TortureWheel => {
            add(&mut sounds, subject.clone(), CREATURE_TORTURED, position);
            // Жертва на настенном колесе висит вверх ногами: раз в секунду,
            // пока она в этом положении, подставка с углями/водой брызгает,
            // а жертва кричит своими звуками (DK II 0x499300).
            if let Some((coals, trough_position)) = torture_trough(world, event) {
                // Звук принадлежит категории самого существа
                // (`creature.getSoundCategory()`), не подставки.
                let victim_category = category(kwd, event.target_kind, event.target_id)
                    .unwrap_or_default();
                sounds.push(EventSound::Clip {
                    category: victim_category,
                    event: if coals {
                        CREATURE_TORTURE_FIRE
                    } else {
                        CREATURE_TORTURE_WATER
                    },
                    position: Some(trough_position),
                });
            }
        }
        GameEventType::TortureConverted => {
            sounds.push(EventSound::Speech(MENTOR_TORTC004));
        }
        GameEventType::TortureConvertedByEnemy => {
            sounds.push(EventSound::Speech(MENTOR_TORTC006));
        }
        // Храм: существо принесено в жертву, речь ментора о результате.
        GameEventType::CreatureSacrificed => {
            add(&mut sounds, subject.clone(), CREATURE_SACRIFICE, position);
        }
        GameEventType::SacrificeSpeech => {
            add_sacrifice_speech(&mut sounds, event.subject_id);
        }
        // Казино: джекпот (объявление ментора), диско и фейерверк.
        GameEventType::CasinoJackpotAnnounced => {
            sounds.push(EventSound::Speech(MENTOR_CASIN001));
        }
        GameEventType::CasinoDiscoEnd => {
            add(&mut sounds, subject.clone(), ROOM_CASINO_DISCO_OVER, position);
        }
        GameEventType::CasinoDiscoStart => {
            add(&mut sounds, subject.clone(), ROOM_CASINO_DISCO_MUSIC, None);
        }
        GameEventType::CasinoFireworks => {
            add(&mut sounds, Some("EFFECTS".to_string()), FIREWORKS, position);
        }
        // `addCreatureLeftSpeech`: ментор называет тип ушедшего существа
        // (третья речь настроения, после недовольной и яростной). Гнездовой
        // девы она не касается, как и существа без речи.
        // Захват тайла, укрепление стены и бунт-тоска звучат из категории
        // существа.
        GameEventType::CreatureClaimTile => {
            add(&mut sounds, subject, CREATURE_CLAIM, position);
        }
        GameEventType::CreatureReinforceWall => {
            add(&mut sounds, subject, CREATURE_REINFORCE, position);
        }
        GameEventType::CreatureSulk => {
            add(&mut sounds, subject, CREATURE_SULK, position);
        }
        GameEventType::CreatureLeft => {
            let speech = u16::try_from(event.subject_id)
                .ok()
                .filter(|&id| id != MAIDEN_OF_THE_NEST_ID)
                .and_then(|id| kwd.creatures.as_ref()?.get(&i16::try_from(id).ok()?))
                .map(|creature| creature.anger_string_id_pay)
                .filter(|&speech| speech != 0);
            if let Some(speech) = speech {
                sounds.push(EventSound::Speech(u32::from(speech) + 1));
            }
        }
        // `addShotHit`: отдача выстрела, попавшего в существо, играет импакт
        // по материалу жертвы (плоть или всё остальное).
        GameEventType::ShotHit => {
            let recoil = event
                .subject_kind
                .filter(|&kind| kind == ThingFlag::Shot)
                .and_then(|_| u8::try_from(event.subject_id).ok())
                .and_then(|id| kwd.shots.as_ref()?.get(&id))
                .is_some_and(|shot| shot.flags & shot_flag::RECOIL != 0);
            if recoil && event.target_kind == Some(ThingFlag::Creature) {
                let impact = if event.target_material == Some(Material::Flesh) {
                    IMPACT_FLESH
                } else {
                    IMPACT_METAL1
                };
                add(
                    &mut sounds,
                    category(kwd, event.target_kind, event.target_id),
                    impact,
                    position,
                );
            }
        }
        _ => {}
    }
    sounds
}

/// `ThingSounds.getSpecialActivationEvent`: звук активации спецпредмета по
/// его типу (`ObjectsController.OBJECT_SPECIAL_*_ID`); `None` — без звука.
fn special_activation_event(object_id: u8) -> Option<u32> {
    Some(match object_id {
        117 => 0x80,  // INCREASE_LEVEL
        118 => 0x84,  // REVEAL_MAP
        119 => 0x85,  // MAKE_SAFE
        120 => 0x86,  // DESTROY_WALLS
        121 => 0x88,  // INCREASE_GOLD
        122 => 0x89,  // MANA_BOOST
        123 => 0x8A,  // STUN_IMPS
        124 => 0x8B,  // RECEIVE_IMPS
        125 => 0x8C,  // MAKE_HAPPY
        126 => 0x8D,  // MAKE_UNHAPPY
        127 => 0x8E,  // KILL_CREATURES
        128 => 0x310, // HEAL_ALL
        129 => 0x8F,  // LOCATE_HIDDEN_LAND
        _ => return None,
    })
}

/// `GameEventSounds.addSacrificeSpeech`: 1 — жертва без рецепта, 2..46 —
/// речи рецептов Храма по порядку.
fn add_sacrifice_speech(sounds: &mut Vec<EventSound>, speech_id: i32) {
    if speech_id == 1 {
        sounds.push(EventSound::Speech(MENTOR_MISC075));
    } else if (2..=46).contains(&speech_id) {
        sounds.push(EventSound::Speech(MENTOR_TEMPL001 + speech_id as u32 - 2));
    }
}

/// `CombatSounds.getWeaponCategory`: глобальная категория оружия по типу
/// ближней атаки; `None` у атак без оружия (файербол волшебника).
fn weapon_category(attack_type: u8) -> Option<&'static str> {
    match attack_type {
        // MELEE_BLADE, MELEE_BLUNT, MELEE_BODY, MELEE_SCYTHE.
        1 => Some("WEAPON_METAL"),
        2 => Some("WEAPON_WOOD"),
        3 => Some("WEAPON_FLESH"),
        15 => Some("WEAPON_SCYTHE"),
        _ => None,
    }
}

/// `CombatSounds.getMeleeImpactEvent`: импакт по материалу жертвы, -1 без
/// звука.
fn melee_impact(material: Option<Material>) -> i32 {
    let Some(material) = material else {
        return -1;
    };
    match material {
        Material::Flesh => 0x114,
        Material::Rock => 0x1BC,
        Material::Wood => 0x113,
        Material::Metal1 => 0x1BB,
        Material::Metal2 | Material::Glass => 0x112,
        Material::Magic => 0x1BD,
        _ => -1,
    }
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

/// Подставка с углями/водой под жертвой настенного колеса: тайл и вид
/// (угли?). В Java `splashTrough` из `TortureWheelSpinControl` срабатывает
/// раз в секунду, только пока жертва висит вверх ногами (сектор поворота
/// колеса 0x3A0..0x45F). Угол колеса — та же формула, что при его отрисовке
/// (`torture_wheel_angle`). Используется и звуком, и эффектом брызг.
pub(crate) fn torture_trough(world: &World, event: &GameEvent) -> Option<(bool, Position)> {
    let GameEventEntity::Creature(victim) = event.entity? else {
        return None;
    };
    let creature = world.creature(victim)?;
    let tile = position_tile(creature.pose.position)?;
    // Подставка с углями (62) и водой (63) на тайле жертвы.
    let (_, trough) = world.objects().find(|(_, object)| {
        (object.object_id == 62 || object.object_id == 63)
            && position_tile([object.position[0], object.position[2]]) == Some(tile)
    })?;
    ok_game::world::torture_wheel_upside_down(
        tile,
        world.logic_time(),
        f32::from(world.logic_ticks_per_second()),
    )
    .then(|| {
        (
            trough.object_id == 62,
            Position::new(trough.position[0], trough.position[2]),
        )
    })
}

fn category(kwd: &KwdFile, kind: Option<ThingFlag>, id: i32) -> Option<String> {
    let kind = kind?;
    let category = match kind {
        // `Creature.creatureId` — Java `short`, ключ каталога существ `i16`.
        ThingFlag::Creature => {
            let id = i16::try_from(id).ok()?;
            kwd.creatures.as_ref()?.get(&id)?.sound_category.clone()
        }
        _ => {
            let id = u8::try_from(id).ok()?;
            match kind {
                ThingFlag::Creature => unreachable!(),
                ThingFlag::Object => kwd.objects.as_ref()?.get(&id)?.sound_category.clone(),
                ThingFlag::Door => kwd.doors.as_ref()?.get(&id)?.sound_category.clone(),
                ThingFlag::Trap => kwd.traps.as_ref()?.get(&id)?.sound_category.clone(),
                ThingFlag::Room => kwd.rooms.as_ref()?.get(&id)?.sound_category.clone(),
                ThingFlag::Terrain => {
                    kwd.terrain_tiles.as_ref()?.get(&id)?.sound_category.clone()
                }
                ThingFlag::Shot => kwd.shots.as_ref()?.get(&id)?.sound_category.clone(),
                ThingFlag::KeeperSpell => {
                    kwd.keeper_spells.as_ref()?.get(&id)?.sound_category.clone()
                }
            }
        }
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

#[cfg(test)]
mod tests {
    use super::*;

    fn event(event_type: GameEventType) -> GameEvent {
        GameEvent::new(event_type)
    }

    #[test]
    fn frame_dedupe_keeps_one_sound_per_entity_and_type() {
        let mut seen = HashSet::new();
        let mut first = event(GameEventType::CreatureHurt);
        first.entity = Some(GameEventEntity::Room(7));
        let mut duplicate = event(GameEventType::CreatureHurt);
        duplicate.entity = Some(GameEventEntity::Room(7));
        let mut other_type = event(GameEventType::MeleeHit);
        other_type.entity = Some(GameEventEntity::Room(7));

        assert!(seen.insert(frame_key(&first)));
        assert!(!seen.insert(frame_key(&duplicate)));
        // Другой тип события о той же сущности — это другой звук.
        assert!(seen.insert(frame_key(&other_type)));
    }

    #[test]
    fn frame_dedupe_falls_back_to_tile_then_bare_type() {
        let mut seen = HashSet::new();
        let tile_a = event(GameEventType::PickedUp).at_tile((3, 4));
        let tile_a_dup = event(GameEventType::PickedUp).at_tile((3, 4));
        let tile_b = event(GameEventType::PickedUp).at_tile((5, 6));
        let bare_a = event(GameEventType::TilesTagged);
        let bare_a_dup = event(GameEventType::TilesTagged);

        assert!(seen.insert(frame_key(&tile_a)));
        assert!(!seen.insert(frame_key(&tile_a_dup)));
        assert!(seen.insert(frame_key(&tile_b)));
        assert!(seen.insert(frame_key(&bare_a)));
        assert!(!seen.insert(frame_key(&bare_a_dup)));
    }

    #[test]
    fn sound_throttle_is_inert_at_normal_frame_rates() {
        let mut throttle = SoundThrottle::new();
        throttle.tick(0);
        throttle.tick(20);
        for _ in 0..50 {
            assert!(throttle.allow(CREATURE_HIT));
        }
    }

    /// `RoomSoundState.tickWorkshop`: до срока тишина; на сроке новый клип
    /// играется, только если предыдущий доиграл («один клип за раз»).
    /// Интервал назначается даже для отброшенного клипа.
    #[test]
    fn workshop_plays_one_clip_at_a_time_and_reschedules_while_busy() {
        let mut rng = Rng::new(7);
        let mut timers = RoomTimers {
            next_sound: 10.0,
            handle: SoundHandle::NONE,
        };
        assert_eq!(workshop_tick(&mut timers, 9.999, &mut rng, false), None);
        // Предыдущий ещё звучит: клип отброшен, но интервал назначен заново.
        let first = workshop_tick(&mut timers, 10.0, &mut rng, true);
        assert_eq!(first, None);
        // `next_sound` — абсолютное время: 10 c срока плюс 8..24 c интервала.
        let scheduled = timers.next_sound;
        assert!(
            (10.0 + WORKSHOP_MIN_INTERVAL
                ..=10.0 + WORKSHOP_MIN_INTERVAL + WORKSHOP_INTERVAL_RANGE)
                .contains(&scheduled)
        );
        // Предыдущий доиграл: на новом сроке играется пар или воздух.
        let clip = workshop_tick(&mut timers, scheduled, &mut rng, false)
            .expect("клип играется, когда предыдущий закончился");
        assert!(clip == ROOM_WORKSHOP_AIR || clip == ROOM_WORKSHOP_STEAM);
    }

    /// Интервал Мастерской в диапазоне Java `nextWorkshopTime`: 8..24 c.
    #[test]
    fn workshop_interval_stays_in_the_java_range() {
        let mut rng = Rng::new(1);
        for _ in 0..1000 {
            let interval = next_workshop_interval(&mut rng);
            assert!(
                (WORKSHOP_MIN_INTERVAL
                    ..WORKSHOP_MIN_INTERVAL + WORKSHOP_INTERVAL_RANGE)
                    .contains(&interval)
            );
        }
    }

    /// `RoomSoundState.tickHeart`: первое биение сразу, дальше раз в
    /// `HEART_BEAT_INTERVAL` (2 c).
    #[test]
    fn heart_beats_immediately_then_every_interval() {
        let mut timers = RoomTimers {
            next_sound: 0.0,
            handle: SoundHandle::NONE,
        };
        assert!(heart_tick(&mut timers, 0.0));
        assert_eq!(timers.next_sound, HEART_BEAT_INTERVAL);
        assert!(!heart_tick(&mut timers, HEART_BEAT_INTERVAL - 0.1));
        assert!(heart_tick(&mut timers, HEART_BEAT_INTERVAL));
        assert_eq!(timers.next_sound, 2.0 * HEART_BEAT_INTERVAL);
    }

    /// `HaulingSoundState`: новый запрос не чаще `1 / ticksPerSec`; пока
    /// звучит предыдущий голос, перезапроса нет.
    #[test]
    fn hauling_request_waits_for_interval_and_silent_voice() {
        let mut state = HaulerSound {
            handle: SoundHandle::NONE,
            next_request: 0.0,
        };
        let interval = 1.0 / 30.0;
        assert!(hauler_request(&mut state, 0.0, interval));
        assert_eq!(state.next_request, interval);
        assert!(!hauler_request(&mut state, interval * 0.9, interval));
        assert!(hauler_request(&mut state, interval, interval));
    }
}
