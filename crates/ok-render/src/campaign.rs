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
use std::path::{Component, Path, PathBuf};

use ok_assets::kwd::{lev_flag, resolve_real_file_name, KwdFile, MapDataType};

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
    CustomMpd,
    Skirmish,
}

impl LevelType {
    /// Префикс имени KWD-файла (`CampaignLevel.getFileName`).
    fn file_prefix(self) -> &'static str {
        match self {
            LevelType::Level => "Level",
            LevelType::Secret => "Secret",
            LevelType::MPD => "MPD",
            LevelType::CustomMpd | LevelType::Skirmish => "",
        }
    }

    pub(crate) fn records_campaign_progress(self) -> bool {
        !matches!(self, Self::CustomMpd | Self::Skirmish)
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
    map_file: Option<PathBuf>,
}

impl CampaignLevel {
    /// Уровень без вариации.
    pub fn new(kind: LevelType, level: u8) -> Self {
        Self {
            kind,
            level,
            variation: None,
            map_file: None,
        }
    }

    /// Уровень с вариацией, например `Level6a`.
    pub fn with_variation(kind: LevelType, level: u8, variation: impl Into<String>) -> Self {
        Self {
            kind,
            level,
            variation: Some(variation.into()),
            map_file: None,
        }
    }

    /// A selected map is not one of the numbered MPD campaign levels.
    pub(crate) fn custom_mpd(file: PathBuf) -> Self {
        Self { kind: LevelType::CustomMpd, level: 0, variation: None, map_file: Some(file) }
    }

    /// Вариация или пустая строка (`CampaignLevel.getVariation`).
    pub fn variation(&self) -> &str {
        self.variation.as_deref().unwrap_or("")
    }

    /// Имя файла без расширения: `Level1`, `Level6a`, `Secret1`, `MPD1`.
    ///
    /// Как в Java: префикс + номер (если он больше нуля) + вариация.
    pub fn file_name(&self) -> String {
        if let Some(stem) = self.map_file.as_ref().and_then(|file| file.file_stem()) {
            return stem.to_string_lossy().into_owned();
        }
        let number = if self.level > 0 {
            self.level.to_string()
        } else {
            String::new()
        };
        format!("{}{}{}", self.kind, number, self.variation())
    }

    /// Полный путь к карте: `<dk2_root>/Data/editor/maps/<file>.kwd`.
    pub fn resolve_path(&self, dk2_root: impl AsRef<Path>) -> PathBuf {
        if let Some(file) = &self.map_file {
            return file.clone();
        }
        let root = dk2_root.as_ref();
        let relative = Path::new(MAPS_SUBDIR).join(format!("{}.kwd", self.file_name()));
        resolve_real_file_name(root, &relative).unwrap_or_else(|_| root.join(relative))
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

/// Одна карта каталога для лобби. Храним исходный путь, включая точный
/// регистр расширения и имени, чтобы запускать именно выбранный файл.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MapEntry {
    pub file: PathBuf,
    pub name: String,
    pub localized_name: Option<String>,
    pub player_count: Option<u8>,
    pub width: u32,
    pub height: u32,
}

impl MapEntry {
    /// Аналог loadInfo: метаданные уровня и заголовок MAP без каталогов.
    fn load(root: &Path, file: PathBuf, required_flag: u16) -> Option<Self> {
        // Не читать карту-симлинк вне установки.
        if !file.canonicalize().ok()?.starts_with(root) {
            return None;
        }
        let kwd = KwdFile::load(&file).ok()?;
        let level = kwd.level.as_ref()?;
        if level.lvl_flags & required_flag == 0 {
            return None;
        }

        // Java loadInfo uses the referenced MAP header. Also support
        // standalone packed maps with no accessible external geometry.
        let external_dimensions = || {
            let relative = Path::new(&level.paths.iter().find(|p| p.id == MapDataType::MAP)?.path);
            // Keep user maps inside the installation even if the path is a symlink.
            if !relative.components().all(|c| matches!(c, Component::Normal(_) | Component::CurDir)) {
                return None;
            }
            let external = resolve_real_file_name(root, relative).ok()?.canonicalize().ok()?;
            if !external.starts_with(root) {
                return None;
            }
            KwdFile::read_map_dimensions(external).ok()
        };
        let (width, height) = external_dimensions()
            .or_else(|| kwd.map.as_ref().map(|map| (map.width, map.height)))?;

        let name = if level.name.is_empty() {
            file.file_stem()?.to_string_lossy().into_owned()
        } else {
            level.name.clone()
        };
        // MapSelector sorts by the KWD name, but the MPD picker displays
        // resource-bundle key 0 when that title is present.
        let localized_name = if level.lvl_flags & lev_flag::IS_MY_PET_DUNGEON_LEVEL != 0 {
            crate::messages::LevelTexts::load_briefing(root, level).get(0)
                .filter(|title| !title.is_empty()).map(str::to_owned)
        } else {
            None
        };
        Some(Self { file, name, localized_name, player_count: level.player_count, width, height })
    }
}

/// Порт `AI.AIType`: типы ИИ хранителей лобби (id, ключ перевода).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum AiType {
    #[default]
    MasterKeeper,
    Conqueror,
    Psychotic,
    Stalwart,
    Greyman,
    Idiot,
    Guardian,
    ThickSkinned,
    Paranoid,
}

impl AiType {
    pub const ALL: [Self; 9] = [
        Self::MasterKeeper,
        Self::Conqueror,
        Self::Psychotic,
        Self::Stalwart,
        Self::Greyman,
        Self::Idiot,
        Self::Guardian,
        Self::ThickSkinned,
        Self::Paranoid,
    ];

    pub const fn index(self) -> usize {
        match self {
            Self::MasterKeeper => 0,
            Self::Conqueror => 1,
            Self::Psychotic => 2,
            Self::Stalwart => 3,
            Self::Greyman => 4,
            Self::Idiot => 5,
            Self::Guardian => 6,
            Self::ThickSkinned => 7,
            Self::Paranoid => 8,
        }
    }

    /// Следующий тип по кругу (`changeAI`: index + 1 или первый).
    pub fn next(self) -> Self {
        Self::ALL[(self.index() + 1) % Self::ALL.len()]
    }

    /// `getTranslationKey()`: ключ текста имени ИИ.
    pub const fn translation_key(self) -> &'static str {
        match self {
            Self::MasterKeeper => "1604",
            Self::Conqueror => "1605",
            Self::Psychotic => "1606",
            Self::Stalwart => "1607",
            Self::Greyman => "1608",
            Self::Idiot => "1609",
            Self::Guardian => "1610",
            Self::ThickSkinned => "1611",
            Self::Paranoid => "1612",
        }
    }

    /// `AIType.toString()`: имя с заглавной буквы каждого слова.
    pub fn display_name(self) -> String {
        match self {
            Self::MasterKeeper => "Master Keeper",
            Self::Conqueror => "Conqueror",
            Self::Psychotic => "Psychotic",
            Self::Stalwart => "Stalwart",
            Self::Greyman => "Greyman",
            Self::Idiot => "Idiot",
            Self::Guardian => "Guardian",
            Self::ThickSkinned => "Thick Skinned",
            Self::Paranoid => "Paranoid",
        }
        .to_string()
    }
}

/// Один участник лобби (`ClientInfo`/`Keeper`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LobbyPlayer {
    /// `ClientInfo.id` (порядок создания, не Keeper id).
    pub client_id: u32,
    /// `Keeper.id`: цвет/слот игрока (KEEPER1_ID = 3).
    pub keeper_id: i16,
    pub ai: bool,
    pub ai_type: AiType,
    /// Имя человека; у ИИ `None` (показывается тип ИИ).
    pub name: Option<String>,
    pub ready: bool,
}

impl LobbyPlayer {
    /// Имя в таблице: тип ИИ или имя игрока.
    pub fn display_name(&self) -> String {
        if self.ai {
            self.ai_type.display_name()
        } else {
            self.name.clone().unwrap_or_default()
        }
    }
}

/// Порт `LocalLobby`: локальная сессия лобби без сети. Человек один
/// (`getPlayerId()` = 0, клиент id 0), остальные слоты занимает ИИ.
#[derive(Clone, Debug, PartialEq)]
pub struct LocalLobby {
    pub players: Vec<LobbyPlayer>,
    pub map: Option<MapEntry>,
    pub max_players: usize,
    next_client_id: u32,
    ready: bool,
    maps: Vec<MapEntry>,
}

impl LocalLobby {
    /// `KEEPER1_ID` (первый слот игрока в KWD).
    pub const FIRST_KEEPER_ID: i16 = 3;

    /// Новое лобби на каталоге карт установки: человек и один ИИ, как
    /// `LocalLobby` (KEEPER1 и KEEPER2).
    pub fn new(maps: Vec<MapEntry>) -> Self {
        let mut lobby = Self {
            players: Vec::new(),
            map: None,
            max_players: 0,
            next_client_id: 0,
            ready: false,
            maps,
        };
        lobby.add_player(false, None);
        lobby.add_player(true, None);
        lobby
    }

    /// `getMaps()`: все карты каталога (в лобби без сети один список).
    pub fn maps(&self) -> &[MapEntry] {
        &self.maps
    }

    /// `getPlayerId()`: индекс человека в списке участников.
    pub fn player_id(&self) -> u32 {
        0
    }

    /// `LocalLobby.addPlayer`: следующий свободный Keeper, если есть место.
    pub fn add_player(&mut self, ai: bool, name: Option<String>) {
        if self.max_players != 0 && self.players.len() >= self.max_players {
            return;
        }
        let keeper_id = Self::next_keeper_id(self.players.iter().map(|player| player.keeper_id));
        let client_id = self.next_client_id;
        self.next_client_id += 1;
        self.players.push(LobbyPlayer {
            client_id,
            keeper_id,
            ai,
            ai_type: AiType::default(),
            name,
            ready: ai,
        });
    }

    /// `LobbyUtils.getNextKeeper`: наименьший свободный Keeper id.
    fn next_keeper_id(used: impl Iterator<Item = i16>) -> i16 {
        let mut keepers: Vec<i16> = used.collect();
        keepers.sort_unstable();
        let mut id = Self::FIRST_KEEPER_ID;
        while keepers.binary_search(&id).is_ok() {
            id += 1;
        }
        id
    }

    /// `removePlayer(ClientInfo)`.
    pub fn remove_player(&mut self, client_id: u32) {
        self.players.retain(|player| player.client_id != client_id);
        self.compact_players();
    }

    /// `setMap(IKwdMap)`: карта и число слотов из её заголовка; лишние
    /// ИИ убираются (`LobbyUtils.compactPlayers`), Keeper id сжимаются.
    pub fn set_map(&mut self, map: MapEntry) {
        self.max_players = usize::from(map.player_count.unwrap_or(1)).max(1);
        self.map = Some(map);
        self.compact_players();
    }

    /// Индекс выбранной карты для таблицы в меню.
    pub fn selected_map_index(&self) -> Option<usize> {
        let map = self.map.as_ref()?;
        self.maps.iter().position(|candidate| candidate.file == map.file)
    }

    /// Случайная карта при входе в лобби и по кнопке смены карты.
    pub fn select_random_map(&mut self) {
        use std::hash::BuildHasher;
        let draw = std::collections::hash_map::RandomState::new().hash_one(());
        if let Some(index) = self.random_map_index(draw) {
            self.select_map(index);
        }
    }

    fn random_map_index(&self, draw: u64) -> Option<usize> {
        if self.maps.len() <= 1 {
            return (!self.maps.is_empty()).then_some(0);
        }
        let current = self.selected_map_index();
        let choices = self.maps.len() - usize::from(current.is_some());
        let index = (draw % choices as u64) as usize;
        Some(index + usize::from(current.is_some_and(|skip| index >= skip)))
    }

    /// Только ИИ. Номер локального игрока всегда KEEPER1_ID.
    pub fn opponents(&self) -> String {
        self.players.iter().filter(|p| p.ai)
            .map(|p| format!("{}:{}", p.keeper_id, p.ai_type.index()))
            .collect::<Vec<_>>().join(",")
    }

    /// `setMap(index)` из таблицы карт (`mapSelected`).
    pub fn select_map(&mut self, index: usize) {
        if let Some(map) = self.maps.get(index).cloned() {
            self.set_map(map);
        }
    }

    /// `LobbySession.setReady(!isReady())` человека.
    pub fn toggle_ready(&mut self) -> bool {
        self.ready = !self.ready;
        let player_id = self.player_id() as usize;
        if let Some(player) = self.players.get_mut(player_id) {
            player.ready = self.ready;
        }
        self.ready
    }

    /// Готовность человека (`LobbySession.isReady`).
    pub fn is_ready(&self) -> bool {
        self.ready
    }

    /// `LobbyState` запускает игру, когда готовы все участники.
    pub fn all_ready(&self) -> bool {
        !self.players.is_empty() && self.players.iter().all(|player| player.ready)
            && self.map.is_some()
    }

    /// `changeAI`: следующий тип ИИ у выбранного участника.
    pub fn change_ai(&mut self, client_id: u32) {
        if let Some(player) = self
            .players
            .iter_mut()
            .find(|player| player.client_id == client_id && player.ai)
        {
            player.ai_type = player.ai_type.next();
        }
    }

    /// `compactPlayers`: убрать лишних ИИ (с конца списка по Keeper id) и
    /// пересжать Keeper id по порядку с `KEEPER1_ID`.
    fn compact_players(&mut self) {
        if self.max_players != 0 && self.players.len() > self.max_players {
            let excess = self.players.len() - self.max_players;
            let mut kicked = 0;
            // Java сортирует по убыванию Keeper id и выкидывает ИИ.
            let mut order: Vec<usize> = (0..self.players.len()).collect();
            order.sort_by_key(|&index| std::cmp::Reverse(self.players[index].keeper_id));
            let mut remove: Vec<usize> = Vec::new();
            for index in order {
                if kicked == excess {
                    break;
                }
                if self.players[index].ai {
                    remove.push(index);
                    kicked += 1;
                }
            }
            remove.sort_unstable_by(|a, b| b.cmp(a));
            for index in remove {
                self.players.remove(index);
            }
        }
        let mut order: Vec<usize> = (0..self.players.len()).collect();
        order.sort_by_key(|&index| self.players[index].keeper_id);
        for (id, index) in (Self::FIRST_KEEPER_ID..).zip(order) {
            self.players[index].keeper_id = id;
        }
    }
}

/// Все карты установки, отсортированные по названию (`MapSelector`
/// читает каталог и сортирует списки). Ошибки каталога и битых карт
/// пропускаются с логом.
pub fn list_maps(dk2_root: impl AsRef<Path>) -> Vec<MapEntry> {
    list_maps_with_flag(dk2_root, lev_flag::IS_SKIRMISH_LEVEL)
}

pub(crate) fn list_custom_mpd_maps(dk2_root: impl AsRef<Path>) -> Vec<MapEntry> {
    list_maps_with_flag(dk2_root, lev_flag::IS_MY_PET_DUNGEON_LEVEL)
}

fn list_maps_with_flag(dk2_root: impl AsRef<Path>, required_flag: u16) -> Vec<MapEntry> {
    let Ok(root) = dk2_root.as_ref().canonicalize() else {
        return Vec::new();
    };
    let directory = match resolve_real_file_name(&root, Path::new(MAPS_SUBDIR))
        .and_then(|path| path.canonicalize())
    {
        Ok(directory) if directory.starts_with(&root) => directory,
        Ok(_) => return Vec::new(),
        Err(error) => {
            log::warn!("карты: {}: {error}", root.join(MAPS_SUBDIR).display());
            return Vec::new();
        }
    };
    let entries = match std::fs::read_dir(&directory) {
        Ok(entries) => entries,
        Err(error) => {
            log::warn!("карты: {}: {error}", directory.display());
            return Vec::new();
        }
    };
    let mut maps: Vec<MapEntry> = entries
        .filter_map(|entry| entry.ok())
        .map(|entry| entry.path())
        .filter(|path| {
            path.extension()
                .is_some_and(|extension| extension.eq_ignore_ascii_case("kwd"))
        })
        .filter_map(|path| MapEntry::load(&root, path, required_flag))
        .collect();
    maps.sort_by(|a, b| compare_map_names(&a.name, &b.name));
    maps
}

fn compare_map_names(a: &str, b: &str) -> std::cmp::Ordering {
    #[cfg(windows)]
    if let Some(order) = compare_map_names_in_locale(a, b, windows::core::PCWSTR::null()) {
        return order;
    }
    // Non-Windows builds do not provide the game menu, but still give
    // callers a deterministic, case-aware fallback for catalogue queries.
    a.to_lowercase().cmp(&b.to_lowercase()).then_with(|| a.cmp(b))
}

#[cfg(windows)]
fn compare_map_names_in_locale(a: &str, b: &str, locale: windows::core::PCWSTR) -> Option<std::cmp::Ordering> {
    use std::cmp::Ordering;
    use windows::Win32::Globalization::{
        CompareStringEx, COMPARE_STRING_FLAGS, CSTR_EQUAL, CSTR_GREATER_THAN, CSTR_LESS_THAN,
    };

    if a.is_empty() || b.is_empty() {
        return Some(a.is_empty().cmp(&b.is_empty()).reverse());
    }
    let a: Vec<_> = a.encode_utf16().collect();
    let b: Vec<_> = b.encode_utf16().collect();
    // PCWSTR::null() selects LOCALE_NAME_USER_DEFAULT; explicit-length
    // string slices are valid until this synchronous comparison returns.
    let result = unsafe { CompareStringEx(locale, COMPARE_STRING_FLAGS(0), &a, &b, None, None, None) };
    match result {
        CSTR_LESS_THAN => Some(Ordering::Less),
        CSTR_EQUAL => Some(Ordering::Equal),
        CSTR_GREATER_THAN => Some(Ordering::Greater),
        _ => None,
    }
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
    values: BTreeMap<String, ProfileProperty>,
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
            // AppSettings writes ASCII with Java escapes. Accept old Rust
            // UTF-8 profiles and raw Latin-1 Java input as well.
            Ok(bytes) => String::from_utf8(bytes).unwrap_or_else(|error| {
                error.as_bytes().iter().copied().map(char::from).collect()
            }),
            Err(error) if error.kind() == io::ErrorKind::NotFound => String::new(),
            Err(error) => return Err(error),
        };
        Ok(Self {
            path,
            values: load_profile_properties(&text),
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
        self.values.get(key).map(|property| property.value.as_str())
    }

    /// Записать произвольный ключ (в файл попадёт после [`save`](Self::save)).
    pub fn set(&mut self, key: impl Into<String>, value: impl Into<String>) {
        let key = key.into();
        let kind = ProfileType::for_known_key(&key)
            .or_else(|| self.values.get(&key).map(|property| property.kind))
            .unwrap_or(ProfileType::String);
        self.values.insert(key, ProfileProperty::from_legacy(kind, value.into()));
    }

    /// Тело Java Properties: `key=value`, по одной паре на строку.
    pub fn to_properties(&self) -> String {
        let mut out = String::new();
        for (key, property) in &self.values {
            out.push_str(&escape_property(key, true));
            out.push_str(property.kind.suffix());
            out.push('=');
            out.push_str(&escape_property(&property.value, false));
            out.push('\n');
        }
        out
    }

    /// Сохранить свойства (родительский каталог создаётся при необходимости).
    pub fn save(&self) -> io::Result<()> {
        // A single invalid number makes AppSettings abort loading the whole
        // profile. Refuse migration before creating/replacing any files.
        for (key, property) in &self.values {
            if !property.valid_java_value() {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    format!("Невозможно сохранить настройку {key} в формате Java: недопустимое число"),
                ));
            }
        }
        if let Some(parent) = self.path.parent() {
            if !parent.as_os_str().is_empty() {
                fs::create_dir_all(parent)?;
            }
        }
        // Не обнулять единственный файл кампании при прерывании записи.
        use std::io::Write;
        use std::sync::atomic::{AtomicU64, Ordering};
        static SERIAL: AtomicU64 = AtomicU64::new(0);
        let tmp = self.path.with_extension(format!("{}.{}.tmp", std::process::id(),
            SERIAL.fetch_add(1, Ordering::Relaxed)));
        let mut file = fs::File::create_new(&tmp)?;
        let result = (|| {
            file.write_all(self.to_properties().as_bytes())?;
            file.sync_all()?;
            drop(file);
            fs::rename(&tmp, &self.path)
        })();
        if result.is_err() { let _ = fs::remove_file(tmp); }
        result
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
            LevelType::Secret | LevelType::CustomMpd | LevelType::Skirmish => return LevelStatus::NotCompleted,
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
            LevelType::Secret | LevelType::CustomMpd | LevelType::Skirmish => {}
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
        if level.kind != LevelType::Level || !level.variation().is_empty() {
            return None;
        }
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

    /// PlayerState.endGame records the played level + 1 for every
    /// campaign victory. The next unlocked mission is separately derived
    /// from completion flags, not from this last-win pointer.
    pub fn record_win(&mut self, level: &CampaignLevel) {
        if !level.kind.records_campaign_progress()
            || (level.kind == LevelType::Level && !(1..=LAST_LEVEL).contains(&level.level))
        {
            return;
        }
        self.increase_attempts(level);
        self.mark_completed(level);
        self.set_level_number(level.level.saturating_add(1));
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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ProfileType {
    Int,
    Float,
    Bool,
    String,
}

impl ProfileType {
    fn suffix(self) -> &'static str {
        match self {
            Self::Int => "(int)",
            Self::Float => "(float)",
            Self::Bool => "(bool)",
            Self::String => "(string)",
        }
    }

    fn split(key: &str) -> Option<(&str, Self)> {
        [Self::Int, Self::Float, Self::Bool, Self::String].into_iter()
            .find_map(|kind| key.strip_suffix(kind.suffix()).map(|key| (key, kind)))
    }

    // Unknown legacy properties have no type metadata. Keep them as strings,
    // rather than guessing that a name/code such as "001" is a number.
    fn for_known_key(key: &str) -> Option<Self> {
        Some(match key {
            "Width" | "Height" | "Samples" | "Anisotropy" | "Frequency" | "DepthBits" | "LevelNumber" => Self::Int,
            "Fullscreen" | "VSync" | "GammaCorrection" | "MusicEnabled" | "VoiceEnabled"
            | "SfxEnabled" | "MouseInvert" | "UseCursors" | "ComputerPlayer" => Self::Bool,
            "MasterVolume" | "MusicVolume" | "VoiceVolume" | "SfxVolume" | "GameSpeed"
            | "ScrollSpeed" | "MouseSensitivity" => Self::Float,
            "AudioOutputMode" => Self::String,
            _ if key.starts_with("LEVEL_ATTEMPTS") => Self::Int,
            _ if key.starts_with("LEVEL_STATUS") || key.starts_with("MPD_LEVEL_STATUS")
                || key.starts_with("SECRET_LEVEL_STATUS") => Self::String,
            _ => return None,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct ProfileProperty {
    kind: ProfileType,
    value: String,
}

impl ProfileProperty {
    fn from_legacy(kind: ProfileType, value: String) -> Self {
        let trimmed = value.trim();
        let value = match kind {
            ProfileType::Bool => matches!(
                trimmed.to_ascii_lowercase().as_str(), "true" | "on" | "1" | "yes"
            ).to_string(),
            ProfileType::Int => trimmed.to_owned(),
            ProfileType::Float => match trimmed.parse::<f32>() {
                Ok(number) if number.is_nan() => "NaN".to_owned(),
                Ok(number) if number == f32::INFINITY => "Infinity".to_owned(),
                Ok(number) if number == f32::NEG_INFINITY => "-Infinity".to_owned(),
                _ => trimmed.to_owned(),
            },
            ProfileType::String => value,
        };
        Self { kind, value }
    }

    fn valid_java_value(&self) -> bool {
        let value = self.value.trim_matches(|ch| (ch as u32) <= 0x20);
        match self.kind {
            ProfileType::Int => value.parse::<i32>().is_ok(),
            ProfileType::Float => valid_java_float(value),
            _ => true,
        }
    }
}

fn valid_java_float(value: &str) -> bool {
    let unsigned = value.strip_prefix(['+', '-']).unwrap_or(value);
    if unsigned.starts_with(['+', '-']) {
        return false;
    }
    if matches!(unsigned, "NaN" | "Infinity") {
        return true;
    }
    let unsigned = unsigned.strip_suffix(['f', 'F', 'd', 'D']).unwrap_or(unsigned);
    if let Some(hex) = unsigned.strip_prefix("0x").or_else(|| unsigned.strip_prefix("0X")) {
        // Float.parseFloat also permits hexadecimal literals in hand-edited profiles.
        let Some((mantissa, exponent)) = hex.split_once(['p', 'P']) else {
            return false;
        };
        let exponent = exponent.strip_prefix(['+', '-']).unwrap_or(exponent);
        let mut digits = 0;
        let mut dots = 0;
        for byte in mantissa.bytes() {
            if byte.is_ascii_hexdigit() {
                digits += 1;
            } else if byte == b'.' {
                dots += 1;
            } else {
                return false;
            }
        }
        digits > 0 && dots <= 1 && !exponent.is_empty()
            && exponent.bytes().all(|b| b.is_ascii_digit())
    } else {
        // Reject Rust spellings such as "inf" that Java cannot parse, but
        // accept decimals, exponent notation and optional Java type suffixes.
        unsigned.bytes().all(|b| b.is_ascii_digit() || matches!(b, b'.' | b'e' | b'E' | b'+' | b'-'))
            && unsigned.parse::<f32>().is_ok()
    }
}

fn load_profile_properties(text: &str) -> BTreeMap<String, ProfileProperty> {
    let mut values = BTreeMap::new();
    let mut legacy = Vec::new();
    for (key, value) in parse_properties(text) {
        if let Some((key, kind)) = ProfileType::split(&key) {
            values.insert(key.to_owned(), ProfileProperty { kind, value });
        } else {
            legacy.push((key, value));
        }
    }
    for (key, value) in legacy {
        // The old Rust writer could add bare replacements without removing
        // Java's typed originals. Prefer the latest Rust value.
        let kind = ProfileType::for_known_key(&key)
            .or_else(|| values.get(&key).map(|property| property.kind))
            .unwrap_or(ProfileType::String);
        values.insert(key, ProfileProperty::from_legacy(kind, value));
    }
    values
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
    let physical = text.replace("\r\n", "\n").replace('\r', "\n");
    for raw in physical.lines() {
        // Properties comments are physical lines: a terminal backslash
        // never consumes the next property, unless this is already part
        // of a continued non-comment value.
        if !continuing && raw.trim_start_matches(is_blank).starts_with(['#', '!']) {
            continue;
        }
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
    // Java Properties escapes encode UTF-16 units, including surrogate pairs.
    let mut out = Vec::with_capacity(value.len());
    let mut chars = value.encode_utf16();
    while let Some(unit) = chars.next() {
        if unit != u16::from(b'\\') {
            out.push(unit);
            continue;
        }
        match chars.next() {
            None => out.push(u16::from(b'\\')),
            Some(0x74) => out.push(u16::from(b'\t')),
            Some(0x6e) => out.push(u16::from(b'\n')),
            Some(0x72) => out.push(u16::from(b'\r')),
            Some(0x66) => out.push(0x0c),
            Some(0x75) => {
                let hex: Vec<u16> = chars.by_ref().take(4).collect();
                let decoded = (hex.len() == 4)
                    .then(|| String::from_utf16(&hex).ok())
                    .flatten()
                    .and_then(|hex| u16::from_str_radix(&hex, 16).ok());
                if let Some(decoded) = decoded {
                    out.push(decoded);
                } else {
                    out.extend([u16::from(b'\\'), u16::from(b'u')]);
                    out.extend(hex);
                }
            }
            Some(other) => out.push(other),
        }
    }
    String::from_utf16_lossy(&out)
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
            ' ' if is_key || index == 0 => out.push_str("\\ "),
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
    fn properties_comment_with_backslash_does_not_swallow_next_property() {
        let properties = parse_properties(concat!(
            " # Windows path ends with \\", "\n",
            "LevelNumber(int)=3\n",
            "foo=first\\", "\n",
            "  !second\n",
        ));
        assert_eq!(properties.get("LevelNumber(int)").map(String::as_str), Some("3"));
        assert_eq!(properties.get("foo").map(String::as_str), Some("first!second"));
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

    /// Полный цикл прогресса при победе (порт `PlayerState.endGame` и
    /// `finish_game` в `menu.rs`): попытки +1, статус COMPLETED,
    /// LEVEL_NUMBER = n + 1, следующий играбельный уровень сдвигается —
    /// всё переживает сохранение и перезагрузку properties. Поражение
    /// ничего не пишет. Отдельно — цепочка MPD: критерий разблокировки
    /// `unlockMPDMaps` — пройден предыдущий MPD-уровень.
    #[test]
    fn win_full_cycle_advances_playable_number_and_unlocks_mpd() {
        let path = temp_path("full-cycle");
        let mut progress = CampaignProgress::new(&path);

        // Поражение: ни статуса, ни попыток, ни LEVEL_NUMBER — состояние
        // остаётся исходным (в Java-эталоне ветка потери прогресс не пишет).
        assert_eq!(progress.level_number(), 0);
        assert_eq!(progress.next_playable_level(), 1);
        assert_eq!(progress.level_status(&plain_level(1)), LevelStatus::NotCompleted);
        assert_eq!(progress.level_attempts(&plain_level(1)), 0);

        // Победа над уровнем 1 — те же шаги, что в `finish_game`.
        let level = plain_level(1);
        let next_level = level.level.saturating_add(1);
        progress.increase_attempts(&level);
        progress.mark_completed(&level);
        progress.set_level_number(next_level);
        progress.save().unwrap();

        let reloaded = CampaignProgress::load(&path).unwrap();
        assert_eq!(reloaded.level_status(&level), LevelStatus::Completed);
        assert_eq!(reloaded.level_attempts(&level), 1);
        assert_eq!(reloaded.level_number(), 2);
        assert_eq!(reloaded.next_playable_level(), 2);

        // MPD: экран открывает mpdN, когда пройден MPD(N-1); сам статус
        // MPD2 при этом ещё не COMPLETED.
        let mpd = |n: u8| CampaignLevel::new(LevelType::MPD, n);
        assert_ne!(reloaded.level_status(&mpd(1)), LevelStatus::Completed);

        progress.mark_completed(&mpd(1));
        progress.save().unwrap();
        let reloaded = CampaignProgress::load(&path).unwrap();
        assert_eq!(reloaded.level_status(&mpd(1)), LevelStatus::Completed);
        assert_ne!(reloaded.level_status(&mpd(2)), LevelStatus::Completed);
        // Кампания не сдвинулась: MPD-прогресс не влияет на кампанейные ключи.
        assert_eq!(reloaded.next_playable_level(), 2);
        assert_eq!(reloaded.level_number(), 2);
    }

    #[test]
    fn win_counters_follow_java_on_replay_and_in_special_modes() {
        let mut progress = CampaignProgress::new("win-counters.properties");
        for n in 1..=4 { progress.record_win(&plain_level(n)); }
        progress.record_win(&plain_level(1));
        assert_eq!(progress.level_attempts(&plain_level(1)), 2);
        assert_eq!(progress.level_number(), 2);
        assert_eq!(progress.next_playable_level(), 5);

        let mpd = CampaignLevel::new(LevelType::MPD, 2);
        let secret = CampaignLevel::new(LevelType::Secret, 4);
        progress.record_win(&mpd);
        assert_eq!(progress.level_attempts(&mpd), 2, "same-number attempt keys are shared in Java");
        assert_eq!(progress.level_status(&mpd), LevelStatus::Completed);
        assert_eq!(progress.level_number(), 3);
        progress.record_win(&secret);
        assert_eq!(progress.level_attempts(&secret), 2);
        assert_eq!(progress.level_number(), 5);
        assert_eq!(progress.next_playable_level(), 5);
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
        assert!(text.contains("LEVEL_STATUS6a(string)=COMPLETED"));
        assert!(text.contains("LEVEL_ATTEMPTS6a(int)=3"));
        assert!(text.contains("LevelNumber(int)=7"));
        assert!(text.contains("SoundVolume(string)=0.5"), "чужие настройки сохраняются");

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
        assert!(text.contains("SECRET_LEVEL_STATUS1(string)=IN_PROGRESS"));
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

    #[test]
    fn jme_typed_profile_loads_progress_settings_and_unicode() {
        let path = temp_path("jme-profile");
        let fixture = concat!(
            "#jME3 AppSettings\n",
            "LEVEL_STATUS1(string)=COMPLETED\n",
            "LEVEL_ATTEMPTS1(int)=3\n",
            "LevelNumber(int)=2\n",
            "SECRET_LEVEL_STATUS1(string)=DISCOVERED\n",
            "GammaCorrection(bool)=true\n",
            "MusicVolume(float)=0.25\n",
            "UnrelatedInt(int)=-2147483648\n",
            "UnrelatedFloat(float)=1.0E-4\n",
            "DemoFeature(bool)=false\n",
            "CustomLabel(string)=001\n",
            "Label\\:one(string)=K\\u00F6nig\\\\DK\\n\\uD83D\\uDE00\n",
        );
        fs::write(&path, fixture).unwrap();
        let mut profile = CampaignProgress::load(&path).unwrap();
        assert_eq!(profile.level_attempts(&plain_level(1)), 3);
        assert_eq!(profile.level_number(), 2);
        assert_eq!(profile.next_playable_level(), 2);
        assert_eq!(
            profile.secret_level_status(&CampaignLevel::new(LevelType::Secret, 1)),
            SecretLevelStatus::Discovered
        );
        assert_eq!(profile.get("GammaCorrection"), Some("true"));
        assert_eq!(profile.get("MusicVolume"), Some("0.25"));
        assert_eq!(profile.get("Label:one"), Some("König\\DK\n😀"));

        profile.set("MusicVolume", "0.75");
        profile.increase_attempts(&plain_level(1));
        profile.save().unwrap();
        let serialized = fs::read_to_string(&path).unwrap();
        for property in [
            "LEVEL_ATTEMPTS1(int)=4", "MusicVolume(float)=0.75",
            "UnrelatedInt(int)=-2147483648", "UnrelatedFloat(float)=1.0E-4",
            "DemoFeature(bool)=false", "CustomLabel(string)=001",
            "Label\\:one(string)=K\\u00F6nig\\\\DK\\n\\uD83D\\uDE00",
        ] {
            assert!(serialized.lines().any(|line| line == property), "{property}");
        }
        let reloaded = CampaignProgress::load(&path).unwrap();
        assert_eq!(reloaded.values, profile.values);
        let _ = fs::remove_dir_all(path.parent().unwrap());
    }

    #[test]
    fn legacy_mixed_profile_migrates_without_discarding_typed_properties() {
        let path = temp_path("jme-migration");
        fs::write(&path, concat!(
            "Width=1280\r", "GammaCorrection=on\r\n", "MouseSensitivity=1\n",
            "LEVEL_ATTEMPTS1(int)=3\n", "LEVEL_ATTEMPTS1=4\n",
            "LEVEL_STATUS1=COMPLETED\n", "LevelNumber=2\n",
            "CustomCode=001\n", "Custom\\ key=\\ leading\n",
            "UnknownFeature(bool)=false\n", "UnknownFeature=yes\n",
        )).unwrap();
        let profile = CampaignProgress::load(&path).unwrap();
        assert_eq!(profile.level_attempts(&plain_level(1)), 4);
        assert_eq!(profile.next_playable_level(), 2);
        assert_eq!(profile.get("Custom key"), Some(" leading"));
        profile.save().unwrap();
        let serialized = fs::read_to_string(&path).unwrap();
        let properties = parse_properties(&serialized);
        assert_eq!(properties.get("Width(int)").map(String::as_str), Some("1280"));
        assert_eq!(properties.get("GammaCorrection(bool)").map(String::as_str), Some("true"));
        assert_eq!(properties.get("MouseSensitivity(float)").map(String::as_str), Some("1"));
        assert_eq!(properties.get("LEVEL_ATTEMPTS1(int)").map(String::as_str), Some("4"));
        assert_eq!(properties.get("CustomCode(string)").map(String::as_str), Some("001"));
        assert_eq!(properties.get("UnknownFeature(bool)").map(String::as_str), Some("true"));
        assert!(properties.keys().all(|key| ProfileType::split(key).is_some()));
        assert_eq!(CampaignProgress::load(&path).unwrap().values, profile.values);
        let _ = fs::remove_dir_all(path.parent().unwrap());
    }

    #[test]
    fn legacy_numeric_values_cannot_corrupt_a_java_profile() {
        let path = temp_path("jme-invalid-number");
        for fixture in [
            "LEVEL_ATTEMPTS1=2147483648\nGammaCorrection=on\n",
            "MusicVolume=not-a-float\nGammaCorrection=on\n",
        ] {
            fs::write(&path, fixture).unwrap();
            let profile = CampaignProgress::load(&path).unwrap();
            assert_eq!(profile.save().unwrap_err().kind(), io::ErrorKind::InvalidData);
            assert_eq!(fs::read_to_string(&path).unwrap(), fixture);
        }
        assert!(valid_java_float("0x1.fP-2"));
        assert!(!valid_java_float("0x1.fp"));
        assert!(valid_java_float("-1.25e-3f"));
        assert!(!valid_java_float("inf"));
        assert!(!valid_java_float("--1.25"));
        let _ = fs::remove_dir_all(path.parent().unwrap());
    }

    // Build only the section layouts already accepted by read_kwd_header;
    // no installation files, full rendering, catalogs, or mocks required.
    fn fixture_section(id: u32, header: &[u8], data: &[u8]) -> Vec<u8> {
        let mut bytes = Vec::new();
        for value in [id, 4, (20 + header.len() + data.len()) as u32, 0, (header.len() - 8) as u32] {
            bytes.extend(value.to_le_bytes());
        }
        bytes.extend_from_slice(header);
        bytes.extend_from_slice(data);
        bytes
    }

    fn write_skirmish_fixture(path: &Path, external_map: &str) {
        write_level_catalog_fixture(path, external_map, lev_flag::IS_SKIRMISH_LEVEL);
    }

    fn write_level_catalog_fixture(path: &Path, external_map: &str, flag: u16) {
        // A modern LEVEL header extends the 25,603-byte fixed part by
        // 80 bytes (player count, extended rewards/speech, UTF-16 hero name).
        const FIXED: usize = 25603 + 80;
        let mut header = vec![0; 36];
        header[0..2].copy_from_slice(&1u16.to_le_bytes());
        header[32..36].copy_from_slice(&(FIXED as u32).to_le_bytes());
        let mut body = vec![0; FIXED + 8 + 72];
        let level_name = "Split map";
        for (index, unit) in level_name.encode_utf16().enumerate() {
            body[index * 2..index * 2 + 2].copy_from_slice(&unit.to_le_bytes());
        }
        body[25484..25486].copy_from_slice(&flag.to_le_bytes());
        body[25604] = 2;
        body[FIXED..FIXED + 4].copy_from_slice(&222u32.to_le_bytes());
        body[FIXED + 4..FIXED + 8].copy_from_slice(&72u32.to_le_bytes());
        body[FIXED + 8..FIXED + 12].copy_from_slice(&MapDataType::MAP.0.to_le_bytes());
        body[FIXED + 16..FIXED + 16 + external_map.len()].copy_from_slice(external_map.as_bytes());
        fs::write(path, fixture_section(MapDataType::LEVEL.0, &header, &body)).unwrap();
    }

    fn write_map_header_fixture(path: &Path) {
        let mut header = Vec::new();
        for value in [17u32, 13, 0, 17 * 13 * 4] {
            header.extend(value.to_le_bytes());
        }
        let tiles = vec![0u8; 17 * 13 * 4];
        fs::write(path, fixture_section(MapDataType::MAP.0, &header, &tiles)).unwrap();
    }

    #[test]
    fn skirmish_catalog_loads_external_map_info_preserving_exact_case() {
        let tmp = temp_path("skirmish-split");
        let root = tmp.parent().unwrap();
        let maps = root.join("dAtA/Editor/Maps");
        fs::create_dir_all(&maps).unwrap();
        let entry_path = maps.join("MiXeD.KWD");
        write_skirmish_fixture(&entry_path, "data\\editor\\maps\\TILES.kld");
        write_map_header_fixture(&maps.join("tiles.KLD"));

        // No Effects/EffectElements, or any other shared gameplay catalogs.
        let entries = list_maps(root);
        assert_eq!(entries.len(), 1);
        let entry = &entries[0];
        assert_eq!((entry.name.as_str(), entry.player_count), ("Split map", Some(2)));
        assert_eq!((entry.width, entry.height), (17, 13));
        assert_eq!(entry.file.file_name().unwrap(), "MiXeD.KWD");
        assert_eq!(entry.file.canonicalize().unwrap(), entry_path.canonicalize().unwrap());
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn catalog_prefers_external_dimensions_without_rejecting_embedded_maps() {
        let tmp = temp_path("skirmish-both-maps");
        let root = tmp.parent().unwrap();
        let maps = root.join(MAPS_SUBDIR);
        fs::create_dir_all(&maps).unwrap();
        let map_file = maps.join("packed.kwd");
        let tiles_file = maps.join("tiles.kld");
        write_skirmish_fixture(&map_file, "Data/editor/maps/tiles.kld");
        let mut bytes = fs::read(&map_file).unwrap();
        let header: Vec<_> = [2u32, 3, 0, 24].into_iter().flat_map(u32::to_le_bytes).collect();
        bytes.extend(fixture_section(MapDataType::MAP.0, &header, &[0; 24]));
        fs::write(&map_file, bytes).unwrap();
        write_map_header_fixture(&tiles_file);
        let entries = list_maps(root);
        assert_eq!((entries[0].width, entries[0].height), (17, 13));
        fs::remove_file(tiles_file).unwrap();
        let entries = list_maps(root);
        assert_eq!((entries[0].width, entries[0].height), (2, 3));
        fs::remove_dir_all(root).unwrap();
    }

    fn write_briefing_title_fixture(dir: &Path, file_name: &str, title: &str) {
        fs::create_dir_all(dir).unwrap();
        let mut cp = b"BFMU".to_vec();
        cp.extend([127, 0, 1, 0]); // threshold = 128
        cp.extend((0..128u16).flat_map(u16::to_le_bytes));
        fs::write(dir.join("MBToUni.dat"), cp).unwrap();
        let mut str_data = b"BFST".to_vec();
        let chunk = ((title.len() as u32) << 8) | 1;
        for val in [0u32, 1, 4, chunk] {
            str_data.extend(val.to_le_bytes());
        }
        str_data.extend(title.bytes().map(|b| b + 1));
        str_data.resize(str_data.len().next_multiple_of(4) + 4, 0);
        fs::write(dir.join(file_name), str_data).unwrap();
    }

    #[test]
    fn custom_mpd_uses_a_separate_catalog_and_the_exact_map_filename() {
        let tmp = temp_path("custom-mpd-catalog");
        let root = tmp.parent().unwrap();
        let maps = root.join("Data/Editor/Maps");
        fs::create_dir_all(&maps).unwrap();
        let file = maps.join("Pet Demo.KWD");
        let tiles = "Data/Editor/Maps/tiles.kld";
        write_level_catalog_fixture(&file, tiles, lev_flag::IS_MY_PET_DUNGEON_LEVEL);
        write_skirmish_fixture(&maps.join("skirmish.kwd"), tiles);
        write_map_header_fixture(&maps.join("tiles.kld"));
        write_briefing_title_fixture(&root.join("Data/Text/Default"), "Split map_BRIEFING.str", "Localized MPD");
        let listed = list_custom_mpd_maps(root);
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].name, "Split map");
        assert_eq!(listed[0].localized_name.as_deref(), Some("Localized MPD"));
        assert_eq!(listed[0].file.canonicalize().unwrap(), file.canonicalize().unwrap());
        assert_eq!(list_maps(root).len(), 1);
        let selected = CampaignLevel::custom_mpd(listed[0].file.clone());
        assert_eq!(selected.resolve_path(root), listed[0].file);
        assert_eq!(selected.file_name(), "Pet Demo");
        let mut profile = CampaignProgress::new(&tmp);
        profile.record_win(&selected);
        assert_eq!(profile.level_number(), 0);
        assert_eq!(profile.level_attempts(&selected), 0);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn skirmish_catalog_declines_external_map_outside_installation() {
        let tmp = temp_path("skirmish-safe");
        let scratch = tmp.parent().unwrap();
        let root = scratch.join("install");
        let maps = root.join(MAPS_SUBDIR);
        fs::create_dir_all(&maps).unwrap();
        let outside = scratch.join("outside.KLD");
        write_map_header_fixture(&outside);
        write_skirmish_fixture(&maps.join("escape.kwd"), "../outside.KLD");
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(&outside, maps.join("indirect.KLD")).unwrap();
            write_skirmish_fixture(&maps.join("indirect.kwd"), "Data/editor/maps/indirect.KLD");
        }
        assert!(list_maps(root).is_empty());
        let _ = fs::remove_dir_all(scratch);
    }

    fn test_map(name: &str, players: u8) -> MapEntry {
        MapEntry {
            file: PathBuf::from(name),
            name: name.to_string(),
            localized_name: None,
            player_count: Some(players),
            width: 32,
            height: 32,
        }
    }

    #[cfg(windows)]
    #[test]
    fn skirmish_catalog_orders_localized_titles_using_locale_not_codepoints() {
        let locale = windows::core::w!("en-US");
        let mut names = ["Zulu", "Étalon", "apple"];
        names.sort_by(|a, b| compare_map_names_in_locale(a, b, locale).unwrap());
        assert_eq!(names, ["apple", "Étalon", "Zulu"]);
    }

    #[test]
    fn initial_skirmish_map_draw_can_choose_each_map() {
        assert_eq!(LocalLobby::new(Vec::new()).random_map_index(0), None);
        let maps = ["A", "B", "C"].into_iter().map(|name| test_map(name, 2)).collect();
        let mut lobby = LocalLobby::new(maps);
        assert_eq!(lobby.random_map_index(0), Some(0));
        assert_eq!(lobby.random_map_index(1), Some(1));
        assert_eq!(lobby.random_map_index(2), Some(2));
        lobby.select_map(1);
        assert_eq!(lobby.random_map_index(0), Some(0));
        assert_eq!(lobby.random_map_index(1), Some(2));
    }

    #[test]
    fn campaign_and_mpd_level_paths_use_real_case_when_available() {
        let tmp = temp_path("level-path-case");
        let root = tmp.parent().unwrap();
        let maps = root.join("data/Editor/Maps");
        fs::create_dir_all(&maps).unwrap();
        for (kind, actual) in [(LevelType::Level, "LEVEL1.KWD"), (LevelType::MPD, "mpd1.KWD")] {
            let actual = maps.join(actual);
            fs::write(&actual, b"test-map").unwrap();
            assert_eq!(
                CampaignLevel::new(kind, 1).resolve_path(root).canonicalize().unwrap(),
                actual.canonicalize().unwrap()
            );
        }
        assert_eq!(CampaignLevel::new(LevelType::Level, 2).resolve_path(root), root.join("Data/editor/maps/Level2.kwd"));
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn located_secret_rejects_named_campaign_variations() {
        for (level, secret) in [(5, 1), (7, 2), (10, 3), (13, 4)] {
            let plain = CampaignLevel::new(LevelType::Level, level);
            let variant = CampaignLevel::with_variation(LevelType::Level, level, "a");
            assert_eq!(
                CampaignProgress::located_secret_level(&plain),
                Some(CampaignLevel::new(LevelType::Secret, secret)),
            );
            assert_eq!(CampaignProgress::located_secret_level(&variant), None);
        }
    }

    #[test]
    fn skirmish_keeps_filename_and_compacts_random_map_slots() {
        let level = CampaignLevel::with_variation(LevelType::Skirmish, 0, "Alcatraz");
        assert_eq!(level.file_name(), "Alcatraz");
        assert!(CampaignProgress::located_secret_level(&CampaignLevel::new(LevelType::MPD, 5)).is_none());
        let mut lobby = LocalLobby::new(vec![test_map("A", 3), test_map("B", 2)]);
        lobby.set_map(test_map("A", 3));
        lobby.add_player(true, None);
        lobby.change_ai(1);
        assert_eq!(lobby.opponents(), "4:1,5:0");
        lobby.select_random_map();
        assert_eq!(lobby.map.as_ref().unwrap().file.as_path(), Path::new("B"));
        assert_eq!(lobby.opponents(), "4:1");
        assert_eq!(lobby.max_players, 2);
    }

    /// `LocalLobby`: человек и ИИ, сжатие слотов под карту, готовность.
    #[test]
    fn local_lobby_slots_compact_and_ready() {
        let mut lobby = LocalLobby::new(vec![test_map("A", 2), test_map("B", 1)]);
        assert_eq!(lobby.players.len(), 2);
        assert_eq!(lobby.players[0].keeper_id, 3);
        assert!(lobby.players[0].name.is_none());
        assert!(lobby.players[1].ai);

        // Карта на одного игрока: лишний ИИ убирается, Keeper id сжаты.
        lobby.set_map(test_map("B", 1));
        assert_eq!(lobby.players.len(), 1);
        assert_eq!(lobby.players[0].keeper_id, 3);

        // Готовность человека переключается; ИИ готов всегда.
        lobby.set_map(test_map("A", 2));
        lobby.add_player(true, None);
        assert!(!lobby.all_ready(), "человек ещё не готов");
        assert!(lobby.toggle_ready());
        assert!(lobby.all_ready());
        assert!(!lobby.toggle_ready());
        assert!(!lobby.all_ready());
    }

    /// `changeAI`: следующий тип по кругу; у человека тип не меняется.
    #[test]
    fn local_lobby_change_ai_cycles() {
        let mut lobby = LocalLobby::new(vec![test_map("A", 2)]);
        let ai_id = lobby.players[1].client_id;
        let human_id = lobby.players[0].client_id;
        let first = lobby.players[1].ai_type;
        lobby.change_ai(ai_id);
        assert_eq!(lobby.players[1].ai_type, first.next());
        lobby.change_ai(human_id);
        assert_eq!(lobby.players[0].ai_type, AiType::default());
        assert_eq!(AiType::Paranoid.next(), AiType::MasterKeeper);
    }
}
