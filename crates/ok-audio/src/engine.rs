//! Поток декодирования и микшера, канал команд и публичный [`AudioEngine`].
//!
//! Один фоновый поток последовательно: принимает команды, декодирует клип,
//! кладёт голос в микшер и отдаёт 20-мс стереобуферы в [`AudioBackend`].
//! Разрешение категории/события оставлено модулю [`crate::archive`].

use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, SyncSender, TryRecvError};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use crate::archive::{self, ClipFormat, ClipRequest, SoundBank, SoundCategory};
use crate::backend::AudioBackend;
use crate::decoder;
use crate::mixer::{self, MixCategory, Mixer, PcmRing, Voice, VoiceSource, BUFFER_FRAMES, DEFAULT_RING_CAPACITY};
use crate::settings::Volumes;
use crate::throttle::{Footstep, FootstepThrottle, SoundThrottle};
use crate::{AudioError, Position, SoundHandle};

/// Сколько ждать, пока поток звука выделит слот под handle.
const REPLY_TIMEOUT: Duration = Duration::from_millis(500);

const MAX_AUDIBLE_EVENT_VOICES: usize = 24;
const MAX_PENDING_AGE: Duration = Duration::from_millis(500);

/// Ссылка на максимальную слышимость группы для позиционного звука.
const QMIXER_MIN_MAX: f32 = 2.1;
/// `AudioSpec`: refDistance = 1, rolloffFactor = 0.5.
pub(crate) const REF_DISTANCE: f32 = 1.0;
pub(crate) const ROLLOFF: f32 = 0.5;

/// Управление потоковым PCM-голосом (`TgqPlayer` — `SourceDataLine`).
///
/// Дескриптор разделяет один буфер с голосом микшера: методы можно звать
/// из любого потока. [`PcmStreamHandle::stop`] глушит голос мгновенно.
#[derive(Debug, Clone)]
pub struct PcmStreamHandle {
    ring: PcmRing,
    handle: SoundHandle,
}

impl PcmStreamHandle {
    /// Кладёт стерео PCM (чередование L R, little-endian i16, частота
    /// потока) в буфер. Переполнение вытесняет самый старый звук.
    pub fn write(&self, samples: &[i16]) {
        self.ring.write(samples);
    }

    /// Завершает подачу: буфер доигрывается, голос кончается сам.
    pub fn finish(&self) {
        self.ring.finish();
    }

    /// Мгновенное глушение: буфер очищен, голос остановлен (скип ролика).
    pub fn stop(&self) {
        self.ring.clear_and_finish();
    }

    /// Буфер полон: писателю стоит подождать (см. [`PcmRing::is_full`]).
    pub fn is_full(&self) -> bool {
        self.ring.is_full()
    }

    /// Запись завершена и буфер доигран (см. [`PcmRing::is_drained`]).
    pub fn is_drained(&self) -> bool {
        self.ring.is_drained()
    }

    /// Аудио-часы потока в секундах (порт `SourceDataLine
    /// .getMicrosecondPosition`): кадров, вычерпанных микшером.
    pub fn played_seconds(&self) -> f64 {
        self.ring.played_frames() as f64 / f64::from(self.ring.rate())
    }

    /// Кольцевой буфер потока: клон делит буфер с голосом микшера, поэтому
    /// писатель может наполнять его и читать аудио-часы независимо.
    pub fn ring(&self) -> &PcmRing {
        &self.ring
    }

    /// Базовый handle голоса (`SoundHandle::NONE`, если движок отказал).
    pub fn handle(&self) -> SoundHandle {
        self.handle
    }

    /// Поток, не подключённый к микшеру: тот же API для тестов плееров
    /// без звукового устройства (звук из него не слышен).
    pub fn detached(rate: u32) -> Self {
        Self {
            ring: PcmRing::new(rate, DEFAULT_RING_CAPACITY),
            handle: SoundHandle::NONE,
        }
    }
}


#[derive(Debug, Clone, Copy)]
pub(crate) struct StartedVoice {
    pub handle: SoundHandle,
    pub duration_ms: i32,
    pub delay_min: u16,
    pub delay_max: u16,
}

// The in-transit grant owns the voice. Dropping a receiver after the worker
// has played it still stops it, even if no caller ever read the handle.
struct VoiceGrant {
    voice: Option<StartedVoice>,
    tx: mpsc::Sender<Command>,
}

impl VoiceGrant {
    fn accept(mut self) -> Option<StartedVoice> {
        self.voice.take()
    }
}

impl Drop for VoiceGrant {
    fn drop(&mut self) {
        if let Some(voice) = self.voice.take() {
            let _ = self.tx.send(Command::StopImmediately(voice.handle));
        }
    }
}

pub(crate) struct PendingVoice {
    reply: Receiver<Option<VoiceGrant>>,
    cancelled: Arc<AtomicBool>,
}

impl PendingVoice {
    pub(crate) fn poll(&self) -> std::task::Poll<Option<StartedVoice>> {
        match self.reply.try_recv() {
            Ok(grant) => std::task::Poll::Ready(grant.and_then(VoiceGrant::accept)),
            Err(TryRecvError::Empty) => std::task::Poll::Pending,
            Err(TryRecvError::Disconnected) => std::task::Poll::Ready(None),
        }
    }
}

impl Drop for PendingVoice {
    fn drop(&mut self) {
        self.cancelled.store(true, Ordering::Release);
    }
}

enum Command {
    Play {
        category: Arc<str>,
        event: u32,
        pos: Option<Position>,
        /// Свойство для выбора группы по property-ссылкам (-1 — не задано).
        property: i32,
        reply: SyncSender<SoundHandle>,
    },
    PlayAmbience {
        category: Arc<str>,
        event: u32,
        pos: Option<Position>,
        property: i32,
        reply: SyncSender<Option<VoiceGrant>>,
        cancelled: Arc<AtomicBool>,
        tx: mpsc::Sender<Command>,
    },
    Speech {
        id: u32,
        /// Категория речи; `None` — ментор (`SPEECH_MENTOR`).
        category: Option<Arc<str>>,
        reply: SyncSender<SoundHandle>,
    },
    Music {
        track: u32,
        intensity: i32,
        reply: SyncSender<SoundHandle>,
    },
    /// Переключить текущую игровую музыку по интенсивности 0..100.
    SetMusicIntensity(i32),
    /// File-based fallback: музыка из WAV/MP2 вне `MUSIC`-категории.
    MusicFile {
        path: PathBuf,
        reply: SyncSender<SoundHandle>,
    },
    /// Шаг существа: событие 0x314/0x315 (в воде 0x337/0x338) категории
    /// `category`.
    Footstep {
        category: Arc<str>,
        step: Footstep,
        in_water: bool,
        pos: Option<Position>,
        reply: SyncSender<SoundHandle>,
    },
    /// Потоковое PCM для звука TGQ-роликов: голос с кольцевым буфером,
    /// который клиент наполняет сам (`TgqPlayer` → `SourceDataLine`).
    PcmStream {
        rate: u32,
        category: MixCategory,
        reply: SyncSender<PcmStreamHandle>,
    },
    Stop(SoundHandle),
    StopImmediately(SoundHandle),
    /// Переместить звучащий голос (`SoundVoice.setPosition`).
    Move {
        handle: SoundHandle,
        pos: Position,
    },
    StopAll(Arc<str>),
    /// Громкость одного голоса 0..100 (`SoundVoice.setVolume`).
    SetVoiceVolume { handle: SoundHandle, volume: i32 },
    /// Запрос «голос ещё звучит» (порт `SoundManager.isPlaying`).
    IsPlaying {
        handle: SoundHandle,
        reply: SyncSender<bool>,
    },
    /// Громкость группы голоса.
    ScaleVoiceVolume { handle: SoundHandle, scale: f32 },
    GroupVolumeMax {
        handle: SoundHandle,
        reply: SyncSender<Option<u32>>,
    },
    TickThrottle(u64),
    SetListener(mixer::Listener),
    SetOutputMode(crate::mixer::OutputMode),
    SetVolumes(Volumes),
    SetPaused(bool),
    Shutdown,
}

/// Публичный звуковой движок. Держит поток и канал команд; `Drop`
/// останавливает поток и закрывает устройство.
pub struct AudioEngine {
    tx: mpsc::Sender<Command>,
    activity: Arc<mixer::VoiceActivity>,
    thread: Option<JoinHandle<()>>,
    /// Общий бюджет шагов (3 за 200 мс) на всех существ.
    footsteps: Mutex<FootstepThrottle>,
    footstep_clock: Instant,
    /// Каталог звуков: нужен клиенту (`AmbienceDriver`), чтобы узнать,
    /// какие события есть у категории, прежде чем её запускать.
    bank: SoundBank,
}

impl AudioEngine {
    /// Открывает `dk2_root`, звуковой архив и устройство 44100 Гц, стерео.
    pub fn new(dk2_root: impl AsRef<Path>) -> Result<Self, AudioError> {
        // SoundBank (RefCell внутри) не Send: у каталога свой экземпляр для
        // клиентских запросов и свой у звукового потока.
        let bank = SoundBank::open(dk2_root.as_ref())?;
        let thread_bank = SoundBank::open(dk2_root)?;
        let backend = AudioBackend::start()?;
        let (tx, rx) = mpsc::channel();
        let activity = Arc::new(mixer::VoiceActivity::default());
        let worker_activity = activity.clone();
        let thread = thread::Builder::new()
            .name("ok-audio".to_string())
            .spawn(move || EngineState::new(thread_bank, backend, worker_activity).run(rx))?;
        Ok(Self {
            tx,
            activity,
            thread: Some(thread),
            footsteps: Mutex::new(FootstepThrottle::default()),
            footstep_clock: Instant::now(),
            bank,
        })
    }

    /// Играет событие `event` категории `category`; `pos` — позиционный звук.
    pub fn play(&self, category: &str, event: u32, pos: Option<Position>) -> SoundHandle {
        self.request(|reply| Command::Play {
            category: Arc::from(category),
            event,
            pos,
            property: -1,
            reply,
        })
    }

    /// Играет событие с выбором группы по property-ссылкам (`SoundEngine.play`
    /// с ненулевым свойством): ambience подстраивается под интенсивность музыки.
    pub fn play_with_property(
        &self,
        category: &str,
        event: u32,
        pos: Option<Position>,
        property: i32,
    ) -> SoundHandle {
        self.request(|reply| Command::Play {
            category: Arc::from(category),
            event,
            pos,
            property,
            reply,
        })
    }

    /// Start an ambience clip off the render thread; polling never waits for
    /// archive I/O, the decoder or the audio device. There is one in-flight
    /// ticket per layer, and dropping that ticket cancels or reclaims it.
    pub(crate) fn play_ambience(
        &self,
        category: &str,
        event: u32,
        pos: Option<Position>,
        property: i32,
    ) -> PendingVoice {
        let (reply, rx) = mpsc::sync_channel(1);
        let cancelled = Arc::new(AtomicBool::new(false));
        let _ = self.tx.send(Command::PlayAmbience {
            category: Arc::from(category), event, pos, property, reply,
            cancelled: cancelled.clone(), tx: self.tx.clone(),
        });
        PendingVoice { reply: rx, cancelled }
    }

    /// Двигает звучащий голос (`SoundVoice.setPosition`).
    pub fn move_voice(&self, handle: SoundHandle, pos: Position) {
        let _ = self.tx.send(Command::Move { handle, pos });
    }

    /// Играет речь по id события (`SPEECH`-категория).
    pub fn play_speech(&self, id: u32) -> SoundHandle {
        self.request(|reply| Command::Speech {
            id,
            category: None,
            reply,
        })
    }

    /// Речь из категории уровня/персонажа (`SoundState.attachSpeech`):
    /// `category` — имя категории, например `speech_level1`.
    pub fn play_speech_in(&self, category: &str, id: u32) -> SoundHandle {
        self.request(|reply| Command::Speech {
            id,
            category: Some(Arc::from(category)),
            reply,
        })
    }

    /// Запускает сегмент музыки; `intensity` 0..100 выбирает ссылку.
    pub fn play_music(&self, track: u32, intensity: i32) -> SoundHandle {
        self.request(|reply| Command::Music {
            track,
            intensity,
            reply,
        })
    }

    /// Переключает уже играющую игровую музыку на сегмент для интенсивности
    /// 0..100 (`MusicLevel::intensity`). Если музыка не играет или источник
    /// файловый, вызов только запоминает интенсивность.
    pub fn set_music_intensity(&self, intensity: i32) {
        let _ = self
            .tx
            .send(Command::SetMusicIntensity(intensity.clamp(0, 100)));
    }

    /// File-based fallback: играет музыку из WAV/MP2-файла (gapless не
    /// гарантируется). Для уровней, где нет события `MUSIC` в архиве.
    pub fn play_music_file(&self, path: impl Into<PathBuf>) -> SoundHandle {
        self.request(|reply| Command::MusicFile {
            path: path.into(),
            reply,
        })
    }

    /// Шаг существа: `category` — категория существа/материала тайла,
    /// `step` — 0x314/0x315, `pos` — тайл шага. Не чаще 3 шагов за 200 мс
    /// на весь движок (`FootstepSounds.tryAcquire`).
    pub fn play_footstep(
        &self,
        category: &str,
        step: Footstep,
        in_water: bool,
        pos: Option<Position>,
    ) -> SoundHandle {
        let now_ms = self.footstep_clock.elapsed().as_millis() as u64;
        let allowed = self
            .footsteps
            .lock()
            .map(|mut throttle| throttle.try_acquire(now_ms))
            .unwrap_or(false);
        if !allowed {
            return SoundHandle::NONE;
        }
        self.request(|reply| Command::Footstep {
            category: Arc::from(category),
            step,
            in_water,
            pos,
            reply,
        })
    }

    /// Открывает потоковое PCM-сведение (порт `TgqPlayer.initAudio`):
    /// резервирует голос с кольцевым буфером, клиент наполняет его через
    /// [`PcmStreamHandle::write`]. `category` — канал громкости; для звука
    /// роликов это `MixCategory::Movie`.
    pub fn play_pcm_stream(&self, rate: u32, category: MixCategory) -> PcmStreamHandle {
        self.request_pcm_stream(rate, category)
            .unwrap_or_else(|| PcmStreamHandle {
                ring: PcmRing::new(rate, DEFAULT_RING_CAPACITY),
                handle: SoundHandle::NONE,
            })
    }

    fn request_pcm_stream(&self, rate: u32, category: MixCategory) -> Option<PcmStreamHandle> {
        let (reply_tx, reply_rx) = mpsc::sync_channel(1);
        self.tx
            .send(Command::PcmStream {
                rate,
                category,
                reply: reply_tx,
            })
            .ok()?;
        reply_rx.recv_timeout(REPLY_TIMEOUT).ok()
    }

    /// Останавливает голос; устаревший handle игнорируется.
    pub fn stop(&self, handle: SoundHandle) {
        let _ = self.tx.send(Command::Stop(handle));
    }

    /// `SoundVoice.setVolume(0..100)`: громкость одного звучащего голоса.
    pub fn set_voice_volume(&self, handle: SoundHandle, volume: i32) {
        let _ = self.tx.send(Command::SetVoiceVolume {
            handle,
            volume: volume.clamp(0, 100),
        });
    }

    /// Execute the original gain read and write together on the audio thread.
    pub(crate) fn scale_voice_volume(&self, handle: SoundHandle, scale: f32) {
        let _ = self.tx.send(Command::ScaleVoiceVolume { handle, scale });
    }

    /// Есть ли свободный голос сверх одного (`AmbienceBeds.Bed`: второй
    /// слой кровати — роскошь, `MAX_VOICES - active > 1`).
    pub fn can_take_extra_voice(&self) -> bool {
        self.activity.free_voices() > 1
    }

    /// Громкость группы звучащего голоса по шкале 0..100 (`SoundVoice
    /// .getGroup().getVolumeMax`), пока голос жив.
    pub fn voice_group_volume_max(&self, handle: SoundHandle) -> Option<u32> {
        if handle.is_none() {
            return None;
        }
        let (reply_tx, reply_rx) = mpsc::sync_channel(1);
        if self
            .tx
            .send(Command::GroupVolumeMax {
                handle,
                reply: reply_tx,
            })
            .is_err()
        {
            return None;
        }
        reply_rx.recv_timeout(REPLY_TIMEOUT).ok().flatten()
    }

    /// Останавливает все голоса категории `category`.
    pub fn stop_all(&self, category: &str) {
        let _ = self.tx.send(Command::StopAll(Arc::from(category)));
    }

    /// Звучит ли ещё голос `handle` (порт `SoundManager.isPlaying`).
    ///
    /// `false` для [`SoundHandle::NONE`] и устаревших handle. Ответ приходит
    /// из звукового потока, поэтому запрос ограничен [`REPLY_TIMEOUT`].
    pub fn is_playing(&self, handle: SoundHandle) -> bool {
        if handle.is_none() {
            return false;
        }
        let (reply_tx, reply_rx) = mpsc::sync_channel(1);
        if self
            .tx
            .send(Command::IsPlaying {
                handle,
                reply: reply_tx,
            })
            .is_err()
        {
            return false;
        }
        reply_rx.recv_timeout(REPLY_TIMEOUT).unwrap_or(false)
    }

    /// Whether the mixer currently has this voice, without waiting behind
    /// decoding or a full output queue. Use in polling code, not as a FIFO
    /// barrier for a preceding asynchronous stop command (use is_playing there).
    pub fn voice_is_live(&self, handle: SoundHandle) -> bool {
        self.activity.contains(handle)
    }

    /// Once per rendered application frame, before submitting frame audio.
    /// A bounded check happens on the same worker queue as each voice request.
    pub fn tick_throttle(&self) {
        let elapsed_ms = self.footstep_clock.elapsed().as_millis() as u64;
        let _ = self.tx.send(Command::TickThrottle(elapsed_ms));
    }

    /// Moves the listener with the default (positive X to the right) axis.
    pub fn set_listener(&self, pos: Position) {
        self.set_listener_pose(pos, [1.0, 0.0]);
    }

    /// Moves and turns the listener. The right basis is already projected
    /// onto X/Z by the renderer and needs no device-specific camera types.
    pub fn set_listener_pose(&self, position: Position, right: [f32; 2]) {
        let right = if right.iter().all(|r| r.is_finite()) { right } else { [1.0, 0.0] };
        let _ = self.tx.send(Command::SetListener(mixer::Listener { position, right }));
    }

    pub fn set_output_mode(&self, mode: crate::mixer::OutputMode) {
        let _ = self.tx.send(Command::SetOutputMode(mode));
    }

    /// Задаёт громкости каналов; значения ограничиваются 0..1.
    pub fn set_volumes(&self, volumes: Volumes) {
        let _ = self.tx.send(Command::SetVolumes(volumes));
    }

    /// Удобная форма [`AudioEngine::set_volumes`].
    pub fn set_volume_parts(&self, master: f32, music: f32, voice: f32, sfx: f32) {
        self.set_volumes(Volumes::new(master, music, voice, sfx));
    }

    /// Пауза: микшер не двигается, устройство играет тишину.
    pub fn set_paused(&self, paused: bool) {
        let _ = self.tx.send(Command::SetPaused(paused));
    }

    /// Категория звуков по имени (`SoundManager.loadCategory`), если она
    /// есть в каталоге установки.
    pub fn category(&self, name: &str) -> Option<Arc<SoundCategory>> {
        self.bank.category(name)
    }

    fn request(&self, command: impl FnOnce(SyncSender<SoundHandle>) -> Command) -> SoundHandle {
        let (reply_tx, reply_rx) = mpsc::sync_channel(1);
        if self.tx.send(command(reply_tx)).is_err() {
            return SoundHandle::NONE;
        }
        reply_rx
            .recv_timeout(REPLY_TIMEOUT)
            .unwrap_or(SoundHandle::NONE)
    }
}

impl Drop for AudioEngine {
    fn drop(&mut self) {
        let _ = self.tx.send(Command::Shutdown);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

/// Играющая игровая музыка: трек (`None` — файл) и текущий сегмент.
#[derive(Debug, Clone, Copy)]
struct MusicPlayback {
    track: Option<u32>,
    /// 0-based группа; `None` для файлового источника.
    group: Option<usize>,
    intensity: i32,
    handle: SoundHandle,
}

struct ScheduledVoice {
    handle: SoundHandle,
    clip: ClipRequest,
    pos: Option<Position>,
    /// Distance contributes to rank when the event is created (SoundVoice).
    rank: i64,
    start_time: Instant,
}

impl ScheduledVoice {
    fn repeating(&self) -> bool {
        matches!(crate::ambience::behaviour(self.clip.event_flags),
            crate::ambience::Behaviour::Repeat | crate::ambience::Behaviour::RepeatLoopEach)
    }
}

struct PlayingChain {
    parent: SoundHandle,
    category: Arc<str>,
    event_id: u32,
    pos: Option<Position>,
    next_at: Instant,
}

impl PlayingChain {
    /// Java schedules segmented loops by authored sample duration and
    /// repeaters by a separate random delay after each segment starts.
    fn next_delay(clip: &ClipRequest) -> Option<Duration> {
        if clip.event_flags & crate::category::event_flag::SEGMENTED != 0 {
            Some(Duration::from_millis(clip.duration_ms.max(1) as u64))
        } else {
            let delay = crate::ambience::delay(clip.delay_min, clip.delay_max);
            (delay != 0).then(|| Duration::from_millis(250 + u64::from(delay)))
        }
    }
}

struct EngineState {
    bank: SoundBank,
    mixer: Mixer,
    backend: AudioBackend,
    /// Активные голоса и их категория (для `stop_all`).
    active: Vec<(SoundHandle, Arc<str>)>,
    pending: Vec<ScheduledVoice>,
    deferred: VecDeque<ScheduledVoice>,
    chains: Vec<PlayingChain>,
    listener: Position,
    paused: bool,
    throttle: SoundThrottle,
    music: Option<MusicPlayback>,
    music_intensity: i32,
}

thread_local! {
    /// `SoundRng.random`: в Java это статический `java.util.Random` на весь
    /// процесс, поэтому один поток на поток.
    static SOUND_RNG: std::cell::RefCell<JavaRandom> =
        std::cell::RefCell::new(JavaRandom::new(0));
}

/// `java.util.Random` (48-битный LCG): нужен для общего потока `SoundRng`.
struct JavaRandom(u64);

impl JavaRandom {
    const MULTIPLIER: u64 = 0x5DEECE66D;
    const MASK: u64 = (1 << 48) - 1;

    fn new(seed: i64) -> Self {
        Self((seed as u64 ^ Self::MULTIPLIER) & Self::MASK)
    }

    fn next(&mut self, bits: u32) -> u32 {
        self.0 = self.0.wrapping_mul(Self::MULTIPLIER).wrapping_add(11) & Self::MASK;
        (self.0 >> (48 - bits)) as u32
    }

    fn next_int(&mut self, bound: u32) -> u32 {
        assert!(bound > 0);
        if bound.is_power_of_two() {
            return ((u64::from(bound) * u64::from(self.next(31))) >> 31) as u32;
        }
        loop {
            let bits = self.next(31);
            let value = bits % bound;
            if bits - value + (bound - 1) <= i32::MAX as u32 {
                return value;
            }
        }
    }
}

/// `SoundRng.nextInt(bound)` на общем потоке звука.
pub(crate) fn sound_rng_next_int(bound: u32) -> u32 {
    SOUND_RNG.with(|rng| rng.borrow_mut().next_int(bound))
}

impl EngineState {
    fn new(bank: SoundBank, backend: AudioBackend, activity: Arc<mixer::VoiceActivity>) -> Self {
        Self {
            bank,
            mixer: Mixer::with_activity(Volumes::default(), activity),
            backend,
            active: Vec::new(),
            pending: Vec::new(),
            deferred: VecDeque::new(),
            chains: Vec::new(),
            listener: Position::default(),
            paused: false,
            throttle: SoundThrottle::new(),
            music: None,
            music_intensity: 0,
        }
    }

    fn run(mut self, rx: Receiver<Command>) {
        let mut buffer = vec![0i16; BUFFER_FRAMES * mixer::FRAME_SAMPLES];
        loop {
            loop {
                match rx.try_recv() {
                    Ok(command) => {
                        if !self.handle(command) {
                            return;
                        }
                    }
                    Err(TryRecvError::Empty) => break,
                    Err(TryRecvError::Disconnected) => return,
                }
            }

            if self.paused {
                buffer.fill(0);
            } else {
                let now = Instant::now();
                self.advance_event_voices(now);
                self.advance_chains(now);
                self.mixer.mix(&mut buffer);
            }
            self.prune_active();

            if !self.backend.send(buffer.clone()) {
                return;
            }
        }
    }

    fn can_play(&mut self, category: &str, event: u32) -> bool {
        // Java discards the request before RNG/sample resolution, but after event lookup.
        !SoundThrottle::is_throttled(event)
            || (self.bank.category(category).is_some_and(|bank| bank.events.contains_key(&event))
                && self.throttle.allow(event))
    }

    fn handle(&mut self, command: Command) -> bool {
        match command {
            Command::Play {
                category,
                event,
                pos,
                property,
                reply,
            } => {
                if self.paused || !self.can_play(&category, event) {
                    let _ = reply.send(SoundHandle::NONE);
                } else {
                    match self.bank.resolve(&category, event, property) {
                        Some(clip) => {
                            self.request_event_voice(category, clip, pos, reply);
                        }
                        None => {
                            let _ = reply.send(SoundHandle::NONE);
                        }
                    }
                }
            }
            Command::PlayAmbience { category, event, pos, property, reply, cancelled, tx } => {
                if self.paused || cancelled.load(Ordering::Acquire) || !self.can_play(&category, event) {
                    let _ = reply.send(None);
                    return true;
                }
                let Some(clip) = self.bank.resolve(&category, event, property) else {
                    let _ = reply.send(None);
                    return true;
                };
                if cancelled.load(Ordering::Acquire) {
                    return true;
                }
                let (duration_ms, delay_min, delay_max) = (clip.duration_ms, clip.delay_min, clip.delay_max);
                let grant = self.queue_event_voice(category, clip, pos, Instant::now()).map(|handle| {
                    VoiceGrant {
                        voice: Some(StartedVoice { handle, duration_ms, delay_min, delay_max }),
                        tx,
                    }
                });
                if let Err(mpsc::SendError(Some(grant))) = reply.send(grant) {
                    if let Some(voice) = grant.accept() {
                        self.stop_immediately(voice.handle);
                    }
                }
            }
            Command::Speech {
                id,
                category,
                reply,
            } => {
                let clip = if self.paused {
                    None
                } else {
                    match &category {
                        Some(category) => self.bank.resolve(category, id, -1),
                        None => self.bank.resolve_speech(id),
                    }
                };
                match clip {
                    Some(mut clip) => {
                        clip.looping = false;
                        clip.event_flags &= !crate::category::event_flag::REPEATING;
                        clip.category = MixCategory::Voice;
                        let name: Arc<str> = match &category {
                            Some(category) => category.clone(),
                            None => Arc::from(archive::SPEECH_PREFIX),
                        };
                        self.request_event_voice(name, clip, None, reply);
                    }
                    None => {
                        let _ = reply.send(SoundHandle::NONE);
                    }
                }
            }
            Command::Music {
                track,
                intensity,
                reply,
            } => {
                self.stop_music();
                self.music_intensity = intensity.clamp(0, 100);
                let segment = if self.paused {
                    None
                } else {
                    self.bank
                        .resolve_music_segment(track, self.music_intensity, None)
                };
                match segment {
                    Some(segment) => {
                        let group = segment.group_index;
                        let mut clip = segment.clip;
                        clip.looping = true;
                        clip.category = MixCategory::Music;
                        if let Some(handle) =
                            self.start_clip(Arc::from("MUSIC"), clip, None, reply)
                        {
                            self.music = Some(MusicPlayback {
                                track: Some(track),
                                group: Some(group),
                                intensity: self.music_intensity,
                                handle,
                            });
                        }
                    }
                    None => {
                        let _ = reply.send(SoundHandle::NONE);
                    }
                }
            }
            Command::SetMusicIntensity(intensity) => {
                self.music_intensity = intensity.clamp(0, 100);
                self.switch_music_if_needed();
            }
            Command::MusicFile { path, reply } => {
                self.stop_music();
                let clip = if self.paused {
                    None
                } else {
                    clip_from_file(&path)
                };
                match clip {
                    Some(mut clip) => {
                        clip.looping = true;
                        clip.category = MixCategory::Music;
                        if let Some(handle) =
                            self.start_clip(Arc::from("MUSIC"), clip, None, reply)
                        {
                            self.music = Some(MusicPlayback {
                                track: None,
                                group: None,
                                intensity: self.music_intensity,
                                handle,
                            });
                        }
                    }
                    None => {
                        let _ = reply.send(SoundHandle::NONE);
                    }
                }
            }
            Command::Footstep {
                category,
                step,
                in_water,
                pos,
                reply,
            } => {
                let event = step.event_in_water(in_water);
                if self.paused || !self.can_play(&category, event) {
                    let _ = reply.send(SoundHandle::NONE);
                } else {
                    match self.bank.resolve(&category, event, -1) {
                        Some(clip) => {
                            self.request_event_voice(category, clip, pos, reply);
                        }
                        None => {
                            let _ = reply.send(SoundHandle::NONE);
                        }
                    }
                }
            }
            Command::PcmStream { rate, category, reply } => {
                let handle = if self.paused {
                    None
                } else {
                    self.mixer.reserve()
                };
                let Some(slot) = handle else {
                    let _ = reply.send(PcmStreamHandle {
                        ring: PcmRing::new(rate, DEFAULT_RING_CAPACITY),
                        handle: SoundHandle::NONE,
                    });
                    return true;
                };
                let ring = PcmRing::new(rate, DEFAULT_RING_CAPACITY);
                let voice = Voice {
                    source: VoiceSource::Stream(ring.clone()),
                    gain: 1.0,
                    pan: 0.0,
                    category,
                    position: None,
                };
                if !self.mixer.set_voice(slot, voice) {
                    let _ = reply.send(PcmStreamHandle {
                        ring: PcmRing::new(rate, DEFAULT_RING_CAPACITY),
                        handle: SoundHandle::NONE,
                    });
                    return true;
                }
                self.active.push((slot, Arc::from("MOVIE_STREAM")));
                let _ = reply.send(PcmStreamHandle {
                    ring,
                    handle: slot,
                });
            }
            Command::Move { handle, pos } => {
                if let Some(queued) = self.pending.iter_mut().chain(self.deferred.iter_mut())
                    .find(|queued| queued.handle == handle && queued.pos.is_some())
                {
                    queued.pos = Some(pos);
                }
                if let Some(chain) = self.chains.iter_mut().find(|chain| chain.parent == handle && chain.pos.is_some()) {
                    chain.pos = Some(pos);
                }
                let _ = self.mixer.set_voice_position(handle, pos, self.listener);
            }
            // Java marks the voice stopped, then update sees isFinished
            // and stops backend and children before reaching its fade branch.
            Command::Stop(handle) | Command::StopImmediately(handle) => self.stop_immediately(handle),
            Command::StopAll(category) => {
                let handles: Vec<_> = self.active.iter()
                    .filter_map(|(handle, name)| name.eq_ignore_ascii_case(&category).then_some(*handle))
                    .collect();
                for handle in handles {
                    self.stop_immediately(handle);
                }
            }
            Command::ScaleVoiceVolume { handle, scale } => {
                if let Some(max) = self.mixer.voice_group_volume_max(handle) {
                    let volume = ((max as f32 * scale).round() as i32).clamp(0, 100);
                    self.mixer.set_voice_gain(handle, volume as f32 / 100.0);
                }
            }
            Command::GroupVolumeMax { handle, reply } => {
                let _ = reply.send(self.mixer.voice_group_volume_max(handle));
            }
            Command::SetVoiceVolume { handle, volume } => {
                if let Some(queued) = self.pending.iter_mut().chain(self.deferred.iter_mut())
                    .find(|queued| queued.handle == handle)
                {
                    queued.clip.gain = volume as f32 / 100.0;
                }
                self.mixer.set_voice_gain(handle, volume as f32 / 100.0);
            }
            Command::IsPlaying { handle, reply } => {
                let _ = reply.send(self.mixer.is_playing(handle));
            }
            Command::TickThrottle(elapsed_ms) => self.throttle.tick(elapsed_ms),
            Command::SetListener(listener) => {
                self.listener = listener.position;
                self.mixer.set_listener(listener);
            }
            Command::SetOutputMode(mode) => self.mixer.set_output_mode(mode),
            Command::SetVolumes(volumes) => self.mixer.set_volumes(volumes),
            Command::SetPaused(paused) => {
                if self.paused != paused {
                    self.paused = paused;
                    self.backend.set_paused(paused);
                }
            }
            Command::Shutdown => return false,
        }
        true
    }

    fn stop_immediately(&mut self, handle: SoundHandle) {
        self.mixer.stop(handle);
        self.remove_active_tracking(handle);
    }

    fn remove_active_tracking(&mut self, handle: SoundHandle) {
        self.active.retain(|(active, _)| *active != handle);
        self.pending.retain(|queued| queued.handle != handle);
        self.deferred.retain(|queued| queued.handle != handle);
        self.chains.retain(|chain| chain.parent != handle);
        self.mixer.finish_chain(handle);
        if self.music.is_some_and(|music| music.handle == handle) {
            self.music = None;
        }
    }

    fn request_event_voice(
        &mut self, category: Arc<str>, clip: ClipRequest,
        pos: Option<Position>, reply: SyncSender<SoundHandle>,
    ) {
        let handle = self.queue_event_voice(category, clip, pos, Instant::now())
            .unwrap_or(SoundHandle::NONE);
        if reply.send(handle).is_err() {
            self.stop_immediately(handle);
        }
    }

    fn queue_event_voice(
        &mut self, category: Arc<str>, mut clip: ClipRequest, pos: Option<Position>, now: Instant,
    ) -> Option<SoundHandle> {
        // Only REPEAT_LOOP_EACH loops its actual PCM. Repeating events
        // instead schedule selected segments or are driven by the layer.
        clip.looping = crate::ambience::behaviour(clip.event_flags) == crate::ambience::Behaviour::RepeatLoopEach;
        let delayed = clip.event_flags & crate::category::event_flag::DEFERRED != 0;
        let repeating = matches!(crate::ambience::behaviour(clip.event_flags),
            crate::ambience::Behaviour::Repeat | crate::ambience::Behaviour::RepeatLoopEach);
        if (delayed || !repeating) && self.spatial(&clip, pos).is_none() {
            return None;
        }
        let handle = self.mixer.reserve()?;
        let distance = pos.map_or(0.0, |p| self.listener.distance(p));
        let rank = (i64::from(clip.priority) << 40)
            + (((clip.gain * 100.0).round() as i64) << 24) - (distance * 16.0) as i64;
        let delay = crate::ambience::delay(clip.delay_min, clip.delay_max);
        let voice = ScheduledVoice { handle, clip, pos, rank, start_time: now + Duration::from_millis(delay.into()) };
        self.active.push((handle, category));
        if delayed {
            self.deferred.push_back(voice);
        } else {
            self.pending.push(voice);
        }
        Some(handle)
    }

    fn advance_event_voices(&mut self, now: Instant) {
        self.pending.sort_by_key(|v| std::cmp::Reverse(v.rank));
        let mut audible = self.mixer.audible_event_voices();
        for voice in std::mem::take(&mut self.pending) {
            if !self.mixer.is_active(voice.handle) {
                continue;
            }
            let eligible = self.spatial(&voice.clip, voice.pos).is_some();
            if !voice.repeating() && (!eligible || now.saturating_duration_since(voice.start_time) > MAX_PENDING_AGE) {
                self.stop_immediately(voice.handle);
            } else if !eligible || audible >= MAX_AUDIBLE_EVENT_VOICES {
                self.pending.push(voice);
            } else if let Some(decoded) = self.decode_voice(&voice.clip, voice.pos) {
                if self.mixer.set_voice(voice.handle, decoded) {
                    audible += 1;
                    self.maybe_start_chain(&voice, now);
                }
            } else {
                self.stop_immediately(voice.handle);
            }
        }
        // Java promotes deferred voices FIFO after completing this mixer tick's
        // pending-admission pass. A later due entry cannot jump the queue.
        while let Some(front) = self.deferred.front() {
            if !self.mixer.is_active(front.handle) {
                self.deferred.pop_front();
            } else if front.start_time <= now {
                self.pending.push(self.deferred.pop_front().unwrap());
            } else {
                break;
            }
        }
    }

    fn maybe_start_chain(&mut self, voice: &ScheduledVoice, now: Instant) {
        if !crate::ambience::chains_itself(voice.clip.event_flags) {
            return;
        }
        let Some(delay) = PlayingChain::next_delay(&voice.clip) else { return; };
        let Some((_, category)) = self.active.iter().find(|(handle, _)| *handle == voice.handle) else {
            return;
        };
        if self.mixer.start_chain(voice.handle) {
            self.chains.push(PlayingChain {
                parent: voice.handle, category: category.clone(), event_id: voice.clip.event_id,
                pos: voice.pos, next_at: now + delay,
            });
        }
    }

    fn advance_chains(&mut self, now: Instant) {
        let chains = std::mem::take(&mut self.chains);
        for mut chain in chains {
            if !self.mixer.is_playing(chain.parent) {
                self.mixer.finish_chain(chain.parent);
                continue;
            }
            if now < chain.next_at {
                self.chains.push(chain);
                continue;
            }
            let Some(clip) = self.bank.resolve_chain_child(&chain.category, chain.event_id) else {
                self.mixer.finish_chain(chain.parent);
                continue;
            };
            if let Some(voice) = self.decode_voice(&clip, chain.pos) {
                self.mixer.add_chain_child(chain.parent, voice);
            }
            if let Some(delay) = PlayingChain::next_delay(&clip) {
                chain.next_at = now + delay;
                self.chains.push(chain);
            } else {
                self.mixer.finish_chain(chain.parent);
            }
        }
    }

    fn prune_active(&mut self) {
        let mixer = &self.mixer;
        self.active.retain(|(handle, _)| mixer.is_active(*handle));
    }
}

impl EngineState {
    fn start_clip(
        &mut self,
        category: Arc<str>,
        clip: ClipRequest,
        pos: Option<Position>,
        reply: SyncSender<SoundHandle>,
    ) -> Option<SoundHandle> {
        let Some(voice) = self.decode_voice(&clip, pos) else {
            let _ = reply.send(SoundHandle::NONE);
            return None;
        };
        let Some(handle) = self.mixer.add(voice) else {
            let _ = reply.send(SoundHandle::NONE);
            return None;
        };
        self.active.push((handle, category));
        if reply.send(handle).is_err() {
            self.stop_immediately(handle);
            return None;
        }
        Some(handle)
    }

    /// Декодирует клип и проверяет дальность; микшер панорамирует по текущей камере.
    fn decode_voice(&self, clip: &ClipRequest, pos: Option<Position>) -> Option<Voice> {
        let distance_gain = self.spatial(clip, pos)?;
        let decoded = match decoder::decode_clip(&clip.to_sdt_clip()) {
            Ok(decoded) => decoded,
            Err(error) => {
                log::warn!("decode {:?} {} ({} bytes, {} Hz, {:?} PCM): {error}",
                    clip.format, clip.clip_name, clip.payload.len(), clip.sample_rate, clip.pcm_bytes);
                return None;
            }
        };
        let gain = (clip.gain.clamp(0.0, 1.0) * distance_gain).clamp(0.0, 1.0);
        Some(Voice {
            source: VoiceSource::Clip {
                samples: Arc::from(decoded.samples),
                rate: clip.playback_rate(decoded.rate),
                pos: 0.0,
                looped: clip.looping,
            },
            gain,
            pan: 0.0,
            category: clip.category,
            position: pos.filter(|_| clip.max_distance > 0.0),
        })
    }

    fn stop_music(&mut self) {
        if let Some(music) = self.music.take() {
            self.mixer.stop(music.handle);
            self.active.retain(|(handle, _)| *handle != music.handle);
        }
    }

    /// `MusicLevel::intensity` -> следующий сегмент трека. Голос заменяется в
    /// том же слоте после декодирования, поэтому между сегментами нет
    /// тишины (gapless на границе 20-мс буфера).
    fn switch_music_if_needed(&mut self) {
        let Some(music) = self.music else { return };
        let Some(track) = music.track else {
            // Интенсивность не влияет на файловый fallback.
            return;
        };
        if self.paused || !self.mixer.is_active(music.handle) {
            self.music = None;
            return;
        }
        let Some(segment) =
            self.bank
                .resolve_music_segment(track, self.music_intensity, music.group)
        else {
            return;
        };
        if Some(segment.group_index) == music.group {
            if let Some(current) = self.music.as_mut() {
                current.intensity = self.music_intensity;
            }
            return;
        }
        let Some(voice) = self.decode_voice(&segment.clip, None) else {
            return;
        };
        if self.mixer.set_voice(music.handle, voice) {
            if let Some(current) = self.music.as_mut() {
                current.group = Some(segment.group_index);
                current.intensity = self.music_intensity;
            }
        }
    }

    /// Громкость расстояния; `None` — источник вне слышимости.
    fn spatial(&self, clip: &ClipRequest, pos: Option<Position>) -> Option<f32> {
        let Some(position) = pos else {
            return Some(1.0);
        };
        let max_distance = qmixer_maximum_in_tiles(clip.max_distance);
        let distance = self.listener.distance(position);
        if distance > max_distance {
            return None;
        }
        let gain =
            REF_DISTANCE / (REF_DISTANCE + ROLLOFF * (distance.max(REF_DISTANCE) - REF_DISTANCE));
        Some(gain)
    }
}

/// File-based fallback: WAV (только RIFF) или MPEG-1/2 layer 1/2.
fn clip_from_file(path: &Path) -> Option<ClipRequest> {
    let bytes = std::fs::read(path).ok()?;
    let extension = path.extension()?.to_str()?.to_ascii_lowercase();
    let format = match extension.as_str() {
        "wav" | "wave"
            if bytes.len() >= 12
                && bytes.starts_with(b"RIFF")
                && bytes[8..12].starts_with(b"WAVE") =>
        {
            ClipFormat::Wav
        }
        "mp2" | "mp1" | "mpa" => ClipFormat::Mp2,
        _ => return None,
    };
    Some(ClipRequest {
        payload: Arc::from(bytes),
        format,
        clip_name: path
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default(),
        sample_rate: 0,
        channels: 0,
        bits_per_sample: 16,
        pcm_bytes: None,
        duration_ms: 0,
        delay_min: 0,
        delay_max: 0,
        event_id: 0,
        event_flags: 0,
        priority: 0,
        gain: 1.0,
        pitch: 1.0,
        max_distance: 0.0,
        looping: true,
        category: MixCategory::Music,
    })
}

/// `AudioSpec.qmixerMaximumInTiles`: максимум группы в тайлах.
fn qmixer_maximum_in_tiles(group_maximum: f32) -> f32 {
    let maximum = if group_maximum > 2.0 {
        group_maximum
    } else {
        QMIXER_MIN_MAX
    };
    maximum / 2.0
}

#[cfg(test)]
mod pending_voice_tests {
    use super::*;

    #[test]
    fn grant_reclaims_unclaimed_voice_but_never_cancels_accepted_voice() {
        for accept in [false, true] {
            let (tx, commands) = mpsc::channel();
            let (reply, rx) = mpsc::sync_channel(1);
            let cancelled = Arc::new(AtomicBool::new(false));
            let pending = PendingVoice { reply: rx, cancelled: cancelled.clone() };
            assert!(pending.poll().is_pending());
            let handle = SoundHandle(2, 3);
            assert!(reply.send(Some(VoiceGrant {
                voice: Some(StartedVoice { handle, duration_ms: 2100, delay_min: 250, delay_max: 400 }),
                tx,
            })).is_ok());
            if accept {
                let std::task::Poll::Ready(Some(voice)) = pending.poll() else { panic!("missing grant") };
                assert_eq!((voice.handle, voice.duration_ms, voice.delay_min, voice.delay_max),
                    (handle, 2100, 250, 400));
            }
            drop(pending);
            assert!(cancelled.load(Ordering::Acquire));
            if accept {
                assert!(commands.try_recv().is_err());
            } else {
                assert!(matches!(commands.try_recv(), Ok(Command::StopImmediately(voice)) if voice == handle));
            }
        }
    }
}

#[cfg(all(test, not(windows)))]
mod event_scheduler_tests {
    use super::*;
    use crate::category::event_flag;

    fn state() -> EngineState {
        EngineState::new(SoundBank::open(std::env::temp_dir()).unwrap(),
            AudioBackend::start().unwrap(), Arc::default())
    }

    fn clip(priority: i32, event_flags: u16, delay: u16) -> ClipRequest {
        ClipRequest {
            payload: Arc::from([255u8, 127, 255, 127]),
            format: ClipFormat::Wav, clip_name: "Fixture".into(),
            sample_rate: mixer::SAMPLE_RATE, channels: 1, bits_per_sample: 16,
            pcm_bytes: Some(4), duration_ms: 100, delay_min: delay, delay_max: delay,
            event_id: 1, event_flags, priority, gain: 1.0, pitch: 1.0, max_distance: 8.0,
            looping: false, category: MixCategory::Sfx,
        }
    }

    #[test]
    fn deferred_voices_remain_silent_and_follow_fifo_until_due() {
        let mut state = state();
        let now = Instant::now();
        let slow = state.queue_event_voice(Arc::from("slow"),
            clip(0, event_flag::DEFERRED, 260), None, now).unwrap();
        let fast = state.queue_event_voice(Arc::from("fast"),
            clip(0, event_flag::DEFERRED, 10), None, now).unwrap();
        state.advance_event_voices(now + Duration::from_millis(90));
        assert!(state.mixer.is_active(slow) && state.mixer.is_active(fast));
        assert_eq!(state.mixer.mix_frames(8), [0; 16]);
        assert_eq!(state.deferred.len(), 2);
        let due = now + Duration::from_millis(260);
        state.advance_event_voices(due);
        assert!(state.deferred.is_empty());
        assert_eq!(state.pending[0].handle, slow);
        assert_eq!(state.pending[1].handle, fast);
        state.advance_event_voices(due);
        assert_eq!(state.mixer.audible_event_voices(), 2);
    }

    #[test]
    fn audible_budget_ranks_waiters_and_expires_a_stale_one_shot() {
        let mut state = state();
        let now = Instant::now();
        let blocker = Voice::new(Arc::from([0i16; 2]), mixer::SAMPLE_RATE, MixCategory::Sfx);
        for _ in 0..23 {
            state.mixer.add(blocker.clone()).unwrap();
        }
        let low = state.queue_event_voice(Arc::from("low"), clip(1, 0, 0), None, now).unwrap();
        let high = state.queue_event_voice(Arc::from("high"), clip(10, 0, 0), None, now).unwrap();
        state.advance_event_voices(now);
        assert_eq!(state.mixer.audible_event_voices(), 24);
        assert!(state.mixer.voice_group_volume_max(high).is_some());
        assert!(state.mixer.voice_group_volume_max(low).is_none());
        assert!(state.mixer.is_active(low));
        state.advance_event_voices(now + MAX_PENDING_AGE + Duration::from_millis(1));
        assert!(!state.mixer.is_active(low));
        assert!(state.mixer.is_active(high));
    }

    fn chain_group(amplitude: i16, duration_ms: i32, weight: u16) -> archive::SoundEventGroup {
        let mut sdt = Vec::new();
        for value in [1u32, 8, 40, 4] { sdt.extend(value.to_le_bytes()); }
        let mut name = [0u8; 16];
        name[..9].copy_from_slice(b"CHAIN.WAV");
        sdt.extend(name);
        sdt.extend((mixer::SAMPLE_RATE as u16).to_le_bytes());
        sdt.extend([16, 2]); // mono i16
        for value in [0u32, 4, 0] { sdt.extend(value.to_le_bytes()); }
        for _ in 0..2 { sdt.extend(amplitude.to_le_bytes()); }
        let archive = archive::SoundArchive {
            name: "chain".into(), sdt_path: None,
            sdt: Some(Arc::new(archive::SdtFile::parse(&sdt).unwrap())),
            clip_names: vec![Some("CHAIN.WAV".into())], clip_pcm_bytes: vec![4],
        };
        archive::SoundEventGroup {
            volume_min: 100, volume_max: 100, pitch_min: 0, pitch_max: 0,
            delay_min: 0, delay_max: 0, property_key1: 0, property_flags1: 0,
            property_key2: 0, property_flags2: 0, cumulative_weight: weight, max_distance: 0.0,
            samples: vec![archive::SoundSample {
                clip: 1, cumulative_weight: 1, duration_ms, bank_ref: 1,
                archive: Some(Arc::new(archive)),
            }],
            links: Vec::new(),
        }
    }

    #[test]
    fn worker_footstep_path_respects_global_slow_frame_throttle() {
        let mut state = state();
        let id = Footstep::WADING_A;
        state.bank.add_test_category(archive::SoundCategory {
            name: "STEP".into(), folder: PathBuf::new(), channel_mask: 0,
            eax_environment: 0, eax_volume: 0.0, eax_decay: 0.0, eax_damping: 0.0,
            events: [(id, archive::SoundEvent {
                id, priority: 0, flags: 0, groups: vec![chain_group(1000, 50, 10)],
            })].into(),
        });
        let footstep = |state: &mut EngineState| {
            let (reply, rx) = mpsc::sync_channel(1);
            state.handle(Command::Footstep {
                category: Arc::from("STEP"), step: Footstep::A, in_water: true, pos: None, reply,
            });
            rx.recv().unwrap()
        };
        state.handle(Command::TickThrottle(0));
        state.handle(Command::TickThrottle(550));
        assert!(footstep(&mut state).is_none(), "500+ ms suppresses a wading request");
        state.handle(Command::TickThrottle(570));
        assert!(!footstep(&mut state).is_none(), "normal frames admit the same sound");
    }

    #[test]
    fn segmented_event_selects_another_sample_at_its_authored_boundary() {
        let mut state = state();
        state.mixer.set_volumes(Volumes::new(1.0, 1.0, 1.0, 1.0));
        state.bank.add_test_category(archive::SoundCategory {
            name: "CHAIN".into(), folder: PathBuf::new(), channel_mask: 0,
            eax_environment: 0, eax_volume: 0.0, eax_decay: 0.0, eax_damping: 0.0,
            events: [(1, archive::SoundEvent {
                id: 1, priority: 0, flags: event_flag::REPEATING | event_flag::SEGMENTED,
                groups: vec![chain_group(1000, 50, 0), chain_group(2000, 100, 10)],
            })].into(),
        });
        let now = Instant::now();
        let request = state.bank.resolve("CHAIN", 1, -1).unwrap();
        let handle = state.queue_event_voice(Arc::from("CHAIN"), request, None, now).unwrap();
        state.advance_event_voices(now);
        assert_eq!(state.mixer.mix_frames(3), [1000, 1000, 1000, 1000, 0, 0]);
        state.advance_chains(now + Duration::from_millis(49));
        assert_eq!(state.mixer.mix_frames(1), [0, 0]);
        state.advance_chains(now + Duration::from_millis(50));
        assert_eq!(state.mixer.mix_frames(1), [2000, 2000]);
        assert!(state.mixer.is_playing(handle));
        assert_eq!(state.mixer.active_voices(), 1);
        assert!(state.handle(Command::Stop(handle)));
        state.advance_chains(now + Duration::from_secs(1));
        assert!(state.chains.is_empty());
        assert!(!state.mixer.is_playing(handle));
    }

    #[test]
    fn repeater_without_delay_plays_only_one_sample() {
        let mut state = state();
        let now = Instant::now();
        let request = clip(1, event_flag::REPEATING, 0);
        let handle = state.queue_event_voice(Arc::from("repeat"), request, None, now).unwrap();
        state.advance_event_voices(now);
        assert!(state.chains.is_empty());
        state.mixer.mix_frames(5);
        assert!(!state.mixer.is_active(handle));
    }

    #[test]
    fn stopped_waiting_handle_does_not_start_when_its_time_arrives() {
        let mut state = state();
        let now = Instant::now();
        let handle = state.queue_event_voice(Arc::from("cancelled"),
            clip(0, event_flag::DEFERRED, 100), None, now).unwrap();
        assert!(state.handle(Command::Stop(handle)));
        state.advance_event_voices(now + Duration::from_millis(100));
        state.advance_event_voices(now + Duration::from_millis(101));
        assert_eq!(state.mixer.active_voices(), 0);
    }
}

#[cfg(all(test, not(windows)))]
mod voice_poll_bench {
    use super::*;
    #[test]
    #[ignore = "timing comparison using the paced Linux audio backend"]
    fn compare_live_voice_observation_to_fifo_barrier() {
        let engine = AudioEngine::new(std::env::temp_dir()).unwrap();
        // An unfinished PCM stream remains active without original game assets.
        let stream = engine.play_pcm_stream(mixer::SAMPLE_RATE, MixCategory::Movie);
        assert!(!stream.handle().is_none());
        let handle = stream.handle();
        let calls = 32;
        let before = Instant::now();
        for _ in 0..calls { assert!(engine.is_playing(handle)); }
        let sync = before.elapsed();
        let after = Instant::now();
        for _ in 0..calls { assert!(engine.voice_is_live(handle)); }
        eprintln!("voice status x{calls}: FIFO {sync:?}, observation {:?}", after.elapsed());
        engine.stop(handle);
        assert!(!engine.is_playing(handle)); // explicit command barrier
        assert!(!engine.voice_is_live(handle));
    }
}
