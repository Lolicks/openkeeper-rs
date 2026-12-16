//! Порт пакета `toniarts.openkeeper.tools.convert.sound` (OpenKeeper, GPL-3.0-or-later).
//!
//! Форматы звуковых банков Dungeon Keeper II:
//! - `*.sdt` — архив звуков (SdtFile / SdtFileEntry);
//! - `*BANK.map` — карта звуковых банков (BankMapFile / BankMapFileEntry);
//! - `*.sf2` — SoundFont 2 (SFFile / SFChunk).
//!
//! Все форматы little-endian, строки — windows-1252.
//!
//! Отличие от Java (осознанное, см. отчёт о паритете): `SFChunk` в Java
//! фактически не спускается во вложенные чанки — `readChunk(size)` уже
//! сдвигает файловый указатель за тело, поэтому `isEOC` сразу истинен
//! (`SFChunk.java:213-226`). Кроме того, `ConversionUtils.bits`
//! (`ConversionUtils.java:178-188`) извлекает биты, считая offset от бита 31,
//! из-за чего все поля `SFModulator`/`SFGenerator` для 16-битных слов
//! читаются нулями. Здесь реализован настоящий разбор дерева и корректное
//! извлечение бит; это надмножество данных Java (потребитель Java-данных —
//! `SoundExtractor` — только открывает файл «для интереса»).

use std::fs;
use std::path::Path;

use indexmap::IndexMap;
use thiserror::Error;

use crate::bytes::{decode_windows_1252, java_trim, ByteReader, UnexpectedEof};

#[derive(Error, Debug)]
pub enum SoundError {
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
    #[error("unexpected end of sound file: requested {requested} byte(s) at offset {offset}, only {remaining} left")]
    Eof {
        offset: usize,
        requested: usize,
        remaining: usize,
    },
    #[error("invalid {0} header")]
    InvalidHeader(&'static str),
    #[error("SF2 chunk code {0:?} not supported")]
    UnsupportedChunk(String),
    /// Java `entry.getType().getExtension()` бросает NPE для неизвестного
    /// типа; здесь — явная ошибка.
    #[error("SDT entry \"{0}\" has an unknown sound type")]
    UnknownSoundType(String),
    #[error("{0}")]
    Other(String),
}

/// Порт `PathUtils.convertFileSeparators`: и '/' и '\' заменяются на
/// `File.separator` текущей ОС (на Windows — '\', иначе '/').
fn convert_file_separators(name: &str) -> String {
    let sep = std::path::MAIN_SEPARATOR;
    name.chars()
        .map(|c| if c == '/' || c == '\\' { sep } else { c })
        .collect()
}

/// Порт регулярки Java `[^\s]+(\.(?i)(mp2|wav))$` (с `Matcher.find()`):
/// имя должно заканчиваться на .mp2/.wav, а перед точкой должен быть хотя бы
/// один не-пробельный символ.
fn has_known_audio_extension(lower: &str) -> bool {
    let is_ascii_space =
        |c: char| matches!(c, ' ' | '\t' | '\n' | '\u{000B}' | '\u{000C}' | '\r');
    for ext in [".mp2", ".wav"] {
        if let Some(stem) = lower.strip_suffix(ext) {
            if stem.chars().next_back().is_some_and(|c| !is_ascii_space(c)) {
                return true;
            }
        }
    }
    false
}

impl From<UnexpectedEof> for SoundError {
    fn from(e: UnexpectedEof) -> Self {
        SoundError::Eof {
            offset: e.offset,
            requested: e.requested,
            remaining: e.remaining,
        }
    }
}

// ---------------------------------------------------------------------------
// SdtFile / SdtFileEntry
// ---------------------------------------------------------------------------

/// Порт `SdtFileEntry.SoundType`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SoundType {
    None,
    WavMono,
    WavStereo,
    Mp2Mono,
    Mp2Stereo,
}

impl SoundType {
    /// Порт `ConversionUtils.parseEnum` для `SoundType`: неизвестное значение
    /// даёт `null` (здесь `None`).
    pub fn from_value(value: u8) -> Option<Self> {
        Some(match value {
            0 => SoundType::None,
            2 => SoundType::WavMono,
            3 => SoundType::WavStereo,
            36 => SoundType::Mp2Mono,
            37 => SoundType::Mp2Stereo,
            _ => return None,
        })
    }

    pub fn extension(self) -> &'static str {
        match self {
            SoundType::None => "",
            SoundType::WavMono | SoundType::WavStereo => "wav",
            SoundType::Mp2Mono | SoundType::Mp2Stereo => "mp2",
        }
    }
}

/// Порт `SdtFileEntry`. Запись заголовка занимает 40 байт.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SdtFileEntry {
    /// `headerSize` — размер заголовка данных, включая это поле, без данных.
    pub header_size: u32,
    pub data_size: u32,
    pub name: String,
    pub sample_rate: u16,
    pub bits_per_sample: u8,
    /// `type`: `null` (здесь `None`), если значение не описано в `SoundType`.
    pub sound_type: Option<SoundType>,
    pub unknown3: u32,
    pub n_samples: u32,
    pub unknown4: u32,
    /// Абсолютное смещение данных в файле — не входит в структуру, а
    /// вычисляется как позиция после прочитанных 40 байт.
    pub data_offset: u64,
}

impl SdtFileEntry {
    /// Порт `SdtFile.fixFileExtension` (используется только имя и тип).
    ///
    /// Java для неизвестного `SoundType` (`null`) падает с NPE на
    /// `entry.getType().getExtension()`. Здесь возвращается ошибка — безопаснее,
    /// чем имя с точкой и пустым расширением.
    pub fn fixed_file_name(&self) -> Result<String, SoundError> {
        // Java сначала применяет convertFileSeparators, поэтому на Windows
        // результат содержит '\', как и ключи WAD.
        let name = convert_file_separators(&self.name);
        let lower = name.to_ascii_lowercase();
        if has_known_audio_extension(&lower) {
            return Ok(name);
        }
        let sound_type = self
            .sound_type
            .ok_or_else(|| SoundError::UnknownSoundType(self.name.clone()))?;
        let extension = sound_type.extension();
        if let Some(idx) = name.rfind('.') {
            return Ok(format!("{}.{extension}", &name[..idx]));
        }
        Ok(format!("{name}.{extension}"))
    }
}

/// Порт `SdtFile`.
///
/// `entries` — массив с `None` на месте записей с `dataSize == 0` (в Java это
/// `null`: «BLANK»-записи пропускаются, но индекс сохраняется).
#[derive(Debug, Clone, Default)]
pub struct SdtFile {
    pub entries: Vec<Option<SdtFileEntry>>,
}

impl SdtFile {
    pub fn open(path: impl AsRef<Path>) -> Result<Self, SoundError> {
        Self::parse(&fs::read(path)?)
    }

    /// Порт `SdtFile(Path)`.
    pub fn parse(data: &[u8]) -> Result<Self, SoundError> {
        let mut r = ByteReader::new(data);

        // Header: u32 count.
        let count = r.read_u32()? as usize;

        // Массив абсолютных смещений записей.
        let mut offsets = Vec::new();
        for _ in 0..count {
            offsets.push(r.read_u32()? as usize);
        }

        let mut entries = Vec::new();
        for offset in offsets {
            r.set_position(offset)?;

            let header_size = r.read_u32()?;
            let data_size = r.read_u32()?;
            let name = java_trim(&r.read_string(16)?).to_string();
            let sample_rate = r.read_u16()?;
            let bits_per_sample = r.read_u8()?;
            let type_value = r.read_u8()?;
            let sound_type = SoundType::from_value(type_value);
            let unknown3 = r.read_u32()?;
            let n_samples = r.read_u32()?;
            let unknown4 = r.read_u32()?;
            let data_offset = r.position() as u64;

            let entry = SdtFileEntry {
                header_size,
                data_size,
                name,
                sample_rate,
                bits_per_sample,
                sound_type,
                unknown3,
                n_samples,
                unknown4,
                data_offset,
            };

            // Пустые записи (BLANK) в Java остаются null.
            entries.push(if data_size == 0 { None } else { Some(entry) });
        }

        Ok(Self { entries })
    }

    /// Итератор только по непустым записям.
    pub fn iter_entries(&self) -> impl Iterator<Item = &SdtFileEntry> {
        self.entries.iter().flatten()
    }

    /// Порт `SdtFile.getFileData` (SdtFile.java:160-179): срез данных записи
    /// из сырого SDT-файла. Слой паритета конвертеров — игровой путь
    /// воспроизведения (ok-audio) не зависит от этого метода.
    pub fn file_data<'a>(
        &self,
        data: &'a [u8],
        entry: &SdtFileEntry,
    ) -> Result<&'a [u8], SoundError> {
        let start = entry.data_offset as usize;
        let requested = entry.data_size as usize;
        let remaining = data.len().saturating_sub(start);
        let end = start
            .checked_add(requested)
            .ok_or(SoundError::Eof {
                offset: start,
                requested,
                remaining,
            })?;
        data.get(start..end).ok_or(SoundError::Eof {
            offset: start,
            requested,
            remaining,
        })
    }

    /// Порт `SdtFile.getFileHeader` (SdtFile.java:214-260): для WAV-типов
    /// синтезирует RIFF/WAVE-заголовок, для остальных — пустой (MP2 идёт без
    /// заголовка).
    pub fn file_header(entry: &SdtFileEntry) -> Vec<u8> {
        let num_channels: u16 = match entry.sound_type {
            Some(SoundType::WavMono) => 1,
            Some(SoundType::WavStereo) => 2,
            // no need header
            _ => return Vec::new(),
        };
        let audio_format: u16 = 1; // 1 = PCM
        let chunk_size: u32 = 44 - 8 + entry.data_size;
        let subchunk_fmt_size: u32 = 16; // subchunk1Size. For format PCM
        let bits_per_sample = u32::from(entry.bits_per_sample);
        let sample_rate = u32::from(entry.sample_rate);

        let mut out = Vec::with_capacity(44);
        out.extend_from_slice(b"RIFF"); // chunkId
        out.extend_from_slice(&chunk_size.to_le_bytes());
        out.extend_from_slice(b"WAVE"); // format
        out.extend_from_slice(b"fmt "); // subchunk1Id
        out.extend_from_slice(&subchunk_fmt_size.to_le_bytes());
        out.extend_from_slice(&audio_format.to_le_bytes());
        out.extend_from_slice(&num_channels.to_le_bytes());
        out.extend_from_slice(&sample_rate.to_le_bytes());
        // byteRate = sampleRate * numChannels * bitsPerSample / 8
        out.extend_from_slice(
            &(sample_rate * u32::from(num_channels) * bits_per_sample / 8).to_le_bytes(),
        );
        // blockAlign = numChannels * bitsPerSample / 8 (getBytes(.., 2))
        out.extend_from_slice(&((u32::from(num_channels) * bits_per_sample / 8) as u16).to_le_bytes());
        // Java: getBytes(entry.getBitsPerSample(), 2) — два байта.
        out.extend_from_slice(&u16::from(entry.bits_per_sample).to_le_bytes());
        out.extend_from_slice(b"data"); // subchunk2Id
        out.extend_from_slice(&entry.data_size.to_le_bytes());
        out
    }
}

// ---------------------------------------------------------------------------
// BankMapFile / BankMapFileEntry
// ---------------------------------------------------------------------------

/// Порт `BankMapFileEntry.BankFlag`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BankFlag {
    Resident,
    Streamed,
    SoundFont,
    MpegCompressed,
}

impl BankFlag {
    pub fn value(self) -> u8 {
        match self {
            BankFlag::Resident => 0x01,
            BankFlag::Streamed => 0x02,
            BankFlag::SoundFont => 0x04,
            BankFlag::MpegCompressed => 0x20,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            BankFlag::Resident => "RESIDENT",
            BankFlag::Streamed => "STREAMED",
            BankFlag::SoundFont => "SOUNDFONT",
            BankFlag::MpegCompressed => "MPEG_COMPRESSED",
        }
    }
}

/// Порт `EnumSet<BankFlag>`: храним только описанные биты, как
/// `ConversionUtils.parseFlagValue` (неизвестные биты отбрасываются).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct BankFlags {
    bits: u8,
}

impl BankFlags {
    const KNOWN_MASK: u8 = 0x01 | 0x02 | 0x04 | 0x20;

    pub fn from_raw(raw: u8) -> Self {
        Self {
            bits: raw & Self::KNOWN_MASK,
        }
    }

    pub fn raw(self) -> u8 {
        self.bits
    }

    pub fn contains(self, flag: BankFlag) -> bool {
        self.bits & flag.value() == flag.value()
    }

    pub fn is_empty(self) -> bool {
        self.bits == 0
    }

    pub fn iter(self) -> impl Iterator<Item = BankFlag> {
        [
            BankFlag::Resident,
            BankFlag::Streamed,
            BankFlag::SoundFont,
            BankFlag::MpegCompressed,
        ]
        .into_iter()
        .filter(move |flag| self.contains(*flag))
    }
}

/// Порт `BankMapFileEntry`. Запись занимает 11 байт.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BankMapFileEntry {
    /// Runtime handle; в файле обычно `0xFFFFFFFF`.
    pub archive_handle: u32,
    pub ref_count: u8,
    /// Runtime-указатель; в файле «мусор».
    pub name_ptr: u32,
    pub flags: BankFlags,
    pub unused: u8,
    /// Заполняется из секции имён после записей.
    pub name: String,
}

impl BankMapFileEntry {
    pub fn is_resident(&self) -> bool {
        self.flags.contains(BankFlag::Resident)
    }
    pub fn is_streamed(&self) -> bool {
        self.flags.contains(BankFlag::Streamed)
    }
    pub fn is_sound_font(&self) -> bool {
        self.flags.contains(BankFlag::SoundFont)
    }
    pub fn is_mpeg_compressed(&self) -> bool {
        self.flags.contains(BankFlag::MpegCompressed)
    }
}

/// Порт `BankMapFile`.
#[derive(Debug, Clone, Default)]
pub struct BankMapFile {
    /// 0 или 1; не используется.
    pub unknown1: u32,
    /// 0, 32769, 0xFFFFFFFF; не используется.
    pub unknown2: u32,
    pub entries: Vec<BankMapFileEntry>,
}

const BANK_MAP_HEADER_ID: [u32; 4] = [0xE9612C01, 0x11D231D0, 0xA00009B4, 0x03F293C9];

impl BankMapFile {
    pub fn open(path: impl AsRef<Path>) -> Result<Self, SoundError> {
        Self::parse(&fs::read(path)?)
    }

    /// Порт `BankMapFile(Path)`.
    pub fn parse(data: &[u8]) -> Result<Self, SoundError> {
        let mut r = ByteReader::new(data);

        for id in BANK_MAP_HEADER_ID {
            if r.read_u32()? != id {
                return Err(SoundError::InvalidHeader("Bank.map"));
            }
        }

        let unknown1 = r.read_u32()?;
        let unknown2 = r.read_u32()?;
        let count = r.read_u32()? as usize;

        let mut entries = Vec::new();
        for _ in 0..count {
            // Каждая запись — 11 байт.
            let archive_handle = r.read_u32()?;
            let ref_count = r.read_u8()?;
            let name_ptr = r.read_u32()?;
            let flags = BankFlags::from_raw(r.read_u8()?);
            let unused = r.read_u8()?;

            entries.push(BankMapFileEntry {
                archive_handle,
                ref_count,
                name_ptr,
                flags,
                unused,
                name: String::new(),
            });
        }

        // После записей — имена: u32 длина (включая нулевой терминатор),
        // затем строка windows-1252. Java читает их из остатка файла.
        for entry in &mut entries {
            let length = r.read_u32()? as usize;
            entry.name = java_trim(&r.read_string(length)?).to_string();
        }

        Ok(Self {
            unknown1,
            unknown2,
            entries,
        })
    }
}

// ---------------------------------------------------------------------------
// SfxMapFile (SFX.map)
// ---------------------------------------------------------------------------

/// Порт `sound.sfx.SfxData`, 8 байт.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SfxData {
    pub index: u32,
    pub unknown2: [u8; 4],
}

/// Порт `sound.sfx.SfxSoundEntry`, 16 байт.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SfxSoundEntry {
    /// 1-based entry id in *.SDT file.
    pub index: u32,
    pub unknown1: u32,
    pub unknown2: u32,
    /// 1-based archive id in *BANK.map file.
    pub archive_id: u32,
}

/// Порт `sound.sfx.SfxEEEntry`, 42 байта заголовка + массивы.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SfxEEEntry {
    pub end_pointer_position: i32,
    pub unknown: [u8; 26],
    pub data_pointer_next: i32,
    pub sounds: Vec<SfxSoundEntry>,
    /// Java: `null`, если count == 0.
    pub data: Option<Vec<SfxData>>,
}

/// Порт `sound.sfx.SfxGroupEntry`, 20 байт заголовка + записи.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SfxGroupEntry {
    pub type_id: u32,
    pub unknown1: u32,
    pub unknown2: u32,
    pub unknown3: u32,
    pub entries: Vec<SfxEEEntry>,
}

/// Порт `sound.sfx.SfxMapFileEntry`, 24 байта заголовка + группы.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct SfxMapFileEntry {
    pub unknown1: u32,
    pub unknown2: u16,
    pub unknown3: u16,
    pub min_distance: f32,
    pub max_distance: f32,
    pub scale: f32,
    pub groups: Vec<SfxGroupEntry>,
}

/// Порт `sound.sfx.SfxMapFile` (`*SFX.map`).
#[derive(Debug, Clone, Default)]
pub struct SfxMapFile {
    /// Java хранит `int`; значения не используются.
    pub unknown1: i32,
    pub unknown2: i32,
    pub entries: Vec<SfxMapFileEntry>,
}

const SFX_MAP_HEADER_ID: [u32; 4] = [0xE9612C00, 0x11D231D0, 0xB00009B4, 0x03F293C9];

impl SfxMapFile {
    pub fn open(path: impl AsRef<Path>) -> Result<Self, SoundError> {
        Self::parse(&fs::read(path)?)
    }

    /// Порт `SfxMapFile(Path)`.
    pub fn parse(data: &[u8]) -> Result<Self, SoundError> {
        let mut r = ByteReader::new(data);

        for id in SFX_MAP_HEADER_ID {
            if r.read_u32()? != id {
                return Err(SoundError::InvalidHeader("SFX.map"));
            }
        }
        let unknown1 = r.read_i32()?;
        let unknown2 = r.read_i32()?;
        let count = r.read_u32()? as usize;

        // 24 байта на запись.
        let mut entries = Vec::with_capacity(count);
        for _ in 0..count {
            let groups_count = r.read_u32()? as usize;
            entries.push(SfxMapFileEntry {
                unknown1: r.read_u32()?,
                unknown2: r.read_u16()?,
                unknown3: r.read_u16()?,
                min_distance: r.read_f32()?,
                max_distance: r.read_f32()?,
                scale: r.read_f32()?,
                groups: vec![SfxGroupEntry::default(); groups_count],
            });
        }

        // 20 байт на группу.
        for entry in &mut entries {
            for group in &mut entry.groups {
                group.type_id = r.read_u32()?;
                let ee_count = r.read_u32()? as usize;
                group.unknown1 = r.read_u32()?;
                group.unknown2 = r.read_u32()?;
                group.unknown3 = r.read_u32()?;
                group.entries = vec![SfxEEEntry::default(); ee_count];
            }
        }

        // Заголовки EE, затем звуки и данные.
        for entry in &mut entries {
            for group in &mut entry.groups {
                for ee in &mut group.entries {
                    let sounds_count = r.read_u32()? as usize;
                    let data_count = r.read_u32()? as usize;
                    ee.end_pointer_position = r.read_i32()?;
                    ee.unknown.copy_from_slice(r.read_bytes(26)?);
                    ee.data_pointer_next = r.read_i32()?;
                    ee.sounds = vec![SfxSoundEntry::default(); sounds_count];
                    ee.data = if data_count != 0 {
                        Some(vec![SfxData::default(); data_count])
                    } else {
                        None
                    };
                }
            }
        }

        for entry in &mut entries {
            for group in &mut entry.groups {
                for ee in &mut group.entries {
                    for sound in &mut ee.sounds {
                        sound.index = r.read_u32()?;
                        sound.unknown1 = r.read_u32()?;
                        sound.unknown2 = r.read_u32()?;
                        sound.archive_id = r.read_u32()?;
                    }
                    if let Some(data) = &mut ee.data {
                        for item in data {
                            item.index = r.read_u32()?;
                            item.unknown2.copy_from_slice(r.read_bytes(4)?);
                        }
                    }
                }
            }
        }

        Ok(Self {
            unknown1,
            unknown2,
            entries,
        })
    }
}

// ---------------------------------------------------------------------------
// SFFile / SFChunk (SoundFont 2)
// ---------------------------------------------------------------------------

/// Порт `SFChunk.Type`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SfType {
    Riff,
    List,
}

impl SfType {
    fn from_code(code: &str) -> Option<Self> {
        Some(match code {
            "RIFF" => SfType::Riff,
            "LIST" => SfType::List,
            _ => return None,
        })
    }
}

/// Порт `SFChunk.SubType`. Порядок и написание кодов сохранены.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SfSubType {
    Sfbk,
    Info,
    Ifil,
    Iver,
    Inam,
    Isng,
    Irom,
    Iprd,
    Ieng,
    Isft,
    Icrd,
    Icmt,
    Icop,
    Sdta,
    Smpl,
    Pdta,
    Phdr,
    Pbag,
    Pmod,
    Pgen,
    Inst,
    Ibag,
    Imod,
    Igen,
    Shdr,
}

impl SfSubType {
    pub fn code(self) -> &'static str {
        match self {
            SfSubType::Sfbk => "sfbk",
            SfSubType::Info => "INFO",
            SfSubType::Ifil => "ifil",
            SfSubType::Iver => "iver",
            SfSubType::Inam => "INAM",
            SfSubType::Isng => "isng",
            SfSubType::Irom => "irom",
            SfSubType::Iprd => "IPRD",
            SfSubType::Ieng => "IENG",
            SfSubType::Isft => "ISFT",
            SfSubType::Icrd => "ICRD",
            SfSubType::Icmt => "ICMT",
            SfSubType::Icop => "ICOP",
            SfSubType::Sdta => "sdta",
            SfSubType::Smpl => "smpl",
            SfSubType::Pdta => "pdta",
            SfSubType::Phdr => "phdr",
            SfSubType::Pbag => "pbag",
            SfSubType::Pmod => "pmod",
            SfSubType::Pgen => "pgen",
            SfSubType::Inst => "inst",
            SfSubType::Ibag => "ibag",
            SfSubType::Imod => "imod",
            SfSubType::Igen => "igen",
            SfSubType::Shdr => "shdr",
        }
    }

    fn from_code(code: &str) -> Option<Self> {
        Some(match code {
            "sfbk" => SfSubType::Sfbk,
            "INFO" => SfSubType::Info,
            "ifil" => SfSubType::Ifil,
            "iver" => SfSubType::Iver,
            "INAM" => SfSubType::Inam,
            "isng" => SfSubType::Isng,
            "irom" => SfSubType::Irom,
            "IPRD" => SfSubType::Iprd,
            "IENG" => SfSubType::Ieng,
            "ISFT" => SfSubType::Isft,
            "ICRD" => SfSubType::Icrd,
            "ICMT" => SfSubType::Icmt,
            "ICOP" => SfSubType::Icop,
            "sdta" => SfSubType::Sdta,
            "smpl" => SfSubType::Smpl,
            "pdta" => SfSubType::Pdta,
            "phdr" => SfSubType::Phdr,
            "pbag" => SfSubType::Pbag,
            "pmod" => SfSubType::Pmod,
            "pgen" => SfSubType::Pgen,
            "inst" => SfSubType::Inst,
            "ibag" => SfSubType::Ibag,
            "imod" => SfSubType::Imod,
            "igen" => SfSubType::Igen,
            "shdr" => SfSubType::Shdr,
            _ => return None,
        })
    }

    fn is_string_info(self) -> bool {
        matches!(
            self,
            SfSubType::Isng
                | SfSubType::Irom
                | SfSubType::Inam
                | SfSubType::Icrd
                | SfSubType::Ieng
                | SfSubType::Iprd
                | SfSubType::Icop
                | SfSubType::Icmt
                | SfSubType::Isft
        )
    }
}

/// Порт `SFSampleLink` (`sfSampleType`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SfSampleLink {
    MonoSample,
    RightSample,
    LeftSample,
    LinkedSample,
    RomMonoSample,
    RomRightSample,
    RomLeftSample,
    RomLinkedSample,
}

impl SfSampleLink {
    pub fn from_value(value: u16) -> Option<Self> {
        Some(match value {
            1 => SfSampleLink::MonoSample,
            2 => SfSampleLink::RightSample,
            4 => SfSampleLink::LeftSample,
            8 => SfSampleLink::LinkedSample,
            0x8001 => SfSampleLink::RomMonoSample,
            0x8002 => SfSampleLink::RomRightSample,
            0x8004 => SfSampleLink::RomLeftSample,
            0x8008 => SfSampleLink::RomLinkedSample,
            _ => return None,
        })
    }
}

/// Порт `SFChunk.Generators`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[derive(Default)]
pub enum SfGeneratorKind {
    #[default]
    StartAddrsOffset,
    EndAddrsOffset,
    StartloopAddrsOffset,
    EndloopAddrsOffset,
    StartAddrsCoarseOffset,
    ModLfoToPitch,
    VibLfoToPitch,
    ModEnvToPitch,
    InitialFilterFc,
    InitialFilterQ,
    ModLfoToFilterFc,
    ModEnvToFilterFc,
    EndAddrsCoarseOffset,
    ModLfoToVolume,
    Unused1,
    ChorusEffectsSend,
    ReverbEffectsSend,
    Pan,
    Unused2,
    Unused3,
    Unused4,
    DelayModLfo,
    FreqModLfo,
    DelayVibLfo,
    FreqVibLfo,
    DelayModEnv,
    AttackModEnv,
    HoldModEnv,
    DecayModEnv,
    SustainModEnv,
    ReleaseModEnv,
    KeynumToModEnvHold,
    KeynumToModEnvDecay,
    DelayVolEnv,
    AttackVolEnv,
    HoldVolEnv,
    DecayVolEnv,
    SustainVolEnv,
    ReleaseVolEnv,
    KeynumToVolEnvHold,
    KeynumToVolEnvDecay,
    Instrument,
    Reserved1,
    KeyRange,
    VelRange,
    StartloopAddrsCoarseOffset,
    Keynum,
    Velocity,
    InitialAttenuation,
    Reserved2,
    EndloopAddrsCoarseOffset,
    CoarseTune,
    FineTune,
    SampleId,
    SampleModes,
    Reserved3,
    ScaleTuning,
    ExclusiveClass,
    OverridingRootKey,
    Unused5,
    EndOper,
    Other(u16),
}

impl SfGeneratorKind {
    pub fn from_value(value: u16) -> Self {
        match value {
            0 => SfGeneratorKind::StartAddrsOffset,
            1 => SfGeneratorKind::EndAddrsOffset,
            2 => SfGeneratorKind::StartloopAddrsOffset,
            3 => SfGeneratorKind::EndloopAddrsOffset,
            4 => SfGeneratorKind::StartAddrsCoarseOffset,
            5 => SfGeneratorKind::ModLfoToPitch,
            6 => SfGeneratorKind::VibLfoToPitch,
            7 => SfGeneratorKind::ModEnvToPitch,
            8 => SfGeneratorKind::InitialFilterFc,
            9 => SfGeneratorKind::InitialFilterQ,
            10 => SfGeneratorKind::ModLfoToFilterFc,
            11 => SfGeneratorKind::ModEnvToFilterFc,
            12 => SfGeneratorKind::EndAddrsCoarseOffset,
            13 => SfGeneratorKind::ModLfoToVolume,
            14 => SfGeneratorKind::Unused1,
            15 => SfGeneratorKind::ChorusEffectsSend,
            16 => SfGeneratorKind::ReverbEffectsSend,
            17 => SfGeneratorKind::Pan,
            18 => SfGeneratorKind::Unused2,
            19 => SfGeneratorKind::Unused3,
            20 => SfGeneratorKind::Unused4,
            21 => SfGeneratorKind::DelayModLfo,
            22 => SfGeneratorKind::FreqModLfo,
            23 => SfGeneratorKind::DelayVibLfo,
            24 => SfGeneratorKind::FreqVibLfo,
            25 => SfGeneratorKind::DelayModEnv,
            26 => SfGeneratorKind::AttackModEnv,
            27 => SfGeneratorKind::HoldModEnv,
            28 => SfGeneratorKind::DecayModEnv,
            29 => SfGeneratorKind::SustainModEnv,
            30 => SfGeneratorKind::ReleaseModEnv,
            31 => SfGeneratorKind::KeynumToModEnvHold,
            32 => SfGeneratorKind::KeynumToModEnvDecay,
            33 => SfGeneratorKind::DelayVolEnv,
            34 => SfGeneratorKind::AttackVolEnv,
            35 => SfGeneratorKind::HoldVolEnv,
            36 => SfGeneratorKind::DecayVolEnv,
            37 => SfGeneratorKind::SustainVolEnv,
            38 => SfGeneratorKind::ReleaseVolEnv,
            39 => SfGeneratorKind::KeynumToVolEnvHold,
            40 => SfGeneratorKind::KeynumToVolEnvDecay,
            41 => SfGeneratorKind::Instrument,
            42 => SfGeneratorKind::Reserved1,
            43 => SfGeneratorKind::KeyRange,
            44 => SfGeneratorKind::VelRange,
            45 => SfGeneratorKind::StartloopAddrsCoarseOffset,
            46 => SfGeneratorKind::Keynum,
            47 => SfGeneratorKind::Velocity,
            48 => SfGeneratorKind::InitialAttenuation,
            49 => SfGeneratorKind::Reserved2,
            50 => SfGeneratorKind::EndloopAddrsCoarseOffset,
            51 => SfGeneratorKind::CoarseTune,
            52 => SfGeneratorKind::FineTune,
            53 => SfGeneratorKind::SampleId,
            54 => SfGeneratorKind::SampleModes,
            55 => SfGeneratorKind::Reserved3,
            56 => SfGeneratorKind::ScaleTuning,
            57 => SfGeneratorKind::ExclusiveClass,
            58 => SfGeneratorKind::OverridingRootKey,
            59 => SfGeneratorKind::Unused5,
            60 => SfGeneratorKind::EndOper,
            other => SfGeneratorKind::Other(other),
        }
    }
}

/// Порт `SFChunk.Modulators`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[derive(Default)]
pub enum SfModulatorKind {
    #[default]
    NoController,
    NoteOnVelocity,
    NoteOnKeyNumber,
    PolyPressure,
    ChannelPressure,
    PitchWheel,
    PitchWheelSensitivity,
    Link,
    Other(u16),
}

impl SfModulatorKind {
    pub fn from_value(value: u16) -> Self {
        match value {
            0 => SfModulatorKind::NoController,
            2 => SfModulatorKind::NoteOnVelocity,
            3 => SfModulatorKind::NoteOnKeyNumber,
            10 => SfModulatorKind::PolyPressure,
            13 => SfModulatorKind::ChannelPressure,
            14 => SfModulatorKind::PitchWheel,
            16 => SfModulatorKind::PitchWheelSensitivity,
            127 => SfModulatorKind::Link,
            other => SfModulatorKind::Other(other),
        }
    }
}

/// Порт `SFChunk.ModulatorTypes`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[derive(Default)]
pub enum SfModulatorType {
    #[default]
    Linear,
    Concave,
    Convex,
    Switch,
    Other(u16),
}

impl SfModulatorType {
    pub fn from_value(value: u16) -> Self {
        match value {
            0 => SfModulatorType::Linear,
            1 => SfModulatorType::Concave,
            2 => SfModulatorType::Convex,
            3 => SfModulatorType::Switch,
            other => SfModulatorType::Other(other),
        }
    }
}

/// Порт `SFChunk.Transforms`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[derive(Default)]
pub enum SfTransformKind {
    #[default]
    Linear,
    Absolute,
    Other(u16),
}

impl SfTransformKind {
    pub fn from_value(value: u16) -> Self {
        match value {
            0 => SfTransformKind::Linear,
            2 => SfTransformKind::Absolute,
            other => SfTransformKind::Other(other),
        }
    }
}

/// Порт `sfVersionTag` (`<iver-rec>` / `ifil`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SfVersionTag {
    pub major: i16,
    pub minor: i16,
}

/// Порт `sfPresetHeader` (`<phdr-rec>`), 38 байт.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SfPresetHeader {
    pub name: String,
    pub w_preset: u16,
    pub w_bank: u16,
    pub w_preset_bag_ndx: u16,
    pub dw_library: u32,
    pub dw_genre: u32,
    pub dw_morphology: u32,
}

/// Порт `sfPresetBag` (`<pbag-rec>`), 4 байта.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SfPresetBag {
    pub w_gen_ndx: u16,
    pub w_mod_ndx: u16,
}

/// Порт `sfInst` (`<inst-rec>`), 22 байта.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SfInst {
    pub name: String,
    pub w_inst_bag_ndx: u16,
}

/// Порт `sfInstBag` (`<ibag-rec>`), 4 байта.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SfInstBag {
    pub w_inst_gen_ndx: u16,
    pub w_inst_mod_ndx: u16,
}

/// Порт `rangesType`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SfRanges {
    pub by_lo: u8,
    pub by_hi: u8,
}

/// Порт `genAmountType`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SfGenAmount {
    pub ranges: SfRanges,
    pub sh_amount: i16,
    pub w_amount: u16,
}

/// Порт `SFModulator`. Поля извлечены из 16-битного слова по стандарту SF2:
/// index — биты 0..6, cc — бит 7, d — бит 8, p — бит 9, type — биты 10..15.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SfModulator {
    pub kind: SfModulatorKind,
    pub cc: bool,
    pub d: bool,
    pub p: bool,
    pub mod_type: SfModulatorType,
}



/// Порт `SFGenerator`. `b_type` — 6-битное значение без преобразования в enum.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SfGenerator {
    pub kind: SfGeneratorKind,
    pub cc: bool,
    pub d: bool,
    pub p: bool,
    pub b_type: u8,
}


/// Порт `SFTransform`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SfTransform {
    pub kind: SfTransformKind,
    pub cc: bool,
    pub d: bool,
    pub p: bool,
    pub b_type: u8,
}


/// Порт `sfModList` (`<pmod-rec>`), 10 байт.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SfModList {
    pub sf_mod_src_oper: SfModulator,
    pub sf_mod_dest_oper: SfGenerator,
    pub mod_amount: i16,
    pub sf_mod_amt_src_oper: SfModulator,
    pub sf_mod_trans_oper: SfTransform,
}

/// Порт `sfGenList` (`<pgen-rec>`), 8 байт.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SfGenList {
    pub sf_gen_oper: SfGenerator,
    pub gen_amount: SfGenAmount,
}

/// Порт `sfInstModList` (`<imod-rec>`), 10 байт.
pub type SfInstModList = SfModList;

/// Порт `sfInstGenList` (`<igen-rec>`), 8 байт.
pub type SfInstGenList = SfGenList;

/// Порт `sfSample` (`<shdr-rec>`), 46 байт.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SfSample {
    pub name: String,
    pub dw_start: u32,
    pub dw_end: u32,
    pub dw_startloop: u32,
    pub dw_endloop: u32,
    pub dw_sample_rate: u32,
    pub by_original_key: u8,
    pub ch_correction: i8,
    pub w_sample_link: u16,
    pub sf_sample_type: Option<SfSampleLink>,
}

/// Содержимое листового чанка. Аналог `List<Object> data` из Java, но с
/// типизированными вариантами по подтипу.
#[derive(Debug, Clone, PartialEq)]
#[derive(Default)]
pub enum SfData {
    #[default]
    None,
    Strings(Vec<String>),
    Shorts(Vec<i16>),
    VersionTags(Vec<SfVersionTag>),
    PresetHeaders(Vec<SfPresetHeader>),
    PresetBags(Vec<SfPresetBag>),
    ModLists(Vec<SfModList>),
    GenLists(Vec<SfGenList>),
    Insts(Vec<SfInst>),
    InstBags(Vec<SfInstBag>),
    InstModLists(Vec<SfInstModList>),
    InstGenLists(Vec<SfInstGenList>),
    Samples(Vec<SfSample>),
}


/// Порт `SFChunk`.
#[derive(Debug, Clone, Default)]
pub struct SfChunk {
    pub chunk_type: Option<SfType>,
    pub sub_type: Option<SfSubType>,
    /// Объявленный размер тела чанка в байтах (как `size` в Java).
    pub size: u32,
    pub data: SfData,
    /// Дочерние чанки контейнера. Java использует `HashMap<SubType, SFChunk>`;
    /// `IndexMap` сохраняет порядок файла и семантику перезаписи по ключу.
    pub children: IndexMap<SfSubType, SfChunk>,
}

/// Порт `SFFile`.
#[derive(Debug, Clone)]
pub struct SfFile {
    pub chunk: SfChunk,
}

impl SfFile {
    pub fn open(path: impl AsRef<Path>) -> Result<Self, SoundError> {
        Self::parse(&fs::read(path)?)
    }

    /// Порт `SFFile(Path)`.
    pub fn parse(data: &[u8]) -> Result<Self, SoundError> {
        let (chunk, _) = SfChunk::parse_at(data, 0, 0)?;
        Ok(Self { chunk })
    }
}

impl SfChunk {
    /// Читает чанк с абсолютного смещения `start`, возвращает чанк и позицию
    /// сразу после его тела.
    fn parse_at(data: &[u8], start: usize, depth: usize) -> Result<(Self, usize), SoundError> {
        const MAX_DEPTH: usize = 64;
        if depth > MAX_DEPTH {
            return Err(SoundError::Other("SF2 chunk nesting too deep".into()));
        }

        let mut r = ByteReader::new(data);
        r.set_position(start)?;

        let code = decode_windows_1252(r.read_bytes(4)?);
        let size = r.read_u32()? as usize;
        let body_start = r.position();
        let body_end = body_start
            .checked_add(size)
            .ok_or_else(|| SoundError::Other("SF2 chunk size overflow".into()))?;
        if body_end > data.len() {
            return Err(SoundError::Other(format!(
                "SF2 chunk {code:?} at {start} declares {size} byte(s), file ends at {}",
                data.len()
            )));
        }
        let body = &data[body_start..body_end];

        if let Some(chunk_type) = SfType::from_code(&code) {
            // Контейнер: первые 4 байта тела — подтип, далее вложенные чанки.
            let mut br = ByteReader::new(body);
            let sub_code = decode_windows_1252(br.read_bytes(4)?);
            let sub_type = SfSubType::from_code(&sub_code)
                .ok_or_else(|| SoundError::UnsupportedChunk(sub_code.clone()))?;

            let mut children = IndexMap::new();
            let mut pos = 4usize;
            while pos < body.len() {
                let child_start = body_start + pos;
                if child_start + 8 > body_end {
                    return Err(SoundError::Other(format!(
                        "SF2 {sub_code} chunk at {start} has {pos} byte(s) of trailing data"
                    )));
                }
                let (child, child_end) = SfChunk::parse_at(data, child_start, depth + 1)?;
                let child_sub = child
                    .sub_type
                    .ok_or_else(|| SoundError::Other("SF2 child without subtype".into()))?;
                children.insert(child_sub, child);

                let mut consumed = child_end - body_start;
                // RIFF: чанки выровнены по 2 байта.
                if consumed % 2 == 1 {
                    consumed += 1;
                }
                if consumed <= pos {
                    return Err(SoundError::Other("SF2 chunk made no progress".into()));
                }
                pos = consumed;
            }

            Ok((
                Self {
                    chunk_type: Some(chunk_type),
                    sub_type: Some(sub_type),
                    size: size as u32,
                    data: SfData::None,
                    children,
                },
                body_end,
            ))
        } else {
            // Листовой чанк: тело целиком является данными.
            let sub_type = SfSubType::from_code(&code)
                .ok_or_else(|| SoundError::UnsupportedChunk(code.clone()))?;
            let parsed = parse_leaf_data(sub_type, body)?;
            Ok((
                Self {
                    chunk_type: None,
                    sub_type: Some(sub_type),
                    size: size as u32,
                    data: parsed,
                    children: IndexMap::new(),
                },
                body_end,
            ))
        }
    }

    pub fn child(&self, sub_type: SfSubType) -> Option<&SfChunk> {
        self.children.get(&sub_type)
    }
}

/// Порт `readVaryingLengthString(length)`: `length` байт, обрезать по первому
/// нулю, декодировать windows-1252.
fn read_varying_string(r: &mut ByteReader, length: usize) -> Result<String, SoundError> {
    let bytes = r.read_bytes(length)?;
    let end = bytes.iter().position(|&b| b == 0).unwrap_or(bytes.len());
    Ok(decode_windows_1252(&bytes[..end]))
}

/// Порт `ConversionUtils.bits`, но с корректным извлечением из 16-битного
/// слова (в Java helper рассчитан на 32-битное слово).
fn bits16(value: u16, offset: u32, length: u32) -> u16 {
    (value >> offset) & ((1u16 << length) - 1)
}

fn read_sf_modulator(r: &mut ByteReader) -> Result<SfModulator, SoundError> {
    let bits = r.read_u16()?;
    Ok(SfModulator {
        kind: SfModulatorKind::from_value(bits16(bits, 0, 7)),
        cc: bits16(bits, 7, 1) == 1,
        d: bits16(bits, 8, 1) == 1,
        p: bits16(bits, 9, 1) == 1,
        mod_type: SfModulatorType::from_value(bits16(bits, 10, 6)),
    })
}

fn read_sf_generator(r: &mut ByteReader) -> Result<SfGenerator, SoundError> {
    let bits = r.read_u16()?;
    Ok(SfGenerator {
        kind: SfGeneratorKind::from_value(bits16(bits, 0, 7)),
        cc: bits16(bits, 7, 1) == 1,
        d: bits16(bits, 8, 1) == 1,
        p: bits16(bits, 9, 1) == 1,
        b_type: bits16(bits, 10, 6) as u8,
    })
}

fn read_sf_transform(r: &mut ByteReader) -> Result<SfTransform, SoundError> {
    let bits = r.read_u16()?;
    Ok(SfTransform {
        kind: SfTransformKind::from_value(bits16(bits, 0, 7)),
        cc: bits16(bits, 7, 1) == 1,
        d: bits16(bits, 8, 1) == 1,
        p: bits16(bits, 9, 1) == 1,
        b_type: bits16(bits, 10, 6) as u8,
    })
}

fn read_sf_gen_amount(r: &mut ByteReader) -> Result<SfGenAmount, SoundError> {
    Ok(SfGenAmount {
        ranges: SfRanges {
            by_lo: r.read_u8()?,
            by_hi: r.read_u8()?,
        },
        sh_amount: r.read_u16()? as i16,
        w_amount: r.read_u16()?,
    })
}

fn read_sf_mod_list(r: &mut ByteReader) -> Result<SfModList, SoundError> {
    Ok(SfModList {
        sf_mod_src_oper: read_sf_modulator(r)?,
        sf_mod_dest_oper: read_sf_generator(r)?,
        mod_amount: r.read_u16()? as i16,
        sf_mod_amt_src_oper: read_sf_modulator(r)?,
        sf_mod_trans_oper: read_sf_transform(r)?,
    })
}

fn read_sf_gen_list(r: &mut ByteReader) -> Result<SfGenList, SoundError> {
    Ok(SfGenList {
        sf_gen_oper: read_sf_generator(r)?,
        gen_amount: read_sf_gen_amount(r)?,
    })
}

fn read_sf_preset_header(r: &mut ByteReader) -> Result<SfPresetHeader, SoundError> {
    Ok(SfPresetHeader {
        name: read_varying_string(r, 20)?,
        w_preset: r.read_u16()?,
        w_bank: r.read_u16()?,
        w_preset_bag_ndx: r.read_u16()?,
        dw_library: r.read_u32()?,
        dw_genre: r.read_u32()?,
        dw_morphology: r.read_u32()?,
    })
}

fn read_sf_inst(r: &mut ByteReader) -> Result<SfInst, SoundError> {
    Ok(SfInst {
        name: read_varying_string(r, 20)?,
        w_inst_bag_ndx: r.read_u16()?,
    })
}

fn read_sf_sample(r: &mut ByteReader) -> Result<SfSample, SoundError> {
    let name = read_varying_string(r, 20)?;
    let dw_start = r.read_u32()?;
    let dw_end = r.read_u32()?;
    let dw_startloop = r.read_u32()?;
    let dw_endloop = r.read_u32()?;
    let dw_sample_rate = r.read_u32()?;
    let by_original_key = r.read_u8()?;
    let ch_correction = r.read_u8()? as i8;
    let w_sample_link = r.read_u16()?;
    let type_value = r.read_u16()?;
    Ok(SfSample {
        name,
        dw_start,
        dw_end,
        dw_startloop,
        dw_endloop,
        dw_sample_rate,
        by_original_key,
        ch_correction,
        w_sample_link,
        sf_sample_type: SfSampleLink::from_value(type_value),
    })
}

/// Порт `SFChunk` switch по `SubType` для листовых чанков.
fn parse_leaf_data(sub_type: SfSubType, body: &[u8]) -> Result<SfData, SoundError> {
    let mut r = ByteReader::new(body);

    if sub_type.is_string_info() {
        // Java: while (!isEOC) data.add(readString(size)); фактически одна
        // строка на весь объём тела.
        let text = decode_windows_1252(body);
        return Ok(SfData::Strings(vec![text]));
    }

    match sub_type {
        SfSubType::Smpl => {
            let mut values = Vec::new();
            while r.remaining() > 0 {
                values.push(r.read_u16()? as i16);
            }
            Ok(SfData::Shorts(values))
        }
        SfSubType::Ifil | SfSubType::Iver => {
            let mut values = Vec::new();
            while r.remaining() > 0 {
                values.push(SfVersionTag {
                    major: r.read_u16()? as i16,
                    minor: r.read_u16()? as i16,
                });
            }
            Ok(SfData::VersionTags(values))
        }
        SfSubType::Phdr => {
            let mut values = Vec::new();
            while r.remaining() > 0 {
                values.push(read_sf_preset_header(&mut r)?);
            }
            Ok(SfData::PresetHeaders(values))
        }
        SfSubType::Pbag => {
            let mut values = Vec::new();
            while r.remaining() > 0 {
                values.push(SfPresetBag {
                    w_gen_ndx: r.read_u16()?,
                    w_mod_ndx: r.read_u16()?,
                });
            }
            Ok(SfData::PresetBags(values))
        }
        SfSubType::Pmod => {
            let mut values = Vec::new();
            while r.remaining() > 0 {
                values.push(read_sf_mod_list(&mut r)?);
            }
            Ok(SfData::ModLists(values))
        }
        SfSubType::Pgen => {
            let mut values = Vec::new();
            while r.remaining() > 0 {
                values.push(read_sf_gen_list(&mut r)?);
            }
            Ok(SfData::GenLists(values))
        }
        SfSubType::Inst => {
            let mut values = Vec::new();
            while r.remaining() > 0 {
                values.push(read_sf_inst(&mut r)?);
            }
            Ok(SfData::Insts(values))
        }
        SfSubType::Ibag => {
            let mut values = Vec::new();
            while r.remaining() > 0 {
                values.push(SfInstBag {
                    w_inst_gen_ndx: r.read_u16()?,
                    w_inst_mod_ndx: r.read_u16()?,
                });
            }
            Ok(SfData::InstBags(values))
        }
        SfSubType::Imod => {
            let mut values = Vec::new();
            while r.remaining() > 0 {
                values.push(read_sf_mod_list(&mut r)?);
            }
            Ok(SfData::InstModLists(values))
        }
        SfSubType::Igen => {
            let mut values = Vec::new();
            while r.remaining() > 0 {
                values.push(read_sf_gen_list(&mut r)?);
            }
            Ok(SfData::InstGenLists(values))
        }
        SfSubType::Shdr => {
            let mut values = Vec::new();
            while r.remaining() > 0 {
                values.push(read_sf_sample(&mut r)?);
            }
            Ok(SfData::Samples(values))
        }
        _ => Ok(SfData::None),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn push_u32(out: &mut Vec<u8>, value: u32) {
        out.extend_from_slice(&value.to_le_bytes());
    }

    fn push_u16(out: &mut Vec<u8>, value: u16) {
        out.extend_from_slice(&value.to_le_bytes());
    }

    #[allow(clippy::too_many_arguments)]
    fn sdt_entry(
        header_size: u32,
        data_size: u32,
        name: &str,
        sample_rate: u16,
        bits_per_sample: u8,
        sound_type: u8,
        unknown3: u32,
        n_samples: u32,
        unknown4: u32,
    ) -> Vec<u8> {
        let mut out = Vec::new();
        push_u32(&mut out, header_size);
        push_u32(&mut out, data_size);
        let mut name_bytes = [0u8; 16];
        let bytes = name.as_bytes();
        name_bytes[..bytes.len().min(16)].copy_from_slice(&bytes[..bytes.len().min(16)]);
        out.extend_from_slice(&name_bytes);
        push_u16(&mut out, sample_rate);
        out.push(bits_per_sample);
        out.push(sound_type);
        push_u32(&mut out, unknown3);
        push_u32(&mut out, n_samples);
        push_u32(&mut out, unknown4);
        assert_eq!(out.len(), 40);
        out
    }

    #[test]
    fn sdt_reads_header_offsets_and_entries_in_order() {
        let count = 2u32;
        let first_offset = 4 + 2 * 4; // 12
        let second_offset = first_offset + 40; // 52

        let mut data = Vec::new();
        push_u32(&mut data, count);
        push_u32(&mut data, first_offset);
        push_u32(&mut data, second_offset);
        // Первая запись с dataSize == 0 — null в Java.
        data.extend(sdt_entry(40, 0, "Blank", 22050, 16, 0, 0, 0, 0));
        // headerSize намеренно отличается от 40: dataOffset всё равно
        // вычисляется как позиция после 40 прочитанных байт.
        data.extend(sdt_entry(32, 3, " Test.WAV ", 8000, 8, 2, 7, 11, 9));
        data.extend([0xAA, 0xBB, 0xCC]);

        let sdt = SdtFile::parse(&data).unwrap();
        assert_eq!(sdt.entries.len(), 2);
        assert!(sdt.entries[0].is_none());

        let entry = sdt.entries[1].as_ref().unwrap();
        assert_eq!(entry.header_size, 32);
        assert_eq!(entry.data_size, 3);
        assert_eq!(entry.name, "Test.WAV");
        assert_eq!(entry.sample_rate, 8000);
        assert_eq!(entry.bits_per_sample, 8);
        assert_eq!(entry.sound_type, Some(SoundType::WavMono));
        assert_eq!(entry.unknown3, 7);
        assert_eq!(entry.n_samples, 11);
        assert_eq!(entry.unknown4, 9);
        assert_eq!(entry.data_offset, (second_offset + 40) as u64);
        assert_eq!(sdt.iter_entries().count(), 1);
    }

    #[test]
    fn sdt_unknown_sound_type_is_none() {
        let mut data = Vec::new();
        push_u32(&mut data, 1);
        push_u32(&mut data, 12);
        data.extend([0u8; 4]); // выравнивание до смещения 12
        data.extend(sdt_entry(40, 1, "x", 1, 1, 99, 0, 0, 0));

        let sdt = SdtFile::parse(&data).unwrap();
        let entry = sdt.entries[0].as_ref().unwrap();
        assert_eq!(entry.sound_type, None);
    }

    #[test]
    fn sdt_empty_file_is_error() {
        assert!(matches!(SdtFile::parse(&[]), Err(SoundError::Eof { .. })));
    }

    /// `SFChunk.Generators`: 55 — это `reserved3`, а не «прочее».
    #[test]
    fn sf_generator_55_is_reserved3() {
        assert_eq!(SfGeneratorKind::from_value(55), SfGeneratorKind::Reserved3);
        assert_eq!(SfGeneratorKind::from_value(54), SfGeneratorKind::SampleModes);
        assert_eq!(SfGeneratorKind::from_value(56), SfGeneratorKind::ScaleTuning);
        // Неизвестный номер остаётся в Other.
        assert_eq!(SfGeneratorKind::from_value(99), SfGeneratorKind::Other(99));
    }

    #[test]
    fn sdt_truncated_offset_table_is_error() {
        let mut data = Vec::new();
        push_u32(&mut data, 2);
        push_u32(&mut data, 12);
        assert!(matches!(SdtFile::parse(&data), Err(SoundError::Eof { .. })));
    }

    fn bank_map_fixture() -> Vec<u8> {
        let mut out = Vec::new();
        for id in BANK_MAP_HEADER_ID {
            push_u32(&mut out, id);
        }
        push_u32(&mut out, 1); // unknown1
        push_u32(&mut out, 0xFFFF_FFFF); // unknown2
        push_u32(&mut out, 2); // count

        // Запись 1: 11 байт.
        push_u32(&mut out, 0xFFFF_FFFF); // archiveHandle
        out.push(24); // refCount
        push_u32(&mut out, 0x1122_3344); // namePtr
        out.push(0x23); // RESIDENT | STREAMED | MPEG_COMPRESSED
        out.push(9); // unused

        // Запись 2.
        push_u32(&mut out, 7);
        out.push(0);
        push_u32(&mut out, 0);
        out.push(0x04); // SOUNDFONT
        out.push(0);

        // Имена.
        let name1 = b"Global\\Track_Zero\0";
        push_u32(&mut out, name1.len() as u32);
        out.extend_from_slice(name1);
        let name2 = b"Bile\0";
        push_u32(&mut out, name2.len() as u32);
        out.extend_from_slice(name2);

        out
    }

    #[test]
    fn bank_map_reads_header_entries_and_names() {
        let map = BankMapFile::parse(&bank_map_fixture()).unwrap();
        assert_eq!(map.unknown1, 1);
        assert_eq!(map.unknown2, 0xFFFF_FFFF);
        assert_eq!(map.entries.len(), 2);

        let e = &map.entries[0];
        assert_eq!(e.archive_handle, 0xFFFF_FFFF);
        assert_eq!(e.ref_count, 24);
        assert_eq!(e.name_ptr, 0x1122_3344);
        assert_eq!(e.unused, 9);
        assert!(e.is_resident());
        assert!(e.is_streamed());
        assert!(!e.is_sound_font());
        assert!(e.is_mpeg_compressed());
        assert_eq!(e.name, "Global\\Track_Zero");

        let e = &map.entries[1];
        assert_eq!(e.archive_handle, 7);
        assert_eq!(e.ref_count, 0);
        assert!(!e.is_resident());
        assert!(e.is_sound_font());
        assert_eq!(e.name, "Bile");
    }

    #[test]
    fn bank_map_rejects_bad_header() {
        let mut data = bank_map_fixture();
        data[0] ^= 0xFF;
        assert!(matches!(
            BankMapFile::parse(&data),
            Err(SoundError::InvalidHeader("Bank.map"))
        ));
    }

    #[test]
    fn bank_map_empty_file_is_error() {
        assert!(matches!(
            BankMapFile::parse(&[]),
            Err(SoundError::Eof { .. })
        ));
    }

    fn sfx_map_fixture() -> Vec<u8> {
        let mut out = Vec::new();
        for id in SFX_MAP_HEADER_ID {
            push_u32(&mut out, id);
        }
        push_u32(&mut out, 0); // unknown1
        push_u32(&mut out, 0); // unknown2
        push_u32(&mut out, 1); // entries count

        // SfxMapFileEntry: 24 байта.
        push_u32(&mut out, 1); // groups count
        push_u32(&mut out, 7); // unknown1
        push_u16(&mut out, 2); // unknown2
        push_u16(&mut out, 3); // unknown3
        out.extend_from_slice(&1.5f32.to_le_bytes());
        out.extend_from_slice(&10.0f32.to_le_bytes());
        out.extend_from_slice(&0.25f32.to_le_bytes());

        // SfxGroupEntry: 20 байт.
        push_u32(&mut out, 36); // typeId
        push_u32(&mut out, 1); // EE count
        push_u32(&mut out, 11);
        push_u32(&mut out, 12);
        push_u32(&mut out, 13);

        // SfxEEEntry: 42 байта.
        push_u32(&mut out, 2); // sounds count
        push_u32(&mut out, 1); // data count
        push_u32(&mut out, (-1i32) as u32); // end_pointer_position
        out.extend_from_slice(&[0xAB; 26]); // unknown
        push_u32(&mut out, 123); // data_pointer_next

        // SfxSoundEntry × 2 (16 байт).
        for i in 0..2u32 {
            push_u32(&mut out, i + 1);
            push_u32(&mut out, 100 + i);
            push_u32(&mut out, 200 + i);
            push_u32(&mut out, 300 + i);
        }

        // SfxData × 1 (8 байт).
        push_u32(&mut out, 42);
        out.extend_from_slice(&[1, 2, 3, 4]);

        out
    }

    #[test]
    fn sfx_map_reads_nested_structure() {
        let map = SfxMapFile::parse(&sfx_map_fixture()).unwrap();
        assert_eq!(map.entries.len(), 1);

        let entry = &map.entries[0];
        assert_eq!(entry.unknown1, 7);
        assert_eq!((entry.unknown2, entry.unknown3), (2, 3));
        assert_eq!(entry.min_distance, 1.5);
        assert_eq!(entry.max_distance, 10.0);
        assert_eq!(entry.scale, 0.25);
        assert_eq!(entry.groups.len(), 1);

        let group = &entry.groups[0];
        assert_eq!(group.type_id, 36);
        assert_eq!((group.unknown1, group.unknown2, group.unknown3), (11, 12, 13));
        assert_eq!(group.entries.len(), 1);

        let ee = &group.entries[0];
        assert_eq!(ee.end_pointer_position, -1);
        assert_eq!(ee.unknown, [0xAB; 26]);
        assert_eq!(ee.data_pointer_next, 123);
        assert_eq!(ee.sounds.len(), 2);
        assert_eq!(ee.sounds[1].index, 2);
        assert_eq!(ee.sounds[1].archive_id, 301);
        let data = ee.data.as_ref().unwrap();
        assert_eq!(data.len(), 1);
        assert_eq!(data[0].index, 42);
        assert_eq!(data[0].unknown2, [1, 2, 3, 4]);
    }

    #[test]
    fn sfx_map_rejects_bad_header() {
        let mut data = sfx_map_fixture();
        data[0] ^= 0xFF;
        assert!(matches!(
            SfxMapFile::parse(&data),
            Err(SoundError::InvalidHeader("SFX.map"))
        ));
    }

    #[test]
    fn debug_real_sfx_map() {
        let Ok(path) = std::env::var("SFX_DEBUG") else {
            return;
        };
        let data = std::fs::read(path).unwrap();
        let mut r = ByteReader::new(&data);
        for _ in 0..4 {
            r.read_u32().unwrap();
        }
        let _u1 = r.read_i32().unwrap();
        let _u2 = r.read_i32().unwrap();
        let count = r.read_u32().unwrap();
        eprintln!("count={count}");
        let mut total_groups = 0usize;
        for i in 0..count {
            let gc = r.read_u32().unwrap();
            total_groups += gc as usize;
            if i < 5 {
                eprintln!("entry {i}: groups={gc}");
            }
            r.skip(4 + 2 + 2 + 12).unwrap();
        }
        eprintln!("total_groups={total_groups} pos={}", r.position());
        for i in 0..total_groups {
            let t = r.read_u32().unwrap();
            let ec = r.read_u32().unwrap();
            r.skip(12).unwrap();
            if i < 5 || ec > 1000 {
                eprintln!("group {i}: type={t} ee={ec} pos={}", r.position());
            }
        }
        eprintln!("after groups pos={} len={}", r.position(), data.len());
    }

    fn sf_chunk(code: &[u8; 4], body: &[u8]) -> Vec<u8> {
        assert_eq!(body.len() % 2, 0);
        let mut out = Vec::new();
        out.extend_from_slice(code);
        out.extend_from_slice(&(body.len() as u32).to_le_bytes());
        out.extend_from_slice(body);
        out
    }

    fn sf_fixture() -> Vec<u8> {
        let mut ifil_body = Vec::new();
        push_u16(&mut ifil_body, 2);
        push_u16(&mut ifil_body, 1);
        let ifil = sf_chunk(b"ifil", &ifil_body);

        let inam_body = b"User Bank\0";
        let inam = sf_chunk(b"INAM", inam_body);

        let mut info_body = Vec::new();
        info_body.extend_from_slice(b"INFO");
        info_body.extend_from_slice(&ifil);
        info_body.extend_from_slice(&inam);
        let list = sf_chunk(b"LIST", &info_body);

        let mut riff_body = Vec::new();
        riff_body.extend_from_slice(b"sfbk");
        riff_body.extend_from_slice(&list);
        sf_chunk(b"RIFF", &riff_body)
    }

    #[test]
    fn sf_parses_nested_riff_list_and_info_chunks() {
        let file = SfFile::parse(&sf_fixture()).unwrap();
        assert_eq!(file.chunk.chunk_type, Some(SfType::Riff));
        assert_eq!(file.chunk.sub_type, Some(SfSubType::Sfbk));

        let list = file.chunk.child(SfSubType::Info).unwrap();
        assert_eq!(list.chunk_type, Some(SfType::List));

        let ifil = list.child(SfSubType::Ifil).unwrap();
        assert_eq!(ifil.size, 4);
        assert_eq!(
            ifil.data,
            SfData::VersionTags(vec![SfVersionTag { major: 2, minor: 1 }])
        );

        let inam = list.child(SfSubType::Inam).unwrap();
        assert_eq!(inam.size, 10);
        assert_eq!(inam.data, SfData::Strings(vec!["User Bank\0".to_string()]));
    }

    #[test]
    fn sf_rejects_unknown_chunk_code() {
        let mut data = Vec::new();
        data.extend_from_slice(b"ZZZZ");
        push_u32(&mut data, 2);
        data.extend_from_slice(b"ab");
        assert!(matches!(
            SfFile::parse(&data),
            Err(SoundError::UnsupportedChunk(_))
        ));
    }

    #[test]
    fn sf_truncated_chunk_is_error() {
        let mut data = Vec::new();
        data.extend_from_slice(b"RIFF");
        push_u32(&mut data, 100);
        data.extend_from_slice(b"sfbk");
        assert!(matches!(SfFile::parse(&data), Err(SoundError::Other(_))));
    }

    fn sdt_entry_for(name: &str, sound_type: Option<SoundType>) -> SdtFileEntry {
        SdtFileEntry {
            header_size: 40,
            data_size: 1,
            name: name.to_string(),
            sample_rate: 22050,
            bits_per_sample: 16,
            sound_type,
            unknown3: 0,
            n_samples: 0,
            unknown4: 0,
            data_offset: 0,
        }
    }

    #[test]
    fn fixed_file_name_uses_native_separators_like_java() {
        let sep = std::path::MAIN_SEPARATOR;
        // Известное расширение: Java возвращает имя без изменений, кроме
        // convertFileSeparators (на Windows — '\').
        let entry = sdt_entry_for("Global/Track_Zero.WAV", Some(SoundType::WavMono));
        assert_eq!(
            entry.fixed_file_name().unwrap(),
            format!("Global{sep}Track_Zero.WAV")
        );
        // Без известного расширения частичное расширение отбрасывается.
        let entry = sdt_entry_for("Sound.wa", Some(SoundType::Mp2Mono));
        assert_eq!(entry.fixed_file_name().unwrap(), "Sound.mp2");
        // NONE — известный тип с пустым расширением, как Java: имя + '.'.
        let entry = sdt_entry_for("Blank", Some(SoundType::None));
        assert_eq!(entry.fixed_file_name().unwrap(), "Blank.");
    }

    #[test]
    fn fixed_file_name_unknown_type_is_error() {
        // Java упал бы с NPE на entry.getType().getExtension().
        let entry = sdt_entry_for("Broken", None);
        assert!(matches!(
            entry.fixed_file_name(),
            Err(SoundError::UnknownSoundType(_))
        ));
    }

    #[test]
    fn fixed_file_name_extension_must_follow_non_space_like_java_regex() {
        // Java regex `[^\s]+(\.(mp2|wav))$` не считает ".wav" расширением,
        // если перед точкой нет не-пробельного символа.
        let entry = sdt_entry_for(".wav", Some(SoundType::WavMono));
        assert_eq!(entry.fixed_file_name().unwrap(), ".wav");
    }

    // --- L10: порт SdtFile.getFileData/getFileHeader ---------------------

    #[test]
    fn sdt_file_data_slices_entry_bytes_like_java() {
        // Порт SdtFile.java:160-179: seek(dataOffset), read(dataSize).
        let count = 1u32;
        let entry_offset = 4 + 4; // заголовок + таблица смещений
        let mut data = Vec::new();
        push_u32(&mut data, count);
        push_u32(&mut data, entry_offset);
        data.extend(sdt_entry(40, 3, "Clip", 22050, 16, 2, 0, 0, 0));
        data.extend([0xAA, 0xBB, 0xCC]);
        data.extend([0xFF; 5]); // хвост за пределами записи

        let sdt = SdtFile::parse(&data).unwrap();
        let entry = sdt.entries[0].as_ref().unwrap();
        let clip = sdt.file_data(&data, entry).unwrap();
        assert_eq!(clip, &[0xAA, 0xBB, 0xCC]);
    }

    #[test]
    fn sdt_file_data_reports_eof_on_truncated_clip() {
        let count = 1u32;
        let entry_offset = 4 + 4;
        let mut data = Vec::new();
        push_u32(&mut data, count);
        push_u32(&mut data, entry_offset);
        data.extend(sdt_entry(40, 10, "Clip", 22050, 16, 2, 0, 0, 0));
        data.extend([0xAA, 0xBB]); // только 2 из 10 байтов

        let sdt = SdtFile::parse(&data).unwrap();
        let entry = sdt.entries[0].as_ref().unwrap();
        assert!(matches!(
            sdt.file_data(&data, entry),
            Err(SoundError::Eof { .. })
        ));
    }

    #[test]
    fn sdt_file_header_synthesizes_riff_for_wav_like_java() {
        // Порт SdtFile.java:214-260 для WAV_MONO: 44-байтовый RIFF/WAVE.
        let entry = SdtFileEntry {
            header_size: 40,
            data_size: 1000,
            name: "Clip".to_string(),
            sample_rate: 22050,
            bits_per_sample: 16,
            sound_type: Some(SoundType::WavMono),
            unknown3: 0,
            n_samples: 0,
            unknown4: 0,
            data_offset: 0,
        };
        let header = SdtFile::file_header(&entry);
        assert_eq!(header.len(), 44);
        assert_eq!(&header[..4], b"RIFF");
        // chunkSize = 44 - 8 + dataSize
        assert_eq!(&header[4..8], &1036u32.to_le_bytes());
        assert_eq!(&header[8..12], b"WAVE");
        assert_eq!(&header[12..16], b"fmt ");
        assert_eq!(&header[16..20], &16u32.to_le_bytes());
        assert_eq!(&header[20..22], &1u16.to_le_bytes()); // PCM
        assert_eq!(&header[22..24], &1u16.to_le_bytes()); // mono
        assert_eq!(&header[24..28], &22050u32.to_le_bytes());
        // byteRate = 22050 * 1 * 16 / 8
        assert_eq!(&header[28..32], &44100u32.to_le_bytes());
        // blockAlign = 1 * 16 / 8
        assert_eq!(&header[32..34], &2u16.to_le_bytes());
        assert_eq!(&header[34..36], &16u16.to_le_bytes());
        assert_eq!(&header[36..40], b"data");
        assert_eq!(&header[40..44], &1000u32.to_le_bytes());

        // WAV_STEREO: 2 канала, byteRate = 22050 * 2 * 16 / 8.
        let mut stereo = entry.clone();
        stereo.sound_type = Some(SoundType::WavStereo);
        let header = SdtFile::file_header(&stereo);
        assert_eq!(&header[22..24], &2u16.to_le_bytes());
        assert_eq!(&header[28..32], &88200u32.to_le_bytes());
        assert_eq!(&header[32..34], &4u16.to_le_bytes());
    }

    #[test]
    fn sdt_file_header_is_empty_for_non_wav_like_java() {
        // MP2 и неизвестный тип идут без заголовка (SdtFile.java:224-227).
        for sound_type in [
            None,
            Some(SoundType::Mp2Mono),
            Some(SoundType::Mp2Stereo),
            Some(SoundType::None),
        ] {
            let entry = SdtFileEntry {
                header_size: 40,
                data_size: 100,
                name: "Clip".to_string(),
                sample_rate: 22050,
                bits_per_sample: 16,
                sound_type,
                unknown3: 0,
                n_samples: 0,
                unknown4: 0,
                data_offset: 0,
            };
            assert!(SdtFile::file_header(&entry).is_empty());
        }
    }
}
