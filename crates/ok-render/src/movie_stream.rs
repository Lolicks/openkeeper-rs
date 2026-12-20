//! Bounded asynchronous TGQ playback. Dropping either receiver unblocks
//! its producer; cancellation also stops a producer between chunks.
use std::io::BufReader;
use std::path::PathBuf;
use std::sync::{
    Arc, atomic::{AtomicBool, Ordering},
    mpsc::{self, Receiver, TryRecvError},
};

use ok_assets::tgq::{self, Track, TrackChunk};
use ok_audio::{AudioEngine, MixCategory, PcmStreamHandle};

use crate::cutscene::rgba_to_argb;

const VIDEO_QUEUE_FRAMES: usize = 16;
const AUDIO_QUEUE_CHUNKS: usize = 12;

pub(crate) struct VideoFrame {
    pub index: usize,
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<u32>,
}

enum AudioChunk {
    Rate(u32),
    Samples(Vec<i16>),
}

pub(crate) struct MovieStream {
    cancel: Arc<AtomicBool>,
    video: Receiver<VideoFrame>,
    audio: Option<Receiver<AudioChunk>>,
    video_eof: bool,
    next_video: Option<VideoFrame>,
    current: Option<VideoFrame>,
    stream: Option<PcmStreamHandle>,
    sample_buffer: Option<(Vec<i16>, usize)>,
    has_audio: bool,
    clock: f64,
}

impl MovieStream {
    pub fn open(path: PathBuf, has_audio_engine: bool) -> std::io::Result<Self> {
        let cancel = Arc::new(AtomicBool::new(false));
        let (send_video, video) = mpsc::sync_channel(VIDEO_QUEUE_FRAMES);
        let cancel_video = cancel.clone();
        let video_path = path.clone();
        std::thread::Builder::new().name("OpenKeeper TGQ video".into()).spawn(move || {
            let run = || -> Result<(), tgq::TgqError> {
                let input = BufReader::new(std::fs::File::open(&video_path)?);
                let mut index = 0;
                tgq::decode_track(input, Track::Video, || !cancel_video.load(Ordering::Relaxed), |chunk| {
                    let TrackChunk::Video(frame) = chunk else { return true };
                    let sent = send_video.send(VideoFrame {
                        index, width: frame.width(), height: frame.height(),
                        pixels: rgba_to_argb(&frame.to_rgba()),
                    }).is_ok();
                    index += 1;
                    sent
                })
            };
            if let Err(error) = run() {
                log::warn!("TGQ video {}: {error}", video_path.display());
            }
        })?;

        let audio = if has_audio_engine {
            let (send_audio, audio) = mpsc::sync_channel(AUDIO_QUEUE_CHUNKS);
            let cancel_audio = cancel.clone();
            if let Err(error) = std::thread::Builder::new().name("OpenKeeper TGQ audio".into()).spawn(move || {
                let run = || -> Result<(), tgq::TgqError> {
                    let input = BufReader::new(std::fs::File::open(&path)?);
                    tgq::decode_track(input, Track::Audio, || !cancel_audio.load(Ordering::Relaxed), |chunk| {
                        let item = match chunk {
                            TrackChunk::AudioHeader(header) => AudioChunk::Rate(u32::try_from(header.sample_rate).unwrap_or(0)),
                            TrackChunk::Audio(frame) => AudioChunk::Samples(frame.pcm_i16()),
                            TrackChunk::Video(_) => return true,
                        };
                        send_audio.send(item).is_ok()
                    })
                };
                if let Err(error) = run() {
                    log::warn!("TGQ audio {}: {error}", path.display());
                }
            }) {
                log::warn!("TGQ audio worker: {error}");
                None
            } else { Some(audio) }
        } else { None };
        Ok(Self {
            cancel, video, audio, video_eof: false, next_video: None, current: None,
            stream: None, sample_buffer: None, has_audio: false, clock: 0.0,
        })
    }

    pub fn current(&self) -> Option<&VideoFrame> {
        self.current.as_ref()
    }

    fn pump_video(&mut self) {
        let target = (self.clock * f64::from(tgq::FPS)) as usize;
        loop {
            if self.next_video.is_none() && !self.video_eof {
                match self.video.try_recv() {
                    Ok(frame) => self.next_video = Some(frame),
                    Err(TryRecvError::Empty) => break,
                    Err(TryRecvError::Disconnected) => self.video_eof = true,
                }
            }
            if self.next_video.as_ref().is_none_or(|frame| frame.index > target) {
                break;
            }
            self.current = self.next_video.take();
        }
    }

    fn pump_audio(&mut self, engine: Option<&AudioEngine>) {
        loop {
            if let Some((samples, offset)) = &mut self.sample_buffer {
                let Some(stream) = &self.stream else { break };
                let written = stream.ring().write_available(&samples[*offset..]);
                self.has_audio |= written > 0;
                *offset += written;
                if *offset < samples.len() {
                    break;
                }
                self.sample_buffer = None;
            }
            let Some(queue) = &self.audio else { break };
            match queue.try_recv() {
                Ok(AudioChunk::Rate(rate)) => {
                    // Keep the existing voice for a repeated header.
                    if self.stream.is_none() {
                        let stream = engine.filter(|_| rate != 0)
                            .map(|engine| engine.play_pcm_stream(rate, MixCategory::Movie))
                            .filter(|stream| !stream.handle().is_none());
                        self.stream = stream;
                        if self.stream.is_none() {
                            self.audio = None;
                            break;
                        }
                    }
                }
                Ok(AudioChunk::Samples(samples)) => self.sample_buffer = Some((samples, 0)),
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    self.audio = None;
                    if let Some(stream) = &self.stream {
                        stream.finish();
                    }
                    break;
                }
            }
        }
    }

    /// All UI calls are nonblocking except the audio engine's normal
    /// initial voice reservation. Never advance past a missing first frame.
    pub fn update(&mut self, dt: f32, engine: Option<&AudioEngine>) -> bool {
        self.pump_video();
        if self.current.is_none() {
            return self.video_eof;
        }
        self.pump_audio(engine);
        if let Some(stream) = self.stream.as_ref().filter(|_| self.has_audio) {
            self.clock = stream.played_seconds();
            if stream.is_drained() {
                return true;
            }
        } else if self.audio.is_none() {
            self.clock += f64::from(dt);
        }
        self.pump_video();
        self.video_eof && self.next_video.is_none() && !self.has_audio
            && self.current.as_ref().is_some_and(|frame|
                self.clock * f64::from(tgq::FPS) >= (frame.index + 1) as f64)
    }
}

impl Drop for MovieStream {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
        if let Some(stream) = &self.stream {
            stream.stop();
        }
    }
}


#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn video_waits_for_presentation_clock_and_last_frame_interval() {
        let (send, video) = mpsc::channel();
        let mut movie = MovieStream {
            cancel: Arc::new(AtomicBool::new(false)), video, audio: None,
            video_eof: false, next_video: None, current: None, stream: None,
            sample_buffer: None, has_audio: false, clock: 0.0,
        };
        assert!(!movie.update(8.0, None));
        assert!(movie.current().is_none());
        for index in 0..2 {
            send.send(VideoFrame { index, width: 1, height: 1, pixels: vec![0] }).unwrap();
        }
        drop(send);
        assert!(!movie.update(0.0, None));
        assert_eq!(movie.current().map(|frame| frame.index), Some(0));
        assert!(!movie.update(0.05, None));
        assert_eq!(movie.current().map(|frame| frame.index), Some(1));
        assert!(movie.update(0.04, None));
    }
}
