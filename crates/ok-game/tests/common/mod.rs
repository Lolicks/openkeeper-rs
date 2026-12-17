//! Общие помощники интеграционных тестов на реальных данных DK2.
//!
//! Ассеты игры не входят в репозиторий, поэтому при отсутствии установки
//! тесты пропускаются.

use std::{
    env,
    fs::OpenOptions,
    io::{self, Write},
    path::Path,
    sync::Mutex,
};

use ok_assets::kwd::KwdFile;
use ok_core::{Config, ConfigError};

/// Загружает Alcatraz.kwd вместе со всем level set (Terrain, Players, …).
pub fn load_alcatraz() -> Option<(KwdFile, Config)> {
    load_alcatraz_with_config(Config::detect())
}

pub(super) fn load_alcatraz_with_config(
    detected: Result<Config, ConfigError>,
) -> Option<(KwdFile, Config)> {
    let config = match detected {
        Ok(config) => config,
        Err(ConfigError::NotFound) => {
            report_skip("DK2 configuration unavailable");
            return None;
        }
        Err(ConfigError::InvalidPath(_)) => panic!("DK2_PATH is set but invalid"),
    };
    let path = config.dk2_path.join("Data/editor/maps/Alcatraz.kwd");
    if !path.is_file() {
        report_skip("Alcatraz.kwd unavailable");
        return None;
    }

    let mut kwd = KwdFile::load(&path).expect("Alcatraz.kwd must load");
    kwd.load_level_set(&config.dk2_path)
        .expect("Alcatraz level set must load");
    Some((kwd, config))
}

fn report_skip(reason: &str) {
    let thread = std::thread::current();
    let name = thread.name().unwrap_or("Alcatraz");
    // libtest reports early returns as ok. Keep those distinct from proof of parity.
    let line = format!(
        "- **SKIPPED (no assertions)**: `{name}` — {reason}. Not evidence of DK2 parity.\n"
    );
    eprint!("{line}");
    if env::var_os("GITHUB_ACTIONS").is_some() {
        let path = env::var_os("GITHUB_STEP_SUMMARY")
            .expect("Actions must provide GITHUB_STEP_SUMMARY to report skipped Alcatraz checks");
        append_summary(Path::new(&path), &line)
            .expect("cannot append skipped Alcatraz check to Actions step summary");
    }
}

fn append_summary(path: &Path, line: &str) -> io::Result<()> {
    // Tests in the same binary may report concurrently.
    static SUMMARY_LOCK: Mutex<()> = Mutex::new(());
    let _lock = SUMMARY_LOCK.lock().expect("Alcatraz summary lock poisoned");
    OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)?
        .write_all(line.as_bytes())
}

/// Игроки уровня в порядке id (порт `levelInfo.getPlayers().values()`).
#[allow(dead_code)]
pub fn player_ids(kwd: &KwdFile) -> Vec<u8> {
    kwd.players
        .as_ref()
        .expect("Players.kld must be loaded")
        .keys()
        .copied()
        .collect()
}
