//! Хранилище токена на Авроре.
//!
//! В песочнице Sailjail файл `config.json` уже принадлежит только приложению,
//! поэтому отдельная связка ключей не нужна: `seal` возвращает `None`, и общий
//! `config.rs` записывает токен открытым текстом с правами 0600. Так же ведёт
//! себя Android-сборка.
//!
//! Если позже понадобится Secure Storage, здесь появится реализация через
//! D-Bus, а API `seal`/`open`/`forget` останется прежним.

pub fn seal(_name: &str, _plain: &str) -> Option<String> {
    None
}

pub fn open(_sealed: &str) -> Option<String> {
    None
}

pub fn forget(_name: &str) {}
