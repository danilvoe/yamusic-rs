//! «Книги» и «Подкасты»: лента серверного лендинга `non_music`.
//!
//! Скелет `/landing/skeleton/non_music` общий для двух вкладок: «Книги» —
//! вкладка 0, «Подкасты» — 1. Каждый блок грузится отдельно в одном фоновом
//! потоке, ответ применяется на UI-потоке и только если экран всё ещё тот же.
//! Строки переиспользуют `HomeRow`: заголовок блока или карточка/трек.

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

/// Какая вкладка «Книг и подкастов» открыта. `Liked` — серверная «Моя
/// полка»: «Недавно прослушано» и «Любимое» из ванильного `Api::bookshelf`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Shelf {
    Books,
    Podcasts,
    Liked,
    /// «Моя волна на двоих»: комнаты из `/wave/rooms`.
    Vibe,
    /// «Тайник»: забытые лайки из коллекции.
    Stash,
    /// «Новые выпуски» с полки книг и подкастов.
    NewEpisodes,
}

impl Shelf {
    fn tab(self) -> Option<usize> {
        match self {
            Self::Books => Some(0),
            Self::Podcasts => Some(1),
            Self::Liked | Self::Vibe | Self::Stash | Self::NewEpisodes => None,
        }
    }

    fn title(self) -> &'static str {
        match self {
            Self::Books => "Книги",
            Self::Podcasts => "Подкасты",
            Self::Liked => "Моя полка",
            Self::Vibe => "Моя волна на двоих",
            Self::Stash => "Тайник",
            Self::NewEpisodes => "Новые выпуски",
        }
    }

    /// Заголовок полки любимых: у «Моей полки» он свой.
    fn liked_title(self) -> &'static str {
        match self {
            Self::Liked => "Моя полка",
            _ => "Мне нравится",
        }
    }

    /// Цель карточки: наши ярлыки на главной и серверные ссылки лендинга.
    pub(crate) fn from_target(target: &str) -> Option<Self> {
        match target.trim() {
            "shelf:books" | "landing:non_music" | "landing:non_music:0" => Some(Self::Books),
            "shelf:podcasts" | "landing:non_music:1" => Some(Self::Podcasts),
            "shelf" | "shelf:my" | "bookshelf" => Some(Self::Liked),
            "vibe" | "vibe:rooms" => Some(Self::Vibe),
            "stash" | "stash:tracks" => Some(Self::Stash),
            "new-episodes" | "shelf:new-episodes" => Some(Self::NewEpisodes),
            _ => None,
        }
    }
}

/// Открыть «Мою волну на двоих».
pub fn open_vibe() {
    open(Shelf::Vibe);
}

/// Открыть «Тайник».
pub fn open_stash() {
    open(Shelf::Stash);
}

/// Серверная карточка «Моя полка» приходит как веб-ссылка
/// `/non-music/bookshelf`; открываем её внутри, а не в браузере.
fn is_bookshelf_url(target: &str) -> bool {
    target
        .strip_prefix("url:")
        .is_some_and(|url| url.trim_end_matches('/').ends_with("/non-music/bookshelf"))
}

/// Цели, для которых у порта пока нет своего экрана: открываем страницу в
/// браузере, как до merge, когда такие ссылки приходили как `url:`.
pub(crate) fn web_page(target: &str) -> Option<String> {
    target
        .strip_prefix("nm-category:")
        .filter(|id| !id.is_empty() && !id.contains('/'))
        .map(|id| format!("https://music.yandex.ru/non-music/category/{id}/albums"))
}

/// Цель карточки-трека `track:<id>[:<альбом>]` → `(id, альбом)`. Альбом пустой,
/// если сервер прислал трек без него. Не карточка трека — `None`.
fn track_parts(target: &str) -> Option<(&str, &str)> {
    let rest = target.strip_prefix("track:")?;
    Some(rest.split_once(':').unwrap_or((rest, "")))
}

const SKELETON: &str = "/landing/skeleton/non_music?showWizard=false";
/// Блоков на экране: длинный лендинг на телефоне не нужен.
const BLOCKS_CAP: usize = 10;
/// Элементов в одном блоке.
const ITEMS_CAP: usize = 20;
/// Обложки только для первых строк.
const COVER_ROWS: usize = 60;

/// Один блок ленты. Карточки и треки взаимоисключающие, как на главной.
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
    /// Открытая вкладка; `None` — экран закрыт.
    shelf: Option<Shelf>,
    /// Номер последнего запроса: ответы старых запросов не показываются.
    seq: u64,
    /// Запрос уже в работе.
    busy: bool,
    /// Ошибка текущего экрана: после неё автоповтор не нужен.
    error: String,
    /// Лента уже загружена (пустая — тоже готовый результат).
    loaded: bool,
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

/// Подключить экран к окну. Вызывается на UI-потоке после входа.
pub fn start(ui: &App, api: Arc<Api>, images: Images, player: Player) {
    ST.with(|s| {
        *s.borrow_mut() = Some(St {
            ui: ui.as_weak(),
            api,
            images,
            player,
            shelf: None,
            seq: next_seq(),
            busy: false,
            error: String::new(),
            loaded: false,
            sections: Vec::new(),
            actions: Vec::new(),
        });
    });
    reset_ui(ui);
}

fn reset_ui(ui: &App) {
    ui.set_shelf_open(false);
    ui.set_shelf_title("".into());
    ui.set_shelf_rows(ModelRc::default());
    ui.set_shelf_loading(false);
    ui.set_shelf_error("".into());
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
    let failed = ST.with(|s| s.borrow().as_ref().is_some_and(|st| st.shelf.is_some() && !st.error.is_empty()));
    if failed {
        retry();
    }
}

/// Открыть вкладку «Книги» или «Подкасты».
pub fn open(shelf: Shelf) {
    let weak = ST.with(|s| {
        let mut slot = s.borrow_mut();
        let st = slot.as_mut()?;
        st.shelf = Some(shelf);
        st.seq = next_seq();
        st.busy = false;
        st.error.clear();
        st.loaded = false;
        st.sections.clear();
        st.actions.clear();
        Some(st.ui.clone())
    });
    let Some(ui) = weak.and_then(|w| w.upgrade()) else { return };
    ui.set_shelf_open(true);
    ui.set_shelf_title(shelf.title().into());
    ui.set_shelf_rows(ModelRc::default());
    ui.set_shelf_loading(true);
    ui.set_shelf_error("".into());
    ensure_loaded();
}

/// «Назад»: закрыть экран, не трогая остальные слои.
pub fn back() {
    close();
}

/// Закрыть экран и забыть данные.
pub fn close() {
    let weak = ST.with(|s| {
        let mut slot = s.borrow_mut();
        let st = slot.as_mut()?;
        st.shelf = None;
        st.seq = next_seq();
        st.busy = false;
        st.error.clear();
        st.loaded = false;
        st.sections.clear();
        st.actions.clear();
        Some(st.ui.clone())
    });
    if let Some(ui) = weak.and_then(|w| w.upgrade()) {
        reset_ui(&ui);
    }
}

/// Выход из аккаунта: то же, что закрытие.
pub fn clear() {
    close();
}

/// Повторить упавшую загрузку.
pub fn retry() {
    let weak = ST.with(|s| {
        let mut slot = s.borrow_mut();
        let st = slot.as_mut()?;
        st.shelf?;
        st.seq = next_seq();
        st.busy = false;
        st.error.clear();
        st.loaded = false;
        st.sections.clear();
        st.actions.clear();
        Some(st.ui.clone())
    });
    let Some(ui) = weak.and_then(|w| w.upgrade()) else { return };
    ui.set_shelf_rows(ModelRc::default());
    ui.set_shelf_loading(true);
    ui.set_shelf_error("".into());
    ensure_loaded();
}

/// Загрузить ленту, если данных ещё нет. Вызывается при открытии и из таймера.
pub fn ensure_loaded() {
    let snap = ST.with(|s| {
        let mut slot = s.borrow_mut();
        let st = slot.as_mut()?;
        let shelf = st.shelf?;
        if st.busy || st.loaded || !st.error.is_empty() {
            return None;
        }
        st.busy = true;
        Some((st.ui.clone(), st.api.clone(), st.seq, shelf, st.player.state().uid))
    });
    let Some((weak, api, seq, shelf, uid)) = snap else { return };
    let Some(ui) = weak.upgrade() else { return };
    ui.set_shelf_loading(true);
    ui.set_shelf_error("".into());

    let spawned = std::thread::Builder::new().name("nonmusic".into()).spawn(move || {
        let res = load(&api, shelf, uid);
        let _ = slint::invoke_from_event_loop(move || apply(seq, res));
    });
    if let Err(e) = spawned {
        finish_error(seq, format!("Не удалось запустить загрузку: {e}"));
    }
}

/// Шторка действий для трека из ленты.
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

/// Нажатие строки ленты.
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
    // Для трека API не нужен, но общий кортеж проще, чем два варианта.
    let Some((player, api, weak, activated)) = snap else { return };

    match activated {
        Activated::Track { title, tracks, index } => {
            let source = Source::List { kind: ListKind::Tracks, id: "non_music".into(), title };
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
        log("книги и подкасты: список пуст");
        return;
    }
    if player.state().status != Status::Ready {
        log("книги и подкасты: аккаунт ещё не готов");
        return;
    }
    log(format!("книги и подкасты: играем «{}»", tracks[start].title));
    // Список книги/подкаста повторяется по кругу, а не уходит в волну.
    player.send(Cmd::PlayList { source, tracks, start, after: After::Loop });
    player.send(Cmd::Resume);
}

/// Карточка блока: книга, плейлист, исполнитель, станция или ссылка.
fn card_action(api: &Api, player: &Player, ui: &App, card: &LCard) {
    let target = card.target.trim();
    if target.is_empty() {
        log(format!("книги и подкасты: у карточки «{}» нет ссылки", card.title));
        return;
    }
    // Комната «Моей волны на двоих»: первый тап включает станцию, повторный
    // на играющей комнате выходит из неё и обновляет список.
    if let Some(id) = target.strip_prefix("vibe:") {
        let station = card.sub2.clone();
        if station.is_empty() {
            log(format!("волна на двоих: у комнаты «{}» нет станции", card.title));
            return;
        }
        let current = player.state().source.station().map(str::to_string);
        if current.as_deref() == Some(station.as_str()) {
            match api.exit_vibe_room(id) {
                Ok(()) => {
                    log(format!("волна на двоих: вышли из «{}»", card.title));
                    open_vibe();
                }
                Err(e) => log(format!("волна на двоих: выход: {e}")),
            }
            return;
        }
        if player.state().status != Status::Ready {
            log("волна на двоих: аккаунт ещё не готов");
            return;
        }
        log(format!("волна на двоих: включаем «{}»", card.title));
        player.send(Cmd::Wave(Source::Seed {
            station,
            header: "Моя волна на двоих".into(),
            title: card.title.clone(),
        }));
        player.send(Cmd::Resume);
        return;
    }
    if is_bookshelf_url(target) {
        open(Shelf::Liked);
        return;
    }
    if let Some(shelf) = Shelf::from_target(target) {
        open(shelf);
        return;
    }
    if let Some(rest) = target.strip_prefix("playlist:") {
        let Some((uid, kind)) = rest.rsplit_once(':') else {
            log(format!("книги и подкасты: плохой плейлист «{target}»"));
            return;
        };
        if uid.is_empty() || kind.is_empty() {
            log(format!("книги и подкасты: плохой плейлист «{target}»"));
            return;
        }
        let (uid, kind, title) = (uid.to_string(), kind.to_string(), card.title.clone());
        close();
        ui.set_tab(1);
        crate::collection::open_playlist(&uid, &kind, &title);
        return;
    }
    if let Some(id) = target.strip_prefix("album:") {
        if id.is_empty() {
            log(format!("книги и подкасты: плохой альбом «{target}»"));
            return;
        }
        let (id, title) = (id.to_string(), card.title.clone());
        close();
        ui.set_tab(1);
        crate::collection::open_album(&id, &title);
        return;
    }
    // Карточка трека: своего экрана трека у порта нет, поэтому ведём себя как
    // карточка альбома — открываем альбом, из которого этот трек.
    if let Some((id, album)) = track_parts(target) {
        if id.is_empty() {
            log(format!("книги и подкасты: плохой трек «{target}»"));
            return;
        }
        if album.is_empty() {
            log(format!("книги и подкасты: карточка трека без альбома не поддержана («{}»)", card.title));
            return;
        }
        let (album, title) = (album.to_string(), card.title.clone());
        close();
        ui.set_tab(1);
        crate::collection::open_album(&album, &title);
        return;
    }
    if let Some(id) = target.strip_prefix("artist:") {
        if id.is_empty() {
            log(format!("книги и подкасты: плохой исполнитель «{target}»"));
            return;
        }
        crate::artist::open(id);
        return;
    }
    if let Some(station) = target.strip_prefix("station:") {
        if station.is_empty() {
            log(format!("книги и подкасты: плохая станция «{target}»"));
            return;
        }
        if player.state().status != Status::Ready {
            log("книги и подкасты: аккаунт ещё не готов");
            return;
        }
        log(format!("книги и подкасты: волна «{}»", card.title));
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
            log(format!("книги и подкасты: пустая ссылка «{target}»"));
        } else {
            crate::sys::open_url(url);
        }
        return;
    }
    log(format!("книги и подкасты: пока не поддержано ({target})"));
}

/// Любимые книги и подкасты сервер хранит как лайкнутые альбомы, а не как
/// отдельные треки. В музыкальную вкладку коллекции они не попадают, поэтому
/// показываем их первой полкой в соответствующем разделе.
fn liked_section(api: &Api, uid: &str, shelf: Shelf) -> Option<Section> {
    let uid = if uid.is_empty() { api.account().map(|a| a.uid).unwrap_or_default() } else { uid.to_string() };
    if uid.is_empty() {
        return None;
    }
    // Ванильный `Api::liked_nonmusic` уже отдаёт карточки лайкнутых книг и
    // подкастов: разбирать сырой ответ и вызывать внутренний `parse_album` не нужно.
    let cards = match api.liked_nonmusic(&uid) {
        Ok(cards) => cards,
        Err(e) => {
            log(format!("книги и подкасты: любимые альбомы: {e}"));
            return None;
        }
    };
    let cards = liked_cards(cards, shelf);
    if cards.is_empty() {
        return None;
    }
    Some(Section { title: shelf.liked_title().into(), tracks: Vec::new(), cards })
}

/// Оставить только аудиокниги, только подкасты или и то и другое для «Моей
/// полки», затем превратить серверные карточки в карточки ленты.
fn liked_cards(cards: Vec<api::Card>, shelf: Shelf) -> Vec<LCard> {
    let kinds: &[&str] = match shelf {
        Shelf::Books => &["audiobook"],
        Shelf::Podcasts => &["podcast"],
        Shelf::Liked => &["audiobook", "podcast"],
        Shelf::Vibe | Shelf::Stash | Shelf::NewEpisodes => &[],
    };
    cards
        .into_iter()
        .filter(|c| kinds.contains(&c.kind.as_str()))
        .map(lcard)
        .collect()
}

/// Серверная карточка → карточка ленты. Поля, которых у неё нет, — по умолчанию.
fn lcard(c: api::Card) -> LCard {
    LCard {
        title: c.title,
        subtitle: c.subtitle,
        sub2: c.year,
        covers: c.covers,
        round: c.round,
        explicit: c.explicit,
        likes: c.likes,
        target: c.target,
        kind: c.kind,
        ..Default::default()
    }
}

/// Скелет и блоки в одном фоновом потоке. Ошибка отдельного блока не ломает
/// всю ленту: такой блок просто пропускается.
fn load(api: &Api, shelf: Shelf, uid: String) -> Result<Vec<Section>, String> {
    // Комнаты «Моей волны на двоих»: карточка запускает станцию комнаты.
    if shelf == Shelf::Vibe {
        let rooms = api.vibe_rooms().map_err(|e| format!("Не удалось загрузить комнаты: {e}"))?;
        let cards = rooms
            .into_iter()
            .map(|room| {
                let cover = room.avatars.iter().flatten().next().cloned();
                let station = room.station();
                LCard {
                    title: room.name,
                    subtitle: "Волна на двоих".into(),
                    // Станция нужна и для запуска, и для выхода повторным тапом.
                    sub2: station,
                    covers: cover.into_iter().collect(),
                    target: format!("vibe:{}", room.id),
                    kind: "vibe".into(),
                    ..Default::default()
                }
            })
            .collect();
        return Ok(vec![Section { title: "Моя волна на двоих".into(), tracks: Vec::new(), cards }]);
    }
    // «Тайник»: забытые лайки, сервер отдаёт их в `Collection.stash`.
    if shelf == Shelf::Stash {
        let uid = if uid.is_empty() {
            api.account().map(|a| a.uid).unwrap_or_default()
        } else {
            uid
        };
        if uid.is_empty() {
            return Ok(Vec::new());
        }
        let collection = api.collection(&uid, 10).map_err(|e| format!("Не удалось загрузить тайник: {e}"))?;
        let tracks = collection.stash.as_ref().map(|b| b.tracks.clone()).unwrap_or_default();
        return Ok(vec![Section { title: "Тайник".into(), tracks, cards: Vec::new() }]);
    }
    // «Новые выпуски»: список выпусков из `/non-music/new-episodes`.
    if shelf == Shelf::NewEpisodes {
        let (title, tracks) = api.new_episodes().map_err(|e| format!("Не удалось загрузить новые выпуски: {e}"))?;
        let title = if title.trim().is_empty() { shelf.title().to_string() } else { title };
        return Ok(vec![Section { title, tracks, cards: Vec::new() }]);
    }
    // «Моя полка»: разбиение на «Недавно прослушано» и «Любимое» отдаёт
    // ванильный `Api::bookshelf`, своей выборки любимых альбомов не нужно.
    if shelf == Shelf::Liked {
        let parts = api.bookshelf().map_err(|e| format!("Не удалось загрузить полку: {e}"))?;
        return Ok(parts
            .into_iter()
            .filter(|(_, cards)| !cards.is_empty())
            .map(|(title, cards)| Section {
                title: if title.trim().is_empty() { shelf.title().into() } else { title },
                tracks: Vec::new(),
                cards: cards.into_iter().map(lcard).collect(),
            })
            .collect());
    }

    let mut sections = Vec::new();
    if let Some(liked) = liked_section(api, &uid, shelf) {
        sections.push(liked);
    }

    let v = api
        .get_raw(SKELETON)
        .map_err(|e| format!("Не удалось загрузить скелет: {e}"))?;
    let landing::Skeleton { head, tabs, selected, .. } = landing::parse_skeleton(&v, None);

    let mut defs = head;
    if let Some(tab) = shelf.tab().and_then(|i| tabs.get(i)).or_else(|| tabs.get(selected)).or_else(|| tabs.first()) {
        defs.extend(tab.blocks.iter().cloned());
    }

    for def in &defs {
        if sections.len() >= BLOCKS_CAP {
            break;
        }
        let Some(uri) = def.uri.as_deref() else { continue };
        let v = match api.get_raw(uri) {
            Ok(v) => v,
            Err(e) => {
                log(format!("книги и подкасты: блок {}: {e}", def.kind));
                continue;
            }
        };
        let block = landing::parse_block(&def.kind, &v);
        let tracks = block.tracks;
        let mut cards = block.cards;
        // Вкладки внутри блока склеиваем, как на главной.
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
        "NON_MUSIC_OPEN_PLAYLIST" | "OPEN_PLAYLIST" => "Плейлист",
        "NEW_RELEASES" | "EDITORIAL_NEW_RELEASES" => "Новые релизы",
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
                let message = format!("Не удалось загрузить: {e}");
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
            ui.set_shelf_loading(false);
            ui.set_shelf_error("".into());
            ui.set_shelf_rows(ModelRc::from(model.clone()));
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
    (52.0 * ui.window().scale_factor()).round().max(1.0) as u32
}

fn load_covers(images: &Images, seq: u64, jobs: Vec<CoverJob>, px: u32, model: Rc<VecModel<HomeRow>>) {
    for job in jobs {
        let CoverJob { row, title, url } = job;
        let model = model.clone();
        images.get(&url, px, move |img| {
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
    log(format!("книги и подкасты: {message}"));
    crate::session::note_error(&message);
    ui.set_shelf_rows(ModelRc::default());
    ui.set_shelf_loading(false);
    ui.set_shelf_error(crate::netmsg::friendly(&message).into());
}

#[cfg(test)]
mod tests {
    use super::{block_title, build_feed, is_bookshelf_url, lcard, liked_cards, track_parts, web_page, Action, Section, Shelf};
    use crate::api;
    use crate::landing::{BlockDef, LCard};

    fn card(id: &str, title: &str, kind: &str) -> api::Card {
        api::Card {
            title: title.into(),
            kind: kind.into(),
            target: format!("album:{id}"),
            ..Default::default()
        }
    }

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
    fn targets_open_the_right_tab() {
        assert_eq!(Shelf::from_target("shelf:books"), Some(Shelf::Books));
        assert_eq!(Shelf::from_target("shelf:podcasts"), Some(Shelf::Podcasts));
        assert_eq!(Shelf::from_target("landing:non_music"), Some(Shelf::Books));
        assert_eq!(Shelf::from_target("landing:non_music:0"), Some(Shelf::Books));
        assert_eq!(Shelf::from_target("landing:non_music:1"), Some(Shelf::Podcasts));
        assert_eq!(Shelf::from_target("shelf:my"), Some(Shelf::Liked));
        assert_eq!(Shelf::from_target("bookshelf"), Some(Shelf::Liked));
        assert_eq!(Shelf::from_target("shelf"), Some(Shelf::Liked));
        assert_eq!(Shelf::from_target("shelf:new-episodes"), Some(Shelf::NewEpisodes));
        assert_eq!(Shelf::from_target("new-episodes"), Some(Shelf::NewEpisodes));
        assert_eq!(Shelf::from_target("album:1"), None);
        assert_eq!(Shelf::from_target(""), None);
    }

    #[test]
    fn track_targets_split_id_and_album() {
        assert_eq!(track_parts("track:123:456"), Some(("123", "456")));
        assert_eq!(track_parts("track:123"), Some(("123", "")));
        assert_eq!(track_parts("track::456"), Some(("", "456")));
        assert_eq!(track_parts("track:"), Some(("", "")));
        assert_eq!(track_parts("album:123"), None);
        assert_eq!(track_parts(""), None);
    }

    #[test]
    fn bookshelf_web_link_is_handled_inside() {
        assert!(is_bookshelf_url("url:https://music.yandex.ru/non-music/bookshelf"));
        assert!(is_bookshelf_url("url:https://music.yandex.ru/non-music/bookshelf/"));
        assert!(!is_bookshelf_url("url:https://music.yandex.ru/non-music/bookshelf/new-episodes"));
        assert!(!is_bookshelf_url("url:https://music.yandex.ru/non-music/books"));
        assert!(!is_bookshelf_url("album:1"));
    }

    #[test]
    fn unsupported_web_targets_open_in_browser() {
        assert_eq!(web_page("new-episodes"), None);
        assert_eq!(
            web_page("nm-category:comedy_funny_talks").as_deref(),
            Some("https://music.yandex.ru/non-music/category/comedy_funny_talks/albums")
        );
        assert_eq!(web_page("nm-category:"), None);
        assert_eq!(web_page("nm-category:a/b"), None);
        assert_eq!(web_page("album:1"), None);
    }

    #[test]
    fn liked_cards_keep_only_the_shelf_kind() {
        let cards = vec![
            card("1", "Книга", "audiobook"),
            card("2", "Подкаст", "podcast"),
            card("3", "Музыка", ""),
        ];
        let books = liked_cards(cards.clone(), Shelf::Books);
        assert_eq!(books.len(), 1);
        assert_eq!(books[0].title, "Книга");
        assert_eq!(books[0].target, "album:1");

        let podcasts = liked_cards(cards.clone(), Shelf::Podcasts);
        assert_eq!(podcasts.len(), 1);
        assert_eq!(podcasts[0].title, "Подкаст");
        assert_eq!(podcasts[0].target, "album:2");

        let shelf = liked_cards(cards, Shelf::Liked);
        assert_eq!(shelf.len(), 2);
        assert_eq!(shelf[0].target, "album:1");
        assert_eq!(shelf[1].target, "album:2");
    }

    #[test]
    fn bookshelf_card_keeps_fields() {
        let card = lcard(crate::api::Card {
            title: "Книга".into(),
            subtitle: "Автор".into(),
            year: "12 глав".into(),
            likes: None,
            covers: vec!["cover".into()],
            round: false,
            explicit: true,
            target: "album:1".into(),
            kind: "audiobook".into(),
            ..Default::default()
        });
        assert_eq!(card.title, "Книга");
        assert_eq!(card.subtitle, "Автор");
        assert_eq!(card.sub2, "12 глав");
        assert_eq!(card.target, "album:1");
        assert_eq!(card.kind, "audiobook");
        assert!(card.explicit);
    }

    #[test]
    fn block_title_falls_back_by_kind() {
        assert_eq!(block_title(&def("NEW_RELEASES", "Новое")), "Новое");
        assert_eq!(block_title(&def("NEW_RELEASES", " ")), "Новые релизы");
        assert_eq!(block_title(&def("UNKNOWN", "")), "Для вас");
    }

    #[test]
    fn feed_keeps_heading_and_parallel_actions() {
        let section = Section {
            title: "Подкасты".into(),
            tracks: Vec::new(),
            cards: vec![
                LCard { title: "Шоу".into(), subtitle: "Описание".into(), target: "album:7".into(), ..Default::default() },
                LCard::default(),
                LCard { title: "Книга".into(), sub2: "12 глав".into(), target: "album:9".into(), ..Default::default() },
            ],
        };
        let (rows, actions, jobs) = build_feed(&[section], 100);
        assert_eq!(rows.len(), 3);
        assert!(rows[0].heading);
        assert!(actions[0].is_none());
        assert!(matches!(actions[1], Some(Action::Card { section: 0, index: 0 })));
        assert!(matches!(actions[2], Some(Action::Card { section: 0, index: 2 })));
        assert_eq!(rows[1].subtitle.as_str(), "Описание");
        assert_eq!(rows[2].subtitle.as_str(), "12 глав");
        assert!(jobs.is_empty());
    }
}
