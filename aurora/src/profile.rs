//! Профиль: аккаунт, подписка, свои плейлисты и история прослушиваний.
//!
//! Данные грузятся один раз после входа и перезагружаются кнопкой «Повторить»
//! или после продления токена. Обложки идут через общий кэш `Images`, поздние
//! ответы отбрасываются по номеру запроса. Подписка только показывается:
//! управлять ею из приложения нельзя.

use crate::api::{Api, Playlist};
use crate::config::log;
use crate::history::{self, Day};
use crate::images::Images;
use crate::player::{After, Cmd, ListKind, Player, Source, Status};
use crate::{App, HomeRow, Profile};
use slint::{ComponentHandle, Image, Model, ModelRc, VecModel};
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

/// Плейлистов и треков истории показываем не больше, чем нужно для профиля:
/// остальное живёт в коллекции и на страницах альбомов.
const PLAYLISTS_CAP: usize = 30;
const HISTORY_DAYS: usize = 7;
const HISTORY_ROWS: usize = 60;
/// Обложки первых строк: остальные не должны ждать декодирования.
const COVER_ROWS: usize = 40;

/// Откуда взялась строка истории: день, группа и трек в `St.days`.
type HistoryPos = (usize, usize, usize);

struct St {
    ui: slint::Weak<App>,
    api: Arc<Api>,
    images: Images,
    player: Player,
    seq: u64,
    busy: bool,
    loaded: bool,
    error: String,
    active: bool,
    /// Сколько прослушиваний уже учтено: после новых история перезагружается.
    plays: u64,
    playlists: Vec<Playlist>,
    days: Vec<Day>,
    /// Строки интерфейса параллельны сохранённым данным.
    playlist_rows: Vec<HomeRow>,
    history_rows: Vec<HomeRow>,
    history_pos: Vec<Option<HistoryPos>>,
    /// Идентификаторы строк — сторож поздних обложек.
    playlist_ids: Vec<String>,
    history_ids: Vec<String>,
}

thread_local! {
    static ST: RefCell<Option<St>> = const { RefCell::new(None) };
}

static SEQ: AtomicU64 = AtomicU64::new(0);

fn next_seq() -> u64 {
    SEQ.fetch_add(1, Ordering::SeqCst) + 1
}

/// Подключить профиль к окну. Вызывается на UI-потоке после входа.
pub fn start(ui: &App, api: Arc<Api>, images: Images, player: Player) {
    ST.with(|s| {
        *s.borrow_mut() = Some(St {
            ui: ui.as_weak(),
            api,
            images,
            player,
            seq: next_seq(),
            busy: false,
            loaded: false,
            error: String::new(),
            active: true,
            plays: u64::MAX,
            playlists: Vec::new(),
            days: Vec::new(),
            playlist_rows: Vec::new(),
            history_rows: Vec::new(),
            history_pos: Vec::new(),
            playlist_ids: Vec::new(),
            history_ids: Vec::new(),
        });
    });
    reset_ui(ui);
}

fn reset_ui(ui: &App) {
    let p = ui.global::<Profile>();
    p.set_name("".into());
    p.set_login("".into());
    p.set_avatar(Image::default());
    p.set_subscription("".into());
    p.set_subscription_detail("".into());
    p.set_playlists(ModelRc::default());
    p.set_history(ModelRc::default());
    p.set_loading(false);
    p.set_error("".into());
}

/// Токен продлён: следующие запросы пойдут с новым ключом.
pub fn set_api(api: Arc<Api>) {
    ST.with(|s| {
        if let Some(st) = s.borrow_mut().as_mut() {
            st.api = api;
        }
    });
}

/// Продление прошло: повторить профиль, упавший из-за просроченного токена.
pub fn retry_failed() {
    let failed = ST.with(|s| s.borrow().as_ref().is_some_and(|st| !st.error.is_empty()));
    if failed {
        retry();
    }
}

/// Загрузить профиль, если данных ещё нет. Вызывается при открытии вкладки и
/// из общего таймера: ожидание uid заканчивается само.
pub fn ensure_loaded() {
    let snap = ST.with(|s| {
        let mut slot = s.borrow_mut();
        let st = slot.as_mut()?;
        if !st.active || st.busy || !st.error.is_empty() {
            return None;
        }
        // Сервер учел новое прослушивание — история устарела, даже если экран
        // уже открыт. Без этого списка не появляются треки текущей сессии.
        let plays = st.player.state().plays_sent;
        if st.loaded && st.plays == plays {
            return None;
        }
        st.plays = plays;
        st.busy = true;
        Some((st.ui.clone(), st.api.clone(), st.seq))
    });
    let Some((weak, api, seq)) = snap else { return };
    let Some(ui) = weak.upgrade() else { return };
    let p = ui.global::<Profile>();
    p.set_loading(true);
    p.set_error("".into());

    let spawned = std::thread::Builder::new().name("profile".into()).spawn(move || {
        let res = load(&api);
        let _ = slint::invoke_from_event_loop(move || apply(seq, res));
    });
    if let Err(e) = spawned {
        finish_error(seq, format!("Не удалось запустить загрузку: {e}"));
    }
}

/// Повторить упавшую загрузку.
pub fn retry() {
    let weak = ST.with(|s| {
        let mut slot = s.borrow_mut();
        let st = slot.as_mut()?;
        st.seq = next_seq();
        st.busy = false;
        st.error.clear();
        st.loaded = false;
        st.playlists.clear();
        st.days.clear();
        st.playlist_rows.clear();
        st.history_rows.clear();
        st.history_pos.clear();
        st.playlist_ids.clear();
        st.history_ids.clear();
        Some(st.ui.clone())
    });
    let Some(ui) = weak.and_then(|w| w.upgrade()) else { return };
    reset_ui(&ui);
    ui.global::<Profile>().set_loading(true);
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
        st.loaded = false;
        st.active = false;
        st.playlists.clear();
        st.days.clear();
        st.playlist_rows.clear();
        st.history_rows.clear();
        st.history_pos.clear();
        st.playlist_ids.clear();
        st.history_ids.clear();
        Some(st.ui.clone())
    });
    if let Some(ui) = weak.and_then(|w| w.upgrade()) {
        reset_ui(&ui);
    }
}

/// Открыть свой плейлист в коллекции.
pub fn open_playlist(index: i32) {
    let pick = ST.with(|s| {
        let st = s.borrow();
        let st = st.as_ref()?;
        st.playlists.get(index.max(0) as usize).map(|p| (p.uid.clone(), p.kind.clone(), p.title.clone()))
    });
    let Some((uid, kind, title)) = pick else { return };
    let ui = ST.with(|s| s.borrow().as_ref().and_then(|st| st.ui.upgrade()));
    let Some(ui) = ui else { return };
    ui.set_playlists_open(false);
    ui.set_tab(1);
    crate::collection::open_playlist(&uid, &kind, &title);
}

/// Скачать все любимые треки в «Музыку»: профиль не ждёт загрузки списка.
pub fn download_likes() {
    let snap = ST.with(|s| {
        let st = s.borrow();
        let st = st.as_ref()?;
        let uid = st.player.state().uid.trim().to_string();
        Some((st.ui.clone(), st.api.clone(), uid))
    });
    let Some((weak, api, uid)) = snap else { return };
    if uid.is_empty() {
        if let Some(ui) = weak.upgrade() {
            crate::show_toast(&ui, "Подключаемся к аккаунту, попробуйте ещё раз");
        }
        return;
    }
    let spawned = std::thread::Builder::new().name("likes-download".into()).spawn(move || {
        let res = (|| {
            let mut ids = api.liked_ids(&uid)?;
            ids.truncate(300);
            if ids.is_empty() {
                return Ok(Vec::new());
            }
            let mut tracks = api.tracks(&ids)?;
            // `tracks` возвращает найденное вперемешку: возвращаем порядок лайков.
            let pos: HashMap<String, usize> = ids.iter().cloned().enumerate().map(|(i, id)| (id, i)).collect();
            tracks.sort_by_key(|t| pos.get(&t.id).copied().unwrap_or(usize::MAX));
            Ok::<_, String>(tracks)
        })();
        let dl_api = api.clone();
        let _ = slint::invoke_from_event_loop(move || {
            let Some(ui) = weak.upgrade() else { return };
            match res {
                Ok(tracks) if !tracks.is_empty() => {
                    crate::download::start(ui.as_weak(), dl_api, tracks);
                }
                Ok(_) => crate::show_toast(&ui, "В «Мне нравится» пока нет треков"),
                Err(e) => {
                    log(format!("профиль: скачивание любимых: {e}"));
                    crate::show_toast(&ui, "Не удалось получить список любимых треков");
                }
            }
        });
    });
    if let Err(e) = spawned {
        log(format!("профиль: поток скачивания не запустился: {e}"));
    }
}

/// Играть трек из истории. Строки-заголовки дней ничего не делают.
pub fn play_history(index: i32) {
    let snap = ST.with(|s| {
        let st = s.borrow();
        let st = st.as_ref()?;
        let (day, group, track) = (*st.history_pos.get(index.max(0) as usize)?)?;
        let d = st.days.get(day)?;
        let g = d.groups.get(group)?;
        let tracks = g.tracks.clone();
        let title = if g.title.is_empty() { "История".to_string() } else { g.title.clone() };
        Some((st.player.clone(), tracks, track, title))
    });
    let Some((player, tracks, start, title)) = snap else { return };
    if start >= tracks.len() {
        return;
    }
    if player.state().status != Status::Ready {
        log("профиль: аккаунт ещё не готов");
        return;
    }
    log(format!("профиль: история — «{}»", tracks[start].title));
    player.send(Cmd::PlayList {
        source: Source::List { kind: ListKind::Tracks, id: "history".into(), title },
        tracks,
        start,
        after: After::Wave(Source::Wave),
    });
    player.send(Cmd::Resume);
}

/// Шторка действий для трека из истории.
pub fn menu_history(index: i32) {
    let snap = ST.with(|s| {
        let st = s.borrow();
        let st = st.as_ref()?;
        let (day, group, track) = (*st.history_pos.get(index.max(0) as usize)?)?;
        let t = st.days.get(day)?.groups.get(group)?.tracks.get(track)?.clone();
        Some((st.ui.clone(), t))
    });
    let Some((weak, track)) = snap else { return };
    if let Some(ui) = weak.upgrade() {
        crate::track_menu::open_track(&ui, track);
    }
}

/// Всё, что нужно экрану профиля, из одного фонового прохода.
struct Data {
    name: String,
    login: String,
    avatar: Option<String>,
    subscription: String,
    subscription_detail: String,
    playlists: Vec<Playlist>,
    days: Vec<Day>,
    playlist_ids: Vec<String>,
    history_pos: Vec<Option<HistoryPos>>,
    history_ids: Vec<String>,
}

fn load(api: &Api) -> Result<Data, String> {
    let account = api.account().map_err(|e| format!("Не удалось загрузить аккаунт: {e}"))?;
    let about = api.about().ok();
    let (name, avatar) = match about {
        Some((name, avatar)) => (name, avatar),
        None => (account.login.clone(), None),
    };

    let mut playlists = api.playlists(&account.uid).unwrap_or_else(|e| {
        log(format!("профиль: плейлисты: {e}"));
        Vec::new()
    });
    // «Мне нравится» — служебный плейлист kind 3, он уже есть в коллекции.
    playlists.retain(|p| p.kind != "3");
    playlists.truncate(PLAYLISTS_CAP);
    let playlist_ids: Vec<String> = playlists.iter().map(|p| format!("{}:{}", p.uid, p.kind)).collect();

    let days = history::load(api).unwrap_or_else(|e| {
        log(format!("профиль: история: {e}"));
        Vec::new()
    });
    let (history_pos, history_ids) = history_layout(&days);
    let (subscription, subscription_detail) = plus_info(api, account.has_plus);

    Ok(Data {
        name,
        login: account.login,
        avatar,
        subscription,
        subscription_detail,
        playlists,
        days,
        playlist_ids,
        history_pos,
        history_ids,
    })
}

/// Позиции строк истории: `None` — заголовок дня, `Some` — трек группы.
fn history_layout(days: &[Day]) -> (Vec<Option<HistoryPos>>, Vec<String>) {
    let mut pos = Vec::new();
    let mut ids = Vec::new();
    for (d, day) in days.iter().take(HISTORY_DAYS).enumerate() {
        ids.push(format!("day:{d}"));
        pos.push(None);
        let mut left = 6usize;
        for (g, group) in day.groups.iter().enumerate() {
            for (t, _) in group.tracks.iter().enumerate() {
                if left == 0 || pos.len() >= HISTORY_ROWS {
                    break;
                }
                left -= 1;
                ids.push(format!("track:{d}:{g}:{t}"));
                pos.push(Some((d, g, t)));
            }
            if left == 0 || pos.len() >= HISTORY_ROWS {
                break;
            }
        }
    }
    (pos, ids)
}

/// Подписка: только состояние и, если сервер прислал, дата окончания.
fn plus_info(api: &Api, has_plus: bool) -> (String, String) {
    let v = api.get_raw("/account/status").ok();
    let plus = v.as_ref().and_then(|v| v.get("plus"));
    let active = plus.and_then(|p| p.get("hasPlus")).and_then(|b| b.as_bool()).unwrap_or(has_plus);
    if !active {
        return ("Яндекс Плюс не подключён".into(), "Профиль и коллекция работают и без подписки.".into());
    }
    let end = plus.and_then(|p| {
        ["endDate", "end_date", "expirationDate", "expires", "paidTill", "activeTill"]
            .iter()
            .find_map(|k| p.get(*k).and_then(|x| x.as_str()))
    });
    match end.and_then(ru_date) {
        Some(date) => ("Яндекс Плюс активен".into(), format!("Действует до {date}")),
        None => ("Яндекс Плюс активен".into(), "Подписка действует.".into()),
    }
}

/// `2026-12-31T23:59:59+03:00` → «31 декабря 2026».
fn ru_date(s: &str) -> Option<String> {
    let date = chrono::NaiveDate::parse_from_str(s.get(..10)?, "%Y-%m-%d").ok()?;
    use chrono::Datelike as _;
    let month = crate::fmt::MONTHS.get(date.month0() as usize)?;
    Some(format!("{} {month} {}", date.day(), date.year()))
}

fn apply(seq: u64, res: Result<Data, String>) {
    let out = ST.with(|s| {
        let mut slot = s.borrow_mut();
        let st = slot.as_mut()?;
        if st.seq != seq {
            return None;
        }
        st.busy = false;
        match res {
            Ok(data) => {
                st.loaded = true;
                st.error.clear();
                st.playlists = data.playlists.clone();
                st.days = data.days.clone();
                st.playlist_ids = data.playlist_ids.clone();
                st.history_ids = data.history_ids.clone();
                st.history_pos = data.history_pos.clone();
                Some((st.ui.clone(), st.images.clone(), Ok(data)))
            }
            Err(e) => {
                st.error = e.clone();
                Some((st.ui.clone(), st.images.clone(), Err(e)))
            }
        }
    });
    let Some((weak, images, result)) = out else { return };
    let Some(ui) = weak.upgrade() else { return };
    match result {
        Ok(data) => show(&ui, &images, seq, data),
        Err(message) => show_error(&ui, message),
    }
}

fn show(ui: &App, images: &Images, seq: u64, data: Data) {
    let p = ui.global::<Profile>();
    p.set_name(data.name.clone().into());
    p.set_login(data.login.clone().into());
    p.set_subscription(data.subscription.clone().into());
    p.set_subscription_detail(data.subscription_detail.clone().into());
    p.set_loading(false);
    p.set_error("".into());

    let px = cover_px(ui);
    let playlist_rows: Vec<HomeRow> = data
        .playlists
        .iter()
        .map(|pl| HomeRow {
            heading: false,
            title: pl.title.clone().into(),
            subtitle: if pl.track_count > 0 {
                crate::fmt::tracks_word(pl.track_count).into()
            } else {
                "Плейлист".into()
            },
            cover: Image::default(),
            explicit: false,
            menuable: false,
        })
        .collect();
    let playlist_model = Rc::new(VecModel::from(playlist_rows));
    p.set_playlists(ModelRc::from(playlist_model.clone()));

    let today = chrono::Local::now().date_naive();
    let mut history_rows = Vec::with_capacity(data.history_pos.len());
    let mut day_no = 0usize;
    for pos in &data.history_pos {
        match pos {
            None => {
                let title = data.days.get(day_no).map(|d| history::day_titles(&d.date, today).0).unwrap_or_default();
                day_no += 1;
                history_rows.push(HomeRow {
                    heading: true,
                    title: title.into(),
                    subtitle: "".into(),
                    cover: Image::default(),
                    explicit: false,
                    menuable: false,
                });
            }
            Some((d, g, t)) => {
                let Some(group) = data.days.get(*d).and_then(|day| day.groups.get(*g)) else { continue };
                let Some(track) = group.tracks.get(*t) else { continue };
                let (day, _) = data.days.get(*d).map(|d| history::day_titles(&d.date, today)).unwrap_or_default();
                let source = if group.title.is_empty() { day } else { group.title.clone() };
                history_rows.push(HomeRow {
                    heading: false,
                    title: track.title.clone().into(),
                    subtitle: source.into(),
                    cover: Image::default(),
                    explicit: track.explicit,
                    menuable: true,
                });
            }
        }
    }
    let history_model = Rc::new(VecModel::from(history_rows));
    p.set_history(ModelRc::from(history_model.clone()));

    // Аватар и обложки — после показа строк: список не ждёт декодирования.
    if let Some(url) = data.avatar.as_deref().map(|u| u.replace("islands-retina-50", "islands-200")) {
        let weak = ui.as_weak();
        images.get(&url, 160, move |img| {
            if let Some(ui) = weak.upgrade() {
                ui.global::<Profile>().set_avatar(img.clone());
            }
        });
    }
    let playlist_urls = data.playlists.iter().map(|p| p.covers.first().map(|uri| crate::api::pic(uri, px))).collect();
    load_covers(images, seq, data.playlist_ids.clone(), playlist_urls, px, playlist_model, true);
    let history_urls = data
        .history_pos
        .iter()
        .map(|pos| pos.and_then(|(d, g, t)| data.days.get(d)?.groups.get(g)?.tracks.get(t)?.cover_url(px)))
        .collect();
    load_covers(images, seq, data.history_ids.clone(), history_urls, px, history_model, false);
}

fn load_covers(
    images: &Images,
    seq: u64,
    ids: Vec<String>,
    urls: Vec<Option<String>>,
    px: u32,
    model: Rc<VecModel<HomeRow>>,
    playlists: bool,
) {
    for (i, url) in urls.into_iter().take(COVER_ROWS).enumerate() {
        let Some(url) = url else { continue };
        let id = ids.get(i).cloned().unwrap_or_default();
        let model = model.clone();
        images.get(&url, px, move |img| {
            let current = ST.with(|s| {
                let slot = s.borrow();
                let Some(st) = slot.as_ref() else { return false };
                if st.seq != seq {
                    return false;
                }
                let list = if playlists { &st.playlist_ids } else { &st.history_ids };
                list.get(i).is_some_and(|x| x == &id)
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

fn cover_px(ui: &App) -> u32 {
    (52.0 * ui.window().scale_factor()).round().max(1.0) as u32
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
    log(format!("профиль: {message}"));
    crate::session::note_error(&message);
    let p = ui.global::<Profile>();
    p.set_loading(false);
    p.set_error(crate::netmsg::friendly(&message).into());
    p.set_playlists(ModelRc::default());
    p.set_history(ModelRc::default());
}

#[cfg(test)]
mod tests {
    use super::ru_date;

    #[test]
    fn date_is_russian() {
        assert_eq!(ru_date("2026-12-31T23:59:59+03:00").as_deref(), Some("31 декабря 2026"));
        assert_eq!(ru_date("2026-01-01").as_deref(), Some("1 января 2026"));
        assert_eq!(ru_date(""), None);
    }
}
