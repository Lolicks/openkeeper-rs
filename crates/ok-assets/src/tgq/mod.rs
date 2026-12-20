//! TGQ (Texture Quantized Image) movie container.
//!
//! Port of toniarts.openkeeper.video.tgq.TgqFile: a little-endian container
//! with one video stream and one audio stream, stored as interspersed
//! four-character-tagged frames. Video frames use the MPEG-1-like decoder in
//! `frame`, audio uses EA XA ADPCM in `audio`.
//!
//! Public entry point: [`TgqFile::parse`]. Video frames convert to RGBA with
//! [`TgqFrame::to_rgba`], audio is exposed as little-endian 16-bit PCM.

pub mod audio;
pub mod frame;
mod tables;

pub use audio::{AudioError, Compression, EAAudioFrame, EAAudioHeader, Platform};
pub use frame::{TgqFrame, TgqFrameError};

use thiserror::Error;

/// Playback frame rate used by TgqPlayer (the Java reference uses 25, even
/// though the format specification says 15).
pub const FPS: u32 = 25;

/// Errors raised while parsing a TGQ container.
#[derive(Error, Debug)]
pub enum TgqError {
    #[error(transparent)]
    Io(#[from] std::io::Error),
    #[error("TGQ chunk payload exceeds the streaming limit: {0} bytes")]
    OversizedChunk(usize),
    #[error("truncated TGQ container: need {requested} byte(s) at offset {offset}, only {remaining} left")]
    Truncated {
        offset: usize,
        requested: usize,
        remaining: usize,
    },
    #[error("TGQ frame size {size} is smaller than its 8-byte tag header")]
    BadFrameSize { size: usize },
    #[error("audio header does not start with PT (found {0:?})")]
    BadAudioHeader(Vec<u8>),
    #[error("audio data frame found before any audio header")]
    MissingAudioHeader,
    #[error(transparent)]
    Video(#[from] TgqFrameError),
    #[error(transparent)]
    Audio(#[from] AudioError),
}

/// Small cursor over the container bytes.
struct Cursor<'a> {
    data: &'a [u8],
    pos: usize,
}

impl<'a> Cursor<'a> {
    fn new(data: &'a [u8]) -> Self {
        Self { data, pos: 0 }
    }

    fn remaining(&self) -> usize {
        self.data.len() - self.pos
    }

    fn take(&mut self, n: usize) -> Result<&'a [u8], TgqError> {
        if self.remaining() < n {
            return Err(TgqError::Truncated {
                offset: self.pos,
                requested: n,
                remaining: self.remaining(),
            });
        }
        let out = &self.data[self.pos..self.pos + n];
        self.pos += n;
        Ok(out)
    }

    fn read_u8(&mut self) -> Result<u8, TgqError> {
        Ok(self.take(1)?[0])
    }

    fn read_u32(&mut self) -> Result<u32, TgqError> {
        let b = self.take(4)?;
        Ok(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }
}

/// A single track, read independently so audio cannot starve on a full video
/// queue, or video on a full audio queue.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Track {
    Audio,
    Video,
}

pub enum TrackChunk {
    AudioHeader(EAAudioHeader),
    Audio(EAAudioFrame),
    Video(TgqFrame),
}

/// Decode one track, reading at most one compressed payload at a time.
/// Skipped chunks are seeked over; the callback supplies backpressure and
/// returns false to stop. A separate predicate cancels even while seeking.
pub fn decode_track(
    mut reader: impl std::io::Read + std::io::Seek,
    track: Track,
    mut active: impl FnMut() -> bool,
    mut emit: impl FnMut(TrackChunk) -> bool,
) -> Result<(), TgqError> {
    use std::io::SeekFrom;
    const MAX_VIDEO_PAYLOAD: usize = 16 * 1024 * 1024;
    const MAX_AUDIO_PAYLOAD: usize = 512 * 1024;
    const MAX_VIDEO_PIXELS: u32 = 1920 * 1080;
    const MAX_VIDEO_SIDE: u32 = 2048;
    let length = reader.seek(SeekFrom::End(0))?;
    reader.seek(SeekFrom::Start(0))?;
    let mut offset = 0u64;
    let mut frame_index = 0u32;
    let mut audio_header = None;
    let mut payload = Vec::new();
    while offset < length && active() {
        let mut head = [0u8; 8];
        if length - offset < 8 {
            return Err(TgqError::Truncated {
                offset: offset as usize, requested: 8, remaining: (length - offset) as usize,
            });
        }
        reader.read_exact(&mut head)?;
        offset += 8;
        let size = u32::from_le_bytes([head[4], head[5], head[6], head[7]]) as usize;
        if size < 8 {
            return Err(TgqError::BadFrameSize { size });
        }
        let payload_size = size - 8;
        let (bytes, decode) = match &head[..4] {
            b"SCHl" | b"SHEN" | b"SDEN" | b"SCDl" => (payload_size, track == Track::Audio),
            b"pIQT" => (payload_size, track == Track::Video),
            b"SCCl" | b"SCEN" if payload_size >= 4 => (4, false),
            b"SCCl" | b"SCEN" => return Err(TgqError::Truncated {
                offset: offset as usize, requested: 4, remaining: payload_size,
            }),
            b"SEEN" | b"SCEl" => (0, false),
            _ => break,
        };
        if bytes as u64 > length - offset {
            return Err(TgqError::Truncated {
                offset: offset as usize, requested: bytes, remaining: (length - offset) as usize,
            });
        }
        offset += bytes as u64;
        if !decode {
            reader.seek(SeekFrom::Start(offset))?;
            continue;
        }
        let max_payload = match track { Track::Audio => MAX_AUDIO_PAYLOAD, Track::Video => MAX_VIDEO_PAYLOAD };
        if bytes > max_payload {
            return Err(TgqError::OversizedChunk(bytes));
        }
        payload.resize(bytes, 0);
        reader.read_exact(&mut payload)?;
        let chunk = match &head[..4] {
            b"SCHl" | b"SHEN" => {
                let header = parse_audio_header(&payload)?;
                audio_header = Some(header.clone());
                TrackChunk::AudioHeader(header)
            }
            b"SDEN" | b"SCDl" => {
                let header = audio_header.as_ref().ok_or(TgqError::MissingAudioHeader)?;
                let frame = EAAudioFrame::decode(header, &payload, frame_index)?;
                frame_index += 1;
                TrackChunk::Audio(frame)
            }
            b"pIQT" => {
                if let Some([w_lo, w_hi, h_lo, h_hi]) = payload.get(..4) {
                    let width = u32::from(u16::from_le_bytes([*w_lo, *w_hi]));
                    let height = u32::from(u16::from_le_bytes([*h_lo, *h_hi]));
                    if width > MAX_VIDEO_SIDE || height > MAX_VIDEO_SIDE || width * height > MAX_VIDEO_PIXELS {
                        return Err(TgqFrameError::InvalidDimensions { width, height }.into());
                    }
                }
                let frame = TgqFrame::decode(&payload, frame_index)?;
                frame_index += 1;
                TrackChunk::Video(frame)
            }
            _ => unreachable!("not a track payload"),
        };
        if !emit(chunk) {
            break;
        }
    }
    Ok(())
}

/// Parsed TGQ movie.
pub struct TgqFile {
    /// Video width taken from the first decoded frame (zero if no video).
    pub width: u32,
    /// Video height taken from the first decoded frame (zero if no video).
    pub height: u32,
    /// Playback frame rate, see [`FPS`].
    pub fps: u32,
    /// Audio stream header, if an SCHl/SHEN chunk was present.
    pub audio_header: Option<EAAudioHeader>,
    /// Value of the SCCl/SCEN chunk (number of audio data chunks).
    pub audio_chunk_count: usize,
    /// Decoded video frames in stream order.
    pub video_frames: Vec<TgqFrame>,
    /// Decoded audio frames in stream order.
    pub audio_frames: Vec<EAAudioFrame>,
    /// Size of the original container in bytes.
    pub file_size: usize,
}

impl TgqFile {
    /// Parse a whole TGQ container from memory.
    pub fn parse(bytes: &[u8]) -> Result<Self, TgqError> {
        let mut file = TgqFile {
            width: 0,
            height: 0,
            fps: FPS,
            audio_header: None,
            audio_chunk_count: 0,
            video_frames: Vec::new(),
            audio_frames: Vec::new(),
            file_size: bytes.len(),
        };

        let mut cursor = Cursor::new(bytes);
        // Java stops the parse cleanly on an unknown tag (readFrame returns
        // false), so a leftover tail after that stop is not an error.
        let mut stopped_at_unknown_tag = false;
        while cursor.remaining() >= 8 {
            let tag_bytes = cursor.take(4)?;
            let tag: [u8; 4] = [tag_bytes[0], tag_bytes[1], tag_bytes[2], tag_bytes[3]];
            let size = cursor.read_u32()? as usize;
            if size < 8 {
                return Err(TgqError::BadFrameSize { size });
            }
            let payload_size = size - 8;

            match tag {
                [b'S', b'C', b'H', b'l'] | [b'S', b'H', b'E', b'N'] => {
                    let payload = cursor.take(payload_size)?;
                    file.audio_header = Some(parse_audio_header(payload)?);
                }
                [b'S', b'C', b'C', b'l'] | [b'S', b'C', b'E', b'N'] => {
                    // Java reads exactly four bytes (file.readChunk(4)) and
                    // does NOT consume the declared frameSize tail
                    // (TgqFile.java:144-148): the next tag is then read from
                    // inside this chunk. On canonical files (SCCl == 12
                    // bytes) this is a no-op; on padded files the reference
                    // hits a garbage tag and stops the parse — mirrored by
                    // the unknown-tag branch below.
                    if payload_size < 4 {
                        return Err(TgqError::Truncated {
                            offset: cursor.pos,
                            requested: 4,
                            remaining: payload_size,
                        });
                    }
                    file.audio_chunk_count = cursor.read_u32()? as usize;
                }
                [b'S', b'D', b'E', b'N'] | [b'S', b'C', b'D', b'l'] => {
                    let payload = cursor.take(payload_size)?;
                    let header = file
                        .audio_header
                        .as_ref()
                        .ok_or(TgqError::MissingAudioHeader)?;
                    let frame = EAAudioFrame::decode(
                        header,
                        payload,
                        file.audio_frames.len() as u32,
                    )?;
                    file.audio_frames.push(frame);
                }
                [b'S', b'E', b'E', b'N'] | [b'S', b'C', b'E', b'l'] => {
                    // End of the audio stream; Java reads no payload and
                    // leaves the declared frameSize tail in the stream
                    // (TgqFile.java:151-154), so a padded SEEN/SCEl also
                    // desynchronizes the tag stream like the reference.
                }
                [b'p', b'I', b'Q', b'T'] => {
                    let payload = cursor.take(payload_size)?;
                    let frame =
                        TgqFrame::decode(payload, file.video_frames.len() as u32)?;
                    file.width = frame.width();
                    file.height = frame.height();
                    file.video_frames.push(frame);
                }
                _ => {
                    // Java leaves gotFrame false for unknown tags, which stops
                    // the read loop; mirror that by ending the parse.
                    stopped_at_unknown_tag = true;
                    break;
                }
            }
        }

        // Java reads the next tag with readChunk(8): an exact EOF stops the
        // loop cleanly, while a 1..7-byte tail yields a short buffer and the
        // following read throws BufferUnderflowException (TgqFile.java:121-127,
        // wrapped in RuntimeException by the caller). Mirror the reference
        // error instead of silently accepting a truncated container.
        if !stopped_at_unknown_tag && cursor.remaining() > 0 {
            return Err(TgqError::Truncated {
                offset: cursor.pos,
                requested: 8,
                remaining: cursor.remaining(),
            });
        }

        Ok(file)
    }

    /// Video duration in seconds, based on the frame count and [`FPS`].
    pub fn duration_seconds(&self) -> f64 {
        self.video_frames.len() as f64 / self.fps as f64
    }

    /// Video duration in milliseconds.
    pub fn duration_millis(&self) -> u64 {
        (self.video_frames.len() as u64 * 1000) / self.fps as u64
    }

    /// Audio duration in seconds, if the header declares both sample rate and
    /// sample count.
    pub fn audio_duration_seconds(&self) -> Option<f64> {
        let header = self.audio_header.as_ref()?;
        if header.sample_rate <= 0 {
            return None;
        }
        Some(header.number_of_samples_in_stream as f64 / header.sample_rate as f64)
    }

    /// Size of the original container in bytes.
    pub fn size_bytes(&self) -> usize {
        self.file_size
    }

    /// Number of decoded video frames.
    pub fn frame_count(&self) -> usize {
        self.video_frames.len()
    }

    /// RGBA8 bytes of every video frame (width * height * 4 each).
    pub fn rgba_frames(&self) -> Vec<Vec<u8>> {
        self.video_frames.iter().map(TgqFrame::to_rgba).collect()
    }

    /// All audio frames concatenated into one little-endian 16-bit PCM buffer.
    pub fn audio_pcm(&self) -> Vec<u8> {
        let mut out = Vec::new();
        for frame in &self.audio_frames {
            out.extend_from_slice(&frame.pcm);
        }
        out
    }
}

/// Port of TgqFile.readAudioHeader.
fn parse_audio_header(payload: &[u8]) -> Result<EAAudioHeader, TgqError> {
    if payload.len() < 4 {
        return Err(TgqError::BadAudioHeader(payload.to_vec()));
    }
    if payload[0] != b'P' || payload[1] != b'T' {
        return Err(TgqError::BadAudioHeader(payload[0..2].to_vec()));
    }

    let platform_id = i16::from_le_bytes([payload[2], payload[3]]) as i32;
    let mut header = EAAudioHeader::default_pt();
    header.platform = self::audio::platform_from_id(platform_id);

    let mut cursor = Cursor::new(&payload[4..]);
    read_audio_header_tag_data(&mut cursor, &mut header)?;
    Ok(header)
}

/// Port of TgqFile.readAudioHeaderTagData.
fn read_audio_header_tag_data(
    cursor: &mut Cursor<'_>,
    header: &mut EAAudioHeader,
) -> Result<(), TgqError> {
    while cursor.remaining() > 0 {
        let tag = cursor.read_u8()?;
        match tag {
            0xFC..=0xFE => {
                if read_audio_header_sub_stream(cursor, header)? {
                    return Ok(());
                }
            }
            0xFF => return Ok(()),
            _ => {
                get_value(cursor)?;
            }
        }
    }
    Ok(())
}

/// Port of TgqFile.readAudioHeaderSubStream. Returns true when the whole
/// stream is exhausted (the 0xFF terminator was seen).
fn read_audio_header_sub_stream(
    cursor: &mut Cursor<'_>,
    header: &mut EAAudioHeader,
) -> Result<bool, TgqError> {
    while cursor.remaining() > 0 {
        let sub_tag = cursor.read_u8()?;
        match sub_tag {
            0x82 => header.number_of_channels = get_value(cursor)? as i32,
            0x83 => {
                header.compression =
                    self::audio::compression_from_id(get_value(cursor)? as i32);
            }
            0x85 => header.number_of_samples_in_stream = get_value(cursor)? as i32,
            0x8A => {
                // Leave the sub stream (specs claim no data, but there is).
                get_value(cursor)?;
                return Ok(false);
            }
            0xFF => return Ok(true),
            _ => {
                get_value(cursor)?;
            }
        }
    }
    Ok(false)
}

/// Port of TgqFile.getValue: a length byte followed by that many big-endian
/// bytes.
fn get_value(cursor: &mut Cursor<'_>) -> Result<u32, TgqError> {
    let length = cursor.read_u8()? as usize;
    let bytes = cursor.take(length)?;
    let mut value = 0u32;
    for &b in bytes {
        value = (value << 8) | b as u32;
    }
    Ok(value)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn push_tag(out: &mut Vec<u8>, tag: &[u8; 4], payload: &[u8]) {
        out.extend_from_slice(tag);
        let size = (payload.len() + 8) as u32;
        out.extend_from_slice(&size.to_le_bytes());
        out.extend_from_slice(payload);
    }

    /// Pack a bit string (MSB first) into the little-endian 32-bit words the
    /// Java BitReader expects, zero padding the final word.
    fn pack_bits(bits: &str) -> Vec<u8> {
        let mut out = Vec::new();
        for chunk in bits.as_bytes().chunks(32) {
            let mut value = 0u32;
            for &c in chunk {
                value = (value << 1) | (if c == b'1' { 1 } else { 0 });
            }
            if chunk.len() < 32 {
                value <<= 32 - chunk.len();
            }
            out.extend_from_slice(&value.to_le_bytes());
        }
        out
    }

    /// One 16x16 macroblock with zero DC differences and immediate EOBs.
    fn video_payload() -> Vec<u8> {
        // Four luma blocks: DC category 0 ("100") + EOB ("10").
        // Two chroma blocks: chroma DC category 0 ("00") + EOB ("10").
        let mut bits = String::new();
        for _ in 0..4 {
            bits.push_str("10010");
        }
        for _ in 0..2 {
            bits.push_str("0010");
        }

        let mut payload = Vec::new();
        payload.extend_from_slice(&16u16.to_le_bytes()); // width
        payload.extend_from_slice(&16u16.to_le_bytes()); // height
        payload.push(1); // quantizer
        payload.extend_from_slice(&[0, 0, 0]);
        payload.extend_from_slice(&pack_bits(&bits));
        payload
    }

    fn audio_header_payload() -> Vec<u8> {
        let mut payload = Vec::new();
        payload.extend_from_slice(b"PT");
        payload.extend_from_slice(&0u16.to_le_bytes()); // platform: PC
        payload.push(0xFC); // sub stream
        payload.push(0x82); // channels
        payload.push(0x01);
        payload.push(0x02); // 2
        payload.push(0x83); // compression
        payload.push(0x01);
        payload.push(0x07); // EA XA ADPCM
        payload.push(0x85); // samples in stream
        payload.push(0x02);
        payload.push(0x00);
        payload.push(0x1C); // 28
        payload.push(0xFF); // end
        payload
    }

    fn audio_frame_payload() -> Vec<u8> {
        let mut payload = Vec::new();
        payload.extend_from_slice(&28i32.to_le_bytes()); // coded samples
        payload.extend_from_slice(&[0u8; 8]); // four predictor shorts
        payload.push(0x00); // coefficients for both channels
        payload.push(0x00); // shifts for both channels
        payload.extend_from_slice(&[0u8; 28]); // nibbles
        payload
    }

    fn synthetic_movie() -> Vec<u8> {
        let mut file = Vec::new();
        push_tag(&mut file, b"SCHl", &audio_header_payload());
        push_tag(&mut file, b"SCCl", &1u32.to_le_bytes());
        push_tag(&mut file, b"SDEN", &audio_frame_payload());
        push_tag(&mut file, b"SEEN", b"");
        push_tag(&mut file, b"pIQT", &video_payload());
        file
    }

    #[test]
    fn decode_tracks_independently_match_eager_parse_and_can_cancel() {
        let bytes = synthetic_movie();
        let all = TgqFile::parse(&bytes).unwrap();
        let mut video = Vec::new();
        decode_track(std::io::Cursor::new(&bytes), Track::Video, || true, |chunk| {
            let TrackChunk::Video(frame) = chunk else { panic!("not video") };
            video.push(frame.to_rgba());
            true
        }).unwrap();
        assert_eq!(video, all.video_frames.iter().map(TgqFrame::to_rgba).collect::<Vec<_>>());

        let mut audio = Vec::new();
        decode_track(std::io::Cursor::new(&bytes), Track::Audio, || true, |chunk| {
            if let TrackChunk::Audio(frame) = chunk {
                audio.push(frame.pcm_i16());
            }
            true
        }).unwrap();
        assert_eq!(audio, all.audio_frames.iter().map(EAAudioFrame::pcm_i16).collect::<Vec<_>>());

        decode_track(std::io::Cursor::new(&bytes), Track::Video, || false,
            |_| panic!("cancelled decoder must not emit")).unwrap();
    }


    #[test]
    fn parses_synthetic_container_header() {
        let bytes = synthetic_movie();
        let file = TgqFile::parse(&bytes).unwrap();

        assert_eq!(file.width, 16);
        assert_eq!(file.height, 16);
        assert_eq!(file.fps, FPS);
        assert_eq!(file.file_size, bytes.len());
        assert_eq!(file.size_bytes(), bytes.len());
        assert_eq!(file.audio_chunk_count, 1);
        assert_eq!(file.frame_count(), 1);
        assert_eq!(file.audio_frames.len(), 1);
        assert!((file.duration_seconds() - 1.0 / 25.0).abs() < 1e-12);
    }

    #[test]
    fn parses_audio_header_fields() {
        let file = TgqFile::parse(&synthetic_movie()).unwrap();
        let header = file.audio_header.as_ref().unwrap();

        assert_eq!(header.platform, Platform::Pc);
        assert_eq!(header.compression, Compression::EaXaAdpcm);
        assert_eq!(header.number_of_channels, 2);
        assert_eq!(header.number_of_samples_in_stream, 28);
        assert_eq!(header.bits_per_sample, 16);
        assert_eq!(header.sample_rate, 22050);
    }

    #[test]
    fn decodes_video_frame_to_rgba() {
        let file = TgqFile::parse(&synthetic_movie()).unwrap();
        let rgba = file.video_frames[0].to_rgba();

        assert_eq!(rgba.len(), 16 * 16 * 4);
        assert!(rgba.as_chunks::<4>().0.iter().all(|p| p[3] == 0xFF));
        assert_eq!(file.rgba_frames().len(), 1);
    }

    #[test]
    fn decodes_ea_adpcm_audio_to_pcm() {
        let file = TgqFile::parse(&synthetic_movie()).unwrap();
        let frame = &file.audio_frames[0];

        // 28 samples, two channels, 16 bits: 28 * 2 * 2 bytes.
        assert_eq!(frame.coded_samples, 28);
        assert_eq!(frame.pcm.len(), 28 * 4);
        assert_eq!(frame.pcm_i16().len(), 28 * 2);
        // Zero predictors and zero nibbles produce silence.
        assert!(frame.pcm.iter().all(|&b| b == 0));
        assert_eq!(file.audio_pcm().len(), frame.pcm.len());
    }

    #[test]
    fn rejects_bad_audio_header() {
        let mut file = Vec::new();
        push_tag(&mut file, b"SCHl", b"XX\x00\x00");
        assert!(matches!(
            TgqFile::parse(&file),
            Err(TgqError::BadAudioHeader(_))
        ));
    }

    #[test]
    fn rejects_frame_smaller_than_header() {
        let bytes = [b'p', b'I', b'Q', b'T', 4, 0, 0, 0];
        assert!(matches!(
            TgqFile::parse(&bytes),
            Err(TgqError::BadFrameSize { .. })
        ));
    }

    /// Java не потребляет хвост SCCl/SCEN: следующий тег читается изнутри
    /// чанка (TgqFile.java:144-148), паддинг ломает разбор как в эталоне.
    #[test]
    fn scc_l_tail_desynchronizes_the_tag_stream_like_java() {
        let mut payload = 1u32.to_le_bytes().to_vec();
        payload.extend_from_slice(b"PAD!"); // хвост, который Java не читает
        let mut file = Vec::new();
        push_tag(&mut file, b"SCHl", &audio_header_payload());
        push_tag(&mut file, b"SCCl", &payload);
        push_tag(&mut file, b"pIQT", &video_payload());

        let parsed = TgqFile::parse(&file).unwrap();
        // "PAD!" читается как тег → неизвестный → Java-остановка разбора:
        // до pIQT дело не доходит (у эталона — warning и конец readFrame).
        assert!(parsed.video_frames.is_empty());
        assert_eq!(parsed.audio_chunk_count, 1);
    }

    /// SEEN/SCEl: Java не читает payload вообще (TgqFile.java:151-154).
    #[test]
    fn seen_tail_desynchronizes_the_tag_stream_like_java() {
        let mut file = Vec::new();
        push_tag(&mut file, b"SCHl", &audio_header_payload());
        push_tag(&mut file, b"SEEN", b"PAD!");
        push_tag(&mut file, b"pIQT", &video_payload());

        let parsed = TgqFile::parse(&file).unwrap();
        assert!(parsed.video_frames.is_empty());
        assert!(parsed.audio_frames.is_empty());
    }

    /// Хвост 1..7 байтов: readChunk(8) эталона возвращает короткий буфер,
    /// следующее чтение бросает BufferUnderflowException
    /// (TgqFile.java:121-127); порт возвращает Truncated.
    #[test]
    fn short_tail_is_an_error_like_java_underflow() {
        let mut file = synthetic_movie();
        file.extend_from_slice(&[0xDE, 0xAD, 0xBE]);
        assert!(matches!(
            TgqFile::parse(&file),
            Err(TgqError::Truncated { requested: 8, .. })
        ));
    }
}
