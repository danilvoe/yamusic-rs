//! Офлайн-кэш скачанных треков.
//!
//! Файлы лежат в `~/.local/share/ru.lifeteo/yamusicrs/offline` в папках
//! «Исполнитель/Альбом» с номерами треков, как у апстрима. Поиск при
//! воспроизведении идёт по индексу `offline/index.json` (id → путь), поэтому
//! переименование файлов не ломает офлайн. Старые плоские файлы `<id>.<ext>`
//! продолжают находиться до повторного скачивания.
//! Каталог скрытый, права 0700, файлы 0600. При выходе из аккаунта каталог
//! переименовывается и удаляется в фоне; при удалении пакета APM стирает
//! данные приложения сам.

use crate::config::log;
use crate::save;
use crate::sys;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

const EXTENSIONS: [&str; 4] = ["flac", "mp3", "m4a", "aac"];

/// Кэш открыт только у вошедшего аккаунта: после выхода локальные файлы не
/// должны подхватываться даже случайно.
static OPEN: AtomicBool = AtomicBool::new(false);

/// Сериализует запись и очистку, чтобы скачивание не воскресило каталог
/// после выхода из аккаунта.
static LOCK: Mutex<()> = Mutex::new(());

/// `~/.local/share/ru.lifeteo/yamusicrs/offline`.
pub fn dir() -> PathBuf {
    sys::data_base().join("offline")
}

/// Убрать остатки прошлых очисток. Вызывать один раз при старте.
pub fn init() {
    let data = sys::data_base();
    let cache = sys::cache_base();
    let _ = std::thread::Builder::new().name("offline-init".into()).spawn(move || {
        clean_trash(&data, "offline.deleted-");
        clean_trash(&cache, "downloads.deleted-");
    });
}

/// Разрешить локальное воспроизведение после входа.
pub fn open() {
    OPEN.store(true, Ordering::SeqCst);
}

/// Запретить локальное воспроизведение, не удаляя файлы (истекла сессия).
pub fn close() {
    OPEN.store(false, Ordering::SeqCst);
}

/// Трек уже скачан: путь и формат для плеера.
pub fn lookup(id: &str) -> Option<(PathBuf, String)> {
    if !OPEN.load(Ordering::SeqCst) {
        return None;
    }
    let _guard = LOCK.lock().ok()?;
    let index = read_index();
    if let Some(rel) = index.get(id) {
        let path = dir().join(rel);
        if let Some(ext) = path.extension().and_then(|e| e.to_str()).map(str::to_ascii_uppercase) {
            if path.metadata().is_ok_and(|m| m.len() > 0) {
                return Some((path, ext));
            }
        }
    }
    // Кэш прежних версий: файл `<id>.<ext>` прямо в корне.
    let stem = file_stem(id)?;
    EXTENSIONS.iter().find_map(|ext| {
        let path = dir().join(format!("{stem}.{ext}"));
        path.metadata()
            .is_ok_and(|m| m.len() > 0)
            .then(|| (path, ext.to_ascii_uppercase()))
    })
}

/// Трек уже лежит в кэше.
pub fn has(id: &str) -> bool {
    lookup(id).is_some()
}

/// Относительный путь файла в кэше: «Исполнитель/Альбом/NN - Исполнитель - Название.ext».
pub fn relative(t: &crate::api::Track, ext: &str) -> PathBuf {
    // У выпусков подкастов `artists` пустой, а шоу лежит в `album_title`.
    let artist = if t.artists.trim().is_empty() {
        if t.album_title.trim().is_empty() { "Неизвестный исполнитель" } else { t.album_title.as_str() }
    } else {
        t.artists.as_str()
    };
    let album = if t.album_title.trim().is_empty() { "Без альбома" } else { t.album_title.as_str() };
    let name = if t.artists.trim().is_empty() { t.title.clone() } else { format!("{} - {}", t.artists, t.title) };
    let stem = match t.position {
        Some(n) => format!("{n:02} - {name}"),
        None => name,
    };
    let (folder, _) = save::list_dir(Some(artist), album);
    folder.join(format!("{}.{ext}", save::file_name_max(&stem, 120)))
}

/// Переложить готовый файл в кэш по относительному пути `relative`.
pub fn store(file: &Path, id: &str, relative: &Path) -> Result<PathBuf, String> {
    let _guard = LOCK.lock().map_err(|_| "офлайн-кэш заблокирован")?;
    if !OPEN.load(Ordering::SeqCst) {
        return Err("офлайн-кэш закрыт".into());
    }
    let root = dir();
    private_dir(&root).map_err(|e| format!("{}: {e}", root.display()))?;
    let dst = root.join(relative);
    if let Some(parent) = dst.parent() {
        private_dir(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
    }
    if std::fs::rename(file, &dst).is_err() {
        std::fs::copy(file, &dst).map_err(|e| format!("{}: {e}", dst.display()))?;
        let _ = std::fs::remove_file(file);
    }
    private_file(&dst).map_err(|e| format!("{}: {e}", dst.display()))?;

    let mut index = read_index();
    let rel = relative.to_string_lossy().to_string();
    if let Some(old) = index.insert(id.to_string(), rel) {
        let old = root.join(old);
        if old != dst {
            let _ = std::fs::remove_file(old);
        }
    }
    write_index(&index)?;
    // Старое качество и старое плоское имя того же трека больше не нужны.
    if let Some(stem) = file_stem(id) {
        for ext in EXTENSIONS {
            let legacy = root.join(format!("{stem}.{ext}"));
            if legacy != dst {
                let _ = std::fs::remove_file(legacy);
            }
        }
    }
    Ok(dst)
}

fn index_path() -> PathBuf {
    dir().join("index.json")
}

fn read_index() -> HashMap<String, String> {
    std::fs::read_to_string(index_path())
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_default()
}

fn write_index(index: &HashMap<String, String>) -> Result<(), String> {
    let path = index_path();
    let tmp = path.with_extension("json.part");
    let text = serde_json::to_string(index).map_err(|e| e.to_string())?;
    std::fs::write(&tmp, text).map_err(|e| format!("{}: {e}", tmp.display()))?;
    std::fs::rename(&tmp, &path).map_err(|e| format!("{}: {e}", path.display()))?;
    private_file(&path).map_err(|e| format!("{}: {e}", path.display()))
}

/// Удалить кэш при выходе из аккаунта. Каталог сначала переименовывается,
/// поэтому интерфейс не ждёт удаления сотен файлов.
pub fn clear() {
    let _guard = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    OPEN.store(false, Ordering::SeqCst);
    discard(dir(), "offline.deleted");
    discard(sys::cache_base().join("downloads"), "downloads.deleted");
}

fn discard(path: PathBuf, prefix: &str) {
    if !path.exists() {
        return;
    }
    let trash = path.with_file_name(format!("{prefix}-{}", stamp()));
    match std::fs::rename(&path, &trash) {
        Ok(()) => {
            log(format!("офлайн: удаляю {}", trash.display()));
            let _ = std::thread::Builder::new().name("offline-clean".into()).spawn(move || {
                if let Err(e) = std::fs::remove_dir_all(&trash) {
                    log(format!("офлайн: не удалось удалить {}: {e}", trash.display()));
                }
            });
        }
        Err(e) => {
            log(format!("офлайн: не удалось отложить удаление {}: {e}", path.display()));
            if let Err(e) = std::fs::remove_dir_all(&path) {
                log(format!("офлайн: не удалось удалить {}: {e}", path.display()));
            }
        }
    }
}

fn clean_trash(base: &Path, prefix: &str) {
    let Ok(entries) = std::fs::read_dir(base) else { return };
    for entry in entries.flatten() {
        let name = entry.file_name();
        if name.to_string_lossy().starts_with(prefix) {
            let _ = std::fs::remove_dir_all(entry.path());
        }
    }
}

fn file_stem(id: &str) -> Option<String> {
    let stem: String = id
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_'))
        .collect();
    (!stem.is_empty()).then_some(stem)
}

fn stamp() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0)
}

#[cfg(unix)]
fn private_dir(path: &Path) -> std::io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    std::fs::create_dir_all(path)?;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o700))
}

#[cfg(not(unix))]
fn private_dir(path: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(path)
}

#[cfg(unix)]
fn private_file(path: &Path) -> std::io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))
}

#[cfg(not(unix))]
fn private_file(_path: &Path) -> std::io::Result<()> {
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn id_is_sanitized() {
        assert_eq!(file_stem("12345"), Some("12345".into()));
        assert_eq!(file_stem("12/34:56"), Some("123456".into()));
        assert_eq!(file_stem("///"), None);
    }

    #[test]
    fn extensions_are_known() {
        assert!(EXTENSIONS.contains(&"flac"));
        assert!(EXTENSIONS.contains(&"mp3"));
    }

    #[test]
    fn store_lookup_and_clear() {
        let base = std::env::temp_dir().join(format!("yamusic-offline-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::env::set_var("XDG_DATA_HOME", &base);
        std::env::set_var("XDG_CACHE_HOME", base.join("cache"));
        open();
        let src = base.join("track.mp3");
        std::fs::create_dir_all(&base).unwrap();
        std::fs::write(&src, b"ID3test").unwrap();
        let dst = store(&src, "12345", Path::new("Исполнитель/Альбом/01 - Трек.mp3")).unwrap();
        assert!(dst.ends_with("Исполнитель/Альбом/01 - Трек.mp3"));
        assert_eq!(lookup("12345"), Some((dst, "MP3".into())));
        assert!(has("12345"));
        clear();
        assert!(!dir().exists());
        assert!(!has("12345"));
        let _ = std::fs::remove_dir_all(&base);
        std::env::remove_var("XDG_DATA_HOME");
        std::env::remove_var("XDG_CACHE_HOME");
    }
}
