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
        // Java: short/int арифметика; считаем в i64, чтобы не паниковать на
        // вырожденных значениях, и приводим к usize.
        let count = ((((count1 as i64) - 1) + 257) * 255)
            - (threshold as i64) * 254
            + count2 as i64;
        let count = count.max(0) as usize;

        // Java: ByteBuffer.asCharBuffer() на буфере, который ResourceChunkReader
        // создаёт как LITTLE_ENDIAN, поэтому char-ы читаются как UTF-16LE.
        let mut chars = Vec::with_capacity(rest.len() / 2);
        for pair in rest.as_chunks::<2>().0 {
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

    /// Порт `getCharacter(int index)` — сырой UTF-16 code unit.
    ///
    /// Java `char` — это именно code unit: `charBuffer` — «сырое» представление
    /// ByteBuffer (`asCharBuffer`, MbToUniFile.java:79), одиночный суррогат
    /// (0xD800–0xDFFF) хранится и сравнивается как есть, без декодирования.
    pub fn character(&self, index: usize) -> u16 {
        if index < self.count {
            if let Some(&c) = self.chars.get(index) {
                return c;
            }
        }
        0
    }

    /// `getCharacter` с индексом как в Java (`int`, может быть отрицательным).
    /// Возвращает сырой code unit: Java `char` хранит одиночный суррогат
    /// как есть (MbToUniFile.java:92-94). Отрицательный индекс (и индекс в
    /// пределах `count`, но за реальным `charBuffer`) бросает
    /// `IndexOutOfBoundsException`, поэтому здесь это `None`.
    fn character_at(&self, index: i64) -> Option<u16> {
        if index < 0 {
            return None;
        }
        if index as usize >= self.count {
            // Java возвращает 0 для index >= count.
            return Some(0);
        }
        self.chars.get(index as usize).copied()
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
            // Java: j = Collections.binarySearch(sorted, offsets[i]);
            // длина считается до следующего смещения по ОТСОРТИРОВАННОЙ копии,
            // а не по индексу текущей записи (смещения в немецком не отсортированы).
            let pos = sorted.binary_search(offset).unwrap_or(0);
            let end = if pos < sorted.len() - 1 {
                sorted[pos + 1] + STR_HEADER_SIZE
            } else {
                data.len()
            }
            .min(data.len());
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
    // Java's StringBuilder concatenates UTF-16 code units, including across
    // adjacent STRING chunks. Decode only once the whole entry is complete.
    let mut units = Vec::new();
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
                units.push(u16::from(b'%'));
                let val = (chunk_length + 1) / 10;
                if val > 0 {
                    units.extend(val.to_string().encode_utf16());
                }
                let val = (chunk_length + 1) % 10;
                units.extend(val.to_string().encode_utf16());
            }
            CHUNK_TYPE_STRING => {
                if chunk_length > r.remaining() {
                    log::error!("Chunk length exceeds the remaining bytes length!");
                    return None;
                }
                let chunk = r.read_bytes(chunk_length).ok()?;
                append_string_chunk(codepage, chunk, &mut units)?;
            }
            _ => {
                log::error!("Invalid chunk type!");
                return None;
            }
        }

        // Позиция должна быть кратна 4
        let pos = r.position();
        if !pos.is_multiple_of(4) {
            r.skip(4 - pos % 4).ok()?;
        }

        if chunk_type == CHUNK_TYPE_END || r.remaining() == 0 {
            break;
        }
    }

    // Only genuinely unpaired surrogates require a replacement in Rust.
    Some(String::from_utf16_lossy(&units))
}

/// Порт `decodeChunk`: байты → символы через кодовую страницу, экранирование.
///
/// Многобайтовый символ занимает ДВА байта: второй читается внутри той же
/// итерации (Java `chunk.get()`), а не на следующем шаге.
fn append_string_chunk(codepage: &MbToUniFile, chunk: &[u8], units: &mut Vec<u16>) -> Option<()> {
    let threshold = codepage.threshold() as i64;
    let mut i = 0usize;
    while i < chunk.len() {
        let first = chunk[i] as i64;
        i += 1;
        let mut code_page_index = first - 1;
        if code_page_index >= threshold {
            // Java `chunk.get()` на усечённом многобайтовом символе бросает
            // BufferUnderflowException; здесь — ошибка декодирования чанка.
            let Some(&second) = chunk.get(i) else {
                log::error!("Truncated multibyte character in string chunk!");
                return None;
            };
            i += 1;
            code_page_index =
                (code_page_index * 255) - threshold * 254 + (second as i64) - 1;
        }

        // Java бросает IndexOutOfBoundsException на отрицательном индексе или
        // на индексе за реальным charBuffer. Сравнения — по code unit, как
        // в Java: суррогат с экранирующими символами не совпадает.
        let mut character = codepage.character_at(code_page_index)?;

        // Экранирование
        if character == b'%' as u16 {
            units.push(u16::from(b'%'));
        } else if character == b'\\' as u16
            || character == b'\n' as u16
            || character == b'\t' as u16
        {
            units.push(u16::from(b'\\'));
            if character == b'\n' as u16 {
                character = b'n' as u16;
            } else if character == b'\t' as u16 {
                character = b't' as u16;
            }
        }
        units.push(character);
    }
    Some(())
}

#[cfg(test)]
mod tests {
    use super::*;

    // Existing single-chunk cases exercise the same decoder with one complete
    // output boundary.
    fn decode_chunk(cp: &MbToUniFile, chunk: &[u8]) -> Option<String> {
        let mut units = Vec::new();
        append_string_chunk(cp, chunk, &mut units)?;
        Some(String::from_utf16_lossy(&units))
    }

    /// Кодовая страница с threshold = 5 (single_count = 250): индексы 0..4
    /// однобайтовые, начиная с 5 — двухбайтовые.
    fn codepage() -> MbToUniFile {
        let chars: [u16; 12] = [
            b'A' as u16,
            b'%' as u16,
            b'\\' as u16,
            b'\n' as u16,
            b'B' as u16,
            0x042F, // Я, индекс 5
            0x0416, // Ж, индекс 6
            0x0414, // Д, индекс 7
            0x0415, // Е, индекс 8
            0x0421, // С, индекс 9
            0x0442, // т, индекс 10
            b'z' as u16,
        ];
        let mut data = Vec::new();
        data.extend_from_slice(b"BFMU");
        data.push(250); // singleCount → threshold = 5
        data.push(0); // unknown1
        data.push(1); // count1
        data.push(0); // count2
        for c in chars {
            data.extend_from_slice(&c.to_le_bytes());
        }
        MbToUniFile::parse(&data).unwrap()
    }

    fn string_chunk(bytes: &[u8]) -> Vec<u8> {
        let mut out = Vec::new();
        let word = ((bytes.len() as u32) << 8) | CHUNK_TYPE_STRING;
        out.extend_from_slice(&word.to_le_bytes());
        out.extend_from_slice(bytes);
        while out.len() % 4 != 0 {
            out.push(0);
        }
        out
    }

    fn param_chunk(length: u32) -> Vec<u8> {
        let word = (length << 8) | CHUNK_TYPE_PARAM;
        word.to_le_bytes().to_vec()
    }

    #[test]
    fn mb_to_uni_threshold_count_and_chars() {
        let cp = codepage();
        assert_eq!(cp.threshold(), 5);
        assert_eq!(cp.character(0), b'A' as u16);
        assert_eq!(cp.character(5), 0x042F); // Я
    }

    /// Кодовая страница с одиночным суррогатом: Java `char`/`charAt`
    /// сохраняет сырой code unit (MbToUniFile.java:92-94); в String он
    /// попадает только потеряно (U+FFFD) — Rust `char` суррогат не представим.
    #[test]
    fn surrogate_code_unit_is_kept_and_replaced_lossily_in_strings() {
        let mut data = Vec::new();
        data.extend_from_slice(b"BFMU");
        data.push(254); // singleCount → threshold = 1
        data.push(0);
        data.push(1);
        data.push(0);
        for c in [0xD800u16, b'A' as u16] {
            data.extend_from_slice(&c.to_le_bytes());
        }
        let cp = MbToUniFile::parse(&data).unwrap();

        // Сырой code unit сохранён, как у Java charAt.
        assert_eq!(cp.character_at(0), Some(0xD800));
        // Экранирование суррогат не задевает; в String — потеряная U+FFFD.
        assert_eq!(decode_chunk(&cp, &[1]).as_deref(), Some("\u{FFFD}"));
    }

    #[test]
    fn decode_chunk_reads_two_bytes_for_multibyte() {
        let cp = codepage();
        // (6 - 1) * 255 - 5 * 254 + (1 - 1) = 5 → 'Я'
        assert_eq!(decode_chunk(&cp, &[6, 1]).as_deref(), Some("Я"));
        // (6 - 1) * 255 - 5 * 254 + (6 - 1) = 10 → 'т'
        assert_eq!(decode_chunk(&cp, &[6, 6]).as_deref(), Some("т"));
        // Однобайтовые: 1 → 'A', 2 → '%'. Java добавляет '%' дважды:
        // сначала в ветке экранирования, затем общим append.
        assert_eq!(decode_chunk(&cp, &[1, 2]).as_deref(), Some("A%%"));
    }

    #[test]
    fn decode_chunk_rejects_truncated_multibyte_instead_of_truncating() {
        let cp = codepage();
        // Первый байт 6 даёт индекс >= threshold, но второго байта нет:
        // Java `chunk.get()` бросает BufferUnderflowException.
        assert_eq!(decode_chunk(&cp, &[6]), None);
    }

    #[test]
    fn decode_chunk_rejects_negative_codepage_index() {
        let cp = codepage();
        // Байт 0 даёт индекс -1: Java charAt(-1) бросает
        // IndexOutOfBoundsException, раньше Rust подставлял '\0'.
        assert_eq!(decode_chunk(&cp, &[0]), None);
    }

    #[test]
    fn decode_entry_handles_string_param_end_and_alignment() {
        let cp = codepage();
        let mut data = string_chunk(&[1, 2]); // "A%"
        data.extend_from_slice(&param_chunk(9)); // "%10"
        data.extend_from_slice(&string_chunk(&[6, 1])); // "Я"
        data.extend_from_slice(&0u32.to_le_bytes()); // END
        assert_eq!(decode_entry(&cp, &data).unwrap(), "A%%%10Я");
    }

    #[test]
    fn str_file_preserves_supplementary_characters_across_string_chunks() {
        // Synthetic BFMU indices 0/1 = UTF-16 D83D DC09 (U+1F409).
        // Same file bytes are passed to the pinned Java reader in
        // .github/parity/StrSurrogatesParityTest.java.
        let cp = MbToUniFile::parse(b"BFMU\xfc\0\x01\0\x3d\xd8\x09\xdc").unwrap();
        let entry = |chunks: &[Vec<u8>]| {
            let mut file = b"BFST\0\0\0\0\x01\0\0\0\x04\0\0\0".to_vec();
            for chunk in chunks {
                file.extend_from_slice(chunk);
            }
            file.extend_from_slice(&0u32.to_le_bytes());
            StrFile::parse(&cp, &file).unwrap().entries.remove(&0).unwrap()
        };

        assert_eq!(entry(&[string_chunk(&[1, 2])]), "\u{1f409}");
        assert_eq!(
            entry(&[string_chunk(&[1]), string_chunk(&[]), string_chunk(&[2])]),
            "\u{1f409}"
        );
        // The parameter breaks the pair. Unlike Java's raw String, Rust's
        // public UTF-8 String must represent each lone surrogate as U+FFFD.
        assert_eq!(
            entry(&[string_chunk(&[1]), param_chunk(0), string_chunk(&[2])]),
            "\u{fffd}%1\u{fffd}"
        );
    }

    #[test]
    fn parses_str_file_and_ignores_unsorted_offsets() {
        let cp = codepage();
        // Область данных начинается с файлового смещения 12. Две записи:
        // offset 8 (пустая, 4 байта) и offset 12 ("A", 12 байт).
        let entry_at_8 = 0u32.to_le_bytes().to_vec(); // один END-чанк
        let entry_at_12 = {
            let mut e = string_chunk(&[1]); // "A"
            e.extend_from_slice(&0u32.to_le_bytes());
            e
        };

        let mut data = Vec::new();
        data.extend_from_slice(b"BFST");
        data.extend_from_slice(&0u32.to_le_bytes()); // file id
        data.extend_from_slice(&2u32.to_le_bytes()); // offsets count
        // Намеренно не по порядку: запись с offset 12 идёт первой.
        data.extend_from_slice(&12u32.to_le_bytes());
        data.extend_from_slice(&8u32.to_le_bytes());
        data.extend_from_slice(&entry_at_8);
        data.extend_from_slice(&entry_at_12);

        let file = StrFile::parse(&cp, &data).unwrap();
        assert_eq!(file.entries.get(&0).map(String::as_str), Some("A"));
        assert_eq!(file.entries.get(&1).map(String::as_str), Some(""));
    }

    #[test]
    fn end_chunk_with_nonzero_length_is_an_error() {
        let cp = codepage();
        let word = (1u32 << 8) | CHUNK_TYPE_END;
        let data = word.to_le_bytes().to_vec();
        assert!(decode_entry(&cp, &data).is_none());
    }
}
