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
mod paths;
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
    #[error(
        "Creature spells file is corrupted (checkOne = {check_one}, checkTwo = {check_two}, expected 161/162)"
    )]
    CreatureSpellsCorrupted { check_one: u32, check_two: u32 },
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
///
/// Отличие от Java: `ConversionUtils.parseEnum` для неизвестного id возвращает
/// `null`, после чего `readKwdHeader`/`switch` падают с NPE. Здесь id
/// сохраняется сырым, [`MapDataType::from_value`] возвращает `None`, а
/// [`read_kwd_header`] продолжает разбор — неизвестная секция пропускается по
/// полю `size` (иначе карты с `GLOBALS` не читались бы). Это осознанное
/// отличие; см. [`skip_section`].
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

    /// Порт `ConversionUtils.parseEnum(MapDataTypeEnum.class)`:
    /// неизвестный id → `None` (в Java — `null`).
    pub fn from_value(value: u32) -> Option<Self> {
        match value {
            0 => Some(Self::GLOBALS),
            100 => Some(Self::MAP),
            110 => Some(Self::TERRAIN),
            120 => Some(Self::ROOMS),
            130 => Some(Self::TRAPS),
            140 => Some(Self::DOORS),
            150 => Some(Self::KEEPER_SPELLS),
            160 => Some(Self::CREATURE_SPELLS),
            170 => Some(Self::CREATURES),
            180 => Some(Self::PLAYERS),
            190 => Some(Self::THINGS),
            210 => Some(Self::TRIGGERS),
            220 => Some(Self::LEVEL),
            230 => Some(Self::VARIABLES),
            240 => Some(Self::OBJECTS),
            250 => Some(Self::EFFECT_ELEMENTS),
            260 => Some(Self::SHOTS),
            270 => Some(Self::EFFECTS),
            _ => None,
        }
    }

    /// Известен ли тип секции (обратное к `parseEnum` → `null`).
    pub fn is_known(self) -> bool {
        Self::from_value(self.0).is_some()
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
    /// Отличие от Java (осознанное): Java при `itemCount == 0` бросает
    /// `ArithmeticException` (деление на ноль). Здесь возвращается 0, чтобы
    /// заголовок можно было безопасно сформировать/прочитать. Секции с
    /// `itemCount == 0` всё равно не читают записи (`for 0..item_count`).
    /// При `size < headerSize` Java получил бы отрицательное число
    /// (переполнение long), здесь осознанно 0.
    ///
    /// Предупреждение: применимо не ко всем секциям.
    pub fn item_size(&self) -> u64 {
        self.size.saturating_sub(self.header_size as u64) / self.item_count.max(1) as u64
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
pub fn read_kwd_header(r: &mut ByteReader) -> Result<KwdHeader, KwdError> {
    let start_offset = r.position();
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
    let payload_size =
        header_end_offset as i64 - ((r.position() - start_offset) as i64 - header_size as i64);
    let payload = r.read_bytes(payload_size.max(0) as usize)?;
    header.header_size = header_size + payload.len() as u32 - 8; // минус check & data size

    // Порт проверки Java: `data.getFilePointer() != startOffset + headerSize`.
    // Java ограничивается предупреждением и продолжает.
    if r.position() != start_offset + header.header_size as usize {
        warn!("Incorrect parsing of file header");
    }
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

impl LevelInfo {
    /// Порт `GameLevel.getTextTableId()`: неизвестное значение → `None`
    /// (в Java — `null`), при этом сырое значение остаётся в поле.
    pub fn text_table(&self) -> Option<TextTable> {
        TextTable::from_value(self.text_table_id)
    }
}

/// `HEADER_SIZE` из оригинала: порог «современного» формата LEVEL.
const HEADER_SIZE: u32 = 25603;

/// Порт `GameLevel.LevFlag` — битовые значения (2 байта).
pub mod lev_flag {
    pub const UNKNOWN: u16 = 0x0004; // всегда включён в картах
    pub const ALWAYS_IMPRISON_ENEMIES: u16 = 0x0008;
    pub const ONE_SHOT_HORNY: u16 = 0x0010;
    pub const IS_SECRET_LEVEL: u16 = 0x0020;
    pub const IS_SPECIAL_LEVEL: u16 = 0x0040;
    pub const SHOW_HERO_KILLS: u16 = 0x0080;
    pub const AUTO_OBJECTIVE_BOX: u16 = 0x0100;
    pub const HEART_MAKES_GEM: u16 = 0x0200;
    pub const IS_MULTIPLAYER_LEVEL: u16 = 0x0400;
    pub const IS_SKIRMISH_LEVEL: u16 = 0x0800;
    pub const FREEZE_OPTIONS: u16 = 0x1000;
    pub const IS_MY_PET_DUNGEON_LEVEL: u16 = 0x2000;

    /// Объединение всех объявленных битов. Java `parseFlagValue` отбрасывает
    /// необъявленные биты; это маска для той же семантики.
    pub const MASK: u16 = UNKNOWN
        | ALWAYS_IMPRISON_ENEMIES
        | ONE_SHOT_HORNY
        | IS_SECRET_LEVEL
        | IS_SPECIAL_LEVEL
        | SHOW_HERO_KILLS
        | AUTO_OBJECTIVE_BOX
        | HEART_MAKES_GEM
        | IS_MULTIPLAYER_LEVEL
        | IS_SKIRMISH_LEVEL
        | FREEZE_OPTIONS
        | IS_MY_PET_DUNGEON_LEVEL;
}

/// Порт `GameLevel.TextTable`.
///
/// Значения 0..=59 объявлены в оригинале без пропусков; всё остальное
/// `ConversionUtils.parseEnum` превращает в `null`. Здесь — валидирующая
/// обёртка, чтобы не раздувать перечисление на 60 вариантов и сохранить
/// сырое значение в [`LevelInfo::text_table_id`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct TextTable(pub u8);

impl TextTable {
    /// Первое необъявленное значение (LEVEL_20 = 24, MULTI_PLAYER_20 = 59).
    pub const MAX_VALUE: u8 = 59;

    /// Порт `ConversionUtils.parseEnum(TextTable.class)`: неизвестный id → `None`.
    pub fn from_value(value: u8) -> Option<Self> {
        (value <= Self::MAX_VALUE).then_some(Self(value))
    }

    /// Порт `IValueEnum.getValue`.
    pub fn value(self) -> u8 {
        self.0
    }

    /// Порт `TextTable.getLevelDictFile`: имя STR-бандла уровня
    /// (`Interface/Texts/<имя>.str`), `None` для `NONE`.
    ///
    /// В оригинале это поле перечисления; таблица повторяет его значения
    /// (у MPD-уровней все 25+ делят бандл `MYPETDUNGEON`, у мультиплеера —
    /// `MULTIPLAYER`, у DEMO_1..3 — `DEMO1`..`DEMO3`, GameLevel.java:136-138).
    pub fn level_dict_file(self) -> Option<&'static str> {
        const LEVELS: [&str; 24] = [
            "LEVEL1", "LEVEL2", "LEVEL3", "LEVEL4", "LEVEL5", "LEVEL6A", "LEVEL6B", "LEVEL7",
            "LEVEL8", "LEVEL9", "LEVEL10", "LEVEL11A", "LEVEL11B", "LEVEL11C", "LEVEL12", "LEVEL13",
            "LEVEL14", "LEVEL15A", "LEVEL15B", "LEVEL16", "LEVEL17", "LEVEL18", "LEVEL19", "LEVEL20",
        ];
        const SECRETS: [&str; 5] = ["SECRET1", "SECRET2", "SECRET3", "SECRET4", "SECRET5"];
        match self.0 {
            0 => None, // NONE
            1..=24 => LEVELS.get(usize::from(self.0) - 1).copied(),
            25 | 41..=59 => Some("MULTIPLAYER"),
            26 | 35..=40 => Some("MYPETDUNGEON"),
            27..=31 => SECRETS.get(usize::from(self.0) - 27).copied(),
            // GameLevel.java:136-138 — бандлы есть, null там только в
            // levelBriefingDictFile.
            32 => Some("DEMO1"),
            33 => Some("DEMO2"),
            34 => Some("DEMO3"),
            _ => None,
        }
    }
}

/// `GameLevel.LevelReward` — известные значения Java-перечисления.
/// Java `parseEnum` даёт `null` для остальных, а `addRewardPrev/Next`
/// отбрасывают `null` и `NONE`.
const LEVEL_REWARDS: [u8; 37] = [
    1, 2, 3, 4, 5, 6, 7, 8, 12, 14, 15, 16, 17, 18, 19, 20, 21, 24, 25, 26, 27, 29, 30, 32, 33, 35,
    36, 39, 41, 42, 43, 44, 47, 48, 49, 50, 51,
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
            .as_chunks::<2>().0.iter()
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

    level.lvl_flags = f.read_u16()? & lev_flag::MASK;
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
            // Java хранит это в HashMap (put): дубликат creature id
            // перезаписывает предыдущий текст. Повторяем (позиция первого
            // вхождения сохраняется).
            let obj = obj as u16;
            if let Some(existing) = level
                .introduction_override_text_ids
                .iter_mut()
                .find(|(key, _)| *key == obj)
            {
                existing.1 = id;
            } else {
                level.introduction_override_text_ids.push((obj, id));
            }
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
        // Java (KwdFile.java:1228): `path.substring(length - 4, length - 3)` —
        // четвёртый с конца СИМВОЛ (индексы UTF-16; для cp1252-строки это
        // совпадает с chars()). Байтовый срез паниковал бы, попав внутрь
        // многобайтового символа. Для строк короче 4 символов Java бросает
        // StringIndexOutOfBoundsException; здесь осознанно дописываем ".kwd",
        // сохраняя прежнее поведение парсера.
        let chars: Vec<char> = path.chars().collect();
        let path = if chars.len() >= 4 && chars[chars.len() - 4] == '.' {
            path
        } else {
            format!("{path}.kwd")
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

/// Слияние повторной секции-каталога по id.
///
/// Порт Java (`creatureSpells`/`effectElements`/`keeperSpells` в
/// KwdFile.java:1734-1775, 1790-1831, 1924-1973): при повторной секции в лог
/// пишется "Overrides ...!", после чего записи кладутся `put` в уже
/// существующую коллекцию. Поэтому базовые записи сохраняются, а совпавший
/// id перезаписывается новой записью.
fn merge_map_by<K: Ord, V>(
    slot: &mut Option<BTreeMap<K, V>>,
    values: impl IntoIterator<Item = (K, V)>,
) {
    let map = slot.get_or_insert_with(BTreeMap::new);
    for (id, value) in values {
        map.insert(id, value);
    }
}

/// Слияние повторной секции TRIGGERS по id.
///
/// Порт Java `triggers.put(trigger.getId(), trigger)` (KwdFile.java:2379-2874)
/// в уже существующую `HashMap`: запись с тем же id заменяется, остальные
/// сохраняются, новые добавляются. Порядок базовых записей не меняется.
fn merge_triggers_by_id(
    slot: &mut Option<Vec<triggers::Trigger>>,
    values: Vec<triggers::Trigger>,
) {
    let list = slot.get_or_insert_with(Vec::new);
    for trigger in values {
        triggers::insert_trigger(list, trigger);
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
    pub creatures: Option<BTreeMap<i16, creatures::Creature>>,
    /// Первый злой рабочий в порядке чтения каталога (`KwdFile.getImp`).
    pub imp_id: Option<i16>,
    /// Первый добрый рабочий в порядке чтения каталога (`KwdFile.getDwarf`,
    /// KwdFile.java:1587-1591: рабочий без `IS_EVIL`).
    pub dwarf_id: Option<i16>,
    /// Первый объект с флагом `OBJECT_TYPE_LEVEL_GEM` в порядке чтения
    /// каталога (`KwdFile.getLevelGem`, KwdFile.java:1715-1721); хранится id
    /// из `objects`.
    pub level_gem_id: Option<u8>,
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

        // Сначала данные карты (нужны для setWater/setLava при чтении terrain).
        // Порт PathUtils.getRealFileName (PathUtils.java:205-228): пути
        // разрешаются регистронезависимо с кэшем — Java делает это перед
        // открытием каждого файла каталога (аудит H2).
        for path in &paths {
            if path.id == MapDataType::MAP {
                let resolved = paths::resolve_real_file_name(base_path, Path::new(&path.path))?;
                self.load_file(resolved)?;
                break;
            }
        }
        // Затем все остальные каталоги по порядку
        for path in &paths {
            if path.id != MapDataType::MAP {
                let resolved = paths::resolve_real_file_name(base_path, Path::new(&path.path))?;
                self.load_file(resolved)?;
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

    /// Порт `KwdFile.getDwarf` (KwdFile.java:3260-3263).
    pub fn dwarf(&self) -> Option<&creatures::Creature> {
        let definitions = self.creatures.as_ref()?;
        self.dwarf_id.and_then(|id| definitions.get(&id)).or_else(|| {
            definitions.values().find(|def| {
                def.has_flag(creatures::creature_flag::IS_WORKER)
                    && !def.has_flag(creatures::creature_flag::IS_EVIL)
            })
        })
    }

    /// Порт `KwdFile.getLevelGem` (KwdFile.java:3274-3277).
    pub fn level_gem(&self) -> Option<&catalog::GameObject> {
        let objects = self.objects.as_ref()?;
        self.level_gem_id.and_then(|id| objects.get(&id)).or_else(|| {
            objects
                .values()
                .find(|object| object.has_flag(catalog::object_flag::OBJECT_TYPE_LEVEL_GEM))
        })
    }

    /// Порт `KwdFile.getRooms()` (KwdFile.java:3150-3158): значения каталога,
    /// стабильно отсортированные по `order_in_editor` (`Room.compareTo`).
    /// Порядок BTreeMap по id для редакторского порядка не годится.
    pub fn get_rooms(&self) -> Vec<&catalog::Room> {
        let mut rooms: Vec<&catalog::Room> = self
            .rooms
            .as_ref()
            .map(|map| map.values().collect())
            .unwrap_or_default();
        rooms.sort_by_key(|room| room.order_in_editor);
        rooms
    }

    /// Порт `KwdFile.getDoors()` (KwdFile.java:3171-3176): по `order_in_editor`.
    pub fn get_doors(&self) -> Vec<&catalog2::Door> {
        let mut doors: Vec<&catalog2::Door> = self
            .doors
            .as_ref()
            .map(|map| map.values().collect())
            .unwrap_or_default();
        doors.sort_by_key(|door| door.order_in_editor);
        doors
    }

    /// Порт `KwdFile.getTraps()` (KwdFile.java:3198-3203): по `order_in_editor`.
    pub fn get_traps(&self) -> Vec<&catalog2::Trap> {
        let mut traps: Vec<&catalog2::Trap> = self
            .traps
            .as_ref()
            .map(|map| map.values().collect())
            .unwrap_or_default();
        traps.sort_by_key(|trap| trap.order_in_editor);
        traps
    }

    /// Порт `KwdFile.getKeeperSpells()` (KwdFile.java:3160-3165): по
    /// `order_in_editor`.
    pub fn get_keeper_spells(&self) -> Vec<&catalog2::KeeperSpell> {
        let mut spells: Vec<&catalog2::KeeperSpell> = self
            .keeper_spells
            .as_ref()
            .map(|map| map.values().collect())
            .unwrap_or_default();
        spells.sort_by_key(|spell| spell.order_in_editor);
        spells
    }

    /// Порт `KwdFile.getShots()` (KwdFile.java:3178-3183): по `shot_id`
    /// (`Shot.compareTo`). BTreeMap уже упорядочен по ключу-`shot_id`;
    /// сортировка оставлена явно, чтобы контракт не зависел от реализации.
    pub fn get_shots(&self) -> Vec<&catalog2::Shot> {
        let mut shots: Vec<&catalog2::Shot> = self
            .shots
            .as_ref()
            .map(|map| map.values().collect())
            .unwrap_or_default();
        shots.sort_by_key(|shot| shot.shot_id);
        shots
    }

    /// Порт `KwdFile.readFileContents(ISeekableResourceReader)`.
    ///
    /// Повторные секции-каталоги сливаются в существующие коллекции
    /// (см. `merge_map_by` / `merge_triggers_by_id`), как Java делает
    /// `put`/`add` в уже созданную коллекцию: базовые записи сохраняются,
    /// совпавшие id перезаписываются.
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
                    // Java: `if (map == null) map = new GameMap(header.width, header.height);`
                    // Повторная секция MAP переиспользует существующую карту —
                    // её размеры НЕ меняются, тайлы перезаписываются.
                    if let Some(map) = self.map.as_mut() {
                        warn!("Overrides map!");
                        read_map_into(&header, r, map)?;
                    } else {
                        self.map = Some(read_map(&header, r)?);
                    }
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
                        if self.lava_terrain_id.is_none() && t.has_flag(terrain::terrain_flag::LAVA)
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
                        // Порт KwdFile.java:1715-1721: первый level gem
                        // в порядке чтения каталога.
                        if self.level_gem_id.is_none()
                            && object.has_flag(catalog::object_flag::OBJECT_TYPE_LEVEL_GEM)
                        {
                            self.level_gem_id = Some(object.object_id);
                        }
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
                        // Порт KwdFile.java:1587-1591: dwarf — первый рабочий
                        // без флага IS_EVIL.
                        if self.dwarf_id.is_none()
                            && creature.has_flag(creatures::creature_flag::IS_WORKER)
                            && !creature.has_flag(creatures::creature_flag::IS_EVIL)
                        {
                            self.dwarf_id = Some(creature.creature_id);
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
                    let read = triggers::read_triggers(&header, r)?;
                    merge_triggers_by_id(&mut self.triggers, read);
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
                    // Порт KwdFile.java:423-426 — единственная активная
                    // проверка контрольных значений секции (остальные в Java
                    // закомментированы). Чужой/битый CreatureSpells.kwd
                    // отвергается так же, как у эталона.
                    if header.check_one != 161 || header.check_two != 162 {
                        return Err(KwdError::CreatureSpellsCorrupted {
                            check_one: header.check_one,
                            check_two: header.check_two,
                        });
                    }
                    if self.creature_spells.is_some() {
                        warn!("Overrides creature spells!");
                    }
                    let list = catalog2::read_creature_spells(&header, r)?;
                    merge_map_by(
                        &mut self.creature_spells,
                        list.into_iter().map(|spell| (spell.creature_spell_id, spell)),
                    );
                }
                MapDataType::EFFECT_ELEMENTS => {
                    if self.effect_elements.is_some() {
                        warn!("Overrides effect elements!");
                    }
                    let list = catalog2::read_effect_elements(&header, r)?;
                    merge_map_by(
                        &mut self.effect_elements,
                        list.into_iter()
                            .map(|element| (element.effect_element_id, element)),
                    );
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
                    merge_map_by(
                        &mut self.keeper_spells,
                        list.into_iter().map(|spell| (spell.keeper_spell_id, spell)),
                    );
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
    let width = header.width;
    let height = header.height;
    let tile = Tile {
        terrain_id: 0,
        player_id: 0,
        bridge: BridgeTerrainType::None,
        unknown: 0,
    };
    let mut map = GameMap {
        width,
        height,
        tiles: vec![tile; (width * height) as usize],
    };
    read_map_into(header, r, &mut map)?;
    Ok(map)
}

/// Порт повторной секции MAP: Java читает тайлы в уже существующую карту,
/// используя ЕЁ ширину и высоту (размеры из нового заголовка игнорируются).
fn read_map_into(
    header: &KwdHeader,
    r: &mut ByteReader,
    map: &mut GameMap,
) -> Result<(), KwdError> {
    let data = r.read_bytes(header.data_size as usize)?;
    let mut reader = ByteReader::new(data);
    for y in 0..map.height {
        for x in 0..map.width {
            let tile = Tile {
                terrain_id: reader.read_u8()?,
                player_id: reader.read_u8()?,
                bridge: BridgeTerrainType::from_raw(reader.read_u8()?),
                unknown: reader.read_u8()?,
            };
            map.tiles[(y * map.width + x) as usize] = tile;
        }
    }
    Ok(())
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

    #[test]
    fn map_data_type_parse_enum_semantics() {
        assert_eq!(MapDataType::from_value(0), Some(MapDataType::GLOBALS));
        assert_eq!(MapDataType::from_value(270), Some(MapDataType::EFFECTS));
        assert_eq!(MapDataType::from_value(999), None);
        assert!(!MapDataType(999).is_known());
        assert!(MapDataType::MAP.is_known());
    }

    #[test]
    fn item_size_with_zero_items_is_zero_not_panic() {
        // Java бросил бы ArithmeticException; отличие задокументировано в
        // KwdHeader::item_size.
        let header = KwdHeader {
            id: MapDataType::TRAPS,
            size: 56,
            header_size: 56,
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
        assert_eq!(header.item_size(), 0);
    }

    // --- Синтетические KWD-секции -----------------------------------------

    /// Собирает секцию так же, как `read_kwd_header`: id, индикатор размера 4,
    /// `size`, checkOne, headerEnd, payload, data.
    fn push_section(out: &mut Vec<u8>, id: u32, payload: &[u8], data: &[u8]) {
        push_section_checked(out, id, 0, payload, data)
    }

    fn push_section_checked(
        out: &mut Vec<u8>,
        id: u32,
        check_one: u32,
        payload: &[u8],
        data: &[u8],
    ) {
        out.extend_from_slice(&id.to_le_bytes());
        out.extend_from_slice(&4u32.to_le_bytes());
        let header_size = 28 + payload.len() as u32 - 8;
        let size = header_size + data.len() as u32;
        out.extend_from_slice(&size.to_le_bytes());
        out.extend_from_slice(&check_one.to_le_bytes()); // checkOne
        let header_end = payload.len() as u32 - 8;
        out.extend_from_slice(&header_end.to_le_bytes());
        out.extend_from_slice(payload);
        out.extend_from_slice(data);
    }

    /// Payload обычной секции: itemCount, unknown, две пустые отметки времени,
    /// checkTwo, dataSize (36 байтов, headerEnd = 28).
    fn default_payload(item_count: u32, data_size: u32) -> Vec<u8> {
        default_payload_checked(item_count, 0, data_size)
    }

    fn default_payload_checked(item_count: u32, check_two: u32, data_size: u32) -> Vec<u8> {
        let mut p = Vec::new();
        p.extend_from_slice(&item_count.to_le_bytes());
        p.extend_from_slice(&0u32.to_le_bytes()); // unknown
        p.extend_from_slice(&[0u8; 20]); // dateCreated + dateModified
        p.extend_from_slice(&check_two.to_le_bytes()); // checkTwo
        p.extend_from_slice(&data_size.to_le_bytes());
        p
    }

    /// Payload MAP: width, height, checkTwo, dataSize (16 байтов, headerEnd = 8).
    fn map_payload(width: u32, height: u32, data_size: u32) -> Vec<u8> {
        let mut p = Vec::new();
        p.extend_from_slice(&width.to_le_bytes());
        p.extend_from_slice(&height.to_le_bytes());
        p.extend_from_slice(&0u32.to_le_bytes()); // checkTwo
        p.extend_from_slice(&data_size.to_le_bytes());
        p
    }

    fn map_section(width: u32, height: u32, tiles: &[u8]) -> Vec<u8> {
        let payload = map_payload(width, height, tiles.len() as u32);
        let mut out = Vec::new();
        push_section(&mut out, MapDataType::MAP.0, &payload, tiles);
        out
    }

    fn parse(bytes: &[u8]) -> KwdFile {
        let mut r = ByteReader::new(bytes);
        let mut kwd = KwdFile::default();
        kwd.read_file_contents(&mut r).unwrap();
        kwd
    }

    /// Секция THINGS целиком через общий парсер: вещь читается из данных.
    #[test]
    fn things_section_is_parsed() {
        let mut body = Vec::new();
        body.extend_from_slice(&1i32.to_le_bytes()); // posX
        body.extend_from_slice(&2i32.to_le_bytes()); // posY
        body.extend_from_slice(&0i32.to_le_bytes()); // unknown1
        body.extend_from_slice(&3u16.to_le_bytes()); // triggerId
        body.push(4); // doorId
        body.push(5); // playerId
        body.push(things::door_flag::BLUEPRINT);
        body.extend_from_slice(&[0, 0, 0]); // unknown2

        let mut data = things::THING_DOOR.to_le_bytes().to_vec();
        data.extend_from_slice(&(body.len() as u32).to_le_bytes());
        data.extend_from_slice(&body);

        let payload = default_payload(1, data.len() as u32);
        let mut bytes = Vec::new();
        push_section(&mut bytes, MapDataType::THINGS.0, &payload, &data);

        let kwd = parse(&bytes);
        let list = kwd.things.expect("things");
        assert_eq!(list.len(), 1);
        let things::Thing::Door(door) = &list[0] else {
            panic!("expected door");
        };
        assert_eq!(door.flag, things::door_flag::BLUEPRINT);
        assert_eq!((door.pos_x, door.pos_y), (1, 2));
    }

    #[test]
    fn repeated_map_reuses_existing_dimensions() {
        // Первая карта 2x2; вторая секция объявляет 5x5, но Java читает тайлы
        // в существующую 2x2 (берёт 4 тайла), размеры не меняются.
        let mut bytes = map_section(2, 2, &[0u8; 16]);
        bytes.extend(map_section(5, 5, &[1u8; 16]));

        let kwd = parse(&bytes);
        let map = kwd.map.expect("map");
        assert_eq!((map.width, map.height), (2, 2));
        assert_eq!(map.tiles.len(), 4);
        assert!(map.tiles.iter().all(|tile| tile.terrain_id == 1));
    }

    #[test]
    fn unknown_map_data_type_is_skipped_and_does_not_abort() {
        // Java: parseEnum -> null -> NPE. Осознанное отличие: пропускаем.
        let mut bytes = Vec::new();
        push_section(&mut bytes, 999, &default_payload(0, 0), &[]);
        bytes.extend(map_section(1, 1, &[7, 8, 1, 0]));

        let kwd = parse(&bytes);
        let map = kwd.map.expect("map after unknown section");
        assert_eq!(map.tiles[0].terrain_id, 7);
        assert_eq!(map.tiles[0].player_id, 8);
        assert_eq!(map.tiles[0].bridge, BridgeTerrainType::Water);
    }

    fn level_payload(data_size: u32, item_count: u16, height: u16) -> Vec<u8> {
        let mut p = Vec::new();
        p.extend_from_slice(&item_count.to_le_bytes());
        p.extend_from_slice(&height.to_le_bytes());
        p.extend_from_slice(&0u32.to_le_bytes()); // unknown
        p.extend_from_slice(&[0u8; 20]); // даты
        p.extend_from_slice(&0u32.to_le_bytes()); // checkTwo
        p.extend_from_slice(&data_size.to_le_bytes());
        p
    }

    #[test]
    fn introduction_overrides_behave_like_a_map() {
        // Старый (не расширенный) LEVEL: fixed-блок ровно HEADER_SIZE + 8.
        let mut fixed = vec![0u8; HEADER_SIZE as usize + 8];
        // objects[8] @ 25547, ids[8] @ 25555
        fixed[25547..25555].copy_from_slice(&[5, 5, 0, 0, 0, 0, 0, 0]);
        let mut ids = [0u8; 16];
        ids[0..2].copy_from_slice(&10u16.to_le_bytes());
        ids[2..4].copy_from_slice(&20u16.to_le_bytes());
        fixed[25555..25571].copy_from_slice(&ids);
        // checkThree = 222, contentSize = 0
        fixed[HEADER_SIZE as usize..HEADER_SIZE as usize + 4]
            .copy_from_slice(&222u32.to_le_bytes());

        let payload = level_payload(HEADER_SIZE, 0, 0);
        let mut bytes = Vec::new();
        push_section(&mut bytes, MapDataType::LEVEL.0, &payload, &fixed);

        let kwd = parse(&bytes);
        let level = kwd.level.expect("level");
        // Дубликат creature id 5 перезаписан последним значением, 0 отброшен.
        assert_eq!(level.introduction_override_text_ids, vec![(5, 20)]);
        assert_eq!(level.lvl_flags, 0);
    }

    #[test]
    fn level_flags_are_masked() {
        let mut fixed = vec![0u8; HEADER_SIZE as usize + 8];
        // lvlFlags @ 25484
        let raw: u16 = 0xFFFF;
        fixed[25484..25486].copy_from_slice(&raw.to_le_bytes());
        fixed[HEADER_SIZE as usize..HEADER_SIZE as usize + 4]
            .copy_from_slice(&222u32.to_le_bytes());

        let payload = level_payload(HEADER_SIZE, 0, 0);
        let mut bytes = Vec::new();
        push_section(&mut bytes, MapDataType::LEVEL.0, &payload, &fixed);

        let level = parse(&bytes).level.expect("level");
        assert_eq!(level.lvl_flags, lev_flag::MASK);
        assert_eq!(level.lvl_flags & 0x0003, 0);
    }

    #[test]
    fn text_table_parse_enum_semantics() {
        assert_eq!(TextTable::from_value(0), Some(TextTable(0)));
        assert_eq!(TextTable::from_value(59), Some(TextTable(59)));
        assert_eq!(TextTable::from_value(60), None);

        let level = LevelInfo {
            text_table_id: 60,
            ..Default::default()
        };
        assert_eq!(level.text_table(), None);
        let level = LevelInfo {
            text_table_id: 24,
            ..Default::default()
        };
        assert_eq!(level.text_table(), Some(TextTable(24)));
    }

    /// Порт `TextTable.getLevelDictFile`: имена бандлов по значениям
    /// оригинала (1 -> LEVEL1, 24 -> LEVEL20, 25 -> MULTIPLAYER, 26 -> MYPETDUNGEON,
    /// 27 -> SECRET1, 32..=34 DEMO -> нет файла, 0 NONE -> нет файла).
    #[test]
    fn text_table_dict_file_names() {
        assert_eq!(TextTable(0).level_dict_file(), None);
        assert_eq!(TextTable(1).level_dict_file(), Some("LEVEL1"));
        assert_eq!(TextTable(24).level_dict_file(), Some("LEVEL20"));
        assert_eq!(TextTable(25).level_dict_file(), Some("MULTIPLAYER"));
        assert_eq!(TextTable(26).level_dict_file(), Some("MYPETDUNGEON"));
        assert_eq!(TextTable(27).level_dict_file(), Some("SECRET1"));
        assert_eq!(TextTable(32).level_dict_file(), Some("DEMO1"));
        assert_eq!(TextTable(33).level_dict_file(), Some("DEMO2"));
        assert_eq!(TextTable(34).level_dict_file(), Some("DEMO3"));
        assert_eq!(TextTable(35).level_dict_file(), Some("MYPETDUNGEON"));
        assert_eq!(TextTable(41).level_dict_file(), Some("MULTIPLAYER"));
        assert_eq!(TextTable(59).level_dict_file(), Some("MULTIPLAYER"));
    }

    #[test]
    fn flag_masks_drop_undeclared_bits() {
        use crate::kwd::{art, catalog, catalog2, creatures, terrain, things};

        // Явно проверяем и «все биты», и известный бит.
        assert_eq!(
            terrain::terrain_flag::MASK,
            terrain::terrain_flag::MASK
        );
        assert_eq!(0x0040_0000 & terrain::terrain_flag::MASK, 0); // не объявлен
        assert_eq!(
            0x0080 & terrain::terrain_flag::MASK,
            terrain::terrain_flag::WATER
        );

        assert_eq!(
            catalog::room_flag::MASK,
            catalog::room_flag::MASK
        );
        assert_eq!(0x4000 & catalog::room_flag::MASK, 0);
        assert_eq!(
            catalog::object_flag::MASK,
            catalog::object_flag::MASK
        );
        assert_eq!(0x0800 & catalog::object_flag::MASK, 0);

        assert_eq!(
            creatures::creature_flag::MASK,
            creatures::creature_flag::MASK
        );
        assert_eq!(creatures::creature_flag2::MASK, 0xF);
        assert_eq!(creatures::creature_flag3::MASK, 0xF);

        assert_eq!(catalog2::door_flag::MASK, 0xE0);
        assert_eq!(
            catalog2::trap_flag::MASK,
            catalog2::trap_flag::MASK
        );
        assert_eq!(0x4 & catalog2::trap_flag::MASK, 0);
        assert_eq!(catalog2::shot_flag::MASK, 0x1FF);
        assert_eq!(catalog2::shot_process_flag::MASK, 0x1FF);
        assert_eq!(catalog2::creature_spell_flag::MASK, 0x1EF);
        assert_eq!(catalog2::keeper_spell_flag::MASK, 0x1E);
        assert_eq!(
            catalog2::effect_flag::MASK,
            catalog2::effect_flag::MASK
        );
        assert_eq!(
            catalog2::effect_element_flag::MASK,
            catalog2::effect_element_flag::MASK
        );

        assert_eq!(
            art::art_resource_flag::MASK,
            art::art_resource_flag::MASK
        );
        assert_eq!(art::light_flag::MASK, 0x3887);

        assert_eq!(things::thing_creature_flag::MASK, 0xFF);
        assert_eq!(things::thing_creature_flag2::MASK, 0x0F);
        assert_eq!(things::action_point_flag::MASK, 0x7D);
        assert_eq!(things::camera_flag::MASK, 0xFF);
    }

    // --- Слияние повторных секций (override) ------------------------------

    /// Собирает секцию обычного каталога из готовых записей фиксированного
    /// размера. `push_section`/`default_payload` дают корректные заголовок и
    /// itemSize.
    fn catalog_section(id: MapDataType, records: &[Vec<u8>]) -> Vec<u8> {
        catalog_section_checked(id, 0, 0, records)
    }

    fn catalog_section_checked(
        id: MapDataType,
        check_one: u32,
        check_two: u32,
        records: &[Vec<u8>],
    ) -> Vec<u8> {
        let record_size = records.first().map_or(0, Vec::len);
        let mut data = Vec::with_capacity(record_size * records.len());
        for record in records {
            assert_eq!(record.len(), record_size, "records must share a size");
            data.extend_from_slice(record);
        }
        let payload = default_payload_checked(records.len() as u32, check_two, data.len() as u32);
        let mut out = Vec::new();
        push_section_checked(&mut out, id.0, check_one, &payload, &data);
        out
    }

    fn creature_spell_record(id: u8, shot_data1: u32) -> Vec<u8> {
        // 266 байтов; shotData1 @200, creatureSpellId @230.
        let mut record = vec![0u8; 266];
        record[200..204].copy_from_slice(&shot_data1.to_le_bytes());
        record[230] = id;
        record
    }

    fn effect_element_record(id: u16, next_effect_id: u16) -> Vec<u8> {
        // 182 байта; effectElementId @160, nextEffectId @180.
        let mut record = vec![0u8; 182];
        record[160..162].copy_from_slice(&id.to_le_bytes());
        record[180..182].copy_from_slice(&next_effect_id.to_le_bytes());
        record
    }

    fn keeper_spell_record(id: u8, shot_data1: i32) -> Vec<u8> {
        // 406 байтов; shotData1 @208, keeperSpellId @238.
        let mut record = vec![0u8; 406];
        record[208..212].copy_from_slice(&shot_data1.to_le_bytes());
        record[238] = id;
        record
    }

    fn trigger_section(entries: &[(u16, u16)]) -> Vec<u8> {
        let mut data = Vec::new();
        for (id, id_next) in entries {
            data.extend_from_slice(&triggers::TRIGGER_GENERIC.to_le_bytes());
            data.extend_from_slice(&16u32.to_le_bytes()); // размер тела
            let mut body = [0u8; 16];
            body[8..10].copy_from_slice(&id.to_le_bytes());
            body[10..12].copy_from_slice(&id_next.to_le_bytes());
            // body[14] = triggerType (0 = NONE), body[15] = repeatTimes.
            data.extend_from_slice(&body);
        }
        // TRIGGERS-заголовок особый: два u32 счётчика, unknown и две
        // отметки времени (40 байт payload), как в read_kwd_header.
        let mut payload = Vec::new();
        payload.extend_from_slice(&(entries.len() as u32).to_le_bytes());
        payload.extend_from_slice(&0u32.to_le_bytes());
        payload.extend_from_slice(&0u32.to_le_bytes()); // unknown
        payload.extend_from_slice(&[0u8; 20]); // dateCreated + dateModified
        payload.extend_from_slice(&0u32.to_le_bytes()); // checkTwo
        payload.extend_from_slice(&(data.len() as u32).to_le_bytes());
        let mut out = Vec::new();
        push_section(&mut out, MapDataType::TRIGGERS.0, &payload, &data);
        out
    }

    #[test]
    fn repeated_creature_spells_merge_by_id() {
        // Порт KwdFile.java:423-426: секция валидна только с check 161/162.
        let mut bytes = catalog_section_checked(
            MapDataType::CREATURE_SPELLS,
            161,
            162,
            &[creature_spell_record(1, 10), creature_spell_record(2, 20)],
        );
        bytes.extend(catalog_section_checked(
            MapDataType::CREATURE_SPELLS,
            161,
            162,
            &[creature_spell_record(2, 99)],
        ));

        let kwd = parse(&bytes);
        let spells = kwd.creature_spells.expect("creature spells");
        assert_eq!(spells.len(), 2, "базовые записи не должны теряться");
        assert_eq!(spells.get(&1).expect("id 1").shot_data1, 10);
        assert_eq!(spells.get(&2).expect("id 2").shot_data1, 99, "override");
    }

    #[test]
    fn creature_spells_section_validates_check_bytes() {
        let bytes = catalog_section_checked(
            MapDataType::CREATURE_SPELLS,
            161,
            162,
            &[creature_spell_record(1, 10)],
        );
        assert!(parse(&bytes).creature_spells.is_some());

        // Чужой checkTwo: Java бросает RuntimeException
        // ("Creature spells file is corrupted"), KwdFile.java:423-426.
        let bytes = catalog_section_checked(
            MapDataType::CREATURE_SPELLS,
            161,
            163,
            &[creature_spell_record(1, 10)],
        );
        assert!(matches!(
            KwdFile::default().read_file_contents(&mut ByteReader::new(&bytes)),
            Err(KwdError::CreatureSpellsCorrupted { check_two: 163, .. })
        ));

        // Чужой checkOne — та же проверка.
        let bytes = catalog_section_checked(
            MapDataType::CREATURE_SPELLS,
            160,
            162,
            &[creature_spell_record(1, 10)],
        );
        assert!(matches!(
            KwdFile::default().read_file_contents(&mut ByteReader::new(&bytes)),
            Err(KwdError::CreatureSpellsCorrupted { check_one: 160, .. })
        ));
    }

    #[test]
    fn repeated_effect_elements_merge_by_id() {
        let mut bytes = catalog_section(
            MapDataType::EFFECT_ELEMENTS,
            &[effect_element_record(1, 10), effect_element_record(2, 20)],
        );
        bytes.extend(catalog_section(
            MapDataType::EFFECT_ELEMENTS,
            &[effect_element_record(2, 99)],
        ));

        let kwd = parse(&bytes);
        let elements = kwd.effect_elements.expect("effect elements");
        assert_eq!(elements.len(), 2, "базовые записи не должны теряться");
        assert_eq!(elements.get(&1).expect("id 1").next_effect_id, 10);
        assert_eq!(
            elements.get(&2).expect("id 2").next_effect_id,
            99,
            "override"
        );
    }

    #[test]
    fn repeated_keeper_spells_merge_by_id() {
        let mut bytes = catalog_section(
            MapDataType::KEEPER_SPELLS,
            &[keeper_spell_record(1, 10), keeper_spell_record(2, 20)],
        );
        bytes.extend(catalog_section(
            MapDataType::KEEPER_SPELLS,
            &[keeper_spell_record(2, 99)],
        ));

        let kwd = parse(&bytes);
        let spells = kwd.keeper_spells.expect("keeper spells");
        assert_eq!(spells.len(), 2, "базовые записи не должны теряться");
        assert_eq!(spells.get(&1).expect("id 1").shot_data1, 10);
        assert_eq!(spells.get(&2).expect("id 2").shot_data1, 99, "override");
    }

    #[test]
    fn repeated_triggers_merge_by_id() {
        let mut bytes = trigger_section(&[(1, 100), (2, 100)]);
        bytes.extend(trigger_section(&[(2, 200), (3, 300)]));

        let kwd = parse(&bytes);
        let triggers = kwd.triggers.expect("triggers");
        assert_eq!(triggers.len(), 3, "базовые триггеры не должны теряться");
        assert_eq!(
            triggers.iter().map(|t| t.id()).collect::<Vec<_>>(),
            vec![1, 2, 3],
            "порядок первого вхождения сохраняется, новые — в конец"
        );
        match &triggers[1] {
            triggers::Trigger::Generic(t) => assert_eq!(t.common.id_next, 200),
            other => panic!("expected generic trigger, got {other:?}"),
        }
    }

    // --- Порядок каталогов, как в Java getRooms()/getDoors()/... ---------

    #[test]
    fn catalog_accessors_use_editor_order() {
        let mut kwd = KwdFile::default();

        let mut rooms = BTreeMap::new();
        for (id, order) in [(10u8, 30u8), (20, 10), (30, 20)] {
            rooms.insert(
                id,
                catalog::Room {
                    room_id: id,
                    order_in_editor: order,
                    ..Default::default()
                },
            );
        }
        kwd.rooms = Some(rooms);

        let mut doors = BTreeMap::new();
        for (id, order) in [(4u8, 40u8), (2, 20), (9, 10)] {
            doors.insert(
                id,
                catalog2::Door {
                    door_id: id,
                    order_in_editor: order,
                    ..Default::default()
                },
            );
        }
        kwd.doors = Some(doors);

        let mut traps = BTreeMap::new();
        for (id, order) in [(7u8, 70u8), (5, 50), (6, 60)] {
            traps.insert(
                id,
                catalog2::Trap {
                    trap_id: id,
                    order_in_editor: order,
                    ..Default::default()
                },
            );
        }
        kwd.traps = Some(traps);

        let mut keeper_spells = BTreeMap::new();
        for (id, order) in [(3u8, 33u8), (1, 11), (2, 22)] {
            keeper_spells.insert(
                id,
                catalog2::KeeperSpell {
                    keeper_spell_id: id,
                    order_in_editor: order,
                    ..Default::default()
                },
            );
        }
        kwd.keeper_spells = Some(keeper_spells);

        let mut shots = BTreeMap::new();
        for id in [5u8, 1, 3] {
            shots.insert(
                id,
                catalog2::Shot {
                    shot_id: id,
                    ..Default::default()
                },
            );
        }
        kwd.shots = Some(shots);

        assert_eq!(
            kwd.get_rooms()
                .iter()
                .map(|r| r.room_id)
                .collect::<Vec<_>>(),
            vec![20, 30, 10]
        );
        assert_eq!(
            kwd.get_doors()
                .iter()
                .map(|d| d.door_id)
                .collect::<Vec<_>>(),
            vec![9, 2, 4]
        );
        assert_eq!(
            kwd.get_traps()
                .iter()
                .map(|t| t.trap_id)
                .collect::<Vec<_>>(),
            vec![5, 6, 7]
        );
        assert_eq!(
            kwd.get_keeper_spells()
                .iter()
                .map(|s| s.keeper_spell_id)
                .collect::<Vec<_>>(),
            vec![1, 2, 3]
        );
        assert_eq!(
            kwd.get_shots().iter().map(|s| s.shot_id).collect::<Vec<_>>(),
            vec![1, 3, 5]
        );
    }

    #[test]
    fn missing_catalogs_yield_empty_accessors() {
        let kwd = KwdFile::default();
        assert!(kwd.get_rooms().is_empty());
        assert!(kwd.get_doors().is_empty());
        assert!(kwd.get_traps().is_empty());
        assert!(kwd.get_keeper_spells().is_empty());
        assert!(kwd.get_shots().is_empty());
    }

    #[test]
    fn load_level_set_resolves_paths_case_insensitively() {
        // Каталог в регистре `data/editor/…`, путь из LEVEL — `Data/Editor/…`:
        // Java (PathUtils.getRealFileName) такой набор читает, порт без
        // регистронезависимого разрешения падал бы с KwdError::Io на
        // case-sensitive ФС (аудит H2).
        let root = std::env::temp_dir().join(format!(
            "ok-assets-kwd-level-set-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(root.join("data/editor")).unwrap();
        std::fs::write(
            root.join("data/editor/ThingsMap.kld"),
            map_section(2, 2, &[7, 8, 1, 0, 7, 8, 1, 0, 7, 8, 1, 0, 7, 8, 1, 0]),
        )
        .unwrap();

        let mut kwd = KwdFile {
            level: Some(LevelInfo {
                paths: vec![FilePath {
                    id: MapDataType::MAP,
                    unknown2: 0,
                    path: "Data/Editor/ThingsMap.kld".to_string(),
                }],
                ..Default::default()
            }),
            ..KwdFile::default()
        };

        kwd.load_level_set(&root).expect("case-insensitive load");
        let map = kwd.map.expect("map loaded");
        assert_eq!(map.tiles[0].terrain_id, 7);

        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn load_level_set_reports_missing_catalog_as_not_found() {
        let root = std::env::temp_dir().join(format!(
            "ok-assets-kwd-level-set-missing-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(root.join("Data")).unwrap();

        let mut kwd = KwdFile {
            level: Some(LevelInfo {
                paths: vec![FilePath {
                    id: MapDataType::MAP,
                    unknown2: 0,
                    path: "Data/Nope.kld".to_string(),
                }],
                ..Default::default()
            }),
            ..KwdFile::default()
        };

        let err = kwd.load_level_set(&root).unwrap_err();
        assert!(matches!(err, KwdError::Io(ref e) if e.kind() == std::io::ErrorKind::NotFound));

        std::fs::remove_dir_all(&root).unwrap();
    }

    // --- L8: порт KwdFile.getDwarf — первый рабочий без IS_EVIL ----------

    /// Запись CREATURES (стандартные 5536 байта) с заданными флагами и id.
    /// Смещения сняты зондом на чекауте: flags @ 3836 (u32 LE),
    /// creatureId @ 3915 (u8).
    fn creature_record(flags: u32, creature_id: u8) -> Vec<u8> {
        let mut record = vec![0u8; 5536];
        record[3836..3840].copy_from_slice(&flags.to_le_bytes());
        record[3915] = creature_id;
        record
    }

    #[test]
    fn dwarf_tracks_first_good_worker_like_java() {
        // KwdFile.java:1587-1591: dwarf — первый IS_WORKER без IS_EVIL;
        // imp — первый IS_WORKER с IS_EVIL (KwdFile.java:1582-1586).
        let mut bytes = catalog_section(
            MapDataType::CREATURES,
            &[
                creature_record(creatures::creature_flag::IS_WORKER, 5),
                creature_record(
                    creatures::creature_flag::IS_WORKER
                        | creatures::creature_flag::IS_EVIL,
                    7,
                ),
            ],
        );
        bytes.extend(catalog_section(
            MapDataType::CREATURES,
            &[creature_record(creatures::creature_flag::IS_WORKER, 9)],
        ));

        let kwd = parse(&bytes);
        assert_eq!(kwd.imp_id, Some(7), "imp — первый злой рабочий");
        assert_eq!(kwd.dwarf_id, Some(5), "dwarf — первый добрый рабочий");
        assert_eq!(kwd.imp().expect("imp").creature_id, 7);
        assert_eq!(kwd.dwarf().expect("dwarf").creature_id, 5);
    }

    #[test]
    fn dwarf_and_imp_independent_of_reading_order() {
        // Злой рабочий идёт первым: imp всё равно первый злой,
        // dwarf — первый добрый (не «второй в файле»).
        let bytes = catalog_section(
            MapDataType::CREATURES,
            &[
                creature_record(
                    creatures::creature_flag::IS_WORKER
                        | creatures::creature_flag::IS_EVIL,
                    7,
                ),
                creature_record(creatures::creature_flag::IS_WORKER, 5),
            ],
        );

        let kwd = parse(&bytes);
        assert_eq!(kwd.imp_id, Some(7));
        assert_eq!(kwd.dwarf_id, Some(5));
    }

    #[test]
    fn dwarf_is_none_without_good_worker() {
        // Только злой рабочий: dwarf отсутствует, как getDwarf() → null.
        let bytes = catalog_section(
            MapDataType::CREATURES,
            &[creature_record(
                creatures::creature_flag::IS_WORKER
                    | creatures::creature_flag::IS_EVIL,
                7,
            )],
        );

        let kwd = parse(&bytes);
        assert_eq!(kwd.imp_id, Some(7));
        assert_eq!(kwd.dwarf_id, None);
        assert!(kwd.dwarf().is_none());
    }

    // --- L9: порт KwdFile.getLevelGem — первый объект с флагом -----------

    /// Запись OBJECTS (894 байта): flags @ 836 (u32 LE), objectId @ 858,
    /// pickUpPriority @ 861 (как в существующем тесте object_flags_are_masked).
    fn object_record(flags: u32, object_id: u8) -> Vec<u8> {
        let mut record = vec![0u8; 894];
        record[836..840].copy_from_slice(&flags.to_le_bytes());
        record[858] = object_id;
        record
    }

    #[test]
    fn level_gem_tracks_first_flagged_object_like_java() {
        // KwdFile.java:1715-1721: первый объект с OBJECT_TYPE_LEVEL_GEM
        // в порядке чтения каталога.
        let bytes = catalog_section(
            MapDataType::OBJECTS,
            &[
                object_record(0, 10),
                object_record(catalog::object_flag::OBJECT_TYPE_LEVEL_GEM, 20),
                object_record(catalog::object_flag::OBJECT_TYPE_LEVEL_GEM, 30),
            ],
        );

        let kwd = parse(&bytes);
        assert_eq!(kwd.level_gem_id, Some(20));
        let gem = kwd.level_gem().expect("level gem");
        assert_eq!(gem.object_id, 20);
        assert!(gem.has_flag(catalog::object_flag::OBJECT_TYPE_LEVEL_GEM));
    }

    #[test]
    fn level_gem_is_none_without_flagged_object() {
        let bytes = catalog_section(
            MapDataType::OBJECTS,
            &[object_record(0, 10), object_record(0, 20)],
        );

        let kwd = parse(&bytes);
        assert_eq!(kwd.level_gem_id, None);
        assert!(kwd.level_gem().is_none());
    }
}
