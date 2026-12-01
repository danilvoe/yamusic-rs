//! Продление входа: заблаговременно по сроку токена и по отказу сервера.
//!
//! Токен живёт около года, поэтому за месяц до конца срока он продлевается в
//! фоне. Если сервер всё-таки ответил 401 (срок вышел, пока приложение было
//! закрыто, или токен отозван), продление запускается из обработчика ошибки:
//! после успеха новый ключ получают и плеер, и все страницы, а упавшая
//! загрузка повторяется. Когда продлить нельзя, приложение возвращается на
//! экран входа с объяснением.

use crate::api::Api;
use crate::config::{self, log};
use crate::player::{Cmd, Player};
use crate::{auth, App};
use slint::ComponentHandle;
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;

/// За месяц до конца срока токен продлевается заранее.
const AHEAD: u64 = 30 * 86_400;
/// Неудачную попытку не повторяем чаще раза в минуту.
const RETRY: u64 = 60;

struct Session {
    ui: slint::Weak<App>,
    player: Player,
    sleep: Rc<RefCell<crate::sleep::SleepTimer>>,
}

thread_local! {
    static SESSION: RefCell<Option<Session>> = const { RefCell::new(None) };
    /// Новый токен, который ждёт конца текущей очереди: `Cmd::Login` очищает
    /// плейлист и останавливает музыку, а продление не должно её прерывать.
    static PENDING: RefCell<Option<String>> = const { RefCell::new(None) };
}

/// Номер входа: ответ продления для прежней сессии не применяется.
static GEN: AtomicU64 = AtomicU64::new(0);
/// Аккаунт подключён: продлевать есть что.
static ACTIVE: AtomicBool = AtomicBool::new(false);
/// Продление уже идёт.
static BUSY: AtomicBool = AtomicBool::new(false);
/// Время последней попытки, Unix-секунды.
static LAST_TRY: AtomicU64 = AtomicU64::new(0);

/// Запомнить окно и плеер. Вызывается один раз при запуске.
pub fn start(ui: &App, player: Player, sleep: Rc<RefCell<crate::sleep::SleepTimer>>) {
    SESSION.with(|s| *s.borrow_mut() = Some(Session { ui: ui.as_weak(), player, sleep }));
}

/// Вход выполнен: продление снова разрешено.
pub fn ready() {
    ACTIVE.store(true, Ordering::SeqCst);
    LAST_TRY.store(0, Ordering::SeqCst);
}

/// Начался новый вход или выход: ответы прежнего продления больше не нужны.
pub fn invalidate() {
    ACTIVE.store(false, Ordering::SeqCst);
    BUSY.store(false, Ordering::SeqCst);
    LAST_TRY.store(0, Ordering::SeqCst);
    GEN.fetch_add(1, Ordering::SeqCst);
    PENDING.with(|p| *p.borrow_mut() = None);
}

/// Отдать плееру отложенный токен, когда очередь опустеет. Вызывается из
/// общего тика 300 мс.
pub fn tick(player: &Player) {
    let pending = PENDING.with(|p| p.borrow().clone());
    let Some(token) = pending else { return };
    if player.state().track.is_some() {
        return;
    }
    PENDING.with(|p| *p.borrow_mut() = None);
    player.send(Cmd::Login(token));
    log("вход: плеер получил продлённый токен");
}

/// Продлить токен, если срок подходит к концу. Вызывается при запуске и раз в час.
pub fn refresh_if_needed() {
    if !ACTIVE.load(Ordering::SeqCst) {
        return;
    }
    let cfg = config::Config::load();
    if cfg.refresh_token.as_deref().is_none_or(|r| r.trim().is_empty()) {
        return;
    }
    // Без записанного срока остаётся только реакция на 401.
    let Some(expires) = cfg.token_expires else { return };
    if expires > config::now_secs() + AHEAD {
        return;
    }
    recover("срок токена истекает");
}

/// Сервер не принял токен. Если продлить нечем — сразу на экран входа.
pub fn note_error(message: &str) {
    if !auth_error(message) || !ACTIVE.load(Ordering::SeqCst) {
        return;
    }
    let has_refresh = config::Config::load()
        .refresh_token
        .as_deref()
        .is_some_and(|r| !r.trim().is_empty());
    if has_refresh {
        recover("сервер не принял токен");
    } else {
        log("вход: токен истёк, refresh_token нет — нужен новый вход");
        expire("Срок входа истёк. Войдите снова.");
    }
}

/// Ошибки, после которых имеет смысл продлить вход: именно отказ в доступе,
/// а не недоступный трек или сеть.
fn auth_error(message: &str) -> bool {
    message.contains("HTTP 401") || message.contains("токен не подошёл") || message.contains("не узнал токен")
}

/// Продлить токен в фоне. Повторные вызовы из нескольких страниц схлопываются.
fn recover(reason: &str) {
    if !ACTIVE.load(Ordering::SeqCst) {
        return;
    }
    let now = config::now_secs();
    let last = LAST_TRY.load(Ordering::SeqCst);
    if last != 0 && now.saturating_sub(last) < RETRY {
        return;
    }
    let Some(refresh) = config::Config::load().refresh_token.filter(|r| !r.trim().is_empty()) else {
        return;
    };
    if BUSY.swap(true, Ordering::SeqCst) {
        return;
    }
    LAST_TRY.store(now, Ordering::SeqCst);
    let gen = GEN.load(Ordering::SeqCst);
    let reactive = reason == "сервер не принял токен";
    log(format!("вход: продление токена ({reason})"));

    let spawned = std::thread::Builder::new().name("refresh".into()).spawn(move || {
        let res = auth::refresh(&refresh);
        let _ = slint::invoke_from_event_loop(move || {
            BUSY.store(false, Ordering::SeqCst);
            if GEN.load(Ordering::SeqCst) != gen {
                return;
            }
            match res {
                Ok(token) => apply(token, reactive),
                Err(e) => failed(e),
            }
        });
    });
    if let Err(e) = spawned {
        BUSY.store(false, Ordering::SeqCst);
        log(format!("вход: поток продления не запустился: {e}"));
    }
}

/// Новый токен: сохранить, отдать плееру и всем страницам, повторить ошибки.
/// `reactive` — продление после отказа сервера: тогда музыка уже не играет и
/// плеер получает ключ сразу, а не после конца очереди.
fn apply(token: auth::Token, reactive: bool) {
    let mut cfg = config::Config::load();
    cfg.token = Some(token.access.clone());
    if let Some(refresh) = token.refresh {
        cfg.refresh_token = Some(refresh);
    }
    cfg.token_expires = token.expires_in.map(|s| config::now_secs() + s);
    cfg.save();
    LAST_TRY.store(0, Ordering::SeqCst);

    let access = token.access;
    let player = SESSION.with(|s| s.borrow().as_ref().map(|x| x.player.clone()));
    match player {
        // Плановое продление не должно обрывать песню: `Cmd::Login` очищает
        // очередь и останавливает звук, поэтому ждём конца очереди.
        Some(player) if !reactive && player.state().track.is_some() => {
            PENDING.with(|p| *p.borrow_mut() = Some(access.clone()));
            log("вход: токен продлён, плеер получит его после текущего трека");
        }
        Some(player) => player.send(Cmd::Login(access.clone())),
        None => {}
    }

    let api = Arc::new(Api::new(&access));
    crate::offline::open();
    crate::set_current_api(Some(api.clone()));
    crate::home::set_api(api.clone());
    crate::nonmusic::set_api(api.clone());
    crate::search::set_api(api.clone());
    crate::collection::set_api(api.clone());
    crate::artist::set_api(api.clone());
    crate::lyrics::set_api(api.clone());
    crate::profile::set_api(api.clone());
    crate::wave_tune::set_api(api.clone());
    crate::pins::set_api(api.clone());
    crate::about::set_api(api);

    // Страницы, успевшие показать 401, перезагружаются с новым ключом.
    crate::home::retry_failed();
    crate::nonmusic::retry_failed();
    crate::search::retry_failed();
    crate::collection::retry_failed();
    crate::artist::retry_failed();
    crate::lyrics::retry_failed();
    crate::profile::retry_failed();
    crate::wave_tune::retry_failed();
    crate::pins::retry_failed();
    log("вход: токен продлён");
}

/// Продлить не вышло. Сеть мигнула — подождём; сервер отказал — нужен новый вход.
fn failed(message: String) {
    log(format!("вход: продлить токен не удалось: {message}"));
    if message.starts_with("сеть:") || message.starts_with("ответ OAuth") {
        return;
    }
    expire("Не удалось продлить вход. Войдите снова.");
}

/// Вернуться на экран входа, убрав просроченный токен.
fn expire(notice: &str) {
    let snap = SESSION.with(|s| {
        s.borrow()
            .as_ref()
            .map(|x| (x.ui.clone(), x.player.clone(), x.sleep.clone()))
    });
    let Some((weak, player, sleep)) = snap else { return };
    let Some(ui) = weak.upgrade() else { return };
    crate::expire_session(&ui, &player, &sleep, notice);
}
