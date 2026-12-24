//! «О треке»: участники записи и альбом текущего трека.
//!
//! Данные грузятся при открытии панели, ответ применяется только если трек всё
//! ещё тот же. Панель живёт внутри полноэкранного плеера и закрывается сама,
//! когда трек сменился.

use crate::api::{Api, Track};
use crate::config::log;
use crate::{App, Now, Row};
use slint::{ComponentHandle, Image, ModelRc, VecModel};
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

struct St {
    ui: slint::Weak<App>,
    api: Option<Arc<Api>>,
    seq: u64,
    track: Option<Track>,
    open: bool,
}

thread_local! {
    static ST: RefCell<Option<St>> = const { RefCell::new(None) };
}

static SEQ: AtomicU64 = AtomicU64::new(0);

fn next_seq() -> u64 {
    SEQ.fetch_add(1, Ordering::SeqCst) + 1
}

pub fn start(ui: &App, api: Arc<Api>) {
    ST.with(|s| {
        *s.borrow_mut() = Some(St {
            ui: ui.as_weak(),
            api: Some(api),
            seq: next_seq(),
            track: None,
            open: false,
        })
    });
}

pub fn set_api(api: Arc<Api>) {
    ST.with(|s| {
        if let Some(st) = s.borrow_mut().as_mut() {
            st.api = Some(api);
        }
    });
}

pub fn clear() {
    let weak = ST.with(|s| {
        let mut slot = s.borrow_mut();
        let st = slot.as_mut()?;
        st.seq = next_seq();
        st.track = None;
        st.open = false;
        Some(st.ui.clone())
    });
    if let Some(ui) = weak.and_then(|w| w.upgrade()) {
        let now = ui.global::<Now>();
        now.set_about_open(false);
        now.set_about_loading(false);
        now.set_about_error("".into());
        now.set_about_rows(ModelRc::default());
    }
}

/// Открыть панель для текущего трека.
pub fn open(ui: &App, track: Track) {
    let Some(api) = ST.with(|s| s.borrow().as_ref().and_then(|st| st.api.clone())) else { return };
    let seq = next_seq();
    ST.with(|s| {
        if let Some(st) = s.borrow_mut().as_mut() {
            st.seq = seq;
            st.track = Some(track.clone());
            st.open = true;
        }
    });
    let now = ui.global::<Now>();
    now.set_about_open(true);
    now.set_about_loading(true);
    now.set_about_error("".into());
    now.set_about_title(track.title.clone().into());
    now.set_about_artists(crate::track_artists(&track).into());
    now.set_about_album(track.album_title.clone().into());
    now.set_about_rows(ModelRc::default());

    let spawned = std::thread::Builder::new().name("track-about".into()).spawn(move || {
        let res = api.track_credits(&track.id);
        let _ = slint::invoke_from_event_loop(move || apply(seq, res));
    });
    if let Err(e) = spawned {
        finish_error(seq, format!("Не удалось запустить загрузку: {e}"));
    }
}

/// Повторить загрузку для того же трека.
pub fn retry() {
    let pick = ST.with(|s| {
        let st = s.borrow();
        let st = st.as_ref()?;
        st.track.clone()
    });
    let Some(track) = pick else { return };
    let ui = ST.with(|s| s.borrow().as_ref().and_then(|st| st.ui.upgrade()));
    if let Some(ui) = ui {
        open(&ui, track);
    }
}

pub fn close() {
    ST.with(|s| {
        if let Some(st) = s.borrow_mut().as_mut() {
            st.open = false;
            st.seq = next_seq();
        }
    });
    let ui = ST.with(|s| s.borrow().as_ref().and_then(|st| st.ui.upgrade()));
    if let Some(ui) = ui {
        ui.global::<Now>().set_about_open(false);
    }
}

/// Трек сменился — старые участники больше не относятся к тому, что играет.
pub fn sync(track: Option<&Track>) {
    let stale = ST.with(|s| {
        let st = s.borrow();
        let Some(st) = st.as_ref() else { return false };
        if !st.open {
            return false;
        }
        st.track.as_ref().map(|t| t.id.as_str()) != track.map(|t| t.id.as_str())
    });
    if stale {
        close();
    }
}

fn apply(seq: u64, res: Result<Vec<(String, String)>, String>) {
    let out = ST.with(|s| {
        let mut slot = s.borrow_mut();
        let st = slot.as_mut()?;
        if st.seq != seq || !st.open {
            return None;
        }
        Some((st.ui.clone(), st.track.clone(), res))
    });
    let Some((weak, track, res)) = out else { return };
    let Some(ui) = weak.upgrade() else { return };
    let now = ui.global::<Now>();
    now.set_about_loading(false);
    match res {
        Ok(credits) => {
            now.set_about_error("".into());
            let mut rows: Vec<Row> = Vec::new();
            if let Some(t) = &track {
                if !t.album_title.is_empty() {
                    rows.push(row(&t.album_title, "Альбом"));
                }
                if let Some(year) = t.year {
                    rows.push(row(&year.to_string(), "Год"));
                }
            }
            for (role, name) in credits {
                rows.push(row(&name, &role));
            }
            if rows.is_empty() {
                rows.push(row("Нет данных об участниках записи", ""));
            }
            now.set_about_rows(ModelRc::from(Rc::new(VecModel::from(rows))));
        }
        Err(e) => finish_error(seq, format!("Не удалось загрузить участников записи: {e}")),
    }
}

fn row(title: &str, subtitle: &str) -> Row {
    Row {
        title: title.into(),
        subtitle: subtitle.into(),
        cover: Image::default(),
        explicit: false,
        round: false,
    }
}

fn finish_error(seq: u64, message: String) {
    let current = ST.with(|s| s.borrow().as_ref().is_some_and(|st| st.seq == seq && st.open));
    if !current {
        return;
    }
    log(format!("о треке: {message}"));
    crate::session::note_error(&message);
    let ui = ST.with(|s| s.borrow().as_ref().and_then(|st| st.ui.upgrade()));
    if let Some(ui) = ui {
        let now = ui.global::<Now>();
        now.set_about_loading(false);
        now.set_about_error(crate::netmsg::friendly(&message).into());
        now.set_about_rows(ModelRc::default());
    }
}
