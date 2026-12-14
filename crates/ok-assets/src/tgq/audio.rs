//! EA audio header and EA XA ADPCM frame decoder for TGQ movies.
//!
//! Port of toniarts.openkeeper.video.tgq.EAAudioHeader and
//! toniarts.openkeeper.video.tgq.EAAudioFrame. The ADPCM coefficient table
//! is the exact EA_ADPCM_TABLE from the Java reference.

use thiserror::Error;

use super::tables::EA_ADPCM_TABLE;

/// Port of EAAudioHeader.Platform.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Platform {
    Pc,
    Macintosh,
    Playstation2,
    GameCube,
    Xbox,
    XenonXbox360,
    Psp,
    Unknown,
}

/// Port of EAAudioHeader.Compression.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Compression {
    Pcm16ILe,
    Pcm16IBe,
    Pcm8I,
    MicroTalk10To1,
    VagAdpcm,
    Pcm16PBe,
    Pcm16PLe,
    Pcm8P,
    EaXaAdpcm,
    PcmU8I,
    CdXa,
    Mp1,
    Mp2,
    Mp3,
    GameCubeAdpcm,
    Pcm24ILe,
    XboxAdpcm,
    Pcm24IBe,
    MicroTalk5To1,
    EaLayer3,
    Unknown,
}

/// Port of EAAudioHeader.getCompression(int).
pub fn compression_from_id(id: i32) -> Compression {
    match id {
        0x00 => Compression::Pcm16ILe,
        0x07 => Compression::EaXaAdpcm,
        _ => Compression::Unknown,
    }
}

/// Port of TgqFile.getPlatform(int).
pub fn platform_from_id(id: i32) -> Platform {
    match id {
        0x00 => Platform::Pc,
        0x03 => Platform::Macintosh,
        0x05 => Platform::Playstation2,
        0x06 => Platform::GameCube,
        0x07 => Platform::Xbox,
        0x09 => Platform::XenonXbox360,
        0x0A => Platform::Psp,
        _ => Platform::Unknown,
    }
}

/// Common audio header for one EA audio stream (EAAudioHeader).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EAAudioHeader {
    pub platform: Platform,
    pub compression: Compression,
    pub bits_per_sample: i32,
    pub sample_rate: i32,
    pub number_of_channels: i32,
    pub number_of_samples_in_stream: i32,
}

impl EAAudioHeader {
    /// Port of TgqFile.createDefaultAudioHeader (PT defaults).
    pub fn default_pt() -> Self {
        Self {
            platform: Platform::Unknown,
            compression: Compression::EaXaAdpcm,
            bits_per_sample: 16,
            sample_rate: 22050,
            number_of_channels: 1,
            number_of_samples_in_stream: 0,
        }
    }
}

/// Errors raised while decoding an EA audio frame.
#[derive(Error, Debug)]
pub enum AudioError {
    #[error("audio compression {0:?} is not supported")]
    UnsupportedCompression(Compression),
    #[error("EA XA ADPCM requires 2 channels, header has {0}")]
    ChannelsRequired(i32),
    #[error("audio frame is truncated ({0} byte(s))")]
    TooShort(usize),
    #[error("audio frame declares {declared} samples but carries only {available}")]
    Truncated { declared: usize, available: usize },
    #[error("audio frame declares a negative sample count ({0})")]
    NegativeSampleCount(i32),
}

/// Decoded EA audio frame with little-endian 16-bit interleaved PCM.
#[derive(Clone, Debug)]
pub struct EAAudioFrame {
    pub frame_index: u32,
    pub pcm: Vec<u8>,
    pub number_of_samples: usize,
    pub coded_samples: usize,
}

impl EAAudioFrame {
    /// Port of EAAudioFrame.decodeFrame. Returns interleaved L/R PCM.
    pub fn decode(
        header: &EAAudioHeader,
        data: &[u8],
        frame_index: u32,
    ) -> Result<Self, AudioError> {
        if header.compression != Compression::EaXaAdpcm {
            return Err(AudioError::UnsupportedCompression(header.compression));
        }
        if header.number_of_channels != 2 {
            return Err(AudioError::ChannelsRequired(header.number_of_channels));
        }
        if data.len() < 12 {
            return Err(AudioError::TooShort(data.len()));
        }

        let raw_coded = i32::from_le_bytes([data[0], data[1], data[2], data[3]]);
        if raw_coded < 0 {
            return Err(AudioError::NegativeSampleCount(raw_coded));
        }
        let coded_samples = raw_coded - raw_coded % 28;
        let number_of_samples = (data.len() - 12) / 30 * 28;

        let mut current_left = i16::from_le_bytes([data[4], data[5]]);
        let mut previous_left = i16::from_le_bytes([data[6], data[7]]);
        let mut current_right = i16::from_le_bytes([data[8], data[9]]);
        let mut previous_right = i16::from_le_bytes([data[10], data[11]]);

        let blocks = coded_samples as usize / 28;
        let available_blocks = (data.len() - 12) / 30;
        if blocks > available_blocks {
            return Err(AudioError::Truncated {
                declared: coded_samples as usize,
                available: available_blocks * 28,
            });
        }

        let mut pcm = Vec::with_capacity(coded_samples as usize * 4);
        let mut offset = 12usize;

        for _ in 0..blocks {
            let b = data[offset] as usize;
            let coeff1l = EA_ADPCM_TABLE[b >> 4];
            let coeff2l = EA_ADPCM_TABLE[(b >> 4) + 4];
            let coeff1r = EA_ADPCM_TABLE[b & 0x0F];
            let coeff2r = EA_ADPCM_TABLE[(b & 0x0F) + 4];

            let b = data[offset + 1] as i32;
            let shift_left = 20 - (b >> 4);
            let shift_right = 20 - (b & 0x0F);
            offset += 2;

            for _ in 0..28 {
                let sample = data[offset] as i32;
                offset += 1;

                let mut next_left =
                    sign_extend(sample >> 4, 4) << shift_left;
                let mut next_right = sign_extend(sample, 4) << shift_right;

                next_left = (next_left
                    + (current_left as i32) * coeff1l
                    + (previous_left as i32) * coeff2l
                    + 0x80)
                    >> 8;
                next_right = (next_right
                    + (current_right as i32) * coeff1r
                    + (previous_right as i32) * coeff2r
                    + 0x80)
                    >> 8;

                previous_left = current_left;
                current_left = next_left as i16;
                previous_right = current_right;
                current_right = next_right as i16;

                pcm.extend_from_slice(&current_left.to_le_bytes());
                pcm.extend_from_slice(&current_right.to_le_bytes());
            }
        }

        Ok(Self {
            frame_index,
            pcm,
            number_of_samples,
            coded_samples: coded_samples as usize,
        })
    }

    /// PCM as signed 16-bit little-endian samples.
    pub fn pcm_i16(&self) -> Vec<i16> {
        self.pcm
            .as_chunks::<2>().0.iter()
            .map(|c| i16::from_le_bytes([c[0], c[1]]))
            .collect()
    }
}

/// Port of EAAudioFrame.signExtend.
fn sign_extend(value: i32, bits: u32) -> i32 {
    let shift = 32 - bits;
    (value << shift) >> shift
}
