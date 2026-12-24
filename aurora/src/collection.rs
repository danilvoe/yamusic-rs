//! Коллекция: плейлисты, «Мне нравится», альбомы и любимые исполнители.
//!
//! Как и поиск, запросы уходят в фоновый поток, обложки идут через общий кэш
//! `Images`, а поздние ответы отбрасываются по номеру запроса. Индекс строки в
//! UI совпадает с индексом элемента в сохранённом списке: по нему открывается
//! плейлист, альбом или исполнитель и запускается трек.

use crate::api::{self, Api, Artist, Card, Track};
use crate::config::log;
use crate::images::Images;
use crate::player::{After, Cmd, ListKind, Player, Source, Status};
use crate::{App, Row};
use slint::{ComponentHandle, Image, Model, ModelRc, VecModel};
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

/// Вкладка «Мне нравится» в этом срезе показывает не больше 300 треков.
const LIKES_CAP: usize = 300;
/// Обложки грузим только для первых строк: 300 картинок разом не влезают в
/// лёгкий бюджет `Images`, а список не должен ждать декодирования.
const COVER_ROWS: usize = 60;
const PLAYLISTS_BLOCK: &str = "playlists-liked-and-playlists-created";
const ALBUMS_BLOCK: &str = "albums-liked-and-albums-presaved";

/// Источник открытой детали: плейлист или альбом. Помнит всё, что нужно
/// плееру, чтобы поставить треки в очередь как единый список.
#[derive(Clone)]
enum DetailSource {
    Playlist { uid: String, kind: String },
    Album { id: String },
}

impl DetailSource {
    /// Список для плеера: у плейлиста id — «uid:kind», у альбома — id.
    fn list(&self, title: String) -> Source {
        match self {
            Self::Playlist { uid, kind } => Source::List {
                kind: ListKind::Playlist,
                id: format!("{uid}:{kind}"),
                title,
            },
            Self::Album { id } => Source::List { kind: ListKind::Album, id: id.clone(), title },
        }
    }

    fn noun(&self) -> &'static str {
        match self {
            Self::Playlist { .. } => "плейлист",
            Self::Album { .. } => "альбом",
        }
    }
}

/// Открытая деталь. `tracks == None` — деталь ещё грузится (или упала).
struct Detail {
    source: DetailSource,
    title: String,
    tracks: Option<Vec<Track>>,
}

struct St {
    ui: slint::Weak<App>,
    api: Arc<Api>,
    images: Images,
    player: Player,
    /// Номер последнего запроса: ответы старых запросов не показываются.
    seq: u64,
    /// 0 — «Плейлисты», 1 — «Мне нравится», 2 — «Альбомы», 3 — «Артисты».
    segment: i32,
    /// Запрос уже в работе: таймер не должен запускать второй.
    busy: bool,
    /// Ошибка текущего экрана: после неё автоповтор из таймера не нужен.
    error: String,
    /// Плоский список карточек вместе с заголовком вкладки (для подписи).
    playlists: Option<Vec<(String, Card)>>,
    liked: Option<Vec<Track>>,
    albums: Option<Vec<(String, Card)>>,
    /// Любимые исполнители: строка открывает страницу артиста.
    artists: Option<Vec<Artist>>,
    detail: Option<Detail>,
    /// Идентификаторы показанных строк: сторож поздних обложек.
    view_ids: Vec<String>,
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

/// Подключить коллекцию к окну. Вызывается на UI-потоке после входа.
pub fn start(ui: &App, api: Arc<Api>, images: Images, player: Player) {
    ST.with(|s| {
        *s.borrow_mut() = Some(St {
            ui: ui.as_weak(),
            api,
            images,
            player,
            seq: next_seq(),
            segment: 0,
            busy: false,
            error: String::new(),
            playlists: None,
            liked: None,
            albums: None,
            artists: None,
            detail: None,
            view_ids: Vec::new(),
        });
    });
    reset_ui(ui);
}

fn reset_ui(ui: &App) {
    ui.set_collection_segment(0);
    ui.set_collection_rows(ModelRc::default());
    ui.set_collection_loading(false);
    ui.set_collection_error("".into());
    ui.set_collection_waiting(false);
    ui.set_collection_detail(false);
    sync_pin_flag(ui);
    ui.set_collection_title("".into());
}

/// Токен продлён: следующие запросы пойдут с новым ключом.
pub fn set_api(api: Arc<Api>) {
    ST.with(|s| {
        if let Some(st) = s.borrow_mut().as_mut() {
            st.api = api;
        }
    });
}

/// Продление прошло: повторить экран, упавший из-за просроченного токена.
pub fn retry_failed() {
    let failed = ST.with(|s| s.borrow().as_ref().is_some_and(|st| !st.error.is_empty()));
    if failed {
        retry();
    }
}

/// Загрузить выбранную вкладку, если данных ещё нет. Вызывается при открытии
/// вкладки и из общего таймера: так ожидание uid само заканчивается загрузкой.
pub fn ensure_loaded() {
    let snap = ST.with(|s| {
        let slot = s.borrow();
        let st = slot.as_ref()?;
        Some((
            st.ui.clone(),
            st.api.clone(),
            st.seq,
            st.segment,
            st.busy,
            !st.error.is_empty(),
            st.playlists.is_some(),
            st.liked.is_some(),
            st.albums.is_some(),
            st.artists.is_some(),
            st.detail.as_ref().map(|d| (d.source.clone(), d.tracks.is_some())),
            st.player.state().uid.trim().to_string(),
        ))
    });
    let Some((weak, api, seq, segment, busy, failed, has_playlists, has_liked, has_albums, has_artists, detail, uid)) = snap else {
        return;
    };
    if busy || failed {
        return;
    }
    let Some(ui) = weak.upgrade() else { return };

    // Деталь плейлиста или альбома не зависит от текущего пользователя.
    if let Some((source, loaded)) = detail {
        if !loaded {
            ui.set_collection_loading(true);
            ui.set_collection_error("".into());
            ui.set_collection_waiting(false);
            fetch_detail(seq, api, source);
        }
        return;
    }

    if segment == 0 || segment == 2 {
        let (has_items, which) =
            if segment == 0 { (has_playlists, Cards::Playlists) } else { (has_albums, Cards::Albums) };
        if !has_items {
            ui.set_collection_loading(true);
            ui.set_collection_error("".into());
            ui.set_collection_waiting(false);
            fetch_cards(seq, api, which);
        }
        return;
    }

    // Исполнители, как и лайки, ждут uid: `/users//...` недопустим.
    if segment == 3 {
        if has_artists {
            return;
        }
        if uid.is_empty() {
            ui.set_collection_loading(false);
            ui.set_collection_waiting(true);
            return;
        }
        ui.set_collection_loading(true);
        ui.set_collection_error("".into());
        ui.set_collection_waiting(false);
        fetch_artists(seq, api, uid);
        return;
    }

    if has_liked {
        return;
    }
    // `/users//...` недопустим: ждём, пока плеер получит uid, и повторим.
    if uid.is_empty() {
        ui.set_collection_loading(false);
        ui.set_collection_waiting(true);
        return;
    }
    ui.set_collection_loading(true);
    ui.set_collection_error("".into());
    ui.set_collection_waiting(false);
    fetch_likes(seq, api, uid);
}

/// Переключить сегмент. Кэш показывается сразу, без нового запроса.
pub fn segment(index: i32) {
    let index = index.clamp(0, 3);
    let mut ctx = None;
    ST.with(|s| {
        let mut slot = s.borrow_mut();
        let Some(st) = slot.as_mut() else { return };
        if st.segment == index && st.detail.is_none() {
            return;
        }
        st.segment = index;
        st.detail = None;
        st.seq = next_seq();
        st.busy = false;
        st.error.clear();
        st.view_ids.clear();
        let cached = match index {
            0 => st.playlists.clone().map(Cached::Cards),
            1 => st.liked.clone().map(Cached::Tracks),
            2 => st.albums.clone().map(Cached::Cards),
            _ => st.artists.clone().map(Cached::Artists),
        };
        ctx = Some((st.ui.clone(), st.images.clone(), st.seq, index, cached));
    });
    let Some((weak, images, seq, index, cached)) = ctx else { return };
    let Some(ui) = weak.upgrade() else { return };

    ui.set_collection_segment(index);
    ui.set_collection_detail(false);
    sync_pin_flag(&ui);
    ui.set_collection_title("".into());
    ui.set_collection_error("".into());
    ui.set_collection_waiting(false);

    match cached {
        Some(Cached::Cards(items)) => show_cards(&ui, &images, seq, &items),
        Some(Cached::Tracks(tracks)) => show_tracks(&ui, &images, seq, false, "", &tracks),
        Some(Cached::Artists(artists)) => show_artists(&ui, &images, seq, &artists),
        None => {
            ui.set_collection_rows(ModelRc::default());
            ui.set_collection_loading(true);
            ensure_loaded();
        }
    }
}

enum Cached {
    Cards(Vec<(String, Card)>),
    Tracks(Vec<Track>),
    Artists(Vec<Artist>),
}

/// Открыть плейлист, альбом или исполнителя по индексу строки текущего сегмента.
pub fn open(index: i32) {
    // Исполнитель открывается отдельной полноэкранной страницей, а не деталью
    // коллекции: `collection::open` в этом случае только передаёт управление.
    let artist = ST.with(|s| {
        let slot = s.borrow();
        let st = slot.as_ref()?;
        if st.segment != 3 || st.detail.is_some() {
            return None;
        }
        st.artists.as_ref()?.get(index.max(0) as usize).map(|a| a.id.clone())
    });
    if let Some(id) = artist {
        crate::artist::open(&id);
        return;
    }

    let snap = ST.with(|s| {
        let slot = s.borrow();
        let st = slot.as_ref()?;
        if st.detail.is_some() {
            return None;
        }
        let card = match st.segment {
            0 => st.playlists.as_ref()?.get(index.max(0) as usize)?.1.clone(),
            2 => st.albums.as_ref()?.get(index.max(0) as usize)?.1.clone(),
            _ => return None,
        };
        Some((st.ui.clone(), st.segment, card))
    });
    let Some((weak, segment, card)) = snap else { return };
    let source = if segment == 0 {
        let Some((uid, kind)) = parse_target(&card.target) else {
            log(format!("коллекция: плохой плейлист «{}»", card.target));
            return;
        };
        DetailSource::Playlist { uid, kind }
    } else {
        let Some(id) = parse_album_target(&card.target) else {
            log(format!("коллекция: плохой альбом «{}»", card.target));
            return;
        };
        DetailSource::Album { id }
    };
    let Some(ui) = weak.upgrade() else { return };

    let seq = next_seq();
    ST.with(|s| {
        let mut slot = s.borrow_mut();
        if let Some(st) = slot.as_mut() {
            st.seq = seq;
            st.busy = false;
            st.error.clear();
            st.view_ids.clear();
            st.detail = Some(Detail { source, title: card.title.clone(), tracks: None });
        }
    });

    ui.set_collection_detail(true);
    sync_pin_flag(&ui);
    ui.set_collection_title(card.title.clone().into());
    ui.set_collection_rows(ModelRc::default());
    ui.set_collection_loading(true);
    ui.set_collection_error("".into());
    ui.set_collection_waiting(false);
    ensure_loaded();
}

/// Открыть альбом со страницы исполнителя. Карточки в текущем списке нет,
/// поэтому деталь создаётся напрямую; треки подтянет обычный `ensure_loaded`.
pub fn open_album(id: &str, title: &str) {
    if id.is_empty() {
        return;
    }
    let seq = next_seq();
    let weak = ST.with(|s| {
        let mut slot = s.borrow_mut();
        let st = slot.as_mut()?;
        st.seq = seq;
        st.busy = false;
        st.error.clear();
        st.view_ids.clear();
        st.detail = Some(Detail {
            source: DetailSource::Album { id: id.to_string() },
            title: title.to_string(),
            tracks: None,
        });
        Some(st.ui.clone())
    });
    let Some(ui) = weak.and_then(|w| w.upgrade()) else { return };

    ui.set_collection_detail(true);
    sync_pin_flag(&ui);
    ui.set_collection_title(title.into());
    ui.set_collection_rows(ModelRc::default());
    ui.set_collection_loading(true);
    ui.set_collection_error("".into());
    ui.set_collection_waiting(false);
    ensure_loaded();
}

/// Открыть плейлист по uid/kind (например, из профиля). Как и `open_album`:
/// карточки в текущем списке может не быть, деталь создаётся напрямую.
pub fn open_playlist(uid: &str, kind: &str, title: &str) {
    if uid.is_empty() || kind.is_empty() {
        return;
    }
    let seq = next_seq();
    let weak = ST.with(|s| {
        let mut slot = s.borrow_mut();
        let st = slot.as_mut()?;
        st.seq = seq;
        st.busy = false;
        st.error.clear();
        st.view_ids.clear();
        st.detail = Some(Detail {
            source: DetailSource::Playlist { uid: uid.to_string(), kind: kind.to_string() },
            title: title.to_string(),
            tracks: None,
        });
        Some(st.ui.clone())
    });
    let Some(ui) = weak.and_then(|w| w.upgrade()) else { return };

    ui.set_collection_detail(true);
    sync_pin_flag(&ui);
    ui.set_collection_title(title.into());
    ui.set_collection_rows(ModelRc::default());
    ui.set_collection_loading(true);
    ui.set_collection_error("".into());
    ui.set_collection_waiting(false);
    ensure_loaded();
}

/// Цель закрепа открытой детали: album:ID или playlist:UID:KIND.
pub(crate) fn pin_target() -> Option<String> {
    ST.with(|s| {
        let st = s.borrow();
        let detail = st.as_ref()?.detail.as_ref()?;
        Some(match &detail.source {
            DetailSource::Playlist { uid, kind } => format!("playlist:{uid}:{kind}"),
            DetailSource::Album { id } => format!("album:{id}"),
        })
    })
}

/// Закрепить или открепить открытый плейлист или альбом.
pub fn toggle_pin() {
    let Some(target) = pin_target() else { return };
    crate::pins::toggle(&target);
}

/// Показать в шапке, закреплена ли открытая деталь.
fn sync_pin_flag(ui: &App) {
    let pinned = pin_target().as_deref().is_some_and(crate::pins::is_pinned);
    ui.set_collection_pinned(pinned);
}

/// Скачать открытый плейлист или альбом в «Музыку».
pub fn download_detail() {
    let snap = ST.with(|s| {
        let st = s.borrow();
        let st = st.as_ref()?;
        let detail = st.detail.as_ref()?;
        let tracks = detail.tracks.clone()?;
        if tracks.is_empty() {
            return None;
        }
        Some((st.ui.clone(), st.api.clone(), detail.title.clone(), tracks))
    });
    let Some((weak, api, title, tracks)) = snap else { return };
    log(format!("коллекция: скачиваем «{title}» ({} треков)", tracks.len()));
    crate::download::start(weak, api, tracks);
}

/// Запустить трек с указанного индекса: деталь или «Мне нравится».
pub fn play(index: i32) {
    let snap = ST.with(|s| {
        let slot = s.borrow();
        let st = slot.as_ref()?;
        let start = index.max(0) as usize;
        if let Some(detail) = st.detail.as_ref() {
            let tracks = detail.tracks.as_ref()?.clone();
            if start >= tracks.len() {
                return None;
            }
            let source = detail.source.list(detail.title.clone());
            Some((st.player.clone(), tracks, source, start))
        } else {
            if st.segment != 1 {
                return None;
            }
            let tracks = st.liked.as_ref()?.clone();
            if start >= tracks.len() {
                return None;
            }
            let source = Source::List { kind: ListKind::Likes, id: "likes".into(), title: "Мне нравится".into() };
            Some((st.player.clone(), tracks, source, start))
        }
    });
    let Some((player, tracks, source, start)) = snap else { return };

    if player.state().status != Status::Ready {
        log("коллекция: аккаунт ещё не готов");
        return;
    }
    log(format!("коллекция: играем «{}»", tracks[start].title));
    player.send(Cmd::PlayList { source, tracks, start, after: After::Wave(Source::Wave) });
    // `PlayList` только наполняет очередь; играть начинает `Resume`.
    player.send(Cmd::Resume);
}

/// Шторка действий для трека из открытого плейлиста/альбома или «Мне нравится».
pub fn menu(index: i32) {
    let snap = ST.with(|s| {
        let st = s.borrow();
        let st = st.as_ref()?;
        let start = index.max(0) as usize;
        let track = if let Some(detail) = st.detail.as_ref() {
            detail.tracks.as_ref()?.get(start)?.clone()
        } else if st.segment == 1 {
            st.liked.as_ref()?.get(start)?.clone()
        } else {
            return None;
        };
        Some((st.ui.clone(), track))
    });
    let Some((weak, track)) = snap else { return };
    if let Some(ui) = weak.upgrade() {
        crate::track_menu::open_track(&ui, track);
    }
}

/// Вернуться от детали к списку выбранного сегмента.
pub fn back() {
    let ctx = ST.with(|s| {
        let mut slot = s.borrow_mut();
        let st = slot.as_mut()?;
        st.detail.as_ref()?;
        st.detail = None;
        st.seq = next_seq();
        st.busy = false;
        st.error.clear();
        st.view_ids.clear();
        let cached = match st.segment {
            0 => st.playlists.clone().map(Cached::Cards),
            1 => st.liked.clone().map(Cached::Tracks),
            2 => st.albums.clone().map(Cached::Cards),
            _ => st.artists.clone().map(Cached::Artists),
        };
        Some((st.ui.clone(), st.images.clone(), st.seq, st.segment, cached))
    });
    let Some((weak, images, seq, segment, cached)) = ctx else { return };
    let Some(ui) = weak.upgrade() else { return };

    ui.set_collection_detail(false);
    sync_pin_flag(&ui);
    ui.set_collection_title("".into());
    ui.set_collection_error("".into());
    ui.set_collection_waiting(false);
    match cached {
        Some(Cached::Cards(items)) => show_cards(&ui, &images, seq, &items),
        Some(Cached::Tracks(tracks)) => show_tracks(&ui, &images, seq, segment == 1, "", &tracks),
        Some(Cached::Artists(artists)) => show_artists(&ui, &images, seq, &artists),
        None => {
            ui.set_collection_rows(ModelRc::default());
            ui.set_collection_loading(true);
            ensure_loaded();
        }
    }
}

/// Повторить упавшую загрузку текущего экрана.
pub fn retry() {
    let ctx = ST.with(|s| {
        let mut slot = s.borrow_mut();
        let st = slot.as_mut()?;
        st.seq = next_seq();
        st.busy = false;
        st.error.clear();
        if let Some(detail) = st.detail.as_mut() {
            detail.tracks = None;
        } else if st.segment == 1 {
            st.liked = None;
        } else if st.segment == 2 {
            st.albums = None;
        } else if st.segment == 3 {
            st.artists = None;
        } else {
            st.playlists = None;
        }
        st.view_ids.clear();
        Some((st.ui.clone(), st.seq))
    });
    let Some((weak, _seq)) = ctx else { return };
    let Some(ui) = weak.upgrade() else { return };
    ui.set_collection_rows(ModelRc::default());
    ui.set_collection_loading(true);
    ui.set_collection_error("".into());
    ui.set_collection_waiting(false);
    ensure_loaded();
}

/// Выход из аккаунта: отменить поздние ответы и очистить экран.
pub fn clear() {
    let weak = ST.with(|s| {
        let mut slot = s.borrow_mut();
        let st = slot.as_mut()?;
        st.seq = next_seq();
        st.busy = false;
        st.error.clear();
        st.playlists = None;
        st.liked = None;
        st.albums = None;
        st.artists = None;
        st.detail = None;
        st.view_ids.clear();
        Some(st.ui.clone())
    });
    if let Some(ui) = weak.and_then(|w| w.upgrade()) {
        reset_ui(&ui);
    }
}

fn mark_busy(seq: u64) -> bool {
    ST.with(|s| {
        let mut slot = s.borrow_mut();
        let Some(st) = slot.as_mut() else { return false };
        if st.seq == seq && !st.busy {
            st.busy = true;
            true
        } else {
            false
        }
    })
}

#[derive(Clone, Copy)]
enum Cards {
    Playlists,
    Albums,
}

impl Cards {
    fn block(self) -> &'static str {
        match self {
            Self::Playlists => PLAYLISTS_BLOCK,
            Self::Albums => ALBUMS_BLOCK,
        }
    }

    fn thread(self) -> &'static str {
        match self {
            Self::Playlists => "collection-playlists",
            Self::Albums => "collection-albums",
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Playlists => "плейлисты",
            Self::Albums => "альбомы",
        }
    }

    fn remember(self, st: &mut St, items: &[(String, Card)]) {
        match self {
            Self::Playlists => st.playlists = Some(items.to_vec()),
            Self::Albums => st.albums = Some(items.to_vec()),
        }
    }
}

fn fetch_cards(seq: u64, api: Arc<Api>, which: Cards) {
    if !mark_busy(seq) {
        return;
    }
    let spawned = std::thread::Builder::new().name(which.thread().into()).spawn(move || {
        let res = api.collection_tabs(which.block());
        let _ = slint::invoke_from_event_loop(move || apply_cards(seq, which, res));
    });
    if let Err(e) = spawned {
        finish_error(seq, format!("Не удалось запустить загрузку: {e}"));
    }
}

fn fetch_likes(seq: u64, api: Arc<Api>, uid: String) {
    if !mark_busy(seq) {
        return;
    }
    let spawned = std::thread::Builder::new().name("collection-likes".into()).spawn(move || {
        let res = (|| {
            let mut ids = api.liked_ids(&uid)?;
            ids.truncate(LIKES_CAP);
            if ids.is_empty() {
                return Ok(Vec::new());
            }
            let mut tracks = api.tracks(&ids)?;
            // `tracks` возвращает найденное вперемешку: возвращаем порядок лайков.
            let pos: HashMap<&str, usize> = ids.iter().enumerate().map(|(i, id)| (id.as_str(), i)).collect();
            tracks.sort_by_key(|t| pos.get(t.id.as_str()).copied().unwrap_or(usize::MAX));
            Ok::<_, String>(tracks)
        })();
        let _ = slint::invoke_from_event_loop(move || apply_likes(seq, res));
    });
    if let Err(e) = spawned {
        finish_error(seq, format!("Не удалось запустить загрузку: {e}"));
    }
}

fn fetch_artists(seq: u64, api: Arc<Api>, uid: String) {
    if !mark_busy(seq) {
        return;
    }
    let spawned = std::thread::Builder::new().name("collection-artists".into()).spawn(move || {
        let res = api.liked_artists(&uid);
        let _ = slint::invoke_from_event_loop(move || apply_artists(seq, res));
    });
    if let Err(e) = spawned {
        finish_error(seq, format!("Не удалось запустить загрузку: {e}"));
    }
}

fn fetch_detail(seq: u64, api: Arc<Api>, source: DetailSource) {
    if !mark_busy(seq) {
        return;
    }
    let noun = source.noun();
    let spawned = std::thread::Builder::new().name("collection-detail".into()).spawn(move || {
        let res = match &source {
            DetailSource::Playlist { uid, kind } => api.playlist(uid, kind).map(|(playlist, tracks)| (playlist.title, tracks)),
            DetailSource::Album { id } => api.album(id).map(|(album, tracks)| (album.title, tracks)),
        };
        let _ = slint::invoke_from_event_loop(move || apply_detail(seq, noun, res));
    });
    if let Err(e) = spawned {
        finish_error(seq, format!("Не удалось запустить загрузку: {e}"));
    }
}

fn apply_cards(seq: u64, which: Cards, res: Result<Vec<(String, Vec<Card>)>, String>) {
    let out = ST.with(|s| {
        let mut slot = s.borrow_mut();
        let st = slot.as_mut()?;
        if st.seq != seq {
            return None;
        }
        st.busy = false;
        let done = match res {
            Ok(tabs) => {
                let mut items = Vec::new();
                for (tab, cards) in tabs {
                    items.extend(cards.into_iter().map(|card| (tab.clone(), card)));
                }
                which.remember(st, &items);
                Done::Cards(items)
            }
            Err(e) => {
                let message = format!("Не удалось загрузить {}: {e}", which.label());
                st.error = message.clone();
                Done::Failed(message)
            }
        };
        Some((st.ui.clone(), st.images.clone(), done))
    });
    let Some((weak, images, done)) = out else { return };
    let Some(ui) = weak.upgrade() else { return };
    match done {
        Done::Cards(items) => show_cards(&ui, &images, seq, &items),
        Done::Failed(message) => show_error(&ui, message),
        Done::Tracks { .. } => {}
    }
}

fn apply_likes(seq: u64, res: Result<Vec<Track>, String>) {
    let out = ST.with(|s| {
        let mut slot = s.borrow_mut();
        let st = slot.as_mut()?;
        if st.seq != seq {
            return None;
        }
        st.busy = false;
        let done = match res {
            Ok(tracks) => {
                st.liked = Some(tracks.clone());
                Done::Tracks { detail: false, title: String::new(), tracks }
            }
            Err(e) => {
                let message = format!("Не удалось загрузить «Мне нравится»: {e}");
                st.error = message.clone();
                Done::Failed(message)
            }
        };
        Some((st.ui.clone(), st.images.clone(), done))
    });
    let Some((weak, images, done)) = out else { return };
    let Some(ui) = weak.upgrade() else { return };
    match done {
        Done::Tracks { detail, title, tracks } => show_tracks(&ui, &images, seq, detail, &title, &tracks),
        Done::Failed(message) => show_error(&ui, message),
        Done::Cards(_) => {}
    }
}

fn apply_artists(seq: u64, res: Result<Vec<Artist>, String>) {
    let out = ST.with(|s| {
        let mut slot = s.borrow_mut();
        let st = slot.as_mut()?;
        if st.seq != seq {
            return None;
        }
        st.busy = false;
        let done = match res {
            Ok(artists) => {
                st.artists = Some(artists.clone());
                Ok(artists)
            }
            Err(e) => {
                let message = format!("Не удалось загрузить исполнителей: {e}");
                st.error = message.clone();
                Err(message)
            }
        };
        Some((st.ui.clone(), st.images.clone(), done))
    });
    let Some((weak, images, done)) = out else { return };
    let Some(ui) = weak.upgrade() else { return };
    match done {
        Ok(artists) => show_artists(&ui, &images, seq, &artists),
        Err(message) => show_error(&ui, message),
    }
}

fn apply_detail(seq: u64, noun: &'static str, res: Result<(String, Vec<Track>), String>) {
    let out = ST.with(|s| {
        let mut slot = s.borrow_mut();
        let st = slot.as_mut()?;
        if st.seq != seq {
            return None;
        }
        st.busy = false;
        let done = match res {
            Ok((title, tracks)) => {
                if let Some(detail) = st.detail.as_mut() {
                    detail.title = title.clone();
                    detail.tracks = Some(tracks.clone());
                }
                Done::Tracks { detail: true, title, tracks }
            }
            Err(e) => {
                let message = format!("Не удалось открыть {noun}: {e}");
                st.error = message.clone();
                Done::Failed(message)
            }
        };
        Some((st.ui.clone(), st.images.clone(), done))
    });
    let Some((weak, images, done)) = out else { return };
    let Some(ui) = weak.upgrade() else { return };
    match done {
        Done::Tracks { detail, title, tracks } => show_tracks(&ui, &images, seq, detail, &title, &tracks),
        Done::Failed(message) => show_error(&ui, message),
        Done::Cards(_) => {}
    }
}

enum Done {
    Cards(Vec<(String, Card)>),
    Tracks { detail: bool, title: String, tracks: Vec<Track> },
    Failed(String),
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
        show_error(&ui, message);
    }
}

fn show_error(ui: &App, message: String) {
    log(format!("коллекция: {message}"));
    crate::session::note_error(&message);
    ui.set_collection_rows(ModelRc::default());
    ui.set_collection_loading(false);
    ui.set_collection_waiting(false);
    ui.set_collection_error(crate::netmsg::friendly(&message).into());
}

fn show_cards(ui: &App, images: &Images, seq: u64, items: &[(String, Card)]) {
    let px = cover_px(ui);
    let ids: Vec<String> = items.iter().map(|(_, card)| card.target.clone()).collect();
    let urls: Vec<Option<String>> = items.iter().map(|(_, card)| card.covers.first().map(|uri| api::pic(uri, px))).collect();
    let rows: Vec<Row> = items
        .iter()
        .map(|(tab, card)| {
            let subtitle = if !card.subtitle.is_empty() {
                card.subtitle.clone()
            } else if !card.year.is_empty() {
                card.year.clone()
            } else {
                tab.clone()
            };
            Row { title: card.title.clone().into(), subtitle: subtitle.into(), cover: Image::default(), explicit: false, round: false }
        })
        .collect();
    let model = Rc::new(VecModel::from(rows));
    ui.set_collection_detail(false);
    sync_pin_flag(ui);
    ui.set_collection_title("".into());
    ui.set_collection_loading(false);
    ui.set_collection_error("".into());
    ui.set_collection_waiting(false);
    ui.set_collection_rows(ModelRc::from(model.clone()));
    remember_view(seq, ids.clone());
    load_covers(images, seq, ids, urls, px, model);
}

fn show_tracks(ui: &App, images: &Images, seq: u64, detail: bool, title: &str, tracks: &[Track]) {
    let px = cover_px(ui);
    let ids: Vec<String> = tracks.iter().map(|track| track.id.clone()).collect();
    let urls: Vec<Option<String>> = tracks.iter().map(|track| track.cover_url(px)).collect();
    let rows: Vec<Row> = tracks
        .iter()
        .map(|track| Row {
            title: track.title.clone().into(),
            subtitle: crate::track_artists(track).into(),
            cover: Image::default(),
            explicit: track.explicit,
            round: false,
        })
        .collect();
    let model = Rc::new(VecModel::from(rows));
    ui.set_collection_detail(detail);
    sync_pin_flag(ui);
    ui.set_collection_title(if detail { title.into() } else { "".into() });
    ui.set_collection_loading(false);
    ui.set_collection_error("".into());
    ui.set_collection_waiting(false);
    ui.set_collection_rows(ModelRc::from(model.clone()));
    remember_view(seq, ids.clone());
    load_covers(images, seq, ids, urls, px, model);
}

/// Строки исполнителей: круглая обложка, подпись «Исполнитель».
fn show_artists(ui: &App, images: &Images, seq: u64, items: &[Artist]) {
    let px = cover_px(ui);
    let ids: Vec<String> = items.iter().map(|a| a.id.clone()).collect();
    let urls: Vec<Option<String>> = items.iter().map(|a| a.cover.as_deref().map(|c| api::pic(c, px))).collect();
    let rows: Vec<Row> = items
        .iter()
        .map(|a| Row {
            title: a.name.clone().into(),
            subtitle: "Исполнитель".into(),
            cover: Image::default(),
            explicit: false,
            round: true,
        })
        .collect();
    let model = Rc::new(VecModel::from(rows));
    ui.set_collection_detail(false);
    sync_pin_flag(ui);
    ui.set_collection_title("".into());
    ui.set_collection_loading(false);
    ui.set_collection_error("".into());
    ui.set_collection_waiting(false);
    ui.set_collection_rows(ModelRc::from(model.clone()));
    remember_view(seq, ids.clone());
    load_covers(images, seq, ids, urls, px, model);
}

fn cover_px(ui: &App) -> u32 {
    (52.0 * ui.window().scale_factor()).round().max(1.0) as u32
}

fn remember_view(seq: u64, ids: Vec<String>) {
    ST.with(|s| {
        let mut slot = s.borrow_mut();
        if let Some(st) = slot.as_mut().filter(|st| st.seq == seq) {
            st.view_ids = ids;
        }
    });
}

fn load_covers(images: &Images, seq: u64, ids: Vec<String>, urls: Vec<Option<String>>, px: u32, model: Rc<VecModel<Row>>) {
    for (i, url) in urls.into_iter().take(COVER_ROWS).enumerate() {
        let Some(url) = url else { continue };
        let id = ids[i].clone();
        let model = model.clone();
        images.get(&url, px, move |img| {
            // Пока грузилась картинка, мог прийти новый запрос или открыться
            // другой плейлист.
            let current = ST.with(|s| {
                let slot = s.borrow();
                let Some(st) = slot.as_ref() else { return false };
                st.seq == seq && st.view_ids.get(i).is_some_and(|x| x == &id)
            });
            if !current {
                return;
            }
            let Some(mut row) = model.row_data(i) else { return };
            row.cover = img.clone();
            model.set_row_data(i, row);
        });
    }
}

/// `playlist:UID:KIND` → (UID, KIND). KIND не содержит `:`, UID может.
fn parse_target(target: &str) -> Option<(String, String)> {
    let rest = target.strip_prefix("playlist:")?;
    let (uid, kind) = rest.rsplit_once(':')?;
    if uid.is_empty() || kind.is_empty() {
        return None;
    }
    Some((uid.to_string(), kind.to_string()))
}

/// `album:ID` → ID.
fn parse_album_target(target: &str) -> Option<String> {
    let id = target.strip_prefix("album:")?;
    if id.is_empty() {
        return None;
    }
    Some(id.to_string())
}

#[cfg(test)]
mod tests {
    use super::{parse_album_target, parse_target, DetailSource};
    use crate::player::{ListKind, Source};

    #[test]
    fn target_splits_uid_and_kind() {
        assert_eq!(parse_target("playlist:123:7"), Some(("123".into(), "7".into())));
        assert_eq!(parse_target("playlist:owner:name:3"), Some(("owner:name".into(), "3".into())));
        assert_eq!(parse_target("playlist::3"), None);
        assert_eq!(parse_target("playlist:123:"), None);
        assert_eq!(parse_target("album:123"), None);
    }

    #[test]
    fn album_target_keeps_id() {
        assert_eq!(parse_album_target("album:123"), Some("123".into()));
        assert_eq!(parse_album_target("album:"), None);
        assert_eq!(parse_album_target("playlist:123:7"), None);
    }

    #[test]
    fn detail_source_builds_list() {
        let playlist = DetailSource::Playlist { uid: "owner".into(), kind: "7".into() };
        assert!(matches!(
            playlist.list("Плейлист".into()),
            Source::List { kind: ListKind::Playlist, ref id, .. } if id == "owner:7"
        ));

        let album = DetailSource::Album { id: "42".into() };
        assert!(matches!(
            album.list("Альбом".into()),
            Source::List { kind: ListKind::Album, ref id, .. } if id == "42"
        ));
    }
}
