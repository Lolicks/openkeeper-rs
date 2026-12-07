//! Порт `toniarts.openkeeper.tools.convert.wad.WadFile` (Java → Rust).
//!
//! WAD-архив Bullfrog/EA (Dungeon Keeper 2), little-endian.
//! Заголовок: `"DWFB"`, версия 2.
//!
//! Оригинал: Copyright (C) 2014-2015 OpenKeeper, GPL-3.0-or-later.
//! Java-код портирован из C (C code by Tomasz Lis, Anonymous).

use std::fs::{self, File};
use std::io::{BufReader, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

use indexmap::IndexMap;
use log::warn;
use thiserror::Error;

use crate::bytes::{decode_windows_1252, java_trim, ByteReader};

#[derive(Error, Debug)]
pub enum WadError {
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
    #[error("WAD header should be \"DWFB\" and it was \"{0}\"! Cancelling!")]
    BadHeader(String),
    #[error("WAD version header should be 2 and it was {0}! Cancelling!")]
    BadVersion(u32),
    #[error("unexpected end of WAD data")]
    Eof,
    #[error("File \"{0}\" not found from the WAD archive!")]
    EntryNotFound(String),
    #[error("WAD decompression ran out of bounds (corrupt entry?)")]
    DecompressOOB,
}

impl From<crate::bytes::UnexpectedEof> for WadError {
    fn from(_: crate::bytes::UnexpectedEof) -> Self {
        WadError::Eof
    }
}

/// Порт `WadFileEntry.WadFileEntryType`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WadEntryType {
    NotCompressed,
    Compressed,
    Unknown(u32),
}

impl WadEntryType {
    fn from_raw(raw: u32) -> Self {
        match raw {
            0 => WadEntryType::NotCompressed,
            4 => WadEntryType::Compressed,
            other => WadEntryType::Unknown(other),
        }
    }
}

/// Порт `WadFile.WadFileEntry`.
#[derive(Debug, Clone)]
pub struct WadFileEntry {
    pub unk1: u32,
    pub name_offset: u32,
    pub name_size: u32,
    pub offset: u32,
    pub compressed_size: u32,
    pub entry_type: WadEntryType,
    pub size: u32, // несжатый размер
    pub unknown2: [u32; 3],
}

impl WadFileEntry {
    /// Порт `WadFileEntry.isCompressed()`.
    pub fn is_compressed(&self) -> bool {
        self.entry_type == WadEntryType::Compressed
    }
}

const WAD_HEADER_IDENTIFIER: &[u8; 4] = b"DWFB";
const WAD_HEADER_VERSION: u32 = 2;

/// Порт `PathUtils.convertFileSeparators`: и '/' и '\' заменяются на
/// `File.separator` текущей ОС (на Windows — '\', иначе '/').
fn convert_file_separators(name: &str) -> String {
    let sep = std::path::MAIN_SEPARATOR;
    name.chars()
        .map(|c| if c == '/' || c == '\\' { sep } else { c })
        .collect()
}

/// Порт `WadFile`: структура архива и методы доступа к содержимому.
#[derive(Debug)]
pub struct WadFile {
    path: PathBuf,
    entries: IndexMap<String, WadFileEntry>,
}

impl WadFile {
    /// Порт конструктора `WadFile(Path)`: читает структуру архива.
    pub fn open(path: impl AsRef<Path>) -> Result<Self, WadError> {
        let path = path.as_ref().to_path_buf();
        let mut raw_wad = BufReader::new(File::open(&path)?);

        // Заголовок: идентификатор + версия (8 байт)
        let mut header = [0u8; 8];
        raw_wad.read_exact(&mut header)?;
        if &header[0..4] != WAD_HEADER_IDENTIFIER {
            return Err(WadError::BadHeader(decode_windows_1252(&header[0..4])));
        }
        let version = u32::from_le_bytes(header[4..8].try_into().unwrap());
        if version != WAD_HEADER_VERSION {
            return Err(WadError::BadVersion(version));
        }

        // По смещению 0x48: количество файлов и таблица имён
        raw_wad.seek(SeekFrom::Start(0x48))?;
        let mut info = [0u8; 16];
        raw_wad.read_exact(&mut info)?;
        let info = ByteReader::new(&info);
        let mut info = info;
        let files = info.read_u32()? as usize;
        let name_offset = info.read_u32()?;
        let name_size = info.read_u32()?;
        let _unknown = info.read_u32()?;

        // Записи каталога: 40 байт на файл
        let mut entry_bytes = vec![0u8; 40 * files];
        raw_wad.read_exact(&mut entry_bytes)?;
        let mut reader = ByteReader::new(&entry_bytes);
        let mut raw_entries = Vec::with_capacity(files);
        for _ in 0..files {
            let entry = WadFileEntry {
                unk1: reader.read_u32()?,
                name_offset: reader.read_u32()?,
                name_size: reader.read_u32()?,
                offset: reader.read_u32()?,
                compressed_size: reader.read_u32()?,
                entry_type: WadEntryType::from_raw(reader.read_u32()?),
                size: reader.read_u32()?,
                unknown2: [
                    reader.read_u32()?,
                    reader.read_u32()?,
                    reader.read_u32()?,
                ],
            };
            raw_entries.push(entry);
        }

        // Имена: если у файла есть путь, он наследуется следующими записями
        // без пути (сами имена не уникальны, уникальны только с путём).
        raw_wad.seek(SeekFrom::Start(name_offset as u64))?;
        let mut name_array = vec![0u8; name_size as usize];
        raw_wad.read_exact(&mut name_array)?;

        let mut entries = IndexMap::with_capacity(files);
        let mut path_prefix = String::new();
        for entry in raw_entries {
            let start = entry.name_offset as i64 - name_offset as i64;
            if start < 0 || start + entry.name_size as i64 > name_array.len() as i64 {
                return Err(WadError::Eof);
            }
            let start = start as usize;
            let end = start + entry.name_size as usize;
            let decoded = decode_windows_1252(&name_array[start..end]);
            let name = java_trim(&decoded);

            // Как Java: оба разделителя сводятся к File.separator ОС
            // (на Windows — '\'), поэтому ключи записей совпадают с Java.
            let name = convert_file_separators(name);
            if let Some(idx) = name.rfind(std::path::MAIN_SEPARATOR) {
                path_prefix = name[..=idx].to_string();
            } else if !path_prefix.is_empty() {
                let full = format!("{path_prefix}{name}");
                entries.insert(full, entry);
                continue;
            }
            entries.insert(name, entry);
        }

        Ok(WadFile { path, entries })
    }

    /// Порт `getWadFileEntries()`: имена файлов по порядку.
    pub fn wad_file_entries(&self) -> impl Iterator<Item = &str> {
        self.entries.keys().map(String::as_str)
    }

    /// Порт `getWadFileEntryCount()`.
    pub fn wad_file_entry_count(&self) -> usize {
        self.entries.len()
    }

    /// Запись по имени.
    pub fn entry(&self, name: &str) -> Option<&WadFileEntry> {
        self.entries.get(name)
    }

    /// Порт `getFileData(String)`: данные файла (с распаковкой при необходимости).
    pub fn get_file_data(&self, name: &str) -> Result<Vec<u8>, WadError> {
        let entry = self
            .entries
            .get(name)
            .ok_or_else(|| WadError::EntryNotFound(name.to_string()))?;

        let mut raw_wad = BufReader::new(File::open(&self.path)?);
        raw_wad.seek(SeekFrom::Start(entry.offset as u64))?;
        let mut bytes = vec![0u8; entry.compressed_size as usize];
        raw_wad.read_exact(&mut bytes)?;

        if entry.is_compressed() {
            decompress_file_data(&bytes, name)
        } else {
            Ok(bytes)
        }
    }

    /// Порт `extractFileData(String, String)`: извлечь один файл в папку.
    pub fn extract_file_data(
        &self,
        name: &str,
        destination: impl AsRef<Path>,
    ) -> Result<PathBuf, WadError> {
        let destination_file = destination.as_ref().join(name);
        if let Some(parent) = destination_file.parent() {
            fs::create_dir_all(parent)?;
        }
        let data = self.get_file_data(name)?;
        fs::write(&destination_file, data)?;
        Ok(destination_file)
    }

    /// Порт `extractFileData(String)`: извлечь все файлы в папку.
    pub fn extract_all(&self, destination: impl AsRef<Path>) -> Result<(), WadError> {
        for name in self.entries.keys() {
            self.extract_file_data(name, destination.as_ref())?;
        }
        Ok(())
    }
}

/// Порт `WadFile.decompressFileData(byte[], String)`.
///
/// Собственный LZ-алгоритм Bullfrog: flag-байт управляет копированием
/// литеральных байтов и ссылок в окно `dest`.
fn decompress_file_data(src: &[u8], file_name: &str) -> Result<Vec<u8>, WadError> {
    let mut i = 0usize; // позиция в src
    let mut j = 0usize; // позиция в dest

    let read_src = |i: usize| -> Result<u8, WadError> {
        src.get(i).copied().ok_or(WadError::DecompressOOB)
    };

    let first = read_src(i)?; // Java: src[i++]
    i += 1;
    if (first & 1) != 0 {
        i += 3;
    }
    i += 1; // пропустить второй байт

    // Размер распакованных данных упакован в 3 байта
    let decsize = ((read_src(i)? as u32) << 16)
        + ((read_src(i + 1)? as u32) << 8)
        + read_src(i + 2)? as u32;
    let mut dest = vec![0u8; decsize as usize];
    i += 3;

    let mut finished = false;
    while !finished {
        if i >= src.len() {
            break;
        }
        let flag = read_src(i)?;
        i += 1;
        let f = flag as usize;

        if (flag & 0x80) == 0 {
            // Короткая ссылка: до 3 литеральных байтов + окно 3..10
            let tmp = read_src(i)?;
            i += 1;
            let mut counter = f & 3;
            while counter != 0 {
                counter -= 1;
                if j >= dest.len() {
                    return Err(WadError::DecompressOOB);
                }
                dest[j] = read_src(i)?;
                i += 1;
                j += 1;
            }
            let mut k = j as i64;
            k -= ((flag & 0x60) as i64) << 3;
            k -= tmp as i64;
            k -= 1;
            let counter = ((f >> 2) & 7) + 2;
            for _ in 0..counter + 1 {
                // do-while: counter+1 копий
                if j >= dest.len() {
                    return Err(WadError::DecompressOOB);
                }
                dest[j] = *dest.get(k as usize).ok_or(WadError::DecompressOOB)?;
                k += 1;
                j += 1;
            }
        } else if (flag & 0x40) == 0 {
            // Средняя ссылка: до 3 литеральных байтов + окно до 66
            let tmp = read_src(i)?;
            i += 1;
            let tmp2 = read_src(i)?;
            i += 1;
            let mut counter = (tmp as usize) >> 6;
            while counter != 0 {
                counter -= 1;
                if j >= dest.len() {
                    return Err(WadError::DecompressOOB);
                }
                dest[j] = read_src(i)?;
                i += 1;
                j += 1;
            }
            let mut k = j as i64;
            k -= ((tmp as i64) & 0x3F) << 8;
            k -= tmp2 as i64;
            k -= 1;
            let counter = (flag & 0x3F) as usize + 3;
            for _ in 0..counter + 1 {
                if j >= dest.len() {
                    return Err(WadError::DecompressOOB);
                }
                dest[j] = *dest.get(k as usize).ok_or(WadError::DecompressOOB)?;
                k += 1;
                j += 1;
            }
        } else if (flag & 0x20) == 0 {
            // Длинная ссылка: до 3 литеральных байтов + большое окно
            let localtemp = read_src(i)?;
            i += 1;
            let tmp2 = read_src(i)?;
            i += 1;
            let tmp3 = read_src(i)?;
            i += 1;
            let mut counter = f & 3;
            while counter != 0 {
                counter -= 1;
                if j >= dest.len() {
                    return Err(WadError::DecompressOOB);
                }
                dest[j] = read_src(i)?;
                i += 1;
                j += 1;
            }
            let mut k = j as i64;
            k -= ((flag & 0x10) as i64) << 12;
            k -= (localtemp as i64) << 8;
            k -= tmp2 as i64;
            k -= 1;
            let counter = (tmp3 as usize) + ((f & 0x0C) << 6) + 4;
            for _ in 0..counter + 1 {
                if j >= dest.len() {
                    return Err(WadError::DecompressOOB);
                }
                dest[j] = *dest.get(k as usize).ok_or(WadError::DecompressOOB)?;
                k += 1;
                j += 1;
            }
        } else {
            // Конец потока или длинная литеральная серия
            let counter0 = (f & 0x1F) * 4 + 4;
            let mut counter = counter0;
            if counter0 > 0x70 {
                finished = true;
                counter = f & 3;
            }
            while counter != 0 {
                counter -= 1;
                if j >= dest.len() {
                    return Err(WadError::DecompressOOB);
                }
                dest[j] = read_src(i)?;
                i += 1;
                j += 1;
            }
        }
    }

    if !finished {
        warn!("File {file_name} might not be successfully extracted!");
    }
    Ok(dest)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decompress_rejects_garbage() {
        // Пустой/битый поток не должен паниковать
        assert!(decompress_file_data(&[], "test").is_err());
        // Ссылка в пустое окно — ошибка, не паника
        assert!(decompress_file_data(&[0x00, 0x00, 0x00, 0x00, 0x00, 0x00], "test").is_err());
    }

    #[test]
    fn decompress_destination_overflow_is_error_not_panic() {
        // decsize = 1, но ветка 0xE0 пишет 4 литерала: Java бросил бы AIOOBE
        // на dest[j], Rust раньше паниковал на индексации.
        assert!(matches!(
            decompress_file_data(&stream(1, &[0xE0, b'A', b'B', b'C', b'D']), "test"),
            Err(WadError::DecompressOOB)
        ));
        // То же для ссылки в окно за пределом dest: 4 литерала помещаются,
        // затем короткая ссылка пишет ещё 3 байта в буфер длиной 4.
        assert!(matches!(
            decompress_file_data(
                &stream(4, &[0xE0, b'A', b'B', b'C', b'D', 0x00, 0x03]),
                "test"
            ),
            Err(WadError::DecompressOOB)
        ));
    }

    #[test]
    fn decompress_literal_and_window() {
        // Заголовок: первый байт чётный, второй пропускается, размер 3 байта (big-endian)
        // 0xE0 = ветка "конец/литералы": counter = (flag&0x1F)*4+4 = 4 литерала
        let literal = [0x00, 0x00, 0x00, 0x00, 0x04, 0xE0, b'A', b'B', b'C', b'D'];
        assert_eq!(decompress_file_data(&literal, "test").unwrap(), b"ABCD");

        // После 4 литералов — короткая ссылка: flag 0x00, tmp 3 -> k = j-4 = 0,
        // окно ((flag>>2)&7)+2 = 2 -> 3 копии dest[k..] => "ABCDABC"
        let window = [
            0x00, 0x00, 0x00, 0x00, 0x07, 0xE0, b'A', b'B', b'C', b'D', 0x00, 0x03,
        ];
        assert_eq!(decompress_file_data(&window, "test").unwrap(), b"ABCDABC");
    }

    #[test]
    fn decompress_medium_window_reference() {
        // 4 литерала 'ABCD' (ветка «конец/литералы»), затем средняя ссылка
        // flag=0x80, tmp=0, tmp2=3 → k = j - 3 - 1 = 0, копируется 4 байта.
        let src = [
            0x00, 0x00, 0x00, 0x00, 0x08, 0xE0, b'A', b'B', b'C', b'D', 0x80, 0x00, 0x03,
        ];
        assert_eq!(decompress_file_data(&src, "test").unwrap(), b"ABCDABCD");
    }

    #[test]
    fn decompress_long_window_reference() {
        // Те же 4 литерала, затем длинная ссылка flag=0xC0 с окном от dest[0];
        // tmp3=3 → 8 копий, итого 12 байт.
        let src = [
            0x00, 0x00, 0x00, 0x00, 0x0C, 0xE0, b'A', b'B', b'C', b'D', 0xC0, 0x00, 0x03, 0x03,
        ];
        assert_eq!(
            decompress_file_data(&src, "test").unwrap(),
            b"ABCDABCDABCD"
        );
    }

    /// Заголовок потока: чётный первый байт, пропущенный второй, decsize (BE).
    fn stream(decsize: usize, body: &[u8]) -> Vec<u8> {
        let mut v = vec![
            0x00,
            0x00,
            ((decsize >> 16) & 0xFF) as u8,
            ((decsize >> 8) & 0xFF) as u8,
            (decsize & 0xFF) as u8,
        ];
        v.extend_from_slice(body);
        v
    }

    #[test]
    fn decompress_literal_branch_counter_boundaries() {
        // flag & 0x1F = 27 -> counter = 27*4+4 = 112 = 0x70: ещё НЕ finished,
        // копируются все 112 литералов.
        let payload: Vec<u8> = (0..112).map(|n| n as u8).collect();
        let mut body = vec![0xFB];
        body.extend_from_slice(&payload);
        assert_eq!(
            decompress_file_data(&stream(112, &body), "test").unwrap(),
            payload
        );

        // flag & 0x1F = 28 -> counter = 116 = 0x74 > 0x70: finished, flag&3 = 0 литералов.
        assert_eq!(
            decompress_file_data(&stream(1, &[0xFC]), "test").unwrap(),
            vec![0u8]
        );

        // 0xFF -> counter = 128 (> 0x70), finished, затем flag&3 = 3 литерала.
        assert_eq!(
            decompress_file_data(&stream(3, &[0xFF, b'X', b'Y', b'Z']), "test").unwrap(),
            b"XYZ"
        );
    }

    #[test]
    fn decompress_short_reference_counter_boundaries() {
        // 'ABCD' (flag 0xE0), затем короткая ссылка 0x1F: 3 литерала 'XYZ',
        // окно ((0x1F>>2)&7)+2 = 9 -> 9+1 копий с dest[j-6-1] = dest[0].
        let body = [0xE0, b'A', b'B', b'C', b'D', 0x1F, 0x06, b'X', b'Y', b'Z'];
        assert_eq!(
            decompress_file_data(&stream(17, &body), "test").unwrap(),
            b"ABCDXYZABCDXYZABC"
        );
    }

    #[test]
    fn decompress_medium_reference_counter_boundaries() {
        // Максимум окна: flag 0xBF -> (0xBF&0x3F)+4 = 67 копий с dest[0].
        let src = [0xE0, b'A', b'B', b'C', b'D', 0xBF, 0x00, 0x03];
        let out = decompress_file_data(&stream(71, &src), "test").unwrap();
        assert_eq!(out.len(), 71);
        for (n, &byte) in out.iter().enumerate() {
            assert_eq!(byte, b"ABCD"[n % 4], "byte {n}");
        }

        // Литеральная сторона: tmp >> 6 = 3 байта 'XYZ' перед окном.
        let src = [
            0xE0, b'A', b'B', b'C', b'D', 0x80, 0xC0, 0x03, b'X', b'Y', b'Z',
        ];
        assert_eq!(
            decompress_file_data(&stream(11, &src), "test").unwrap(),
            b"ABCDXYZDXYZ"
        );
    }

    #[test]
    fn decompress_long_reference_counter_boundaries() {
        // Минимум окна: tmp3 = 0 -> 0 + 0 + 4 + 1 = 5 копий с dest[0].
        // 4 литерала + 5 копий = 9 байт.
        let src = [0xE0, b'A', b'B', b'C', b'D', 0xC0, 0x00, 0x03, 0x00];
        assert_eq!(
            decompress_file_data(&stream(9, &src), "test").unwrap(),
            b"ABCDABCDA"
        );

        // Максимум окна: flag 0xCC -> (0xCC&0x0C)<<6 = 768, tmp3 = 255 ->
        // 255+768+4+1 = 1028 копий.
        let src = vec![0xE0, b'A', b'B', b'C', b'D', 0xCC, 0x00, 0x03, 0xFF];
        let out = decompress_file_data(&stream(1032, &src), "test").unwrap();
        assert_eq!(out.len(), 1032);
        for (n, &byte) in out.iter().enumerate() {
            assert_eq!(byte, b"ABCD"[n % 4], "byte {n}");
        }

        // Литеральная сторона: flag 0xC3 -> flag&3 = 3 литерала 'XYZ'.
        let src = [
            0xE0, b'A', b'B', b'C', b'D', 0xC3, 0x00, 0x03, 0x00, b'X', b'Y', b'Z',
        ];
        assert_eq!(
            decompress_file_data(&stream(12, &src), "test").unwrap(),
            b"ABCDXYZDXYZD"
        );
    }

    /// Собрать минимальный WAD в памяти: заголовок, таблица, имена, данные.
    ///
    /// Имена повторяют `WadFile`: путь наследуется следующими записями, если у
    /// них его нет.
    fn synthetic_wad() -> Vec<u8> {
        let names: [&[u8]; 3] = [b"a.txt\0", b"Sub\\b.txt\0", b"c.txt\0"];
        let datas: [&[u8]; 3] = [b"one", b"two", b"three"];

        let files = names.len() as u32;
        let name_offset = 0x48 + 16 + files * 40;
        let name_size = names.iter().map(|n| n.len() as u32).sum::<u32>();
        let mut data_offset = name_offset + name_size;

        let mut out = Vec::new();
        out.extend_from_slice(b"DWFB");
        out.extend_from_slice(&2u32.to_le_bytes());
        out.resize(0x48, 0);
        out.extend_from_slice(&files.to_le_bytes());
        out.extend_from_slice(&name_offset.to_le_bytes());
        out.extend_from_slice(&name_size.to_le_bytes());
        out.extend_from_slice(&0u32.to_le_bytes());

        let mut name_cursor = name_offset;
        let mut entry_datas = Vec::new();
        for (index, name) in names.iter().enumerate() {
            let data = datas[index];
            out.extend_from_slice(&0u32.to_le_bytes()); // unk1
            out.extend_from_slice(&name_cursor.to_le_bytes());
            out.extend_from_slice(&(name.len() as u32).to_le_bytes());
            out.extend_from_slice(&data_offset.to_le_bytes());
            out.extend_from_slice(&(data.len() as u32).to_le_bytes());
            out.extend_from_slice(&0u32.to_le_bytes()); // NOT_COMPRESSED
            out.extend_from_slice(&(data.len() as u32).to_le_bytes());
            out.extend_from_slice(&[0u8; 12]);
            name_cursor += name.len() as u32;
            data_offset += data.len() as u32;
            entry_datas.push(data);
        }
        for name in names {
            out.extend_from_slice(name);
        }
        for data in entry_datas {
            out.extend_from_slice(data);
        }
        out
    }

    #[test]
    fn names_inherit_the_last_path_like_java() {
        let dir = std::env::temp_dir().join(format!("ok-wad-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("synthetic.wad");
        std::fs::write(&path, synthetic_wad()).unwrap();

        let wad = WadFile::open(&path).unwrap();
        // Java сводит разделители к File.separator: на Windows ключи с '\'.
        let sep = std::path::MAIN_SEPARATOR;
        let expected = [
            "a.txt".to_string(),
            format!("Sub{sep}b.txt"),
            format!("Sub{sep}c.txt"),
        ];
        let names: Vec<&str> = wad.wad_file_entries().collect();
        assert_eq!(names, expected.iter().map(String::as_str).collect::<Vec<_>>());
        assert_eq!(wad.wad_file_entry_count(), 3);
        assert_eq!(wad.get_file_data(&expected[0]).unwrap(), b"one");
        assert_eq!(wad.get_file_data(&expected[1]).unwrap(), b"two");
        assert_eq!(wad.get_file_data(&expected[2]).unwrap(), b"three");

        std::fs::remove_dir_all(&dir).ok();
    }
}
