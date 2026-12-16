//! Громкости звуковых каналов.
//!
//! Порт `SoundManager.applyVolumes` / `SoundEngine`: четыре канала, значения
//! 0..1, применяются в микшере как множители. Значения по умолчанию — те же,
//! что в настройках игры: мастер 1.0, музыка 0.5, речь 1.0, эффекты 0.5.

use crate::mixer::MixCategory;

/// Мастер-громкость по умолчанию.
pub const DEFAULT_MASTER: f32 = 1.0;
/// Громкость музыки по умолчанию.
pub const DEFAULT_MUSIC: f32 = 0.5;
/// Громкость речи по умолчанию.
pub const DEFAULT_VOICE: f32 = 1.0;
/// Громкость эффектов по умолчанию.
pub const DEFAULT_SFX: f32 = 0.5;

/// Ограничение громкости диапазоном 0..1.
///
/// Как и `SoundRng.clampVolume` в Java, NaN недопустим: он превращается в 0,
/// а не «протекает» через `min`/`max`.
#[inline]
pub fn clamp01(value: f32) -> f32 {
    if value.is_nan() {
        0.0
    } else {
        value.clamp(0.0, 1.0)
    }
}

/// Громкости четырёх каналов.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Volumes {
    pub master: f32,
    pub music: f32,
    pub voice: f32,
    pub sfx: f32,
}

impl Default for Volumes {
    fn default() -> Self {
        Self {
            master: DEFAULT_MASTER,
            music: DEFAULT_MUSIC,
            voice: DEFAULT_VOICE,
            sfx: DEFAULT_SFX,
        }
    }
}

impl Volumes {
    /// Создаёт набор с ограничением всех значений.
    pub fn new(master: f32, music: f32, voice: f32, sfx: f32) -> Self {
        Self {
            master,
            music,
            voice,
            sfx,
        }
        .clamped()
    }

    /// Ограничивает все четыре значения диапазоном 0..1.
    pub fn clamped(self) -> Self {
        Self {
            master: clamp01(self.master),
            music: clamp01(self.music),
            voice: clamp01(self.voice),
            sfx: clamp01(self.sfx),
        }
    }

    /// Итоговый множитель категории: мастер, умноженный на канал.
    /// Канал Movie (звук TGQ-роликов) следует только мастеру — Java
    /// `MovieState` применяет к ролику сам `MASTER_VOLUME`
    /// (MovieState.java:95), без музыкального канала.
    pub fn gain(&self, category: MixCategory) -> f32 {
        let channel = match category {
            MixCategory::Movie => 1.0,
            MixCategory::Music => self.music,
            MixCategory::Voice => self.voice,
            MixCategory::Sfx => self.sfx,
        };
        clamp01(clamp01(self.master) * clamp01(channel))
    }

    /// Громкость канала без мастера.
    pub fn channel(&self, category: MixCategory) -> f32 {
        match category {
            MixCategory::Movie => 1.0,
            MixCategory::Music => clamp01(self.music),
            MixCategory::Voice => clamp01(self.voice),
            MixCategory::Sfx => clamp01(self.sfx),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_match_the_game_settings() {
        let v = Volumes::default();
        assert_eq!(v.master, 1.0);
        assert_eq!(v.music, 0.5);
        assert_eq!(v.voice, 1.0);
        assert_eq!(v.sfx, 0.5);
    }

    #[test]
    fn volumes_are_clamped_and_nan_is_silent() {
        let v = Volumes::new(2.0, -1.0, f32::NAN, 0.25);
        assert_eq!(v.master, 1.0);
        assert_eq!(v.music, 0.0);
        assert_eq!(v.voice, 0.0);
        assert_eq!(v.sfx, 0.25);
    }

    #[test]
    fn master_multiplies_the_channel() {
        let v = Volumes::new(0.5, 0.5, 1.0, 0.25);
        assert_eq!(v.gain(MixCategory::Music), 0.25);
        assert_eq!(v.gain(MixCategory::Voice), 0.5);
        assert_eq!(v.gain(MixCategory::Sfx), 0.125);
    }

    /// Movie (звук TGQ-роликов) следует только мастеру: Java `MovieState`
    /// применяет к ролику `MASTER_VOLUME` без музыкального канала.
    #[test]
    fn movie_category_ignores_the_music_channel() {
        let v = Volumes::new(0.5, 0.0, 1.0, 0.25);
        assert_eq!(v.gain(MixCategory::Movie), 0.5);
        assert_eq!(v.gain(MixCategory::Music), 0.0);
        assert_eq!(v.channel(MixCategory::Movie), 1.0);
    }
}
