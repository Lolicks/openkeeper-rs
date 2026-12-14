//! TGQ video frame decoder (Texture Quantized Image).
//!
//! Port of toniarts.openkeeper.video.tgq.TgqFrame: MPEG-1-like
//! DC/AC VLC decoding, dequantization and integer EA IDCT.
//! All tables and constants are taken from the Java reference unchanged
//! (see the tables module).

use thiserror::Error;

use super::tables::{
    BASE_TABLE, BASE_TABLE2, DC_CROMINANCE_VLC, DC_LUMINANCE_VLC, DCT_COEFF, SCAN_TABLE,
};

/// Port of TgqFrame.DC_VLC_BITS.
const DC_VLC_BITS: u32 = 9;
/// Port of TgqFrame.TEX_VLC_BITS.
const TEX_VLC_BITS: u32 = 28;

/// Port of TgqFrame.DCT_ESCAPE.
const DCT_ESCAPE: i16 = -2;
/// Port of TgqFrame.EOB (end of block).
const EOB: i16 = -5;

/// (1/sqrt(2)) << 8.
const ASQRT: i32 = 181;
/// cos(pi/8) * sqrt(2) << 9.
const A4: i32 = 669;
/// sin(pi/8) * sqrt(2) << 9.
const A2: i32 = 277;
/// sin(pi/8) << 9.
const A5: i32 = 196;

/// Errors raised while decoding a single video frame.
#[derive(Error, Debug)]
pub enum TgqFrameError {
    #[error("TGQ video frame payload is truncated ({0} byte(s))")]
    TooShort(usize),
    #[error("TGQ video frame has invalid dimensions {width}x{height}")]
    InvalidDimensions { width: u32, height: u32 },
    #[error("invalid DC VLC code")]
    InvalidDc,
    #[error("VLC table index {0} out of range")]
    InvalidVlc(usize),
    #[error("AC coefficient index {0} out of range 0..63")]
    BlockOverflow(i32),
}

/// Bit reader equivalent to the Java/JCodec BitReader over a little-endian
/// ByteBuffer: 32-bit words are assembled little-endian and bits within a
/// word are consumed from most significant to least significant. Reads past
/// the end yield zeroes (like readIntSafe).
#[derive(Clone, Debug)]
struct BitReader<'a> {
    data: &'a [u8],
    bit_pos: usize,
}

impl<'a> BitReader<'a> {
    fn new(data: &'a [u8]) -> Self {
        Self { data, bit_pos: 0 }
    }

    fn fork(&self) -> Self {
        self.clone()
    }

    fn read_bit(&mut self) -> u32 {
        let pos = self.bit_pos;
        self.bit_pos += 1;
        let word_index = pos / 32;
        let offset = pos % 32;
        let base = word_index * 4;
        if base >= self.data.len() {
            return 0;
        }
        let mut word = 0u32;
        for i in 0..4 {
            if let Some(&b) = self.data.get(base + i) {
                word |= (b as u32) << (8 * i);
            }
        }
        (word >> (31 - offset)) & 1
    }

    fn read_n_bit(&mut self, n: u32) -> u32 {
        let mut value = 0u32;
        for _ in 0..n {
            value = (value << 1) | self.read_bit();
        }
        value
    }

    fn skip(&mut self, bits: i32) {
        if bits > 0 {
            self.bit_pos += bits as usize;
        }
    }
}

/// Port of TgqFrame.decodeVlc: peeks with a fork, walks the binary VLC
/// table, then advances the real reader by the consumed code length.
fn decode_vlc<const N: usize>(
    reader: &mut BitReader<'_>,
    max_length: u32,
    table: &[[i16; N]],
) -> Result<[i16; N], TgqFrameError> {
    let peeked = reader.fork().read_n_bit(max_length + 1) as u64;
    let mut mask = 1u64 << (max_length + 1);
    let mut idx1: usize = 0;
    let mut idx: i32 = 0;
    let mut read_length: i32 = -1;

    while idx != -1 {
        mask >>= 1;
        idx1 = idx as usize;
        if idx1 >= table.len() {
            return Err(TgqFrameError::InvalidVlc(idx1));
        }
        let bit = if peeked & mask != 0 { 1usize } else { 0usize };
        idx = table[idx1][bit] as i32;
        read_length += 1;
    }

    reader.skip(read_length);
    Ok(table[idx1])
}

/// Port of EAAudioFrame.signExtend-analogue helper in the video path:
/// Java TgqFrame.twosSigned.
fn twos_signed(reader: &mut BitReader<'_>, size: u32) -> i32 {
    let shift = 32 - size;
    ((reader.read_n_bit(size) as i32) << shift) >> shift
}

/// Port of TgqFrame.mpegSigned.
fn mpeg_signed(reader: &mut BitReader<'_>, size: u32) -> i32 {
    let value = reader.read_n_bit(size) as i32;
    let sign = (value >> (size - 1)) ^ 1;
    value + sign - (sign << size)
}

/// Port of TgqFrame.toSigned(val, bit).
fn to_signed(value: i32, sign_bit: u32) -> i32 {
    if sign_bit != 0 {
        -value
    } else {
        value
    }
}

fn decode_dc(reader: &mut BitReader<'_>, component: usize) -> Result<i32, TgqFrameError> {
    let code = if component == 0 {
        decode_vlc(reader, DC_VLC_BITS, &DC_LUMINANCE_VLC)?[2] as i32
    } else {
        decode_vlc(reader, DC_VLC_BITS, &DC_CROMINANCE_VLC)?[2] as i32
    };
    if code < 0 {
        return Err(TgqFrameError::InvalidDc);
    }
    if code == 0 {
        Ok(0)
    } else {
        Ok(mpeg_signed(reader, code as u32))
    }
}

/// Port of TgqFrame.mpeg1DecodeBlock.
fn mpeg1_decode_block(
    reader: &mut BitReader<'_>,
    block: &mut [i32; 64],
    component_index: usize,
    last_dc: &mut [i32; 3],
    dequantization_table: &[i32; 64],
) -> Result<(), TgqFrameError> {
    let component = if component_index <= 3 {
        0
    } else {
        component_index - 4 + 1
    };

    let diff = decode_dc(reader, component)?;
    if diff >= 0xFFFF {
        return Err(TgqFrameError::InvalidDc);
    }
    let dc = last_dc[component].wrapping_add(diff);
    last_dc[component] = dc;
    block[0] = dc.wrapping_mul(dequantization_table[0]);

    let mut vlc = decode_vlc(reader, TEX_VLC_BITS, &DCT_COEFF)?;
    let mut i: i32 = 0;

    while vlc[2] != EOB {
        let level;
        let j;
        if vlc[2] == DCT_ESCAPE {
            // Escape: explicit run and level.
            let run = reader.read_n_bit(6) as i32 + 1;
            let mut escaped = twos_signed(reader, 8);
            if escaped == -128 {
                escaped = reader.read_n_bit(8) as i32 - 256;
            } else if escaped == 0 {
                escaped = reader.read_n_bit(8) as i32;
            }
            i += run;
            if !(0..64).contains(&i) {
                return Err(TgqFrameError::BlockOverflow(i));
            }
            j = SCAN_TABLE[i as usize] as usize;
            if escaped < 0 {
                let mut value = -escaped;
                value = value.wrapping_mul(dequantization_table[j]) >> 4;
                value = (value.wrapping_sub(1)) | 1;
                level = -value;
            } else {
                let mut value = escaped;
                value = value.wrapping_mul(dequantization_table[j]) >> 4;
                value = (value.wrapping_sub(1)) | 1;
                level = value;
            }
        } else {
            i += vlc[2] as i32 + 1;
            if !(0..64).contains(&i) {
                return Err(TgqFrameError::BlockOverflow(i));
            }
            j = SCAN_TABLE[i as usize] as usize;
            let mut value =
                (vlc[3] as i32).wrapping_mul(dequantization_table[j]) >> 4;
            value = (value.wrapping_sub(1)) | 1;
            level = to_signed(value, reader.read_bit());
        }

        block[j] = level;
        vlc = decode_vlc(reader, TEX_VLC_BITS, &DCT_COEFF)?;
    }

    Ok(())
}

fn decode_block(
    reader: &mut BitReader<'_>,
    last_dc: &mut [i32; 3],
    dequantization_table: &[i32; 64],
) -> Result<[[i32; 64]; 6], TgqFrameError> {
    let mut block = [[0i32; 64]; 6];
    for (n, plane) in block.iter_mut().enumerate() {
        mpeg1_decode_block(reader, plane, n, last_dc, dequantization_table)?;
    }
    Ok(block)
}

/// Port of TgqFrame.idctTransform: returns the eight output samples.
fn idct_values(s: [i32; 8]) -> [i32; 8] {
    let a1 = s[1].wrapping_add(s[7]);
    let a7 = s[1].wrapping_sub(s[7]);
    let a5 = s[5].wrapping_add(s[3]);
    let a3 = s[5].wrapping_sub(s[3]);
    let a2 = s[2].wrapping_add(s[6]);
    let a6 = (ASQRT.wrapping_mul(s[2].wrapping_sub(s[6]))) >> 8;
    let a0 = s[0].wrapping_add(s[4]);
    let a4 = s[0].wrapping_sub(s[4]);

    let b0 = (((A4.wrapping_sub(A5))
        .wrapping_mul(a7)
        .wrapping_sub(A5.wrapping_mul(a3)))
        >> 9)
        .wrapping_add(a1)
        .wrapping_add(a5);
    let b1 = (((A4.wrapping_sub(A5))
        .wrapping_mul(a7)
        .wrapping_sub(A5.wrapping_mul(a3)))
        >> 9)
        .wrapping_add((ASQRT.wrapping_mul(a1.wrapping_sub(a5))) >> 8);
    let b2 = (((A2.wrapping_add(A5))
        .wrapping_mul(a3)
        .wrapping_add(A5.wrapping_mul(a7)))
        >> 9)
        .wrapping_add((ASQRT.wrapping_mul(a1.wrapping_sub(a5))) >> 8);
    let b3 = ((A2.wrapping_add(A5))
        .wrapping_mul(a3)
        .wrapping_add(A5.wrapping_mul(a7)))
        >> 9;

    [
        a0.wrapping_add(a2)
            .wrapping_add(a6)
            .wrapping_add(b0),
        a4.wrapping_add(a6).wrapping_add(b1),
        a4.wrapping_sub(a6).wrapping_add(b2),
        a0.wrapping_sub(a2)
            .wrapping_sub(a6)
            .wrapping_add(b3),
        a0.wrapping_sub(a2)
            .wrapping_sub(a6)
            .wrapping_sub(b3),
        a4.wrapping_sub(a6).wrapping_sub(b2),
        a4.wrapping_add(a6).wrapping_sub(b1),
        a0.wrapping_add(a2)
            .wrapping_add(a6)
            .wrapping_sub(b0),
    ]
}

/// Port of TgqFrame.eaIdctCol: in-place column transform into temp.
fn ea_idct_col(temp: &mut [i32; 64], column: usize, src: &[i32; 64]) {
    let mut values = [0i32; 8];
    for k in 0..8 {
        values[k] = src[column + k * 8];
    }
    let any = values[1..]
        .iter()
        .fold(0i32, |acc, &v| acc | v);
    if any == 0 {
        for k in 0..8 {
            temp[column + k * 8] = values[0];
        }
    } else {
        let out = idct_values(values);
        for k in 0..8 {
            temp[column + k * 8] = out[k];
        }
    }
}

/// Port of TgqFrame.clip.
fn clip(value: i32) -> u8 {
    let v = value >> 4;
    if v < 0 {
        0
    } else if v > 255 {
        255
    } else {
        v as u8
    }
}

/// Port of TgqFrame.eaIdctPut.
fn ea_idct_put(dest: &mut [u8], start: usize, linesize: usize, block: &mut [i32; 64]) {
    block[0] = block[0].wrapping_add(4);
    let mut temp = [0i32; 64];
    for i in 0..8 {
        ea_idct_col(&mut temp, i, block);
    }
    for row in 0..8 {
        let mut values = [0i32; 8];
        values.copy_from_slice(&temp[row * 8..row * 8 + 8]);
        let out = idct_values(values);
        let base = start + row * linesize;
        for col in 0..8 {
            dest[base + col] = clip(out[col]);
        }
    }
}

/// Decoded TGQ video frame with YCbCr planes.
pub struct TgqFrame {
    width: u32,
    height: u32,
    frame_index: u32,
    coded_width: usize,
    coded_height: usize,
    linesize: [usize; 3],
    luma: Vec<u8>,
    cb: Vec<u8>,
    cr: Vec<u8>,
}

impl TgqFrame {
    /// Decode a frame payload (width, height, quantizer, bitstream).
    pub fn decode(data: &[u8], frame_index: u32) -> Result<Self, TgqFrameError> {
        if data.len() < 8 {
            return Err(TgqFrameError::TooShort(data.len()));
        }

        let width = u16::from_le_bytes([data[0], data[1]]) as i32;
        let height = u16::from_le_bytes([data[2], data[3]]) as i32;
        if width <= 0 || height <= 0 {
            return Err(TgqFrameError::InvalidDimensions {
                width: width as u32,
                height: height as u32,
            });
        }

        let coded_width = ((width + 15) & !0xf) as usize;
        let coded_height = ((height + 15) & !0xf) as usize;
        let linesize = [coded_width, coded_width / 2, coded_width / 2];

        let mut frame = Self {
            width: width as u32,
            height: height as u32,
            frame_index,
            coded_width,
            coded_height,
            linesize,
            luma: vec![0u8; linesize[0] * coded_height],
            cb: vec![0u8; linesize[1] * coded_height / 2],
            cr: vec![0u8; linesize[2] * coded_height / 2],
        };
        frame.decode_frame(data)?;
        Ok(frame)
    }

    fn decode_frame(&mut self, data: &[u8]) -> Result<(), TgqFrameError> {
        let quantizer = data[4] as i32;
        let mut dequantization_table = [0i32; 64];
        calculate_dequantization_table(quantizer, &mut dequantization_table);

        let mut reader = BitReader::new(&data[8..]);
        let mut last_dc = [0i32; 3];

        let mb_rows = (self.height as usize).div_ceil(16);
        let mb_cols = (self.width as usize).div_ceil(16);
        for y in 0..mb_rows {
            for x in 0..mb_cols {
                let mut block =
                    decode_block(&mut reader, &mut last_dc, &dequantization_table)?;
                self.idct_put(&mut block, x, y);
            }
        }
        Ok(())
    }

    fn idct_put(&mut self, block: &mut [[i32; 64]; 6], mb_x: usize, mb_y: usize) {
        let ls = self.linesize;
        let luma_start = mb_y * 16 * ls[0] + mb_x * 16;
        let cb_start = mb_y * 8 * ls[1] + mb_x * 8;
        let cr_start = mb_y * 8 * ls[2] + mb_x * 8;

        ea_idct_put(&mut self.luma, luma_start, ls[0], &mut block[0]);
        ea_idct_put(&mut self.luma, luma_start + 8, ls[0], &mut block[1]);
        ea_idct_put(
            &mut self.luma,
            luma_start + 8 * ls[0],
            ls[0],
            &mut block[2],
        );
        ea_idct_put(
            &mut self.luma,
            luma_start + 8 * ls[0] + 8,
            ls[0],
            &mut block[3],
        );
        ea_idct_put(&mut self.cb, cb_start, ls[1], &mut block[4]);
        ea_idct_put(&mut self.cr, cr_start, ls[2], &mut block[5]);
    }

    /// Convert the frame to packed RGBA8 (width * height * 4 bytes).
    ///
    /// Mirrors TgqFrame.getImage exactly, including its width-based plane
    /// indexing (identical to the line size for normal multiple-of-16 sizes).
    pub fn to_rgba(&self) -> Vec<u8> {
        let width = self.width as usize;
        let height = self.height as usize;
        let mut out = vec![0u8; width * height * 4];
        let chroma_width = width / 2;
        for y in 0..height {
            for x in 0..width {
                let y_pix = self.luma[y * width + x] as i32;
                let u_pix = self.cb[(y / 2) * chroma_width + x / 2] as i32;
                let v_pix = self.cr[(y / 2) * chroma_width + x / 2] as i32;

                let r = (y_pix as f64 + 1.402 * (v_pix - 128) as f64) as i32;
                let g = (y_pix as f64
                    - 0.34414 * (u_pix - 128) as f64
                    - 0.71414 * (v_pix - 128) as f64) as i32;
                let b = (y_pix as f64 + 1.772 * (u_pix - 128) as f64) as i32;

                let o = (y * width + x) * 4;
                out[o] = (r & 0xFF) as u8;
                out[o + 1] = (g & 0xFF) as u8;
                out[o + 2] = (b & 0xFF) as u8;
                out[o + 3] = 0xFF;
            }
        }
        out
    }

    pub fn width(&self) -> u32 {
        self.width
    }

    pub fn height(&self) -> u32 {
        self.height
    }

    pub fn frame_index(&self) -> u32 {
        self.frame_index
    }

    /// Line size (stride) of a YCbCr plane: 0 = luma, 1 = Cb, 2 = Cr.
    pub fn line_size(&self, plane: usize) -> Option<usize> {
        self.linesize.get(plane).copied()
    }

    /// Raw plane bytes: 0 = luma, 1 = Cb, 2 = Cr.
    pub fn plane(&self, plane: usize) -> Option<&[u8]> {
        match plane {
            0 => Some(&self.luma),
            1 => Some(&self.cb),
            2 => Some(&self.cr),
            _ => None,
        }
    }

    pub fn coded_width(&self) -> usize {
        self.coded_width
    }

    pub fn coded_height(&self) -> usize {
        self.coded_height
    }
}

/// Port of TgqFrame.calculateDequantizationTable.
fn calculate_dequantization_table(quantizer: i32, table: &mut [i32; 64]) {
    let q_scale = (215 - 2 * quantizer) * 5;
    table[0] = (BASE_TABLE[0] * BASE_TABLE2[0]) >> 11;
    for i in 1..64 {
        table[i] = BASE_TABLE[i]
            .wrapping_mul(BASE_TABLE2[i])
            .wrapping_mul(q_scale)
            .wrapping_add(32)
            >> 14;
    }
}
