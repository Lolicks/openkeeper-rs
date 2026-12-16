//! Порт `Dk2TextureDecoder`, `EngineTextureDecoder`, `EngineTexturesFile`
//! (`toniarts.openkeeper.tools.convert.textures`).
//!
//! Кастомный DCT-кодек текстур Bullfrog/EA (код George Gensure).
//! Java-семантика int/long сохранена: wrapping-арифметика обязательна.
//!
//! Оригинал: Copyright (C) 2014-2015 OpenKeeper, GPL-3.0-or-later.

use thiserror::Error;

use crate::bytes::{decode_windows_1252, ByteReader};

#[derive(Error, Debug)]
pub enum TextureError {
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
    #[error("Header should be \"TCHC\" and it was \"{0}\"! Cancelling!")]
    BadHeader(String),
    #[error("texture data too short for {width}x{height}")]
    TooShort { width: u32, height: u32 },
    /// Java `bs_read` индексирует `bs[word_index]` без проверки (AIOOBE).
    /// Здесь выход за диапазон — явная ошибка битого потока.
    #[error("texture bitstream read out of bounds (bit position {pos}, {len} 32-bit word(s))")]
    BitstreamOutOfBounds { pos: i32, len: usize },
    /// Java на рассинхронизированных данных либо зацикливается, либо бросает
    /// AIOOBE. Возвращаем ошибку вместо молчаливого неполного результата.
    #[error("corrupt texture data: {0}")]
    CorruptData(&'static str),
    /// Java `readUnsignedInteger() - 8` даёт отрицательный int; здесь —
    /// явная ошибка вместо wrapping-подстановки огромного u32.
    #[error("texture entry size {size} is smaller than its 8-byte header")]
    BadEntrySize { size: u32 },
}

impl From<crate::bytes::UnexpectedEof> for TextureError {
    fn from(e: crate::bytes::UnexpectedEof) -> Self {
        TextureError::Io(std::io::Error::new(std::io::ErrorKind::UnexpectedEof, e.to_string()))
    }
}

/// Порт `magic_input_table_6c10c0`.
const MAGIC_INPUT_TABLE: [u32; 64] = [
    0x2000  , 0x1712  , 0x187E  , 0x1B37  , 0x2000  , 0x28BA  , 0x3B21  , 0x73FC  ,
    0x1712  , 0x10A2  , 0x11A8  , 0x139F  , 0x1712  , 0x1D5D  , 0x2AA1  , 0x539F  ,
    0x187E  , 0x11A8  , 0x12BF  , 0x14D4  , 0x187E  , 0x1F2C  , 0x2D41  , 0x58C5  ,
    0x1B37  , 0x139F  , 0x14D4  , 0x1725  , 0x1B37  , 0x22A3  , 0x3249  , 0x62A3  ,
    0x2000  , 0x1712  , 0x187E  , 0x1B37  , 0x2000  , 0x28BA  , 0x3B21  , 0x73FC  ,
    0x28BA  , 0x1D5D  , 0x1F2C  , 0x22A3  , 0x28BA  , 0x33D6  , 0x4B42  , 0x939F  ,
    0x3B21  , 0x2AA1  , 0x2D41  , 0x3249  , 0x3B21  , 0x4B42  , 0x6D41  , 0x0D650 ,
    0x73FC  , 0x539F  , 0x58C5  , 0x62A3  , 0x73FC  , 0x939F  , 0x0D650 , 0x1A463 ,
];

/// Порт `dc_control_table_7af0e0` — ровно 224 значения, как в скомпилированной
/// Java-таблице. Числа `/* 60 */`, `/* 72 */` и т.п. в Java-исходнике — это
/// блочные комментарии-метки, а не элементы массива: включать их нельзя,
/// иначе сдвигаются все control-слова.
const DC_CONTROL_TABLE: [u32; 224] = [
    0x00000000, 0x0000003f, 0x00000037, 0x0000003e, 0x0000003d, 0x00000036, 0x0000002f,
    0x00000027, 0x0000002e, 0x00000035, 0x0000003c, 0x0000003b, 0x00000034, 0x0000002d,
    0x00000026, 0x0000001f, 0x00000017, 0x0000001e, 0x00000025, 0x0000002c, 0x00000033,
    0x0000003a, 0x00000039, 0x00000032, 0x0000002b, 0x00000024, 0x0000001d, 0x00000016,
    0x0000000f, 0x00000007, 0x0000000e, 0x00000015, 0x0000001c, 0x00000023, 0x0000002a,
    0x00000031, 0x00000038, 0x00000030, 0x00000029, 0x00000022, 0x0000001b, 0x00000014,
    0x0000000d, 0x00000006, 0x00000005, 0x0000000c, 0x00000013, 0x0000001a, 0x00000021,
    0x00000028, 0x00000020, 0x00000019, 0x00000012, 0x0000000b, 0x00000004, 0x00000003,
    0x0000000a, 0x00000011, 0x00000018, 0x00000010, 0x00000009, 0x00000002, 0x00000001,
    0x00000008, 0x00040102, 0x00040301, 0x00030201, 0x00030201, 0x00024100, 0x00024100,
    0x00024100, 0x00024100, 0x00020101, 0x00020101, 0x00020101, 0x00020101, 0x00064200,
    0x00064200, 0x00064200, 0x00064200, 0x00070302, 0x00070302, 0x00070a01, 0x00070a01,
    0x00070104, 0x00070104, 0x00070901, 0x00070901, 0x00060801, 0x00060801, 0x00060801,
    0x00060801, 0x00060701, 0x00060701, 0x00060701, 0x00060701, 0x00060202, 0x00060202,
    0x00060202, 0x00060202, 0x00060601, 0x00060601, 0x00060601, 0x00060601, 0x00080e01,
    0x00080106, 0x00080d01, 0x00080c01, 0x00080402, 0x00080203, 0x00080105, 0x00080b01,
    0x00050103, 0x00050103, 0x00050103, 0x00050103, 0x00050103, 0x00050103, 0x00050103,
    0x00050103, 0x00050501, 0x00050501, 0x00050501, 0x00050501, 0x00050501, 0x00050501,
    0x00050501, 0x00050501, 0x00050401, 0x00050401, 0x00050401, 0x00050401, 0x00050401,
    0x00050401, 0x00050401, 0x00050401, 0x000a1101, 0x000a0602, 0x000a0107, 0x000a0303,
    0x000a0204, 0x000a1001, 0x000a0f01, 0x000a0502, 0x000c010b, 0x000c0902, 0x000c0503,
    0x000c010a, 0x000c0304, 0x000c0802, 0x000c1601, 0x000c1501, 0x000c0109, 0x000c1401,
    0x000c1301, 0x000c0205, 0x000c0403, 0x000c0108, 0x000c0702, 0x000c1201, 0x000d0b02,
    0x000d0a02, 0x000d0603, 0x000d0404, 0x000d0305, 0x000d0207, 0x000d0206, 0x000d010f,
    0x000d010e, 0x000d010d, 0x000d010c, 0x000d1b01, 0x000d1a01, 0x000d1901, 0x000d1801,
    0x000d1701, 0x000e011f, 0x000e011e, 0x000e011d, 0x000e011c, 0x000e011b, 0x000e011a,
    0x000e0119, 0x000e0118, 0x000e0117, 0x000e0116, 0x000e0115, 0x000e0114, 0x000e0113,
    0x000e0112, 0x000e0111, 0x000e0110, 0x000f0128, 0x000f0127, 0x000f0126, 0x000f0125,
    0x000f0124, 0x000f0123, 0x000f0122, 0x000f0121, 0x000f0120, 0x000f020e, 0x000f020d,
    0x000f020c, 0x000f020b, 0x000f020a, 0x000f0209, 0x000f0208, 0x00100212, 0x00100211,
    0x00100210, 0x0010020f, 0x00100703, 0x00101102, 0x00101002, 0x00100f02, 0x00100e02,
    0x00100d02, 0x00100c02, 0x00102001, 0x00101f01, 0x00101e01, 0x00101d01, 0x00101c01,
];

/// Порт `jump_table_7af4e0` (256 значений u16).
const JUMP_TABLE: [u16; 256] = [
    0x2   , 0x2   , 0x2   , 0x2   , 0x2   , 0x2   , 0x2   , 0x2   , 0x2   , 0x2   , 0x2   , 0x2   ,
    0x2   , 0x2   , 0x2   , 0x2   , 0x2   , 0x2   , 0x2   , 0x2   , 0x2   , 0x2   , 0x2   , 0x2   ,
    0x2   , 0x2   , 0x2   , 0x2   , 0x2   , 0x2   , 0x2   , 0x2   , 0x2   , 0x2   , 0x2   , 0x2   ,
    0x2   , 0x2   , 0x2   , 0x2   , 0x2   , 0x2   , 0x2   , 0x2   , 0x2   , 0x2   , 0x2   , 0x2   ,
    0x2   , 0x2   , 0x2   , 0x2   , 0x2   , 0x2   , 0x2   , 0x2   , 0x2   , 0x2   , 0x2   , 0x2   ,
    0x2   , 0x2   , 0x2   , 0x2   , 0x12  , 0x12  , 0x12  , 0x12  , 0x12  , 0x12  , 0x12  , 0x12  ,
    0x12  , 0x12  , 0x12  , 0x12  , 0x12  , 0x12  , 0x12  , 0x12  , 0x12  , 0x12  , 0x12  , 0x12  ,
    0x12  , 0x12  , 0x12  , 0x12  , 0x12  , 0x12  , 0x12  , 0x12  , 0x12  , 0x12  , 0x12  , 0x12  ,
    0x12  , 0x12  , 0x12  , 0x12  , 0x12  , 0x12  , 0x12  , 0x12  , 0x12  , 0x12  , 0x12  , 0x12  ,
    0x12  , 0x12  , 0x12  , 0x12  , 0x12  , 0x12  , 0x12  , 0x12  , 0x12  , 0x12  , 0x12  , 0x12  ,
    0x12  , 0x12  , 0x12  , 0x12  , 0x12  , 0x12  , 0x12  , 0x12  , 0x22  , 0x22  , 0x22  , 0x22  ,
    0x22  , 0x22  , 0x22  , 0x22  , 0x22  , 0x22  , 0x22  , 0x22  , 0x22  , 0x22  , 0x22  , 0x22  ,
    0x22  , 0x22  , 0x22  , 0x22  , 0x22  , 0x22  , 0x22  , 0x22  , 0x22  , 0x22  , 0x22  , 0x22  ,
    0x22  , 0x22  , 0x22  , 0x22  , 0x22  , 0x22  , 0x22  , 0x22  , 0x22  , 0x22  , 0x22  , 0x22  ,
    0x22  , 0x22  , 0x22  , 0x22  , 0x22  , 0x22  , 0x22  , 0x22  , 0x22  , 0x22  , 0x22  , 0x22  ,
    0x22  , 0x22  , 0x22  , 0x22  , 0x22  , 0x22  , 0x22  , 0x22  , 0x22  , 0x22  , 0x22  , 0x22  ,
    0x33  , 0x33  , 0x33  , 0x33  , 0x33  , 0x33  , 0x33  , 0x33  , 0x33  , 0x33  , 0x33  , 0x33  ,
    0x33  , 0x33  , 0x33  , 0x33  , 0x33  , 0x33  , 0x33  , 0x33  , 0x33  , 0x33  , 0x33  , 0x33  ,
    0x33  , 0x33  , 0x33  , 0x33  , 0x33  , 0x33  , 0x33  , 0x33  , 0x44  , 0x44  , 0x44  , 0x44  ,
    0x44  , 0x44  , 0x44  , 0x44  , 0x44  , 0x44  , 0x44  , 0x44  , 0x44  , 0x44  , 0x44  , 0x44  ,
    0x55  , 0x55  , 0x55  , 0x55  , 0x55  , 0x55  , 0x55  , 0x55  , 0x66  , 0x66  , 0x66  , 0x66  ,
    0x77  , 0x77  , 0x88  , 0x0   ,
];

/// Порт констант декодера.
const NORM_7AF038: i64 = 0x5A82_799A;
const FLOAT_7AF03C: f32 = 5.411_961e-1;
const FLOAT_7AF040: f32 = 1.306_563;
const FLOAT_7AF044: f32 = 3.826_834_3e-1;
const FLOAT_7AF000: f32 = 1.048_576e6;
const FLOAT_7AF004: f32 = 8.388_608e6;
const FLOAT_7AF008: f32 = 1.169;
const FLOAT_7AF00C: f32 = -8.13e-1;
const FLOAT_7AF010: f32 = -3.91e-1;
const FLOAT_7AF014: f32 = 1.602;
const FLOAT_7AF018: f32 = 2.025;
const DOUBLE_7AF048: f64 = 6.755_399_441_088_52e15;

/// `magic_output_table` — вычисляется из `magic_input_table` (static init).
fn magic_output_table() -> [i32; 64] {
    let mut out = [0i32; 64];
    for i in 0..64 {
        let d = ((MAGIC_INPUT_TABLE[i] & 0xfffe_0000) >> 3) as i32;
        let a = ((MAGIC_INPUT_TABLE[i] & 0x0001_ffff) << 3) as i32;
        out[i] = d.wrapping_add(a);
    }
    out
}

/// Порт `Dk2TextureDecoder`.
pub struct Dk2TextureDecoder {
    /// Битовый поток: u32-слова (zero-extended, как `readUnsignedIntegerAsLong`).
    bs: Vec<u64>,
    /// Имя текущей текстуры (для диагностики).
    pub current_name: String,
    bs_index: i32,
    bs_red: i64,
    bs_green: i64,
    bs_blue: i64,
    bs_alpha: i64,
    decompress2_chunk: [i32; 256],
    decompress3_chunk: [i32; 288],
    decompress4_chunk: [i32; 512],
    magic_output: [i32; 64],
}

/// Результат декодирования: пиксели в обычном `0xAARRGGBB`.
#[derive(Debug)]
pub struct DecodedTexture {
    pub width: u32,
    pub height: u32,
    pub alpha_flag: bool,
    /// width × height пикселей `0xAARRGGBB`.
    pub pixels: Vec<u32>,
}

impl Dk2TextureDecoder {
    pub fn new() -> Self {
        Self {
            bs: Vec::new(),
            current_name: String::new(),
            bs_index: 0,
            bs_red: 0,
            bs_green: 0,
            bs_blue: 0,
            bs_alpha: 0,
            decompress2_chunk: [0; 256],
            decompress3_chunk: [0; 288],
            decompress4_chunk: [0; 512],
            magic_output: magic_output_table(),
        }
    }

    /// Порт `bs_read(int pos, int bits)`.
    ///
    /// Java читает `bs[word_index]` без проверки границы (AIOOBE). Повторяем
    /// проверку w2 (`word_index + 1 < len`), но выход за пределы первого слова
    /// (включая отрицательный `word_index`) отдаём как ошибку, а не нули:
    /// нули маскировали бы битый поток.
    fn bs_read(&self, pos: i32, bits: u32) -> Result<i64, TextureError> {
        let word_index = pos >> 5;
        if word_index < 0 || word_index as usize >= self.bs.len() {
            return Err(TextureError::BitstreamOutOfBounds {
                pos,
                len: self.bs.len(),
            });
        }
        let word_index = word_index as usize;
        let shamt = (pos & 0x1f) as u32;
        let mut w1 = (self.bs[word_index] << shamt) & 0xFFFF_FFFF;
        let w2 = if shamt != 0 && word_index + 1 < self.bs.len() {
            (self.bs[word_index + 1] >> (32 - shamt)) & 0xFFFF_FFFF
        } else {
            0
        };
        w1 |= w2;
        Ok((w1 >> (32 - bits)) as i64)
    }

    /// Порт `decompress_func1(IntBuffer in, IntBuffer out)`.
    ///
    /// Читает 8 int из `inp` (позиции 0..8), пишет 8 int с шагом 9.
    fn decompress_func1(inp: &[i32], inp_start: usize, out: &mut [i32], out_start: usize) {
        let get = |i: usize| -> i32 { inp[inp_start + i] };

        if (get(1) | get(2) | get(3) | get(4) | get(6) | get(7)) == 0 {
            let a = get(0);
            for k in 0..8 {
                out[out_start + k * 9] = a;
            }
            return;
        }

        let mut b = get(5).wrapping_sub(get(3));
        let c = get(1).wrapping_sub(get(7));
        let i = get(3).wrapping_add(get(5));
        let mut a = get(7).wrapping_add(get(1));
        // Java: `double xf = b;` — дальнейшие вычисления в double,
        // float-константы продвигаются без потерь. f32 здесь давал редкие
        // off-by-one в пикселях.
        let xf = f64::from(b);
        let xg = f64::from(c);
        let p = i.wrapping_add(a);
        a = a.wrapping_sub(i);

        let rxs = xg + xf;
        let rxf = xf * f64::from(FLOAT_7AF03C) + f64::from(FLOAT_7AF044) * rxs;
        let rxg = xg * f64::from(FLOAT_7AF040) - f64::from(FLOAT_7AF044) * rxs;
        let ra = (rxf + if rxf > 0.0 { 0.5f64 } else { -0.5f64 }) as i32;
        let rb = (rxg + if rxg > 0.0 { 0.5f64 } else { -0.5f64 }) as i32;

        let sa = a;
        let rx = (sa as i64).wrapping_mul(NORM_7AF038);
        let mut d = (rx >> 32) as i32;

        b = get(6);
        d = d.wrapping_add(d);
        a = get(2);

        let mut c = ra;
        let mut i = rb;
        c = c.wrapping_add(d);
        d = d.wrapping_add(i);
        i = i.wrapping_add(p);
        let sc = (c as u32) as i64;
        let sd = (d as u32) as i64;
        let si = (i as u32) as i64;
        c = get(0);
        d = get(4);
        let s = b.wrapping_add(a);
        a = a.wrapping_sub(b);
        b = d.wrapping_add(c);
        c = c.wrapping_sub(d);

        let sa = a;
        let rx = (sa as i64).wrapping_mul(NORM_7AF038);
        let mut d = (rx >> 32) as i32;
        d = d.wrapping_add(d);

        out[out_start + 18] = ((c.wrapping_sub(d)) as i64)
            .wrapping_add(sc) as i32;
        out[out_start + 45] = ((c.wrapping_sub(d)) as i64)
            .wrapping_sub(sc) as i32;
        out[out_start + 27] = b
            .wrapping_sub(s.wrapping_add(d))
            .wrapping_add(ra);
        out[out_start + 36] = b
            .wrapping_sub(s.wrapping_add(d))
            .wrapping_sub(ra);
        out[out_start] = s
            .wrapping_add(d)
            .wrapping_add(b)
            .wrapping_add(si as i32);
        out[out_start + 9] = (sd as i32)
            .wrapping_add(d)
            .wrapping_add(c);
        out[out_start + 54] = d.wrapping_add(c).wrapping_sub(sd as i32);
        out[out_start + 63] = s
            .wrapping_add(d)
            .wrapping_add(b)
            .wrapping_sub(si as i32);
        let _ = p;
    }

    /// Порт `decompress_func2(IntBuffer in, IntBuffer out)`.
    fn decompress_func2(inp: &[i32], inp_start: usize, out: &mut [i32], out_start: usize) {
        let get = |i: usize| -> i32 { inp[inp_start + i] };

        let mut b = get(5).wrapping_sub(get(3));
        let c = get(1).wrapping_sub(get(7));
        let i = get(3).wrapping_add(get(5));
        let mut a = get(7).wrapping_add(get(1));
        // Java: `double xf = b;` — дальнейшие вычисления в double,
        // float-константы продвигаются без потерь. f32 здесь давал редкие
        // off-by-one в пикселях.
        let xf = f64::from(b);
        let xg = f64::from(c);
        let p = i.wrapping_add(a);
        a = a.wrapping_sub(i);

        let rxs = xg + xf;
        let rxf = xf * f64::from(FLOAT_7AF03C) + f64::from(FLOAT_7AF044) * rxs;
        let rxg = xg * f64::from(FLOAT_7AF040) - f64::from(FLOAT_7AF044) * rxs;
        let ra = (rxf + if rxf > 0.0 { 0.5f64 } else { -0.5f64 }) as i32;
        let rb = (rxg + if rxg > 0.0 { 0.5f64 } else { -0.5f64 }) as i32;

        let sa = a;
        let rx = (sa as i64).wrapping_mul(NORM_7AF038);
        let mut d = (rx >> 32) as i32;

        b = get(6);
        d = d.wrapping_add(d);
        a = get(2);

        let mut c = ra;
        let mut i = rb;
        c = c.wrapping_add(d);
        d = d.wrapping_add(i);
        i = i.wrapping_add(p);
        let sc = (c as u32) as i64;
        let sd = (d as u32) as i64;
        let si = (i as u32) as i64;
        c = get(0);
        d = get(4);
        let mut s = b.wrapping_add(a);
        a = a.wrapping_sub(b);
        b = d.wrapping_add(c);
        c = c.wrapping_sub(d);

        let sa = a;
        let rx = (sa as i64).wrapping_mul(NORM_7AF038);
        let mut d = (rx >> 32) as i32;
        d = d.wrapping_add(d);

        let p = sc as i32;
        s = s.wrapping_add(d);
        a = d.wrapping_add(c);
        c = c.wrapping_sub(d);
        let mut d = s.wrapping_add(b);
        b = b.wrapping_sub(s);
        s = c.wrapping_add(p);
        c = c.wrapping_sub(p);
        let mut p = ra;
        out[out_start + 2] = s;
        s = sd as i32;
        out[out_start + 5] = c;
        c = b.wrapping_add(p);
        b = b.wrapping_sub(p);
        p = si as i32;
        out[out_start + 3] = c;
        out[out_start + 4] = b;
        b = s.wrapping_add(a);
        a = a.wrapping_sub(s);
        c = d.wrapping_add(p);
        d = d.wrapping_sub(p);
        out[out_start] = c;
        out[out_start + 1] = b;
        out[out_start + 6] = a;
        out[out_start + 7] = d;
        let _ = p;
    }

    /// Порт `prepare_decompress(int value, int pos)` — возвращает новую позицию.
    ///
    /// Java на битых данных зацикливается (`while (true)`) или бросает AIOOBE
    /// при неверном `magic_index`/`out_index`. Все такие случаи отдаём как
    /// ошибку: молча вернуть текущую позицию означало бы продолжить
    /// декодирование с неполным/мусорным результатом.
    fn prepare_decompress(&mut self, value: i32, pos: i32) -> Result<i32, TextureError> {
        let mut xindex: i32 = 0;
        let mut index: i32 = 0;
        let mut control_word: i32 = 0;
        let mut magic_index: i32 = 0x3f;
        let mut are_we_done = false;
        let mut pos = pos;
        // Java на рассинхронизированных данных зацикливается; здесь — предохранитель
        let mut guard = 0u32;

        self.decompress2_chunk[0] = value.wrapping_mul(self.magic_output[0]);
        for item in self.decompress2_chunk.iter_mut().skip(1) {
            *item = 0;
        }

        loop {
            guard += 1;
            log::debug!(
                "DCT iter {} pos {} magic {} control {:#x} index {} done {}",
                guard, pos, magic_index, control_word, index, are_we_done
            );
            if guard > 4096 {
                log::warn!("DCT [{}]: prepare_decompress guard trip — data desync", self.current_name);
                return Err(TextureError::CorruptData(
                    "prepare_decompress did not converge (bitstream desync)",
                ));
            }
            if !are_we_done {
                let read = self.bs_read(pos, 17)? as i32;
                xindex = read;
                index = read;
            }
            if index >= 0x8000 || are_we_done {
                if !are_we_done {
                    index >>= 13;
                    control_word = DC_CONTROL_TABLE[(60 + index) as usize] as i32;
                }
                are_we_done = false;
                if (control_word & 0xff00) == 0x4100 {
                    return Ok(pos.wrapping_add(control_word >> 16));
                }
                if (control_word & 0xff00) > 0x4100 {
                    // Прочитать следующий control
                    pos = pos.wrapping_add(control_word >> 16);
                    let mut unk14 = self.bs_read(pos, 14)? as i32;
                    pos += 14;
                    magic_index = ((magic_index as i16)
                        .wrapping_sub(((unk14 & 0xff00) >> 8) as i16))
                        as i32;
                    unk14 &= 0xff;
                    if unk14 != 0 {
                        if unk14 != 0x80 {
                            if unk14 > 0x80 {
                                unk14 -= 0x100;
                            }
                            magic_index = ((magic_index as i16).wrapping_sub(1)) as i32;
                        } else {
                            unk14 = self.bs_read(pos, 8)? as i32;
                            pos += 8;
                            unk14 = unk14.wrapping_sub(0x100);
                        }
                    } else {
                        unk14 = self.bs_read(pos, 8)? as i32;
                        pos += 8;
                    }
                    control_word = unk14;
                } else {
                    let rem = control_word >> 16;
                    let mut xoramt: i32 = 0;

                    magic_index = ((magic_index as i16)
                        .wrapping_sub(((control_word & 0xff00) >> 8) as i16))
                        as i32;
                    let bit_to_test = 16 - rem;
                    // Java: 1 << (bit_to_test & 31)
                    let mask = 1i32.wrapping_shl((bit_to_test & 31) as u32);
                    if (xindex & mask) != 0 {
                        xoramt = !0;
                    }
                    control_word &= 0xff;
                    control_word ^= xoramt;
                    pos += 1;
                    control_word = control_word.wrapping_sub(xoramt);
                    pos += rem;
                }
                let mi_idx = magic_index + 1;
                if mi_idx < 0 || mi_idx as usize >= DC_CONTROL_TABLE.len() {
                    // В Java здесь был бы ArrayIndexOutOfBounds: битовый поток
                    // разсинхронизировался.
                    log::warn!("DCT [{}]: magic_index out of range ({magic_index})", self.current_name);
                    return Err(TextureError::CorruptData(
                        "prepare_decompress magic_index out of range",
                    ));
                }
                let out_index = DC_CONTROL_TABLE[mi_idx as usize] as usize;
                if out_index >= self.decompress2_chunk.len()
                    || out_index >= self.magic_output.len()
                {
                    log::warn!("DCT [{}]: out_index {} за пределами чанка — data desync", self.current_name, out_index);
                    return Err(TextureError::CorruptData(
                        "prepare_decompress output index out of range",
                    ));
                }
                self.decompress2_chunk[out_index] =
                    ((control_word as i16) as i32).wrapping_mul(self.magic_output[out_index]);
                continue;
            } else if index >= 0x800 {
                index >>= 9;
                control_word = DC_CONTROL_TABLE[(72 + index) as usize] as i32;
                are_we_done = true;
                continue;
            } else if index >= 0x400 {
                index >>= 7;
                control_word = DC_CONTROL_TABLE[(128 + index) as usize] as i32;
                are_we_done = true;
                continue;
            } else if index >= 0x200 {
                index >>= 5;
                control_word = DC_CONTROL_TABLE[(128 + index) as usize] as i32;
                are_we_done = true;
                continue;
            } else if index >= 0x100 {
                index >>= 4;
                control_word = DC_CONTROL_TABLE[(144 + index) as usize] as i32;
                are_we_done = true;
                continue;
            } else if index >= 0x80 {
                index >>= 3;
                control_word = DC_CONTROL_TABLE[(160 + index) as usize] as i32;
                are_we_done = true;
                continue;
            } else if index >= 0x40 {
                index >>= 2;
                control_word = DC_CONTROL_TABLE[(176 + index) as usize] as i32;
                are_we_done = true;
                continue;
            } else if index >= 0x20 {
                index >>= 1;
                control_word = DC_CONTROL_TABLE[(192 + index) as usize] as i32;
                are_we_done = true;
                continue;
            }
        }
    }

    fn clamp(n: i32, min: i32, max: i32) -> i32 {
        if n < min {
            return min;
        }
        if n > max {
            return max;
        }
        n
    }

    /// Порт упаковки `EngineTextureDecoder.decompress_block` в наш `0xAARRGGBB`.
    ///
    /// Java пишет `value = R | G<<16 | B<<8 | A<<24` и кладёт его
    /// little-endian; `ImageUtil` читает байты как R/G/B, поэтому реальные
    /// каналы: R = ir, G = ib, B = ig (ir/ig/ib — имена из Java-кода).
    fn pack_argb(ir: i32, ig: i32, ib: i32, a: i32, alpha_flag: bool) -> u32 {
        let mut value = (Self::clamp(ir, 0, 255) as u32) << 16;
        value |= (Self::clamp(ib, 0, 255) as u32) << 8;
        value |= Self::clamp(ig, 0, 255) as u32;
        if alpha_flag {
            value |= ((Self::clamp(a, 0, 255) as u32) & 0xFF) << 24;
        } else {
            value |= 0xff00_0000;
        }
        value
    }

    /// Порт `decompress(boolean alphaFlag)` — один канал (red/green/blue/alpha).
    fn decompress_channel(
        &mut self,
        bs_pos: &mut i32,
        channel: usize,
        offset: usize,
    ) -> Result<(), TextureError> {
        let mut accumulator: i64 = match channel {
            0 => self.bs_red,
            1 => self.bs_green,
            2 => self.bs_blue,
            _ => self.bs_alpha,
        };
        let mut value: i32 = 0;
        let jt_index = self.bs_read(*bs_pos, 8)? as usize;
        let mut jt_value = JUMP_TABLE[jt_index.min(255)] as i32;
        *bs_pos += jt_value & 0xf;
        jt_value >>= 4;
        if jt_value != 0 {
            // значение знаковое
            value = self.bs_read(*bs_pos, jt_value as u32)? as i32;
            if (value & (1 << (jt_value - 1))) == 0 {
                value -= (1 << jt_value) - 1;
            }
            *bs_pos += jt_value;
        }

        accumulator += value as i64;
        let blanket_fill = self.bs_read(*bs_pos, 2)? as i32;
        if blanket_fill == 2 {
            *bs_pos += 2;
            for j in 0..8usize {
                for i in 0..8usize {
                    // КРАСНЫЙ канал в оригинале использует int-сдвиг,
                    // остальные — long-сдвиг (разница в младших 16 битах)
                    if offset == 0 {
                        self.decompress4_chunk[j * 64 + i] =
                            (accumulator as i32).wrapping_shl(16);
                    } else {
                        self.decompress4_chunk[j * 64 + i + offset] =
                            accumulator.wrapping_shl(16) as i32;
                    }
                }
            }
            self.bs_index = *bs_pos;
        } else {
            self.bs_index = self.prepare_decompress(accumulator as i32, *bs_pos)?;
            for i in 0..8usize {
                Self::decompress_func1(
                    &self.decompress2_chunk,
                    i * 8,
                    &mut self.decompress3_chunk,
                    i,
                );
            }
            for i in 0..8usize {
                Self::decompress_func2(
                    &self.decompress3_chunk,
                    i * 9,
                    &mut self.decompress4_chunk,
                    i * 64 + offset,
                );
            }
        }
        match channel {
            0 => self.bs_red = accumulator,
            1 => self.bs_green = accumulator,
            2 => self.bs_blue = accumulator,
            _ => self.bs_alpha = accumulator,
        }
        Ok(())
    }

    /// Порт `EngineTextureDecoder.decompress(boolean alphaFlag)`.
    fn decompress(&mut self, alpha_flag: bool) -> Result<(), TextureError> {
        let mut bs_pos = self.bs_index;

        // red (offset 0, int-сдвиг)
        self.decompress_channel(&mut bs_pos, 0, 0)?;
        bs_pos = self.bs_index;

        // green (offset 9)
        self.decompress_channel(&mut bs_pos, 1, 9)?;
        bs_pos = self.bs_index;

        // blue (offset 18)
        self.decompress_channel(&mut bs_pos, 2, 18)?;
        bs_pos = self.bs_index;

        // alpha (offset 27)
        if !alpha_flag {
            return Ok(());
        }
        // Java после канала alpha не перезаписывает `bs_index`: позицию для
        // следующего блока оставляет сам `prepare_decompress`.
        self.decompress_channel(&mut bs_pos, 3, 27)
    }

    /// Порт `EngineTextureDecoder.decompress_block(ByteBuffer, stride, alphaFlag)`.
    fn decompress_block(
        &mut self,
        out: &mut [u32],
        out_start: usize,
        stride: usize,
        alpha_flag: bool,
    ) -> Result<(), TextureError> {
        self.decompress(alpha_flag)?;

        let inp = &self.decompress4_chunk;
        let mut out_pos = out_start;
        let mut inp_pos = 0usize;
        for _j in 0..8 {
            for i in 0..8usize {
                let r = inp[inp_pos + i] as f32;
                let g = inp[inp_pos + i + 18] as f32;
                let b = inp[inp_pos + i + 9] as f32;
                let a = inp[inp_pos + i + 27];

                // Java: float-арифметика, затем + double
                let d1 = (FLOAT_7AF014 * (g - FLOAT_7AF004) + FLOAT_7AF008 * (r - FLOAT_7AF000)) as f64
                    + DOUBLE_7AF048;
                let xr = (d1 + if d1 > 0.0 { 0.5f64 } else { -0.5f64 }) as i64 & 0xFFFF_FFFF;
                let ir = xr as i32;
                let d2 = (FLOAT_7AF018 * (b - FLOAT_7AF004) + FLOAT_7AF008 * (r - FLOAT_7AF000)) as f64
                    + DOUBLE_7AF048;
                let xg = (d2 + if d2 > 0.0 { 0.5f64 } else { -0.5f64 }) as i64 & 0xFFFF_FFFF;
                let ig = xg as i32;
                let d3 = (FLOAT_7AF010 * (b - FLOAT_7AF004)
                    + FLOAT_7AF00C * (g - FLOAT_7AF004)
                    + FLOAT_7AF008 * (r - FLOAT_7AF000)) as f64
                    + DOUBLE_7AF048;
                let xb = (d3 + if d3 > 0.0 { 0.5f64 } else { -0.5f64 }) as i64 & 0xFFFF_FFFF;
                let ib = xb as i32;

                // Java (EngineTextureDecoder.decompress_block) пишет value
                // little-endian байтами [R, B, G, A] (ir, ib, ig, a), а
                // ImageUtil читает их как R/G/B. Наш формат — обычный
                // 0xAARRGGBB, поэтому ir и ig меняются местами:
                // R = ir, G = ib, B = ig.
                out[out_pos + i] =
                    Self::pack_argb(ir >> 16, ig >> 16, ib >> 16, a >> 16, alpha_flag);
            }
            out_pos += stride;
            inp_pos += 64;
        }
        Ok(())
    }

    /// Порт `LoadingScreenTextureDecoder.decompress_block`.
    ///
    /// Ключевая особенность Java: при `alphaFlag == true` пиксели вообще не
    /// записываются (в коде стоит закомментированный `dkabort`), поэтому
    /// изображение остаётся нулевым (прозрачным).
    fn decompress_block_loading(
        &mut self,
        out: &mut [u32],
        out_start: usize,
        stride: usize,
        alpha_flag: bool,
    ) -> Result<(), TextureError> {
        let mut bs_pos = self.bs_index;
        let red = self.bs_read(bs_pos, 8)? as i32;
        self.bs_index = self.prepare_decompress(red, bs_pos + 8)?;
        for i in 0..8usize {
            Self::decompress_func1(&self.decompress2_chunk, i * 8, &mut self.decompress3_chunk, i);
        }
        for i in 0..8usize {
            Self::decompress_func2(&self.decompress3_chunk, i * 9, &mut self.decompress4_chunk, i * 64);
        }
        bs_pos = self.bs_index;

        let green = self.bs_read(bs_pos, 8)? as i32;
        self.bs_index = self.prepare_decompress(green, bs_pos + 8)?;
        for i in 0..8usize {
            Self::decompress_func1(&self.decompress2_chunk, i * 8, &mut self.decompress3_chunk, i);
        }
        for i in 0..8usize {
            Self::decompress_func2(
                &self.decompress3_chunk,
                i * 9,
                &mut self.decompress4_chunk,
                i * 64 + 9,
            );
        }
        bs_pos = self.bs_index;

        let blue = self.bs_read(bs_pos, 8)? as i32;
        self.bs_index = self.prepare_decompress(blue, bs_pos + 8)?;
        for i in 0..8usize {
            Self::decompress_func1(&self.decompress2_chunk, i * 8, &mut self.decompress3_chunk, i);
        }
        for i in 0..8usize {
            Self::decompress_func2(
                &self.decompress3_chunk,
                i * 9,
                &mut self.decompress4_chunk,
                i * 64 + 18,
            );
        }
        bs_pos = self.bs_index;

        if alpha_flag {
            let alpha = self.bs_read(bs_pos, 8)? as i32;
            self.bs_index = self.prepare_decompress(alpha, bs_pos + 8)?;
            for i in 0..8usize {
                Self::decompress_func1(&self.decompress2_chunk, i * 8, &mut self.decompress3_chunk, i);
            }
            for i in 0..8usize {
                Self::decompress_func2(
                    &self.decompress3_chunk,
                    i * 9,
                    &mut self.decompress4_chunk,
                    i * 64 + 27,
                );
            }
            // Java: пиксели не пишутся.
            return Ok(());
        }

        let inp = &self.decompress4_chunk;
        let mut out_pos = out_start;
        let mut inp_pos = 0usize;
        for _j in 0..8 {
            for i in 0..8usize {
                let r = inp[inp_pos + i];
                let g = inp[inp_pos + i + 18];
                let b = inp[inp_pos + i + 9];
                // Java value = r | g<<16 | b<<8 | 0xFF000000, little-endian
                // [r, b, g, a] → ImageUtil: R=r, G=b, B=g.
                let value = Self::pack_argb(r >> 16, g >> 16, b >> 16, 0, false);
                if out_pos + i < out.len() {
                    out[out_pos + i] = value;
                }
            }
            out_pos += stride;
            inp_pos += 64;
        }
        Ok(())
    }

    /// Порт `LoadingScreenFile`/`LoadingScreenTextureDecoder`: `.444`-снимки.
    pub fn dd_texture_loading(
        &mut self,
        buf: Vec<u64>,
        width: u32,
        height: u32,
        alpha_flag: bool,
    ) -> Result<DecodedTexture, TextureError> {
        let stride = (width as usize) * 4;
        let mut out = vec![0u32; (width as usize) * (height as usize)];

        self.bs = buf;
        self.bs_index = 0;
        self.bs_red = 0;
        self.bs_green = 0;
        self.bs_blue = 0;
        self.bs_alpha = 0;

        let mut y = 0u32;
        while y < height {
            let mut x = 0u32;
            while x < width {
                let start = (y as usize) * stride + (x as usize) * 4;
                let px_stride = stride / 4;
                let slice_start = start / 4;
                // Java в LoadingScreenTextureDecoder проверяет каждую запись
                // (`pos <= limit - 4`) и молча пропускает выход за границу
                // выходного буфера; сам битовый поток при этом должен быть
                // корректным (иначе prepare_decompress вернёт ошибку).
                let (_, tail) = out.split_at_mut(slice_start);
                self.decompress_block_loading(tail, 0, px_stride, alpha_flag)?;
                x += 8;
            }
            y += 8;
        }

        Ok(DecodedTexture {
            width,
            height,
            alpha_flag,
            pixels: out,
        })
    }

    /// Порт `dd_texture(long[] buf, int stride, int width, int height, boolean alphaFlag)`.
    pub fn dd_texture(
        &mut self,
        buf: Vec<u64>,
        width: u32,
        height: u32,
        alpha_flag: bool,
    ) -> Result<DecodedTexture, TextureError> {
        let stride = (width as usize) * 4;
        let mut out = vec![0u32; (width as usize) * (height as usize)];

        self.bs = buf;
        self.bs_index = 0;
        self.bs_red = 0;
        self.bs_green = 0;
        self.bs_blue = 0;
        self.bs_alpha = 0;

        let mut y = 0u32;
        while y < height {
            let mut x = 0u32;
            while x < width {
                let start = (y as usize) * stride + (x as usize) * 4;
                let px_stride = stride / 4;
                let slice_start = start / 4;
                if slice_start + 7 * px_stride + 8 > out.len() {
                    return Err(TextureError::TooShort { width, height });
                }
                let (_, tail) = out.split_at_mut(slice_start);
                self.decompress_block(tail, 0, px_stride, alpha_flag)?;
                x += 8;
            }
            y += 8;
        }

        Ok(DecodedTexture {
            width,
            height,
            alpha_flag,
            pixels: out,
        })
    }
}

impl Default for Dk2TextureDecoder {
    fn default() -> Self {
        Self::new()
    }
}

/// Порт `EngineTextureEntry`.
#[derive(Debug, Clone, Default)]
pub struct EngineTextureEntry {
    pub name: String,
    pub data_start_location: u64,
    pub size: u32,
    pub res_x: u32,
    pub res_y: u32,
    pub s_res_x: u16,
    pub s_res_y: u16,
    pub alpha_flag: bool,
}

/// Порт `EngineTexturesFile` (EngineTexturesFile.java:69): путь к .dir —
/// `substring(0, len - 3) + "dir"`, т.е. обрезка ровно трёх последних
/// символов, а не замена расширения. Совпадает с `with_extension("dir")`
/// только для путей с ровно 3-символьным расширением. Обрезка по-символьно
/// (Java режет по UTF-16 и не паникует); для пути короче 3 символов Java
/// бросил бы `StringIndexOutOfBoundsException` — здесь осознанно пустая
/// база ("dir").
fn java_dir_path(dat: &std::path::Path) -> std::path::PathBuf {
    let as_str = dat.to_string_lossy();
    let stem_len = as_str.chars().count().saturating_sub(3);
    let mut dir = as_str.chars().take(stem_len).collect::<String>();
    dir.push_str("dir");
    std::path::PathBuf::from(dir)
}

/// Порт `EngineTexturesFile`: контейнер EngineTextures.dat + .dir ("TCHC").
pub struct EngineTexturesFile {
    pub entries: Vec<EngineTextureEntry>,
}

impl EngineTexturesFile {
    /// `dat_path` — путь к EngineTextures.dat (рядом ищется .dir).
    pub fn open(dat_path: impl AsRef<std::path::Path>) -> Result<Self, TextureError> {
        use std::fs;

        let dat = dat_path.as_ref();
        let dir_path = java_dir_path(dat);
        let dir_data = fs::read(&dir_path)?;
        let dat_data = fs::read(dat)?;

        let mut r = ByteReader::new(&dir_data);
        let header = r.read_string(4)?;
        if header != "TCHC" {
            return Err(TextureError::BadHeader(header));
        }
        let size = r.read_i32()?;
        let _version = r.read_i32()?;
        let number_of_entries = r.read_u32()?;

        // readChunk в оригинале обрезает по остатку файла
        let dir_chunk = r.read_bytes((size.max(0) as usize).min(r.remaining()))?;
        let mut d = ByteReader::new(dir_chunk);

        let mut entries = Vec::with_capacity(number_of_entries as usize);
        while d.remaining() > 0 {
            // Имя: null-терминированная строка (как readVaryingLengthStrings)
            let mut name_bytes = Vec::new();
            loop {
                let b = d.read_u8()?;
                if b == 0 {
                    break;
                }
                name_bytes.push(b);
            }
            let name = decode_windows_1252(&name_bytes).replace('\\', "/");
            let offset = d.read_u32()? as usize;

            // Заголовок записи в .dat (20 байтов)
            let mut t = ByteReader::new(&dat_data[offset.min(dat_data.len())..]);
            let mut entry = EngineTextureEntry {
                name,
                ..Default::default()
            };
            entry.res_x = t.read_u32()?;
            entry.res_y = t.read_u32()?;
            // Java: `readUnsignedInteger() - 8` (int). Для size < 8 Java
            // получает отрицательный размер и падает при readChunk; здесь —
            // checked-вычитание с явной ошибкой. Значения > i32::MAX в Java
            // тоже становятся отрицательными int, поэтому отвергаем и их.
            let raw_size = t.read_u32()?;
            if raw_size > i32::MAX as u32 {
                return Err(TextureError::BadEntrySize { size: raw_size });
            }
            entry.size = raw_size
                .checked_sub(8)
                .ok_or(TextureError::BadEntrySize { size: raw_size })?; // размер указан от этого места
            entry.s_res_x = t.read_u16()?;
            entry.s_res_y = t.read_u16()?;
            entry.alpha_flag = (t.read_u32()? >> 7) != 0;
            entry.data_start_location = (offset + 20) as u64;
            entries.push(entry);
        }

        Ok(EngineTexturesFile { entries })
    }

    /// Порт `decompressTexture`: декодировать текстуру по записи.
    pub fn decode_texture(
        &self,
        dat_data: &[u8],
        entry: &EngineTextureEntry,
        decoder: &mut Dk2TextureDecoder,
    ) -> Result<DecodedTexture, TextureError> {
        let start = entry.data_start_location as usize;
        let count = (entry.size as usize) / 4;
        // Java `readChunk(size)`/чтение за концом файла бросает исключение.
        // Проверяем checked-арифметикой, чтобы не паниковать и не пытаться
        // выделить буфер огромного размера на битом заголовке.
        let available = dat_data.len().saturating_sub(start);
        if start > dat_data.len() || count > available / 4 {
            return Err(TextureError::TooShort {
                width: entry.res_x,
                height: entry.res_y,
            });
        }
        let end = start + count * 4;
        let mut buf = Vec::with_capacity(count);
        let mut r = ByteReader::new(&dat_data[start..end]);
        for _ in 0..count {
            buf.push(r.read_u32()? as u64);
        }
        decoder.dd_texture(buf, entry.res_x, entry.res_y, entry.alpha_flag)
    }
}

/// Порт `LoadingScreenFile`: заголовок `.444` + DCT-декодирование.
#[derive(Debug)]
pub struct LoadingScreenFile {
    pub width: u16,
    pub height: u16,
    pub alpha_flag: bool,
    pub image: DecodedTexture,
}

impl LoadingScreenFile {
    /// Порт `LoadingScreenFile(byte[])`.
    pub fn parse(data: &[u8]) -> Result<Self, TextureError> {
        let mut r = ByteReader::new(data);
        let width = r.read_u16()?;
        let height = r.read_u16()?;
        let flags = r.read_u32()?;
        let alpha_flag = (flags as u64 >> 7) != 0;

        let count = r.remaining() / 4;
        let mut buf = Vec::with_capacity(count);
        for _ in 0..count {
            buf.push(r.read_u32()? as u64);
        }

        let mut decoder = Dk2TextureDecoder::new();
        let image = decoder.dd_texture_loading(buf, width as u32, height as u32, alpha_flag)?;
        Ok(Self {
            width,
            height,
            alpha_flag,
            image,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn magic_output_table_matches_java() {
        let t = magic_output_table();
        // Первое значение: 0x2000 -> d=(0x2000 & 0xfffe0000)>>3 = 0, a=0x2000<<3 = 0x10000
        assert_eq!(t[0], 0x1_0000);
        // Последнее: 0x1A463 < 0x20000 -> d = 0, a = 0x1A463 << 3 = 0xD2318
        assert_eq!(t[63], 0xD2318i32);
    }

    #[test]
    fn packs_argb_with_java_channel_order() {
        // Java-байты [R, B, G, A] читаются ImageUtil как R/G/B:
        // R = ir, G = ib, B = ig.
        assert_eq!(Dk2TextureDecoder::pack_argb(255, 0, 0, 255, false), 0xFFFF_0000);
        assert_eq!(Dk2TextureDecoder::pack_argb(0, 0, 255, 255, false), 0xFF00_FF00);
        assert_eq!(Dk2TextureDecoder::pack_argb(0, 255, 0, 255, false), 0xFF00_00FF);
        // Без alphaFlag альфа принудительно 255.
        assert_eq!(Dk2TextureDecoder::pack_argb(0, 0, 0, 0, false), 0xFF00_0000);
    }

    /// Таблица `dc_control_table_7af0e0` должна совпадать с Java по длине и
    /// по служебным записям. Потеря семи значений раньше сдвигала все
    /// control-слова и давала `out_index = 262402`.
    #[test]
    fn control_table_matches_java() {
        // Значения сверены с таблицей, напечатанной скомпилированным
        // Java-декодером (224 элемента; `/* 60 */` — комментарии, не данные).
        assert_eq!(DC_CONTROL_TABLE.len(), 224);
        assert_eq!(
            &DC_CONTROL_TABLE[..8],
            &[0, 63, 55, 62, 61, 54, 47, 39]
        );
        // Граница индексов и control-слов: 60 — начало control-слов.
        assert_eq!(
            &DC_CONTROL_TABLE[59..65],
            &[16, 9, 2, 1, 8, 0x00040102]
        );
        assert_eq!(DC_CONTROL_TABLE[223], 0x00101c01);
    }

    fn loading_screen(width: u16, height: u16, flags: u32, words: usize) -> Vec<u8> {
        let mut out = Vec::new();
        out.extend_from_slice(&width.to_le_bytes());
        out.extend_from_slice(&height.to_le_bytes());
        out.extend_from_slice(&flags.to_le_bytes());
        out.extend_from_slice(&vec![0u8; words * 4]);
        out
    }

    #[test]
    fn bs_read_out_of_bounds_is_error_not_zero_bits() {
        let mut d = Dk2TextureDecoder::new();
        d.bs = vec![0u64; 1];
        // Последнее слово читается, как в Java (w2 при этом 0).
        assert!(d.bs_read(0, 8).is_ok());
        assert!(d.bs_read(31, 2).is_ok());
        // Java упал бы AIOOBE, Rust раньше подставлял нули.
        assert!(matches!(
            d.bs_read(32, 8),
            Err(TextureError::BitstreamOutOfBounds { .. })
        ));
        assert!(matches!(
            d.bs_read(-1, 8),
            Err(TextureError::BitstreamOutOfBounds { .. })
        ));
    }

    #[test]
    fn prepare_decompress_desync_is_error_not_partial_result() {
        let mut d = Dk2TextureDecoder::new();
        d.bs = vec![0u64; 4];
        // Нулевой поток не даёт прогресса: Java зациклился бы, раньше Rust
        // молча возвращал текущую позицию.
        assert!(matches!(
            d.prepare_decompress(0, 0),
            Err(TextureError::CorruptData(_))
        ));
    }

    #[test]
    fn loading_screen_with_zero_bitstream_is_reported_as_corrupt() {
        // Нулевой DCT-поток не валиден (Java зацикливается в
        // prepare_decompress); ошибка лучше нулевого «чёрного» изображения.
        assert!(matches!(
            LoadingScreenFile::parse(&loading_screen(8, 8, 0, 4)),
            Err(TextureError::CorruptData(_))
        ));
        // То же для alpha-варианта: ошибка возникает до ветки «пиксели не пишутся».
        assert!(matches!(
            LoadingScreenFile::parse(&loading_screen(8, 8, 1 << 7, 4)),
            Err(TextureError::CorruptData(_))
        ));
    }

    #[test]
    fn engine_textures_dir_dat_pair_matches_java_layout() {
        let dir_path = std::env::temp_dir().join(format!("ok-engine-{}.dir", std::process::id()));
        let dat_path = dir_path.with_extension("dat");

        let name = b"Foo\\Bar\0";
        let mut entries = Vec::new();
        entries.extend_from_slice(name);
        entries.extend_from_slice(&0u32.to_le_bytes()); // offset в .dat

        let mut dir = Vec::new();
        dir.extend_from_slice(b"TCHC");
        dir.extend_from_slice(&(entries.len() as i32).to_le_bytes()); // size
        dir.extend_from_slice(&4i32.to_le_bytes()); // version
        dir.extend_from_slice(&1u32.to_le_bytes()); // numberOfEntries
        dir.extend_from_slice(&entries);

        let mut dat = Vec::new();
        dat.extend_from_slice(&8u32.to_le_bytes()); // resX
        dat.extend_from_slice(&8u32.to_le_bytes()); // resY
        dat.extend_from_slice(&8u32.to_le_bytes()); // size (отсюда: size - 8)
        dat.extend_from_slice(&4u16.to_le_bytes()); // sResX
        dat.extend_from_slice(&4u16.to_le_bytes()); // sResY
        dat.extend_from_slice(&0x80u32.to_le_bytes()); // alphaFlag (бит 7)

        std::fs::write(&dir_path, dir).unwrap();
        std::fs::write(&dat_path, dat).unwrap();

        let file = EngineTexturesFile::open(&dat_path).unwrap();
        assert_eq!(file.entries.len(), 1);
        let e = &file.entries[0];
        assert_eq!(e.name, "Foo/Bar");
        assert_eq!((e.res_x, e.res_y), (8, 8));
        assert_eq!(e.size, 0);
        assert_eq!((e.s_res_x, e.s_res_y), (4, 4));
        assert!(e.alpha_flag);
        assert_eq!(e.data_start_location, 20);

        std::fs::remove_file(&dir_path).ok();
        std::fs::remove_file(&dat_path).ok();
    }

    #[test]
    fn engine_textures_rejects_entry_size_smaller_than_header() {
        // Java `readUnsignedInteger() - 8` для size < 8 даёт отрицательный int
        // и падает; Rust раньше подставлял огромный u32 (wrapping_sub).
        let dir_path =
            std::env::temp_dir().join(format!("ok-engine-badsize-{}.dir", std::process::id()));
        let dat_path = dir_path.with_extension("dat");

        let mut entries = Vec::new();
        entries.extend_from_slice(b"Tiny\0");
        entries.extend_from_slice(&0u32.to_le_bytes());

        let mut dir = Vec::new();
        dir.extend_from_slice(b"TCHC");
        dir.extend_from_slice(&(entries.len() as i32).to_le_bytes());
        dir.extend_from_slice(&4i32.to_le_bytes());
        dir.extend_from_slice(&1u32.to_le_bytes());
        dir.extend_from_slice(&entries);

        let mut dat = Vec::new();
        dat.extend_from_slice(&1u32.to_le_bytes()); // resX
        dat.extend_from_slice(&1u32.to_le_bytes()); // resY
        dat.extend_from_slice(&4u32.to_le_bytes()); // size < 8
        dat.extend_from_slice(&0u16.to_le_bytes());
        dat.extend_from_slice(&0u16.to_le_bytes());
        dat.extend_from_slice(&0u32.to_le_bytes());

        std::fs::write(&dir_path, dir).unwrap();
        std::fs::write(&dat_path, dat).unwrap();

        assert!(matches!(
            EngineTexturesFile::open(&dat_path),
            Err(TextureError::BadEntrySize { size: 4 })
        ));

        std::fs::remove_file(&dir_path).ok();
        std::fs::remove_file(&dat_path).ok();
    }

    // --- N1: путь .dir — обрезка трёх символов, как Java -----------------

    #[test]
    fn dir_path_cuts_exactly_three_characters_like_java() {
        // EngineTexturesFile.java:69: substring(0, len - 3) + "dir".
        // Для 3-символьного расширения точка остаётся — совпадает с
        // with_extension("dir").
        assert_eq!(
            java_dir_path(std::path::Path::new("Data/EngineTextures.dat")),
            std::path::PathBuf::from("Data/EngineTextures.dir")
        );
        // Без расширения: Java даёт "EngineTextudir" (14 символов − 3) —
        // with_extension дал бы "EngineTextures.dir" (ничего бы не заменил).
        assert_eq!(
            java_dir_path(std::path::Path::new("EngineTextures")),
            std::path::PathBuf::from("EngineTextudir")
        );
        // 4-символьное расширение: обрезается ровно 3 символа, «p» остаётся.
        assert_eq!(
            java_dir_path(std::path::Path::new("a.webp")),
            std::path::PathBuf::from("a.wdir")
        );
    }

    #[test]
    fn dir_path_cuts_by_characters_not_bytes() {
        // Двухбайтовые символы: обрезка по-символьно не паникует и не режет
        // середину символа (Java substring по UTF-16).
        assert_eq!(
            java_dir_path(std::path::Path::new("имя.dat")),
            std::path::PathBuf::from("имя.dir")
        );
        // Путь короче 3 символов: Java упал бы с
        // StringIndexOutOfBoundsException; здесь — пустая база.
        assert_eq!(
            java_dir_path(std::path::Path::new("ab")),
            std::path::PathBuf::from("dir")
        );
    }
}
