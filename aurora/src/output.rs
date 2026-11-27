//! Звуковой выход Авроры: PulseAudio напрямую через `libpulse-simple`.
//!
//! В образе Авроры нет `libasound_module_pcm_pulse.so`, поэтому ALSA (а значит
//! и cpal) не видит PulseAudio-устройства. Плагин не нужен: `libpulse-simple`
//! есть и на устройстве, и в эмуляторе. Библиотека загружается через dlopen —
//! так сборка не требует заголовков и `-dev`-симлинков, а `cargo check`/`clippy`
//! работают на хосте без Aurora SDK.
//!
//! API совпадает с общим `src/output.rs`: плееру нужны `open_default`, `sink`,
//! `sample_rate` и `broken`. Микшер остаётся rodio, меняется только транспорт.

use crate::config::log;
use libloading::Library;
use rodio::dynamic_mixer::{self, DynamicMixer, DynamicMixerController};
use rodio::Sink;
use std::ffi::CString;
use std::os::raw::{c_char, c_int, c_void};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread::{self, JoinHandle};

pub const NO_OUTPUT: &str = "Не открылся звуковой выход PulseAudio";

/// `pa_stream_direction_t`: playback.
const PA_STREAM_PLAYBACK: c_int = 1;
/// `pa_sample_format_t`: signed 16-bit little-endian.
const PA_SAMPLE_S16LE: c_int = 3;
const SAMPLE_RATE: u32 = 48_000;
const CHANNELS: u16 = 2;
/// 20 мс: поток не просыпается на каждый сэмпл, а задержка на слух незаметна.
const FRAMES: usize = 960;

#[repr(C)]
struct SampleSpec {
    format: c_int,
    rate: u32,
    channels: u8,
}

type SimpleNew = unsafe extern "C" fn(
    *const c_char,
    *const c_char,
    c_int,
    *const c_char,
    *const c_char,
    *const SampleSpec,
    *const c_void,
    *const c_void,
    *mut c_int,
) -> *mut c_void;
type SimpleWrite = unsafe extern "C" fn(*mut c_void, *const c_void, usize, *mut c_int) -> c_int;
type SimpleDrain = unsafe extern "C" fn(*mut c_void, *mut c_int) -> c_int;
type SimpleFree = unsafe extern "C" fn(*mut c_void);

/// Загруженная `libpulse-simple`. Держим `Library` живой, пока живы символы.
struct Pulse {
    _lib: Library,
    new: SimpleNew,
    write: SimpleWrite,
    drain: SimpleDrain,
    free: SimpleFree,
}

impl Pulse {
    fn load() -> Result<Pulse, libloading::Error> {
        unsafe {
            let lib = Library::new("libpulse-simple.so.0")?;
            let new = *lib.get::<SimpleNew>(b"pa_simple_new\0")?;
            let write = *lib.get::<SimpleWrite>(b"pa_simple_write\0")?;
            let drain = *lib.get::<SimpleDrain>(b"pa_simple_drain\0")?;
            let free = *lib.get::<SimpleFree>(b"pa_simple_free\0")?;
            Ok(Pulse { _lib: lib, new, write, drain, free })
        }
    }
}

pub struct Output {
    mixer: Arc<DynamicMixerController<f32>>,
    sample_rate: u32,
    broken: Arc<AtomicBool>,
    stop: Arc<AtomicBool>,
    worker: Option<JoinHandle<()>>,
}

/// Открыть выход по умолчанию. Общий `player.rs` зовёт именно эту функцию.
pub fn open_default() -> Result<Output, rodio::StreamError> {
    Output::open()
}

impl Output {
    /// Открыть поток на сервере PulseAudio по умолчанию.
    pub fn open() -> Result<Output, rodio::StreamError> {
        let pulse = match Pulse::load() {
            Ok(pulse) => pulse,
            Err(e) => {
                log(format!("аудиовыход: libpulse-simple: {e}"));
                return Err(rodio::StreamError::NoDevice);
            }
        };
        let (mixer, out) = dynamic_mixer::mixer::<f32>(CHANNELS, SAMPLE_RATE);
        let broken = Arc::new(AtomicBool::new(false));
        let stop = Arc::new(AtomicBool::new(false));
        let worker = {
            let (broken, stop) = (broken.clone(), stop.clone());
            thread::Builder::new()
                .name("pulse".into())
                .spawn(move || run(pulse, out, broken, stop))
                .map_err(|e| {
                    log(format!("аудиовыход: поток PulseAudio: {e}"));
                    rodio::StreamError::NoDevice
                })?
        };
        Ok(Output { mixer, sample_rate: SAMPLE_RATE, broken, stop, worker: Some(worker) })
    }

    pub fn sample_rate(&self) -> u32 {
        self.sample_rate
    }

    /// Новый Sink на этом выходе.
    pub fn sink(&self) -> Sink {
        let (sink, queue) = Sink::new_idle();
        self.mixer.add(queue);
        sink
    }

    /// Поток сообщил об ошибке и больше не надёжен.
    pub fn broken(&self) -> bool {
        self.broken.load(Ordering::Relaxed)
    }
}

impl Drop for Output {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

/// Писать микшер в PulseAudio, пока выход не закроют или поток не сломается.
fn run(pulse: Pulse, mut mixer: DynamicMixer<f32>, broken: Arc<AtomicBool>, stop: Arc<AtomicBool>) {
    let name = CString::new(env!("APP_NAME")).unwrap_or_default();
    let stream = CString::new("music").unwrap_or_default();
    let spec = SampleSpec { format: PA_SAMPLE_S16LE, rate: SAMPLE_RATE, channels: CHANNELS as u8 };
    let mut error = 0;
    let simple = unsafe {
        (pulse.new)(
            std::ptr::null(),
            name.as_ptr(),
            PA_STREAM_PLAYBACK,
            std::ptr::null(),
            stream.as_ptr(),
            &spec,
            std::ptr::null(),
            std::ptr::null(),
            &mut error,
        )
    };
    if simple.is_null() {
        log(format!("аудиовыход: pa_simple_new: ошибка {error}"));
        broken.store(true, Ordering::Relaxed);
        return;
    }

    let mut buf = vec![0i16; FRAMES * CHANNELS as usize];
    while !stop.load(Ordering::Relaxed) {
        for sample in buf.iter_mut() {
            *sample = (mixer.next().unwrap_or(0.0).clamp(-1.0, 1.0) * i16::MAX as f32) as i16;
        }
        let written = unsafe {
            (pulse.write)(simple, buf.as_ptr() as *const c_void, std::mem::size_of_val(&buf[..]), &mut error)
        };
        if written < 0 {
            log(format!("аудиовыход: pa_simple_write: ошибка {error}"));
            broken.store(true, Ordering::Relaxed);
            break;
        }
    }
    unsafe {
        (pulse.drain)(simple, &mut error);
        (pulse.free)(simple);
    }
}

#[cfg(test)]
#[test]
fn sample_spec_layout_matches_libpulse() {
    // pa_sample_spec: int format; uint32_t rate; uint8_t channels.
    assert_eq!(std::mem::size_of::<SampleSpec>(), 12);
    assert_eq!(std::mem::align_of::<SampleSpec>(), 4);
}
