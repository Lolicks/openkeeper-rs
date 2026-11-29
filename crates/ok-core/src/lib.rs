//! Базовая конфигурация OpenKeeper-rs: обнаружение установки Dungeon Keeper 2.
//!
//! Порт (частично): `toniarts.openkeeper.utils.Paths`.

use std::env;
use std::path::{Path, PathBuf};
use thiserror::Error;

#[derive(Error, Debug)]
pub enum ConfigError {
    #[error("Dungeon Keeper 2 install not found; set the DK2_PATH environment variable or pass --dk2 <path>")]
    NotFound,
    #[error("\"{0}\" does not look like a Dungeon Keeper 2 install (no Data folder)")]
    InvalidPath(PathBuf),
}

/// Стандартные места установки (включая GOG-версию).
pub const DEFAULT_DK2_PATHS: &[&str] = &[
    r"C:\Program Files (x86)\Dungeon Keeper 2",
    r"C:\Program Files\Dungeon Keeper 2",
    r"C:\GOG Games\Dungeon Keeper 2",
    r"D:\Program Files (x86)\Dungeon Keeper 2",
    r"D:\GOG Games\Dungeon Keeper 2",
];

/// Конфигурация приложения.
#[derive(Debug, Clone)]
pub struct Config {
    /// Корень установки Dungeon Keeper 2.
    pub dk2_path: PathBuf,
}

impl Config {
    /// Определяет установку DK2: `DK2_PATH` → стандартные пути.
    pub fn detect() -> Result<Config, ConfigError> {
        if let Ok(p) = env::var("DK2_PATH") {
            return Config::from_path(Path::new(&p));
        }
        for candidate in DEFAULT_DK2_PATHS {
            let p = Path::new(candidate);
            if is_valid_install(p) {
                return Ok(Config {
                    dk2_path: p.to_path_buf(),
                });
            }
        }
        Err(ConfigError::NotFound)
    }

    pub fn from_path(path: &Path) -> Result<Config, ConfigError> {
        if !is_valid_install(path) {
            return Err(ConfigError::InvalidPath(path.to_path_buf()));
        }
        Ok(Config {
            dk2_path: path.to_path_buf(),
        })
    }

    /// Папка `Data` внутри установки.
    pub fn data_path(&self) -> PathBuf {
        self.dk2_path.join("Data")
    }
}

/// Проверка, что путь — реальная установка DK2.
pub fn is_valid_install(path: &Path) -> bool {
    path.is_dir() && path.join("Data").is_dir()
}
