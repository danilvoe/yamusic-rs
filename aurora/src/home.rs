//! Главная: плоская лента из серверного лендинга.
//!
//! Скелет `/landing/skeleton/main` задаёт блоки, каждый блок грузится отдельно
//! по своему `source.uri`. Все запросы идут одним фоном, обложки — через общий
//! кэш `Images`, поздние ответы отбрасываются по номеру запроса. Строка ленты
//! совпадает с индексом в сохранённых блоках: по нему запускается трек или
//! открывается карточка.

use crate::api::{self, Api, Track};
use crate::config::log;
use crate::images::Images;
use crate::landing::{self, BlockDef, LCard};
use crate::player::{After, Cmd, ListKind, Player, Source, Status};
use crate::{App, HomeRow};
use slint::{ComponentHandle, Image, Model, ModelRc, VecModel};
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

/// Первые непустые блоки скелета: больше на телефоне не нужно.
const BLOCKS_CAP: usize = 8;
/// Элементов в одном блоке: лента должна оставаться лёгкой.
const ITEMS_CAP: usize = 12;
/// Обложки только для первых строк: остальные не должны ждать декодирования.
const COVER_ROWS: usize = 80;
const SKELETON: &str = "/landing/skeleton/main?showWizard=false";

/// Один блок ленты. Карточки и треки взаимоисключающие, но храним оба поля:
/// так `Action` ссылается на индекс внутри нужного списка.
struct Section {
    title: String,
    tracks: Vec<Track>,
    cards: Vec<LCard>,
}

/// Что делает нажатая строка. `section`/`index` — позиция в сохранённых данных.
#[derive(Clone, Copy)]
enum Action {
    Track { section: usize, index: usize },
    Card { section: usize, index: usize },
}

struct St {
    ui: slint::Weak<App>,
    api: Arc<Api>,
    images: Images,
    player: Player,
    /// Номер последнего запроса: ответы старых запросов не показываются.
    seq: u64,
    /// Запрос уже в работе: таймер не должен запускать второй.
    busy: bool,
    /// Ошибка текущего экрана: после неё автоповтор из таймера не нужен.
    error: String,
    /// Лента уже загружена (пустая лента — тоже готовый результат).
    loaded: bool,
    /// Аккаунт активен. После выхода старые данные не догружаются.
    active: bool,
    sections: Vec<Section>,
    /// Действия параллельны строкам ленты; заголовки дают `None`.
    actions: Vec<Option<Action>>,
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

/// Подключить главную к окну. Вызывается на UI-потоке после входа.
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
            sections: Vec::new(),
            actions: Vec::new(),
        });
    });
    reset_ui(ui);
}

fn reset_ui(ui: &App) {
    ui.set_home_rows(ModelRc::default());
    ui.set_home_loading(false);
    ui.set_home_error("".into());
}

/// Токен продлён: следующие запросы пойдут с новым ключом.
pub fn set_api(api: Arc<Api>) {
    ST.with(|s| {
        if let Some(st) = s.borrow_mut().as_mut() {
            st.api = api;
        }
    });
}

/// Продление прошло: повторить ленту, упавшую из-за просроченного токена.
pub fn retry_failed() {
    let failed = ST.with(|s| s.borrow().as_ref().is_some_and(|st| !st.error.is_empty()));
    if failed {
        retry();
    }
}

/// Загрузить ленту, если данных ещё нет. Вызывается при открытии вкладки и из
/// общего таймера, поэтому ожидание аккаунта заканчивается само.
pub fn ensure_loaded() {
    let snap = ST.with(|s| {
        let mut slot = s.borrow_mut();
        let st = slot.as_mut()?;
        if !st.active || st.busy || st.loaded || !st.error.is_empty() {
            return None;
        }
        st.busy = true;
        Some((st.ui.clone(), st.api.clone(), st.seq))
    });
    let Some((weak, api, seq)) = snap else { return };
    let Some(ui) = weak.upgrade() else { return };
    ui.set_home_loading(true);
    ui.set_home_error("".into());

    // Один поток на всю ленту: блоки грузятся последовательно, без десятков
    // параллельных запросов к серверу.
    let spawned = std::thread::Builder::new().name("home".into()).spawn(move || {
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
        st.sections.clear();
        st.actions.clear();
        Some(st.ui.clone())
    });
    let Some(weak) = weak else { return };
    let Some(ui) = weak.upgrade() else { return };
    reset_ui(&ui);
    ui.set_home_loading(true);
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
        st.sections.clear();
        st.actions.clear();
        Some(st.ui.clone())
    });
    if let Some(ui) = weak.and_then(|w| w.upgrade()) {
        reset_ui(&ui);
    }
}

/// Шторка действий для трека из ленты. Карточки и заголовки её не открывают.
pub fn menu(row: i32) {
    let snap = ST.with(|s| {
        let st = s.borrow();
        let st = st.as_ref()?;
        let action = *st.actions.get(row.max(0) as usize)?.as_ref()?;
        let Action::Track { section, index } = action else { return None };
        let t = st.sections.get(section)?.tracks.get(index)?.clone();
        Some((st.ui.clone(), t))
    });
    let Some((weak, track)) = snap else { return };
    if let Some(ui) = weak.upgrade() {
        crate::track_menu::open_track(&ui, track);
    }
}

/// Нажатие строки ленты. Заголовки и пустые строки ничего не делают.
pub fn activate(row: i32) {
    let snap = ST.with(|s| {
        let slot = s.borrow();
        let st = slot.as_ref()?;
        let row = row.max(0) as usize;
        let action = *st.actions.get(row)?.as_ref()?;
        match action {
            Action::Track { section, index } => {
                let sec = st.sections.get(section)?;
                Some((
                    st.player.clone(),
                    st.api.clone(),
                    st.ui.clone(),
                    Activated::Track { title: sec.title.clone(), tracks: sec.tracks.clone(), index },
                ))
            }
            Action::Card { section, index } => {
                let card = st.sections.get(section)?.cards.get(index)?.clone();
                Some((st.player.clone(), st.api.clone(), st.ui.clone(), Activated::Card(Box::new(card))))
            }
        }
    });
    let Some((player, api, weak, activated)) = snap else { return };

    match activated {
        Activated::Track { title, tracks, index } => {
            let source = Source::List { kind: ListKind::Tracks, id: "landing".into(), title };
            play_list(&player, source, tracks, index);
        }
        Activated::Card(card) => {
            let Some(ui) = weak.upgrade() else { return };
            card_action(&api, &player, &ui, &card);
        }
    }
}

enum Activated {
    Track { title: String, tracks: Vec<Track>, index: usize },
    Card(Box<LCard>),
}

fn play_list(player: &Player, source: Source, tracks: Vec<Track>, start: usize) {
    if tracks.is_empty() || start >= tracks.len() {
        log("главная: список пуст");
        return;
    }
    if player.state().status != Status::Ready {
        log("главная: аккаунт ещё не готов");
        return;
    }
    log(format!("главная: играем «{}»", tracks[start].title));
    player.send(Cmd::PlayList { source, tracks, start, after: After::Wave(Source::Wave) });
    // `PlayList` только наполняет очередь; играть начинает `Resume`.
    player.send(Cmd::Resume);
}

/// Карточка блока: плейлист, альбом, исполнитель, станция, ссылка или раздел.
fn card_action(api: &Arc<Api>, player: &Player, ui: &App, card: &LCard) {
    let target = card.target.trim();
    if target.is_empty() {
        log(format!("домашний блок: у карточки «{}» нет ссылки", card.title));
        return;
    }
    if let Some(shelf) = crate::nonmusic::Shelf::from_target(target) {
        crate::nonmusic::open(shelf);
        return;
    }
    if let Some(rest) = target.strip_prefix("playlist:") {
        let Some((uid, kind)) = rest.rsplit_once(':') else {
            log(format!("домашний блок: плохой плейлист «{target}»"));
            return;
        };
        if uid.is_empty() || kind.is_empty() {
            log(format!("домашний блок: плохой плейлист «{target}»"));
            return;
        }
        let api = api.clone();
        let player = player.clone();
        let uid = uid.to_string();
        let kind = kind.to_string();
        let title = card.title.clone();
        spawn_job("home-playlist", move || match api.playlist(&uid, &kind) {
            Ok((_, tracks)) => {
                let source = Source::List {
                    kind: ListKind::Playlist,
                    id: format!("{uid}:{kind}"),
                    title,
                };
                play_list(&player, source, tracks, 0);
            }
            Err(e) => log(format!("домашний блок: плейлист не открылся: {e}")),
        });
        return;
    }
    if let Some(id) = target.strip_prefix("album:") {
        if id.is_empty() {
            log(format!("домашний блок: плохой альбом «{target}»"));
            return;
        }
        let api = api.clone();
        let player = player.clone();
        let id = id.to_string();
        let title = card.title.clone();
        spawn_job("home-album", move || match api.album(&id) {
            Ok((_, tracks)) => {
                let source = Source::List { kind: ListKind::Album, id, title };
                play_list(&player, source, tracks, 0);
            }
            Err(e) => log(format!("домашний блок: альбом не открылся: {e}")),
        });
        return;
    }
    // Карточка трека: `track:<id>` — один трек, `track:<id>:<альбом>` — альбом
    // с этого трека. Раньше такие карточки не открывались вовсе.
    if let Some(rest) = target.strip_prefix("track:") {
        let (id, album) = rest.split_once(':').unwrap_or((rest, ""));
        if id.is_empty() {
            log(format!("домашний блок: плохой трек «{target}»"));
            return;
        }
        let api = api.clone();
        let player = player.clone();
        let id = id.to_string();
        let album = album.to_string();
        let title = card.title.clone();
        spawn_job("home-track", move || {
            let track = match api.tracks(std::slice::from_ref(&id)) {
                Ok(tracks) => tracks.into_iter().next(),
                Err(e) => {
                    log(format!("домашний блок: трек не загрузился: {e}"));
                    return;
                }
            };
            if album.is_empty() {
                let Some(track) = track else {
                    log(format!("домашний блок: трек «{id}» не найден"));
                    return;
                };
                let source = Source::List {
                    kind: ListKind::Tracks,
                    id: "track-card".into(),
                    title: track.title.clone(),
                };
                play_list(&player, source, vec![track], 0);
                return;
            }
            match api.album(&album) {
                Ok((_, tracks)) => {
                    // Трека в альбоме может уже не быть: тогда играем с начала,
                    // как обычная карточка альбома.
                    let start = track
                        .as_ref()
                        .and_then(|t| tracks.iter().position(|x| x.id == t.id))
                        .unwrap_or(0);
                    let source = Source::List { kind: ListKind::Album, id: album, title };
                    play_list(&player, source, tracks, start);
                }
                Err(e) => log(format!("домашний блок: альбом не открылся: {e}")),
            }
        });
        return;
    }
    if let Some(id) = target.strip_prefix("artist:") {
        if id.is_empty() {
            log(format!("домашний блок: плохой исполнитель «{target}»"));
            return;
        }
        let api = api.clone();
        let player = player.clone();
        let id = id.to_string();
        let title = card.title.clone();
        spawn_job("home-artist", move || match api.artist_tracks(&id) {
            Ok(tracks) => {
                let source = Source::List { kind: ListKind::Artist, id, title };
                play_list(&player, source, tracks, 0);
            }
            Err(e) => log(format!("домашний блок: исполнитель не открылся: {e}")),
        });
        return;
    }
    if let Some(station) = target.strip_prefix("station:") {
        if station.is_empty() {
            log(format!("домашний блок: плохая станция «{target}»"));
            return;
        }
        if player.state().status != Status::Ready {
            log("главная: аккаунт ещё не готов");
            return;
        }
        log(format!("главная: волна «{}»", card.title));
        player.send(Cmd::Wave(Source::Seed {
            station: station.to_string(),
            header: "Моя волна".into(),
            title: card.title.clone(),
        }));
        player.send(Cmd::Resume);
        return;
    }
    if let Some(url) = target.strip_prefix("url:") {
        if url.is_empty() {
            log(format!("домашний блок: пустая ссылка «{target}»"));
        } else {
            crate::sys::open_url(url);
        }
        return;
    }
    // «Мне нравится» и «История» с главной ведут в соответствующие вкладки.
    match target {
        "likes" => {
            ui.set_tab(1);
            crate::collection::segment(1);
            return;
        }
        "history" => {
            ui.set_tab(3);
            return;
        }
        _ => {}
    }
    // «Новые выпуски» и подкатегории подкастов: своего экрана пока нет —
    // открываем страницу в браузере, как раньше с веб-ссылкой.
    if let Some(url) = crate::nonmusic::web_page(target) {
        crate::sys::open_url(&url);
        return;
    }
    // tag:, concert: и незнакомые цели в этом срезе не открываются.
    log(format!("домашний блок: пока не поддержано ({target})"));
}

fn spawn_job(name: &'static str, job: impl FnOnce() + Send + 'static) {
    if let Err(e) = std::thread::Builder::new().name(name.into()).spawn(job) {
        log(format!("главная: поток не запустился: {e}"));
    }
}

/// Скелет и блоки в одном фоновом потоке. Ошибка отдельного блока не ломает
/// всю ленту: такой блок просто пропускается.
fn load(api: &Api) -> Result<Vec<Section>, String> {
    let v = api
        .get_raw(SKELETON)
        .map_err(|e| format!("Не удалось загрузить скелет: {e}"))?;
    let landing::Skeleton { head, tabs, selected, .. } = landing::parse_skeleton(&v, None);

    let mut defs = head;
    if let Some(tab) = tabs.get(selected).or_else(|| tabs.first()) {
        defs.extend(tab.blocks.iter().cloned());
    }

    // Ярлыки «Книг и подкастов»: серверный лендинг main не всегда даёт вход
    // в non_music, а раздел нужен всегда.
    let mut sections = vec![Section {
        title: "Книги и подкасты".into(),
        tracks: Vec::new(),
        cards: vec![
            LCard { title: "Книги".into(), subtitle: "Аудиокниги".into(), target: "shelf:books".into(), ..Default::default() },
            LCard { title: "Подкасты".into(), subtitle: "Шоу и выпуски".into(), target: "shelf:podcasts".into(), ..Default::default() },
        ],
    }];
    for def in &defs {
        if sections.len() >= BLOCKS_CAP {
            break;
        }
        let Some(uri) = def.uri.as_deref() else { continue };
        let v = match api.get_raw(uri) {
            Ok(v) => v,
            Err(e) => {
                log(format!("главная: блок {}: {e}", def.kind));
                continue;
            }
        };
        let block = landing::parse_block(&def.kind, &v);
        let tracks = block.tracks;
        let mut cards = block.cards;
        // «Волны», «В стиле» и «Больше открытий» раскладывают карточки по
        // вкладкам. Для плоской ленты склеиваем их, подпись вкладки — подзаголовок.
        if cards.is_empty() && tracks.is_empty() {
            for (tab_title, _, tab_cards) in block.tabs {
                for mut card in tab_cards {
                    if card.subtitle.is_empty() && !tab_title.is_empty() {
                        card.subtitle = tab_title.clone();
                    }
                    cards.push(card);
                }
            }
        }
        if cards.is_empty() && tracks.is_empty() {
            continue;
        }
        sections.push(Section { title: block_title(def), tracks, cards });
    }
    Ok(sections)
}

/// Заголовок блока: серверный, иначе читаемый по типу, иначе «Для вас».
fn block_title(def: &BlockDef) -> String {
    let title = def.title.trim();
    if !title.is_empty() {
        return title.to_string();
    }
    match def.kind.as_str() {
        "LIKES_AND_HISTORY" => "Ваша музыка",
        "NEW_RELEASES" | "EDITORIAL_NEW_RELEASES" => "Новые релизы",
        "WAVES" | "SETS_BY_WAVES" | "EDITORIAL_WAVES" | "META_TAG_WAVE" => "Волны",
        "CONCERTS_PERSONAL" | "CONCERTS_TOP" | "VIEWED_CONCERTS" => "Концерты",
        "SMART_OPEN_PLAYLIST" | "OPEN_PLAYLIST" | "NON_MUSIC_OPEN_PLAYLIST" => "Плейлист",
        "PERSONAL_PLAYLISTS" | "RECOMMENDED_PLAYLISTS" => "Плейлисты",
        _ => "Для вас",
    }
    .to_string()
}

fn apply(seq: u64, res: Result<Vec<Section>, String>) {
    let out = ST.with(|s| {
        let mut slot = s.borrow_mut();
        let st = slot.as_mut()?;
        if st.seq != seq {
            return None;
        }
        st.busy = false;
        match res {
            Ok(sections) => Some((st.ui.clone(), st.images.clone(), Ok(sections))),
            Err(e) => {
                let message = format!("Не удалось загрузить главную: {e}");
                st.error = message.clone();
                Some((st.ui.clone(), st.images.clone(), Err(message)))
            }
        }
    });
    let Some((weak, images, result)) = out else { return };
    let Some(ui) = weak.upgrade() else { return };

    match result {
        Ok(sections) => {
            let px = cover_px(&ui);
            let (rows, actions, jobs) = build_feed(&sections, px);
            ST.with(|s| {
                let mut slot = s.borrow_mut();
                if let Some(st) = slot.as_mut().filter(|st| st.seq == seq) {
                    st.sections = sections;
                    st.actions = actions;
                    st.loaded = true;
                    st.error.clear();
                }
            });
            let model = Rc::new(VecModel::from(rows));
            ui.set_home_loading(false);
            ui.set_home_error("".into());
            ui.set_home_rows(ModelRc::from(model.clone()));
            load_covers(&images, seq, jobs, px, model);
        }
        Err(message) => show_error(&ui, message),
    }
}

/// Плоская лента: заголовок блока, затем его карточки (приоритет) или треки.
fn build_feed(sections: &[Section], px: u32) -> (Vec<HomeRow>, Vec<Option<Action>>, Vec<CoverJob>) {
    let mut rows = Vec::new();
    let mut actions = Vec::new();
    let mut jobs = Vec::new();
    let mut cover_rows = 0usize;

    for (section, sec) in sections.iter().enumerate() {
        let title = if sec.title.trim().is_empty() { "Для вас" } else { sec.title.as_str() };
        rows.push(HomeRow {
            heading: true,
            title: title.into(),
            subtitle: "".into(),
            cover: Image::default(),
            explicit: false,
            menuable: false,
        });
        actions.push(None);

        if !sec.cards.is_empty() {
            for (index, card) in sec.cards.iter().enumerate().take(ITEMS_CAP) {
                if card.title.trim().is_empty() {
                    continue;
                }
                let row = rows.len();
                rows.push(HomeRow {
                    heading: false,
                    title: card.title.clone().into(),
                    subtitle: card_subtitle(card).into(),
                    cover: Image::default(),
                    explicit: card.explicit,
                    menuable: false,
                });
                actions.push(Some(Action::Card { section, index }));
                if cover_rows < COVER_ROWS {
                    cover_rows += 1;
                    if let Some(uri) = card.covers.first().filter(|uri| !uri.is_empty()) {
                        jobs.push(CoverJob { row, title: card.title.clone(), url: api::pic(uri, px) });
                    }
                }
            }
            continue;
        }

        for (index, track) in sec.tracks.iter().enumerate().take(ITEMS_CAP) {
            let row = rows.len();
            rows.push(HomeRow {
                heading: false,
                title: track.title.clone().into(),
                subtitle: crate::track_artists(track).into(),
                cover: Image::default(),
                explicit: track.explicit,
                menuable: true,
            });
            actions.push(Some(Action::Track { section, index }));
            if cover_rows < COVER_ROWS {
                cover_rows += 1;
                if let Some(url) = track.cover_url(px) {
                    jobs.push(CoverJob { row, title: track.title.clone(), url });
                }
            }
        }
    }

    (rows, actions, jobs)
}

fn card_subtitle(card: &LCard) -> String {
    if !card.subtitle.is_empty() {
        card.subtitle.clone()
    } else if !card.sub2.is_empty() {
        card.sub2.clone()
    } else {
        card.extra.clone()
    }
}

struct CoverJob {
    row: usize,
    title: String,
    url: String,
}

fn cover_px(ui: &App) -> u32 {
    // 52 dp — размер обложки в `HomeFeedRow` (48 dp) с запасом на масштаб.
    (52.0 * ui.window().scale_factor()).round().max(1.0) as u32
}

fn load_covers(images: &Images, seq: u64, jobs: Vec<CoverJob>, px: u32, model: Rc<VecModel<HomeRow>>) {
    for job in jobs {
        let CoverJob { row, title, url } = job;
        let model = model.clone();
        images.get(&url, px, move |img| {
            // Пока грузилась картинка, мог прийти новый запрос или вырасти
            // другой список. Проверяем и номер, и заголовок строки.
            let current = ST.with(|s| {
                let slot = s.borrow();
                let Some(st) = slot.as_ref() else { return false };
                st.seq == seq
            });
            if !current {
                return;
            }
            let Some(mut data) = model.row_data(row) else { return };
            if data.title.as_str() != title || data.heading {
                return;
            }
            data.cover = img.clone();
            model.set_row_data(row, data);
        });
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
        show_error(&ui, message);
    }
}

fn show_error(ui: &App, message: String) {
    log(format!("главная: {message}"));
    crate::session::note_error(&message);
    ui.set_home_rows(ModelRc::default());
    ui.set_home_loading(false);
    ui.set_home_error(crate::netmsg::friendly(&message).into());
}

#[cfg(test)]
mod tests {
    use super::{block_title, build_feed, Action, Section};
    use crate::landing::{BlockDef, LCard};

    fn def(kind: &str, title: &str) -> BlockDef {
        BlockDef {
            id: String::new(),
            kind: kind.into(),
            title: title.into(),
            desc: String::new(),
            uri: None,
            more: false,
            more_target: None,
            text: String::new(),
            lines: 0,
        }
    }

    #[test]
    fn block_title_prefers_server_title() {
        assert_eq!(block_title(&def("LIKES_AND_HISTORY", "Ваша музыка")), "Ваша музыка");
        assert_eq!(block_title(&def("WAVES", "Больше открытий")), "Больше открытий");
    }

    #[test]
    fn block_title_falls_back_by_kind() {
        assert_eq!(block_title(&def("NEW_RELEASES", "")), "Новые релизы");
        assert_eq!(block_title(&def("WAVES", "   ")), "Волны");
        assert_eq!(block_title(&def("UNKNOWN", "")), "Для вас");
    }

    #[test]
    fn feed_keeps_heading_and_parallel_actions() {
        let section = Section {
            title: "Новое".into(),
            tracks: Vec::new(),
            cards: vec![
                LCard { title: "Плейлист".into(), subtitle: "Описание".into(), target: "playlist:1:2".into(), ..Default::default() },
                LCard::default(),
                LCard { title: "Альбом".into(), sub2: "2026".into(), target: "album:9".into(), ..Default::default() },
            ],
        };
        let (rows, actions, jobs) = build_feed(&[section], 100);
        assert_eq!(rows.len(), 3);
        assert!(rows[0].heading);
        assert!(actions[0].is_none());
        assert!(matches!(actions[1], Some(Action::Card { section: 0, index: 0 })));
        assert!(matches!(actions[2], Some(Action::Card { section: 0, index: 2 })));
        assert_eq!(rows[1].subtitle.as_str(), "Описание");
        assert_eq!(rows[2].subtitle.as_str(), "2026");
        assert!(jobs.is_empty());
    }
}
