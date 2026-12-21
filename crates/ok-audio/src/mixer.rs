//! Микшер: 44100 Гц, стерео, i16.
//!
//! Голоса хранят уже распакованный PCM (частота источника может быть любой,
//! чаще 22050 Гц), поэтому каждый голос линейно ресемплируется в 44100 Гц во
//! время сведения. Голоса суммируются в f32, затем результат ограничивается
//! диапазоном i16. Панорама — баланс, вычисленный движком из положения
//! источника относительно слушателя.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use crate::engine::{REF_DISTANCE, ROLLOFF};
use crate::settings::Volumes;
use crate::{Position, SoundHandle};

/// Частота выходного устройства.
pub const SAMPLE_RATE: u32 = 44_100;
/// Каналов в выходном потоке.
pub const CHANNELS: usize = 2;
/// Сэмплов (i16) в одном стереокадре.
pub const FRAME_SAMPLES: usize = CHANNELS;
/// 20 мс звука — размер буфера waveOut.
pub const BUFFER_FRAMES: usize = SAMPLE_RATE as usize / 50;

/// Максимум одновременно звучащих голосов (как `SoundEngine.MAX_VOICES`).
pub const MAX_VOICES: usize = 32;

/// Канал громкости, к которому относится голос.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MixCategory {
    Music,
    Voice,
    Sfx,
    /// Звуковая дорожка TGQ-роликов (порт `TgqPlayer.setVolume`).
    Movie,
}

/// Один звучащий голос.
#[derive(Debug, Clone)]
pub enum VoiceSource {
    /// Готовый клип: стерео PCM, чередование L R, на частоте `rate`.
    Clip {
        samples: Arc<[i16]>,
        /// Частота исходных сэмплов.
        rate: u32,
        /// Позиция чтения в кадрах источника, дробная (ресемплинг).
        pos: f64,
        /// Зациклен ли голос.
        looped: bool,
    },
    /// Потоковое PCM: писатель тянет сэмплы со стороны вызывающего кода
    /// (порт `TgqPlayer` — очередь аудиокадров в `SourceDataLine`).
    Stream(PcmRing),
}

/// Кольцевой буфер потокового PCM, общий между голосом микшера (читатель)
/// и подачей декодера (писатель): клон `PcmRing` разделяет один буфер.
#[derive(Debug, Clone)]
pub struct PcmRing {
    /// Буфер стереосэмплов (чередование L R), читается из микшера.
    buffer: Arc<Mutex<VecDeque<f32>>>,
    /// Частота исходных сэмплов.
    rate: u32,
    /// Позиция чтения в кадрах источника, дробная (ресемплинг).
    pos: f64,
    /// После сигнала `finished` остаток буфера доигрывает и голос кончается.
    finished: Arc<AtomicBool>,
    /// Кадров источника вычерпано микшером за всё время существования
    /// потока — аудио-часы для синхронизации видео с роликом
    /// (порт `SourceDataLine.getMicrosecondPosition`).
    played: Arc<AtomicU64>,
}

/// Вместимость буфера по умолчанию в стереокадрах — 0,5 с при 44100 Гц.
pub(crate) const DEFAULT_RING_CAPACITY: usize = 22_050;

impl PcmRing {
    /// Кольцевой буфер на `capacity_frames` стереокадров, частота `rate`.
    pub fn new(rate: u32, capacity_frames: usize) -> Self {
        Self {
            buffer: Arc::new(Mutex::new(VecDeque::with_capacity(
                capacity_frames * CHANNELS,
            ))),
            rate: rate.max(1),
            pos: 0.0,
            finished: Arc::new(AtomicBool::new(false)),
            played: Arc::new(AtomicU64::new(0)),
        }
    }

    /// Частота исходных сэмплов.
    pub fn rate(&self) -> u32 {
        self.rate
    }

    /// Кладёт стерео PCM (чередование L R) в буфер. Переполнение вытесняет
    /// самый старый звук: писатель всегда следует за читателем.
    pub fn write(&self, samples: &[i16]) {
        let Ok(mut buffer) = self.buffer.lock() else {
            return;
        };
        let capacity = buffer.capacity().max(samples.len());
        for &sample in samples {
            while buffer.len() >= capacity {
                buffer.pop_front();
            }
            buffer.push_back(f32::from(sample));
        }
    }

    /// Append only whole stereo frames that fit without overwriting unread
    /// audio, returning the number of accepted samples.
    pub fn write_available(&self, samples: &[i16]) -> usize {
        let Ok(mut buffer) = self.buffer.lock() else { return 0 };
        let free = buffer.capacity().saturating_sub(buffer.len());
        let count = free.min(samples.len()) / CHANNELS * CHANNELS;
        buffer.extend(samples[..count].iter().copied().map(f32::from));
        count
    }

    /// Завершает запись: голос доиграет остаток буфера и кончится.
    pub fn finish(&self) {
        self.finished.store(true, Ordering::Release);
    }

    /// Очищает буфер (мгновенное глушение) и завершает поток.
    pub fn clear_and_finish(&self) {
        if let Ok(mut buffer) = self.buffer.lock() {
            buffer.clear();
        }
        self.finished.store(true, Ordering::Release);
    }

    /// Запись завершена и буфер доигран — поток закончился
    /// (порт конца `AudioPlayer.run`: очередь пуста, декодер мёртв).
    pub fn is_drained(&self) -> bool {
        self.finished.load(Ordering::Acquire) && self.frames_available() == 0
    }

    /// Писатель заблокирован — буфер полон (декодеру пора подождать).
    pub fn is_full(&self) -> bool {
        self.buffer
            .lock()
            .map(|buffer| buffer.len() >= buffer.capacity())
            .unwrap_or(false)
    }

    /// Сколько стереокадров доступно для чтения.
    fn frames_available(&self) -> usize {
        self.buffer
            .lock()
            .map(|buffer| buffer.len() / CHANNELS)
            .unwrap_or(0)
    }

    /// Аудио-часы: вычерпанных микшером кадров источника
    /// (порт `SourceDataLine.getMicrosecondPosition`).
    pub fn played_frames(&self) -> u64 {
        self.played.load(Ordering::Acquire)
    }

    /// Снимок буфера как стерео i16 (чередование L R) — тесты и диагностика.
    pub fn buffered_samples(&self) -> Vec<i16> {
        self.buffer
            .lock()
            .map(|buffer| buffer.iter().map(|&s| s as i16).collect())
            .unwrap_or_default()
    }
}

/// Один звучащий голос.
#[derive(Debug, Clone)]
pub struct Voice {
    pub source: VoiceSource,
    /// Громкость клипа 0..1.
    pub gain: f32,
    /// Manual pan for nonpositional clips; world sources follow the listener.
    pub pan: f32,
    /// Канал громкости.
    pub category: MixCategory,
    /// Позиция источника на карте (`None` — 2D-голос): нужна, чтобы
    /// двигать голос вместе со слоем ambience.
    pub position: Option<Position>,
}

impl Voice {
    pub fn new(samples: Arc<[i16]>, rate: u32, category: MixCategory) -> Self {
        Self {
            source: VoiceSource::Clip {
                samples,
                rate: rate.max(1),
                pos: 0.0,
                looped: false,
            },
            gain: 1.0,
            pan: 0.0,
            position: None,
            category,
        }
    }

    /// Количество кадров в источнике (`None` — потоковый).
    pub fn frames(&self) -> Option<usize> {
        match &self.source {
            VoiceSource::Clip { samples, .. } => Some(samples.len() / CHANNELS),
            VoiceSource::Stream(_) => None,
        }
    }
}

#[derive(Debug, Copy, Clone, Default, PartialEq, Eq)]
pub enum OutputMode {
    #[default]
    Auto,
    Headphones,
    Speakers,
}

impl OutputMode {
    pub fn from_setting(value: &str) -> Self {
        match value {
            "HEADPHONES" => Self::Headphones,
            "SPEAKERS" => Self::Speakers,
            _ => Self::Auto,
        }
    }

    pub fn setting(self) -> &'static str {
        match self {
            Self::Auto => "AUTO",
            Self::Headphones => "HEADPHONES",
            Self::Speakers => "SPEAKERS",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Auto => "Auto",
            Self::Headphones => "Headphones",
            Self::Speakers => "Speakers",
        }
    }

    pub fn cycle(self) -> Self {
        match self {
            Self::Auto => Self::Headphones,
            Self::Headphones => Self::Speakers,
            Self::Speakers => Self::Auto,
        }
    }
}

/// Аналитическая модель для стереовыхода waveOut. Для дальнего уха
/// задерживаем сигнал и ослабляем высокие частоты. История принадлежит
/// голосу, поэтому граница буфера не обрывает задержку.
#[derive(Default)]
struct HeadFilter {
    history: [f32; 32],
    cursor: usize,
    low: f32,
}

impl HeadFilter {
    fn add(&mut self, stereo: &[f32], acc: &mut [f32], pan: f32) {
        let side = pan.abs().min(1.0);
        let delay = (side * SAMPLE_RATE as f32 * 0.00065).round() as usize;
        let near = usize::from(pan > 0.0);
        for (src, dst) in stereo.as_chunks::<2>().0.iter().zip(acc.as_chunks_mut::<2>().0) {
            let sample = (src[0] + src[1]) * 0.5;
            self.history[self.cursor] = sample;
            let delayed = self.history[(self.cursor + 32 - delay) % 32];
            self.cursor = (self.cursor + 1) % 32;
            self.low += 0.35 * (delayed - self.low);
            dst[near] += sample;
            dst[1 - near] += (delayed + (self.low - delayed) * side) * (1.0 - side * 0.35);
        }
    }
}

struct Slot {
    head: HeadFilter,
    generation: u32,
    voice: Option<Voice>,
    waiting: bool,
    chain: Option<ChainMix>,
}

#[derive(Default)]
struct ChainMix {
    /// Hold the generation during silence between scheduled segments.
    more_expected: bool,
    children: Vec<(Voice, HeadFilter)>,
}

/// Last state published by the mixer for each voice slot. Generation zero
/// means silent; a recycled slot can never make an older handle sound live.
#[derive(Default)]
pub(crate) struct VoiceActivity([AtomicU32; MAX_VOICES]);

impl VoiceActivity {
    pub(crate) fn free_voices(&self) -> usize {
        self.0.iter().filter(|slot| slot.load(Ordering::Acquire) == 0).count()
    }

    pub(crate) fn contains(&self, handle: SoundHandle) -> bool {
        let Ok(index) = usize::try_from(handle.0) else { return false };
        handle.1 != 0 && self.0.get(index)
            .is_some_and(|slot| slot.load(Ordering::Acquire) == handle.1)
    }
}

/// The camera's positive screen-x basis, projected onto the map. Keep
/// its projected length (roll can reduce how much of the plane is lateral).
#[derive(Clone, Copy, Debug)]
pub(crate) struct Listener {
    pub(crate) position: Position,
    pub(crate) right: [f32; 2],
}
impl Default for Listener {
    fn default() -> Self {
        Self { position: Position::default(), right: [1.0, 0.0] }
    }
}
impl Listener {
    fn pan(self, source: Position) -> f32 {
        let dx = source.x - self.position.x;
        let dz = source.y - self.position.y;
        let distance_sq = dx * dx + dz * dz;
        if !distance_sq.is_finite() || distance_sq <= f32::EPSILON {
            return 0.0;
        }
        ((dx * self.right[0] + dz * self.right[1]) / distance_sq.sqrt()).clamp(-1.0, 1.0)
    }
}

/// Пул голосов и их сведение.
pub struct Mixer {
    output: OutputMode,
    listener: Listener,
    slots: Vec<Slot>,
    activity: Arc<VoiceActivity>,
    volumes: Volumes,
    next_generation: u32,
}

impl Mixer {
    pub fn new(volumes: Volumes) -> Self {
        Self::with_activity(volumes, Arc::default())
    }

    pub(crate) fn with_activity(volumes: Volumes, activity: Arc<VoiceActivity>) -> Self {
        Self {
            activity,
            output: OutputMode::Auto,
            listener: Listener::default(),
            slots: (0..MAX_VOICES)
                .map(|_| Slot {
                    head: HeadFilter::default(),
                    generation: 0,
                    voice: None,
                    waiting: false,
                    chain: None,
                })
                .collect(),
            volumes: volumes.clamped(),
            next_generation: 0,
        }
    }

    pub(crate) fn set_listener(&mut self, listener: Listener) {
        self.listener = listener;
    }

    pub fn set_output_mode(&mut self, output: OutputMode) {
        if self.output != output {
            self.output = output;
            for slot in &mut self.slots {
                slot.head = HeadFilter::default();
            }
        }
    }

    pub fn set_volumes(&mut self, volumes: Volumes) {
        self.volumes = volumes.clamped();
    }

    pub fn volumes(&self) -> Volumes {
        self.volumes
    }

    /// Резервирует слот и возвращает handle с новым поколением.
    ///
    /// Reserved handles remain live without emitting PCM until set_voice.
    /// An empty mixing buffer must not expire a queued/deferred handle.
    pub fn reserve(&mut self) -> Option<SoundHandle> {
        for (index, slot) in self.slots.iter_mut().enumerate() {
            if slot.voice.is_none() && !slot.waiting && slot.chain.is_none() {
                self.next_generation = self.next_generation.wrapping_add(1);
                if self.next_generation == 0 {
                    self.next_generation = 1;
                }
                slot.generation = self.next_generation;
                slot.waiting = true;
                self.activity.0[index].store(slot.generation, Ordering::Release);
                return Some(SoundHandle(index as u64, slot.generation));
            }
        }
        None
    }

    /// Резервирует слот и сразу кладёт в него голос.
    pub fn add(&mut self, voice: Voice) -> Option<SoundHandle> {
        let handle = self.reserve()?;
        self.set_voice(handle, voice);
        Some(handle)
    }

    /// Заменяет зарезервированный голос; false для устаревшего handle.
    pub fn set_voice(&mut self, handle: SoundHandle, voice: Voice) -> bool {
        match self.slot_mut(handle) {
            Some(slot) if slot.voice.is_some() || slot.waiting => {
                slot.waiting = false;
                slot.head = HeadFilter::default();
                slot.voice = Some(voice);
                true
            }
            _ => false,
        }
    }

    pub(crate) fn start_chain(&mut self, handle: SoundHandle) -> bool {
        let Some(slot) = self.slot_mut(handle) else { return false; };
        if slot.voice.is_none() {
            return false;
        }
        slot.chain = Some(ChainMix { more_expected: true, children: Vec::new() });
        true
    }

    pub(crate) fn add_chain_child(&mut self, handle: SoundHandle, voice: Voice) {
        if let Some(chain) = self.slot_mut(handle).and_then(|slot| slot.chain.as_mut()) {
            chain.children.push((voice, HeadFilter::default()));
        }
    }

    pub(crate) fn finish_chain(&mut self, handle: SoundHandle) {
        if let Some(chain) = self.slot_mut(handle).and_then(|slot| slot.chain.as_mut()) {
            chain.more_expected = false;
        }
    }

    /// Moves a voice and updates distance gain. Pan is applied at mix time,
    /// using the latest listener pose rather than an event's initial camera.
    pub fn set_voice_position(
        &mut self,
        handle: SoundHandle,
        position: Position,
        listener: Position,
    ) -> bool {
        let Some(slot) = self.slot_mut(handle) else { return false; };
        let update = |voice: &mut Voice| {
            voice.position = Some(position);
            let distance = listener.distance(position);
            voice.gain = (REF_DISTANCE
                / (REF_DISTANCE + ROLLOFF * (distance.max(REF_DISTANCE) - REF_DISTANCE)))
                .clamp(0.0, 1.0);
        };
        let mut present = false;
        if let Some(voice) = slot.voice.as_mut() {
            update(voice);
            present = true;
        }
        if let Some(chain) = slot.chain.as_mut() {
            for (child, _) in &mut chain.children {
                update(child);
            }
            present = true;
        }
        present
    }

    /// Громкость клипа голоса 0..1 (`SoundVoice.setVolume`).
    pub fn set_voice_gain(&mut self, handle: SoundHandle, gain: f32) -> bool {
        match self.slot_mut(handle) {
            Some(slot) => match slot.voice.as_mut() {
                Some(voice) => {
                    voice.gain = gain.clamp(0.0, 1.0);
                    true
                }
                None => false,
            },
            None => false,
        }
    }

    /// Громкость группы голоса по шкале 0..100
    /// (`SoundVoice.getGroup().getVolumeMax`), пока голос жив.
    pub fn voice_group_volume_max(&self, handle: SoundHandle) -> Option<u32> {
        let slot = self
            .slots
            .get(handle.0 as usize)
            .filter(|slot| slot.generation == handle.1)?;
        slot.voice
            .as_ref()
            .map(|voice| (voice.gain.clamp(0.0, 1.0) * 100.0).round() as u32)
    }

    /// Останавливает голос, если поколение handle совпадает.
    pub fn stop(&mut self, handle: SoundHandle) -> bool {
        match self.slot_mut(handle) {
            Some(slot) if slot.voice.is_some() || slot.waiting || slot.chain.is_some() => {
                slot.voice = None;
                slot.waiting = false;
                slot.chain = None;
                self.activity.0[handle.0 as usize].store(0, Ordering::Release);
                true
            }
            _ => false,
        }
    }

    pub(crate) fn is_playing(&self, handle: SoundHandle) -> bool {
        self.activity.contains(handle)
    }

    /// Существует ли ещё голос с этим handle.
    pub fn is_active(&self, handle: SoundHandle) -> bool {
        self.slots
            .get(handle.0 as usize)
            .map(|slot| slot.generation == handle.1 && (slot.voice.is_some() || slot.waiting || slot.chain.is_some()))
            .unwrap_or(false)
    }

    /// Количество занятых слотов.
    pub fn active_voices(&self) -> usize {
        self.slots
            .iter()
            .filter(|slot| slot.voice.is_some() || slot.waiting || slot.chain.is_some())
            .count()
    }

    pub(crate) fn audible_event_voices(&self) -> usize {
        self.slots.iter().filter(|slot| {
            slot.chain.is_some() || slot.voice.as_ref().is_some_and(|voice| {
                !matches!(voice.category, MixCategory::Music | MixCategory::Movie)
            })
        }).count()
    }

    fn slot_mut(&mut self, handle: SoundHandle) -> Option<&mut Slot> {
        self.slots
            .get_mut(handle.0 as usize)
            .filter(|slot| slot.generation == handle.1)
    }

    /// Сводит 20 мс (или любой другой блок) в стерео i16.
    pub fn mix(&mut self, out: &mut [i16]) {
        out.fill(0);
        let frames = out.len() / CHANNELS;
        if frames == 0 {
            return;
        }
        let mut acc = vec![0.0f32; frames * CHANNELS];
        let mut scratch = Vec::new();

        for (index, slot) in self.slots.iter_mut().enumerate() {
            if slot.voice.is_none() && slot.chain.is_none() {
                continue;
            }
            let voice_playing = slot.voice.as_mut().is_some_and(|voice| {
                mix_slot_clip(voice, &mut slot.head, self.output, &self.volumes, self.listener,
                    &mut scratch, &mut acc, frames)
            });
            if !voice_playing {
                slot.voice = None;
            }
            if let Some(chain) = slot.chain.as_mut() {
                chain.children.retain_mut(|(child, head)| {
                    mix_slot_clip(child, head, self.output, &self.volumes, self.listener,
                        &mut scratch, &mut acc, frames)
                });
                if !chain.more_expected && chain.children.is_empty() {
                    slot.chain = None;
                }
            }
            if !slot.waiting && slot.voice.is_none() && slot.chain.is_none() {
                self.activity.0[index].store(0, Ordering::Release);
            }
        }

        for (dst, value) in out.iter_mut().zip(acc) {
            *dst = value.round().clamp(i16::MIN as f32, i16::MAX as f32) as i16;
        }
    }

    /// Сводит `frames` стереокадров в новый буфер (удобно в тестах).
    pub fn mix_frames(&mut self, frames: usize) -> Vec<i16> {
        let mut out = vec![0i16; frames * CHANNELS];
        self.mix(&mut out);
        out
    }
}

impl Drop for Mixer {
    fn drop(&mut self) {
        // Output can disconnect independently of the render thread.
        for slot in &self.activity.0 {
            slot.store(0, Ordering::Release);
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn mix_slot_clip(
    voice: &mut Voice, head: &mut HeadFilter, output: OutputMode, volumes: &Volumes, listener: Listener,
    scratch: &mut Vec<f32>, acc: &mut [f32], frames: usize,
) -> bool {
    let volume = volumes.gain(voice.category);
    let pan = voice.position.map_or(voice.pan, |position| listener.pan(position));
    if output != OutputMode::Headphones || voice.position.is_none() {
        return mix_voice(voice, volume, pan, acc, frames);
    }
    scratch.resize(acc.len(), 0.0);
    scratch.fill(0.0);
    let playing = mix_voice(voice, volume, 0.0, scratch, frames);
    head.add(scratch, acc, pan);
    playing
}

/// Сводит один голос; возвращает false, если голос закончился.
///
/// Источник [`VoiceSource::Clip`] кончается, когда позиция прошла все кадры
/// (не-зацикленный клип). Источник [`VoiceSource::Stream`] кончается, когда
/// запись завершена (`PcmRing::finish`) и буфер вычерпан; пока запись идёт,
/// недостающие кадры отдаются тишиной, а не завершают голос.
fn mix_voice(voice: &mut Voice, category_gain: f32, pan: f32, out: &mut [f32], frames: usize) -> bool {
    match &mut voice.source {
        VoiceSource::Clip {
            samples,
            rate,
            pos,
            looped,
        } => mix_clip_voice(
            samples,
            *rate,
            pos,
            *looped,
            voice.gain,
            category_gain,
            pan,
            out,
            frames,
        ),
        VoiceSource::Stream(ring) => {
            mix_stream_voice(ring, voice.gain, category_gain, pan, out, frames)
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn mix_clip_voice(
    samples: &Arc<[i16]>,
    rate: u32,
    read_pos: &mut f64,
    looped: bool,
    voice_gain: f32,
    category_gain: f32,
    pan: f32,
    out: &mut [f32],
    frames: usize,
) -> bool {
    let src_frames = samples.len() / CHANNELS;
    if src_frames == 0 || samples.len() < CHANNELS {
        return false;
    }

    let step = f64::from(rate) / f64::from(SAMPLE_RATE);
    let gain = voice_gain.max(0.0) * category_gain;
    let pan = pan.clamp(-1.0, 1.0);
    let left_gain = if pan > 0.0 { 1.0 - pan } else { 1.0 };
    let right_gain = if pan < 0.0 { 1.0 + pan } else { 1.0 };
    let last = src_frames - 1;
    let mut pos = *read_pos;
    let mut ended = false;

    for frame in 0..frames {
        if pos >= src_frames as f64 {
            if looped {
                while pos >= src_frames as f64 {
                    pos -= src_frames as f64;
                }
            } else {
                ended = true;
                break;
            }
        }

        let index = pos.floor() as usize;
        let frac = (pos - index as f64) as f32;
        let next = if index >= last {
            if looped {
                0
            } else {
                last
            }
        } else {
            index + 1
        };

        let l0 = samples[index * CHANNELS] as f32;
        let r0 = samples[index * CHANNELS + 1] as f32;
        let l1 = samples[next * CHANNELS] as f32;
        let r1 = samples[next * CHANNELS + 1] as f32;

        let offset = frame * CHANNELS;
        out[offset] += (l0 + (l1 - l0) * frac) * gain * left_gain;
        out[offset + 1] += (r0 + (r1 - r0) * frac) * gain * right_gain;

        pos += step;
    }

    *read_pos = pos;
    if !looped && *read_pos >= src_frames as f64 {
        ended = true;
    }
    !ended
}

/// Сводит потоковый голос. Пока писатель не завершил поток, недостаток
/// данных — тишина в недостающих кадрах; после завершения остаток буфера
/// доигрывается и голос кончается. Буфер читается прямо из `VecDeque`
/// без копирования.
fn mix_stream_voice(
    ring: &mut PcmRing,
    voice_gain: f32,
    category_gain: f32,
    pan: f32,
    out: &mut [f32],
    frames: usize,
) -> bool {
    let Ok(buffer) = ring.buffer.lock() else {
        return false;
    };
    let rate = ring.rate;
    let step = f64::from(rate) / f64::from(SAMPLE_RATE);
    let gain = voice_gain.max(0.0) * category_gain;
    let pan = pan.clamp(-1.0, 1.0);
    let left_gain = if pan > 0.0 { 1.0 - pan } else { 1.0 };
    let right_gain = if pan < 0.0 { 1.0 + pan } else { 1.0 };

    let available = buffer.len() / CHANNELS;
    let mut pos = ring.pos;
    let mut starved = false;

    for frame in 0..frames {
        if pos >= available as f64 {
            if ring.finished.load(Ordering::Acquire) {
                break;
            }
            // Писатель ещё не подвёл данные: тишина (уже нулевая), но голос
            // не кончается.
            starved = true;
            pos += step;
            continue;
        }

        let index = pos.floor() as usize;
        let frac = (pos - index as f64) as f32;
        let next = (index + 1).min(available.saturating_sub(1));

        let l0 = buffer[index * CHANNELS];
        let r0 = buffer[index * CHANNELS + 1];
        let l1 = buffer[next * CHANNELS];
        let r1 = buffer[next * CHANNELS + 1];

        let offset = frame * CHANNELS;
        out[offset] += (l0 + (l1 - l0) * frac) * gain * left_gain;
        out[offset + 1] += (r0 + (r1 - r0) * frac) * gain * right_gain;

        pos += step;
    }

    // Вычерпанные кадры удаляются из головы буфера: pos всегда выражен
    // в кадрах от текущей головы, поэтому после сведения голова двигается.
    let consumed = pos.min(available as f64).floor() as usize;
    drop(buffer);
    if consumed > 0 {
        if let Ok(mut buffer) = ring.buffer.lock() {
            buffer.drain(..consumed * CHANNELS);
        }
        ring.played.fetch_add(consumed as u64, Ordering::Release);
    }
    // При голодании шаги сквозь тишину не двигают позицию в данных писателя:
    // подвезённые позже кадры играются сразу (недогрузка линии в Java),
    // сохраняется только дробная часть для интерполяции.
    ring.pos = if starved {
        pos.fract()
    } else {
        pos - consumed as f64
    };

    // Голос кончился, когда запись завершена и буфер вычерпан; голодание
    // при живом писателе голос не завершает.
    !ring.finished.load(Ordering::Acquire) || ring.frames_available() > 0
}

#[cfg(test)]
mod tests {

    #[test]
    fn rotation_rebalances_already_playing_world_sound_but_not_movie_stereo() {
        let mut mixer = Mixer::new(full_volume());
        let mut world = voice(&[1000; 16], SAMPLE_RATE, MixCategory::Sfx);
        world.position = Some(Position::new(1.0, 0.0));
        let handle = mixer.add(world).unwrap();
        let movie = [125, 250].repeat(8);
        let _movie = mixer.add(voice(&movie, SAMPLE_RATE, MixCategory::Movie)).unwrap();
        assert_eq!(mixer.mix_frames(1), [125, 1250]);
        mixer.set_listener(Listener { right:[-1.0, 0.0], ..Listener::default() });
        assert!(mixer.is_playing(handle), "turning doesn't restart or cancel the sound");
        assert_eq!(mixer.mix_frames(1), [1125, 250]);
        mixer.set_listener(Listener { right:[0.0, 1.0], ..Listener::default() });
        assert_eq!(mixer.mix_frames(1), [1125, 1250]);
    }

    #[test]
    fn chain_children_and_moved_sources_follow_current_camera_axis() {
        let mut mixer = Mixer::new(full_volume());
        let parent = mixer.add(voice(&[0; 16], SAMPLE_RATE, MixCategory::Sfx)).unwrap();
        assert!(mixer.start_chain(parent));
        let mut world = voice(&[1200; 16], SAMPLE_RATE, MixCategory::Sfx);
        world.position = Some(Position::new(0.0, 1.0));
        mixer.add_chain_child(parent, world);
        mixer.set_listener(Listener { right:[0.0,1.0], ..Listener::default() });
        assert_eq!(mixer.mix_frames(1), [0, 1200]);
        assert!(mixer.set_voice_position(parent, Position::new(0.0,-1.0), Position::default()));
        assert_eq!(mixer.mix_frames(1), [1200, 0]);
        mixer.set_listener(Listener { position:Position::new(0.0,-1.0), right:[0.0,1.0] });
        assert_eq!(mixer.mix_frames(1), [1200, 1200]);
    }

    #[test]
    fn overlapping_repeater_children_share_the_root_handle_and_stop() {
        let mut mixer = Mixer::new(full_volume());
        let root = mixer.add(voice(&[1000; 16], SAMPLE_RATE, MixCategory::Sfx)).unwrap();
        assert!(mixer.start_chain(root));
        mixer.add_chain_child(root, voice(&[500; 8], SAMPLE_RATE, MixCategory::Sfx));
        assert_eq!(mixer.audible_event_voices(), 1);
        assert_eq!(mixer.mix_frames(4), [1500; 8]);
        // The short child ended without expiring the parent.
        assert!(mixer.is_playing(root));
        assert_eq!(mixer.mix_frames(4), [1000; 8]);
        assert_eq!(mixer.mix_frames(1), [0; 2]);
        assert!(mixer.is_playing(root)); // next child has not arrived yet
        mixer.add_chain_child(root, voice(&[1000; 12], SAMPLE_RATE, MixCategory::Sfx));
        assert!(mixer.stop(root));
        assert!(!mixer.is_playing(root));
        assert_eq!(mixer.mix_frames(6), [0; 12]);
        assert!(!mixer.is_active(root));
    }

    #[test]
    fn normal_stop_releases_audible_and_virtual_handles_immediately() {
        let mut mixer = Mixer::new(full_volume());
        let normal = mixer.add(voice(&[1200; 12], SAMPLE_RATE, MixCategory::Sfx)).unwrap();
        let pending = mixer.reserve().unwrap();
        assert!(mixer.stop(normal));
        assert!(mixer.stop(pending));
        assert_eq!(mixer.mix_frames(6), [0; 12]);
        assert!(!mixer.is_playing(normal) && !mixer.is_playing(pending));
        assert_eq!(mixer.active_voices(), 0);
    }

    #[test]
    fn pcm_stream_writer_does_not_overwrite_unread_samples() {
        let ring = PcmRing::new(22_050, 2);
        assert_eq!(ring.write_available(&[1, 2, 3]), 2);
        assert_eq!(ring.write_available(&[4, 5, 6, 7]), 2);
        assert_eq!(ring.write_available(&[8, 9]), 0);
        assert_eq!(ring.buffered_samples(), [1, 2, 4, 5]);
    }

    use super::*;

    fn voice(samples: &[i16], rate: u32, category: MixCategory) -> Voice {
        Voice::new(Arc::from(samples.to_vec()), rate, category)
    }

    fn full_volume() -> Volumes {
        Volumes::new(1.0, 1.0, 1.0, 1.0)
    }

    #[test]
    fn headphone_delay_survives_buffer_boundary_and_skips_nonpositional_audio() {
        let mut mixer = Mixer::new(full_volume());
        mixer.set_output_mode(OutputMode::Headphones);
        let mut impulse = vec![0; 128];
        impulse[..2].fill(10_000);
        let mut sound = voice(&impulse, SAMPLE_RATE, MixCategory::Sfx);
        sound.position = Some(Position::new(1.0, 0.0));
        sound.pan = 1.0;
        mixer.add(sound).unwrap();
        assert_eq!(&mixer.mix_frames(16)[..2], &[0, 10_000]);
        let second = mixer.mix_frames(16);
        assert!(second[26] > 0 && second[26] < 10_000);
        let mut music = Mixer::new(full_volume());
        music.set_output_mode(OutputMode::Headphones);
        music.add(voice(&[100, 200], SAMPLE_RATE, MixCategory::Music)).unwrap();
        assert_eq!(music.mix_frames(1), [100, 200]);
    }

    #[test]
    fn linear_resampling_interpolates() {
        let mut mixer = Mixer::new(full_volume());
        let _ = mixer.add(voice(&[0, 0, 1000, 1000], 22_050, MixCategory::Sfx));
        let out = mixer.mix_frames(4);
        assert_eq!(&out[0..8], &[0, 0, 500, 500, 1000, 1000, 1000, 1000]);
        // Источник из двух кадров закончился на позиции 2.0.
        assert!(!mixer.is_active(SoundHandle(0, 1)));
    }

    #[test]
    fn looped_voice_wraps_at_the_end() {
        let mut mixer = Mixer::new(full_volume());
        let mut v = voice(&[1000, 1000, -1000, -1000], SAMPLE_RATE, MixCategory::Music);
        if let VoiceSource::Clip { looped, .. } = &mut v.source {
            *looped = true;
        }
        let _ = mixer.add(v);
        let out = mixer.mix_frames(4);
        assert_eq!(
            &out[0..8],
            &[1000, 1000, -1000, -1000, 1000, 1000, -1000, -1000]
        );
        assert!(mixer.is_active(SoundHandle(0, 1)));
    }

    #[test]
    fn channel_volume_scales_the_output() {
        let mut mixer = Mixer::new(Volumes::new(1.0, 0.5, 1.0, 1.0));
        let _ = mixer.add(voice(&[1000; 8], SAMPLE_RATE, MixCategory::Music));
        assert_eq!(&mixer.mix_frames(2)[0..4], &[500, 500, 500, 500]);

        mixer.set_volumes(Volumes::new(0.25, 0.5, 1.0, 1.0));
        assert_eq!(&mixer.mix_frames(2)[0..4], &[125, 125, 125, 125]);
    }

    #[test]
    fn voices_are_summed_and_clamped() {
        let mut mixer = Mixer::new(full_volume());
        let _ = mixer.add(voice(&[1000, 1000], SAMPLE_RATE, MixCategory::Sfx));
        let _ = mixer.add(voice(&[2000, 2000], SAMPLE_RATE, MixCategory::Sfx));
        assert_eq!(&mixer.mix_frames(1)[0..2], &[3000, 3000]);

        let mut mixer = Mixer::new(full_volume());
        let _ = mixer.add(voice(&[30_000, 30_000], SAMPLE_RATE, MixCategory::Sfx));
        let _ = mixer.add(voice(&[30_000, 30_000], SAMPLE_RATE, MixCategory::Sfx));
        assert_eq!(&mixer.mix_frames(1)[0..2], &[i16::MAX, i16::MAX]);
    }

    #[test]
    fn stale_handles_do_not_touch_the_reused_slot() {
        let mut mixer = Mixer::new(full_volume());
        let first = mixer
            .add(voice(&[1, 1], SAMPLE_RATE, MixCategory::Sfx))
            .unwrap();
        assert!(mixer.stop(first));
        let second = mixer
            .add(voice(&[2, 2], SAMPLE_RATE, MixCategory::Sfx))
            .unwrap();
        assert_eq!(first.0, second.0);
        assert_ne!(first.1, second.1);
        assert!(!mixer.is_active(first));
        assert!(!mixer.stop(first));
        assert!(mixer.is_active(second));
    }

    /// Писатель и голос делят один буфер: записанные кадры играются,
    /// после `finish` и вычерпывания голос кончается.
    #[test]
    fn stream_voice_plays_what_the_writer_feeds() {
        let mut mixer = Mixer::new(full_volume());
        let ring = PcmRing::new(SAMPLE_RATE, DEFAULT_RING_CAPACITY);
        let handle = mixer
            .add(Voice {
                source: VoiceSource::Stream(ring.clone()),
                gain: 1.0,
                pan: 0.0,
                category: MixCategory::Movie,
                position: None,
            })
            .unwrap();

        // Писателя ещё нет: тишина, но голос жив (недогрузка не убивает).
        let out = mixer.mix_frames(BUFFER_FRAMES);
        assert!(out.iter().all(|&s| s == 0));
        assert!(mixer.is_active(handle));

        // Писатель подвёл кадры — они играются без ресемплинга (частота
        // устройства совпадает).
        ring.write(&[1000, 1000, -1000, -1000]);
        let out = mixer.mix_frames(2);
        assert_eq!(&out[0..4], &[1000, 1000, -1000, -1000]);

        // Завершение записи: буфер доигрывается и голос кончается.
        ring.finish();
        let out = mixer.mix_frames(2);
        assert!(out.iter().all(|&s| s == 0));
        assert!(!mixer.is_active(handle));
    }

    /// Скип глушит мгновенно: `clear_and_finish` стирает непроигранный
    /// остаток буфера, следующий блок — уже тишина.
    #[test]
    fn stream_clear_silences_the_voice_immediately() {
        let mut mixer = Mixer::new(full_volume());
        let ring = PcmRing::new(SAMPLE_RATE, DEFAULT_RING_CAPACITY);
        let handle = mixer
            .add(Voice {
                source: VoiceSource::Stream(ring.clone()),
                gain: 1.0,
                pan: 0.0,
                category: MixCategory::Movie,
                position: None,
            })
            .unwrap();

        ring.write(&[30_000_i16; 1000]);
        ring.clear_and_finish();
        let out = mixer.mix_frames(BUFFER_FRAMES);
        assert!(out.iter().all(|&s| s == 0));
        assert!(!mixer.is_active(handle));
    }

    /// Голодание при живом писателе не теряет подвезённые позже кадры:
    /// позиция чтения не проскакивает данные.
    #[test]
    fn stream_starvation_does_not_skip_later_frames() {
        let mut mixer = Mixer::new(full_volume());
        let ring = PcmRing::new(SAMPLE_RATE, DEFAULT_RING_CAPACITY);
        let handle = mixer
            .add(Voice {
                source: VoiceSource::Stream(ring.clone()),
                gain: 1.0,
                pan: 0.0,
                category: MixCategory::Movie,
                position: None,
            })
            .unwrap();

        // Кадров нет: несколько блоков тишины с живым писателем.
        for _ in 0..3 {
            let out = mixer.mix_frames(BUFFER_FRAMES);
            assert!(out.iter().all(|&s| s == 0));
        }
        assert!(mixer.is_active(handle));

        // Подвоз данных после голодания играется целиком.
        ring.write(&[500, 500, 700, 700]);
        let out = mixer.mix_frames(2);
        assert_eq!(&out[0..4], &[500, 500, 700, 700]);
        ring.finish();
        let _ = mixer.mix_frames(BUFFER_FRAMES);
        assert!(!mixer.is_active(handle));
    }

    /// Потоковый голос с частотой источника ниже частоты устройства
    /// ресемплируется, как клип (22050 → 44100: растяжение вдвое).
    #[test]
    fn stream_voice_resamples_to_the_device_rate() {
        let mut mixer = Mixer::new(full_volume());
        let ring = PcmRing::new(22_050, DEFAULT_RING_CAPACITY);
        let handle = mixer
            .add(Voice {
                source: VoiceSource::Stream(ring.clone()),
                gain: 1.0,
                pan: 0.0,
                category: MixCategory::Movie,
                position: None,
            })
            .unwrap();

        // Два кадра источника растягиваются в четыре кадра устройства.
        ring.write(&[1000, 1000, 2000, 2000]);
        let out = mixer.mix_frames(4);
        assert_eq!(&out[0..8], &[1000, 1000, 1500, 1500, 2000, 2000, 2000, 2000]);
        ring.finish();
        let _ = mixer.mix_frames(BUFFER_FRAMES);
        assert!(!mixer.is_active(handle));
    }
}


#[cfg(test)]
mod activity_tests {
    use super::*;

    #[test]
    fn activity_handles_finish_stop_reuse_disconnect_and_a_stalled_worker() {
        let activity = Arc::new(VoiceActivity::default());
        let mut mixer = Mixer::with_activity(Volumes::default(), activity.clone());
        let first = mixer.add(Voice::new(vec![1, 1].into(), SAMPLE_RATE, MixCategory::Sfx)).unwrap();
        assert!(activity.contains(first));
        // The owner can be completely blocked on the OS output queue; no
        // command round trip, lock or timeout is needed to answer the query.
        let (wake, wait) = std::sync::mpsc::sync_channel(0);
        let worker = std::thread::spawn(move || {
            wait.recv().unwrap();
            mixer.mix_frames(4);
            mixer
        });
        for _ in 0..100 {
            assert!(activity.contains(first));
        }
        wake.send(()).unwrap();
        let mut mixer = worker.join().unwrap();
        assert!(!activity.contains(first));
        let next = mixer.reserve().unwrap();
        assert_eq!(next.0, first.0);
        assert!(!activity.contains(first));
        assert!(activity.contains(next));
        assert!(!activity.contains(SoundHandle(u64::MAX, next.1)));
        assert!(!activity.contains(SoundHandle::NONE));
        assert!(!mixer.stop(first));
        assert!(activity.contains(next));
        assert!(mixer.stop(next));
        assert!(!activity.contains(next));
        let last = mixer.reserve().unwrap();
        drop(mixer);
        assert!(!activity.contains(last));
    }
}
