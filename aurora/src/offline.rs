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

use crate::api::Track;
use crate::config::log;
use crate::save;
use crate::sys;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

const EXTENSIONS: [&str; 4] = ["flac", "mp3", "m4a", "aac"];

/// Метаданные скачанного трека. Нужны, чтобы показать список и собрать
/// `Track` без сети: в `index.json` лежит только путь.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct SavedTrack {
    pub id: String,
    pub title: String,
    pub version: String,
    pub artists: String,
    pub artist_id: String,
    pub album: String,
    pub album_id: Option<String>,
    pub duration_ms: u64,
    pub position: Option<u32>,
    pub year: Option<u32>,
    pub cover: Option<String>,
    pub explicit: bool,
    pub kind: String,
    pub remember_position: bool,
    pub stream_progress: Option<f32>,
}

impl SavedTrack {
    fn from_track(t: &Track) -> SavedTrack {
        SavedTrack {
            id: t.id.clone(),
            title: t.title.clone(),
            version: t.version.clone(),
            artists: t.artists.clone(),
            artist_id: t.artist_list.first().map(|a| a.id.clone()).unwrap_or_default(),
            album: t.album_title.clone(),
            album_id: t.album_id.clone(),
            duration_ms: t.duration_ms,
            position: t.position,
            year: t.year,
            cover: t.cover.clone(),
            explicit: t.explicit,
            kind: t.kind.clone(),
            remember_position: t.remember_position,
            stream_progress: t.stream_progress,
        }
    }

    /// Собрать трек для очереди плеера. `parse_track` заполняет служебные
    /// поля, которые нельзя задать снаружи ядра.
    pub fn to_track(&self) -> Option<Track> {
        let artists = if self.artists.is_empty() {
            serde_json::json!([])
        } else {
            serde_json::json!([{ "id": self.artist_id, "name": self.artists }])
        };
        let albums = if self.album.is_empty() && self.album_id.is_none() {
            serde_json::json!([])
        } else {
            serde_json::json!([{
                "id": self.album_id,
                "title": self.album,
                "year": self.year,
                "trackPosition": { "index": self.position },
            }])
        };
        let v = serde_json::json!({
            "id": self.id,
            "title": self.title,
            "version": self.version,
            "artists": artists,
            "albums": albums,
            "durationMs": self.duration_ms,
            "coverUri": self.cover,
            "contentWarning": if self.explicit { "explicit" } else { "" },
            "type": self.kind,
            "rememberPosition": self.remember_position,
            "streamProgress": { "endPositionSec": self.stream_progress },
        });
        crate::api::parse_track(&v)
    }
}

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
pub fn store(file: &Path, track: &Track, relative: &Path) -> Result<PathBuf, String> {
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
    if let Some(old) = index.insert(track.id.clone(), rel) {
        let old = root.join(old);
        if old != dst {
            let _ = std::fs::remove_file(old);
        }
    }
    write_index(&index)?;
    // Метаданные пишем отдельно: без них трек всё равно играет, но список
    // скачанного покажет только имя файла.
    let mut meta = read_meta();
    meta.insert(track.id.clone(), SavedTrack::from_track(track));
    if let Err(e) = write_meta(&meta) {
        log(format!("офлайн: метаданные {}: {e}", track.id));
    }
    // Старое качество и старое плоское имя того же трека больше не нужны.
    if let Some(stem) = file_stem(&track.id) {
        for ext in EXTENSIONS {
            let legacy = root.join(format!("{stem}.{ext}"));
            if legacy != dst {
                let _ = std::fs::remove_file(legacy);
            }
        }
    }
    Ok(dst)
}

/// Дописать метаданные для уже лежащего в кэше трека (старые загрузки).
pub fn remember(track: &Track) {
    let Ok(_guard) = LOCK.lock() else { return };
    if !OPEN.load(Ordering::SeqCst) {
        return;
    }
    let mut meta = read_meta();
    meta.insert(track.id.clone(), SavedTrack::from_track(track));
    if let Err(e) = write_meta(&meta) {
        log(format!("офлайн: метаданные {}: {e}", track.id));
    }
}

/// Список скачанных треков для экрана «Скачанное». Старые файлы без
/// метаданных показываются по имени папки и файла.
pub fn catalog() -> Vec<SavedTrack> {
    let Ok(_guard) = LOCK.lock() else { return Vec::new() };
    let root = dir();
    let index = read_index();
    let meta = read_meta();
    let mut seen = HashSet::new();
    let mut tracks = Vec::new();

    for (id, rel) in &index {
        let path = root.join(rel);
        if !path.metadata().is_ok_and(|m| m.len() > 0) {
            continue;
        }
        seen.insert(id.clone());
        let mut item = meta.get(id).cloned().unwrap_or_else(|| derive(id, rel));
        item.id = id.clone();
        tracks.push(item);
    }

    // Старые плоские файлы `<id>.<ext>` в корне кэша.
    if let Ok(entries) = std::fs::read_dir(&root) {
        for entry in entries.flatten() {
            let path = entry.path();
            if !path.is_file() {
                continue;
            }
            let Some(ext) = path.extension().and_then(|e| e.to_str()) else { continue };
            if !EXTENSIONS.iter().any(|e| e.eq_ignore_ascii_case(ext)) {
                continue;
            }
            let Some(stem) = path.file_stem().and_then(|s| s.to_str()) else { continue };
            if !seen.insert(stem.to_string()) {
                continue;
            }
            let mut item = meta.get(stem).cloned().unwrap_or_else(|| derive(stem, stem));
            item.id = stem.to_string();
            tracks.push(item);
        }
    }

    tracks.sort_by(|a, b| {
        a.artists
            .to_lowercase()
            .cmp(&b.artists.to_lowercase())
            .then_with(|| a.album.to_lowercase().cmp(&b.album.to_lowercase()))
            .then_with(|| a.position.cmp(&b.position))
            .then_with(|| a.title.to_lowercase().cmp(&b.title.to_lowercase()))
    });
    tracks
}

/// Имя трека из старого относительного пути: «Исполнитель/Альбом/NN - …».
fn derive(id: &str, rel: &str) -> SavedTrack {
    let path = Path::new(rel);
    let parts: Vec<&str> = path.components().filter_map(|c| c.as_os_str().to_str()).collect();
    let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or(id);
    let mut title = stem.to_string();
    let (artist, album) = match parts.len() {
        0 | 1 => (String::new(), String::new()),
        2 => (parts[0].to_string(), String::new()),
        _ => (parts[0].to_string(), parts[1].to_string()),
    };
    if let Some((first, rest)) = title.split_once(" - ") {
        if !first.is_empty() && first.chars().all(|c| c.is_ascii_digit()) {
            title = rest.to_string();
        }
    }
    if !artist.is_empty() {
        if let Some(rest) = title.strip_prefix(&format!("{artist} - ")) {
            title = rest.to_string();
        }
    }
    SavedTrack {
        id: id.to_string(),
        title,
        artists: artist,
        album,
        kind: "music".into(),
        ..SavedTrack::default()
    }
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

fn meta_path() -> PathBuf {
    dir().join("meta.json")
}

fn read_meta() -> HashMap<String, SavedTrack> {
    std::fs::read_to_string(meta_path())
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_default()
}

fn write_meta(meta: &HashMap<String, SavedTrack>) -> Result<(), String> {
    let path = meta_path();
    let tmp = path.with_extension("json.part");
    let text = serde_json::to_string(meta).map_err(|e| e.to_string())?;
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
        let track = crate::api::parse_track(&serde_json::json!({
            "id": "12345",
            "title": "Трек",
            "artists": [{ "name": "Исполнитель" }],
            "albums": [{ "title": "Альбом", "trackPosition": { "index": 1 } }],
            "durationMs": 123000,
        }))
        .unwrap();
        let dst = store(&src, &track, Path::new("Исполнитель/Альбом/01 - Трек.mp3")).unwrap();
        assert!(dst.ends_with("Исполнитель/Альбом/01 - Трек.mp3"));
        assert_eq!(lookup("12345"), Some((dst, "MP3".into())));
        assert!(has("12345"));
        let list = catalog();
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].title, "Трек");
        assert_eq!(list[0].artists, "Исполнитель");
        assert_eq!(list[0].album, "Альбом");
        assert_eq!(list[0].to_track().unwrap().duration_ms, 123000);
        clear();
        assert!(!dir().exists());
        assert!(!has("12345"));
        assert!(catalog().is_empty());
        let _ = std::fs::remove_dir_all(&base);
        std::env::remove_var("XDG_DATA_HOME");
        std::env::remove_var("XDG_CACHE_HOME");
    }
}
