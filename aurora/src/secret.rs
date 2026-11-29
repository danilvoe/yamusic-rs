//! Хранилище токенов на Авроре.
//!
//! В песочнице Sailjail папка приложения уже принадлежит только ему, поэтому
//! отдельная связка ключей не нужна. Токен и `refresh_token` лежат отдельными
//! файлами с правами 0600 в `secret/` рядом с `config.json`; в самом
//! `config.json` остаётся только имя файла (`file:token`). Общий `config.rs`
//! так получает и сохраняет оба токена, не записывая их в настройки.
//!
//! Если позже понадобится Secure Storage, здесь появится реализация через
//! D-Bus, а API `seal`/`open`/`forget` останется прежним.

use crate::config;

/// Имена, которые разрешено хранить: чужие строки не должны превращаться в путь.
fn path(name: &str) -> Option<std::path::PathBuf> {
    match name {
        "token" | "refresh" => Some(config::dir().join("secret").join(format!("{name}.key"))),
        _ => None,
    }
}

/// Записать секрет в отдельный файл и вернуть ссылку для `config.json`.
pub fn seal(name: &str, plain: &str) -> Option<String> {
    let path = path(name)?;
    // Настройки сохраняются часто, а токен меняется редко: одинаковое
    // содержимое не переписываем.
    if std::fs::read_to_string(&path).ok().as_deref() == Some(plain) {
        return Some(format!("file:{name}"));
    }
    std::fs::create_dir_all(path.parent()?).ok()?;
    // Пишем во временный файл и переименовываем: сбой посреди записи не должен
    // оставить аккаунт без токена. Права 0600 задаются при создании.
    let tmp = path.with_extension("key.tmp");
    let _ = std::fs::remove_file(&tmp);
    use std::io::Write;
    let mut o = std::fs::OpenOptions::new();
    o.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        o.mode(0o600);
    }
    o.open(&tmp).ok()?.write_all(plain.as_bytes()).ok()?;
    std::fs::rename(&tmp, &path).ok()?;
    Some(format!("file:{name}"))
}

/// Прочитать секрет по ссылке из `config.json`.
pub fn open(sealed: &str) -> Option<String> {
    let name = sealed.strip_prefix("file:")?;
    let text = std::fs::read_to_string(path(name)?).ok()?;
    let text = text.trim().to_string();
    (!text.is_empty()).then_some(text)
}

/// Забыть секрет: выход из аккаунта не должен оставлять токен на диске.
pub fn forget(name: &str) {
    if let Some(path) = path(name) {
        let _ = std::fs::remove_file(path);
    }
}
