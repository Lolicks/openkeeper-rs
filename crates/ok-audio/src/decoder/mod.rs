//! Декодирование клипов `*.sdt` в стерео PCM i16 на 44100 Гц.
//!
//! WAV-клипы в архиве хранятся без RIFF-контейнера (Java добавляет заголовок
//! только при экспорте), но настоящий RIFF тоже принимается. MPEG-1/2 audio
//! layer 1/2 декодируется symphonia: `MpaReader` разбирает элементарный поток,
//! `MpaDecoder` — кадры. Результат всегда ресемплируется в 44100 Гц, стерео,
//! чередование L R — формат микшера.

use symphonia::core::audio::SampleBuffer;
use symphonia::core::codecs::{Decoder, DecoderOptions, CODEC_TYPE_NULL};
use symphonia::core::errors::Error as SymphoniaError;
use symphonia::core::formats::{FormatOptions, FormatReader};
use symphonia::core::io::MediaSourceStream;
use symphonia::default::codecs::MpaDecoder;
use symphonia::default::formats::MpaReader;
use thiserror::Error;

use crate::archive::{ClipFormat, SdtClip};

/// Частота выходного потока микшера.
pub const OUTPUT_RATE: u32 = 44_100;

/// Распакованный клип: стерео, чередование L R, на частоте `rate`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pcm {
    pub samples: Vec<i16>,
    pub rate: u32,
    /// Клип декодирован полностью и годится для бесшовного зацикливания.
    pub loopable: bool,
}

impl Pcm {
    pub fn frames(&self) -> usize {
        self.samples.len() / 2
    }
}

#[derive(Error, Debug)]
pub enum DecodeError {
    #[error("clip contains no MPEG audio track")]
    Unsupported,
    #[error("clip decoded to no samples")]
    Empty,
    #[error("WAV clip is invalid: {0}")]
    Wav(&'static str),
    #[error("WAV clip has unsupported {0} bits per sample")]
    UnsupportedBits(u16),
    #[error("WAV clip has unsupported channel count {0}")]
    UnsupportedChannels(usize),
    #[error(transparent)]
    Symphonia(#[from] SymphoniaError),
}

/// Декодирует клип в стерео 16-бит PCM на 44100 Гц.
///
/// `pcm_bytes` клипа ограничивает длину: symphonia декодирует целые кадры, а
/// клип может кончаться посередине кадра.
pub fn decode_clip(clip: &SdtClip) -> Result<Pcm, DecodeError> {
    let (samples, rate) = match clip.format {
        ClipFormat::Wav => decode_wav(clip)?,
        ClipFormat::Mp2 => {
            let decoded = decode_mpeg(&clip.bytes, clip.pcm_bytes)?;
            return Ok(Pcm {
                samples: resample_to_output(&decoded.samples, decoded.rate),
                rate: OUTPUT_RATE,
                loopable: !decoded.samples.is_empty(),
            });
        }
    };

    let samples = resample_to_output(&samples, rate);
    if samples.is_empty() {
        return Err(DecodeError::Empty);
    }
    Ok(Pcm {
        samples,
        rate: OUTPUT_RATE,
        loopable: true,
    })
}

/// WAV PCM: либо RIFF-контейнер, либо «голые» 16-битные сэмплы, как в Java
/// `SdtFile.getFileHeader` (заголовок добавляется только при извлечении).
fn decode_wav(clip: &SdtClip) -> Result<(Vec<i16>, u32), DecodeError> {
    let mut channels = clip.channels.max(1) as usize;
    let mut bits = clip.bits_per_sample as u16;
    let mut rate = clip.sample_rate.max(1);
    let data: &[u8];

    if clip.bytes.len() >= 12 && &clip.bytes[0..4] == b"RIFF" && &clip.bytes[8..12] == b"WAVE" {
        let (format, payload) = parse_riff(&clip.bytes)?;
        channels = format.channels as usize;
        bits = format.bits_per_sample;
        rate = format.sample_rate.max(1);
        data = payload;
    } else {
        data = &clip.bytes;
    }

    if bits != 16 {
        return Err(DecodeError::UnsupportedBits(bits));
    }
    if channels == 0 || channels > 8 {
        return Err(DecodeError::UnsupportedChannels(channels));
    }
    let frame_bytes = channels * 2;
    let mut frames = data.len() / frame_bytes;
    if let Some(pcm_bytes) = clip.pcm_bytes.filter(|bytes| *bytes > 0) {
        let limit = pcm_bytes as usize / (2 * channels);
        frames = frames.min(limit);
    }

    let mut out = Vec::with_capacity(frames * 2);
    for frame in 0..frames {
        let offset = frame * frame_bytes;
        let left = i16::from_le_bytes([data[offset], data[offset + 1]]);
        let right = if channels > 1 {
            i16::from_le_bytes([data[offset + 2], data[offset + 3]])
        } else {
            left
        };
        out.push(left);
        out.push(right);
    }
    Ok((out, rate))
}

struct WavFormat {
    channels: u16,
    sample_rate: u32,
    bits_per_sample: u16,
}

/// Минимальный RIFF-разбор: ищет `fmt ` и `data`, пропускает прочие чанки.
fn parse_riff(data: &[u8]) -> Result<(WavFormat, &[u8]), DecodeError> {
    let mut position = 12;
    let mut format = None;
    let mut payload = None;

    while position + 8 <= data.len() {
        let id = &data[position..position + 4];
        let size = u32::from_le_bytes([
            data[position + 4],
            data[position + 5],
            data[position + 6],
            data[position + 7],
        ]) as usize;
        position += 8;
        let end = position.saturating_add(size).min(data.len());

        if id == b"fmt " && end.saturating_sub(position) >= 16 {
            format = Some(WavFormat {
                channels: u16::from_le_bytes([data[position + 2], data[position + 3]]),
                sample_rate: u32::from_le_bytes([
                    data[position + 4],
                    data[position + 5],
                    data[position + 6],
                    data[position + 7],
                ]),
                bits_per_sample: u16::from_le_bytes([data[position + 14], data[position + 15]]),
            });
        } else if id == b"data" {
            payload = Some(&data[position..end]);
        }

        position = end.saturating_add(size & 1);
        if format.is_some() && payload.is_some() {
            break;
        }
    }

    let format = format.ok_or(DecodeError::Wav("missing fmt chunk"))?;
    let payload = payload.ok_or(DecodeError::Wav("missing data chunk"))?;
    Ok((format, payload))
}

/// Symphonia 0.5.5 layer1 читает обе таблицы allocation даже при mono.
/// Для MPEG-2 Layer I без CRC вставляем пустой правый канал. У него нет
/// scale factors и отсчётов, поэтому звуковые данные копируются побитно.
fn mono_layer_one(mut data: &[u8]) -> Option<Vec<u8>> {
    const KBPS: [usize; 15] = [0, 32, 48, 56, 64, 80, 96, 112, 128, 144, 160, 176, 192, 224, 256];
    let mut out = Vec::new();
    while data.len() >= 4 {
        if data[..2] != [0xff, 0xf7] || data[3] >> 6 != 3 {
            return None;
        }
        let rate = *[22050, 24000, 16000].get(((data[2] >> 2) & 3) as usize)?;
        let padding = usize::from((data[2] >> 1) & 1);
        let bytes = |kbps: usize| (12000 * kbps / rate + padding) * 4;
        let size = bytes(*KBPS.get((data[2] >> 4) as usize)?);
        if size < 20 { return None; }
        if data.len() < size { break; }
        let index = KBPS.iter().position(|&k| bytes(k) >= size + 16)?;
        let end = out.len() + bytes(KBPS[index]);
        out.extend_from_slice(&[0xff, 0xf7, (index as u8) << 4 | (data[2] & 15), data[3] & 15]);
        for &pair in &data[4..20] {
            out.extend_from_slice(&[pair & 0xf0, pair << 4]);
        }
        out.extend_from_slice(&data[20..size]);
        out.resize(end, 0);
        data = &data[size..];
    }
    (!out.is_empty()).then_some(out)
}

/// Декодирует MPEG-клип в стерео 16-бит PCM на его исходной частоте.
pub fn decode_mpeg(data: &[u8], pcm_bytes: Option<u32>) -> Result<Pcm, DecodeError> {
    if data.is_empty() {
        return Err(DecodeError::Unsupported);
    }

    let adapted = mono_layer_one(data);
    let mono = adapted.is_some();
    let source = MediaSourceStream::new(
        Box::new(std::io::Cursor::new(adapted.unwrap_or_else(|| data.to_vec()))),
        Default::default(),
    );
    let mut format = MpaReader::try_new(source, &FormatOptions::default())?;

    let (track_id, codec_params) = {
        let track = format
            .tracks()
            .iter()
            .find(|track| track.codec_params.codec != CODEC_TYPE_NULL)
            .ok_or(DecodeError::Unsupported)?;
        (track.id, track.codec_params.clone())
    };

    let mut decoder = MpaDecoder::try_new(&codec_params, &DecoderOptions::default())?;
    let mut samples: Vec<i16> = Vec::new();
    let mut rate = codec_params.sample_rate.unwrap_or(0);
    let mut max_frames: Option<usize> = None;

    loop {
        let packet = match format.next_packet() {
            Ok(packet) => packet,
            // MpaReader сообщает конец элементарного потока как IoError.
            Err(SymphoniaError::IoError(_)) => break,
            Err(error) => return Err(error.into()),
        };
        if packet.track_id() != track_id {
            continue;
        }

        let decoded = match decoder.decode(&packet) {
            Ok(decoded) => decoded,
            // Некоторым SDT-сегментам недостаёт хвоста последнего пакета.
            // Сохраняем полностью декодированные кадры перед ним.
            Err(SymphoniaError::IoError(e)) if !samples.is_empty()
                && e.kind() == std::io::ErrorKind::UnexpectedEof => continue,
            Err(SymphoniaError::DecodeError(_)) => continue,
            Err(SymphoniaError::ResetRequired) => {
                decoder.reset();
                continue;
            }
            Err(error) => return Err(error.into()),
        };

        let spec = *decoded.spec();
        if rate == 0 {
            rate = spec.rate;
        }
        if max_frames.is_none() {
            if let Some(bytes) = pcm_bytes.filter(|bytes| *bytes > 0) {
                let channels = if mono { 1 } else { spec.channels.count().max(1) };
                max_frames = Some(bytes as usize / (2 * channels));
            }
        }

        let mut buffer = SampleBuffer::<f32>::new(decoded.frames() as u64, spec);
        buffer.copy_interleaved_ref(decoded);
        let previous = samples.len();
        append_stereo(
            &mut samples,
            buffer.samples(),
            spec.channels.count().max(1),
            max_frames,
        );
        if mono {
            for frame in samples[previous..].as_chunks_mut::<2>().0 {
                frame[1] = frame[0];
            }
        }

        if let Some(limit) = max_frames {
            if samples.len() / 2 >= limit {
                samples.truncate(limit * 2);
                break;
            }
        }
    }

    if samples.is_empty() {
        return Err(DecodeError::Empty);
    }
    Ok(Pcm {
        samples,
        rate: rate.max(1),
        loopable: true,
    })
}

/// Перекладывает чередованные сэмплы любого числа каналов в стерео i16.
fn append_stereo(out: &mut Vec<i16>, samples: &[f32], channels: usize, max_frames: Option<usize>) {
    let frames = samples.len() / channels;
    for frame in 0..frames {
        if let Some(limit) = max_frames {
            if out.len() / 2 >= limit {
                break;
            }
        }
        let left = samples[frame * channels];
        let right = if channels > 1 {
            samples[frame * channels + 1]
        } else {
            left
        };
        out.push(to_i16(left));
        out.push(to_i16(right));
    }
}

/// Линейный ресемплинг стерео в [`OUTPUT_RATE`].
fn resample_to_output(samples: &[i16], rate: u32) -> Vec<i16> {
    if rate == OUTPUT_RATE || rate == 0 || samples.is_empty() {
        return samples.to_vec();
    }
    let frames_in = samples.len() / 2;
    if frames_in == 0 {
        return Vec::new();
    }
    let frames_out =
        (((frames_in as u64 * OUTPUT_RATE as u64) + rate as u64 / 2) / rate as u64).max(1) as usize;
    let step = rate as f64 / OUTPUT_RATE as f64;
    let mut out = Vec::with_capacity(frames_out * 2);

    for frame in 0..frames_out {
        let source = frame as f64 * step;
        let first = (source.floor() as usize).min(frames_in - 1);
        let second = (first + 1).min(frames_in - 1);
        let fraction = source - first as f64;
        for channel in 0..2 {
            let a = samples[first * 2 + channel] as f64;
            let b = samples[second * 2 + channel] as f64;
            out.push(
                (a + (b - a) * fraction)
                    .round()
                    .clamp(i16::MIN as f64, i16::MAX as f64) as i16,
            );
        }
    }
    out
}

#[inline]
fn to_i16(sample: f32) -> i16 {
    (sample * 32_767.0)
        .round()
        .clamp(i16::MIN as f32, i16::MAX as f32) as i16
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    fn wav_clip(samples: &[i16], channels: u8, rate: u32) -> SdtClip {
        let mut bytes = Vec::with_capacity(samples.len() * 2);
        for sample in samples {
            bytes.extend_from_slice(&sample.to_le_bytes());
        }
        SdtClip {
            name: "TEST.WAV".to_string(),
            bytes: Arc::from(bytes.as_slice()),
            format: ClipFormat::Wav,
            sample_rate: rate,
            channels,
            bits_per_sample: 16,
            pcm_bytes: None,
        }
    }

    #[test]
    fn mono_layer_one_preserves_padding_duration_and_channels() {
        let mut clip = Vec::new();
        for (flags, size) in [(0x42, 140), (0x40, 136), (0x42, 140)] {
            let end = clip.len() + size;
            clip.extend_from_slice(&[0xff, 0xf7, flags, 0xc0, 0x10]);
            clip.resize(end, 0);
        }
        let pcm = decode_mpeg(&clip, Some(2000)).unwrap();
        assert_eq!(pcm.rate, 22050);
        assert_eq!(pcm.samples.len(), 2000);
        assert!(pcm.samples.iter().any(|&s| s != 0));
        assert!(pcm.samples.as_chunks::<2>().0.iter().all(|pair| pair[0] == pair[1]));
        clip[3] = 0;
        assert!(mono_layer_one(&clip).is_none());
    }

    #[test]
    fn decodes_headerless_mono_wav_to_stereo_44100() {
        let clip = wav_clip(&[100, -100, 1000, -1000], 1, 22_050);
        let pcm = decode_clip(&clip).unwrap();
        assert_eq!(pcm.rate, OUTPUT_RATE);
        assert!(pcm.loopable);
        // 4 кадра при 22050 Гц -> 8 кадров при 44100 Гц, моно дублируется.
        assert_eq!(pcm.frames(), 8);
        for frame in pcm.samples.as_chunks::<2>().0 {
            assert_eq!(frame[0], frame[1]);
        }
        assert_eq!(pcm.samples[0], 100);
        assert_eq!(pcm.samples[pcm.samples.len() - 2], -1000);
    }

    #[test]
    fn decodes_a_riff_pcm_clip() {
        let pcm_data: Vec<u8> = [100i16, -100, 200, -200]
            .iter()
            .flat_map(|sample| sample.to_le_bytes())
            .collect();
        let mut bytes = Vec::new();
        bytes.extend_from_slice(b"RIFF");
        bytes.extend_from_slice(&(36u32 + pcm_data.len() as u32).to_le_bytes());
        bytes.extend_from_slice(b"WAVEfmt ");
        bytes.extend_from_slice(&16u32.to_le_bytes());
        bytes.extend_from_slice(&1u16.to_le_bytes()); // PCM
        bytes.extend_from_slice(&2u16.to_le_bytes()); // channels
        bytes.extend_from_slice(&OUTPUT_RATE.to_le_bytes());
        bytes.extend_from_slice(&(OUTPUT_RATE * 4).to_le_bytes());
        bytes.extend_from_slice(&4u16.to_le_bytes());
        bytes.extend_from_slice(&16u16.to_le_bytes());
        bytes.extend_from_slice(b"data");
        bytes.extend_from_slice(&(pcm_data.len() as u32).to_le_bytes());
        bytes.extend_from_slice(&pcm_data);

        let clip = SdtClip {
            name: "RIFF.WAV".to_string(),
            bytes: Arc::from(bytes.as_slice()),
            format: ClipFormat::Wav,
            sample_rate: 1,
            channels: 1,
            bits_per_sample: 8,
            pcm_bytes: None,
        };
        let decoded = decode_clip(&clip).unwrap();
        assert_eq!(decoded.rate, OUTPUT_RATE);
        assert_eq!(decoded.samples, vec![100, -100, 200, -200]);
    }

    #[test]
    fn float_samples_convert_to_i16() {
        assert_eq!(to_i16(0.0), 0);
        assert_eq!(to_i16(1.0), i16::MAX);
        assert_eq!(to_i16(-1.0), -32_767);
        assert_eq!(to_i16(2.0), i16::MAX);
    }

    #[test]
    fn empty_mpeg_clip_is_rejected() {
        assert!(matches!(
            decode_mpeg(&[], None),
            Err(DecodeError::Unsupported)
        ));
    }

    #[test]
    fn a_one_frame_sync_word_is_not_a_stream() {
        assert!(decode_mpeg(&[0xFF, 0xFF], None).is_err());
    }

    /// Ручной тест на реальном клипе из установки:
    /// `OK_AUDIO_MP2_TEST=C:\...\file.mp2 cargo test -p ok-audio -- --ignored`.
    #[test]
    #[ignore = "требует реальный MP2-клип в OK_AUDIO_MP2_TEST"]
    fn decodes_a_real_mp2_when_configured() {
        let path = std::env::var("OK_AUDIO_MP2_TEST").expect("OK_AUDIO_MP2_TEST is not set");
        let bytes = std::fs::read(path).expect("cannot read the MP2 clip");
        let clip = SdtClip {
            name: "REAL.MP2".to_string(),
            bytes: Arc::from(bytes.as_slice()),
            format: ClipFormat::Mp2,
            sample_rate: 44_100,
            channels: 2,
            bits_per_sample: 16,
            pcm_bytes: None,
        };
        let pcm = decode_clip(&clip).expect("failed to decode the MP2 clip");
        assert_eq!(pcm.rate, OUTPUT_RATE);
        assert!(!pcm.samples.is_empty());
    }
}
