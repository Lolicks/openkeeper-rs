//! Общие помощники интеграционных тестов на реальных данных DK2.
//!
//! Ассеты игры не входят в репозиторий, поэтому при отсутствии установки
//! тесты пропускаются.

use ok_assets::kwd::KwdFile;
use ok_core::Config;

/// Загружает Alcatraz.kwd вместе со всем level set (Terrain, Players, …).
pub fn load_alcatraz() -> Option<(KwdFile, Config)> {
    let config = match Config::detect() {
        Ok(config) => config,
        Err(_) => {
            eprintln!("Dungeon Keeper 2 not found; skipping Alcatraz test");
            return None;
        }
    };
    let path = config.dk2_path.join("Data/editor/maps/Alcatraz.kwd");
    if !path.is_file() {
        eprintln!("{} not found; skipping Alcatraz test", path.display());
        return None;
    }

    let mut kwd = KwdFile::load(&path).expect("Alcatraz.kwd must load");
    kwd.load_level_set(&config.dk2_path)
        .expect("Alcatraz level set must load");
    Some((kwd, config))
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
