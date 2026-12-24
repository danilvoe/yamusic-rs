//! Поиск: треки, исполнители, альбомы, плейлисты, подкасты и выпуски.
//!
//! Запрос уходит в фоновый поток, обложки — через общий кэш `Images`.
//! Результаты хранятся здесь же, чтобы индекс строки в UI совпадал с
//! действием при нажатии. Поздние ответы отбрасываются по номеру запроса,
//! а поздние обложки — по тому же номеру и id строки.

use crate::api::{self, Api, Track};
use crate::config::log;
use crate::images::Images;
use crate::player::{After, Cmd, ListKind, Player, Source, Status};
use crate::{App, HomeRow};
use slint::{ComponentHandle, Image, Model, ModelRc, VecModel};
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

#[derive(Clone, Copy)]
enum TrackList {
    Tracks,
    Episodes,
}

#[derive(Clone)]
enum Action {
    Track { list: TrackList, index: usize },
    HistoryTrack(Box<Track>),
    Artist(String),
    Album { id: String, title: String },
    Playlist { uid: String, kind: String, title: String },
    Card { target: String, title: String },
}

type HistoryRows = (Vec<HomeRow>, Vec<Option<Action>>, Vec<(usize, String)>);

#[derive(Clone, Copy)]
enum CoverKind {
    Search(u64),
    History(u64),
}

struct St {
    ui: slint::Weak<App>,
    api: Arc<Api>,
    images: Images,
    player: Player,
    /// Номер последнего поискового запроса.
    seq: u64,
    /// Номер загрузки стартовой страницы/истории.
    landing_seq: u64,
    tracks: Vec<Track>,
    episodes: Vec<Track>,
    history: Vec<api::SearchHistoryEntry>,
    landing_loaded: bool,
    landing_loading: bool,
    actions: Vec<Option<Action>>,
    model: Option<Rc<VecModel<HomeRow>>>,
}

thread_local! {
    static ST: RefCell<Option<St>> = const { RefCell::new(None) };
}

/// Номера запросов общие для всех сессий: после повторного входа ответ старого
/// аккаунта не должен совпасть с номером нового запроса.
static SEQ: AtomicU64 = AtomicU64::new(0);

fn next_seq() -> u64 {
    SEQ.fetch_add(1, Ordering::SeqCst) + 1
}

/// Подключить поиск к окну. Вызывается на UI-потоке после входа в аккаунт.
pub fn start(ui: &App, api: Arc<Api>, images: Images, player: Player) {
    ST.with(|s| {
        *s.borrow_mut() = Some(St {
            ui: ui.as_weak(),
            api,
            images,
            player,
            seq: next_seq(),
            landing_seq: next_seq(),
            tracks: Vec::new(),
            episodes: Vec::new(),
            history: Vec::new(),
            landing_loaded: false,
            landing_loading: false,
            actions: Vec::new(),
            model: None,
        });
    });
    reset(ui);
}

/// Очистить поле, список и ошибку, не трогая сохранённый `Api`.
fn reset(ui: &App) {
    ui.set_search_query("".into());
    ui.set_search_rows(ModelRc::default());
    ui.set_search_loading(false);
    ui.set_search_error("".into());
    ui.set_search_done(false);
}

/// Токен продлён: следующие запросы пойдут с новым ключом.
pub fn set_api(api: Arc<Api>) {
    ST.with(|s| {
        if let Some(st) = s.borrow_mut().as_mut() {
            st.api = api;
        }
    });
}

/// Продление прошло: повторить запрос, упавший из-за просроченного токена.
pub fn retry_failed() {
    let snap = ST.with(|s| {
        let slot = s.borrow();
        let st = slot.as_ref()?;
        let ui = st.ui.upgrade()?;
        Some((st.ui.clone(), ui.get_search_query().to_string(), !ui.get_search_error().is_empty()))
    });
    let Some((weak, query, error)) = snap else { return };
    if !error {
        return;
    }
    let Some(ui) = weak.upgrade() else { return };
    if query.trim().is_empty() {
        ui.set_search_error("".into());
        reload_landing();
    } else {
        submit(query);
    }
}

/// Открыта вкладка поиска: для пустого поля показать историю.
pub fn shown() {
    let empty = ST.with(|s| {
        let slot = s.borrow();
        let st = slot.as_ref()?;
        let ui = st.ui.upgrade()?;
        Some(ui.get_search_query().trim().is_empty())
    })
    .unwrap_or(true);
    if empty {
        show_history();
    }
}

/// Пользователь изменил строку поиска. Очистка возвращает историю.
pub fn edited(text: String) {
    if text.trim().is_empty() {
        show_history();
    }
}

/// Показать историю поиска при пустом запросе.
fn show_history() {
    let snap = ST.with(|s| {
        let mut slot = s.borrow_mut();
        let st = slot.as_mut()?;
        // Старый поиск больше не должен перерисовать экран после очистки поля.
        st.seq = next_seq();
        Some((st.ui.clone(), st.landing_loaded, st.landing_loading))
    });
    let Some((weak, loaded, loading)) = snap else { return };
    let Some(ui) = weak.upgrade() else { return };
    ui.set_search_query("".into());
    ui.set_search_error("".into());
    ui.set_search_done(false);
    if loaded {
        ui.set_search_loading(false);
        apply_history_rows();
    } else if loading {
        ui.set_search_loading(true);
        ui.set_search_rows(ModelRc::default());
    } else {
        ui.set_search_loading(true);
        ui.set_search_rows(ModelRc::default());
        load_landing();
    }
}

fn load_landing() {
    let snap = ST.with(|s| {
        let mut slot = s.borrow_mut();
        let st = slot.as_mut()?;
        st.landing_seq = next_seq();
        st.landing_loading = true;
        Some((st.api.clone(), st.landing_seq))
    });
    let Some((api, seq)) = snap else { return };
    let spawned = std::thread::Builder::new().name("search-landing".into()).spawn(move || {
        let res = api.search_landing();
        let _ = slint::invoke_from_event_loop(move || apply_landing(seq, res));
    });
    if let Err(e) = spawned {
        log(format!("поиск: стартовая страница не запустилась: {e}"));
        apply_landing(seq, Err(format!("не удалось запустить загрузку: {e}")));
    }
}

fn reload_landing() {
    let weak = ST.with(|s| {
        let mut slot = s.borrow_mut();
        let st = slot.as_mut()?;
        st.landing_loaded = false;
        st.landing_loading = false;
        Some(st.ui.clone())
    });
    let Some(ui) = weak.and_then(|w| w.upgrade()) else { return };
    ui.set_search_loading(true);
    ui.set_search_error("".into());
    ui.set_search_rows(ModelRc::default());
    load_landing();
}

fn apply_landing(seq: u64, res: Result<api::SearchLanding, String>) {
    let snap = ST.with(|s| {
        let mut slot = s.borrow_mut();
        let st = slot.as_mut()?;
        if st.landing_seq != seq {
            return None;
        }
        st.landing_loading = false;
        st.landing_loaded = true;
        match res {
            Ok(landing) => {
                st.history = landing.history;
                Some((st.ui.clone(), Ok(())))
            }
            Err(e) => {
                st.history.clear();
                Some((st.ui.clone(), Err(e)))
            }
        }
    });
    let Some((weak, result)) = snap else { return };
    let Some(ui) = weak.upgrade() else { return };
    ui.set_search_loading(false);
    if let Err(e) = result {
        log(format!("поиск: история не загрузилась: {e}"));
        crate::session::note_error(&e);
        ui.set_search_error(crate::netmsg::friendly(&format!("Не удалось загрузить историю поиска: {e}")).into());
        ui.set_search_rows(ModelRc::default());
        return;
    }
    if ui.get_search_query().trim().is_empty() {
        apply_history_rows();
    }
}

fn card_subtitle(c: &api::Card) -> String {
    if !c.subtitle.is_empty() {
        return c.subtitle.clone();
    }
    if !c.year.is_empty() {
        return c.year.clone();
    }
    for line in &c.lines {
        if !line.is_empty() {
            return line.clone();
        }
    }
    String::new()
}

fn apply_history_rows() {
    let px = ST.with(|s| s.borrow().as_ref().and_then(|st| st.ui.upgrade()).map(|ui| cover_px(&ui)).unwrap_or(52));
    let snap = ST.with(|s| {
        let mut slot = s.borrow_mut();
        let st = slot.as_mut()?;
        let seq = st.landing_seq;
        let items = st.history.clone();
        let (rows, actions, jobs) = build_history_rows(&items, px);
        st.actions = actions;
        let model = Rc::new(VecModel::from(rows));
        st.model = Some(model.clone());
        Some((st.ui.clone(), st.images.clone(), model, jobs, seq))
    });
    let Some((weak, images, model, jobs, seq)) = snap else { return };
    let Some(ui) = weak.upgrade() else { return };
    ui.set_search_loading(false);
    ui.set_search_error("".into());
    ui.set_search_done(false);
    ui.set_search_rows(ModelRc::from(model.clone()));
    load_covers(weak, images, model, jobs, px, CoverKind::History(seq));
}

/// Карточки стартового поиска без обложек; возвращает строки, действия и пары
/// (индекс строки, URL обложки) для фоновой загрузки.
fn build_history_rows(items: &[api::SearchHistoryEntry], px: u32) -> HistoryRows {
    let mut rows = Vec::new();
    let mut actions = Vec::new();
    let mut jobs = Vec::new();
    for item in items {
        match item {
            api::SearchHistoryEntry::Track(t) => {
                let subtitle = if t.artists.is_empty() { t.album_title.clone() } else { t.artists.clone() };
                let i = rows.len();
                if let Some(url) = t.cover_url(px) {
                    jobs.push((i, url));
                }
                rows.push(HomeRow {
                    heading: false,
                    title: t.title.clone().into(),
                    subtitle: subtitle.into(),
                    cover: Image::default(),
                    explicit: t.explicit,
                    menuable: true,
                });
                actions.push(Some(Action::HistoryTrack(Box::new(t.clone()))));
            }
            api::SearchHistoryEntry::Card(c) => {
                let i = rows.len();
                if let Some(url) = c.covers.first() {
                    jobs.push((i, api::pic(url, px)));
                }
                rows.push(HomeRow {
                    heading: false,
                    title: c.title.clone().into(),
                    subtitle: card_subtitle(c).into(),
                    cover: Image::default(),
                    explicit: c.explicit,
                    menuable: false,
                });
                actions.push(Some(Action::Card { target: c.target.clone(), title: c.title.clone() }));
            }
        }
    }
    (rows, actions, jobs)
}

fn cover_px(ui: &App) -> u32 {
    (52.0 * ui.window().scale_factor()).round().max(1.0) as u32
}

/// Выполнить поиск. Пустой запрос возвращает историю.
pub fn submit(text: String) {
    let text = text.trim().to_string();
    if text.is_empty() {
        show_history();
        return;
    }

    let snap = ST.with(|s| {
        let mut slot = s.borrow_mut();
        let st = slot.as_mut()?;
        st.seq = next_seq();
        st.tracks.clear();
        st.episodes.clear();
        st.actions.clear();
        Some((st.seq, st.api.clone(), st.ui.clone()))
    });
    let Some((seq, api, weak)) = snap else { return };

    if let Some(ui) = weak.upgrade() {
        ui.set_search_query(text.clone().into());
        ui.set_search_rows(ModelRc::default());
        ui.set_search_loading(true);
        ui.set_search_error("".into());
        ui.set_search_done(false);
    }
    log(format!("поиск: «{text}»"));

    let spawned = std::thread::Builder::new().name("search".into()).spawn(move || {
        let res = api.search(&text, "all");
        let _ = slint::invoke_from_event_loop(move || apply_search(seq, res));
    });
    if let Err(e) = spawned {
        log(format!("поиск: поток не запустился: {e}"));
        if let Some(ui) = weak.upgrade() {
            ui.set_search_loading(false);
            ui.set_search_done(true);
            ui.set_search_error("Не удалось запустить поиск".into());
        }
    }
}

fn apply_search(seq: u64, res: Result<api::Search, String>) {
    let snap = ST.with(|s| {
        let mut slot = s.borrow_mut();
        let st = slot.as_mut()?;
        if st.seq != seq {
            return None;
        }
        Some((st.ui.clone(), st.images.clone()))
    });
    let Some((weak, images)) = snap else { return };
    let Some(ui) = weak.upgrade() else { return };
    ui.set_search_loading(false);
    ui.set_search_done(true);

    let r = match res {
        Ok(r) => r,
        Err(e) => {
            let message = format!("Поиск не удался: {e}");
            log(format!("поиск: {message}"));
            crate::session::note_error(&message);
            ui.set_search_error(crate::netmsg::friendly(&message).into());
            return;
        }
    };
    ui.set_search_error("".into());

    let mut rows = Vec::new();
    let mut actions = Vec::new();
    let mut jobs = Vec::new();
    let px = cover_px(&ui);

    if !r.tracks.is_empty() {
        rows.push(heading("Треки"));
        actions.push(None);
        for (i, t) in r.tracks.iter().take(10).enumerate() {
            if let Some(url) = t.cover_url(px) {
                jobs.push((rows.len(), url));
            }
            rows.push(track_row(t));
            actions.push(Some(Action::Track { list: TrackList::Tracks, index: i }));
        }
    }
    if !r.artists.is_empty() {
        rows.push(heading("Исполнители"));
        actions.push(None);
        for a in &r.artists {
            let i = rows.len();
            if let Some(cover) = &a.cover {
                jobs.push((i, api::pic(cover, px)));
            }
            rows.push(HomeRow {
                heading: false,
                title: a.name.clone().into(),
                subtitle: "Исполнитель".into(),
                cover: Image::default(),
                explicit: false,
                menuable: false,
            });
            actions.push(Some(Action::Artist(a.id.clone())));
        }
    }
    if !r.albums.is_empty() {
        rows.push(heading("Альбомы"));
        actions.push(None);
        for a in &r.albums {
            let i = rows.len();
            if let Some(cover) = &a.cover {
                jobs.push((i, api::pic(cover, px)));
            }
            rows.push(album_row(a));
            actions.push(Some(Action::Album { id: a.id.clone(), title: a.title.clone() }));
        }
    }
    if !r.playlists.is_empty() {
        rows.push(heading("Плейлисты"));
        actions.push(None);
        for p in &r.playlists {
            let i = rows.len();
            if let Some(cover) = p.covers.first() {
                jobs.push((i, api::pic(cover, px)));
            }
            let subtitle = if !p.description.is_empty() {
                p.description.clone()
            } else if p.track_count > 0 {
                crate::fmt::tracks_word(p.track_count)
            } else {
                String::new()
            };
            rows.push(HomeRow {
                heading: false,
                title: p.title.clone().into(),
                subtitle: subtitle.into(),
                cover: Image::default(),
                explicit: false,
                menuable: false,
            });
            actions.push(Some(Action::Playlist {
                uid: p.uid.clone(),
                kind: p.kind.clone(),
                title: p.title.clone(),
            }));
        }
    }
    if !r.podcasts.is_empty() {
        rows.push(heading("Подкасты и книги"));
        actions.push(None);
        for a in &r.podcasts {
            let i = rows.len();
            if let Some(cover) = &a.cover {
                jobs.push((i, api::pic(cover, px)));
            }
            rows.push(album_row(a));
            actions.push(Some(Action::Album { id: a.id.clone(), title: a.title.clone() }));
        }
    }
    if !r.podcast_episodes.is_empty() {
        rows.push(heading("Выпуски"));
        actions.push(None);
        for (i, t) in r.podcast_episodes.iter().take(10).enumerate() {
            if let Some(url) = t.cover_url(px) {
                jobs.push((rows.len(), url));
            }
            rows.push(track_row(t));
            actions.push(Some(Action::Track { list: TrackList::Episodes, index: i }));
        }
    }
    if rows.is_empty() {
        ui.set_search_done(true);
        return;
    }

    let model = Rc::new(VecModel::from(rows));
    ST.with(|s| {
        let mut slot = s.borrow_mut();
        let Some(st) = slot.as_mut().filter(|st| st.seq == seq) else { return };
        st.tracks = r.tracks;
        st.episodes = r.podcast_episodes;
        st.actions = actions;
        st.model = Some(model.clone());
    });
    ui.set_search_rows(ModelRc::from(model.clone()));
    load_covers(weak, images, model, jobs, px, CoverKind::Search(seq));
}

fn heading(title: &str) -> HomeRow {
    HomeRow {
        heading: true,
        title: title.into(),
        subtitle: "".into(),
        cover: Image::default(),
        explicit: false,
        menuable: false,
    }
}

fn track_row(t: &Track) -> HomeRow {
    HomeRow {
        heading: false,
        title: t.title.clone().into(),
        subtitle: if t.artists.is_empty() { t.album_title.clone() } else { t.artists.clone() }.into(),
        cover: Image::default(),
        explicit: t.explicit,
        menuable: true,
    }
}

fn album_row(a: &api::Album) -> HomeRow {
    let subtitle = if a.artists.is_empty() { "Подкаст или книга".to_string() } else { a.artists.clone() };
    HomeRow {
        heading: false,
        title: a.title.clone().into(),
        subtitle: subtitle.into(),
        cover: Image::default(),
        explicit: false,
        menuable: false,
    }
}

fn load_covers(
    weak: slint::Weak<App>,
    images: Images,
    model: Rc<VecModel<HomeRow>>,
    jobs: Vec<(usize, String)>,
    px: u32,
    kind: CoverKind,
) {
    for (i, url) in jobs {
        let model = model.clone();
        let weak = weak.clone();
        images.get(&url, px, move |img| {
            let current = ST.with(|s| {
                let slot = s.borrow();
                let Some(st) = slot.as_ref() else { return false };
                match kind {
                    CoverKind::Search(seq) => st.seq == seq,
                    CoverKind::History(seq) => st.landing_seq == seq,
                }
            });
            if !current || weak.upgrade().is_none() {
                return;
            }
            if let Some(mut row) = model.row_data(i) {
                row.cover = img.clone();
                model.set_row_data(i, row);
            }
        });
    }
}

fn action(index: i32) -> Option<(Action, slint::Weak<App>, Player)> {
    ST.with(|s| {
        let st = s.borrow();
        let st = st.as_ref()?;
        let action = st.actions.get(index.max(0) as usize)?.clone()?;
        Some((action, st.ui.clone(), st.player.clone()))
    })
}

/// Нажатие строки результатов или истории.
pub fn activate(index: i32) {
    let Some((act, weak, player)) = action(index) else { return };
    let Some(ui) = weak.upgrade() else { return };
    match act {
        Action::Track { list, index } => {
            if player.state().status != Status::Ready {
                log("поиск: аккаунт ещё не готов");
                return;
            }
            let (tracks, title) = ST.with(|s| {
                let st = s.borrow();
                let st = match st.as_ref() {
                    Some(st) => st,
                    None => return (Vec::new(), "Поиск".to_string()),
                };
                match list {
                    TrackList::Tracks => (st.tracks.clone(), "Поиск".to_string()),
                    TrackList::Episodes => (st.episodes.clone(), "Выпуски".to_string()),
                }
            });
            if index >= tracks.len() {
                return;
            }
            log(format!("поиск: играем «{}»", tracks[index].title));
            player.send(Cmd::PlayList {
                source: Source::List { kind: ListKind::Tracks, id: "search".into(), title },
                tracks,
                start: index,
                after: After::Wave(Source::Wave),
            });
            player.send(Cmd::Resume);
        }
        Action::HistoryTrack(t) => {
            if player.state().status != Status::Ready {
                log("поиск: аккаунт ещё не готов");
                return;
            }
            log(format!("поиск: играем из истории «{}»", t.title));
            player.send(Cmd::PlayList {
                source: Source::List {
                    kind: ListKind::Tracks,
                    id: "search-history".into(),
                    title: "История поиска".into(),
                },
                tracks: vec![*t],
                start: 0,
                after: After::Wave(Source::Wave),
            });
            player.send(Cmd::Resume);
        }
        Action::Artist(id) => {
            if !id.is_empty() {
                crate::artist::open(&id);
            }
        }
        Action::Album { id, title } => {
            if !id.is_empty() {
                ui.set_tab(1);
                crate::collection::open_album(&id, &title);
            }
        }
        Action::Playlist { uid, kind, title } => {
            if !uid.is_empty() && !kind.is_empty() {
                ui.set_tab(1);
                crate::collection::open_playlist(&uid, &kind, &title);
            }
        }
        Action::Card { target, title } => open_card_target(&ui, &target, &title),
    }
}

fn open_card_target(ui: &App, target: &str, title: &str) {
    let target = target.trim();
    if let Some(id) = target.strip_prefix("artist:") {
        if !id.is_empty() {
            crate::artist::open(id);
        }
    } else if let Some(id) = target.strip_prefix("album:") {
        if !id.is_empty() {
            ui.set_tab(1);
            crate::collection::open_album(id, title);
        }
    } else if let Some(rest) = target.strip_prefix("playlist:") {
        if let Some((uid, kind)) = rest.rsplit_once(':') {
            if !uid.is_empty() && !kind.is_empty() {
                ui.set_tab(1);
                crate::collection::open_playlist(uid, kind, title);
            }
        }
    } else if let Some(url) = target.strip_prefix("url:") {
        if !url.is_empty() {
            crate::sys::open_url(url);
        }
    } else {
        log(format!("поиск: цель не поддержана ({target})"));
    }
}

/// Шторка действий для трека из результатов поиска или истории.
pub fn menu(index: i32) {
    let pick = ST.with(|s| {
        let st = s.borrow();
        let st = st.as_ref()?;
        match st.actions.get(index.max(0) as usize)?.clone()? {
            Action::Track { list, index } => match list {
                TrackList::Tracks => st.tracks.get(index).cloned(),
                TrackList::Episodes => st.episodes.get(index).cloned(),
            },
            Action::HistoryTrack(t) => Some(*t),
            _ => None,
        }
    });
    let Some(track) = pick else { return };
    let weak = ST.with(|s| s.borrow().as_ref().map(|st| st.ui.clone()));
    if let Some(ui) = weak.and_then(|w| w.upgrade()) {
        crate::track_menu::open_track(&ui, track);
    }
}

/// Очистить историю поиска на сервере и в списке.
pub fn clear_history() {
    let snap = ST.with(|s| {
        let mut slot = s.borrow_mut();
        let st = slot.as_mut()?;
        let uid = st.player.state().uid.trim().to_string();
        if uid.is_empty() {
            return None;
        }
        let seq = st.landing_seq;
        Some((st.ui.clone(), st.api.clone(), uid, seq))
    });
    let Some((weak, api, uid, seq)) = snap else {
        if let Some(ui) = ST.with(|s| s.borrow().as_ref().and_then(|st| st.ui.upgrade())) {
            log("поиск: пустой uid, история не очищена");
            crate::show_toast(&ui, "Подключаемся к аккаунту, попробуйте ещё раз");
        }
        return;
    };
    let spawned = std::thread::Builder::new().name("search-history-clear".into()).spawn(move || {
        let res = api.clear_search_history(&uid);
        let _ = slint::invoke_from_event_loop(move || {
            let current = ST.with(|s| s.borrow().as_ref().is_some_and(|st| st.landing_seq == seq));
            if !current {
                return;
            }
            let weak = ST.with(|s| s.borrow().as_ref().map(|st| st.ui.clone()));
            let Some(ui) = weak.and_then(|w| w.upgrade()) else { return };
            match res {
                Ok(()) => {
                    ST.with(|s| {
                        if let Some(st) = s.borrow_mut().as_mut() {
                            st.history.clear();
                        }
                    });
                    if ui.get_search_query().trim().is_empty() {
                        apply_history_rows();
                    }
                    log("поиск: история очищена");
                    crate::show_toast(&ui, "История удалена");
                }
                Err(e) => {
                    log(format!("поиск: не удалось очистить историю: {e}"));
                    crate::session::note_error(&e);
                    crate::show_toast(&ui, &format!("Не удалось очистить историю: {}", crate::netmsg::friendly(&e)));
                }
            }
        });
    });
    if let Err(e) = spawned {
        log(format!("поиск: поток очистки истории не запустился: {e}"));
        if let Some(ui) = weak.upgrade() {
            crate::show_toast(&ui, "Не удалось очистить историю");
        }
    }
}

/// Выход из аккаунта: отменить поздние ответы и очистить экран.
pub fn clear() {
    let weak = ST.with(|s| {
        let mut slot = s.borrow_mut();
        let st = slot.as_mut()?;
        st.seq = next_seq();
        st.landing_seq = next_seq();
        st.tracks.clear();
        st.episodes.clear();
        st.history.clear();
        st.landing_loaded = false;
        st.landing_loading = false;
        st.actions.clear();
        st.model = None;
        Some(st.ui.clone())
    });
    if let Some(ui) = weak.and_then(|w| w.upgrade()) {
        reset(&ui);
    }
}
