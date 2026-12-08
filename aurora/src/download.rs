//! Скачивание треков в скрытый офлайн-кэш приложения.
//!
//! Файлы ложатся в `~/.local/share/ru.lifeteo/yamusicrs/offline`, имя — id
//! трека. Плеер берёт их оттуда через `player::set_local_track`, а при выходе
//! из аккаунта каталог удаляется. Загрузка идёт в отдельном потоке: интерфейс
//! обновляется через глобал `Downloads`, одновременно разрешено только одно
//! скачивание.

use crate::api::{self, Api, Track};
use crate::config::log;
use crate::offline;
use crate::save::{save_track, Naming};
use crate::sys;
use slint::ComponentHandle;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

/// Идёт ли скачивание прямо сейчас.
static BUSY: AtomicBool = AtomicBool::new(false);
/// Просьба остановиться: выход из аккаунта или повторный запуск.
static STOP: AtomicBool = AtomicBool::new(false);
/// id трека, который качается прямо сейчас: по нему UI показывает прогресс.
static CURRENT: Mutex<Option<String>> = Mutex::new(None);

/// Качается ли сейчас именно этот трек.
pub fn is_downloading(id: &str) -> bool {
    if !BUSY.load(Ordering::SeqCst) {
        return false;
    }
    CURRENT
        .lock()
        .map(|slot| slot.as_deref() == Some(id))
        .unwrap_or(false)
}

/// Запомнить трек в работе; `None` — скачивание закончилось.
fn set_current(id: Option<&str>) {
    if let Ok(mut slot) = CURRENT.lock() {
        *slot = id.map(str::to_string);
    }
}

pub fn start(ui: slint::Weak<crate::App>, api: Arc<Api>, tracks: Vec<Track>) {
    if tracks.is_empty() {
        return;
    }
    if BUSY.swap(true, Ordering::SeqCst) {
        show_on_ui(&ui, |ui| crate::show_toast(ui, "Скачивание уже идёт"));
        return;
    }
    STOP.store(false, Ordering::SeqCst);
    // Lossless качаем, когда в настройках выбрано «Превосходное».
    let flac = api::QUALITY.load(Ordering::Relaxed) == 0;
    let total = tracks.len();
    // Первый трек считаем текущим сразу: кнопка «⇩» не мигает, пока поток
    // загрузки только стартует.
    set_current(tracks.first().map(|t| t.id.as_str()));
    set_progress(&ui, true, &format!("Скачиваем {total}"));
    let worker_ui = ui.clone();
    let spawned = std::thread::Builder::new()
        .name("download".into())
        .spawn(move || {
            // Сначала качаем в кэш: обрыв оставит лишь `.part`, который
            // перезапишет следующая попытка. В офлайн-кэш переносим готовый
            // файл, чтобы там не было недокачанных треков.
            let tmp = sys::cache_base().join("downloads");
            let (mut ok, mut failed) = (0, 0);
            for t in &tracks {
                if STOP.load(Ordering::SeqCst) {
                    break;
                }
                if offline::has(&t.id) {
                    offline::remember(t);
                    ok += 1;
                } else {
                    set_current(Some(&t.id));
                    let vendor = concat!("yamusic-rs ", env!("CARGO_PKG_VERSION"));
                    match save_track(&api, &tmp, t, Naming::Plain, flac, vendor, &STOP).and_then(|file| {
                        let ext = file.extension().and_then(|e| e.to_str()).unwrap_or("mp3");
                        offline::store(&file, t, &offline::relative(t, ext))
                    }) {
                        Ok(path) => {
                            log(format!("скачивание: «{}» → {}", t.title, path.display()));
                            ok += 1;
                        }
                        Err(e) => {
                            failed += 1;
                            log(format!("скачивание {}: {e}", t.id));
                        }
                    }
                }
                set_progress(&worker_ui, true, &progress_text(ok + failed, total));
            }
            set_current(None);
            BUSY.store(false, Ordering::SeqCst);
            let cancelled = STOP.load(Ordering::SeqCst);
            if cancelled {
                // Выход из аккаунта: не оставляем даже временные `.part`.
                let _ = std::fs::remove_dir_all(&tmp);
            }
            let text = if cancelled {
                "Скачивание отменено".to_string()
            } else if ok == 0 {
                "Не удалось скачать трек".to_string()
            } else {
                progress_text(ok, total)
            };
            finish_ui(&worker_ui, &text, !cancelled);
        });
    if spawned.is_err() {
        set_current(None);
        BUSY.store(false, Ordering::SeqCst);
        show_on_ui(&ui, |ui| {
            ui.global::<crate::Downloads>().set_busy(false);
            crate::show_toast(ui, "Не удалось начать скачивание");
        });
    }
}

/// Остановить текущее скачивание. Вызывается при выходе из аккаунта.
pub fn cancel() {
    STOP.store(true, Ordering::SeqCst);
}

/// Идёт ли скачивание: UI может не запускать второе.
#[allow(dead_code)] // Пригодится экрану загрузок, пока вызывающий код не подключён.
pub fn busy() -> bool {
    BUSY.load(Ordering::SeqCst)
}

/// Строка прогресса: сколько треков уже обработано из всего списка.
fn progress_text(done: usize, total: usize) -> String {
    format!("Скачано {done} из {total}")
}

/// Обновить `Downloads` на UI-потоке. Если интерфейс уже закрыт — молча выходим.
fn set_progress(ui: &slint::Weak<crate::App>, busy: bool, status: &str) {
    let ui = ui.clone();
    let status = status.to_string();
    let _ = slint::invoke_from_event_loop(move || {
        let Some(ui) = ui.upgrade() else { return };
        ui.global::<crate::Downloads>().set_busy(busy);
        ui.global::<crate::Downloads>()
            .set_status(status.as_str().into());
    });
}

/// Завершить скачивание: снять флаг и, если не отменяли, показать итог тостом.
fn finish_ui(ui: &slint::Weak<crate::App>, text: &str, toast: bool) {
    let ui = ui.clone();
    let text = text.to_string();
    let _ = slint::invoke_from_event_loop(move || {
        let Some(ui) = ui.upgrade() else { return };
        ui.global::<crate::Downloads>().set_busy(false);
        ui.global::<crate::Downloads>()
            .set_status(text.as_str().into());
        if toast {
            crate::show_toast(&ui, &text);
        }
    });
}

/// Выполнить действие с интерфейсом на UI-потоке.
fn show_on_ui<F: FnOnce(&crate::App) + Send + 'static>(ui: &slint::Weak<crate::App>, f: F) {
    let ui = ui.clone();
    let _ = slint::invoke_from_event_loop(move || {
        if let Some(ui) = ui.upgrade() {
            f(&ui);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn progress_text_counts() {
        assert_eq!(progress_text(3, 10), "Скачано 3 из 10");
    }
}
