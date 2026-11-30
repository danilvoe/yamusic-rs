//! Офлайн-кэш скачанных треков.
//!
//! Файлы лежат в `~/.local/share/ru.lifeteo/yamusicrs/offline` без подпапок:
//! имя — id трека, поэтому поиск при воспроизведении не зависит от названий.
//! Каталог скрытый, права 0700, файлы 0600. При выходе из аккаунта каталог
//! переименовывается и удаляется в фоне; при удалении пакета APM стирает
//! данные приложения сам.

use crate::config::log;
use crate::sys;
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

/// Переложить готовый файл в кэш. `file` обычно лежит во временном каталоге.
pub fn store(file: &Path, id: &str) -> Result<PathBuf, String> {
    let _guard = LOCK.lock().map_err(|_| "офлайн-кэш заблокирован")?;
    if !OPEN.load(Ordering::SeqCst) {
        return Err("офлайн-кэш закрыт".into());
    }
    let dir = dir();
    private_dir(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let stem = file_stem(id).ok_or("пустой id трека")?;
    let ext = file
        .extension()
        .and_then(|e| e.to_str())
        .filter(|e| EXTENSIONS.contains(e))
        .unwrap_or("mp3");
    let dst = dir.join(format!("{stem}.{ext}"));
    if std::fs::rename(file, &dst).is_err() {
        std::fs::copy(file, &dst).map_err(|e| format!("{}: {e}", dst.display()))?;
        let _ = std::fs::remove_file(file);
    }
    private_file(&dst).map_err(|e| format!("{}: {e}", dst.display()))?;
    // Старое качество того же трека больше не нужно.
    for old in EXTENSIONS.iter().filter(|e| **e != ext) {
        let _ = std::fs::remove_file(dir.join(format!("{stem}.{old}")));
    }
    Ok(dst)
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
        let dst = store(&src, "12345").unwrap();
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
