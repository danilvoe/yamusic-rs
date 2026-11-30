//! Системные вызовы Авроры без Qt.
//!
//! Пока используются XDG-пути и стандартные утилиты. `libappdir` и D-Bus
//! `DeviceInfo` подключим на этапе 0.9, когда понадобится точная песочница и
//! модель устройства для имени в аккаунте Яндекса.

#![allow(dead_code)]

use std::path::PathBuf;
use std::process::{Command, Stdio};

/// Вызывать первым делом в `main`: PULSE_PROP_* читает модуль pulse из
/// alsa-plugins, поэтому поток в микшере называется «Яндекс Музыка RS».
pub fn init() {
    audio_identity();
    // zbus по FLATPAK_ID выбирает рукопожатие без пайплайна NEGOTIATE_UNIX_FD.
    // xdg-dbus-proxy из Sailjail (firejail 0.9.72) пайплайн не выдерживает и
    // рвёт соединение, поэтому MPRIS без этого флага не поднимается. На
    // настоящий Flatpak переменная не влияет: приложение в него не ставится.
    // Ставим до создания потоков, чтобы никто не читал environ одновременно.
    if std::env::var_os("FLATPAK_ID").is_none() {
        std::env::set_var("FLATPAK_ID", "ru.lifeteo.yamusicrs");
    }
}

/// Панель 720×1600 и эмулятор, и TrustPhone отдают в Wayland scale 1, хотя
/// рисуют в 2x (эмулятор через QT_QPA_EGLFS_SCALE, телефон — физической
/// плотностью). Slint без поправки считает 720×1600 логическими пикселями,
/// и интерфейс выходит вдвое мельче, чем на эмуляторе. Задаём scale 2, как у
/// эмуляторного стенда; переменная окружения по-прежнему может переопределить.
pub fn apply_scale_override() {
    if std::env::var_os("SLINT_SCALE_FACTOR").is_some() {
        return;
    }
    std::env::set_var("SLINT_SCALE_FACTOR", "2");
    eprintln!("yamusic: scale override = 2 (720×1600 panel)");
}

pub fn audio_identity() {
    let name = env!("APP_NAME");
    let set = |key: &str, value: &str| {
        if std::env::var_os(key).is_none() {
            std::env::set_var(key, value);
        }
    };
    set("PULSE_PROP_application.name", name);
    set("PULSE_PROP_application.icon_name", "ru.lifeteo.yamusicrs");
    set("PULSE_PROP_media.role", "music");
    set(
        "PIPEWIRE_PROPS",
        &format!(r#"{{ application.name = "{name}" application.icon-name = ru.lifeteo.yamusicrs media.role = Music }}"#),
    );
}

/// Организация и приложение из `[X-Application]` .desktop: Sailjail выдаёт
/// доступ именно к `~/.config/ru.lifeteo/yamusicrs`, а не ко всему `~/.config`.
const ORG: &str = "ru.lifeteo";
const APP: &str = "yamusicrs";

fn home() -> PathBuf {
    PathBuf::from(std::env::var("HOME").unwrap_or_else(|_| ".".into()))
}

/// Обычная база XDG (до добавления организации), например для user-dirs.dirs.
fn xdg_base(var: &str, fallback: &str) -> PathBuf {
    std::env::var_os(var)
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .unwrap_or_else(|| home().join(fallback))
}

/// База настроек приложения в песочнице. `config.rs` добавит к ней `yamusic-rs`.
pub fn config_base() -> PathBuf {
    xdg_base("XDG_CONFIG_HOME", ".config").join(ORG).join(APP)
}

/// База кэша приложения: обложки, шрифты, временные загрузки.
pub fn cache_base() -> PathBuf {
    xdg_base("XDG_CACHE_HOME", ".cache").join(ORG).join(APP)
}

/// База данных приложения: офлайн-кэш скачанных треков.
pub fn data_base() -> PathBuf {
    xdg_base("XDG_DATA_HOME", ".local/share").join(ORG).join(APP)
}

fn user_dir(name: &str) -> Option<PathBuf> {
    let dirs = std::fs::read_to_string(xdg_base("XDG_CONFIG_HOME", ".config").join("user-dirs.dirs")).ok()?;
    let value = dirs.lines().find_map(|line| line.strip_prefix(&format!("XDG_{name}_DIR=")))?;
    let value = value.trim().trim_matches('"').replace("$HOME", &home().to_string_lossy());
    let path = PathBuf::from(value);
    path.is_absolute().then_some(path)
}

/// Общая папка «Музыка» из user-dirs.dirs; на Авроре это обычно ~/Music.
pub fn music_dir() -> Option<PathBuf> {
    user_dir("MUSIC").or_else(|| {
        let dir = home().join("Music");
        dir.is_dir().then_some(dir)
    })
}

/// Модель/имя устройства для списка устройств Яндекса. Пока hostname;
/// на этапе 0.9 сюда придёт D-Bus DeviceInfo с разрешением DeviceInfo.
pub fn hostname() -> Option<String> {
    let name = std::fs::read_to_string("/etc/hostname")
        .or_else(|_| std::fs::read_to_string("/proc/sys/kernel/hostname"))
        .ok()?;
    Some(name.trim().to_string()).filter(|n| !n.is_empty())
}

/// Открыть ссылку в браузере. На Авроре это интент `OpenURI` через
/// RuntimeManager (Base.permission разрешает его в Sailjail). Запасной путь —
/// `xdg-open`/`gio`, но внешние процессы в песочнице обычно запрещены.
pub fn open_url(url: &str) {
    let Some(url) = crate::client::browser_url(url) else { return };
    // Интент может показывать выбор приложения, поэтому не держим UI-поток.
    let _ = std::thread::Builder::new().name("open-url".into()).spawn(move || open_url_blocking(&url));
}

fn open_url_blocking(url: &str) {
    if let Err(e) = intent_open(url) {
        crate::config::log(format!("интент OpenURI ({url}): {e}"));
    } else {
        crate::config::log(format!("ссылка отправлена в браузер: {url}"));
        return;
    }
    // Резерв: если RuntimeManager недоступен (старая прошивка, эмулятор без
    // intentresolver), пробуем обычные обработчики. В Sailjail они обычно
    // блокированы, поэтому ошибки пишем в лог.
    let mut errors = Vec::new();
    for (cmd, args) in [("xdg-open", vec![url]), ("gio", vec!["open", url])] {
        match Command::new(cmd).args(args).stdout(Stdio::null()).stderr(Stdio::null()).spawn() {
            Ok(_) => return,
            Err(e) => errors.push(format!("{cmd}: {e}")),
        }
    }
    crate::config::log(format!("не удалось открыть {url}: {}", errors.join("; ")));
}

/// Интент `OpenURI`: URL передаётся в `requestData["uri"]`, имя интента —
/// `OpenURI`. Так же открывает ссылки Aurora WebView (`IntentsController`).
fn intent_open(url: &str) -> Result<(), String> {
    use std::collections::HashMap;
    use zbus::zvariant::{OwnedValue, Value};
    let connection = zbus::blocking::Connection::session().map_err(|e| e.to_string())?;
    let mut request = HashMap::new();
    let uri = OwnedValue::try_from(Value::from(url)).map_err(|e| e.to_string())?;
    request.insert("uri".to_string(), uri);
    let hints: HashMap<String, OwnedValue> = HashMap::new();
    connection
        .call_method(
            Some("ru.omp.RuntimeManager"),
            "/ru/omp/RuntimeManager/Intents1",
            Some("ru.omp.RuntimeManager.Intents1"),
            "InvokeIntent",
            &("OpenURI", hints, request),
        )
        .map_err(|e| e.to_string())?;
    Ok(())
}

/// Скопировать текст в буфер обмена (для «Поделиться ссылкой»).
///
/// В песочнице Sailjail нет ни `wl-copy`, ни X11, а Slint на Авроре копирует
/// через `arboard`, который ждёт `zwlr_data_control` от компоновщика. Lipstick
/// его не предоставляет, поэтому работаем с `wl_data_device` напрямую.
pub fn copy_text(text: &str) -> bool {
    crate::clipboard::set(text)
}

pub fn share(text: &str) {
    if copy_text(text) {
        crate::config::log("ссылка скопирована в буфер обмена");
    } else {
        crate::config::log("буфер обмена недоступен: ссылка не скопирована");
    }
}

/// В песочнице Sailjail отдельное разрешение на запись в «Музыку» не нужно:
/// доступ даёт UserDirs/Music из .desktop.
pub fn storage_permission() -> bool {
    true
}

/// Медиатека Авроры индексирует файлы сама; отдельный scan не требуется.
pub fn scan_file(_path: &std::path::Path) {}

pub fn night_mode() -> bool {
    false
}

pub fn status_bar_height() -> Option<f32> {
    None
}

pub fn trim_memory() {
    #[cfg(target_env = "gnu")]
    unsafe {
        extern "C" {
            fn malloc_trim(pad: usize) -> i32;
        }
        malloc_trim(0);
    }
}

pub fn release_memory() {
    trim_memory();
}
