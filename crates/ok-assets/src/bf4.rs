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
    pub max_width: u8,  // в оригинале помечен как bogus
    pub max_height: u8,
    /// Записи отсортированы по символу (как в оригинале).
    pub entries: Vec<Bf4Entry>,
}

struct FourBitWriter<'a> {
    data: &'a mut [u8],
    position: usize,
    whole_byte: bool,
}

impl<'a> FourBitWriter<'a> {
    fn write(&mut self, value: u8) {
        if self.whole_byte {
            if self.position < self.data.len() {
                self.data[self.position] = value << 4;
            }
        } else if self.position < self.data.len() {
            self.data[self.position] |= value & 0x0F;
            self.position += 1;
        }
        self.whole_byte = !self.whole_byte;
    }
}

/// Побитовое чтение LITTLE_ENDIAN nibble-потока (порт MemoryCacheImageInputStream LE).
struct BitReader<'a> {
    data: &'a [u8],
    pos: usize, // в битах
}

impl<'a> BitReader<'a> {
    fn read_bits(&mut self, bits: u32) -> u32 {
        let mut value = 0u32;
        for _ in 0..bits {
            let byte = self.pos / 8;
            let bit = self.pos % 8;
            self.pos += 1;
            let b = self.data.get(byte).copied().unwrap_or(0);
            // LE-порядок битов внутри байта: младший бит первым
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
        let max_width = r.read_u8()?;
        let max_height = r.read_u8()?;
        let offsets_count = r.read_u16()? as usize;

        let rest = r.read_bytes(r.remaining())?;
        let mut body = ByteReader::new(rest);

        let mut offsets = Vec::with_capacity(offsets_count);
        for _ in 0..offsets_count {
            offsets.push(body.read_u32()? as usize);
        }

        let mut entries = Vec::with_capacity(offsets_count);
        for offset in offsets {
            // Порт: position(offset - 8) — смещение относительно начала файла
            // минус 8 байтов заголовка, т.к. body читается после первых 8 байтов
            let file_offset = offset.saturating_sub(8);
            if file_offset >= rest.len() {
                continue;
            }
            let mut e = ByteReader::new(&rest[file_offset..]);
            entries.push(read_font_entry(&mut e)?);
        }

        // Сортировка по символу (Collections.sort по compareTo)
        entries.sort_by_key(|e| e.character);

        Ok(Bf4File {
            max_width,
            max_height,
            entries,
        })
    }
}

fn read_font_entry(r: &mut ByteReader) -> Result<Bf4Entry, Bf4Error> {
    // character: UTF16, 1 символ (2 байта)
    let ch_bytes = r.read_bytes(2)?;
    let character =
        char::from_u32(u16::from_le_bytes([ch_bytes[0], ch_bytes[1]]) as u32).unwrap_or('\0');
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
    if width > 0 && height > 0 && data_size > 0 {
        let bytes = r.read_bytes(data_size as usize)?.to_vec();
        image = decode_font_image(&flag, &bytes, width as usize, height as usize);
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
fn decode_font_image(flag: &FontEntryFlag, bytes: &[u8], width: usize, height: usize) -> Vec<u8> {
    let data_len = width * height / 2 + (width * height % 2);
    let mut decoded = vec![0u8; data_len.max(bytes.len())];
    let copy_len = bytes.len().min(decoded.len());
    decoded[..copy_len].copy_from_slice(&bytes[..copy_len]);

    match flag {
        FontEntryFlag::Rle4Data => decode_rle4(&mut decoded),
        FontEntryFlag::OneBitMonochrome => decode_one_bit(&mut decoded, width, height),
        _ => {}
    }

    // Нечётная ширина: паддинг-бит в конце каждой строки
    if width % 2 != 0 {
        let mut src = decoded.clone();
        let mut writer = FourBitWriter {
            data: &mut decoded,
            position: 0,
            whole_byte: true,
        };
        let mut reader = BitReader {
            data: &mut src,
            pos: 0,
        };
        for _ in 0..height {
            for _ in 0..width {
                let v = reader.read_bits(4) as u8;
                writer.write(v);
            }
            writer.write(0); // паддинг
        }
    }
    decoded
}

/// Порт `decodeRLE4`.
fn decode_rle4(data: &mut [u8]) {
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
                    writer.write(value);
                }
            } else {
                break; // Конец потока
            }
        } else {
            writer.write(value);
        }
    }
}

/// Порт `decodeOneBit`: 1-бит → 4-бит (255 & 0xF = 15).
fn decode_one_bit(data: &mut [u8], width: usize, height: usize) {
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
                writer.write(255);
            } else {
                writer.write(0);
            }
        }
    }
}
