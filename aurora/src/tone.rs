//! Тестовое воспроизведение длинного MP3 с публичного URL.
//!
//! Нужно, чтобы проверить паузу на звонок: двухсекундный тон не доживал до
//! входящего вызова. Трек идёт через тот же `audioresource`, что и обычный
//! плеер (см. `media::set_manual_playing`), поэтому звонок ставит его на паузу,
//! а после звонка — продолжает.
//!
//! Трек повторяется, пока кнопку не нажмут ещё раз (но не дольше 10 минут).
//! Заодно проверяются HTTPS/rustls и декодирование MP3 на устройстве.

use crate::config::log;
use crate::media;
use crate::output;
use rodio::Source as _;
use std::io::Cursor;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

/// SoundHelix Song 1, CC BY 4.0 — стабильный публичный пример MP3.
const URL: &str = "https://www.soundhelix.com/examples/mp3/SoundHelix-Song-1.mp3";
/// Один круг: хватает, чтобы позвонить, и не надоедает.
const PLAY: Duration = Duration::from_secs(120);
/// Предохранитель, если кнопку забудут нажать ещё раз.
const LIMIT: Duration = Duration::from_secs(600);
const MAX_BYTES: u64 = 30 * 1024 * 1024;

/// Скачанный файл держим в памяти: повторный тест не тянет 9 МБ заново.
static MP3: OnceLock<Vec<u8>> = OnceLock::new();
static BUSY: AtomicBool = AtomicBool::new(false);
static STOP: AtomicBool = AtomicBool::new(false);

/// Первое нажатие запускает тест, повторное — останавливает.
pub fn start() {
    if BUSY.swap(true, Ordering::SeqCst) {
        STOP.store(true, Ordering::SeqCst);
        log("тест: останавливаю");
        return;
    }
    STOP.store(false, Ordering::SeqCst);
    if std::thread::Builder::new()
        .name("mp3-test".into())
        .spawn(run)
        .is_err()
    {
        BUSY.store(false, Ordering::SeqCst);
        log("тест: не удалось запустить поток");
    }
}

fn run() {
    match play() {
        Ok(()) => log("тест: остановлен"),
        Err(err) => log(format!("тест: {err}")),
    }
    media::set_manual_playing(false);
    media::set_manual_callback(None);
    BUSY.store(false, Ordering::SeqCst);
}

fn play() -> Result<(), String> {
    let data = mp3()?;
    let out = output::open_default().map_err(|e| format!("звуковой выход: {e}"))?;
    let sink = Arc::new(out.sink());

    // Пока играет ручной тест, платформенный поток держит аудиоресурс и
    // вызывает этот колбэк при звонке.
    let callback_sink = sink.clone();
    media::set_manual_callback(Some(Arc::new(move |available| {
        if available {
            callback_sink.play();
            log("тест: аудио-ресурс получен — продолжаю");
        } else {
            callback_sink.pause();
            log("тест: аудио-ресурс забран (звонок) — пауза");
        }
    })));
    media::set_manual_playing(true);
    log("тест: звонок должен поставить MP3 на паузу");
    log("тест: нажмите кнопку ещё раз, чтобы остановить");

    let deadline = Instant::now() + LIMIT;
    while !STOP.load(Ordering::SeqCst) && Instant::now() < deadline {
        let source = rodio::Decoder::new(Cursor::new(data))
            .map_err(|e| format!("MP3: {e}"))?
            .take_duration(PLAY);
        sink.append(source);
        sink.play();
        log("тест: MP3 играет (SoundHelix, CC BY 4.0)");
        while !STOP.load(Ordering::SeqCst) && !sink.empty() {
            std::thread::sleep(Duration::from_millis(200));
        }
    }
    sink.stop();
    Ok(())
}

fn mp3() -> Result<&'static [u8], String> {
    if let Some(data) = MP3.get() {
        return Ok(data);
    }
    log("тест: скачиваю MP3");
    let client = reqwest::blocking::Client::builder()
        .timeout(Duration::from_secs(90))
        .build()
        .map_err(|e| format!("HTTP-клиент: {e}"))?;
    let resp = client
        .get(URL)
        .send()
        .map_err(|e| format!("сеть: {e}"))?
        .error_for_status()
        .map_err(|e| format!("HTTP: {e}"))?;
    if let Some(len) = resp.content_length() {
        if len > MAX_BYTES {
            return Err(format!("файл слишком большой: {len} байт"));
        }
    }
    let data = resp.bytes().map_err(|e| format!("загрузка: {e}"))?;
    log(format!("тест: скачано {} КБ", data.len() / 1024));
    Ok(MP3.get_or_init(|| data.to_vec()))
}
