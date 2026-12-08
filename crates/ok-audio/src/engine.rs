//! Поток декодирования и микшера, канал команд и публичный [`AudioEngine`].
//!
//! Один фоновый поток последовательно: принимает команды, декодирует клип,
//! кладёт голос в микшер и отдаёт 20-мс стереобуферы в [`AudioBackend`].
//! Разрешение категории/события оставлено модулю [`crate::archive`].

use std::path::Path;
use std::sync::mpsc::{self, Receiver, SyncSender, TryRecvError};
use std::sync::Arc;
use std::thread::{self, JoinHandle};
use std::time::Duration;

use crate::archive::{self, ClipRequest, SoundBank};
use crate::backend::AudioBackend;
use crate::decoder;
use crate::mixer::{self, MixCategory, Mixer, Voice, BUFFER_FRAMES};
use crate::settings::Volumes;
use crate::{AudioError, Position, SoundHandle};

/// Сколько ждать, пока поток звука выделит слот под handle.
const REPLY_TIMEOUT: Duration = Duration::from_millis(500);

/// Ссылка на максимальную слышимость группы для позиционного звука.
const QMIXER_MIN_MAX: f32 = 2.1;
/// `AudioSpec`: refDistance = 1, rolloffFactor = 0.5.
const REF_DISTANCE: f32 = 1.0;
const ROLLOFF: f32 = 0.5;

enum Command {
    Play {
        category: Arc<str>,
        event: u32,
        pos: Option<Position>,
        reply: SyncSender<SoundHandle>,
    },
    Speech {
        id: u32,
        reply: SyncSender<SoundHandle>,
    },
    Music {
        track: u32,
        intensity: i32,
        reply: SyncSender<SoundHandle>,
    },
    Stop(SoundHandle),
    StopAll(Arc<str>),
    /// Запрос «голос ещё звучит» (порт `SoundManager.isPlaying`).
    IsPlaying {
        handle: SoundHandle,
        reply: SyncSender<bool>,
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
}

impl AudioEngine {
    /// Открывает `dk2_root`, звуковой архив и устройство 44100 Гц, стерео.
    pub fn new(dk2_root: impl AsRef<Path>) -> Result<Self, AudioError> {
        let bank = SoundBank::open(dk2_root)?;
        let backend = AudioBackend::start()?;
        let (tx, rx) = mpsc::channel();
        let thread = thread::Builder::new()
            .name("ok-audio".to_string())
            .spawn(move || EngineState::new(bank, backend).run(rx))?;
        Ok(Self {
            tx,
            thread: Some(thread),
        })
    }

    /// Играет событие `event` категории `category`; `pos` — позиционный звук.
    pub fn play(&self, category: &str, event: u32, pos: Option<Position>) -> SoundHandle {
        self.request(|reply| Command::Play {
            category: Arc::from(category),
            event,
            pos,
            reply,
        })
    }

    /// Играет речь по id события (`SPEECH`-категория).
    pub fn play_speech(&self, id: u32) -> SoundHandle {
        self.request(|reply| Command::Speech { id, reply })
    }

    /// Запускает сегмент музыки; `intensity` 0..100 выбирает ссылку.
    pub fn play_music(&self, track: u32, intensity: i32) -> SoundHandle {
        self.request(|reply| Command::Music {
            track,
            intensity,
            reply,
        })
    }

    /// Останавливает голос; устаревший handle игнорируется.
    pub fn stop(&self, handle: SoundHandle) {
        let _ = self.tx.send(Command::Stop(handle));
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

struct EngineState {
    bank: SoundBank,
    mixer: Mixer,
    backend: AudioBackend,
    /// Активные голоса и их категория (для `stop_all`).
    active: Vec<(SoundHandle, Arc<str>)>,
    listener: Position,
    paused: bool,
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
                reply,
            } => {
                if self.paused {
                    let _ = reply.send(SoundHandle::NONE);
                } else {
                    match self.bank.resolve(&category, event, -1) {
                        Some(clip) => self.start_clip(category, clip, pos, reply),
                        None => {
                            let _ = reply.send(SoundHandle::NONE);
                        }
                    }
                }
            }
            Command::Speech { id, reply } => {
                let clip = if self.paused {
                    None
                } else {
                    self.bank.resolve_speech(id)
                };
                match clip {
                    Some(mut clip) => {
                        clip.looping = false;
                        clip.category = MixCategory::Voice;
                        self.start_clip(Arc::from(archive::SPEECH_PREFIX), clip, None, reply);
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
                let clip = if self.paused {
                    None
                } else {
                    self.bank.resolve_music(track, intensity)
                };
                match clip {
                    Some(mut clip) => {
                        clip.looping = true;
                        clip.category = MixCategory::Music;
                        self.start_clip(Arc::from("MUSIC"), clip, None, reply);
                    }
                    None => {
                        let _ = reply.send(SoundHandle::NONE);
                    }
                }
            }
            Command::Stop(handle) => {
                self.mixer.stop(handle);
                self.active.retain(|(active, _)| *active != handle);
            }
            Command::StopAll(category) => {
                let mixer = &mut self.mixer;
                self.active.retain(|(handle, name)| {
                    if name.as_ref().eq_ignore_ascii_case(category.as_ref()) {
                        mixer.stop(*handle);
                        false
                    } else {
                        true
                    }
                });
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
    ) {
        let Some((distance_gain, pan)) = self.spatial(&clip, pos) else {
            let _ = reply.send(SoundHandle::NONE);
            return;
        };
        let Some(handle) = self.mixer.reserve() else {
            let _ = reply.send(SoundHandle::NONE);
            return;
        };
        self.active.push((handle, category));
        // handle выдаётся сразу: декодирование длинного клипа не должно
        // задерживать игру, stop дойдёт до голоса после декодирования.
        let _ = reply.send(handle);

        let decoded = match decoder::decode_clip(&clip.to_sdt_clip()) {
            Ok(decoded) => decoded,
            Err(error) => {
                log::warn!("failed to decode a sound clip: {error}");
                self.mixer.stop(handle);
                self.active.retain(|(active, _)| *active != handle);
                return;
            }
        };

        let gain = (clip.gain.clamp(0.0, 1.0) * distance_gain).clamp(0.0, 1.0);
        let voice = Voice {
            samples: Arc::from(decoded.samples),
            rate: decoded.rate,
            pos: 0.0,
            gain,
            pan,
            looped: clip.looping,
            category: clip.category,
        };
        if !self.mixer.set_voice(handle, voice) {
            self.active.retain(|(active, _)| *active != handle);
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

/// `AudioSpec.qmixerMaximumInTiles`: максимум группы в тайлах.
fn qmixer_maximum_in_tiles(group_maximum: f32) -> f32 {
    let maximum = if group_maximum > 2.0 {
        group_maximum
    } else {
        QMIXER_MIN_MAX
    };
    maximum / 2.0
}
