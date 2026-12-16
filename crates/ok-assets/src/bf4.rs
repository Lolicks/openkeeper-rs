//! Порт `Bf4File`/`Bf4Entry` (`toniarts.openkeeper.tools.convert.bf4`):
//! растровые шрифты ("F4FB"), 4 бита на пиксель, RLE4 или 1-бит.
//!
//! Оригинал: Copyright (C) 2014-2015 OpenKeeper, GPL-3.0-or-later.

use thiserror::Error;

use crate::bytes::ByteReader;

#[derive(Error, Debug)]
pub enum Bf4Error {
    #[error("Header should be \"F4FB\" and it was \"{0}\"! Cancelling!")]
    BadHeader(String),
    #[error("unexpected end of BF4 data at offset {0}")]
    Eof(usize),
    /// Java `FourBitWriter` пишет `data[position]` без проверки (AIOOBE);
    /// здесь переполнение буфера — явная ошибка.
    #[error("BF4 image data overflows the output buffer")]
    ImageOverflow,
}

impl From<crate::bytes::UnexpectedEof> for Bf4Error {
    fn from(e: crate::bytes::UnexpectedEof) -> Self {
        Bf4Error::Eof(e.offset)
    }
}

/// Порт `Bf4File.FontEntryFlag`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FontEntryFlag {
    None,
    Rle4Data,
    OneBitMonochrome,
    Unknown(u8),
}

impl FontEntryFlag {
    fn from_raw(raw: u8) -> Self {
        match raw {
            0 => Self::None,
            1 => Self::Rle4Data,
            2 => Self::OneBitMonochrome,
            other => Self::Unknown(other),
        }
    }
}

/// Порт `Bf4Entry` — символ шрифта.
#[derive(Debug, Clone)]
pub struct Bf4Entry {
    pub character: char,
    pub unknown1: u16,
    pub data_size: i32,
    pub total_size: u32,
    pub flag: FontEntryFlag,
    pub unknown2: u8,
    pub unknown3: u8,
    pub unknown4: u8,
    pub width: u16,
    pub height: u16,
    pub offset_x: i8,
    pub offset_y: i8,
    pub outer_width: i16,
    /// 4 бита на пиксель, упаковано по 2 пикселя в байт (старший — первый).
    /// 16 градаций серого, значение 0 — прозрачно.
    pub image: Vec<u8>,
}

/// Порт `Bf4File`.
#[derive(Debug, Clone)]
pub struct Bf4File {
    /// Java хранит `short`; начальное значение — «bogus» байт из заголовка.
    pub max_width: i16,
    pub max_height: i16,
    /// Наибольший код символа среди глифов (`getMaxCodePoint`).
    pub max_code_point: i32,
    /// Число записей с изображением (`getGlyphCount`).
    pub glyph_count: i32,
    /// Средняя ширина, округлённая вверх (`getAvgWidth`).
    pub avg_width: i32,
    /// Суммарная ширина всех глифов (`getTotalWidth`).
    pub total_width: i32,
    /// Записи отсортированы по символу (как в оригинале).
    pub entries: Vec<Bf4Entry>,
}

struct FourBitWriter<'a> {
    data: &'a mut [u8],
    position: usize,
    whole_byte: bool,
}

impl<'a> FourBitWriter<'a> {
    fn write(&mut self, value: u8) -> Result<(), Bf4Error> {
        if self.position >= self.data.len() {
            return Err(Bf4Error::ImageOverflow);
        }
        if self.whole_byte {
            self.data[self.position] = value << 4;
        } else {
            self.data[self.position] |= value & 0x0F;
            self.position += 1;
        }
        self.whole_byte = !self.whole_byte;
        Ok(())
    }
}

/// Побитовое чтение nibble-потока (порт `MemoryCacheImageInputStream.readBits`).
///
/// Проверено на Java 8: `readBits(4)` для байта `0xAB` возвращает `0xA`,
/// затем `0xB` — старший полубайт первым. `setByteOrder(LITTLE_ENDIAN)`
/// на порядок битов внутри байта не влияет.
struct BitReader<'a> {
    data: &'a [u8],
    pos: usize, // в битах
}

impl<'a> BitReader<'a> {
    fn read_bits(&mut self, bits: u32) -> u32 {
        let mut value = 0u32;
        for _ in 0..bits {
            let byte = self.pos / 8;
            let bit = 7 - (self.pos % 8);
            self.pos += 1;
            let b = self.data.get(byte).copied().unwrap_or(0);
            let bit_val = (b >> bit) & 1;
            value = (value << 1) | bit_val as u32;
        }
        value
    }
}

impl Bf4File {
    pub fn parse(data: &[u8]) -> Result<Self, Bf4Error> {
        let mut r = ByteReader::new(data);
        let header = r.read_string(4)?;
        if header != "F4FB" {
            return Err(Bf4Error::BadHeader(header));
        }
        let max_width = r.read_u8()? as i16;
        let max_height = r.read_u8()? as i16;
        let offsets_count = r.read_u16()? as usize;

        let rest = r.read_bytes(r.remaining())?;
        let mut body = ByteReader::new(rest);

        let mut offsets = Vec::with_capacity(offsets_count);
        for _ in 0..offsets_count {
            offsets.push(body.read_u32()? as usize);
        }

        let mut entries = Vec::with_capacity(offsets_count);
        let mut max_width = max_width;
        let mut max_height = max_height;
        let mut max_code_point = 0i32;
        let mut glyph_count = 0i32;
        let mut avg_width = 0i32;
        for offset in offsets {
            // Порт: position(offset - 8) — смещение относительно начала файла
            // минус 8 байтов заголовка, т.к. body читается после первых 8 байтов.
            // Java на отрицательной/выходящей позиции бросает исключение.
            if offset < 8 || offset - 8 >= rest.len() {
                return Err(Bf4Error::Eof(offset));
            }
            let mut e = ByteReader::new(&rest[offset - 8..]);
            let entry = read_font_entry(&mut e)?;

            // Обновление метрик как в Java: только для записей с изображением.
            if entry.width > 0 && entry.height > 0 {
                max_width = (max_width as i32).max(entry.width as i32) as i16;
                max_height = (max_height as i32).max(entry.height as i32) as i16;
                max_code_point = max_code_point.max(entry.character as i32);
                avg_width += entry.width as i32;
                glyph_count += 1;
            }
            entries.push(entry);
        }

        // Сортировка по символу (Collections.sort по compareTo)
        entries.sort_by_key(|e| e.character);

        // Java: totalWidth = avgWidth; avgWidth = ceil(avgWidth / glyphCount).
        // При glyphCount == 0 деление 0/0 даёт NaN, (int) NaN == 0.
        let total_width = avg_width;
        let avg_width = if glyph_count == 0 {
            0
        } else {
            (avg_width as f32 / glyph_count as f32).ceil() as i32
        };

        Ok(Bf4File {
            max_width,
            max_height,
            max_code_point,
            glyph_count,
            avg_width,
            total_width,
            entries,
        })
    }
}

fn read_font_entry(r: &mut ByteReader) -> Result<Bf4Entry, Bf4Error> {
    // character: UTF16, 1 символ (2 байта)
    let ch_bytes = r.read_bytes(2)?;
    // Java: `new String(bytes, UTF_16LE).charAt(0)` (Bf4File.java:129). Это
    // декодирующий путь: одиночная суррогатная единица — malformed input,
    // декодер замещает её на U+FFFD (в отличие от «сырого» CharBuffer
    // MbToUniFile, где суррогат хранится как есть). Поэтому Bf4Entry::character
    // осознанно остаётся `char` — так совпадают и сортировка, и maxCodePoint.
    let character =
        char::from_u32(u16::from_le_bytes([ch_bytes[0], ch_bytes[1]]) as u32).unwrap_or('\u{FFFD}');
    let unknown1 = r.read_u16()?;
    let data_size = r.read_i32()?;
    let total_size = r.read_u32()?;
    let flag = FontEntryFlag::from_raw(r.read_u8()?);
    let unknown2 = r.read_u8()?;
    let unknown3 = r.read_u8()?;
    let unknown4 = r.read_u8()?;
    let width = r.read_u16()?;
    let height = r.read_u16()?;
    let offset_x = r.read_u8()? as i8;
    let offset_y = r.read_u8()? as i8;
    let outer_width = r.read_u16()? as i16;

    let mut image = Vec::new();
    // Java проверяет только width > 0 && height > 0; dataSize читается как
    // есть (отрицательный размер там привёл бы к исключению).
    if width > 0 && height > 0 {
        if data_size < 0 {
            return Err(Bf4Error::Eof(0));
        }
        let bytes = r.read_bytes(data_size as usize)?.to_vec();
        image = decode_font_image(&flag, &bytes, width as usize, height as usize)?;
    }

    Ok(Bf4Entry {
        character,
        unknown1,
        data_size,
        total_size,
        flag,
        unknown2,
        unknown3,
        unknown4,
        width,
        height,
        offset_x,
        offset_y,
        outer_width,
        image,
    })
}

/// Порт `decodeFontImage`: RLE4 / 1-бит → 4-бит, с паддингом при нечётной ширине.
fn decode_font_image(
    flag: &FontEntryFlag,
    bytes: &[u8],
    width: usize,
    height: usize,
) -> Result<Vec<u8>, Bf4Error> {
    // Размер растрового буфера Java (`MultiPixelPackedSampleModel`, 4 bpp,
    // TYPE_BYTE): scanlineStride = ceil(width / 2), поэтому для нечётной
    // ширины в каждой строке есть паддинг-полубайт.
    let data_len = width.div_ceil(2) * height;
    let mut decoded = vec![0u8; data_len.max(bytes.len())];
    let copy_len = bytes.len().min(decoded.len());
    decoded[..copy_len].copy_from_slice(&bytes[..copy_len]);

    match flag {
        FontEntryFlag::Rle4Data => decode_rle4(&mut decoded)?,
        FontEntryFlag::OneBitMonochrome => decode_one_bit(&mut decoded, width, height)?,
        _ => {}
    }

    if !width.is_multiple_of(2) {
        // Наши изображения без паддинга в конце строки: перекладываем построчно.
        let src = decoded.clone();
        let mut result = vec![0u8; data_len];
        let mut writer = FourBitWriter {
            data: &mut result,
            position: 0,
            whole_byte: true,
        };
        let mut reader = BitReader {
            data: &src,
            pos: 0,
        };
        for _ in 0..height {
            for _ in 0..width {
                let v = reader.read_bits(4) as u8;
                writer.write(v)?;
            }
            writer.write(0)?; // паддинг
        }
        Ok(result)
    } else {
        // Java копирует ровно data.length байт растрового буфера.
        decoded.truncate(data_len);
        Ok(decoded)
    }
}

/// Порт `decodeRLE4`.
fn decode_rle4(data: &mut [u8]) -> Result<(), Bf4Error> {
    let values = data.to_vec();
    let mut reader = BitReader {
        data: &values,
        pos: 0,
    };
    let mut writer = FourBitWriter {
        data,
        position: 0,
        whole_byte: true,
    };
    loop {
        let value = reader.read_bits(4) as u8;
        if value == 0 {
            let count = reader.read_bits(4) as usize;
            if count != 0 {
                let value = reader.read_bits(4) as u8;
                for _ in 0..count {
                    writer.write(value)?;
                }
            } else {
                break; // Конец потока
            }
        } else {
            writer.write(value)?;
        }
    }
    Ok(())
}

/// Порт `decodeOneBit`: 1-бит → 4-бит (255 & 0xF = 15).
fn decode_one_bit(data: &mut [u8], width: usize, height: usize) -> Result<(), Bf4Error> {
    let values = data.to_vec();
    let mut reader = BitReader {
        data: &values,
        pos: 0,
    };
    let mut writer = FourBitWriter {
        data,
        position: 0,
        whole_byte: true,
    };
    for _ in 0..height {
        for _ in 0..width {
            let bit = reader.read_bits(1);
            if bit == 1 {
                writer.write(255)?;
            } else {
                writer.write(0)?;
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry_bytes(
        character: char,
        flag: u8,
        width: u16,
        height: u16,
        image_data: &[u8],
    ) -> Vec<u8> {
        let mut out = Vec::new();
        let ch = character as u16;
        out.extend_from_slice(&ch.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes()); // unknown1
        out.extend_from_slice(&(image_data.len() as i32).to_le_bytes()); // dataSize
        out.extend_from_slice(&(image_data.len() as u32).to_le_bytes()); // totalSize
        out.push(flag);
        out.extend_from_slice(&[0, 0, 0]); // unknown2..4
        out.extend_from_slice(&width.to_le_bytes());
        out.extend_from_slice(&height.to_le_bytes());
        out.push(0); // offsetX
        out.push(0); // offsetY
        out.extend_from_slice(&0i16.to_le_bytes()); // outerWidth
        out.extend_from_slice(image_data);
        out
    }

    fn font(max_width: u8, max_height: u8, entries: &[Vec<u8>]) -> Vec<u8> {
        let mut out = Vec::new();
        out.extend_from_slice(b"F4FB");
        out.push(max_width);
        out.push(max_height);
        out.extend_from_slice(&(entries.len() as u16).to_le_bytes());
        let entries_start = 8 + entries.len() * 4;
        let mut cursor = entries_start;
        for entry in entries {
            out.extend_from_slice(&(cursor as u32).to_le_bytes());
            cursor += entry.len();
        }
        for entry in entries {
            out.extend_from_slice(entry);
        }
        out
    }

    #[test]
    fn read_bits_are_msb_first_like_java() {
        // Java 8 MemoryCacheImageInputStream.readBits(4) для 0xAB: 0xA, 0xB.
        let mut reader = BitReader {
            data: &[0xAB],
            pos: 0,
        };
        assert_eq!(reader.read_bits(4), 0xA);
        assert_eq!(reader.read_bits(4), 0xB);
    }

    #[test]
    fn one_bit_monochrome_becomes_four_bit() {
        // 0xAA = 1010_1010, старший бит первым.
        let image =
            decode_font_image(&FontEntryFlag::OneBitMonochrome, &[0xAA], 8, 1).unwrap();
        assert_eq!(image, vec![0xF0, 0xF0, 0xF0, 0xF0]);
    }

    #[test]
    fn rle4_decodes_values_and_stops_at_end_marker() {
        // Полубайты: 5, 6, 7, 8, 0(конец), 0.
        let image =
            decode_font_image(&FontEntryFlag::Rle4Data, &[0x56, 0x78, 0x00], 4, 1).unwrap();
        assert_eq!(image, vec![0x56, 0x78]);
    }

    #[test]
    fn odd_width_has_padding_per_scanline() {
        // Java-растр: ceil(3/2) * 2 = 4 байта, а не width*height/2.
        let image =
            decode_font_image(&FontEntryFlag::None, &[0x12, 0x34, 0x50], 3, 2).unwrap();
        assert_eq!(image, vec![0x12, 0x30, 0x45, 0x00]);
    }

    #[test]
    fn four_bit_writer_reports_overflow() {
        // Java пишет data[position] без проверки (AIOOBE); Rust раньше молча
        // отбрасывал ниббл. Теперь — ошибка.
        let mut buf = [0u8; 1];
        {
            let mut writer = FourBitWriter {
                data: &mut buf,
                position: 0,
                whole_byte: true,
            };
            writer.write(0xA).unwrap();
            writer.write(0xB).unwrap();
            assert!(matches!(writer.write(0xC), Err(Bf4Error::ImageOverflow)));
        }
        assert_eq!(buf[0], 0xAB);
    }

    #[test]
    fn rle4_overflow_is_error() {
        // 2x1 — один байт буфера (2 ниббла), команда RLE 0/15 пишет 15.
        assert!(matches!(
            decode_font_image(&FontEntryFlag::Rle4Data, &[0x0F, 0x00], 2, 1),
            Err(Bf4Error::ImageOverflow)
        ));
    }

    #[test]
    fn invalid_utf16_code_unit_becomes_replacement_char() {
        // Java `new String(bytes, UTF_16LE)` заменяет одиночный суррогат
        // на U+FFFD; `char::from_u32` для него даёт None.
        let mut entry = entry_bytes('A', 0, 1, 1, &[0x00, 0x00]);
        entry[0..2].copy_from_slice(&0xD800u16.to_le_bytes());
        let font = Bf4File::parse(&font(0, 0, &[entry])).unwrap();
        assert_eq!(font.entries[0].character, '\u{FFFD}');
    }

    #[test]
    fn parses_metrics_and_sorts_entries() {
        let a = entry_bytes('A', 0, 4, 2, &[0x12, 0x34, 0x00, 0x00]);
        let b = entry_bytes('B', 0, 6, 3, &[0u8; 9]);
        let file = font(0, 0, &[b, a]);
        let font = Bf4File::parse(&file).unwrap();

        assert_eq!(font.entries.len(), 2);
        assert_eq!(font.entries[0].character, 'A');
        assert_eq!(font.entries[1].character, 'B');
        assert_eq!(font.max_width, 6);
        assert_eq!(font.max_height, 3);
        assert_eq!(font.max_code_point, 'B' as i32);
        assert_eq!(font.glyph_count, 2);
        assert_eq!(font.total_width, 10);
        assert_eq!(font.avg_width, 5); // ceil(10 / 2)
        assert_eq!(font.entries[1].image.len(), 9);
    }

    #[test]
    fn rejects_bad_header() {
        assert!(matches!(Bf4File::parse(b"NOPE"), Err(Bf4Error::BadHeader(_))));
    }
}
