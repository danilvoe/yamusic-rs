//! Закрепы: альбомы, плейлисты, артисты и волны из `/pins`.
//!
//! Список грузится один раз после входа и обновляется после закрепления или
//! открепления. Обложки идут через общий кэш `Images`, поздние ответы
//! отбрасываются по номеру запроса. Закрепление меняет серверное состояние,
//! поэтому флаг на открытой странице ставится сразу, а при ошибке
//! откатывается и показывается тост.

use crate::api::{self, Api, Pin};
use crate::config::log;
use crate::images::Images;
use crate::player::{Cmd, Player, Source};
use crate::{App, PinRow, Pins};
use slint::{ComponentHandle, Image, Model, ModelRc, VecModel};
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

struct St {
    ui: slint::Weak<App>,
    api: Arc<Api>,
    images: Images,
    player: Player,
    /// Номер последнего запроса: ответы старых запросов не показываются.
    seq: u64,
    /// Запрос уже в работе: таймер не должен запускать второй.
    busy: bool,
    /// Ошибка загрузки: после неё автоповтор из таймера не нужен.
    error: String,
    /// Список уже загружен (пустой — тоже готовый результат).
    loaded: bool,
    /// Аккаунт активен. После выхода старые данные не догружаются.
    active: bool,
    pins: Vec<Pin>,
    /// Флаг, выставленный до ответа сервера: экран не ждёт сети.
    pending: HashMap<String, bool>,
}

thread_local! {
    static ST: RefCell<Option<St>> = const { RefCell::new(None) };
}

/// Номера запросов общие для всех сессий: после повторного входа ответ
/// старого аккаунта не должен совпасть с номером нового запроса.
static SEQ: AtomicU64 = AtomicU64::new(0);

fn next_seq() -> u64 {
    SEQ.fetch_add(1, Ordering::SeqCst) + 1
}

/// Подключить закрепы к окну. Вызывается на UI-потоке после входа.
pub fn start(ui: &App, api: Arc<Api>, images: Images, player: Player) {
    ST.with(|s| {
        *s.borrow_mut() = Some(St {
            ui: ui.as_weak(),
            api,
            images,
            player,
            seq: next_seq(),
            busy: false,
            error: String::new(),
            loaded: false,
            active: true,
            pins: Vec::new(),
            pending: HashMap::new(),
        });
    });
    reset_ui(ui);
}

fn reset_ui(ui: &App) {
    ui.global::<Pins>().set_items(ModelRc::default());
}

/// Токен продлён: следующие запросы пойдут с новым ключом.
pub fn set_api(api: Arc<Api>) {
    ST.with(|s| {
        if let Some(st) = s.borrow_mut().as_mut() {
            st.api = api;
        }
    });
}

/// Продление прошло: повторить список, упавший из-за просроченного токена.
pub fn retry_failed() {
    let failed = ST.with(|s| s.borrow().as_ref().is_some_and(|st| !st.error.is_empty()));
    if failed {
        refresh();
    }
}

/// Загрузить список, если данных ещё нет. Вызывается при открытии главной и из
/// общего таймера, поэтому ожидание аккаунта заканчивается само.
pub fn ensure_loaded() {
    let snap = ST.with(|s| {
        let mut slot = s.borrow_mut();
        let st = slot.as_mut()?;
        if !st.active || st.busy || st.loaded || !st.error.is_empty() {
            return None;
        }
        st.busy = true;
        Some((st.api.clone(), st.seq))
    });
    let Some((api, seq)) = snap else { return };
    load(api, seq);
}

/// Перечитать список после закрепления или открепления.
pub fn refresh() {
    let snap = ST.with(|s| {
        let mut slot = s.borrow_mut();
        let st = slot.as_mut()?;
        if !st.active {
            return None;
        }
        st.seq = next_seq();
        st.busy = true;
        st.error.clear();
        Some((st.api.clone(), st.seq))
    });
    let Some((api, seq)) = snap else { return };
    load(api, seq);
}

fn load(api: Arc<Api>, seq: u64) {
    let spawned = std::thread::Builder::new().name("pins".into()).spawn(move || {
        let res = api.pins();
        let _ = slint::invoke_from_event_loop(move || apply(seq, res));
    });
    if let Err(e) = spawned {
        finish_error(seq, format!("Не удалось запустить загрузку: {e}"));
    }
}

/// Выход из аккаунта: отменить поздние ответы и очистить полку.
pub fn clear() {
    let weak = ST.with(|s| {
        let mut slot = s.borrow_mut();
        let st = slot.as_mut()?;
        st.seq = next_seq();
        st.busy = false;
        st.error.clear();
        st.loaded = false;
        st.active = false;
        st.pins.clear();
        st.pending.clear();
        Some(st.ui.clone())
    });
    if let Some(ui) = weak.and_then(|w| w.upgrade()) {
        reset_ui(&ui);
    }
}

/// Закреплён ли объект. Учитывает флаг, выставленный до ответа сервера.
pub fn is_pinned(target: &str) -> bool {
    ST.with(|s| {
        let slot = s.borrow();
        let Some(st) = slot.as_ref() else { return false };
        match st.pending.get(target) {
            Some(pin) => *pin,
            None => st.pins.iter().any(|p| p.target == target),
        }
    })
}

/// Закрепить или открепить объект: album:ID, playlist:UID:KIND, artist:ID,
/// station:ID. Ошибка откатывает флаг и показывает тост.
pub fn toggle(target: &str) {
    let snap = ST.with(|s| {
        let st = s.borrow();
        let st = st.as_ref()?;
        Some((st.ui.clone(), st.api.clone()))
    });
    let Some((weak, api)) = snap else { return };
    let pin = !is_pinned(target);
    ST.with(|s| {
        if let Some(st) = s.borrow_mut().as_mut() {
            st.pending.insert(target.to_string(), pin);
        }
    });
    if let Some(ui) = weak.upgrade() {
        sync_flags(&ui);
    }
    let target = target.to_string();
    let failed_target = target.clone();
    let spawned = std::thread::Builder::new().name("pin".into()).spawn(move || {
        let res = api.pin(&target, pin);
        let _ = slint::invoke_from_event_loop(move || {
            let Some(ui) = weak.upgrade() else { return };
            if let Err(e) = res {
                log(format!("закрепы: {e}"));
                ST.with(|s| {
                    if let Some(st) = s.borrow_mut().as_mut() {
                        st.pending.remove(&target);
                    }
                });
                crate::show_toast(&ui, if pin { "Не удалось закрепить" } else { "Не удалось открепить" });
                sync_flags(&ui);
            }
            refresh();
        });
    });
    if let Err(e) = spawned {
        log(format!("закрепы: не удалось запустить запрос: {e}"));
        ST.with(|s| {
            if let Some(st) = s.borrow_mut().as_mut() {
                st.pending.remove(failed_target.as_str());
            }
        });
    }
}

/// Цель закрепа источника: волна или станция. Список волной не считается.
pub fn wave_target(source: &Source) -> Option<String> {
    match source {
        Source::Wave => Some(format!("station:{}", api::WAVE)),
        Source::Seed { station, .. } => Some(format!("station:{station}")),
        Source::List { .. } => None,
    }
}

/// Закрепить или открепить играющую волну.
pub fn toggle_wave() {
    let target = ST.with(|s| {
        let slot = s.borrow();
        let st = slot.as_ref()?;
        wave_target(&st.player.state().source)
    });
    if let Some(target) = target {
        toggle(&target);
    }
}

/// Открепить по индексу строки полки (режим «Изменить» на главной).
pub fn unpin(index: i32) {
    let target = ST.with(|s| {
        let st = s.borrow();
        let st = st.as_ref()?;
        st.pins.get(index.max(0) as usize).map(|p| p.target.clone())
    });
    let Some(target) = target else { return };
    if is_pinned(&target) {
        toggle(&target);
    }
}

/// Открыть закреп: альбом и плейлист — в коллекции, артист — на своей
/// странице, станция — запускает волну.
pub fn open(index: i32) {
    let snap = ST.with(|s| {
        let st = s.borrow();
        let st = st.as_ref()?;
        let pin = st.pins.get(index.max(0) as usize)?.clone();
        Some((st.ui.clone(), st.player.clone(), pin))
    });
    let Some((weak, player, pin)) = snap else { return };
    let Some(ui) = weak.upgrade() else { return };
    let (kind, arg) = pin.target.split_once(':').unwrap_or(("", ""));
    match kind {
        "album" => {
            if arg.is_empty() {
                return;
            }
            crate::collection::open_album(arg, &pin.title);
            ui.set_tab(1);
        }
        "playlist" => {
            let Some((uid, kind)) = arg.split_once(':') else { return };
            crate::collection::open_playlist(uid, kind, &pin.title);
            ui.set_tab(1);
        }
        "artist" => crate::artist::open(arg),
        "station" => {
            if arg.is_empty() {
                return;
            }
            log(format!("закрепы: волна «{}»", pin.title));
            player.send(Cmd::Wave(Source::Seed {
                station: arg.to_string(),
                header: pin.subtitle.clone(),
                title: pin.title.clone(),
            }));
            // `Wave` только наполняет очередь, играть начинает `Resume`.
            player.send(Cmd::Resume);
        }
        _ => log(format!("закрепы: неизвестная цель {}", pin.target)),
    }
}

/// Обновить флаги «Закреплено» на открытых страницах.
fn sync_flags(ui: &App) {
    if let Some(target) = crate::collection::pin_target() {
        ui.set_collection_pinned(is_pinned(&target));
    }
    if let Some(target) = crate::artist::pin_target() {
        ui.set_artist_pinned(is_pinned(&target));
    }
}

fn apply(seq: u64, res: Result<Vec<Pin>, String>) {
    let out = ST.with(|s| {
        let mut slot = s.borrow_mut();
        let st = slot.as_mut()?;
        if st.seq != seq {
            return None;
        }
        st.busy = false;
        match res {
            Ok(pins) => {
                st.pins = pins.clone();
                st.pending.clear();
                st.loaded = true;
                st.error.clear();
                Some((st.ui.clone(), st.images.clone(), Ok(pins)))
            }
            Err(e) => {
                let message = format!("Не удалось загрузить закрепы: {e}");
                st.error = message.clone();
                Some((st.ui.clone(), st.images.clone(), Err(message)))
            }
        }
    });
    let Some((weak, images, result)) = out else { return };
    let Some(ui) = weak.upgrade() else { return };
    match result {
        Ok(pins) => show(&ui, &images, pins),
        Err(message) => {
            log(format!("закрепы: {message}"));
            ui.global::<Pins>().set_items(ModelRc::default());
            sync_flags(&ui);
            crate::session::note_error(&message);
        }
    }
}

fn finish_error(seq: u64, message: String) {
    let weak = ST.with(|s| {
        let mut slot = s.borrow_mut();
        let st = slot.as_mut()?;
        if st.seq != seq {
            return None;
        }
        st.busy = false;
        st.error = message.clone();
        Some(st.ui.clone())
    });
    if let Some(ui) = weak.and_then(|w| w.upgrade()) {
        log(format!("закрепы: {message}"));
        ui.global::<Pins>().set_items(ModelRc::default());
        sync_flags(&ui);
    }
}

fn show(ui: &App, images: &Images, pins: Vec<Pin>) {
    let px = cover_px(ui);
    let rows: Vec<PinRow> = pins
        .iter()
        .map(|p| PinRow {
            title: p.title.clone().into(),
            subtitle: p.subtitle.clone().into(),
            cover: Image::default(),
            round: p.round,
            target: p.target.clone().into(),
        })
        .collect();
    let model = Rc::new(VecModel::from(rows));
    ui.global::<Pins>().set_items(ModelRc::from(model.clone()));
    for (i, p) in pins.iter().enumerate() {
        let Some(uri) = p.cover.as_deref() else { continue };
        let url = api::pic(uri, px);
        let model = model.clone();
        let target = p.target.clone();
        images.get(&url, px, move |img| {
            let Some(mut row) = model.row_data(i) else { return };
            if row.target.as_str() != target {
                return;
            }
            row.cover = img.clone();
            model.set_row_data(i, row);
        });
    }
    sync_flags(ui);
}

fn cover_px(ui: &App) -> u32 {
    // 72 dp — обложка в `PinCard`, с запасом на масштаб.
    (80.0 * ui.window().scale_factor()).round().max(1.0) as u32
}
