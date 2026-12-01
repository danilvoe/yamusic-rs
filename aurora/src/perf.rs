//! Диагностика производительности на устройстве: время старта и память.
//!
//! Замеры пишутся строками «перф: …» в обычный `log.txt`. Если рядом с ним
//! лежит файл `perf`, приложение дополнительно включает встроенный счётчик
//! кадров Slint: тот печатает FPS в журнал песочницы (`journalctl`) и рисует
//! оверлей. Так можно померить плавность на реальном устройстве без сборки
//! отдельного бинарника.
//!
//! Частоту кадров через `set_rendering_notifier` на устройстве получить не
//! удалось: рендерер Skia/wgpu не присылает эти события, хотя сам считает
//! кадры. Поэтому используется штатный счётчик Slint.

use crate::config::{self, log};
use crate::sys;
use crate::App;
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// Как часто писать память, даже если экран не менялся.
const MEMORY_EVERY: Duration = Duration::from_secs(60);
/// Ниже этого RSS `malloc_trim` не нужен: возвращать системе нечего.
const TRIM_ABOVE_KB: u64 = 120 * 1024;

static T0: Mutex<Option<Instant>> = Mutex::new(None);
/// Последнее записанное состояние экрана и время записи.
static MEMORY: Mutex<Option<(u32, Instant)>> = Mutex::new(None);
/// Включён ли подробный режим (файл `perf`).
static VERBOSE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Возраст процесса от `exec` до вызова: загрузчик, картинки, статика.
/// На Linux `CLK_TCK` для aarch64 и x86_64 — 100.
fn process_age_ms() -> Option<u128> {
    let uptime: f64 = std::fs::read_to_string("/proc/uptime")
        .ok()?
        .split_whitespace()
        .next()?
        .parse()
        .ok()?;
    let stat = std::fs::read_to_string("/proc/self/stat").ok()?;
    // После «)» идут поля с 3-го: state, ppid, …; starttime — 22-е.
    let tail = stat.rsplit_once(')')?.1;
    let ticks: f64 = tail.split_whitespace().nth(19)?.parse().ok()?;
    let started = ticks / 100.0;
    Some(((uptime - started).max(0.0) * 1000.0) as u128)
}

/// RSS и PSS процесса в килобайтах.
fn meminfo() -> Option<(u64, u64)> {
    let status = std::fs::read_to_string("/proc/self/status").ok()?;
    let rss = status
        .lines()
        .find_map(|l| l.strip_prefix("VmRSS:"))?
        .split_whitespace()
        .next()?
        .parse()
        .ok()?;
    let pss = std::fs::read_to_string("/proc/self/smaps_rollup")
        .ok()
        .and_then(|s| {
            s.lines()
                .find_map(|l| l.strip_prefix("Pss:"))
                .and_then(|v| v.split_whitespace().next())
                .and_then(|v| v.parse().ok())
        })
        .unwrap_or(0);
    Some((rss, pss))
}

fn mb(kb: u64) -> u64 {
    kb / 1024
}

fn verbose() -> bool {
    VERBOSE.load(std::sync::atomic::Ordering::Relaxed)
}

/// Включить подробный режим, если рядом с `log.txt` лежит файл `perf`.
/// Вызывается до создания окна: счётчик кадров читает переменную при первом
/// кадре.
pub fn init() {
    let flag = config::dir().join("perf");
    if !flag.exists() {
        return;
    }
    VERBOSE.store(true, std::sync::atomic::Ordering::Relaxed);
    // `refresh_lazy` — считать только реально нарисованные кадры, не гнать
    // пустую перерисовку. `console` печатает FPS в журнал песочницы, `overlay`
    // рисует его поверх UI: так замер видно и на скриншоте.
    std::env::set_var("SLINT_DEBUG_PERFORMANCE", "refresh_lazy,console,overlay");
}

/// Начать замер: вызывается первой строкой `run()`.
pub fn start() {
    let now = Instant::now();
    *T0.lock().unwrap() = Some(now);
    let age = process_age_ms()
        .map(|ms| format!(", процесс уже {ms} мс"))
        .unwrap_or_default();
    // В подробном режиме дублируем в stderr: journalctl хранит время с точностью
    // до миллисекунд, по нему и считается старт.
    let line = format!("перф: старт{age}");
    if verbose() {
        eprintln!("{line}");
    }
    log(line);
}

fn since_start() -> u128 {
    T0.lock()
        .unwrap()
        .map(|t| t.elapsed().as_millis())
        .unwrap_or(0)
}

/// Отметка этапа запуска.
pub fn mark(what: &str) {
    let line = format!("перф: {what} через {} мс", since_start());
    if verbose() {
        eprintln!("{line}");
    }
    log(line);
}

/// Записать память: вызывается из общего тика 300 мс.
pub fn tick(ui: &App) {
    memory(ui);
}

/// Смена видимого экрана — повод записать память и вернуть системе освободившееся.
fn memory(ui: &App) {
    let key = (ui.get_tab().clamp(0, 3) as u32)
        | (u32::from(ui.get_player_open()) << 2)
        | (u32::from(ui.get_shelf_open()) << 3)
        | (u32::from(ui.get_artist_open()) << 4);
    let now = Instant::now();
    let mut slot = MEMORY.lock().unwrap();
    let changed = slot.as_ref().is_none_or(|(k, _)| *k != key);
    let due = slot.as_ref().is_none_or(|(_, at)| now.duration_since(*at) >= MEMORY_EVERY);
    if !changed && !due {
        return;
    }
    let before = meminfo();
    if before.is_some_and(|(rss, _)| rss > TRIM_ABOVE_KB) {
        // glibc держит освобождённые арены за процессом: возвращаем их системе.
        sys::trim_memory();
    }
    let after = meminfo();
    if let (Some((rss0, _)), Some((rss1, pss1))) = (before, after) {
        log(format!(
            "перф: память RSS {}→{} МБ (PSS {} МБ), вкладка={}, плеер={}, полка={}, артист={}",
            mb(rss0),
            mb(rss1),
            mb(pss1),
            ui.get_tab(),
            ui.get_player_open(),
            ui.get_shelf_open(),
            ui.get_artist_open()
        ));
    }
    *slot = Some((key, now));
}

#[cfg(test)]
mod tests {
    /// Возраст процесса читается из /proc и не падает в песочнице.
    #[test]
    fn process_age_is_readable() {
        if let Some(ms) = super::process_age_ms() {
            assert!(ms < 60 * 60 * 1000);
        }
    }

    /// RSS и PSS читаются; RSS не меньше PSS.
    #[test]
    fn memory_is_readable() {
        let (rss, pss) = super::meminfo().expect("память процесса");
        assert!(rss > 0);
        assert!(pss <= rss);
    }
}
