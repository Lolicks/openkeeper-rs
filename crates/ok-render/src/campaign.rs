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

use ok_assets::kwd::KwdFile;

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

/// Одна карта каталога `Data/editor/maps` для лобби (`MapSelector`):
/// имя файла без расширения, название уровня, число игроков и размер карты.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MapEntry {
    pub file: String,
    pub name: String,
    pub player_count: Option<u8>,
    pub width: u32,
    pub height: u32,
}

impl MapEntry {
    /// Прочитать заголовок карты (`KwdFile.loadInfo` в Java): только
    /// уровень и карта, без прочих каталогов.
    fn load(path: &Path) -> Option<Self> {
        let kwd = KwdFile::load(path).ok()?;
        let level = kwd.level.as_ref()?;
        let map = kwd.map.as_ref()?;
        Some(Self {
            file: path.file_stem()?.to_string_lossy().into_owned(),
            name: if level.name.is_empty() {
                path.file_stem()?.to_string_lossy().into_owned()
            } else {
                level.name.clone()
            },
            player_count: level.player_count,
            width: map.width,
            height: map.height,
        })
    }

    /// Полный путь карты в установке.
    pub fn resolve_path(&self, dk2_root: impl AsRef<Path>) -> PathBuf {
        dk2_root
            .as_ref()
            .join(MAPS_SUBDIR)
            .join(format!("{}.kwd", self.file))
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
    }

    /// `setMap(IKwdMap)`: карта и число слотов из её заголовка; лишние
    /// ИИ убираются (`LobbyUtils.compactPlayers`), Keeper id сжимаются.
    pub fn set_map(&mut self, map: MapEntry) {
        self.max_players = usize::from(map.player_count.unwrap_or(1)).max(1);
        self.map = Some(map);
        self.compact_players();
    }

    /// Даже случайная карта выбирается из списка (`selectRandomMap`).
    pub fn select_random_map(&mut self) {
        if self.maps.is_empty() {
            self.map = None;
            return;
        }
        if self.maps.len() == 1 {
            self.map = self.maps.first().cloned();
            return;
        }
        // `FastMath.nextRandomInt` в Java: любой слот, кроме текущего.
        let start = self
            .map
            .as_ref()
            .and_then(|map| self.maps.iter().position(|candidate| candidate == map))
            .unwrap_or(0);
        let next = (start + 1) % self.maps.len();
        self.map = self.maps.get(next).cloned();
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
    let directory = dk2_root.as_ref().join(MAPS_SUBDIR);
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
        .filter_map(|path| MapEntry::load(&path))
        .collect();
    maps.sort_by(|a, b| a.name.cmp(&b.name));
    maps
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
        let key = Self::secret_status_key(level);
        // Existing profiles can contain both variants. Never let a stale
        // alias hide a known secret or downgrade IN_PROGRESS.
        let legacy = self.get(&key).and_then(SecretLevelStatus::parse);
        let typed = self.get(&format!("{key}(string)")).and_then(SecretLevelStatus::parse);
        match (legacy, typed) {
            (Some(SecretLevelStatus::InProgress), _) | (_, Some(SecretLevelStatus::InProgress)) => {
                SecretLevelStatus::InProgress
            }
            (Some(SecretLevelStatus::Discovered), _) | (_, Some(SecretLevelStatus::Discovered)) => {
                SecretLevelStatus::Discovered
            }
            _ => SecretLevelStatus::NotDiscovered,
        }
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
            let key = Self::secret_status_key(level);
            // Write only the Java-typed key. Retire this key's legacy
            // Rust alias so it cannot shadow the new status.
            self.values.remove(&key);
            self.set(format!("{key}(string)"), status.as_str());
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
                    .and_then(|unit| decode_property_code_unit(unit, &mut chars))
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

fn decode_property_code_unit(unit: u32, chars: &mut std::str::Chars<'_>) -> Option<char> {
    if !(0xd800..=0xdbff).contains(&unit) {
        return char::from_u32(unit);
    }

    // Java Properties writes supplementary scalar values as two UTF-16
    // escapes. Consume the next escape only if it completes this pair.
    let mut rest = chars.clone();
    if rest.next() != Some('\\') || rest.next() != Some('u') {
        return None;
    }
    let low = (0..4).try_fold(0, |unit, _| {
        rest.next()?.to_digit(16).map(|digit| unit * 16 + digit)
    })?;
    if !(0xdc00..=0xdfff).contains(&low) {
        return None;
    }
    let decoded = char::decode_utf16([unit as u16, low as u16]).next()?.ok()?;
    *chars = rest;
    Some(decoded)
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

    // ASCII physical bytes exactly shared with the pinned Java reader probe.
    const ESCAPED_SURROGATE_FIXTURE: &str = r"Label\:\=\uD83D\uDE80(string)=prefix\uD83D\uDE80-tail
Casing(string)=\ud83d\udE80
Bounds(string)=\uD800\uDC00+\uDBFF\uDFFF
Two(string)=\uD83D\uDE80\uD834\uDD1E\u0041
Continue(string)=\uD83D\
    \uDE80
Literal(string)=\\uD83D\\uDE80
Dup\uD83D\uDE80(string)=old
Dup\ud83d\ude80(string)=last
B\u0041se(string)=old
BAse(string)=new
Calm\:\=Key(string)=\u00E9\=done\:
";

    #[test]
    fn reads_well_formed_java_escaped_surrogate_pairs() {
        let expected = [
            ("Label:=🚀(string)", "prefix🚀-tail"),
            ("Casing(string)", "🚀"),
            ("Bounds(string)", "\u{10000}+\u{10ffff}"),
            ("Two(string)", "🚀𝄞A"),
            ("Continue(string)", "🚀"),
            ("Literal(string)", r"\uD83D\uDE80"),
            ("Dup🚀(string)", "last"),
            ("BAse(string)", "new"),
            ("Calm:=Key(string)", "é=done:"),
        ];
        let mut defects = Vec::new();
        for (name, bytes) in [
            ("surrogate-lf", ESCAPED_SURROGATE_FIXTURE.to_owned()),
            ("surrogate-crlf", ESCAPED_SURROGATE_FIXTURE.replace('\n', "\r\n")),
        ] {
            let path = temp_path(name);
            fs::write(&path, &bytes).unwrap();
            let loaded = CampaignProgress::load(&path).unwrap();
            for (key, value) in expected {
                if loaded.get(key) != Some(value) {
                    defects.push(format!("{name}: for {key:?}, expected {value:?}, found {:?}", loaded.get(key)));
                }
            }
            if loaded.values.len() != expected.len() {
                defects.push(format!("{name}: expected {} decoded entries, got {}", expected.len(), loaded.values.len()));
            }
            assert_eq!(fs::read(&path).unwrap(), bytes.as_bytes(), "{name}: read is non-mutating");
        }
        assert!(defects.is_empty(), "{}", defects.join("\n"));
    }

    #[test]
    fn broken_or_literal_surrogates_keep_existing_read_behavior() {
        for (encoded, expected) in [
            (r"\uD83D", r"\uD83D"),
            (r"\uDE80", r"\uDE80"),
            (r"\uDE80\uD83D", r"\uDE80\uD83D"),
            (r"\uD83D\u0041", r"\uD83DA"),
            (r"\uD83D\uDeZX", r"\uD83D\uDeZX"),
            (r"\uD83D\\uDE80", r"\uD83D\uDE80"),
            (r"\\uD83D\\uDE80", r"\uD83D\uDE80"),
            (r"\uD83D-x\uDE80", r"\uD83D-x\uDE80"),
        ] {
            assert_eq!(unescape_property(encoded), expected, "{encoded}");
        }
    }


    #[test]
    fn rust_utf8_and_escaped_spelling_share_a_key_without_mixing_typed_and_bare() {
        let bare = "Owner🚀=bare\n";
        let raw = "Owner🚀(string)=raw\n";
        let escaped = r"Owner\uD83D\uDE80(string)=escaped";
        let mut defects = Vec::new();
        for (name, input, expected) in [
            ("escaped-last", format!("{bare}{raw}{escaped}\n"), "escaped"),
            ("raw-last", format!("{bare}{escaped}\n{raw}"), "raw"),
        ] {
            // Rust deliberately reads raw UTF-8. The shared Java byte
            // fixture is ASCII, not a claim that Java InputStream uses UTF-8.
            let path = temp_path(name);
            fs::write(&path, input).unwrap();
            let loaded = CampaignProgress::load(&path).unwrap();
            assert_eq!(loaded.get("Owner🚀"), Some("bare"));
            let actual = loaded.get("Owner🚀(string)");
            if actual != Some(expected) || loaded.values.len() != 2 {
                defects.push(format!("{name}: expected {expected:?} and two keys, got {actual:?} in {:?}", loaded.values));
            }
        }

        let path = temp_path("surrogate-existing-writer");
        let mut written = CampaignProgress::new(&path);
        written.set("Owner🚀(string)", "Ghost👻");
        let unchanged_encoder = written.to_properties();
        assert_eq!(unchanged_encoder, "Owner\\uD83D\\uDE80(string)=Ghost\\uD83D\\uDC7B\n");
        fs::write(&path, &unchanged_encoder).unwrap();
        let reloaded = CampaignProgress::load(&path).unwrap();
        if reloaded.get("Owner🚀(string)") != Some("Ghost👻") {
            defects.push(format!("existing writer emitted legal escapes but reader found {:?}", reloaded.values));
        }
        assert!(defects.is_empty(), "{}", defects.join("\n"));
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

        progress.set("SECRET_LEVEL_STATUS1", "NOT_DISCOVED");
        progress.set_secret_level_status(&secret, SecretLevelStatus::Discovered);
        assert_eq!(progress.get("SECRET_LEVEL_STATUS1"), None);
        assert_eq!(progress.get("SECRET_LEVEL_STATUS1(string)"), Some("DISCOVERED"));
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
        assert_eq!(loaded.get("SECRET_LEVEL_STATUS1(string)"), Some("IN_PROGRESS"));
        let _ = fs::remove_dir_all(path.parent().unwrap());
    }

    fn test_map(name: &str, players: u8) -> MapEntry {
        MapEntry {
            file: name.to_string(),
            name: name.to_string(),
            player_count: Some(players),
            width: 32,
            height: 32,
        }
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
