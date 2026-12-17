//! Системный вывод через `winmm!waveOut*` (Windows) и заглушка для остальных
//! платформ.
//!
//! Поток устройства держит три WAVEHDR по 20 мс, опрашивает флаг `WHDR_DONE`
//! (callback не нужен) и отправляет освободившиеся буферы в `waveOutWrite`.
//! Движок отдаёт готовые буферы через ограниченную очередь из трёх штук —
//! она же задаёт темп реального времени.

use std::sync::mpsc::{self, Sender, SyncSender};
use std::thread::JoinHandle;

use thiserror::Error;

/// Команды потоку устройства.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Control {
    Pause,
    Resume,
    Stop,
}

/// Ошибка запуска/работы устройства вывода.
#[derive(Error, Debug)]
pub enum BackendError {
    #[error("waveOutOpen failed with code {0}")]
    Open(u32),
    #[error("waveOutPrepareHeader failed with code {0}")]
    Prepare(u32),
    #[error("audio device thread failed: {0}")]
    Thread(#[from] std::io::Error),
}

/// Очередь из трёх 20-мс буферов.
pub const BUFFER_COUNT: usize = 3;

pub struct AudioBackend {
    buffers: SyncSender<Vec<i16>>,
    control: Sender<Control>,
    thread: Option<JoinHandle<()>>,
}

impl AudioBackend {
    /// Для проверок команд микшера без потока и системного устройства.
    #[cfg(test)]
    pub(crate) fn disconnected() -> Self {
        Self {
            buffers: mpsc::sync_channel(BUFFER_COUNT).0,
            control: mpsc::channel().0,
            thread: None,
        }
    }

    /// Открывает устройство 44100 Гц, стерео, i16 и запускает поток вывода.
    pub fn start() -> Result<Self, BackendError> {
        let (buffer_tx, buffer_rx) = mpsc::sync_channel(BUFFER_COUNT);
        let (control_tx, control_rx) = mpsc::channel();
        let thread = std::thread::Builder::new()
            .name("ok-audio-waveout".to_string())
            .spawn(move || platform::run(buffer_rx, control_rx))?;
        Ok(Self {
            buffers: buffer_tx,
            control: control_tx,
            thread: Some(thread),
        })
    }

    /// Ставит буфер в очередь; false — поток вывода завершился.
    pub fn send(&self, buffer: Vec<i16>) -> bool {
        self.buffers.send(buffer).is_ok()
    }

    /// Пауза: устройство сбрасывает очередь и играет тишину.
    pub fn set_paused(&self, paused: bool) {
        let _ = self.control.send(if paused {
            Control::Pause
        } else {
            Control::Resume
        });
    }

    /// Останавливает поток и закрывает устройство.
    pub fn shutdown(&mut self) {
        let _ = self.control.send(Control::Stop);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

impl Drop for AudioBackend {
    fn drop(&mut self) {
        self.shutdown();
    }
}

#[cfg(windows)]
mod platform {
    use std::ffi::c_void;
    use std::mem;
    use std::ptr;
    use std::sync::mpsc::{Receiver, TryRecvError};
    use std::thread;
    use std::time::Duration;

    use super::{BackendError, Control, BUFFER_COUNT};
    use crate::mixer::{BUFFER_FRAMES, CHANNELS, SAMPLE_RATE};

    const WAVE_FORMAT_PCM: u16 = 1;
    const CALLBACK_NULL: u32 = 0;
    const WAVE_MAPPER: u32 = 0xFFFF_FFFF;
    const WHDR_DONE: u32 = 0x0000_0001;
    const WHDR_PREPARED: u32 = 0x0000_0002;
    const SAMPLES_PER_BUFFER: usize = BUFFER_FRAMES * CHANNELS;

    #[repr(C)]
    #[allow(dead_code)] // Поля читает winmm через указатель.
    struct WaveFormatEx {
        format_tag: u16,
        channels: u16,
        samples_per_sec: u32,
        avg_bytes_per_sec: u32,
        block_align: u16,
        bits_per_sample: u16,
        cb_size: u16,
    }

    #[repr(C)]
    #[allow(dead_code)] // Поля читает/пишет winmm через указатель.
    struct WaveHdr {
        data: *mut u8,
        buffer_length: u32,
        bytes_recorded: u32,
        user: usize,
        flags: u32,
        loops: u32,
        next: *mut WaveHdr,
        reserved: usize,
    }

    #[link(name = "winmm")]
    extern "system" {
        fn waveOutOpen(
            handle: *mut *mut c_void,
            device: u32,
            format: *const WaveFormatEx,
            callback: usize,
            instance: usize,
            flags: u32,
        ) -> u32;
        fn waveOutPrepareHeader(handle: *mut c_void, header: *mut WaveHdr, size: u32) -> u32;
        fn waveOutUnprepareHeader(handle: *mut c_void, header: *mut WaveHdr, size: u32) -> u32;
        fn waveOutWrite(handle: *mut c_void, header: *mut WaveHdr, size: u32) -> u32;
        fn waveOutReset(handle: *mut c_void) -> u32;
        fn waveOutClose(handle: *mut c_void) -> u32;
    }

    /// Буферы и заголовки waveOut держатся живыми вместе с устройством.
    struct Device {
        handle: *mut c_void,
        buffers: Vec<Box<[i16]>>,
        // Боксинг держит адреса заголовков стабильными: waveOut хранит указатели.
        #[allow(clippy::vec_box)]
        headers: Vec<Box<WaveHdr>>,
    }

    // waveOut-хэндл потокобезопасен только в том смысле, что им пользуется
    // ровно один поток: устройство открывается здесь и сразу передаётся
    // рабочему потоку, других обращений нет.
    unsafe impl Send for Device {}

    impl Device {
        fn open() -> Result<Self, BackendError> {
            let format = WaveFormatEx {
                format_tag: WAVE_FORMAT_PCM,
                channels: CHANNELS as u16,
                samples_per_sec: SAMPLE_RATE,
                avg_bytes_per_sec: SAMPLE_RATE * CHANNELS as u32 * 2,
                block_align: (CHANNELS * 2) as u16,
                bits_per_sample: 16,
                cb_size: 0,
            };
            let mut handle: *mut c_void = ptr::null_mut();
            let code =
                unsafe { waveOutOpen(&mut handle, WAVE_MAPPER, &format, 0, 0, CALLBACK_NULL) };
            if code != 0 {
                return Err(BackendError::Open(code));
            }

            let mut buffers = Vec::with_capacity(BUFFER_COUNT);
            let mut headers = Vec::with_capacity(BUFFER_COUNT);
            for _ in 0..BUFFER_COUNT {
                let buffer = vec![0i16; SAMPLES_PER_BUFFER].into_boxed_slice();
                let size = (SAMPLES_PER_BUFFER * mem::size_of::<i16>()) as u32;
                headers.push(Box::new(WaveHdr {
                    data: buffer.as_ptr() as *mut u8,
                    buffer_length: size,
                    bytes_recorded: 0,
                    user: 0,
                    flags: 0,
                    loops: 0,
                    next: ptr::null_mut(),
                    reserved: 0,
                }));
                buffers.push(buffer);
            }

            let mut device = Self {
                handle,
                buffers,
                headers,
            };
            for index in 0..BUFFER_COUNT {
                unsafe {
                    let code = waveOutPrepareHeader(
                        device.handle,
                        &mut *device.headers[index],
                        mem::size_of::<WaveHdr>() as u32,
                    );
                    if code != 0 {
                        device.close();
                        return Err(BackendError::Prepare(code));
                    }
                }
            }
            // Три буфера тишины сразу занимают устройство.
            for index in 0..BUFFER_COUNT {
                device.write(index, None);
            }
            Ok(device)
        }

        fn write(&mut self, index: usize, data: Option<&[i16]>) {
            let target = &mut self.buffers[index];
            match data {
                Some(source) => {
                    let count = target.len().min(source.len());
                    target[..count].copy_from_slice(&source[..count]);
                    target[count..].fill(0);
                }
                None => target.fill(0),
            }
            unsafe {
                waveOutWrite(
                    self.handle,
                    &mut *self.headers[index],
                    mem::size_of::<WaveHdr>() as u32,
                );
            }
        }

        fn is_done(&self, index: usize) -> bool {
            unsafe { ptr::read_volatile(&self.headers[index].flags) & WHDR_DONE != 0 }
        }

        fn recycle(&mut self, index: usize) {
            unsafe {
                waveOutUnprepareHeader(
                    self.handle,
                    &mut *self.headers[index],
                    mem::size_of::<WaveHdr>() as u32,
                );
                self.headers[index].flags = 0;
                self.headers[index].bytes_recorded = 0;
                waveOutPrepareHeader(
                    self.handle,
                    &mut *self.headers[index],
                    mem::size_of::<WaveHdr>() as u32,
                );
            }
        }

        fn close(&mut self) {
            if self.handle.is_null() {
                return;
            }
            unsafe {
                waveOutReset(self.handle);
                for header in &mut self.headers {
                    if header.flags & WHDR_PREPARED != 0 {
                        waveOutUnprepareHeader(
                            self.handle,
                            &mut **header,
                            mem::size_of::<WaveHdr>() as u32,
                        );
                    }
                }
                waveOutClose(self.handle);
            }
            self.handle = ptr::null_mut();
        }
    }

    impl Drop for Device {
        fn drop(&mut self) {
            self.close();
        }
    }

    pub fn run(buffers: Receiver<Vec<i16>>, control: Receiver<Control>) {
        let mut device = match Device::open() {
            Ok(device) => device,
            Err(error) => {
                log::error!("audio output is unavailable: {error}");
                return;
            }
        };
        let mut paused = false;

        loop {
            while let Ok(command) = control.try_recv() {
                match command {
                    Control::Pause => {
                        paused = true;
                        unsafe {
                            waveOutReset(device.handle);
                        }
                    }
                    Control::Resume => paused = false,
                    Control::Stop => return,
                }
            }

            for index in 0..BUFFER_COUNT {
                if !device.is_done(index) {
                    continue;
                }
                device.recycle(index);
                if paused {
                    // На паузе очередь всё равно вычерпывается, иначе движок
                    // заблокируется на полном канале и не увидит Resume.
                    let _ = buffers.try_recv();
                    device.write(index, None);
                    continue;
                }
                match buffers.try_recv() {
                    Ok(buffer) => device.write(index, Some(&buffer)),
                    Err(TryRecvError::Empty) | Err(TryRecvError::Disconnected) => {
                        device.write(index, None)
                    }
                }
            }

            thread::sleep(Duration::from_millis(2));
        }
    }
}

#[cfg(not(windows))]
mod platform {
    use std::sync::mpsc::{Receiver, RecvTimeoutError};
    use std::thread;
    use std::time::Duration;

    use super::Control;

    /// Заглушка: принимает буферы с темпом 20 мс и ничего не выводит, чтобы
    /// crate собирался и работал без звукового устройства.
    pub fn run(buffers: Receiver<Vec<i16>>, control: Receiver<Control>) {
        loop {
            while let Ok(command) = control.try_recv() {
                if command == Control::Stop {
                    return;
                }
            }
            match buffers.recv_timeout(Duration::from_millis(50)) {
                Ok(_) => thread::sleep(Duration::from_millis(20)),
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => return,
            }
        }
    }
}
