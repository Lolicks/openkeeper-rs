//! Порт `HiScoresFile`/`HiScoresEntry` (OpenKeeper, GPL-3.0-or-later).
//!
//! HiScores.dat — записи без заголовка до конца файла:
//! `u32 score`, затем имя и уровень — по 32 UTF-16 code unit, строка
//! обрывается на первом нуле (readVaryingLengthStringUtf16).

use std::path::Path;

use crate::bytes::{decode_utf16_lossy, java_trim, ByteReader};
use thiserror::Error;

#[derive(Error, Debug)]
pub enum HiScoresError {
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
    #[error("unexpected end of HiScores data")]
    Eof,
}

impl From<crate::bytes::UnexpectedEof> for HiScoresError {
    fn from(_: crate::bytes::UnexpectedEof) -> Self {
        HiScoresError::Eof
    }
}

/// Порт `HiScoresEntry`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct HiScoresEntry {
    pub score: i32,
    pub name: String,
    pub level: String,
}

/// Порт `HiScoresFile`.
#[derive(Debug, Clone, Default)]
pub struct HiScoresFile {
    pub entries: Vec<HiScoresEntry>,
}

/// Порт `readVaryingLengthStringUtf16(length)`: прочитать `length` code unit,
/// обрезать по первому нулю, декодировать UTF-16LE.
fn read_varying_utf16(r: &mut ByteReader, length: usize) -> Result<String, crate::bytes::UnexpectedEof> {
    let bytes = r.read_bytes(length * 2)?;
    let units: Vec<u16> = bytes
        .as_chunks::<2>().0.iter()
        .map(|p| u16::from_le_bytes([p[0], p[1]]))
        .take_while(|u| *u != 0)
        .collect();
    Ok(decode_utf16_lossy(&units))
}

impl HiScoresFile {
    pub fn open(path: impl AsRef<Path>) -> Result<Self, HiScoresError> {
        Self::parse(&std::fs::read(path)?)
    }

    /// `HiScoresFile(Path)` — читает записи, пока есть данные.
    pub fn parse(data: &[u8]) -> Result<Self, HiScoresError> {
        let mut r = ByteReader::new(data);
        let mut entries = Vec::new();
        // Java читает до конца файла; неполная запись — исключение.
        while r.remaining() > 0 {
            let score = r.read_i32()?;
            let name = java_trim(&read_varying_utf16(&mut r, 32)?).to_string();
            let level = java_trim(&read_varying_utf16(&mut r, 32)?).to_string();
            entries.push(HiScoresEntry { score, name, level });
        }
        Ok(Self { entries })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn utf16_fixed(text: &str) -> Vec<u8> {
        let mut out = Vec::new();
        let mut units: Vec<u16> = text.encode_utf16().collect();
        units.resize(32, 0);
        for u in units {
            out.extend_from_slice(&u.to_le_bytes());
        }
        out
    }

    #[test]
    fn parses_entries_like_java() {
        let mut data = Vec::new();
        data.extend_from_slice(&1337i32.to_le_bytes());
        data.extend_from_slice(&utf16_fixed("Horny"));
        data.extend_from_slice(&utf16_fixed("Level 3"));
        data.extend_from_slice(&7i32.to_le_bytes());
        data.extend_from_slice(&utf16_fixed("Imp"));
        data.extend_from_slice(&utf16_fixed("Secret 1"));

        let file = HiScoresFile::parse(&data).unwrap();
        assert_eq!(file.entries.len(), 2);
        assert_eq!(file.entries[0].score, 1337);
        assert_eq!(file.entries[0].name, "Horny");
        assert_eq!(file.entries[0].level, "Level 3");
        assert_eq!(file.entries[1].score, 7);
        assert_eq!(file.entries[1].name, "Imp");
    }

    #[test]
    fn partial_entry_is_an_error_like_java() {
        // Java readVaryingLengthStringUtf16 бросает исключение на нехватке байт.
        assert!(HiScoresFile::parse(&[0u8; 10]).is_err());
        assert!(HiScoresFile::parse(&[0u8; 70]).is_err());
    }
}
