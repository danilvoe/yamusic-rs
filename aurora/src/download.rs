//! Скачивание треков в «Музыку» Авроры, с тегами и обложкой, как на десктопе.
//!
//! Файлы ложатся в `~/Music/Яндекс Музыка`, а если задано название списка — в
//! подпапку с этим названием. Загрузка идёт в отдельном потоке: интерфейс
//! обновляется через глобал `Downloads`, одновременно разрешено только одно
//! скачивание.

use crate::api::{self, Api, Track};
use crate::config::log;
use crate::save::{file_name_max, save_track, saved_already};
use crate::sys;
use slint::ComponentHandle;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

/// Идёт ли скачивание прямо сейчас.
static BUSY: AtomicBool = AtomicBool::new(false);

/// `folder` пустой — файлы ложатся прямо в «Музыка/Яндекс Музыка».
pub fn start(ui: slint::Weak<crate::App>, api: Arc<Api>, folder: String, tracks: Vec<Track>) {
    if tracks.is_empty() {
        return;
    }
    if !sys::storage_permission() {
        show_on_ui(&ui, |ui| {
            crate::show_toast(ui, "Разрешите доступ к файлам и попробуйте ещё раз")
        });
        return;
    }
    let Some(music) = sys::music_dir() else {
        show_on_ui(&ui, |ui| crate::show_toast(ui, "Не нашлась папка «Музыка»"));
        return;
    };
    if BUSY.swap(true, Ordering::SeqCst) {
        show_on_ui(&ui, |ui| crate::show_toast(ui, "Скачивание уже идёт"));
        return;
    }
    let dir = target_dir(&music, &folder);
    // Lossless качаем, когда в настройках выбрано «Превосходное».
    let flac = api::QUALITY.load(Ordering::Relaxed) == 0;
    let total = tracks.len();
    set_progress(&ui, true, &format!("Скачиваем {total}"));
    let worker_ui = ui.clone();
    let spawned = std::thread::Builder::new()
        .name("download".into())
        .spawn(move || {
            // Сначала качаем в кэш, а в «Музыку» переносим готовый файл: обрыв
            // оставит лишь `.part`, который перезапишет следующая попытка.
            let tmp = sys::cache_base().join("downloads");
            let stop = AtomicBool::new(false);
            let (mut ok, mut failed) = (0, 0);
            for t in &tracks {
                if saved_already(&dir, t) {
                    ok += 1;
                } else {
                    match save_track(&api, &tmp, t, flac, &stop)
                        .and_then(|file| move_to(&file, &dir))
                    {
                        Ok(path) => {
                            sys::scan_file(&path);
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
            BUSY.store(false, Ordering::SeqCst);
            let text = if ok == 0 {
                "Не удалось скачать трек".to_string()
            } else {
                progress_text(ok, total)
            };
            finish_ui(&worker_ui, &text);
        });
    if spawned.is_err() {
        BUSY.store(false, Ordering::SeqCst);
        show_on_ui(&ui, |ui| {
            ui.global::<crate::Downloads>().set_busy(false);
            crate::show_toast(ui, "Не удалось начать скачивание");
        });
    }
}

/// Идёт ли скачивание: UI может не запускать второе.
#[allow(dead_code)] // Пригодится экрану загрузок, пока вызывающий код не подключён.
pub fn busy() -> bool {
    BUSY.load(Ordering::SeqCst)
}

/// Куда складывать файлы: «Музыка/Яндекс Музыка» и, если задано, подпапка списка.
fn target_dir(music: &Path, folder: &str) -> PathBuf {
    let base = music.join("Яндекс Музыка");
    if folder.is_empty() {
        base
    } else {
        base.join(file_name_max(folder, 100))
    }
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

/// Завершить скачивание: снять флаг и показать итог тостом.
fn finish_ui(ui: &slint::Weak<crate::App>, text: &str) {
    let ui = ui.clone();
    let text = text.to_string();
    let _ = slint::invoke_from_event_loop(move || {
        let Some(ui) = ui.upgrade() else { return };
        ui.global::<crate::Downloads>().set_busy(false);
        ui.global::<crate::Downloads>()
            .set_status(text.as_str().into());
        crate::show_toast(&ui, &text);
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

/// Перенести готовый трек из кэша в «Музыку»; разные файловые системы
/// обрабатываем копированием.
fn move_to(file: &Path, dir: &Path) -> Result<PathBuf, String> {
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let dst = dir.join(file.file_name().ok_or("пустое имя файла")?);
    if std::fs::rename(file, &dst).is_err() {
        std::fs::copy(file, &dst).map_err(|e| e.to_string())?;
        let _ = std::fs::remove_file(file);
    }
    Ok(dst)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_folder_goes_to_base() {
        assert_eq!(
            target_dir(Path::new("/home/u/Music"), ""),
            PathBuf::from("/home/u/Music/Яндекс Музыка")
        );
    }

    #[test]
    fn folder_becomes_subdirectory() {
        assert_eq!(
            target_dir(Path::new("/m"), "Дорога домой"),
            PathBuf::from("/m/Яндекс Музыка/Дорога домой")
        );
    }

    #[test]
    fn folder_is_sanitized() {
        assert_eq!(
            target_dir(Path::new("/m"), "a/b:c"),
            PathBuf::from("/m/Яндекс Музыка/a_b_c")
        );
    }

    #[test]
    fn long_folder_is_clamped() {
        let name = "я".repeat(150);
        let dir = target_dir(Path::new("/m"), &name);
        let sub = dir.file_name().unwrap().to_string_lossy();
        assert_eq!(sub.chars().count(), 100);
    }

    #[test]
    fn progress_text_counts() {
        assert_eq!(progress_text(3, 10), "Скачано 3 из 10");
    }
}
