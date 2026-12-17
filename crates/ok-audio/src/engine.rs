//! Поток декодирования и микшера, канал команд и публичный [`AudioEngine`].
//!
//! Один фоновый поток последовательно: принимает команды, декодирует клип,
//! кладёт голос в микшер и отдаёт 20-мс стереобуферы в [`AudioBackend`].
//! Разрешение категории/события оставлено модулю [`crate::archive`].

use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, SyncSender, TryRecvError};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use crate::archive::{self, ClipFormat, ClipRequest, SoundBank, SoundCategory};
use crate::backend::AudioBackend;
use crate::decoder;
use crate::mixer::{self, MixCategory, Mixer, PcmRing, Voice, VoiceSource, BUFFER_FRAMES, DEFAULT_RING_CAPACITY};
use crate::settings::Volumes;
use crate::throttle::{Footstep, FootstepThrottle};
use crate::{AudioError, Position, SoundHandle};

/// Сколько ждать, пока поток звука выделит слот под handle.
const REPLY_TIMEOUT: Duration = Duration::from_millis(500);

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

/// Элемент очереди ещё не принадлежит писателю: при гонке с тайм-аутом
/// отправка в буферизованный канал может успеть до удаления получателя.
struct PendingPcmStream(Option<PcmStreamHandle>);

impl PendingPcmStream {
    fn claim(mut self) -> Option<PcmStreamHandle> {
        self.0.take()
    }
}

impl Drop for PendingPcmStream {
    fn drop(&mut self) {
        if let Some(stream) = &self.0 {
            stream.ring.abandon_unclaimed();
        }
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
        reply: SyncSender<PendingPcmStream>,
    },
    Stop(SoundHandle),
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
    /// Есть ли свободный голос сверх одного.
    CanTakeExtraVoice {
        reply: SyncSender<bool>,
    },
    /// Громкость группы голоса.
    GroupVolumeMax {
        handle: SoundHandle,
        reply: SyncSender<Option<u32>>,
    },
    SetListener(Position),
    SetVolumes(Volumes),
    SetPaused(bool),
    Shutdown,
}

/// Публичный звуковой движок. Держит поток и канал команд; `Drop`
/// останавливает поток и закрывает устройство.
pub struct AudioEngine {
    tx: mpsc::Sender<Command>,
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
        let thread = thread::Builder::new()
            .name("ok-audio".to_string())
            .spawn(move || EngineState::new(thread_bank, backend).run(rx))?;
        Ok(Self {
            tx,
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
        self.prepare_pcm_stream(rate, category)()
    }

    /// Подготавливает однократный запрос без резервирования голоса. Микшер
    /// проверит свободные слоты только в момент вызова возвращённой функции.
    pub fn prepare_pcm_stream(
        &self,
        rate: u32,
        category: MixCategory,
    ) -> impl FnOnce() -> PcmStreamHandle + Send + Sync + 'static {
        let tx = self.tx.clone();
        move || {
            Self::request_pcm_stream(&tx, rate, category)
                .unwrap_or_else(|| PcmStreamHandle::detached(rate))
        }
    }

    fn request_pcm_stream(
        tx: &mpsc::Sender<Command>,
        rate: u32,
        category: MixCategory,
    ) -> Option<PcmStreamHandle> {
        let (reply_tx, reply_rx) = mpsc::sync_channel(1);
        tx.send(Command::PcmStream {
            rate,
            category,
            reply: reply_tx,
        })
        .ok()?;
        reply_rx.recv_timeout(REPLY_TIMEOUT).ok()?.claim()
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

    /// Есть ли свободный голос сверх одного (`AmbienceBeds.Bed`: второй
    /// слой кровати — роскошь, `MAX_VOICES - active > 1`).
    pub fn can_take_extra_voice(&self) -> bool {
        let (reply_tx, reply_rx) = mpsc::sync_channel(1);
        if self
            .tx
            .send(Command::CanTakeExtraVoice { reply: reply_tx })
            .is_err()
        {
            return false;
        }
        reply_rx.recv_timeout(REPLY_TIMEOUT).unwrap_or(false)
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

    /// Длительность клипа события в мс (`0` — неизвестна): для планирования
    /// следующего клипа слоя.
    pub fn clip_duration_ms(&self, category: &str, event: u32) -> u64 {
        let Some(clip) = self.bank.resolve(category, event, -1) else {
            return 0;
        };
        let Ok(pcm) = decoder::decode_clip(&clip.to_sdt_clip()) else {
            return 0;
        };
        if pcm.rate == 0 {
            return 0;
        }
        // Стерео: два сэмпла на кадр, 1000 мс в секунде.
        (pcm.frames() as u64 * 1000) / u64::from(pcm.rate)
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

    /// Двигает слушателя (позиционные громкость и панорама).
    pub fn set_listener(&self, pos: Position) {
        let _ = self.tx.send(Command::SetListener(pos));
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

struct EngineState {
    bank: SoundBank,
    mixer: Mixer,
    backend: AudioBackend,
    /// Активные голоса и их категория (для `stop_all`).
    active: Vec<(SoundHandle, Arc<str>)>,
    listener: Position,
    paused: bool,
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
    fn new(bank: SoundBank, backend: AudioBackend) -> Self {
        Self {
            bank,
            mixer: Mixer::new(Volumes::default()),
            backend,
            active: Vec::new(),
            listener: Position::default(),
            paused: false,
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
                self.mixer.mix(&mut buffer);
            }
            self.prune_active();

            if !self.backend.send(buffer.clone()) {
                return;
            }
        }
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
                if self.paused {
                    let _ = reply.send(SoundHandle::NONE);
                } else {
                    match self.bank.resolve(&category, event, property) {
                        Some(clip) => {
                            self.start_clip(category, clip, pos, reply);
                        }
                        None => {
                            let _ = reply.send(SoundHandle::NONE);
                        }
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
                        clip.category = MixCategory::Voice;
                        let name: Arc<str> = match &category {
                            Some(category) => category.clone(),
                            None => Arc::from(archive::SPEECH_PREFIX),
                        };
                        let _ = self.start_clip(name, clip, None, reply);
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
                if self.paused {
                    let _ = reply.send(SoundHandle::NONE);
                } else {
                    match self.bank.resolve(&category, step.event_in_water(in_water), -1) {
                        Some(clip) => {
                            let _ = self.start_clip(category, clip, pos, reply);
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
                    // Commands drain in batches before mixing, so a dropped
                    // reply must not occupy a slot for the next PCM request.
                    if self.mixer.reclaim_abandoned_streams() {
                        self.prune_active();
                    }
                    self.mixer.reserve()
                };
                let Some(slot) = handle else {
                    let _ = reply.send(PendingPcmStream(None));
                    return true;
                };
                let ring = PcmRing::new(rate, DEFAULT_RING_CAPACITY);
                let voice = Voice {
                    source: VoiceSource::Stream(ring.clone()),
                    gain: 1.0,
                    pan: 0.0,
                    category,
                    position: None,
                    max_distance: 1.0,
                };
                if !self.mixer.set_voice(slot, voice) {
                    let _ = reply.send(PendingPcmStream(None));
                    return true;
                }
                let stream = PcmStreamHandle { ring, handle: slot };
                if reply.send(PendingPcmStream(Some(stream))).is_ok() {
                    self.active.push((slot, Arc::from("MOVIE_STREAM")));
                } else {
                    // Запрос уже отменён: вернём слот до следующей команды.
                    self.mixer.stop(slot);
                }
            }
            Command::Move { handle, pos } => {
                let _ = self.mixer.set_voice_position(handle, pos, self.listener);
            }
            Command::Stop(handle) => {
                self.mixer.stop(handle);
                self.active.retain(|(active, _)| *active != handle);
                if self.music.is_some_and(|music| music.handle == handle) {
                    self.music = None;
                }
            }
            Command::StopAll(category) => {
                let music = category.as_ref().eq_ignore_ascii_case("MUSIC");
                let mixer = &mut self.mixer;
                self.active.retain(|(handle, name)| {
                    if name.as_ref().eq_ignore_ascii_case(category.as_ref()) {
                        mixer.stop(*handle);
                        false
                    } else {
                        true
                    }
                });
                if music {
                    self.music = None;
                }
            }
            Command::CanTakeExtraVoice { reply } => {
                // `SoundEngine.MAX_VOICES - engine.getActiveVoiceCount() > 1`.
                let free = crate::mixer::MAX_VOICES.saturating_sub(self.mixer.active_voices());
                let _ = reply.send(free > 1);
            }
            Command::GroupVolumeMax { handle, reply } => {
                let _ = reply.send(self.mixer.voice_group_volume_max(handle));
            }
            Command::SetVoiceVolume { handle, volume } => {
                self.mixer.set_voice_gain(handle, volume as f32 / 100.0);
            }
            Command::IsPlaying { handle, reply } => {
                let _ = reply.send(self.mixer.is_active(handle));
            }
            Command::SetListener(pos) => self.listener = pos,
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
        let Some(handle) = self.mixer.reserve() else {
            let _ = reply.send(SoundHandle::NONE);
            return None;
        };
        self.active.push((handle, category));
        let _ = reply.send(handle);
        if !self.mixer.set_voice(handle, voice) {
            self.active.retain(|(active, _)| *active != handle);
            return None;
        }
        Some(handle)
    }

    /// Декодирует клип в голос и считает позиционную громкость/панораму.
    fn decode_voice(&self, clip: &ClipRequest, pos: Option<Position>) -> Option<Voice> {
        let (distance_gain, pan) = self.spatial(clip, pos)?;
        let decoded = match decoder::decode_clip(&clip.to_sdt_clip()) {
            Ok(decoded) => decoded,
            Err(error) => {
                log::warn!("failed to decode a sound clip: {error}");
                return None;
            }
        };
        let gain = (clip.gain.clamp(0.0, 1.0) * distance_gain).clamp(0.0, 1.0);
        Some(Voice {
            source: VoiceSource::Clip {
                samples: Arc::from(decoded.samples),
                rate: decoded.rate,
                pos: 0.0,
                looped: clip.looping,
            },
            gain,
            pan,
            category: clip.category,
            position: pos.filter(|_| clip.max_distance > 0.0),
            max_distance: qmixer_maximum_in_tiles(clip.max_distance),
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

    /// Громкость расстояния и панорама; `None` — источник вне слышимости.
    fn spatial(&self, clip: &ClipRequest, pos: Option<Position>) -> Option<(f32, f32)> {
        let Some(position) = pos else {
            return Some((1.0, 0.0));
        };
        let max_distance = qmixer_maximum_in_tiles(clip.max_distance);
        let distance = self.listener.distance(position);
        if distance > max_distance {
            return None;
        }
        let gain =
            REF_DISTANCE / (REF_DISTANCE + ROLLOFF * (distance.max(REF_DISTANCE) - REF_DISTANCE));
        let pan = if max_distance > 0.0 {
            ((position.x - self.listener.x) / max_distance).clamp(-1.0, 1.0)
        } else {
            0.0
        };
        Some((gain, pan))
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
        gain: 1.0,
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
mod pcm_handoff_tests {
    use super::*;

    fn state() -> EngineState {
        EngineState::new(SoundBank::open(".").unwrap(), AudioBackend::disconnected())
    }

    #[test]
    fn timed_out_pcm_request_returns_the_slot_before_the_next_command() {
        let mut state = state();
        for _ in 0..mixer::MAX_VOICES {
            let (reply, rx) = mpsc::sync_channel(1);
            assert!(matches!(
                rx.recv_timeout(Duration::ZERO),
                Err(mpsc::RecvTimeoutError::Timeout)
            ));
            drop(rx);
            state.handle(Command::PcmStream {
                rate: mixer::SAMPLE_RATE,
                category: MixCategory::Movie,
                reply,
            });
        }
        assert_eq!(state.mixer.active_voices(), 0);
        assert!(state.active.is_empty());
        assert!(state.mixer.reserve().is_some());
    }

    #[test]
    fn unclaimed_pcm_reply_releases_the_voice_after_mixing() {
        let mut state = state();
        let (reply, rx) = mpsc::sync_channel(1);
        assert!(matches!(
            rx.recv_timeout(Duration::ZERO),
            Err(mpsc::RecvTimeoutError::Timeout)
        ));
        // Между возвратом Timeout и drop(rx) отправка ещё может пройти.
        state.handle(Command::PcmStream {
            rate: mixer::SAMPLE_RATE,
            category: MixCategory::Movie,
            reply,
        });
        let slot = state.active[0].0;
        assert!(state.mixer.is_active(slot));
        drop(rx);
        state.mixer.mix_frames(1);
        state.prune_active();
        assert!(!state.mixer.is_active(slot));
        assert!(state.active.is_empty());
        let next = state.mixer.reserve().unwrap();
        assert_eq!(next.0, slot.0);
        assert_ne!(next.1, slot.1);
        assert!(!state.mixer.stop(slot));
    }

    #[test]
    fn abandoned_queued_pcm_reply_frees_slot_for_next_movie_before_mixing() {
        let mut state = state();
        let (commands, command_rx) = mpsc::channel();
        let send_pcm = || {
            let (reply, receiver) = mpsc::sync_channel(1);
            commands.send(Command::PcmStream {
                rate: mixer::SAMPLE_RATE,
                category: MixCategory::Movie,
                reply,
            }).unwrap();
            receiver
        };
        let run_one = || command_rx.try_recv().unwrap();
        let mut live = Vec::new();
        for _ in 0..mixer::MAX_VOICES - 1 {
            let receiver = send_pcm();
            assert!(state.handle(run_one()));
            live.push(receiver.try_recv().unwrap().claim().unwrap());
        }
        // Finishing a claimed stream must not discard its buffered PCM.
        live[0].write(&[123, -456]);
        live[0].finish();

        let abandoned = send_pcm();
        assert!(matches!(
            abandoned.recv_timeout(Duration::ZERO),
            Err(mpsc::RecvTimeoutError::Timeout)
        ));
        // Pin the worker's late successful send between Timeout and receiver drop.
        assert!(state.handle(run_one()));
        let old = state.active.last().unwrap().0;
        assert_eq!(state.mixer.active_voices(), mixer::MAX_VOICES);
        // A still-buffered reply is not reclaimable until its receive end drops.
        let when_full = send_pcm();
        assert!(state.handle(run_one()));
        assert!(when_full.try_recv().unwrap().claim().is_none());
        drop(abandoned);

        let replacement = send_pcm();
        assert!(state.handle(run_one()));
        let replacement = replacement.try_recv().unwrap().claim()
            .expect("abandoned PCM reply must not block the next movie in the same command batch");
        assert_eq!(replacement.handle().0, old.0);
        assert_ne!(replacement.handle().1, old.1);
        assert!(!state.mixer.is_active(old));
        assert_eq!(state.active.len(), mixer::MAX_VOICES);
        assert!(live.iter().all(|voice| state.mixer.is_active(voice.handle())));
        assert!(state.handle(Command::Stop(old)));
        assert!(state.mixer.is_active(replacement.handle()));
        assert_eq!(state.mixer.mix_frames(1), [123, -456]);
    }

    #[test]
    fn claimed_pcm_stream_survives_starvation_and_refusal_of_another_request() {
        let mut state = state();
        let mut request = || {
            let (reply, rx) = mpsc::sync_channel(1);
            state.handle(Command::PcmStream {
                rate: mixer::SAMPLE_RATE,
                category: MixCategory::Movie,
                reply,
            });
            rx.try_recv().unwrap().claim()
        };
        let mut streams: Vec<_> = (0..mixer::MAX_VOICES)
            .map(|_| request().unwrap())
            .collect();
        assert!(request().is_none());
        assert_eq!(state.active.len(), mixer::MAX_VOICES);
        assert_eq!(state.mixer.mix_frames(1), [0, 0]);
        assert_eq!(state.mixer.active_voices(), mixer::MAX_VOICES);
        let writer = streams[0].clone();
        streams.remove(0);
        writer.write(&[123, -456]);
        writer.finish();
        assert_eq!(state.mixer.mix_frames(1), [123, -456]);
        state.prune_active();
        assert!(!state.mixer.is_active(writer.handle()));
        assert_eq!(state.active.len(), mixer::MAX_VOICES - 1);
        for stream in streams {
            stream.finish();
        }
        state.mixer.mix_frames(1);
        state.prune_active();
        assert!(state.active.is_empty());
    }
}
