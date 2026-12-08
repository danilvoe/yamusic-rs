//! Экран «Скачанные треки»: список офлайн-кэша без сети.
//!
//! Данные берутся из `offline::catalog()` (файлы + `index.json` +
//! `meta.json`), а не из API. Поэтому экран работает, даже если приложение
//! запустили без сети и профиль не загрузился. Список строится в фоне, поздние
//! ответы отбрасываются по номеру запроса.

use crate::api::Track;
use crate::offline;
use crate::player::{After, Cmd, ListKind, Player, Source};
use crate::{App, HomeRow, Offline};
use slint::{ComponentHandle, ModelRc, VecModel};
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};

struct St {
    ui: slint::Weak<App>,
    player: Player,
    seq: u64,
    rows: Vec<HomeRow>,
    tracks: Vec<Track>,
}

thread_local! {
    static ST: RefCell<Option<St>> = const { RefCell::new(None) };
}

static SEQ: AtomicU64 = AtomicU64::new(0);

fn next_seq() -> u64 {
    SEQ.fetch_add(1, Ordering::SeqCst) + 1
}

/// Подключить экран к окну. Вызывается на UI-потоке при старте приложения.
pub fn start(ui: &App, player: Player) {
    ST.with(|s| {
        *s.borrow_mut() = Some(St {
            ui: ui.as_weak(),
            player,
            seq: next_seq(),
            rows: Vec::new(),
            tracks: Vec::new(),
        });
    });
    reset_ui(ui);
}

fn reset_ui(ui: &App) {
    let g = ui.global::<Offline>();
    g.set_rows(ModelRc::default());
    g.set_loading(false);
    g.set_error("".into());
}

/// Выход из аккаунта: отменить поздние ответы и очистить экран.
pub fn clear() {
    let weak = ST.with(|s| {
        let mut slot = s.borrow_mut();
        let st = slot.as_mut()?;
        st.seq = next_seq();
        st.rows.clear();
        st.tracks.clear();
        Some(st.ui.clone())
    });
    if let Some(ui) = weak.and_then(|w| w.upgrade()) {
        reset_ui(&ui);
    }
}

/// Перечитать офлайн-кэш. Вызывается при открытии экрана и кнопкой «Повторить».
pub fn refresh() {
    let snap = ST.with(|s| {
        let mut slot = s.borrow_mut();
        let st = slot.as_mut()?;
        st.seq = next_seq();
        Some((st.ui.clone(), st.seq))
    });
    let Some((weak, seq)) = snap else { return };
    let Some(ui) = weak.upgrade() else { return };
    let g = ui.global::<Offline>();
    g.set_loading(true);
    g.set_error("".into());

    let spawned = std::thread::Builder::new().name("offline-list".into()).spawn(move || {
        let items = offline::catalog();
        let _ = slint::invoke_from_event_loop(move || apply(seq, items));
    });
    if let Err(e) = spawned {
        finish_error(seq, format!("Не удалось прочитать кэш: {e}"));
    }
}

fn apply(seq: u64, items: Vec<offline::SavedTrack>) {
    let out = ST.with(|s| {
        let mut slot = s.borrow_mut();
        let st = slot.as_mut()?;
        if st.seq != seq {
            return None;
        }
        let mut rows = Vec::with_capacity(items.len());
        let mut tracks = Vec::with_capacity(items.len());
        for item in items {
            let Some(track) = item.to_track() else { continue };
            let subtitle = if item.artists.is_empty() { item.album.clone() } else { item.artists.clone() };
            rows.push(HomeRow {
                heading: false,
                title: item.title.clone().into(),
                subtitle: subtitle.into(),
                cover: slint::Image::default(),
                explicit: item.explicit,
                menuable: true,
            });
            tracks.push(track);
        }
        st.rows = rows.clone();
        st.tracks = tracks;
        Some((st.ui.clone(), rows))
    });
    let Some((weak, rows)) = out else { return };
    let Some(ui) = weak.upgrade() else { return };
    let g = ui.global::<Offline>();
    g.set_rows(ModelRc::from(Rc::new(VecModel::from(rows))));
    g.set_loading(false);
    g.set_error("".into());
}

fn finish_error(seq: u64, message: String) {
    let weak = ST.with(|s| {
        let mut slot = s.borrow_mut();
        let st = slot.as_mut()?;
        if st.seq != seq {
            return None;
        }
        Some(st.ui.clone())
    });
    if let Some(ui) = weak.and_then(|w| w.upgrade()) {
        let g = ui.global::<Offline>();
        g.set_loading(false);
        g.set_error(message.into());
    }
}

/// Играть скачанный трек. Очередь — весь офлайн-список, чтобы next/prev
/// работали без сети.
pub fn play(index: i32) {
    let snap = ST.with(|s| {
        let st = s.borrow();
        let st = st.as_ref()?;
        Some((st.player.clone(), st.tracks.clone()))
    });
    let Some((player, tracks)) = snap else { return };
    let start = index.max(0) as usize;
    if start >= tracks.len() {
        return;
    }
    crate::config::log(format!("скачанное: играем «{}»", tracks[start].title));
    player.send(Cmd::PlayList {
        source: Source::List { kind: ListKind::Tracks, id: "offline".into(), title: "Скачанное".into() },
        tracks,
        start,
        after: After::Loop,
    });
    player.send(Cmd::Resume);
}

/// Шторка действий для скачанного трека.
pub fn menu(index: i32) {
    let snap = ST.with(|s| {
        let st = s.borrow();
        let st = st.as_ref()?;
        Some((st.ui.clone(), st.tracks.get(index.max(0) as usize)?.clone()))
    });
    let Some((weak, track)) = snap else { return };
    if let Some(ui) = weak.upgrade() {
        crate::track_menu::open_track(&ui, track);
    }
}
