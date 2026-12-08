//! Вывод звука: waveOut (Windows) или заглушка.
//!
//! Общий интерфейс — [`waveout::AudioBackend`]: очередь готовых 20-мс
//! стереобуферов и канал управления (пауза/возобновление/остановка).

pub mod waveout;

pub use waveout::{AudioBackend, BackendError, Control};
