//! Звуковой выход Авроры: PulseAudio напрямую через `libpulse-simple`.
//!
//! В образе Авроры нет `libasound_module_pcm_pulse.so`, поэтому ALSA (а значит
//! и cpal) не видит PulseAudio-устройства. Плагин не нужен: `libpulse-simple`
//! есть и на устройстве, и в эмуляторе. Библиотека загружается через dlopen —
//! так сборка не требует заголовков и `-dev`-симлинков, а `cargo check`/`clippy`
//! работают на хосте без Aurora SDK.
//!
//! Ядро (`yamusic-core`) оставляет cpal по умолчанию и принимает платформенный
//! транспорт: микшер остаётся rodio, меняется только способ доставки звука.

use crate::config::log;
use libloading::Library;
use rodio::dynamic_mixer::{self, DynamicMixer, DynamicMixerController};
use rodio::Sink;
use std::ffi::CString;
use std::os::raw::{c_char, c_int, c_void};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread::{self, JoinHandle};
use yamusic_core::audio::output::{Output, Transport};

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

/// Транспорт PulseAudio для общего плеера.
struct PulseTransport {
    mixer: Arc<DynamicMixerController<f32>>,
    sample_rate: u32,
    broken: Arc<AtomicBool>,
    stop: Arc<AtomicBool>,
    worker: Option<JoinHandle<()>>,
}

impl Transport for PulseTransport {
    fn sample_rate(&self) -> u32 {
        self.sample_rate
    }

    fn sink(&self) -> Sink {
        let (sink, queue) = Sink::new_idle();
        self.mixer.add(queue);
        sink
    }

    fn broken(&self) -> bool {
        self.broken.load(Ordering::Relaxed)
    }
}

impl Drop for PulseTransport {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

/// Открыть выход по умолчанию. Вызывается из `tone.rs` и при регистрации
/// платформенного транспорта в `run()`.
pub fn open_default() -> Result<Output, rodio::StreamError> {
    open()
}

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
    Ok(Output::from_transport(Box::new(PulseTransport {
        mixer,
        sample_rate: SAMPLE_RATE,
        broken,
        stop,
        worker: Some(worker),
    })))
}

/// Перевод f32 в i16 с той же кривой выше −1 дБ, что в общем ядре (#305):
/// выброс синхронизации не упирается в край шкалы, а закругляется к нему.
fn hold_peak(sample: f32) -> f32 {
    const KNEE: f32 = 0.8912509;
    let magnitude = sample.abs();
    if magnitude <= KNEE {
        return sample;
    }
    let rise = (1.0 - KNEE) * ((magnitude - KNEE) / (1.0 - KNEE)).tanh();
    (KNEE + rise).copysign(sample)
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
            *sample = (hold_peak(mixer.next().unwrap_or(0.0)) * i16::MAX as f32) as i16;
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
    // pa_sample_spec: int format; uint32_t rate; u8 channels.
    assert_eq!(std::mem::size_of::<SampleSpec>(), 12);
    assert_eq!(std::mem::align_of::<SampleSpec>(), 4);
}
