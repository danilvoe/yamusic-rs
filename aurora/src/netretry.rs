//! Повтор загрузки после сетевого сбоя.
//!
//! Если экран показывает «нет сети» или «сервер недоступен», через несколько
//! секунд загрузка повторяется сама: короткий обрыв не должен требовать
//! ручного нажатия «Повторить». Повторяется один раз за минуту на экран,
//! чтобы недоступный сервер не вызывал бесконечный поток запросов; кнопка
//! «Повторить» остаётся и работает в любой момент.

use crate::{artist, collection, home, netmsg, nonmusic, profile, App};
use slint::ComponentHandle;
use std::cell::RefCell;
use std::collections::HashMap;
use std::time::{Duration, Instant};

/// Пауза перед автоматическим повтором.
const DELAY: Duration = Duration::from_secs(4);
/// Не повторять чаще раза в минуту на один экран.
const FORGET: Duration = Duration::from_secs(60);

struct Slot {
    at: Instant,
    forget: Instant,
    fired: bool,
}

thread_local! {
    static SLOTS: RefCell<HashMap<&'static str, Slot>> = RefCell::new(HashMap::new());
}

/// Пора ли повторить экран `key` с ошибкой `error`. Возвращает true один раз
/// за `FORGET`, пока ошибка остаётся сетевой.
fn due(key: &'static str, error: &str) -> bool {
    due_at(key, error, Instant::now())
}

fn due_at(key: &'static str, error: &str, now: Instant) -> bool {
    let network = !error.trim().is_empty() && netmsg::is_network(error);
    SLOTS.with(|slots| {
        let mut slots = slots.borrow_mut();
        if !network {
            // Экран загрузился или показал другую ошибку: старый слот не нужен.
            if slots.get(key).is_some_and(|slot| slot.fired && now >= slot.forget) {
                slots.remove(key);
            }
            return false;
        }
        // После неудачного повтора ждём FORGET, затем разрешаем ещё один.
        if slots.get(key).is_none_or(|slot| slot.fired && now >= slot.forget) {
            slots.insert(
                key,
                Slot { at: now + DELAY, forget: now + FORGET, fired: false },
            );
        }
        let Some(slot) = slots.get_mut(key) else { return false };
        if slot.fired || now < slot.at {
            return false;
        }
        slot.fired = true;
        slot.forget = now + FORGET;
        true
    })
}

/// Сбросить расписание вручную (выход из аккаунта).
pub fn clear() {
    SLOTS.with(|slots| slots.borrow_mut().clear());
}

/// Проверить видимые экраны. Вызывается из общего тика 300 мс.
/// `login_retry` запускает новую попытку входа, если код не удалось получить.
pub fn tick(ui: &App, login_retry: impl FnOnce()) {
    if ui.get_tab() == 0 && due("home", &ui.get_home_error()) {
        crate::config::log("сеть: повторяю главную");
        home::retry();
    }
    if ui.get_tab() == 1 && due("collection", &ui.get_collection_error()) {
        crate::config::log("сеть: повторяю коллекцию");
        collection::retry();
    }
    if ui.get_tab() == 3 && due("profile", &ui.global::<crate::Profile>().get_error()) {
        crate::config::log("сеть: повторяю профиль");
        profile::retry();
    }
    if ui.get_shelf_open() && due("shelf", &ui.get_shelf_error()) {
        crate::config::log("сеть: повторяю книги и подкасты");
        nonmusic::retry();
    }
    if ui.get_artist_open() {
        if due("artist", &ui.get_artist_error()) {
            crate::config::log("сеть: повторяю исполнителя");
            artist::retry();
        } else if due("artist-list", &ui.get_artist_list_error()) {
            crate::config::log("сеть: повторяю список исполнителя");
            artist::retry_list();
        }
    }
    // Первый запуск без сети: код устройства не получен — пробуем снова.
    if !ui.get_logged_in()
        && ui.get_login_code().is_empty()
        && due("login", &ui.get_login_hint())
    {
        crate::config::log("сеть: повторяю получение кода входа");
        login_retry();
    }
}

#[cfg(test)]
mod tests {
    use super::{clear, due_at, DELAY, FORGET};
    use std::time::Instant;

    const NET: &str = "Нет сети. Проверьте подключение.";

    #[test]
    fn retries_once_then_waits_a_minute() {
        clear();
        let t0 = Instant::now();
        assert!(!due_at("test", "", t0));
        assert!(!due_at("test", NET, t0));
        assert!(!due_at("test", NET, t0 + DELAY - std::time::Duration::from_millis(1)));
        assert!(due_at("test", NET, t0 + DELAY));
        assert!(!due_at("test", NET, t0 + DELAY + std::time::Duration::from_secs(5)));
        // Через минуту после повтора разрешаем ещё один.
        assert!(!due_at("test", NET, t0 + DELAY + FORGET));
        assert!(due_at("test", NET, t0 + DELAY + FORGET + DELAY));
        clear();
    }

    #[test]
    fn does_not_retry_access_errors() {
        clear();
        let t0 = Instant::now();
        let auth = "нет доступа (HTTP 401) — токен не подошёл или истёк";
        assert!(!due_at("auth", auth, t0));
        assert!(!due_at("auth", auth, t0 + DELAY));
        clear();
    }
}
