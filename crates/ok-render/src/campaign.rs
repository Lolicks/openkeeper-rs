//! Кампания: уровни, прогресс и пути к картам DK2.
//!
//! Порт `toniarts.openkeeper.game.data.CampaignLevel` и кампанейной части
//! `Settings.java`: уровни 1..=20, ветвления 6/11/15 и Java Properties
//! `~/.OpenKeeper/openkeeper.properties` (ключи `LEVEL_STATUS<n><var>`,
//! `LEVEL_ATTEMPTS<n><var>`, `SECRET_LEVEL_STATUS<n>`, `LevelNumber`).
//!
//! Файл свойств общий с остальными настройками игры, поэтому загрузка
//! сохраняет все прочитанные пары, а не только кампанейные.

use std::collections::BTreeMap;
use std::fmt;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

/// Каталог карт внутри установки DK2 (`PathUtils.DKII_MAPS_FOLDER`).
const MAPS_SUBDIR: &str = "Data/editor/maps";
/// Каталог настроек в домашнем каталоге пользователя.
const SETTINGS_DIR: &str = ".OpenKeeper";
/// Имя файла настроек.
const SETTINGS_FILE: &str = "openkeeper.properties";

/// Последний номер уровня кампании.
pub const LAST_LEVEL: u8 = 20;
/// Результат [`CampaignProgress::next_playable_level`], когда пройдены все.
/// Java `Settings.getNextPlayableLevel` возвращает 21.
pub const ALL_LEVELS_COMPLETED: u8 = LAST_LEVEL + 1;

/// Тип уровня (`CampaignLevel.LevelType`; порядок как в задании).
#[allow(non_camel_case_types)]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum LevelType {
    Level,
    Secret,
    MPD,
}

impl LevelType {
    /// Префикс имени KWD-файла (`CampaignLevel.getFileName`).
    fn file_prefix(self) -> &'static str {
        match self {
            LevelType::Level => "Level",
            LevelType::Secret => "Secret",
            LevelType::MPD => "MPD",
        }
    }
}

impl fmt::Display for LevelType {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.file_prefix())
    }
}

/// Уровень кампании: тип, номер и необязательная вариация (`a`, `b`, `c`).
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct CampaignLevel {
    pub kind: LevelType,
    pub level: u8,
    pub variation: Option<String>,
}

impl CampaignLevel {
    /// Уровень без вариации.
    pub fn new(kind: LevelType, level: u8) -> Self {
        Self {
            kind,
            level,
            variation: None,
        }
    }

    /// Уровень с вариацией, например `Level6a`.
    pub fn with_variation(kind: LevelType, level: u8, variation: impl Into<String>) -> Self {
        Self {
            kind,
            level,
            variation: Some(variation.into()),
        }
    }

    /// Вариация или пустая строка (`CampaignLevel.getVariation`).
    pub fn variation(&self) -> &str {
        self.variation.as_deref().unwrap_or("")
    }

    /// Имя файла без расширения: `Level1`, `Level6a`, `Secret1`, `MPD1`.
    ///
    /// Как в Java: префикс + номер (если он больше нуля) + вариация.
    pub fn file_name(&self) -> String {
        let number = if self.level > 0 {
            self.level.to_string()
        } else {
            String::new()
        };
        format!("{}{}{}", self.kind, number, self.variation())
    }

    /// Полный путь к карте: `<dk2_root>/Data/editor/maps/<file>.kwd`.
    pub fn resolve_path(&self, dk2_root: impl AsRef<Path>) -> PathBuf {
        dk2_root
            .as_ref()
            .join(MAPS_SUBDIR)
            .join(format!("{}.kwd", self.file_name()))
    }

    /// Суффикс ключей `LEVEL_STATUS`/`LEVEL_ATTEMPTS` (номер + вариация).
    fn setting_suffix(&self) -> String {
        format!("{}{}", self.level, self.variation())
    }
}

/// Свободная функция-обёртка над [`CampaignLevel::resolve_path`].
pub fn resolve_path(dk2_root: impl AsRef<Path>, level: &CampaignLevel) -> PathBuf {
    level.resolve_path(dk2_root)
}

/// Статус прохождения уровня (`Settings.LevelStatus`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum LevelStatus {
    Completed,
    InProgress,
    #[default]
    NotCompleted,
}

impl LevelStatus {
    /// Строка в файле свойств (Java `Enum.toString`).
    pub fn as_str(self) -> &'static str {
        match self {
            LevelStatus::Completed => "COMPLETED",
            LevelStatus::InProgress => "IN_PROGRESS",
            LevelStatus::NotCompleted => "NOT_COMPLETED",
        }
    }

    /// Разбор сохранённого значения; неизвестные значения игнорируются.
    pub fn parse(value: &str) -> Option<Self> {
        match value.trim() {
            "COMPLETED" => Some(LevelStatus::Completed),
            "IN_PROGRESS" => Some(LevelStatus::InProgress),
            "NOT_COMPLETED" => Some(LevelStatus::NotCompleted),
            _ => None,
        }
    }
}

impl fmt::Display for LevelStatus {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Статус секретного уровня (`Settings.SecretLevelStatus`).
///
/// Java сохраняет `NOT_DISCOVED` именно с такой опечаткой, поэтому
/// сериализованное значение первого варианта — `NOT_DISCOVED`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SecretLevelStatus {
    /// Ещё не найден (`NOT_DISCOVED`).
    #[default]
    NotDiscovered,
    /// Найден, но не начат (`DISCOVERED`).
    Discovered,
    /// Найден и проходится (`IN_PROGRESS`).
    InProgress,
}

impl SecretLevelStatus {
    /// Строка в файле свойств (Java `Enum.toString`).
    pub fn as_str(self) -> &'static str {
        match self {
            SecretLevelStatus::NotDiscovered => "NOT_DISCOVED",
            SecretLevelStatus::Discovered => "DISCOVERED",
            SecretLevelStatus::InProgress => "IN_PROGRESS",
        }
    }

    /// Разбор сохранённого значения; неизвестные значения игнорируются.
    pub fn parse(value: &str) -> Option<Self> {
        match value.trim() {
            "NOT_DISCOVED" => Some(SecretLevelStatus::NotDiscovered),
            "DISCOVERED" => Some(SecretLevelStatus::Discovered),
            "IN_PROGRESS" => Some(SecretLevelStatus::InProgress),
            _ => None,
        }
    }
}

impl fmt::Display for SecretLevelStatus {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Прогресс кампании, читаемый и сохраняемый в Java Properties.
///
/// `path` всегда задаётся явно; [`default_path`](Self::default_path) лишь
/// подсказывает `~/.OpenKeeper/openkeeper.properties`. Это позволяет тестам
/// работать без настоящего `HOME`.
#[derive(Clone, Debug)]
pub struct CampaignProgress {
    path: PathBuf,
    values: BTreeMap<String, String>,
}

impl CampaignProgress {
    /// Пустой прогресс, привязанный к файлу `path`.
    pub fn new(path: impl AsRef<Path>) -> Self {
        Self {
            path: path.as_ref().to_path_buf(),
            values: BTreeMap::new(),
        }
    }

    /// `~/.OpenKeeper/openkeeper.properties` по `HOME` или `USERPROFILE`.
    pub fn default_path() -> Option<PathBuf> {
        let home = ["HOME", "USERPROFILE"]
            .iter()
            .filter_map(|name| std::env::var_os(*name))
            .find(|value| !value.is_empty())?;
        Some(
            PathBuf::from(home)
                .join(SETTINGS_DIR)
                .join(SETTINGS_FILE),
        )
    }

    /// Загрузить свойства из `path`; отсутствующий файл — пустой прогресс.
    pub fn load(path: impl AsRef<Path>) -> io::Result<Self> {
        let path = path.as_ref().to_path_buf();
        let text = match fs::read(&path) {
            Ok(bytes) => String::from_utf8_lossy(&bytes).into_owned(),
            Err(error) if error.kind() == io::ErrorKind::NotFound => String::new(),
            Err(error) => return Err(error),
        };
        Ok(Self {
            path,
            values: parse_properties(&text),
        })
    }

    /// Загрузить прогресс из пути по умолчанию.
    pub fn load_default() -> io::Result<Self> {
        let path = Self::default_path().ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::NotFound,
                "не найден домашний каталог (HOME/USERPROFILE)",
            )
        })?;
        Self::load(path)
    }

    /// Путь к файлу свойств.
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Значение произвольного ключа.
    pub fn get(&self, key: &str) -> Option<&str> {
        self.values.get(key).map(String::as_str)
    }

    /// Записать произвольный ключ (в файл попадёт после [`save`](Self::save)).
    pub fn set(&mut self, key: impl Into<String>, value: impl Into<String>) {
        self.values.insert(key.into(), value.into());
    }

    /// Тело Java Properties: `key=value`, по одной паре на строку.
    pub fn to_properties(&self) -> String {
        let mut out = String::new();
        for (key, value) in &self.values {
            out.push_str(&escape_property(key, true));
            out.push('=');
            out.push_str(&escape_property(value, false));
            out.push('\n');
        }
        out
    }

    /// Сохранить свойства (родительский каталог создаётся при необходимости).
    pub fn save(&self) -> io::Result<()> {
        if let Some(parent) = self.path.parent() {
            if !parent.as_os_str().is_empty() {
                fs::create_dir_all(parent)?;
            }
        }
        fs::write(&self.path, self.to_properties())
    }

    /// Ключ числа попыток: `LEVEL_ATTEMPTS<level><var>`.
    fn attempts_key(level: &CampaignLevel) -> String {
        format!("LEVEL_ATTEMPTS{}", level.setting_suffix())
    }

    /// Ключ статуса секретного уровня: `SECRET_LEVEL_STATUS<level>`.
    fn secret_status_key(level: &CampaignLevel) -> String {
        format!("SECRET_LEVEL_STATUS{}", level.level)
    }

    /// Статус уровня (`Settings.getLevelStatus`, по умолчанию
    /// `NOT_COMPLETED`). У секретных уровней своего `LevelStatus` нет
    /// (Java возвращает `null`), поэтому для них — `NOT_COMPLETED`.
    ///
    /// Для MPD Java при чтении добавляет вариацию к ключу
    /// (`Settings.java:447`), а при записи — нет (`Settings.java:487`):
    /// повторяем эту асимметрию, как в оригинале.
    pub fn level_status(&self, level: &CampaignLevel) -> LevelStatus {
        let key = match level.kind {
            LevelType::Level => format!("LEVEL_STATUS{}", level.setting_suffix()),
            LevelType::MPD => format!("MPD_LEVEL_STATUS{}{}", level.level, level.variation()),
            LevelType::Secret => return LevelStatus::NotCompleted,
        };
        self.get(&key)
            .and_then(LevelStatus::parse)
            .unwrap_or_default()
    }

    /// Число попыток пройти уровень (по умолчанию 0).
    pub fn level_attempts(&self, level: &CampaignLevel) -> u32 {
        self.get(&Self::attempts_key(level))
            .and_then(|value| value.trim().parse().ok())
            .unwrap_or(0)
    }

    /// Задать статус уровня (`Settings.setLevelStatus`). Как и в Java,
    /// для секретных уровней ничего не делает.
    pub fn set_level_status(&mut self, level: &CampaignLevel, status: LevelStatus) {
        match level.kind {
            LevelType::Level => {
                self.set(format!("LEVEL_STATUS{}", level.setting_suffix()), status.as_str());
            }
            LevelType::MPD => {
                // Java пишет ключ без вариации (`Settings.java:487`) —
                // асимметрично чтению, см. `level_status`.
                self.set(format!("MPD_LEVEL_STATUS{}", level.level), status.as_str());
            }
            LevelType::Secret => {}
        }
    }

    /// Статус секретного уровня (`Settings.getSecredLevelStatus`), по
    /// умолчанию `NOT_DISCOVED`. Как и в Java, для не-секретных уровней
    /// статуса нет.
    pub fn secret_level_status(&self, level: &CampaignLevel) -> SecretLevelStatus {
        if level.kind != LevelType::Secret {
            return SecretLevelStatus::NotDiscovered;
        }
        self.get(&Self::secret_status_key(level))
            .and_then(SecretLevelStatus::parse)
            .unwrap_or_default()
    }

    /// Псевдоним [`secret_level_status`](Self::secret_level_status) в стиле
    /// Java `Settings.getSecredLevelStatus`.
    pub fn get_secret_level_status(&self, level: &CampaignLevel) -> SecretLevelStatus {
        self.secret_level_status(level)
    }

    /// Задать статус секретного уровня (`Settings.setSecredLevelStatus`);
    /// как в Java, только для уровней типа `Secret`.
    pub fn set_secret_level_status(
        &mut self,
        level: &CampaignLevel,
        status: SecretLevelStatus,
    ) {
        if level.kind == LevelType::Secret {
            self.set(Self::secret_status_key(level), status.as_str());
        }
    }

    /// Секретный уровень, который прячет данный уровень кампании
    /// (`SecretLevels.LOCATED_SECRET_LEVELS`: специальные на уровнях 5, 7,
    /// 10 и 13 открывают секреты 1..4).
    pub fn located_secret_level(level: &CampaignLevel) -> Option<CampaignLevel> {
        let secret = match level.level {
            5 => 1,
            7 => 2,
            10 => 3,
            13 => 4,
            _ => return None,
        };
        Some(CampaignLevel::new(LevelType::Secret, secret))
    }

    /// `SecretLevels.discover`: открыть секрет уровня, если он ещё не
    /// открыт и не в процессе; `true` — статус изменился.
    pub fn discover_secret_level(&mut self, level: &CampaignLevel) -> bool {
        let Some(secret) = Self::located_secret_level(level) else {
            return false;
        };
        if self.secret_level_status(&secret) != SecretLevelStatus::NotDiscovered {
            return false;
        }
        self.set_secret_level_status(&secret, SecretLevelStatus::Discovered);
        true
    }

    /// Задать число попыток.
    pub fn set_attempts(&mut self, level: &CampaignLevel, attempts: u32) {
        self.set(Self::attempts_key(level), attempts.to_string());
    }

    /// Увеличить число попыток на единицу (`increaseLevelAttempts`).
    pub fn increase_attempts(&mut self, level: &CampaignLevel) -> u32 {
        let attempts = self.level_attempts(level).saturating_add(1);
        self.set_attempts(level, attempts);
        attempts
    }

    /// Отметить уровень пройденным.
    pub fn mark_completed(&mut self, level: &CampaignLevel) {
        self.set_level_status(level, LevelStatus::Completed);
    }

    /// Текущий номер уровня (`LevelNumber`, по умолчанию 0).
    pub fn level_number(&self) -> u8 {
        self.get("LevelNumber")
            .and_then(|value| value.trim().parse().ok())
            .unwrap_or(0)
    }

    /// Сохранить текущий номер уровня в `LevelNumber`.
    pub fn set_level_number(&mut self, level: u8) {
        self.set("LevelNumber", level.to_string());
    }

    /// Пройдена ли конкретная вариация (`isCampaignVariationCompleted`).
    fn is_variation_completed(&self, level_number: u8, variation: Option<&str>) -> bool {
        let level = match variation {
            Some(variation) => {
                CampaignLevel::with_variation(LevelType::Level, level_number, variation)
            }
            None => CampaignLevel::new(LevelType::Level, level_number),
        };
        self.level_status(&level) == LevelStatus::Completed
    }

    /// Пройден ли уровень 1..=20. Для 6/11/15 достаточно любой вариации.
    pub fn is_level_completed(&self, level_number: u8) -> bool {
        match level_number {
            6 => {
                self.is_variation_completed(6, Some("a"))
                    || self.is_variation_completed(6, Some("b"))
            }
            11 => {
                self.is_variation_completed(11, Some("a"))
                    || self.is_variation_completed(11, Some("b"))
                    || self.is_variation_completed(11, Some("c"))
            }
            15 => {
                self.is_variation_completed(15, Some("a"))
                    || self.is_variation_completed(15, Some("b"))
            }
            _ => self.is_variation_completed(level_number, None),
        }
    }

    /// Первый непройденный уровень: 1..=20, либо 21 если пройдены все
    /// (`Settings.getNextPlayableLevel`).
    pub fn next_playable_level(&self) -> u8 {
        (1..=LAST_LEVEL)
            .find(|&number| !self.is_level_completed(number))
            .unwrap_or(ALL_LEVELS_COMPLETED)
    }
}

/// Пустая ли позиция Java Properties (пробел, табуляция, form feed).
fn is_blank(ch: char) -> bool {
    matches!(ch, ' ' | '\t' | '\u{0c}')
}

/// Разбор Java Properties: UTF-8, escapes, перенос строк через `\`.
fn parse_properties(text: &str) -> BTreeMap<String, String> {
    let mut properties = BTreeMap::new();
    for logical in logical_lines(text) {
        let line = logical.trim_start_matches(is_blank);
        if line.is_empty() || line.starts_with('#') || line.starts_with('!') {
            continue;
        }
        let (key, value) = split_property(line);
        if key.is_empty() {
            continue;
        }
        properties.insert(unescape_property(key), unescape_property(value));
    }
    properties
}

/// Склеить физические строки в логические (продолжение — нечётный `\`).
fn logical_lines(text: &str) -> Vec<String> {
    let mut lines = Vec::new();
    let mut current = String::new();
    let mut continuing = false;
    for raw in text.lines() {
        let piece = if continuing {
            raw.trim_start_matches(is_blank)
        } else {
            raw
        };
        current.push_str(piece);
        if has_trailing_continuation(&current) {
            current.pop();
            continuing = true;
        } else {
            lines.push(std::mem::take(&mut current));
            continuing = false;
        }
    }
    if continuing || !current.is_empty() {
        lines.push(current);
    }
    lines
}

/// Нечётное число обратных слэшей в конце означает продолжение строки.
fn has_trailing_continuation(line: &str) -> bool {
    line.chars().rev().take_while(|&ch| ch == '\\').count() % 2 == 1
}

/// Разделить `key` и `value` по первому неэкранированному `=`, `:` или
/// пробельному символу (Java Properties).
fn split_property(line: &str) -> (&str, &str) {
    let mut escaped = false;
    for (index, ch) in line.char_indices() {
        if escaped {
            escaped = false;
            continue;
        }
        match ch {
            '\\' => escaped = true,
            '=' | ':' => {
                let value = line[index + ch.len_utf8()..].trim_start_matches(is_blank);
                return (&line[..index], value);
            }
            ch if is_blank(ch) => {
                let rest = line[index..].trim_start_matches(is_blank);
                let rest = rest
                    .strip_prefix('=')
                    .or_else(|| rest.strip_prefix(':'))
                    .unwrap_or(rest)
                    .trim_start_matches(is_blank);
                return (&line[..index], rest);
            }
            _ => {}
        }
    }
    (line, "")
}

/// Раскрыть escapes Java Properties (`\t`, `\n`, `\r`, `\f`, `\uXXXX`, ...).
fn unescape_property(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    let mut chars = value.chars();
    while let Some(ch) = chars.next() {
        if ch != '\\' {
            out.push(ch);
            continue;
        }
        match chars.next() {
            None => out.push('\\'),
            Some('t') => out.push('\t'),
            Some('n') => out.push('\n'),
            Some('r') => out.push('\r'),
            Some('f') => out.push('\u{0c}'),
            Some('u') => {
                let hex: String = chars.by_ref().take(4).collect();
                match u32::from_str_radix(&hex, 16)
                    .ok()
                    .and_then(char::from_u32)
                {
                    Some(decoded) => out.push(decoded),
                    None => {
                        out.push_str("\\u");
                        out.push_str(&hex);
                    }
                }
            }
            Some(other) => out.push(other),
        }
    }
    out
}

/// Экранировать значение для Java Properties; не-ASCII — как `\uXXXX`.
fn escape_property(value: &str, is_key: bool) -> String {
    let mut out = String::with_capacity(value.len());
    for (index, ch) in value.chars().enumerate() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\u{0c}' => out.push_str("\\f"),
            ' ' if is_key => out.push_str("\\ "),
            '=' if is_key => out.push_str("\\="),
            ':' if is_key => out.push_str("\\:"),
            '#' if is_key && index == 0 => out.push_str("\\#"),
            '!' if is_key && index == 0 => out.push_str("\\!"),
            ch if (ch as u32) < 0x20 || (ch as u32) > 0x7e => {
                let mut buffer = [0u16; 2];
                for unit in ch.encode_utf16(&mut buffer) {
                    out.push_str(&format!("\\u{:04X}", *unit));
                }
            }
            ch => out.push(ch),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Уникальный путь во временном каталоге; настоящий HOME не нужен.
    fn temp_path(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "ok-campaign-{}-{}",
            std::process::id(),
            tag
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("временный каталог");
        dir.join("openkeeper.properties")
    }

    fn plain_level(number: u8) -> CampaignLevel {
        CampaignLevel::new(LevelType::Level, number)
    }

    #[test]
    fn campaign_level_file_names() {
        assert_eq!(plain_level(1).file_name(), "Level1");
        assert_eq!(
            CampaignLevel::with_variation(LevelType::Level, 6, "a").file_name(),
            "Level6a"
        );
        assert_eq!(
            CampaignLevel::new(LevelType::Secret, 1).file_name(),
            "Secret1"
        );
        assert_eq!(
            CampaignLevel::new(LevelType::MPD, 1).file_name(),
            "MPD1"
        );
        // Java: номер печатается только при level > 0.
        assert_eq!(plain_level(0).file_name(), "Level");
    }

    #[test]
    fn campaign_level_resolve_path() {
        let level = CampaignLevel::with_variation(LevelType::Level, 6, "a");
        let path = resolve_path("C:/DK2", &level);
        assert_eq!(
            path,
            PathBuf::from("C:/DK2")
                .join(MAPS_SUBDIR)
                .join("Level6a.kwd")
        );
        assert_eq!(level.resolve_path("C:/DK2"), path);
        assert_eq!(path.file_name().and_then(|name| name.to_str()), Some("Level6a.kwd"));
    }

    #[test]
    fn next_playable_level_follows_branches() {
        let mut progress = CampaignProgress::new(temp_path("branches"));
        assert_eq!(progress.next_playable_level(), 1);

        for number in 1..=5 {
            progress.mark_completed(&plain_level(number));
        }
        // Уровень 6 без вариации не считается пройденным (как в Java).
        progress.mark_completed(&plain_level(6));
        assert!(!progress.is_level_completed(6));
        assert_eq!(progress.next_playable_level(), 6);

        progress.mark_completed(&CampaignLevel::with_variation(LevelType::Level, 6, "b"));
        assert!(progress.is_level_completed(6));
        assert_eq!(progress.next_playable_level(), 7);

        for number in 7..=10 {
            progress.mark_completed(&plain_level(number));
        }
        // Ветка 11: любая из a/b/c.
        progress.mark_completed(&plain_level(11));
        assert!(!progress.is_level_completed(11));
        assert_eq!(progress.next_playable_level(), 11);
        progress.mark_completed(&CampaignLevel::with_variation(LevelType::Level, 11, "c"));
        assert_eq!(progress.next_playable_level(), 12);

        for number in 12..=14 {
            progress.mark_completed(&plain_level(number));
        }
        // Ветка 15: a или b.
        progress.mark_completed(&CampaignLevel::with_variation(LevelType::Level, 15, "a"));
        assert_eq!(progress.next_playable_level(), 16);

        for number in 16..=20 {
            progress.mark_completed(&plain_level(number));
        }
        assert_eq!(progress.next_playable_level(), ALL_LEVELS_COMPLETED);
    }

    #[test]
    fn next_playable_level_counts_6a() {
        let mut progress = CampaignProgress::new(temp_path("branch-6a"));
        progress.mark_completed(&CampaignLevel::with_variation(LevelType::Level, 6, "a"));
        assert!(progress.is_level_completed(6));
        // Уровни 1..5 ещё не пройдены.
        assert_eq!(progress.next_playable_level(), 1);
    }

    #[test]
    fn properties_round_trip_and_preserve_other_settings() {
        let path = temp_path("roundtrip");
        fs::write(
            &path,
            "SoundVolume=0.5\n# комментарий\nLEVEL_STATUS1=IN_PROGRESS\n",
        )
        .unwrap();

        let level = CampaignLevel::with_variation(LevelType::Level, 6, "a");
        let mut progress = CampaignProgress::load(&path).unwrap();
        assert_eq!(progress.level_status(&plain_level(1)), LevelStatus::InProgress);

        progress.mark_completed(&level);
        progress.set_attempts(&level, 2);
        progress.increase_attempts(&level);
        progress.set_level_number(7);
        progress.save().unwrap();

        let text = fs::read_to_string(&path).unwrap();
        assert!(text.contains("LEVEL_STATUS6a=COMPLETED"));
        assert!(text.contains("LEVEL_ATTEMPTS6a=3"));
        assert!(text.contains("LevelNumber=7"));
        assert!(text.contains("SoundVolume=0.5"), "чужие настройки сохраняются");

        let loaded = CampaignProgress::load(&path).unwrap();
        assert_eq!(loaded.level_status(&level), LevelStatus::Completed);
        assert_eq!(loaded.level_attempts(&level), 3);
        assert_eq!(loaded.level_number(), 7);
        assert_eq!(loaded.level_attempts(&plain_level(1)), 0);
        assert_eq!(loaded.level_status(&plain_level(1)), LevelStatus::InProgress);
        let _ = fs::remove_dir_all(path.parent().unwrap());
    }

    /// Java читает MPD-ключ с вариацией, а пишет без неё
    /// (`Settings.java:447,487`) — асимметрия воспроизведена.
    #[test]
    fn mpd_status_reads_with_variation_but_writes_without() {
        let path = temp_path("mpd-variation");
        let mut progress = CampaignProgress::new(&path);
        let mpd = CampaignLevel::with_variation(LevelType::MPD, 1, "a");

        progress.set_level_status(&mpd, LevelStatus::Completed);
        assert_eq!(progress.get("MPD_LEVEL_STATUS1"), Some("COMPLETED"));
        assert_eq!(progress.get("MPD_LEVEL_STATUS1a"), None);
        // Чтение ищет ключ с вариацией и не находит записанный статус.
        assert_eq!(progress.level_status(&mpd), LevelStatus::NotCompleted);

        // Ключ без вариации читается для уровня без вариации.
        let plain = CampaignLevel::new(LevelType::MPD, 1);
        assert_eq!(progress.level_status(&plain), LevelStatus::Completed);

        // Если в properties лежит ключ с вариацией, он читается.
        progress.set("MPD_LEVEL_STATUS1a", "IN_PROGRESS");
        assert_eq!(progress.level_status(&mpd), LevelStatus::InProgress);
    }

    #[test]
    fn parses_java_properties_syntax() {
        let parsed = parse_properties(
            "# comment\n\
             ! other\n\
             LEVEL_STATUS1 = COMPLETED\n\
             LEVEL_ATTEMPTS2:3\n\
             \\u004cevelNumber=7\n\
             multi=one\\\n  two\n\
             empty\n",
        );
        assert_eq!(
            parsed.get("LEVEL_STATUS1").map(String::as_str),
            Some("COMPLETED")
        );
        assert_eq!(
            parsed.get("LEVEL_ATTEMPTS2").map(String::as_str),
            Some("3")
        );
        assert_eq!(parsed.get("LevelNumber").map(String::as_str), Some("7"));
        assert_eq!(parsed.get("multi").map(String::as_str), Some("onetwo"));
        assert_eq!(parsed.get("empty").map(String::as_str), Some(""));
    }

    #[test]
    fn missing_file_loads_empty_progress() {
        let path = temp_path("missing");
        let progress = CampaignProgress::load(&path).unwrap();
        assert_eq!(progress.next_playable_level(), 1);
        assert_eq!(progress.level_number(), 0);
        assert_eq!(progress.level_status(&plain_level(1)), LevelStatus::NotCompleted);
        assert_eq!(progress.level_attempts(&plain_level(1)), 0);
        let _ = fs::remove_dir_all(path.parent().unwrap());
    }

    #[test]
    fn secret_status_uses_java_spelling_and_default() {
        // Java: NOT_DISCOVED (с опечаткой) — именно так пишется в файл.
        assert_eq!(SecretLevelStatus::NotDiscovered.as_str(), "NOT_DISCOVED");
        assert_eq!(
            SecretLevelStatus::parse("NOT_DISCOVED"),
            Some(SecretLevelStatus::NotDiscovered)
        );
        assert_eq!(
            SecretLevelStatus::parse("DISCOVERED"),
            Some(SecretLevelStatus::Discovered)
        );
        assert_eq!(
            SecretLevelStatus::parse("IN_PROGRESS"),
            Some(SecretLevelStatus::InProgress)
        );
        assert_eq!(SecretLevelStatus::parse("COMPLETED"), None);
    }

    #[test]
    fn secret_level_status_round_trips() {
        let path = temp_path("secret-status");
        let secret = CampaignLevel::new(LevelType::Secret, 1);
        let mut progress = CampaignProgress::new(&path);
        assert_eq!(
            progress.secret_level_status(&secret),
            SecretLevelStatus::NotDiscovered
        );

        progress.set_secret_level_status(&secret, SecretLevelStatus::Discovered);
        assert_eq!(progress.get("SECRET_LEVEL_STATUS1"), Some("DISCOVERED"));
        progress.set_secret_level_status(&secret, SecretLevelStatus::InProgress);
        progress.save().unwrap();

        let text = fs::read_to_string(&path).unwrap();
        assert!(text.contains("SECRET_LEVEL_STATUS1=IN_PROGRESS"));
        let mut loaded = CampaignProgress::load(&path).unwrap();
        assert_eq!(
            loaded.secret_level_status(&secret),
            SecretLevelStatus::InProgress
        );

        // У обычных уровней статус секретного не пишется (как в Java).
        let regular = plain_level(1);
        loaded.set_secret_level_status(&regular, SecretLevelStatus::Discovered);
        assert_eq!(loaded.get("SECRET_LEVEL_STATUS1"), Some("IN_PROGRESS"));
        let _ = fs::remove_dir_all(path.parent().unwrap());
    }
}
