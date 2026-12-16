//! Регистронезависимое разрешение путей каталогов KWD.
//!
//! Порт `toniarts.openkeeper.utils.PathUtils.getRealFileName`
//! (PathUtils.java:205-228): файлы данных DK2 в дистрибутивах встречаются
//! в разном регистре (`Data/editor/...` против `data/Editor/...`), и Java
//! перед открытием каждого файла каталога прогоняет путь через
//! регистронезависимый поиск с кэшем. Без него несовпадение регистра хотя
//! бы одного сегмента пути даёт `KwdError::Io` на case-sensitive ФС
//! (Linux) — аудит H2 (art_7fByhaCN).
//!
//! Отличия от Java (осознанные):
//! - поиск по сегментам пути вместо полного обхода дерева (`FileFinder` +
//!   `Files.walkFileTree`) — для путей каталогов DK2 результат тот же;
//! - кэшируются только успешные разрешения (Java кэширует и промахи);
//! - сравнение сегментов ASCII-регистронезависимое (пути DK2 — ASCII).

use std::collections::HashMap;
use std::ffi::OsStr;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

/// Порт статического кэша `PathUtils.FILENAME_CACHE`: полный
/// неразрешённый путь в нижнем регистре → разрешённый путь.
fn filename_cache() -> &'static Mutex<HashMap<String, PathBuf>> {
    static CACHE: OnceLock<Mutex<HashMap<String, PathBuf>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Порт `PathUtils.getRealFileName(realPath, uncertainPath)`: точное
/// совпадение — быстрый путь без поиска; иначе регистронезависимый поиск
/// по сегментам `path` от `base_path`, результат кэшируется по
/// неразрешённому пути в нижнем регистре.
pub fn resolve_real_file_name(base_path: &Path, path: &Path) -> io::Result<PathBuf> {
    // Java (convertFileSeparators): разделители пути приводим к системным,
    // в порту пути каталогов уже нормализованы к '/'.
    let path_str = path.to_string_lossy().replace('\\', "/");
    let full = base_path.join(&path_str);

    // Точное совпадение регистра — быстрый путь без поиска и без кэша.
    if full.exists() {
        return Ok(full);
    }

    let key = full.to_string_lossy().to_lowercase();
    if let Some(hit) = filename_cache().lock().unwrap().get(&key) {
        return Ok(hit.clone());
    }

    // Регистронезависимый поиск по сегментам от base_path (или от корня
    // для абсолютного пути).
    let uncertain = Path::new(&path_str);
    let mut cur = if uncertain.is_absolute() {
        PathBuf::from("/")
    } else {
        base_path.to_path_buf()
    };
    for segment in uncertain.components() {
        let segment = segment.as_os_str();
        if segment == OsStr::new("/") {
            continue;
        }
        let candidate = cur.join(segment);
        if candidate.exists() {
            cur = candidate;
            continue;
        }
        let Some(found) = case_insensitive_child(&cur, segment)? else {
            return Err(io::Error::new(
                io::ErrorKind::NotFound,
                format!("File not found {}!", full.display()),
            ));
        };
        cur = found;
    }

    filename_cache().lock().unwrap().insert(key, cur.clone());
    Ok(cur)
}

/// Ищет в `dir` запись, совпадающую с `name` без учёта регистра.
fn case_insensitive_child(dir: &Path, name: &OsStr) -> io::Result<Option<PathBuf>> {
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        if entry.file_name().eq_ignore_ascii_case(name) {
            return Ok(Some(entry.path()));
        }
    }
    Ok(None)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Уникальный временный каталог для теста.
    fn temp_root(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "ok-assets-kwd-paths-{tag}-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn exact_case_is_fast_path_without_search() {
        let root = temp_root("exact");
        let nested = root.join("Data/Editor");
        fs::create_dir_all(&nested).unwrap();
        fs::write(nested.join("Terrain.kwd"), b"x").unwrap();

        let resolved =
            resolve_real_file_name(&root, Path::new("Data/Editor/Terrain.kwd")).unwrap();
        assert_eq!(resolved, nested.join("Terrain.kwd"));
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn resolves_directory_case_insensitively() {
        // Каталог в регистре `data/Editor/…`, запрос — `Data/editor/…`.
        let root = temp_root("casedir");
        let nested = root.join("data/Editor/Missions");
        fs::create_dir_all(&nested).unwrap();
        fs::write(nested.join("terrain.kwd"), b"x").unwrap();

        let resolved = resolve_real_file_name(&root, Path::new("Data/editor/Missions/TERRAIN.kwd"))
            .expect("case-insensitive resolution");
        assert_eq!(
            fs::read(&resolved).unwrap(),
            b"x",
            "resolved path opens the real file"
        );
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    #[cfg(unix)]
    fn cache_is_reused_between_calls() {
        // На Windows (и других регистронезависимых ФС) сам OS разрешает регистр
        // и срабатывает быстрый путь до поиска и кэша — этот сценарий возможен
        // только на case-sensitive ФС.
        //
        // Детерминированная проверка переиспользования кэша: после первого
        // разрешения каталог переименовывается — живой поиск больше невозможен,
        // но повторный запрос того же пути успешен из кэша.
        let root = temp_root("cache");
        let real = root.join("data/Editor");
        fs::create_dir_all(&real).unwrap();
        fs::write(real.join("Terrain.kwd"), b"x").unwrap();

        let requested = Path::new("Data/editor/Terrain.kwd");
        let first = resolve_real_file_name(&root, requested).unwrap();
        assert_eq!(first, real.join("Terrain.kwd"));

        // Ломаем возможность живого поиска.
        let renamed = root.join("data/Editor_moved");
        fs::rename(&real, &renamed).unwrap();

        let second = resolve_real_file_name(&root, requested)
            .expect("second request is served from the resolved-path cache");
        assert_eq!(second, first);
        assert!(!second.exists(), "cache hit, not a fresh search");

        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn missing_file_is_not_found_error() {
        let root = temp_root("missing");
        fs::create_dir_all(root.join("Data")).unwrap();

        let err = resolve_real_file_name(&root, Path::new("Data/Nope.kwd")).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::NotFound);
        fs::remove_dir_all(&root).unwrap();
    }
}
