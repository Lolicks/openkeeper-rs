//! Микшер: 44100 Гц, стерео, i16.
//!
//! Голоса хранят уже распакованный PCM (частота источника может быть любой,
//! чаще 22050 Гц), поэтому каждый голос линейно ресемплируется в 44100 Гц во
//! время сведения. Голоса суммируются в f32, затем результат ограничивается
//! диапазоном i16. Панорама — баланс, вычисленный движком из положения
//! источника относительно слушателя.

use std::sync::Arc;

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
}

/// Один звучащий голос.
#[derive(Debug, Clone)]
pub struct Voice {
    /// Стерео PCM, чередование L R, на частоте `rate`.
    pub samples: Arc<[i16]>,
    /// Частота исходных сэмплов.
    pub rate: u32,
    /// Позиция в кадрах источника, дробная (для линейного ресемплинга).
    pub pos: f64,
    /// Громкость клипа 0..1.
    pub gain: f32,
    /// Панорама -1 (слева) .. 1 (справа).
    pub pan: f32,
    /// Зациклен ли голос.
    pub looped: bool,
    /// Канал громкости.
    pub category: MixCategory,
    /// Позиция источника на карте (`None` — 2D-голос): нужна, чтобы
    /// двигать голос вместе со слоем ambience.
    pub position: Option<Position>,
    /// Максимальная дистанция слышимости клипа в тайлах (для панорамы).
    pub max_distance: f32,
}

impl Voice {
    pub fn new(samples: Arc<[i16]>, rate: u32, category: MixCategory) -> Self {
        Self {
            samples,
            rate: rate.max(1),
            pos: 0.0,
            gain: 1.0,
            pan: 0.0,
            looped: false,
            position: None,
            max_distance: 1.0,
            category,
        }
    }

    /// Количество кадров в источнике.
    pub fn frames(&self) -> usize {
        self.samples.len() / CHANNELS
    }
}

struct Slot {
    generation: u32,
    voice: Option<Voice>,
}

/// Пул голосов и их сведение.
pub struct Mixer {
    slots: Vec<Slot>,
    volumes: Volumes,
    next_generation: u32,
}

impl Mixer {
    pub fn new(volumes: Volumes) -> Self {
        Self {
            slots: (0..MAX_VOICES)
                .map(|_| Slot {
                    generation: 0,
                    voice: None,
                })
                .collect(),
            volumes: volumes.clamped(),
            next_generation: 0,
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
    /// Слот сразу занят пустым голосом: [`Mixer::set_voice`] заменяет его,
    /// [`Mixer::stop`] освобождает. Пустой голос не производит звука.
    pub fn reserve(&mut self) -> Option<SoundHandle> {
        for (index, slot) in self.slots.iter_mut().enumerate() {
            if slot.voice.is_none() {
                self.next_generation = self.next_generation.wrapping_add(1);
                if self.next_generation == 0 {
                    self.next_generation = 1;
                }
                slot.generation = self.next_generation;
                slot.voice = Some(Voice::new(
                    Arc::from(Vec::<i16>::new()),
                    SAMPLE_RATE,
                    MixCategory::Sfx,
                ));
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
            Some(slot) if slot.voice.is_some() => {
                slot.voice = Some(voice);
                true
            }
            _ => false,
        }
    }

    /// Двигает голос на карте (`SoundVoice.setPosition`): громкость и
    /// панорама пересчитываются от нового расстояния, как при запуске.
    pub fn set_voice_position(
        &mut self,
        handle: SoundHandle,
        position: Position,
        listener: Position,
    ) -> bool {
        match self.slot_mut(handle) {
            Some(slot) => match slot.voice.as_mut() {
                Some(voice) => {
                    voice.position = Some(position);
                    let distance = listener.distance(position);
                    voice.gain = (REF_DISTANCE
                        / (REF_DISTANCE
                            + ROLLOFF * (distance.max(REF_DISTANCE) - REF_DISTANCE)))
                        .clamp(0.0, 1.0);
                    voice.pan = if voice.max_distance > 0.0 {
                        ((position.x - listener.x) / voice.max_distance).clamp(-1.0, 1.0)
                    } else {
                        0.0
                    };
                    true
                }
                None => false,
            },
            None => false,
        }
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
            Some(slot) if slot.voice.is_some() => {
                slot.voice = None;
                true
            }
            _ => false,
        }
    }

    /// Существует ли ещё голос с этим handle.
    pub fn is_active(&self, handle: SoundHandle) -> bool {
        self.slots
            .get(handle.0 as usize)
            .map(|slot| slot.generation == handle.1 && slot.voice.is_some())
            .unwrap_or(false)
    }

    /// Количество занятых слотов.
    pub fn active_voices(&self) -> usize {
        self.slots
            .iter()
            .filter(|slot| slot.voice.is_some())
            .count()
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
        let volumes = self.volumes;

        for slot in &mut self.slots {
            let Some(voice) = slot.voice.as_mut() else {
                continue;
            };
            let gain = volumes.gain(voice.category);
            if !mix_voice(voice, gain, &mut acc, frames) {
                slot.voice = None;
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

/// Сводит один голос; возвращает false, если не-looping голос закончился.
fn mix_voice(voice: &mut Voice, category_gain: f32, out: &mut [f32], frames: usize) -> bool {
    let src_frames = voice.frames();
    if src_frames == 0 || voice.samples.len() < CHANNELS {
        return false;
    }

    let step = voice.rate as f64 / SAMPLE_RATE as f64;
    let gain = voice.gain.max(0.0) * category_gain;
    let pan = voice.pan.clamp(-1.0, 1.0);
    let left_gain = if pan > 0.0 { 1.0 - pan } else { 1.0 };
    let right_gain = if pan < 0.0 { 1.0 + pan } else { 1.0 };
    let last = src_frames - 1;
    let mut pos = voice.pos;
    let mut ended = false;

    for frame in 0..frames {
        if pos >= src_frames as f64 {
            if voice.looped {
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
            if voice.looped {
                0
            } else {
                last
            }
        } else {
            index + 1
        };

        let l0 = voice.samples[index * CHANNELS] as f32;
        let r0 = voice.samples[index * CHANNELS + 1] as f32;
        let l1 = voice.samples[next * CHANNELS] as f32;
        let r1 = voice.samples[next * CHANNELS + 1] as f32;

        let offset = frame * CHANNELS;
        out[offset] += (l0 + (l1 - l0) * frac) * gain * left_gain;
        out[offset + 1] += (r0 + (r1 - r0) * frac) * gain * right_gain;

        pos += step;
    }

    voice.pos = pos;
    if !voice.looped && voice.pos >= src_frames as f64 {
        ended = true;
    }
    !ended
}

#[cfg(test)]
mod tests {
    use super::*;

    fn voice(samples: &[i16], rate: u32, category: MixCategory) -> Voice {
        Voice::new(Arc::from(samples.to_vec()), rate, category)
    }

    fn full_volume() -> Volumes {
        Volumes::new(1.0, 1.0, 1.0, 1.0)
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
        v.looped = true;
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
}
