//! Порт `KcsFile`/`KcsEntry` (OpenKeeper, GPL-3.0-or-later).
//!
//! KCS — файл пути камеры (Paths.WAD): заголовок, 12 пустых байт, затем
//! записи по 56 байт (14 float): позиция, направление, left, up, lens, near.

use std::path::Path;

use crate::bytes::ByteReader;
use thiserror::Error;

#[derive(Error, Debug)]
pub enum KcsError {
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
    #[error("unexpected end of KCS data")]
    Eof,
}

impl From<crate::bytes::UnexpectedEof> for KcsError {
    fn from(_: crate::bytes::UnexpectedEof) -> Self {
        KcsError::Eof
    }
}

/// Порт `KcsEntry`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct KcsEntry {
    pub position: [f32; 3],
    pub direction: [f32; 3],
    pub left: [f32; 3],
    pub up: [f32; 3],
    pub lens: f32,
    pub near: f32,
}

/// Порт `KcsFile`.
#[derive(Debug, Clone, Default)]
pub struct KcsFile {
    pub entries: Vec<KcsEntry>,
}

impl KcsFile {
    pub fn open(path: impl AsRef<Path>) -> Result<Self, KcsError> {
        Ok(Self::parse(&std::fs::read(path)?)?)
    }

    /// Разбор из памяти (порт `KcsFile(byte[])`).
    pub fn parse(data: &[u8]) -> Result<Self, KcsError> {
        let mut r = ByteReader::new(data);
        let count = r.read_u32()? as usize;
        r.skip(12)?; // 12 байт «пустоты», как в Java

        let mut entries = Vec::with_capacity(count);
        for _ in 0..count {
            let mut triple = || -> Result<[f32; 3], KcsError> {
                Ok([r.read_f32()?, r.read_f32()?, r.read_f32()?])
            };
            entries.push(KcsEntry {
                position: triple()?,
                direction: triple()?,
                left: triple()?,
                up: triple()?,
                lens: r.read_f32()?,
                near: r.read_f32()?,
            });
        }
        Ok(Self { entries })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_java_layout() {
        let mut data = Vec::new();
        data.extend_from_slice(&2u32.to_le_bytes());
        data.extend_from_slice(&[0u8; 12]);
        for n in 0..2u32 {
            for k in 0..14u32 {
                let v = (n * 100 + k) as f32;
                data.extend_from_slice(&v.to_le_bytes());
            }
        }
        let kcs = KcsFile::parse(&data).unwrap();
        assert_eq!(kcs.entries.len(), 2);
        assert_eq!(kcs.entries[0].position, [0.0, 1.0, 2.0]);
        assert_eq!(kcs.entries[0].direction, [3.0, 4.0, 5.0]);
        assert_eq!(kcs.entries[0].left, [6.0, 7.0, 8.0]);
        assert_eq!(kcs.entries[0].up, [9.0, 10.0, 11.0]);
        assert_eq!(kcs.entries[0].lens, 12.0);
        assert_eq!(kcs.entries[0].near, 13.0);
        assert_eq!(kcs.entries[1].position, [100.0, 101.0, 102.0]);
    }

    #[test]
    fn truncated_data_is_an_error() {
        assert!(KcsFile::parse(&[1, 0, 0, 0]).is_err());
    }
}
