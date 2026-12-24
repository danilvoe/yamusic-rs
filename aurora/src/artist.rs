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
/// Обложки полного списка: сотни картинок разом не нужны.
const COVER_ROWS: usize = 60;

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
    /// Полные списки для подстраниц «Все треки» и «Все альбомы».
    all_tracks: Vec<Track>,
    all_album_cards: Vec<Card>,
    all_albums: Vec<(String, String)>,
    /// 0 — основная страница, 1 — все треки, 2 — все альбомы.
    view: i32,
    liked: bool,
    list_loading: bool,
    list_error: String,
    all_seq: u64,
    /// Модели строк храним, чтобы подставлять обложки из кэша.
    track_model: Option<Rc<VecModel<Row>>>,
    album_model: Option<Rc<VecModel<Row>>>,
    similar_model: Option<Rc<VecModel<Row>>>,
    all_track_model: Option<Rc<VecModel<Row>>>,
    all_album_model: Option<Rc<VecModel<Row>>>,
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
            all_tracks: Vec::new(),
            all_album_cards: Vec::new(),
            all_albums: Vec::new(),
            view: 0,
            liked: false,
            list_loading: false,
            list_error: String::new(),
            all_seq: next_seq(),
            track_model: None,
            album_model: None,
            similar_model: None,
            all_track_model: None,
            all_album_model: None,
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
    ui.set_artist_view(0);
    ui.set_artist_liked(false);
    ui.set_artist_pinned(false);
    ui.set_artist_list_loading(false);
    ui.set_artist_list_error("".into());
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
            .is_some_and(|ui| !ui.get_artist_error().is_empty() || !ui.get_artist_list_error().is_empty())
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
        st.all_tracks.clear();
        st.all_album_cards.clear();
        st.all_albums.clear();
        st.view = 0;
        st.liked = false;
        st.list_loading = false;
        st.list_error.clear();
        st.track_model = None;
        st.album_model = None;
        st.similar_model = None;
        st.all_track_model = None;
        st.all_album_model = None;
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

/// «Назад» с подстраницы «Все треки»/«Все альбомы»: вернуться к карточке
/// исполнителя, не трогая стек похожих.
pub fn view_back() {
    let snap = ST.with(|s| {
        let mut slot = s.borrow_mut();
        let st = slot.as_mut()?;
        if st.view == 0 {
            return None;
        }
        st.view = 0;
        st.list_loading = false;
        st.list_error.clear();
        Some((st.ui.clone(), st.track_model.clone(), st.album_model.clone()))
    });
    let Some((weak, track_model, album_model)) = snap else { return };
    let Some(ui) = weak.upgrade() else { return };
    ui.set_artist_view(0);
    ui.set_artist_list_loading(false);
    ui.set_artist_list_error("".into());
    ui.set_artist_tracks(track_model.map_or_else(ModelRc::default, ModelRc::from));
    ui.set_artist_albums(album_model.map_or_else(ModelRc::default, ModelRc::from));
}

/// Показать полный список треков исполнителя.
pub fn show_all_tracks() {
    let snap = ST.with(|s| {
        let mut slot = s.borrow_mut();
        let st = slot.as_mut()?;
        if st.id.is_empty() {
            return None;
        }
        st.view = 1;
        st.list_loading = true;
        st.list_error.clear();
        st.all_seq = next_seq();
        Some((st.ui.clone(), st.images.clone(), st.api.clone(), st.id.clone(), st.all_seq, st.all_tracks.clone()))
    });
    let Some((weak, images, api, id, seq, cached)) = snap else { return };
    let Some(ui) = weak.upgrade() else { return };
    ui.set_artist_view(1);
    ui.set_artist_list_loading(true);
    ui.set_artist_list_error("".into());
    if !cached.is_empty() {
        show_tracks_all(&ui, &images, seq, &id, cached);
        return;
    }
    let spawned = std::thread::Builder::new().name("artist-all-tracks".into()).spawn(move || {
        let res = api.artist_tracks(&id);
        let _ = slint::invoke_from_event_loop(move || apply_all_tracks(seq, id, res));
    });
    if let Err(e) = spawned {
        finish_list_error(seq, 1, format!("Не удалось запустить загрузку: {e}"));
    }
}

/// Показать полный список альбомов исполнителя.
pub fn show_all_albums() {
    let snap = ST.with(|s| {
        let mut slot = s.borrow_mut();
        let st = slot.as_mut()?;
        if st.id.is_empty() {
            return None;
        }
        st.view = 2;
        st.list_loading = true;
        st.list_error.clear();
        st.all_seq = next_seq();
        Some((st.ui.clone(), st.images.clone(), st.api.clone(), st.id.clone(), st.all_seq, st.all_album_cards.clone()))
    });
    let Some((weak, images, api, id, seq, cached)) = snap else { return };
    let Some(ui) = weak.upgrade() else { return };
    ui.set_artist_view(2);
    ui.set_artist_list_loading(true);
    ui.set_artist_list_error("".into());
    if !cached.is_empty() {
        show_albums_all(&ui, &images, seq, &id, cached);
        return;
    }
    let spawned = std::thread::Builder::new().name("artist-all-albums".into()).spawn(move || {
        let res = all_albums(&api, &id);
        let _ = slint::invoke_from_event_loop(move || apply_all_albums(seq, id, res));
    });
    if let Err(e) = spawned {
        finish_list_error(seq, 2, format!("Не удалось запустить загрузку: {e}"));
    }
}

/// Повторить загрузку подстраницы.
pub fn retry_list() {
    let view = ST.with(|s| s.borrow().as_ref().map(|st| st.view).unwrap_or(0));
    match view {
        1 => show_all_tracks(),
        2 => show_all_albums(),
        _ => {}
    }
}

/// Поставить или снять лайк исполнителя. Состояние меняется сразу, запрос
/// уходит в фон; ошибка возвращает прежнюю кнопку.
pub fn toggle_like() {
    let snap = ST.with(|s| {
        let mut slot = s.borrow_mut();
        let st = slot.as_mut()?;
        if st.id.is_empty() {
            return None;
        }
        let next = !st.liked;
        st.liked = next;
        let uid = st.player.state().uid.trim().to_string();
        Some((st.ui.clone(), st.api.clone(), st.id.clone(), next, uid))
    });
    let Some((weak, api, id, next, uid)) = snap else { return };
    let Some(ui) = weak.upgrade() else { return };
    ui.set_artist_liked(next);
    if uid.is_empty() {
        ST.with(|s| {
            if let Some(st) = s.borrow_mut().as_mut() {
                if st.id == id {
                    st.liked = !next;
                }
            }
        });
        ui.set_artist_liked(!next);
        crate::show_toast(&ui, "Подключаемся к аккаунту, попробуйте ещё раз");
        return;
    }
    log(format!("исполнитель: {} в любимых", if next { "добавляем" } else { "убираем" }));
    let spawned = std::thread::Builder::new().name("artist-like".into()).spawn(move || {
        if let Err(e) = api.like_entity(&uid, "artists", &id, !next) {
            log(format!("исполнитель: лайк не сохранился: {e}"));
            let _ = slint::invoke_from_event_loop(move || {
                let current = ST.with(|s| {
                    let mut slot = s.borrow_mut();
                    let st = slot.as_mut()?;
                    if st.id != id || st.liked != next {
                        return None;
                    }
                    st.liked = !next;
                    Some(st.ui.clone())
                });
                if let Some(ui) = current.and_then(|w| w.upgrade()) {
                    ui.set_artist_liked(!next);
                    crate::show_toast(&ui, "Не удалось сохранить лайк");
                }
            });
        }
    });
    if let Err(e) = spawned {
        log(format!("исполнитель: поток лайка не запустился: {e}"));
    }
}

/// Цель закрепа открытой страницы: artist:ID.
pub(crate) fn pin_target() -> Option<String> {
    ST.with(|s| {
        let st = s.borrow();
        let st = st.as_ref()?;
        if st.id.is_empty() {
            None
        } else {
            Some(format!("artist:{}", st.id))
        }
    })
}

/// Закрепить или открепить открытого исполнителя.
pub fn toggle_pin() {
    let Some(target) = pin_target() else { return };
    crate::pins::toggle(&target);
}

/// «Моя волна» по исполнителю.
pub fn play_wave() {
    let snap = ST.with(|s| {
        let st = s.borrow();
        let st = st.as_ref()?;
        if st.id.is_empty() {
            return None;
        }
        Some((st.player.clone(), st.id.clone(), st.name.clone()))
    });
    let Some((player, id, name)) = snap else { return };
    if player.state().status != Status::Ready {
        log("исполнитель: аккаунт ещё не готов");
        return;
    }
    log(format!("исполнитель: волна по «{name}»"));
    player.send(Cmd::Wave(Source::Seed {
        station: format!("artist:{id}"),
        header: "Моя волна".into(),
        title: name,
    }));
    player.send(Cmd::Resume);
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
        st.all_tracks.clear();
        st.all_album_cards.clear();
        st.all_albums.clear();
        st.view = 0;
        st.liked = false;
        st.list_loading = false;
        st.list_error.clear();
        st.track_model = None;
        st.album_model = None;
        st.similar_model = None;
        st.all_track_model = None;
        st.all_album_model = None;
        st.all_seq = next_seq();
        Some((st.ui.clone(), st.api.clone(), st.seq, st.player.state().uid.trim().to_string()))
    });
    let Some((weak, api, seq, uid)) = request else { return };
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
        ui.set_artist_view(0);
        ui.set_artist_liked(false);
        ui.set_artist_list_loading(false);
        ui.set_artist_list_error("".into());
    }

    let current = id.clone();
    let spawned = std::thread::Builder::new().name("artist".into()).spawn(move || {
        let res = api.artist_full(&id);
        // Состояние лайка не приходит в карточке артиста: сверяем с коллекцией.
        let liked = if uid.is_empty() { false } else { api.liked_artists(&uid).is_ok_and(|v| v.iter().any(|a| a.id == id)) };
        let _ = slint::invoke_from_event_loop(move || apply(seq, id, res, liked));
    });
    if let Err(e) = spawned {
        finish_error(seq, &current, format!("Не удалось запустить загрузку: {e}"));
    }
}

/// Ответ фонового потока: применить, если страница всё ещё та же.
fn apply(seq: u64, id: String, res: crate::api::Res<ArtistFull>, liked: bool) {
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
            subtitle: crate::track_artists(t).into(),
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
        st.liked = liked;
        st.view = 0;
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
    ui.set_artist_liked(liked);
    ui.set_artist_pinned(pin_target().as_deref().is_some_and(crate::pins::is_pinned));
    ui.set_artist_view(0);
    ui.set_artist_list_loading(false);
    ui.set_artist_list_error("".into());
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
    ui.set_artist_error(crate::netmsg::friendly(&message).into());
    ui.set_artist_tracks(ModelRc::default());
    ui.set_artist_albums(ModelRc::default());
    ui.set_artist_similar(ModelRc::default());
    ui.set_artist_list_loading(false);
    ui.set_artist_list_error("".into());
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

/// Обложка строки: 52 dp с запасом на масштаб, как в коллекции.
fn cover_px(ui: &App) -> u32 {
    (52.0 * ui.window().scale_factor()).round().max(1.0) as u32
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

/// Все альбомы: студийные, основные и сборники, без дублей.
fn all_albums(api: &Api, id: &str) -> Result<Vec<Card>, String> {
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for path in ["discography-albums", "direct-albums", "also-albums"] {
        match api.artist_albums(id, path) {
            Ok(cards) => {
                for card in cards {
                    let Some(album) = card.target.strip_prefix("album:").map(str::to_string) else { continue };
                    if seen.insert(album) {
                        out.push(card);
                    }
                }
            }
            Err(e) => log(format!("исполнитель: альбомы {path}: {e}")),
        }
    }
    Ok(out)
}

/// Поздний ответ подстраницы не должен попасть на другую страницу.
fn is_all_current(seq: u64, id: &str, view: i32) -> bool {
    ST.with(|s| {
        let slot = s.borrow();
        let Some(st) = slot.as_ref() else { return false };
        st.all_seq == seq && st.id == id && st.view == view
    })
}

fn apply_all_tracks(seq: u64, id: String, res: Result<Vec<Track>, String>) {
    let out = ST.with(|s| {
        let mut slot = s.borrow_mut();
        let st = slot.as_mut()?;
        if st.all_seq != seq || st.id != id || st.view != 1 {
            return None;
        }
        st.list_loading = false;
        match res {
            Ok(mut tracks) => {
                let mut seen = HashSet::new();
                tracks.retain(|t| seen.insert(t.id.clone()));
                st.all_tracks = tracks.clone();
                Some((st.ui.clone(), st.images.clone(), Ok(tracks)))
            }
            Err(e) => {
                let message = format!("Не удалось загрузить все треки: {e}");
                st.list_error = message.clone();
                Some((st.ui.clone(), st.images.clone(), Err(message)))
            }
        }
    });
    let Some((weak, images, result)) = out else { return };
    let Some(ui) = weak.upgrade() else { return };
    match result {
        Ok(tracks) => show_tracks_all(&ui, &images, seq, &id, tracks),
        Err(message) => show_list_error(&ui, message),
    }
}

fn show_tracks_all(ui: &App, images: &Images, seq: u64, id: &str, tracks: Vec<Track>) {
    let px = cover_px(ui);
    let urls: Vec<Option<String>> = tracks.iter().map(|t| t.cover_url(px)).collect();
    let rows: Vec<Row> = tracks
        .iter()
        .map(|t| Row {
            title: t.title.clone().into(),
            subtitle: crate::track_artists(t).into(),
            cover: Image::default(),
            explicit: t.explicit,
            round: false,
        })
        .collect();
    let model = Rc::new(VecModel::from(rows));
    let stored = ST.with(|s| {
        let mut slot = s.borrow_mut();
        let Some(st) = slot.as_mut() else { return false };
        if st.all_seq != seq || st.id != id || st.view != 1 {
            return false;
        }
        st.list_loading = false;
        st.list_error.clear();
        st.all_track_model = Some(model.clone());
        true
    });
    if !stored {
        return;
    }
    ui.set_artist_list_loading(false);
    ui.set_artist_list_error("".into());
    ui.set_artist_tracks(ModelRc::from(model.clone()));
    load_all_covers(images, seq, id, 1, urls, px, model);
}

fn apply_all_albums(seq: u64, id: String, res: Result<Vec<Card>, String>) {
    let out = ST.with(|s| {
        let mut slot = s.borrow_mut();
        let st = slot.as_mut()?;
        if st.all_seq != seq || st.id != id || st.view != 2 {
            return None;
        }
        st.list_loading = false;
        match res {
            Ok(cards) => {
                st.all_albums = cards
                    .iter()
                    .filter_map(|c| c.target.strip_prefix("album:").map(|a| (a.to_string(), c.title.clone())))
                    .collect();
                st.all_album_cards = cards.clone();
                Some((st.ui.clone(), st.images.clone(), Ok(cards)))
            }
            Err(e) => {
                let message = format!("Не удалось загрузить альбомы: {e}");
                st.list_error = message.clone();
                Some((st.ui.clone(), st.images.clone(), Err(message)))
            }
        }
    });
    let Some((weak, images, result)) = out else { return };
    let Some(ui) = weak.upgrade() else { return };
    match result {
        Ok(cards) => show_albums_all(&ui, &images, seq, &id, cards),
        Err(message) => show_list_error(&ui, message),
    }
}

fn show_albums_all(ui: &App, images: &Images, seq: u64, id: &str, cards: Vec<Card>) {
    let px = cover_px(ui);
    let urls: Vec<Option<String>> = cards.iter().map(|c| c.covers.first().map(|uri| api::pic(uri, px))).collect();
    let rows: Vec<Row> = cards
        .iter()
        .map(|c| Row {
            title: c.title.clone().into(),
            subtitle: if c.year.is_empty() { "Альбом".to_string() } else { c.year.clone() }.into(),
            cover: Image::default(),
            explicit: false,
            round: false,
        })
        .collect();
    let model = Rc::new(VecModel::from(rows));
    let stored = ST.with(|s| {
        let mut slot = s.borrow_mut();
        let Some(st) = slot.as_mut() else { return false };
        if st.all_seq != seq || st.id != id || st.view != 2 {
            return false;
        }
        st.list_loading = false;
        st.list_error.clear();
        st.all_album_model = Some(model.clone());
        true
    });
    if !stored {
        return;
    }
    ui.set_artist_list_loading(false);
    ui.set_artist_list_error("".into());
    ui.set_artist_albums(ModelRc::from(model.clone()));
    load_all_covers(images, seq, id, 2, urls, px, model);
}

fn load_all_covers(images: &Images, seq: u64, id: &str, view: i32, urls: Vec<Option<String>>, px: u32, model: Rc<VecModel<Row>>) {
    let page = id.to_string();
    for (i, url) in urls.into_iter().take(COVER_ROWS).enumerate() {
        let Some(url) = url else { continue };
        let page = page.clone();
        let model = model.clone();
        images.get(&url, px, move |img| {
            if !is_all_current(seq, &page, view) {
                return;
            }
            let Some(mut row) = model.row_data(i) else { return };
            row.cover = img.clone();
            model.set_row_data(i, row);
        });
    }
}

fn finish_list_error(seq: u64, view: i32, message: String) {
    let weak = ST.with(|s| {
        let mut slot = s.borrow_mut();
        let st = slot.as_mut()?;
        if st.all_seq != seq || st.view != view {
            return None;
        }
        st.list_loading = false;
        st.list_error = message.clone();
        Some(st.ui.clone())
    });
    if let Some(ui) = weak.and_then(|w| w.upgrade()) {
        show_list_error(&ui, message);
    }
}

fn show_list_error(ui: &App, message: String) {
    log(format!("исполнитель: {message}"));
    crate::session::note_error(&message);
    ui.set_artist_list_loading(false);
    ui.set_artist_list_error(crate::netmsg::friendly(&message).into());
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
                    let current = ST.with(|s| {
                        let mut slot = s.borrow_mut();
                        let Some(st) = slot.as_mut() else { return false };
                        if st.id != id {
                            return false;
                        }
                        st.all_tracks = tracks.clone();
                        true
                    });
                    if !current {
                        return;
                    }
                    let after = After::Wave(Source::Seed {
                        station: format!("artist:{id}"),
                        header: "Моя волна".into(),
                        title: name.clone(),
                    });
                    player.send(Cmd::PlayList {
                        source: Source::List { kind: ListKind::Artist, id: id.clone(), title: name.clone() },
                        tracks,
                        start: 0,
                        after,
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

/// Шторка действий для трека из популярных или полного списка.
pub fn menu(index: i32) {
    let snap = ST.with(|s| {
        let st = s.borrow();
        let st = st.as_ref()?;
        let list = if st.view == 1 { &st.all_tracks } else { &st.popular };
        Some((st.ui.clone(), list.get(index.max(0) as usize)?.clone()))
    });
    let Some((weak, track)) = snap else { return };
    if let Some(ui) = weak.upgrade() {
        crate::track_menu::open_track(&ui, track);
    }
}

/// Играть популярный трек с указанного индекса.
pub fn play_track(index: i32) {
    let ctx = ST.with(|s| {
        let st = s.borrow();
        let st = st.as_ref()?;
        let start = index.max(0) as usize;
        let tracks = if st.view == 1 { st.all_tracks.clone() } else { st.popular.clone() };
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
        let list = if st.view == 2 { &st.all_albums } else { &st.albums };
        list.get(index.max(0) as usize).cloned()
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
