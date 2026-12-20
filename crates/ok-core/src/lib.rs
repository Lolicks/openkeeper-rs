//! Базовая конфигурация OpenKeeper-rs: обнаружение установки Dungeon Keeper 2.
//!
//! Порт (частично): `toniarts.openkeeper.utils.Paths`.

use std::{env, fs};
use std::path::{Path, PathBuf};
use thiserror::Error;

#[derive(Error, Debug)]
pub enum ConfigError {
    #[error("Dungeon Keeper 2 install not found; set the DK2_PATH environment variable or pass --dk2 <path>")]
    NotFound,
    #[error("\"{0}\" does not look like a Dungeon Keeper 2 install (Data/editor/maps/FrontEnd3DLevel.kwd not found)")]
    InvalidPath(PathBuf),
}

const INSTALL_MARKER: &str = "Data/editor/maps/FrontEnd3DLevel.kwd";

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
        Self::detect_with_saved_path(|| None)
    }

    /// Resolve an explicitly configured environment override first; a stale
    /// saved path does not hide a working installation at a default location.
    pub fn detect_with_saved_path(saved_path: impl FnOnce() -> Option<PathBuf>) -> Result<Config, ConfigError> {
        if let Some(path) = env::var_os("DK2_PATH") {
            return Config::from_path(Path::new(&path));
        }
        let saved = saved_path();
        Self::find_install(saved.as_deref().into_iter().chain(DEFAULT_DK2_PATHS.iter().map(Path::new)))
            .ok_or(ConfigError::NotFound)
    }

    fn find_install<'a>(candidates: impl IntoIterator<Item = &'a Path>) -> Option<Config> {
        candidates.into_iter().find_map(|path| Self::from_path(path).ok())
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
        install_child(&self.dk2_path, "Data").unwrap_or_else(|| self.dk2_path.join("Data"))
    }
}

/// Проверка, что путь — реальная установка DK2.
pub fn is_valid_install(path: &Path) -> bool {
    let mut marker = path.to_path_buf();
    for segment in INSTALL_MARKER.split('/') {
        let Some(child) = install_child(&marker, segment) else {
            return false;
        };
        marker = child;
    }
    marker.is_file()
}

fn install_child(parent: &Path, name: &str) -> Option<PathBuf> {
    let exact = parent.join(name);
    if exact.exists() {
        return Some(exact);
    }
    fs::read_dir(parent).ok()?.filter_map(Result::ok)
        .find(|entry| entry.file_name().eq_ignore_ascii_case(name))
        .map(|entry| entry.path())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detection_skips_data_only_roots_and_requires_the_frontend_file() {
        let root = env::temp_dir().join(format!(
            "ok-install-marker-{}-{}",
            std::process::id(),
            std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos(),
        ));
        let misleading = root.join("empty");
        let actual = root.join("actual");
        fs::create_dir_all(misleading.join("Data")).unwrap();
        let maps = actual.join("dAtA/Editor/Maps");
        fs::create_dir_all(maps.join("FrontEnd3DLevel.kwd")).unwrap();
        assert!(!is_valid_install(&misleading));
        assert!(!is_valid_install(&actual));

        fs::remove_dir(maps.join("FrontEnd3DLevel.kwd")).unwrap();
        fs::write(maps.join("fRoNtEnD3DLeVeL.KWD"), b"test-map").unwrap();
        let config = Config::find_install([misleading.as_path(), actual.as_path()]).unwrap();
        assert_eq!(config.dk2_path, actual);
        assert_eq!(
            config.data_path().canonicalize().unwrap(),
            actual.join("dAtA").canonicalize().unwrap()
        );
        let _ = fs::remove_dir_all(root);
    }
}
