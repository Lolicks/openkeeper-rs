//! Порт `SprFile`/`SprEntry` (`toniarts.openkeeper.tools.convert.spr`):
//! спрайты курсоров и интерфейса ("PSFB"), RLE + палитра Halftone 256.
//!
//! Оригинал: Copyright (C) 2014-2015 OpenKeeper, GPL-3.0-or-later.

use thiserror::Error;

use crate::bytes::ByteReader;

#[derive(Error, Debug)]
pub enum SprError {
    #[error("This is not sprite file (tag \"{0}\")")]
    BadTag(String),
    #[error("unexpected end of SPR data at offset {0}")]
    Eof(usize),
}

impl From<crate::bytes::UnexpectedEof> for SprError {
    fn from(e: crate::bytes::UnexpectedEof) -> Self {
        SprError::Eof(e.offset)
    }
}

/// Кадр спрайта.
#[derive(Debug, Clone)]
pub struct SprEntry {
    pub width: u16,
    pub height: u16,
    /// RGBA-пиксели (width × height × 4).
    pub pixels: Vec<u8>,
}

/// Windows Halftone Palette 256 (ARGB, как в оригинале).
pub const PALETTE: [u32; 256] = [
    0xFF000000, 0xFF800000, 0xFF008000, 0xFF808000, 0xFF000080, 0xFF800080, 0xFF008080, 0xFFC0C0C0,
    0xFF7F7F7F, 0xFFA6CAF0, 0xFF040404, 0xFF080808, 0xFF0C0C0C, 0xFF111111, 0xFF161616, 0xFF1C1C1C,
    0xFF222222, 0xFF292929, 0xFF555555, 0xFF4D4D4D, 0xFF424242, 0xFF393939, 0xFFFF7C80, 0xFFFF5050,
    0xFFD60093, 0xFFCCECFF, 0xFFEFD6C6, 0xFFE7E7D6, 0xFFADA990, 0xFF330000, 0xFF660000, 0xFF990000,
    0xFFCC0000, 0xFF003300, 0xFF333300, 0xFF663300, 0xFF993300, 0xFFCC3300, 0xFFFF3300, 0xFF006600,
    0xFF336600, 0xFF666600, 0xFF996600, 0xFFCC6600, 0xFFFF6600, 0xFF009900, 0xFF339900, 0xFF669900,
    0xFF999900, 0xFFCC9900, 0xFFFF9900, 0xFF00CC00, 0xFF33CC00, 0xFF66CC00, 0xFF99CC00, 0xFFCCCC00,
    0xFFFFCC00, 0xFF66FF00, 0xFF99FF00, 0xFFCCFF00, 0xFF000033, 0xFF330033, 0xFF660033, 0xFF990033,
    0xFFCC0033, 0xFFFF0033, 0xFF003333, 0xFF333333, 0xFF663333, 0xFF993333, 0xFFCC3333, 0xFFFF3333,
    0xFF006633, 0xFF336633, 0xFF666633, 0xFF996633, 0xFFCC6633, 0xFFFF6633, 0xFF009933, 0xFF339933,
    0xFF669933, 0xFF999933, 0xFFCC9933, 0xFFFF9933, 0xFF00CC33, 0xFF33CC33, 0xFF66CC33, 0xFF99CC33,
    0xFFCCCC33, 0xFFFFCC33, 0xFF33FF33, 0xFF66FF33, 0xFF99FF33, 0xFFCCFF33, 0xFFFFFF33, 0xFF000066,
    0xFF330066, 0xFF660066, 0xFF990066, 0xFFCC0066, 0xFFFF0066, 0xFF003366, 0xFF333366, 0xFF663366,
    0xFF993366, 0xFFCC3366, 0xFFFF3366, 0xFF006666, 0xFF336666, 0xFF666666, 0xFF996666, 0xFFCC6666,
    0xFF009966, 0xFF339966, 0xFF669966, 0xFF999966, 0xFFCC9966, 0xFFFF9966, 0xFF00CC66, 0xFF33CC66,
    0xFF99CC66, 0xFFCCCC66, 0xFFFFCC66, 0xFF00FF66, 0xFF33FF66, 0xFF99FF66, 0xFFCCFF66, 0xFFFF00CC,
    0xFFCC00FF, 0xFF009999, 0xFF993399, 0xFF990099, 0xFFCC0099, 0xFF000099, 0xFF333399, 0xFF660099,
    0xFFCC3399, 0xFFFF0099, 0xFF006699, 0xFF336699, 0xFF663399, 0xFF996699, 0xFFCC6699, 0xFFFF3399,
    0xFF339999, 0xFF669999, 0xFF999999, 0xFFCC9999, 0xFFFF9999, 0xFF00CC99, 0xFF33CC99, 0xFF66CC66,
    0xFF99CC99, 0xFFCCCC99, 0xFFFFCC99, 0xFF00FF99, 0xFF33FF99, 0xFF66CC99, 0xFF99FF99, 0xFFCCFF99,
    0xFFFFFF99, 0xFF0000CC, 0xFF330099, 0xFF6600CC, 0xFF9900CC, 0xFFCC00CC, 0xFF003399, 0xFF3333CC,
    0xFF6633CC, 0xFF9933CC, 0xFFCC33CC, 0xFFFF33CC, 0xFF0066CC, 0xFF3366CC, 0xFF666699, 0xFF9966CC,
    0xFFCC66CC, 0xFFFF6699, 0xFF0099CC, 0xFF3399CC, 0xFF6699CC, 0xFF9999CC, 0xFFCC99CC, 0xFFFF99CC,
    0xFF00CCCC, 0xFF33CCCC, 0xFF66CCCC, 0xFF99CCCC, 0xFFCCCCCC, 0xFFFFCCCC, 0xFF00FFCC, 0xFF33FFCC,
    0xFF66FF99, 0xFF99FFCC, 0xFFCCFFCC, 0xFFFFFFCC, 0xFF3300CC, 0xFF6600FF, 0xFF9900FF, 0xFF0033CC,
    0xFF3333FF, 0xFF6633FF, 0xFF9933FF, 0xFFCC33FF, 0xFFFF33FF, 0xFF0066FF, 0xFF3366FF, 0xFF6666CC,
    0xFF9966FF, 0xFFCC66FF, 0xFFFF66CC, 0xFF0099FF, 0xFF3399FF, 0xFF6699FF, 0xFF9999FF, 0xFFCC99FF,
    0xFFFF99FF, 0xFF00CCFF, 0xFF33CCFF, 0xFF66CCFF, 0xFF99CCFF, 0xFFCCCCFF, 0xFFFFCCFF, 0xFF33FFFF,
    0xFF66FFCC, 0xFF99FFFF, 0xFFCCFFFF, 0xFFFF6666, 0xFF66FF66, 0xFFFFFF66, 0xFF6666FF, 0xFFFF66FF,
    0xFF66FFFF, 0xFFA50021, 0xFF5F5F5F, 0xFF777777, 0xFF868686, 0xFF969696, 0xFFCBCBCB, 0xFFB2B2B2,
    0xFFD7D7D7, 0xFFDDDDDD, 0xFFE3E3E3, 0xFFEAEAEA, 0xFFF1F1F1, 0xFFF8F8F8, 0xFFE0E0E0, 0xFFA0A0A4,
    0xFF808080, 0xFFFF0000, 0xFF00FF00, 0xFFFFFF00, 0xFF0000FF, 0xFFFF00FF, 0xFF00FFFF, 0xFFFFFFFF,
];

/// Порт `SprFile`.
#[derive(Debug, Clone)]
pub struct SprFile {
    pub frames: Vec<SprEntry>,
}

impl SprFile {
    pub fn parse(data: &[u8]) -> Result<Self, SprError> {
        let mut r = ByteReader::new(data);
        let tag = r.read_string(4)?;
        if tag != "PSFB" {
            return Err(SprError::BadTag(tag));
        }
        let frames_count = r.read_u32()? as usize;

        let mut headers = Vec::with_capacity(frames_count);
        for _ in 0..frames_count {
            headers.push((r.read_u16()?, r.read_u16()?, r.read_u32()? as usize));
        }

        // Порт `readData`: RLE-поток от указанного смещения
        let mut frames = Vec::with_capacity(frames_count);
        for (width, height, offset) in headers {
            let w = width as usize;
            let h = height as usize;
            let mut pixels = vec![0u8; w * h * 4];
            let mut x = 0usize;
            let mut y = 0usize;
            let mut run = 0usize;
            let mut pr = ByteReader::new(&data[offset.min(data.len())..]);

            while y < h {
                let color = pr.read_u8()? as usize;
                if run == 0 {
                    if color < 0x80 {
                        run = color;
                        if run == 0 {
                            x = 0;
                            y += 1;
                        }
                    } else {
                        x += (color ^ 0xFF) + 1;
                    }
                } else {
                    if x < w && y < h {
                        let argb = PALETTE[color];
                        let base = (y * w + x) * 4;
                        // ARGB int -> RGBA байты
                        pixels[base] = (argb >> 16) as u8;
                        pixels[base + 1] = (argb >> 8) as u8;
                        pixels[base + 2] = argb as u8;
                        pixels[base + 3] = (argb >> 24) as u8;
                    }
                    x += 1;
                    run -= 1;
                }
            }

            frames.push(SprEntry {
                width,
                height,
                pixels,
            });
        }

        Ok(SprFile { frames })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spr_file(width: u16, height: u16, rle: &[u8]) -> Vec<u8> {
        let data_offset = 8 + 8; // заголовок (8) + одна запись (8)
        let mut out = Vec::new();
        out.extend_from_slice(b"PSFB");
        out.extend_from_slice(&1u32.to_le_bytes());
        out.extend_from_slice(&width.to_le_bytes());
        out.extend_from_slice(&height.to_le_bytes());
        out.extend_from_slice(&(data_offset as u32).to_le_bytes());
        out.extend_from_slice(rle);
        out
    }

    #[test]
    fn parses_frame_and_palette_rgba() {
        // RLE: 2 пикселя — сначала счётчик 2, затем цвета палитры 5 и 6,
        // затем 0 (переход на новую строку, y становится равен height).
        let file = spr_file(2, 1, &[2, 5, 6, 0]);
        let spr = SprFile::parse(&file).unwrap();
        assert_eq!(spr.frames.len(), 1);
        let frame = &spr.frames[0];
        assert_eq!((frame.width, frame.height), (2, 1));
        // PALETTE[5] = 0xFF800080, PALETTE[6] = 0xFF008080 → RGBA.
        assert_eq!(&frame.pixels[0..4], &[0x80, 0x00, 0x80, 0xFF]);
        assert_eq!(&frame.pixels[4..8], &[0x00, 0x80, 0x80, 0xFF]);
    }

    #[test]
    fn transparent_skip_does_not_paint() {
        // 0xFE >= 0x80: x += (0xFE ^ 0xFF) + 1 = 2, затем 0 завершает строку.
        let file = spr_file(1, 1, &[0xFE, 0]);
        let spr = SprFile::parse(&file).unwrap();
        assert_eq!(spr.frames[0].pixels, vec![0, 0, 0, 0]);
    }

    #[test]
    fn palette_matches_java_endpoints() {
        assert_eq!(PALETTE.len(), 256);
        assert_eq!(PALETTE[0], 0xFF00_0000);
        assert_eq!(PALETTE[255], 0xFFFF_FFFF);
        assert_eq!(PALETTE[5], 0xFF80_0080);
        assert_eq!(PALETTE[6], 0xFF00_8080);
    }

    #[test]
    fn rejects_bad_tag() {
        assert!(matches!(SprFile::parse(b"NOPE"), Err(SprError::BadTag(_))));
    }
}
