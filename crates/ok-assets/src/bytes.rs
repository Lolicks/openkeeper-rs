//! Порт `toniarts.openkeeper.tools.convert.ConversionUtils` (частично):
//! побайтовое чтение примитивов little-endian и декодирование строк windows-1252.

use thiserror::Error;

/// Порт `ConversionUtils.FLOAT`: делитель fixed point одинарной точности.
pub const FLOAT_FIXED: f32 = 4096.0;

/// Порт `ConversionUtils.DOUBLE`: делитель fixed point двойной точности.
pub const DOUBLE_FIXED: f64 = 65536.0;

#[derive(Error, Debug)]
#[error("unexpected end of data: requested {requested} byte(s) at offset {offset}, only {remaining} left")]
pub struct UnexpectedEof {
    pub offset: usize,
    pub requested: usize,
    pub remaining: usize,
}

/// Курсор по байтовому срезу. Аналог `IResourceChunkReader`.
#[derive(Debug)]
pub struct ByteReader<'a> {
    data: &'a [u8],
    pos: usize,
}

impl<'a> ByteReader<'a> {
    pub fn new(data: &'a [u8]) -> Self {
        Self { data, pos: 0 }
    }

    pub fn position(&self) -> usize {
        self.pos
    }

    pub fn remaining(&self) -> usize {
        self.data.len() - self.pos
    }

    fn take(&mut self, n: usize) -> Result<&'a [u8], UnexpectedEof> {
        if self.remaining() < n {
            return Err(UnexpectedEof {
                offset: self.pos,
                requested: n,
                remaining: self.remaining(),
            });
        }
        let s = &self.data[self.pos..self.pos + n];
        self.pos += n;
        Ok(s)
    }

    /// Порт `readUnsignedByte()`.
    pub fn read_u8(&mut self) -> Result<u8, UnexpectedEof> {
        Ok(self.take(1)?[0])
    }

    /// Порт `readUnsignedShort()` (little-endian).
    pub fn read_u16(&mut self) -> Result<u16, UnexpectedEof> {
        let b = self.take(2)?;
        Ok(u16::from_le_bytes([b[0], b[1]]))
    }

    /// Порт `readUnsignedInteger()` (little-endian).
    pub fn read_u32(&mut self) -> Result<u32, UnexpectedEof> {
        let b = self.take(4)?;
        Ok(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }

    /// Порт `readInteger()` (little-endian).
    pub fn read_i32(&mut self) -> Result<i32, UnexpectedEof> {
        Ok(self.read_u32()? as i32)
    }

    /// Float (little-endian), как `ByteBuffer.getFloat` в Java.
    pub fn read_f32(&mut self) -> Result<f32, UnexpectedEof> {
        Ok(f32::from_bits(self.read_u32()?))
    }

    /// Порт `readIntegerAsFloat()`: signed int / 4096 (fixed point).
    pub fn read_i32_as_float(&mut self) -> Result<f32, UnexpectedEof> {
        Ok(self.read_i32()? as f32 / FLOAT_FIXED)
    }

    /// Порт `readShortAsFloat()`: signed short / 4096 (fixed point).
    pub fn read_i16_as_float(&mut self) -> Result<f32, UnexpectedEof> {
        Ok((self.read_u16()? as i16) as f32 / FLOAT_FIXED)
    }

    /// Порт `readIntegerAsDouble()`: signed int / 65536 (fixed point).
    pub fn read_i32_as_double(&mut self) -> Result<f64, UnexpectedEof> {
        Ok(self.read_i32()? as f64 / DOUBLE_FIXED)
    }

    /// Порт `read(bytes)` — массив байтов.
    pub fn read_bytes(&mut self, n: usize) -> Result<&'a [u8], UnexpectedEof> {
        self.take(n)
    }

    /// Порт `readString(int)` — строка windows-1252.
    pub fn read_string(&mut self, n: usize) -> Result<String, UnexpectedEof> {
        Ok(decode_windows_1252(self.take(n)?))
    }

    /// Пропустить n байтов.
    pub fn skip(&mut self, n: usize) -> Result<(), UnexpectedEof> {
        self.take(n).map(|_| ())
    }

    /// Установить абсолютную позицию (порт `reader.position(int)`).
    pub fn set_position(&mut self, pos: usize) -> Result<(), UnexpectedEof> {
        if pos > self.data.len() {
            return Err(UnexpectedEof {
                offset: self.pos,
                requested: pos - self.data.len(),
                remaining: 0,
            });
        }
        self.pos = pos;
        Ok(())
    }
}

/// Декодирование windows-1252.
///
/// Порт `ConversionUtils.toString(byte[])`. Байты 0x80..=0x9F, не определённые
/// в cp1252, Java-чарсет отображает на соответствующие C1-управляющие символы —
/// здесь то же поведение (`b as char`).
pub fn decode_windows_1252(bytes: &[u8]) -> String {
    bytes
        .iter()
        .map(|&b| match b {
            0x80 => '\u{20AC}',
            0x82 => '\u{201A}',
            0x83 => '\u{0192}',
            0x84 => '\u{201E}',
            0x85 => '\u{2026}',
            0x86 => '\u{2020}',
            0x87 => '\u{2021}',
            0x88 => '\u{02C6}',
            0x89 => '\u{2030}',
            0x8A => '\u{0160}',
            0x8B => '\u{2039}',
            0x8C => '\u{0152}',
            0x8E => '\u{017D}',
            0x91 => '\u{2018}',
            0x92 => '\u{2019}',
            0x93 => '\u{201C}',
            0x94 => '\u{201D}',
            0x95 => '\u{2022}',
            0x96 => '\u{2013}',
            0x97 => '\u{2014}',
            0x98 => '\u{02DC}',
            0x99 => '\u{2122}',
            0x9A => '\u{0161}',
            0x9B => '\u{203A}',
            0x9C => '\u{0153}',
            0x9E => '\u{017E}',
            0x9F => '\u{0178}',
            _ => b as char,
        })
        .collect()
}

/// UTF-16 (code units) → String с заменой некорректных пар на U+FFFD,
/// как Java `new String(bytes, UTF_16LE)`.
pub fn decode_utf16_lossy(units: &[u16]) -> String {
    String::from_utf16_lossy(units)
}

/// Трим, эквивалентный `String.trim()` в Java: убирает символы <= U+0020.
pub fn java_trim(s: &str) -> &str {
    s.trim_matches(|c: char| c <= '\u{0020}')
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_little_endian() {
        let mut r = ByteReader::new(&[0x78, 0x56, 0x34, 0x12]);
        assert_eq!(r.read_u32().unwrap(), 0x1234_5678);
    }

    #[test]
    fn decodes_cp1252() {
        assert_eq!(decode_windows_1252(b"a\x80b"), "a\u{20AC}b");
        assert_eq!(decode_windows_1252(&[0x81]), "\u{0081}");
    }

    #[test]
    fn trims_like_java() {
        assert_eq!(java_trim(" name \u{0000}"), "name");
    }
}
