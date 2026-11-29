//! Страница исполнителя: популярные треки, альбомы и похожие исполнители.
//!
//! Данные грузит фоновый поток по `artist_full`; ответ применяется на UI-потоке
//! и только если страница всё ещё та же. Стек id позволяет ходить по похожим
//! исполнителям и возвращаться назад.

use crate::api::{self, Api, ArtistFull, Card, Track};
use crate::config::log;
use crate::images::Images;
use crate::player::{After, Cmd, ListKind, Player, Source, Status};
use crate::{App, Row};
use slint::{ComponentHandle, Image, Model, ModelRc, VecModel};
use std::cell::RefCell;
use std::collections::HashSet;
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

/// Альбомов на странице не больше 20: длинный список не нужен и дорог.
const ALBUM_ROWS: usize = 20;
/// Похожих исполнителей — до 12.
const SIMILAR_ROWS: usize = 12;
/// Популярных треков API отдаёт до 5.
const TRACK_ROWS: usize = 5;

struct St {
    ui: slint::Weak<App>,
    api: Arc<Api>,
    images: Images,
    player: Player,
    /// Стек открытых страниц: последний id — текущий.
    stack: Vec<String>,
    /// Текущий исполнитель; пусто — страница закрыта.
    id: String,
    name: String,
    popular: Vec<Track>,
    /// Альбомы: id и название для `collection::open_album`.
    albums: Vec<(String, String)>,
    /// Похожие: id и имя.
    similar: Vec<(String, String)>,
    /// Модели строк храним, чтобы подставлять обложки из кэша.
    track_model: Option<Rc<VecModel<Row>>>,
    album_model: Option<Rc<VecModel<Row>>>,
    similar_model: Option<Rc<VecModel<Row>>>,
    /// Номер запроса: поздний ответ старой страницы отбрасывается.
    seq: u64,
}

thread_local! {
    static ST: RefCell<Option<St>> = const { RefCell::new(None) };
}

/// Номера запросов общие для всех сессий, как в коллекции и поиске.
static SEQ: AtomicU64 = AtomicU64::new(0);

fn next_seq() -> u64 {
    SEQ.fetch_add(1, Ordering::SeqCst) + 1
}

/// Подключить страницу исполнителя. Вызывается на UI-потоке после входа.
pub fn start(ui: &App, api: Arc<Api>, images: Images, player: Player) {
    ST.with(|s| {
        *s.borrow_mut() = Some(St {
            ui: ui.as_weak(),
            api,
            images,
            player,
            stack: Vec::new(),
            id: String::new(),
            name: String::new(),
            popular: Vec::new(),
            albums: Vec::new(),
            similar: Vec::new(),
            track_model: None,
            album_model: None,
            similar_model: None,
            seq: next_seq(),
        });
    });
    reset_ui(ui);
}

fn reset_ui(ui: &App) {
    ui.set_artist_open(false);
    ui.set_artist_loading(false);
    ui.set_artist_error("".into());
    ui.set_artist_name("".into());
    ui.set_artist_listeners("".into());
    ui.set_artist_avatar(Image::default());
    ui.set_artist_tracks(ModelRc::default());
    ui.set_artist_albums(ModelRc::default());
    ui.set_artist_similar(ModelRc::default());
}

/// Токен продлён: следующие запросы пойдут с новым ключом.
pub fn set_api(api: Arc<Api>) {
    ST.with(|s| {
        if let Some(st) = s.borrow_mut().as_mut() {
            st.api = api;
        }
    });
}

/// Продление прошло: повторить страницу, упавшую из-за просроченного токена.
pub fn retry_failed() {
    let opened = ST.with(|s| s.borrow().as_ref().is_some_and(|st| !st.id.is_empty()));
    let failed = ST.with(|s| {
        s.borrow()
            .as_ref()
            .and_then(|st| st.ui.upgrade())
            .is_some_and(|ui| !ui.get_artist_error().is_empty())
    });
    if opened && failed {
        retry();
    }
}

/// Открыть исполнителя. Стек растёт при переходе по похожим.
pub fn open(id: &str) {
    let id = id.trim().trim_start_matches("artist:");
    if id.is_empty() {
        return;
    }
    let go = ST.with(|s| {
        let mut slot = s.borrow_mut();
        let Some(st) = slot.as_mut() else { return false };
        if st.id.is_empty() {
            st.stack.clear();
            st.stack.push(id.to_string());
        } else if st.stack.last().map(String::as_str) != Some(id) {
            st.stack.push(id.to_string());
        }
        true
    });
    if go {
        load(id.to_string());
    }
}

/// «Назад»: предыдущий исполнитель из стека или закрытие страницы.
pub fn back() {
    let prev = ST.with(|s| {
        let mut slot = s.borrow_mut();
        let st = slot.as_mut()?;
        st.stack.pop();
        st.stack.last().cloned()
    });
    match prev {
        Some(id) => load(id),
        None => close(),
    }
}

/// Закрыть страницу и забыть стек.
pub fn close() {
    let weak = ST.with(|s| {
        let mut slot = s.borrow_mut();
        let st = slot.as_mut()?;
        st.stack.clear();
        st.id.clear();
        st.seq = next_seq();
        st.name.clear();
        st.popular.clear();
        st.albums.clear();
        st.similar.clear();
        st.track_model = None;
        st.album_model = None;
        st.similar_model = None;
        Some(st.ui.clone())
    });
    if let Some(ui) = weak.and_then(|w| w.upgrade()) {
        reset_ui(&ui);
    }
}

/// Выход из аккаунта: то же, что закрытие, но без опоры на сохранённое окно.
pub fn clear() {
    close();
}

/// Повторить загрузку текущего исполнителя.
pub fn retry() {
    let id = ST.with(|s| s.borrow().as_ref().map(|st| st.id.clone()).unwrap_or_default());
    if !id.is_empty() {
        load(id);
    }
}

/// Загрузить исполнителя и показать индикатор до ответа.
fn load(id: String) {
    let request = ST.with(|s| {
        let mut slot = s.borrow_mut();
        let st = slot.as_mut()?;
        st.id = id.clone();
        st.seq = next_seq();
        // Старые данные не должны мелькать под индикатором новой страницы.
        st.name.clear();
        st.popular.clear();
        st.albums.clear();
        st.similar.clear();
        st.track_model = None;
        st.album_model = None;
        st.similar_model = None;
        Some((st.ui.clone(), st.api.clone(), st.seq))
    });
    let Some((weak, api, seq)) = request else { return };
    if let Some(ui) = weak.upgrade() {
        ui.set_artist_open(true);
        ui.set_artist_loading(true);
        ui.set_artist_error("".into());
        ui.set_artist_name("".into());
        ui.set_artist_listeners("".into());
        ui.set_artist_avatar(Image::default());
        ui.set_artist_tracks(ModelRc::default());
        ui.set_artist_albums(ModelRc::default());
        ui.set_artist_similar(ModelRc::default());
    }

    let current = id.clone();
    let spawned = std::thread::Builder::new().name("artist".into()).spawn(move || {
        let res = api.artist_full(&id);
        let _ = slint::invoke_from_event_loop(move || apply(seq, id, res));
    });
    if let Err(e) = spawned {
        finish_error(seq, &current, format!("Не удалось запустить загрузку: {e}"));
    }
}

/// Ответ фонового потока: применить, если страница всё ещё та же.
fn apply(seq: u64, id: String, res: crate::api::Res<ArtistFull>) {
    let current = ST.with(|s| {
        let slot = s.borrow();
        let Some(st) = slot.as_ref() else { return false };
        st.seq == seq && st.id == id
    });
    if !current {
        return;
    }
    let res = match res {
        Ok(a) => a,
        Err(e) => {
            finish_error(seq, &id, format!("Не удалось загрузить исполнителя: {e}"));
            return;
        }
    };
    let Some(ui) = ST.with(|s| s.borrow().as_ref().and_then(|st| st.ui.upgrade())) else { return };

    let lists = lists(&res);
    let track_rows: Vec<Row> = res
        .popular
        .iter()
        .take(TRACK_ROWS)
        .map(|t| Row {
            title: t.title.clone().into(),
            subtitle: t.artists.clone().into(),
            cover: Image::default(),
            explicit: t.explicit,
            round: false,
        })
        .collect();
    let album_rows: Vec<Row> = lists
        .albums
        .iter()
        .map(|c| Row {
            title: c.title.clone().into(),
            subtitle: if c.year.is_empty() { "Альбом".to_string() } else { c.year.clone() }.into(),
            cover: Image::default(),
            explicit: false,
            round: false,
        })
        .collect();
    let similar_rows: Vec<Row> = lists
        .similar
        .iter()
        .map(|c| Row {
            title: c.title.clone().into(),
            subtitle: "Исполнитель".into(),
            cover: Image::default(),
            explicit: false,
            round: true,
        })
        .collect();

    let track_model = Rc::new(VecModel::from(track_rows));
    let album_model = Rc::new(VecModel::from(album_rows));
    let similar_model = Rc::new(VecModel::from(similar_rows));

    let albums: Vec<(String, String)> = lists
        .albums
        .iter()
        .filter_map(|c| c.target.strip_prefix("album:").map(|id| (id.to_string(), c.title.clone())))
        .collect();
    let similar: Vec<(String, String)> = lists
        .similar
        .iter()
        .filter_map(|c| c.target.strip_prefix("artist:").map(|id| (id.to_string(), c.title.clone())))
        .collect();
    let listeners = res.listeners.filter(|n| *n > 0).map(listeners_text).unwrap_or_default();

    let stored = ST.with(|s| {
        let mut slot = s.borrow_mut();
        let Some(st) = slot.as_mut() else { return false };
        if st.seq != seq || st.id != id {
            return false;
        }
        st.name = res.name.clone();
        st.popular = res.popular.iter().take(TRACK_ROWS).cloned().collect();
        st.albums = albums;
        st.similar = similar;
        st.track_model = Some(track_model.clone());
        st.album_model = Some(album_model.clone());
        st.similar_model = Some(similar_model.clone());
        true
    });
    if !stored {
        return;
    }

    ui.set_artist_open(true);
    ui.set_artist_loading(false);
    ui.set_artist_error("".into());
    ui.set_artist_name(res.name.clone().into());
    ui.set_artist_listeners(listeners.into());
    ui.set_artist_tracks(ModelRc::from(track_model.clone()));
    ui.set_artist_albums(ModelRc::from(album_model.clone()));
    ui.set_artist_similar(ModelRc::from(similar_model.clone()));

    let scale = ui.window().scale_factor().max(1.0);
    let avatar_px = (96.0 * scale).round().max(1.0) as u32;
    let row_px = (52.0 * scale).round().max(1.0) as u32;

    // Аватар: отдельный размер и сторож позднего ответа по id.
    if let Some(url) = res.cover.as_deref().map(|c| api::pic(c, avatar_px)) {
        let weak = ui.as_weak();
        let page = id.clone();
        let images = ST.with(|s| s.borrow().as_ref().map(|st| st.images.clone()));
        if let Some(images) = images {
            images.get(&url, avatar_px, move |img| {
                if !is_current(seq, &page) {
                    return;
                }
                if let Some(ui) = weak.upgrade() {
                    ui.set_artist_avatar(img.clone());
                }
            });
        }
    }

    let images = ST.with(|s| s.borrow().as_ref().map(|st| st.images.clone()));
    let Some(images) = images else { return };

    // Популярные треки: 5 строк, обложки 52 dp.
    for (i, track) in res.popular.iter().take(TRACK_ROWS).enumerate() {
        let Some(url) = track.cover_url(row_px) else { continue };
        let page = id.clone();
        let model = track_model.clone();
        images.get(&url, row_px, move |img| {
            if !is_current(seq, &page) {
                return;
            }
            let Some(mut row) = model.row_data(i) else { return };
            row.cover = img.clone();
            model.set_row_data(i, row);
        });
    }

    // Альбомы и похожие: обложки из карточек блоков.
    for (i, card) in lists.albums.iter().take(ALBUM_ROWS).enumerate() {
        let Some(uri) = card.covers.first() else { continue };
        let url = api::pic(uri, row_px);
        let page = id.clone();
        let model = album_model.clone();
        images.get(&url, row_px, move |img| {
            if !is_current(seq, &page) {
                return;
            }
            let Some(mut row) = model.row_data(i) else { return };
            row.cover = img.clone();
            model.set_row_data(i, row);
        });
    }
    for (i, card) in lists.similar.iter().take(SIMILAR_ROWS).enumerate() {
        let Some(uri) = card.covers.first() else { continue };
        let url = api::pic(uri, row_px);
        let page = id.clone();
        let model = similar_model.clone();
        images.get(&url, row_px, move |img| {
            if !is_current(seq, &page) {
                return;
            }
            let Some(mut row) = model.row_data(i) else { return };
            row.cover = img.clone();
            model.set_row_data(i, row);
        });
    }
}

/// Сторож поздних ответов: страница всё ещё та же.
fn is_current(seq: u64, id: &str) -> bool {
    ST.with(|s| {
        let slot = s.borrow();
        let Some(st) = slot.as_ref() else { return false };
        st.seq == seq && st.id == id
    })
}

fn finish_error(seq: u64, id: &str, message: String) {
    let current = ST.with(|s| {
        let slot = s.borrow();
        let Some(st) = slot.as_ref() else { return false };
        st.seq == seq && st.id == id
    });
    if !current {
        return;
    }
    let Some(ui) = ST.with(|s| s.borrow().as_ref().and_then(|st| st.ui.upgrade())) else { return };
    log(format!("исполнитель: {message}"));
    crate::session::note_error(&message);
    ui.set_artist_open(true);
    ui.set_artist_loading(false);
    ui.set_artist_error(message.into());
    ui.set_artist_tracks(ModelRc::default());
    ui.set_artist_albums(ModelRc::default());
    ui.set_artist_similar(ModelRc::default());
}

/// Альбомы (studio + albums, без дублей) и похожие из блоков `artist_full`.
struct Lists {
    albums: Vec<Card>,
    similar: Vec<Card>,
}

fn lists(a: &ArtistFull) -> Lists {
    let mut seen = HashSet::new();
    let mut albums = Vec::new();
    for card in a.studio.iter().chain(a.albums.iter()) {
        let Some(id) = card.target.strip_prefix("album:") else { continue };
        if !seen.insert(id.to_string()) {
            continue;
        }
        albums.push(card.clone());
        if albums.len() >= ALBUM_ROWS {
            break;
        }
    }
    let similar = a.similar.iter().take(SIMILAR_ROWS).cloned().collect();
    Lists { albums, similar }
}

/// «N слушателей в месяц» с русским склонением.
fn listeners_text(n: u64) -> String {
    let word = match (n % 100, n % 10) {
        (11..=14, _) => "слушателей",
        (_, 1) => "слушатель",
        (_, 2..=4) => "слушателя",
        _ => "слушателей",
    };
    format!("{n} {word} в месяц")
}

/// Слушать все треки исполнителя: список догружается целиком в фоне.
pub fn play_all() {
    let ctx = ST.with(|s| {
        let st = s.borrow();
        let st = st.as_ref()?;
        if st.id.is_empty() {
            return None;
        }
        Some((st.api.clone(), st.player.clone(), st.id.clone(), st.name.clone()))
    });
    let Some((api, player, id, name)) = ctx else { return };
    if player.state().status != Status::Ready {
        log("исполнитель: аккаунт ещё не готов");
        return;
    }
    log(format!("исполнитель: слушаем «{name}»"));

    let spawned = std::thread::Builder::new().name("artist-tracks".into()).spawn(move || {
        match api.artist_tracks(&id) {
            Ok(tracks) if !tracks.is_empty() => {
                let _ = slint::invoke_from_event_loop(move || {
                    if !ST.with(|s| s.borrow().as_ref().is_some_and(|st| st.id == id)) {
                        return;
                    }
                    player.send(Cmd::PlayList {
                        source: Source::List { kind: ListKind::Artist, id: id.clone(), title: name.clone() },
                        tracks,
                        start: 0,
                        after: After::Wave(Source::Wave),
                    });
                    // `PlayList` только наполняет очередь; играть начинает `Resume`.
                    player.send(Cmd::Resume);
                });
            }
            Ok(_) => log("исполнитель: нет треков"),
            Err(e) => log(format!("исполнитель: {e}")),
        }
    });
    if let Err(e) = spawned {
        log(format!("исполнитель: поток не запустился: {e}"));
    }
}

/// Играть популярный трек с указанного индекса.
pub fn play_track(index: i32) {
    let ctx = ST.with(|s| {
        let st = s.borrow();
        let st = st.as_ref()?;
        let start = index.max(0) as usize;
        let tracks = st.popular.clone();
        if st.id.is_empty() || start >= tracks.len() {
            return None;
        }
        Some((st.player.clone(), tracks, st.id.clone(), st.name.clone(), start))
    });
    let Some((player, tracks, id, name, start)) = ctx else { return };
    if player.state().status != Status::Ready {
        log("исполнитель: аккаунт ещё не готов");
        return;
    }
    log(format!("исполнитель: играем «{}»", tracks[start].title));
    player.send(Cmd::PlayList {
        source: Source::List { kind: ListKind::Artist, id, title: name },
        tracks,
        start,
        after: After::Wave(Source::Wave),
    });
    player.send(Cmd::Resume);
}

/// Открыть альбом: страница артиста закрывается, вкладка — коллекция.
pub fn open_album(index: i32) {
    let pick = ST.with(|s| {
        let st = s.borrow();
        let st = st.as_ref()?;
        st.albums.get(index.max(0) as usize).cloned()
    });
    let Some((id, title)) = pick else { return };
    let ui = ST.with(|s| s.borrow().as_ref().and_then(|st| st.ui.upgrade()));
    let Some(ui) = ui else { return };
    close();
    ui.set_tab(1);
    crate::collection::open_album(&id, &title);
}

/// Перейти к похожему исполнителю: он добавляется в стек.
pub fn open_similar(index: i32) {
    let pick = ST.with(|s| {
        let st = s.borrow();
        let st = st.as_ref()?;
        st.similar.get(index.max(0) as usize).map(|(id, _)| id.clone())
    });
    if let Some(id) = pick {
        open(&id);
    }
}
