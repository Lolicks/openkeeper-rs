//! Порт `toniarts.openkeeper.tools.convert.map.KwdFile` (Java → Rust), часть 1:
//! заголовки секций KWD/KLD, секция LEVEL (`*.kwd`) и MAP (`*Map.kld`).
//!
//! Формат: little-endian, файл = последовательность секций; у каждой секции
//! заголовок переменной длины + `checkTwo` + `dataSize` + данные.
//!
//! Оригинал: Copyright (C) 2014-2015 OpenKeeper, GPL-3.0-or-later.

use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

use log::warn;
use thiserror::Error;

use crate::bytes::{java_trim, ByteReader};

pub mod art;
pub mod catalog;
pub mod catalog2;
pub mod creatures;
mod misc_type;
pub mod terrain;
pub mod things;
pub mod triggers;
pub mod variables;

#[derive(Error, Debug)]
pub enum KwdError {
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
    #[error("unexpected end of KWD data at offset {0}")]
    Eof(usize),
    #[error("Level reader is corrupted (checkThree = {0}, expected 222)")]
    LevelCorrupted(u32),
    #[error("{0}")]
    Other(String),
}

impl From<crate::bytes::UnexpectedEof> for KwdError {
    fn from(e: crate::bytes::UnexpectedEof) -> Self {
        KwdError::Eof(e.offset)
    }
}

/// Порт `KwdFile.checkOffset(KwdHeader, IResourceChunkReader, long)`.
///
/// После чтения записи проверяет смещение и при расхождении предупреждает
/// и перескакивает на ожидаемую позицию (itemSize считается как
/// `(size - headerSize) / itemCount`).
pub(crate) fn check_offset(
    header: &KwdHeader,
    r: &mut ByteReader,
    offset: usize,
) -> Result<(), KwdError> {
    let expected = offset + header.item_size() as usize;
    if r.position() != expected {
        warn!(
            "Record size differs from expected! Buffer offset is {} and should be {}!",
            r.position(),
            expected
        );
        r.set_position(expected)?;
    }
    Ok(())
}

/// Порт `MapDataTypeEnum`. Идентификаторы секций KWD.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct MapDataType(pub u32);

impl MapDataType {
    pub const GLOBALS: MapDataType = MapDataType(0);
    pub const MAP: MapDataType = MapDataType(100);
    pub const TERRAIN: MapDataType = MapDataType(110);
    pub const ROOMS: MapDataType = MapDataType(120);
    pub const TRAPS: MapDataType = MapDataType(130);
    pub const DOORS: MapDataType = MapDataType(140);
    pub const KEEPER_SPELLS: MapDataType = MapDataType(150);
    pub const CREATURE_SPELLS: MapDataType = MapDataType(160);
    pub const CREATURES: MapDataType = MapDataType(170);
    pub const PLAYERS: MapDataType = MapDataType(180);
    pub const THINGS: MapDataType = MapDataType(190);
    pub const TRIGGERS: MapDataType = MapDataType(210);
    pub const LEVEL: MapDataType = MapDataType(220);
    pub const VARIABLES: MapDataType = MapDataType(230);
    pub const OBJECTS: MapDataType = MapDataType(240);
    pub const EFFECT_ELEMENTS: MapDataType = MapDataType(250);
    pub const SHOTS: MapDataType = MapDataType(260);
    pub const EFFECTS: MapDataType = MapDataType(270);

    pub fn name(&self) -> &'static str {
        match *self {
            Self::GLOBALS => "GLOBALS",
            Self::MAP => "MAP",
            Self::TERRAIN => "TERRAIN",
            Self::ROOMS => "ROOMS",
            Self::TRAPS => "TRAPS",
            Self::DOORS => "DOORS",
            Self::KEEPER_SPELLS => "KEEPER_SPELLS",
            Self::CREATURE_SPELLS => "CREATURE_SPELLS",
            Self::CREATURES => "CREATURES",
            Self::PLAYERS => "PLAYERS",
            Self::THINGS => "THINGS",
            Self::TRIGGERS => "TRIGGERS",
            Self::LEVEL => "LEVEL",
            Self::VARIABLES => "VARIABLES",
            Self::OBJECTS => "OBJECTS",
            Self::EFFECT_ELEMENTS => "EFFECT_ELEMENTS",
            Self::SHOTS => "SHOTS",
            Self::EFFECTS => "EFFECTS",
            _ => "UNKNOWN",
        }
    }
}

/// Порт `ResourceChunkReader.readTimestamp()`.
///
/// Порядок байтов в файле: год (u16), день (u8), месяц (u8), 2 пропуска,
/// час, минута, секунда (u8), 1 пропуск. `year == 0` — нулевая метка.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Timestamp {
    pub year: u16,
    pub month: u8,
    pub day: u8,
    pub hour: u8,
    pub minute: u8,
    pub second: u8,
}

/// Порт внутреннего класса `KwdFile.KwdHeader`.
#[derive(Debug, Clone)]
pub struct KwdHeader {
    pub id: MapDataType,
    /// Общий размер секции (позиция "union" в заголовке).
    pub size: u64,
    pub header_size: u32,
    pub check_one: u32,
    pub item_count: u32,
    pub width: u32,
    pub height: u32,
    pub unknown: u32,
    pub date_created: Option<Timestamp>,
    pub date_modified: Option<Timestamp>,
    pub check_two: u32,
    pub data_size: u32,
}

impl KwdHeader {
    /// Порт `KwdFile.KwdHeader.getItemSize()`.
    ///
    /// Предупреждение: применимо не ко всем секциям.
    pub fn item_size(&self) -> u64 {
        (self.size - self.header_size as u64) / self.item_count.max(1) as u64
    }
}

fn read_timestamp(r: &mut ByteReader) -> Result<Option<Timestamp>, KwdError> {
    let year = r.read_u16()?;
    let day_of_month = r.read_u8()?;
    let month = r.read_u8()?;
    r.skip(2)?;
    let hour = r.read_u8()?;
    let minute = r.read_u8()?;
    let second = r.read_u8()?;
    r.skip(1)?;
    if year == 0 {
        return Ok(None);
    }
    Ok(Some(Timestamp {
        year,
        month,
        day: day_of_month,
        hour,
        minute,
        second,
    }))
}

/// Порт `KwdFile.readKwdHeader(ISeekableResourceReader)`.
pub fn read_kwd_header(r: &mut ByteReader) -> Result<KwdHeader, KwdError> {    let start_offset = r.position();
    let mut header_size = 28u32;

    let mut header = KwdHeader {
        id: MapDataType(r.read_u32()?),
        size: 0,
        header_size,
        check_one: 0,
        item_count: 0,
        width: 0,
        height: 0,
        unknown: 0,
        date_created: None,
        date_modified: None,
        check_two: 0,
        data_size: 0,
    };

    // Размер индикатора размера (обычно 4), затем сам размер секции
    let size_indicator = r.read_u32()?;
    if size_indicator == 2 {
        header.size = r.read_u16()? as u64;
        header_size -= 2;
    } else if size_indicator == 4 {
        header.size = r.read_u32()? as u64;
    } else {
        // Java делает readChunk(size) и оставляет 0 — повторяем поведение
        r.skip(size_indicator as usize)?;
    }

    header.check_one = r.read_u32()?;
    let header_end_offset = r.read_u32()?;

    // Полезная нагрузка заголовка (состав и размер зависят от типа секции)
    let payload_size = header_end_offset as i64
        - ((r.position() - start_offset) as i64 - header_size as i64);
    let payload = r.read_bytes(payload_size.max(0) as usize)?;
    header.header_size = header_size + payload.len() as u32 - 8; // минус check & data size
    let mut p = ByteReader::new(payload);

    match header.id {
        MapDataType::MAP => {
            header.width = p.read_u32()?;
            header.height = p.read_u32()?;
        }
        MapDataType::TRIGGERS => {
            header.item_count = p.read_u32()?.saturating_add(p.read_u32()?);
            header.unknown = p.read_u32()?;
            header.date_created = read_timestamp(&mut p)?;
            header.date_modified = read_timestamp(&mut p)?;
        }
        MapDataType::LEVEL => {
            header.item_count = p.read_u16()? as u32;
            header.height = p.read_u16()? as u32;
            header.unknown = p.read_u32()?;
            header.date_created = read_timestamp(&mut p)?;
            header.date_modified = read_timestamp(&mut p)?;
        }
        _ => {
            header.item_count = p.read_u32()?;
            header.unknown = p.read_u32()?;
            header.date_created = read_timestamp(&mut p)?;
            header.date_modified = read_timestamp(&mut p)?;
        }
    }

    // checkTwo и dataSize — последние 8 байтов payload-чанка
    // (в Java читаются из `reader`, то есть из чанка заголовка)
    header.check_two = p.read_u32()?;
    header.data_size = p.read_u32()?;

    Ok(header)
}

/// Порт `FilePath`.
#[derive(Debug, Clone)]
pub struct FilePath {
    pub id: MapDataType,
    pub unknown2: i32,
    pub path: String,
}

/// Java `FilePath.equals`/`hashCode` учитывают только `id`: из-за этого
/// дефолтный путь не добавляется, если тип уже есть с другим путём.
impl PartialEq for FilePath {
    fn eq(&self, other: &Self) -> bool {
        self.id == other.id
    }
}

impl Eq for FilePath {}

/// Порт `LevelReward` (сырое значение; имена вариантов добавятся вместе
/// с игровыми системами).
pub type LevelReward = u8;

/// Порт `GameLevel`: секция LEVEL файла `*.kwd`.
#[derive(Debug, Clone, Default)]
pub struct LevelInfo {
    pub name: String,
    pub description: String,
    pub author: String,
    pub email: String,
    pub information: String,
    pub trigger_id: u16,
    pub ticks_per_sec: u16,
    pub x01184: Vec<u8>,
    pub messages: Vec<String>,
    pub lvl_flags: u16,
    pub sound_category: String,
    pub talisman_pieces: u8,
    pub reward_prev: Vec<LevelReward>,
    pub reward_next: Vec<LevelReward>,
    pub soundtrack: u8,
    pub text_table_id: u8,
    pub text_title_id: u16,
    pub text_plot_id: u16,
    pub text_debrief_id: u16,
    pub text_objectv_id: u16,
    pub x063c3: u16,
    pub text_subobjctv_id1: u16,
    pub text_subobjctv_id2: u16,
    pub text_subobjctv_id3: u16,
    pub speclvl_idx: u16,
    pub introduction_override_text_ids: Vec<(u16, u16)>,
    pub terrain_path: String,
    pub one_shot_horny_lev: Option<u8>,
    pub player_count: Option<u8>,
    pub speech_horny_id: Option<u16>,
    pub speech_prelvl_id: Option<u16>,
    pub speech_postlvl_win: Option<u16>,
    pub speech_postlvl_lost: Option<u16>,
    pub speech_postlvl_news: Option<u16>,
    pub speech_prelvl_genr: Option<u16>,
    pub hero_name: Option<String>,
    pub paths: Vec<FilePath>,
    pub unknown: Vec<u32>,
}

/// `HEADER_SIZE` из оригинала: порог «современного» формата LEVEL.
const HEADER_SIZE: u32 = 25603;

/// `GameLevel.LevelReward` — известные значения Java-перечисления.
/// Java `parseEnum` даёт `null` для остальных, а `addRewardPrev/Next`
/// отбрасывают `null` и `NONE`.
const LEVEL_REWARDS: [u8; 37] = [
    1, 2, 3, 4, 5, 6, 7, 8, 12, 14, 15, 16, 17, 18, 19, 20, 21, 24, 25, 26, 27, 29, 30, 32,
    33, 35, 36, 39, 41, 42, 43, 44, 47, 48, 49, 50, 51,
];

fn push_reward(list: &mut Vec<LevelReward>, value: u8) {
    if LEVEL_REWARDS.contains(&value) {
        list.push(value);
    }
}

/// Порт `KwdFile.readMapInfo(KwdHeader, IResourceReader)`.
fn read_level(header: &KwdHeader, r: &mut ByteReader) -> Result<LevelInfo, KwdError> {
    let mut level = LevelInfo::default();

    // Java читает chunk(dataSize + 8): фиксированные поля + checkThree + contentSize
    let fixed = r.read_bytes(header.data_size as usize + 8)?;

    let mut f = ByteReader::new(fixed);
    let utf16 = |r: &mut ByteReader, chars: usize| -> Result<String, KwdError> {
        let bytes = r.read_bytes(chars * 2)?;
        // Java: UTF_16LE. Суррогатная пара должна дать один символ, поэтому
        // декодируем как последовательность code unit, а не по одному.
        let units: Vec<u16> = bytes
            .chunks_exact(2)
            .map(|pair| u16::from_le_bytes([pair[0], pair[1]]))
            .collect();
        Ok(String::from_utf16_lossy(&units))
    };

    let mut name = java_trim(&utf16(&mut f, 64)?).to_string();
    if name.to_lowercase().ends_with(".kwd") {
        name.truncate(name.len() - 4);
    }
    level.name = name;
    level.description = java_trim(&utf16(&mut f, 1024)?).to_string();
    level.author = java_trim(&utf16(&mut f, 64)?).to_string();
    level.email = java_trim(&utf16(&mut f, 64)?).to_string();
    level.information = java_trim(&utf16(&mut f, 1024)?).to_string();

    level.trigger_id = f.read_u16()?;
    level.ticks_per_sec = f.read_u16()?;
    level.x01184 = f.read_bytes(520)?.to_vec();
    // Сообщения: только непустые, как в оригинале
    for _ in 0..512 {
        let message = utf16(&mut f, 20)?;
        let message = java_trim(&message);
        if !message.is_empty() {
            level.messages.push(message.to_string());
        }
    }

    level.lvl_flags = f.read_u16()?;
    level.sound_category = java_trim(&f.read_string(32)?).to_string();
    level.talisman_pieces = f.read_u8()?;

    for _ in 0..4 {
        push_reward(&mut level.reward_prev, f.read_u8()?);
    }
    for _ in 0..4 {
        push_reward(&mut level.reward_next, f.read_u8()?);
    }

    level.soundtrack = f.read_u8()?;
    level.text_table_id = f.read_u8()?;
    level.text_title_id = f.read_u16()?;
    level.text_plot_id = f.read_u16()?;
    level.text_debrief_id = f.read_u16()?;
    level.text_objectv_id = f.read_u16()?;
    level.x063c3 = f.read_u16()?;
    level.text_subobjctv_id1 = f.read_u16()?;
    level.text_subobjctv_id2 = f.read_u16()?;
    level.text_subobjctv_id3 = f.read_u16()?;
    level.speclvl_idx = f.read_u16()?;

    // Переопределения текстов введения: 8 пар (объект > 0 — валидный id существа)
    let objects = f.read_bytes(8)?.to_vec();
    let ids = {
        let mut ids = Vec::with_capacity(8);
        for _ in 0..8 {
            ids.push(f.read_u16()?);
        }
        ids
    };
    for (obj, id) in objects.into_iter().zip(ids) {
        if obj > 0 {
            level.introduction_override_text_ids.push((obj as u16, id));
        }
    }

    level.terrain_path = java_trim(&f.read_string(32)?).to_string();

    // У очень старых читателей данных меньше (например FrontEnd3DLevel)
    if header.data_size > HEADER_SIZE {
        level.one_shot_horny_lev = Some(f.read_u8()?);
        level.player_count = Some(f.read_u8()?);
        push_reward(&mut level.reward_prev, f.read_u8()?);
        push_reward(&mut level.reward_next, f.read_u8()?);
        level.speech_horny_id = Some(f.read_u16()?);
        level.speech_prelvl_id = Some(f.read_u16()?);
        level.speech_postlvl_win = Some(f.read_u16()?);
        level.speech_postlvl_lost = Some(f.read_u16()?);
        level.speech_postlvl_news = Some(f.read_u16()?);
        level.speech_prelvl_genr = Some(f.read_u16()?);
        level.hero_name = Some(java_trim(&utf16(&mut f, 32)?).to_string());
    }

    let check_three = f.read_u32()?;
    if check_three != 222 {
        return Err(KwdError::LevelCorrupted(check_three));
    }
    let content_size = f.read_u32()?;

    // Пути к каталогам и unknown-массив
    let content = r.read_bytes(content_size as usize)?;
    let mut c = ByteReader::new(content);
    let mut custom_overrides = false;
    for _ in 0..header.item_count {
        let id = MapDataType(c.read_u32()?);
        let unknown2 = c.read_i32()?;
        let path = java_trim(&c.read_string(64)?).to_string();

        // Пути относительные, расширение может отсутствовать (считаем .kwd)
        let path = path.replace('\\', "/");
        let path = if path.len() >= 4 && &path[path.len() - 4..path.len() - 3] != "." {
            format!("{path}.kwd")
        } else if path.len() < 4 {
            format!("{path}.kwd")
        } else {
            path
        };

        if id == MapDataType::GLOBALS {
            custom_overrides = true;
            log::info!("The map uses custom overrides!");
        }

        level.paths.push(FilePath { id, unknown2, path });
    }
    level.paths.shrink_to_fit();

    // Обычные карты не ссылаются на effects/effect elements — добавляем сами
    if !custom_overrides {
        let effects = FilePath {
            id: MapDataType::EFFECTS,
            unknown2: 0,
            path: "Data/editor/Effects.kwd".to_string(),
        };
        if !level.paths.contains(&effects) {
            level.paths.push(effects);
        }
        let effect_elements = FilePath {
            id: MapDataType::EFFECT_ELEMENTS,
            unknown2: 0,
            path: "Data/editor/EffectElements.kwd".to_string(),
        };
        if !level.paths.contains(&effect_elements) {
            level.paths.push(effect_elements);
        }
    }

    for _ in 0..header.height {
        level.unknown.push(c.read_u32()?);
    }

    Ok(level)
}

/// Порт `Tile.BridgeTerrainType`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BridgeTerrainType {
    None,
    Water,
    Lava,
    Unknown(u8),
}

impl BridgeTerrainType {
    fn from_raw(raw: u8) -> Self {
        match raw {
            0 => BridgeTerrainType::None,
            1 => BridgeTerrainType::Water,
            2 => BridgeTerrainType::Lava,
            other => BridgeTerrainType::Unknown(other),
        }
    }
}

/// Порт `Tile`: тайл карты.
#[derive(Debug, Clone, Copy)]
pub struct Tile {
    /// Поиск в Terrain.kwd по id.
    pub terrain_id: u8,
    /// Поиск в Players.kld по id.
    pub player_id: u8,
    /// Только бит '2' интерпретируется: мост на лаве; '1' — мост на воде.
    pub bridge: BridgeTerrainType,
    pub unknown: u8,
}

/// Порт `GameMap`: сетка тайлов карты.
#[derive(Debug, Clone)]
pub struct GameMap {
    pub width: u32,
    pub height: u32,
    pub tiles: Vec<Tile>,
}

impl GameMap {
    pub fn tile(&self, x: u32, y: u32) -> Option<&Tile> {
        if x >= self.width || y >= self.height {
            return None;
        }
        Some(&self.tiles[(y * self.width + x) as usize])
    }
}

/// Порт `KwdFile` (этап 2): уровень, карта, каталог terrain.
///
/// Остальные каталоги (rooms, creatures, …) добавляются в следующих этапах.
#[derive(Debug, Default)]
pub struct KwdFile {
    pub level: Option<LevelInfo>,
    pub map: Option<GameMap>,
    /// Порт `KwdFile.terrainTiles`: каталог Terrain.kwd по terrain id.
    pub terrain_tiles: Option<BTreeMap<u8, terrain::Terrain>>,
    /// Порт `GameMap.water`: первый встреченный в файле terrain с флагом
    /// `WATER` (не «минимальный id», как при поиске по BTreeMap).
    pub water_terrain_id: Option<u8>,
    /// Порт `GameMap.lava`, аналогично.
    pub lava_terrain_id: Option<u8>,
    /// Порт `KwdFile.rooms` по room id.
    pub rooms: Option<BTreeMap<u8, catalog::Room>>,
    /// Порт `KwdFile.roomsByTerrainId`: те же комнаты по terrain id.
    pub rooms_by_terrain_id: Option<BTreeMap<u8, catalog::Room>>,
    /// Порт `KwdFile.objects` по object id.
    pub objects: Option<BTreeMap<u8, catalog::GameObject>>,
    /// Порт `KwdFile.players` по player id.
    pub players: Option<BTreeMap<u8, catalog::Player>>,
    /// Порт `KwdFile.creatures` по creature id (+ imp/dwarf определяются по флагам).
    pub creatures: Option<BTreeMap<u8, creatures::Creature>>,
    /// Первый злой рабочий в порядке чтения каталога (`KwdFile.getImp`).
    pub imp_id: Option<u8>,
    /// Порт `KwdFile.thingsByType`: все вещи карты в порядке следования.
    pub things: Option<Vec<things::Thing>>,
    /// Порт `KwdFile.triggers`: триггеры уровня (условия и действия).
    pub triggers: Option<Vec<triggers::Trigger>>,
    /// Порт `KwdFile.shots` по shot id.
    pub shots: Option<BTreeMap<u8, catalog2::Shot>>,
    /// Порт `KwdFile.doors` по door id.
    pub doors: Option<BTreeMap<u8, catalog2::Door>>,
    /// Порт `KwdFile.traps` по trap id.
    pub traps: Option<BTreeMap<u8, catalog2::Trap>>,
    /// Порт `KwdFile.creatureSpells` по creature spell id.
    pub creature_spells: Option<BTreeMap<u8, catalog2::CreatureSpell>>,
    /// Порт `KwdFile.effectElements` по id.
    pub effect_elements: Option<BTreeMap<u16, catalog2::EffectElement>>,
    /// Порт `KwdFile.effects` по id.
    pub effects: Option<BTreeMap<u16, catalog2::Effect>>,
    /// Порт `KwdFile.keeperSpells` по id.
    pub keeper_spells: Option<BTreeMap<u8, catalog2::KeeperSpell>>,
    /// Порт переменных (GlobalVariables + файл карты сливаются).
    pub vars: variables::Variables,
}

impl KwdFile {
    /// Порт `KwdFile.load(String basePath, Path file)`: читает файл и все его
    /// секции. Файлы каталогов (Terrain.kwd и т.п.) читаются той же функцией.
    pub fn load(path: impl AsRef<Path>) -> Result<Self, KwdError> {
        let data = fs::read(path.as_ref())?;
        let mut r = ByteReader::new(&data);
        let mut kwd = KwdFile::default();
        kwd.read_file_contents(&mut r)?;
        Ok(kwd)
    }

    /// Порт `KwdFile.load()`: читает все каталоги по путям из LEVEL
    /// (сначала MAP, затем остальные в порядке следования путей).
    ///
    /// `base_path` — корень установки DK2 (порт `basePath`).
    pub fn load_level_set(&mut self, base_path: &Path) -> Result<(), KwdError> {
        let paths: Vec<FilePath> = self
            .level
            .as_ref()
            .ok_or_else(|| KwdError::Other("No LEVEL section loaded".into()))?
            .paths
            .clone();

        // Сначала данные карты (нужны для setWater/setLava при чтении terrain)
        for path in &paths {
            if path.id == MapDataType::MAP {
                self.load_file(&base_path.join(&path.path))?;
                break;
            }
        }
        // Затем все остальные каталоги по порядку
        for path in &paths {
            if path.id != MapDataType::MAP {
                self.load_file(&base_path.join(&path.path))?;
            }
        }
        Ok(())
    }

    /// Читает один файл и вливает его секции в этот KwdFile.
    pub fn load_file(&mut self, path: impl AsRef<Path>) -> Result<(), KwdError> {
        let data = fs::read(path.as_ref())?;
        let mut r = ByteReader::new(&data);
        self.read_file_contents(&mut r)
    }

    pub fn imp(&self) -> Option<&creatures::Creature> {
        let definitions = self.creatures.as_ref()?;
        self.imp_id.and_then(|id| definitions.get(&id)).or_else(|| {
            definitions.values().find(|def| {
                def.has_flag(creatures::creature_flag::IS_WORKER)
                    && def.has_flag(creatures::creature_flag::IS_EVIL)
            })
        })
    }

    /// Порт `KwdFile.readFileContents(ISeekableResourceReader)`.
    fn read_file_contents(&mut self, r: &mut ByteReader) -> Result<(), KwdError> {
        while r.remaining() > 0 {
            let header = read_kwd_header(r)?;
            match header.id {
                MapDataType::LEVEL => {
                    if self.level.is_some() {
                        warn!("Overrides level!");
                    }
                    self.level = Some(read_level(&header, r)?);
                }
                MapDataType::MAP => {
                    if self.map.is_some() {
                        warn!("Overrides map!");
                    }
                    self.map = Some(read_map(&header, r)?);
                }
                MapDataType::TERRAIN => {
                    if self.terrain_tiles.is_some() {
                        warn!("Overrides terrain!");
                    }
                    let terrains = terrain::read_terrain(&header, r)?;
                    let map = self.terrain_tiles.get_or_insert_with(BTreeMap::new);
                    // Порт: вторая секция переопределяет отдельные id
                    for t in terrains {
                        // Порт `readTerrain`: `GameMap.water/lava` — первый
                        // встреченный terrain с флагом, в порядке файла.
                        if self.water_terrain_id.is_none()
                            && t.has_flag(terrain::terrain_flag::WATER)
                        {
                            self.water_terrain_id = Some(t.terrain_id);
                        }
                        if self.lava_terrain_id.is_none()
                            && t.has_flag(terrain::terrain_flag::LAVA)
                        {
                            self.lava_terrain_id = Some(t.terrain_id);
                        }
                        map.insert(t.terrain_id, t);
                    }
                }
                MapDataType::ROOMS => {
                    if self.rooms.is_some() {
                        warn!("Overrides rooms!");
                    }
                    let rooms = catalog::read_rooms(&header, r)?;
                    // Порт readRooms: комнаты кладутся и по roomId, и по terrainId.
                    let by_id = self.rooms.get_or_insert_with(BTreeMap::new);
                    let by_terrain = self.rooms_by_terrain_id.get_or_insert_with(BTreeMap::new);
                    for room in rooms {
                        by_id.insert(room.room_id, room.clone());
                        by_terrain.insert(room.terrain_id, room);
                    }
                }
                MapDataType::OBJECTS => {
                    if self.objects.is_some() {
                        warn!("Overrides objects!");
                    }
                    let objects = catalog::read_objects(&header, r)?;
                    let map = self.objects.get_or_insert_with(BTreeMap::new);
                    for object in objects {
                        map.insert(object.object_id, object);
                    }
                }
                MapDataType::PLAYERS => {
                    if self.players.is_some() {
                        warn!("Overrides players!");
                    }
                    let players = catalog::read_players(&header, r)?;
                    let map = self.players.get_or_insert_with(BTreeMap::new);
                    for player in players {
                        map.insert(player.player_id, player);
                    }
                }
                MapDataType::CREATURES => {
                    if self.creatures.is_some() {
                        warn!("Overrides creatures!");
                    }
                    let list = creatures::read_creatures(&header, r)?;
                    let map = self.creatures.get_or_insert_with(BTreeMap::new);
                    for creature in list {
                        if self.imp_id.is_none()
                            && creature.has_flag(creatures::creature_flag::IS_WORKER)
                            && creature.has_flag(creatures::creature_flag::IS_EVIL)
                        {
                            self.imp_id = Some(creature.creature_id);
                        }
                        map.insert(creature.creature_id, creature);
                    }
                    }
                MapDataType::THINGS => {
                    // Порт readThings: вторая секция ДОБАВЛЯЕТ к существующим
                    let read = things::read_things(&header, r)?;
                    match &mut self.things {
                        Some(list) => list.extend(read),
                        None => self.things = Some(read),
                    }
                }
                MapDataType::TRIGGERS => {
                    if self.triggers.is_some() {
                        warn!("Overrides triggers!");
                    }
                    self.triggers = Some(triggers::read_triggers(&header, r)?);
                }
                MapDataType::SHOTS => {
                    if self.shots.is_some() {
                        warn!("Overrides shots!");
                    }
                    let list = catalog2::read_shots(&header, r)?;
                    let map = self.shots.get_or_insert_with(BTreeMap::new);
                    for shot in list {
                        map.insert(shot.shot_id, shot);
                    }
                    }
                MapDataType::DOORS => {
                    if self.doors.is_some() {
                        warn!("Overrides doors!");
                    }
                    let list = catalog2::read_doors(&header, r)?;
                    let map = self.doors.get_or_insert_with(BTreeMap::new);
                    for door in list {
                        map.insert(door.door_id, door);
                    }
                    }
                MapDataType::TRAPS => {
                    if self.traps.is_some() {
                        warn!("Overrides traps!");
                    }
                    let list = catalog2::read_traps(&header, r)?;
                    let map = self.traps.get_or_insert_with(BTreeMap::new);
                    for trap in list {
                        map.insert(trap.trap_id, trap);
                    }
                    }
                MapDataType::CREATURE_SPELLS => {
                    if self.creature_spells.is_some() {
                        warn!("Overrides creature spells!");
                    }
                    let list = catalog2::read_creature_spells(&header, r)?;
                    let mut map = BTreeMap::new();
                    for spell in list {
                        map.insert(spell.creature_spell_id, spell);
                    }
                    self.creature_spells = Some(map);
                }
                MapDataType::EFFECT_ELEMENTS => {
                    if self.effect_elements.is_some() {
                        warn!("Overrides effect elements!");
                    }
                    let list = catalog2::read_effect_elements(&header, r)?;
                    let mut map = BTreeMap::new();
                    for element in list {
                        map.insert(element.effect_element_id, element);
                    }
                    self.effect_elements = Some(map);
                }
                MapDataType::EFFECTS => {
                    if self.effects.is_some() {
                        warn!("Overrides effects!");
                    }
                    let list = catalog2::read_effects(&header, r)?;
                    let map = self.effects.get_or_insert_with(BTreeMap::new);
                    for effect in list {
                        map.insert(effect.effect_id, effect);
                    }
                    }
                MapDataType::KEEPER_SPELLS => {
                    if self.keeper_spells.is_some() {
                        warn!("Overrides keeper spells!");
                    }
                    let list = catalog2::read_keeper_spells(&header, r)?;
                    let mut map = BTreeMap::new();
                    for spell in list {
                        map.insert(spell.keeper_spell_id, spell);
                    }
                    self.keeper_spells = Some(map);
                }
                MapDataType::VARIABLES => {
                    if !self.vars.variables.is_empty() {
                        log::info!("Overrides variables!");
                    }
                    variables::read_variables(&header, r, &mut self.vars)?;
                }
                _ => {
                    warn!(
                        "File type {} ({}) have no reader, skipping",
                        header.id.0,
                        header.id.name()
                    );
                    skip_section(r, &header)?;
                }
            }
        }
        Ok(())
    }

    /// Порт `GameMap.getWater`: первый terrain с флагом `WATER`
    /// (`KwdFile.readTerrain` заполняет его при чтении каталога).
    pub fn water_terrain(&self) -> Option<&terrain::Terrain> {
        let id = self.water_terrain_id?;
        self.terrain_tiles.as_ref()?.get(&id)
    }

    /// Порт `GameMap.getLava`: первый встреченный в файле terrain с флагом `LAVA`.
    pub fn lava_terrain(&self) -> Option<&terrain::Terrain> {
        let id = self.lava_terrain_id?;
        self.terrain_tiles.as_ref()?.get(&id)
    }

    /// Порт `KwdFile.getTerrainBridge(Tile.BridgeTerrainType, Terrain)`.
    ///
    /// Мост — только комната без `PLACEABLE_ON_LAND`; для обычного terrain
    /// (в том числе воды/лавы) мостового terrain нет.
    pub fn terrain_bridge(
        &self,
        bridge: BridgeTerrainType,
        terrain_id: u8,
    ) -> Option<&terrain::Terrain> {
        let terrain = self.terrain_tiles.as_ref()?.get(&terrain_id)?;
        if !terrain.has_flag(terrain::terrain_flag::ROOM) {
            return None;
        }
        let room = self.rooms_by_terrain_id.as_ref()?.get(&terrain_id)?;
        if room.has_flag(catalog::room_flag::PLACEABLE_ON_LAND) {
            return None;
        }
        match bridge {
            BridgeTerrainType::Water => self.water_terrain(),
            BridgeTerrainType::Lava => self.lava_terrain(),
            _ => None,
        }
    }
}

/// Порт `KwdFile.readMap(KwdHeader, IResourceReader)`: `*Map.kld`.
fn read_map(header: &KwdHeader, r: &mut ByteReader) -> Result<GameMap, KwdError> {
    let data = r.read_bytes(header.data_size as usize)?;
    let mut reader = ByteReader::new(data);
    let width = header.width;
    let height = header.height;
    let mut tiles = Vec::with_capacity((width * height) as usize);
    for _ in 0..height {
        for _ in 0..width {
            tiles.push(Tile {
                terrain_id: reader.read_u8()?,
                player_id: reader.read_u8()?,
                bridge: BridgeTerrainType::from_raw(reader.read_u8()?),
                unknown: reader.read_u8()?,
            });
        }
    }
    Ok(GameMap {
        width,
        height,
        tiles,
    })
}

/// Пропуск данных секции без ридера. В отличие от оригинала (который
/// предупреждает и ломает разбор следующих секций), корректно
/// перескакиваем по полю `size` — иначе карты с секцией GLOBALS не читались бы.
fn skip_section(r: &mut ByteReader, header: &KwdHeader) -> Result<(), KwdError> {
    // header_size уже включает checkTwo + dataSize (8 байтов)
    let data_bytes = (header.size as i64) - (header.header_size as i64);
    if data_bytes > 0 {
        r.skip(data_bytes as usize)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn map_data_type_names() {
        assert_eq!(MapDataType::LEVEL.name(), "LEVEL");
        assert_eq!(MapDataType(999).name(), "UNKNOWN");
    }
}
