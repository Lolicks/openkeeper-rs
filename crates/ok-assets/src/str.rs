//! Порт `StrFile`/`MbToUniFile` (`toniarts.openkeeper.tools.convert.str`):
//! тексты интерфейса ("BFST") с мультибайтовой кодовой страницей ("BFMU").
//!
//! Оригинал: Copyright (C) 2014-2015 OpenKeeper, GPL-3.0-or-later.

use std::collections::BTreeMap;
use std::path::Path;

use thiserror::Error;

use crate::bytes::ByteReader;

#[derive(Error, Debug)]
pub enum StrError {
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
    #[error("Header should be \"{0}\" and it was \"{1}\"! Cancelling!")]
    BadHeader(String, String),
    #[error("Failed to encode entry #{0}!")]
    BadEntry(usize),
}

impl From<crate::bytes::UnexpectedEof> for StrError {
    fn from(e: crate::bytes::UnexpectedEof) -> Self {
        StrError::Io(std::io::Error::new(std::io::ErrorKind::UnexpectedEof, e.to_string()))
    }
}

/// Порт `MbToUniFile` — кодовая страница "BFMU" (MBToUni.dat).
pub struct MbToUniFile {
    pub single_count: u8,
    pub unknown1: u8,
    pub count1: u8,
    pub count2: u8,
    /// Символы UTF-16LE (порядок байтов файла).
    chars: Vec<u16>,
    threshold: usize,
    count: usize,
}

impl MbToUniFile {
    pub fn open(path: impl AsRef<Path>) -> Result<Self, StrError> {
        let data = std::fs::read(path)?;
        Self::parse(&data)
    }

    pub fn parse(data: &[u8]) -> Result<Self, StrError> {
        let mut r = ByteReader::new(data);
        let header = r.read_string(4)?;
        if header != "BFMU" {
            return Err(StrError::BadHeader("BFMU".into(), header));
        }
        let single_count = r.read_u8()?;
        let unknown1 = r.read_u8()?;
        let count1 = r.read_u8()?;
        let count2 = r.read_u8()?;
        let rest = r.read_bytes(r.remaining())?;

        let threshold = 255usize - single_count as usize;
        let count = (((count1 as usize - 1) + 257) * 255) - threshold * 254 + count2 as usize;

        // Java: ByteBuffer.asCharBuffer() — big-endian по умолчанию;
        // здесь данные файла little-endian (нативный порядок игры)
        let mut chars = Vec::with_capacity(rest.len() / 2);
        for pair in rest.chunks_exact(2) {
            chars.push(u16::from_le_bytes([pair[0], pair[1]]));
        }

        Ok(MbToUniFile {
            single_count,
            unknown1,
            count1,
            count2,
            chars,
            threshold,
            count,
        })
    }

    pub fn threshold(&self) -> usize {
        self.threshold
    }

    /// Порт `getCharacter(int index)`.
    pub fn character(&self, index: usize) -> char {
        if index < self.count {
            if let Some(c) = self.chars.get(index) {
                return char::from_u32(*c as u32).unwrap_or('\0');
            }
        }
        '\0'
    }
}

/// Порт `StrFile` — текстовые записи.
pub struct StrFile {
    pub entries: BTreeMap<usize, String>,
}

const STR_HEADER_SIZE: usize = 12;
const CHUNK_TYPE_END: u32 = 0;
const CHUNK_TYPE_STRING: u32 = 1;
const CHUNK_TYPE_PARAM: u32 = 2;

impl StrFile {
    /// Порт `StrFile(Path)`: кодовая страница берётся рядом (MBToUni.dat).
    pub fn open(path: impl AsRef<Path>) -> Result<Self, StrError> {
        let path = path.as_ref();
        let codepage = MbToUniFile::open(
            path.parent()
                .map(|p| p.join("MBToUni.dat"))
                .unwrap_or_else(|| "MBToUni.dat".into()),
        )?;
        let data = std::fs::read(path)?;
        Self::parse(&codepage, &data)
    }

    pub fn parse(codepage: &MbToUniFile, data: &[u8]) -> Result<Self, StrError> {
        let mut r = ByteReader::new(data);
        let header = r.read_string(4)?;
        if header != "BFST" {
            return Err(StrError::BadHeader("BFST".into(), header));
        }
        let _file_id = r.read_u32()?;
        let offsets_count = r.read_u32()? as usize;

        let offsets_chunk = r.read_bytes(offsets_count * 4)?;
        let mut offsets_r = ByteReader::new(offsets_chunk);
        let mut offsets = Vec::with_capacity(offsets_count);
        for _ in 0..offsets_count {
            offsets.push(offsets_r.read_u32()? as usize);
        }

        // Некоторые языки (например немецкий) хранят смещения несортированными —
        // длины считаются по отсортированной копии
        let mut sorted = offsets.clone();
        sorted.sort_unstable();

        let mut entries = BTreeMap::new();
        for (i, offset) in offsets.iter().enumerate() {
            let start = offset + STR_HEADER_SIZE;
            let end = if i < sorted.len() - 1 {
                // Длина до следующей записи (по отсортированным смещениям)
                let pos = sorted
                    .binary_search(offset)
                    .unwrap_or_else(|_| sorted.len());
                if pos + 1 < sorted.len() {
                    sorted[pos + 1] + STR_HEADER_SIZE
                } else {
                    data.len()
                }
            } else {
                data.len()
            };
            let end = end.min(data.len());
            if start >= end {
                entries.insert(i, String::new());
                continue;
            }
            let entry = decode_entry(codepage, &data[start..end]).ok_or(StrError::BadEntry(i))?;
            entries.insert(i, entry);
        }

        Ok(StrFile { entries })
    }
}

/// Порт `decodeEntry`: чанки [word: тип+длина], выравнивание на 4.
fn decode_entry(codepage: &MbToUniFile, data: &[u8]) -> Option<String> {
    let mut r = ByteReader::new(data);
    let mut buffer = String::new();
    let mut chunk_type;

    loop {
        chunk_type = r.read_u32().ok()?;
        let chunk_length = (chunk_type >> 8) as usize;
        chunk_type &= 0xff;

        match chunk_type {
            CHUNK_TYPE_END => {
                if chunk_length != 0 {
                    log::error!("End chunk has non-zero length!");
                    return None;
                }
            }
            CHUNK_TYPE_PARAM => {
                buffer.push('%');
                let val = (chunk_length + 1) / 10;
                if val > 0 {
                    buffer.push_str(&val.to_string());
                }
                let val = (chunk_length + 1) % 10;
                buffer.push_str(&val.to_string());
            }
            CHUNK_TYPE_STRING => {
                if chunk_length > r.remaining() {
                    log::error!("Chunk length exceeds the remaining bytes length!");
                    return None;
                }
                let chunk = r.read_bytes(chunk_length).ok()?;
                buffer.push_str(&decode_chunk(codepage, chunk));
            }
            _ => {
                log::error!("Invalid chunk type!");
                return None;
            }
        }

        // Позиция должна быть кратна 4
        let pos = r.position();
        if pos % 4 != 0 {
            r.skip(4 - pos % 4).ok()?;
        }

        if chunk_type == CHUNK_TYPE_END || r.remaining() == 0 {
            break;
        }
    }

    Some(buffer)
}

/// Порт `decodeChunk`: байты → символы через кодовую страницу, экранирование.
fn decode_chunk(codepage: &MbToUniFile, chunk: &[u8]) -> String {
    let mut buffer = String::with_capacity(chunk.len());
    for &b in chunk {
        let mut code_page_index = b as usize; // toUnsignedByte
        code_page_index = code_page_index.saturating_sub(1);
        if code_page_index >= codepage.threshold() {
            code_page_index = code_page_index * 255
                - codepage.threshold() * 254
                + (b as usize).saturating_sub(1);
        }

        let mut character = codepage.character(code_page_index);

        // Экранирование
        if character == '%' {
            buffer.push('%');
        } else if character == '\\' || character == '\n' || character == '\t' {
            buffer.push('\\');
            if character == '\n' {
                character = 'n';
            } else if character == '\t' {
                character = 't';
            }
        }
        buffer.push(character);
    }
    buffer
}
