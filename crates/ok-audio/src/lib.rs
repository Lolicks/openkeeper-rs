//! Звуковой движок OpenKeeper-rs (Dungeon Keeper 2).
//!
//! Порт `toniarts.openkeeper.game.sound`: [`AudioEngine`] разрешает категорию
//! и событие через [`archive`] (SFX.map / BANK.map / *.sdt), декодирует клип
//! в [`decoder`], сводит голоса в [`mixer`] (44100 Гц, стерео, i16) и отдаёт
//! 20-мс буферы в [`backend`].
//!
//! ```no_run
//! # use std::path::Path;
//! # use ok_audio::{AudioEngine, Position};
//! # fn demo(root: &Path) -> Result<(), ok_audio::AudioError> {
//! let audio = AudioEngine::new(root)?;
//! audio.set_listener(Position::new(10.0, 10.0));
//! let handle = audio.play("GLOBAL\\MISCCREATURES", 1, None);
//! audio.stop(handle);
//! # Ok(())
//! # }
//! ```

pub mod ambience;
pub mod archive;
pub mod backend;
pub mod category;
pub mod decoder;
pub mod engine;
pub mod mixer;
pub mod music;
pub mod settings;
pub mod throttle;

pub use engine::{AudioEngine, PcmStreamHandle};
pub use mixer::MixCategory;
pub use music::MusicLevel;
pub use settings::Volumes;
pub use throttle::{Footstep, FootstepThrottle, SoundThrottle};

use thiserror::Error;

/// Поколение-safe handle голоса: индекс слота и его поколение.
///
/// Как `SoundVoice.getHandle` в Java: после остановки и повторного
/// использования слота старое поколение перестаёт совпадать, поэтому
/// устаревший handle ничего не остановит.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct SoundHandle(pub u64, pub u32);

impl SoundHandle {
    /// Невалидный handle (`SoundEngine.NO_HANDLE`).
    pub const NONE: SoundHandle = SoundHandle(0, 0);

    /// Ничего не было запущено.
    pub fn is_none(self) -> bool {
        self == SoundHandle::NONE
    }
}

/// Положение источника/слушателя в тайлах карты.
///
/// Java `Point` хранит два числа; в звуке они соответствуют плоскости X/Z,
/// высота всегда 0.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Position {
    pub x: f32,
    pub y: f32,
}

impl Position {
    pub const fn new(x: f32, y: f32) -> Self {
        Self { x, y }
    }

    /// Евклидово расстояние в тайлах.
    pub fn distance(self, other: Position) -> f32 {
        let dx = self.x - other.x;
        let dy = self.y - other.y;
        (dx * dx + dy * dy).sqrt()
    }
}

/// Ошибка создания/запуска звукового движка.
#[derive(Error, Debug)]
pub enum AudioError {
    #[error("sound archive: {0}")]
    Archive(#[from] archive::ArchiveError),
    #[error("audio backend: {0}")]
    Backend(#[from] backend::BackendError),
    #[error("audio thread: {0}")]
    Thread(#[from] std::io::Error),
}
