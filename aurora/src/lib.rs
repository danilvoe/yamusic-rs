//! Яндекс Музыка RS для ОС Аврора.
//!
//! Общее ядро (`yamusic-core`) подключается path-зависимостью из `../crates/core`.
//! Локально живут только системные вызовы Авроры (`sys`, `secret`, `output`,
//! `media`), адаптер обложек и мобильный UI. Десктопный `gui/`, трей, Discord и
//! Windows-обновлялка сюда не попадают.

pub use yamusic_core::api::{self, auth, client, history, landing};
pub use yamusic_core::audio::eq;
pub use yamusic_core::config;
pub use yamusic_core::data::{palette, save};
pub use yamusic_core::fmt;
pub use yamusic_core::player;

#[path = "../../src/platform/mpris.rs"]
mod mpris;

mod artist;
mod about;
mod blob;
mod clipboard;
mod collection;
mod cover;
mod cover_actions;
mod devices;
mod download;
mod home;
mod images;
mod intents;
mod lyrics;
mod media;
mod mood;
mod netmsg;
mod netretry;
mod nonmusic;
mod offline;
mod offline_view;
mod output;
mod perf;
mod pins;
mod profile;
mod search;
mod session;
mod sleep;
mod secret;
mod sys;
mod tone;
mod track_menu;
mod update;
mod wave_tune;

use config::log;
use player::{Cmd, Player, Repeat, Source, Status};
use slint::{ComponentHandle, Image, Model, ModelRc, VecModel};
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

slint::include_modules!();

/// Номер попытки входа: старый поток опроса не должен перебить новый код или
/// вернуть пользователя в аккаунт после выхода.
static LOGIN_GEN: AtomicU64 = AtomicU64::new(0);
/// Тост об отсутствии Яндекс Плюс показывается один раз за сессию.
static PLUS_WARNED: AtomicBool = AtomicBool::new(false);

thread_local! {
    /// Кэш обложек создаётся на UI-потоке: внутри `Images` есть thread-local.
    static IMAGES: images::Images = images::Images::new(true);
    /// Текущий API: им пользуются скачивание и «О треке», где нет своей копии.
    static CURRENT_API: RefCell<Option<Arc<api::Api>>> = const { RefCell::new(None) };
    /// Подложки «Моей волны» по цвету: рендерятся один раз на цвет.
    static BLOBS: RefCell<blob::Blobs> = RefCell::new(blob::Blobs::default());
    /// Трек, для которого сейчас выбраны цвета настроения.
    static MOOD_TRACK: RefCell<String> = RefCell::new("\u{0}".to_string());
    /// Таймер скрытия тоста живёт на UI-потоке.
    static TOAST_TIMER: RefCell<Option<slint::Timer>> = const { RefCell::new(None) };
    /// Трек, для которого сейчас загружается обложка: поздний ответ старого
    /// трека не должен перерисовать новый.
    static COVER_TRACK: RefCell<String> = const { RefCell::new(String::new()) };
    /// То же для крупной обложки полноэкранного плеера: свой запрос и свой
    /// сторож, чтобы 600 px не подменяли картинку мини-плеера.
    static COVER_BIG_TRACK: RefCell<String> = const { RefCell::new(String::new()) };
    /// Ключ показанной очереди: id текущего трека и id строк `upcoming`.
    /// Модель Slint пересобирается только при смене ключа, не каждые 300 мс.
    static QUEUE_IDS: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
    /// Ожидание запуска волны: трек в момент запроса и время запроса.
    static WAVE_START: RefCell<Option<WaveStart>> = const { RefCell::new(None) };
}

/// Запрос волны, для которого ещё показывается «Включаем „Мою волну“…».
/// Индикатор снимается по смене трека, загрузке, ошибке или таймауту: новый
/// трек иногда приходит быстрее первого тика 300 мс, и `loading` не попадает
/// в UI, из-за чего кнопка оставалась заблокированной до перезапуска.
struct WaveStart {
    track: Option<String>,
    at: Instant,
}

fn time(sec: f32) -> String {
    let s = sec.max(0.0).round() as u64;
    if s >= 3600 {
        format!("{}:{:02}:{:02}", s / 3600, s % 3600 / 60, s % 60)
    } else {
        format!("{}:{:02}", s / 60, s % 60)
    }
}

/// Запомнить API текущего входа: им пользуются экраны без своей копии.
pub(crate) fn set_current_api(api: Option<Arc<api::Api>>) {
    CURRENT_API.with(|a| *a.borrow_mut() = api);
}

/// API текущего входа, если аккаунт уже подключён.
pub(crate) fn current_api() -> Option<Arc<api::Api>> {
    CURRENT_API.with(|a| a.borrow().clone())
}

/// Запомнить, что запуск волны ожидается. Вызывается до `Cmd::Wave` /
/// `Cmd::TuneWave`, чтобы `sync_now` мог отличить новый трек от прежнего.
pub(crate) fn note_wave_start(player: &Player) {
    let track = player.state().track.as_ref().map(|t| t.id.clone());
    WAVE_START.with(|slot| *slot.borrow_mut() = Some(WaveStart { track, at: Instant::now() }));
}

/// Сбросить ожидание волны (выход из аккаунта, новый вход).
fn reset_wave_start() {
    WAVE_START.with(|slot| *slot.borrow_mut() = None);
}

/// Короткое сообщение внизу экрана. Вызывается только на UI-потоке.
pub(crate) fn show_toast(ui: &App, text: &str) {
    let toast = ui.global::<Toast>();
    toast.set_text(text.into());
    toast.set_visible(true);
    TOAST_TIMER.with(|slot| {
        let mut slot = slot.borrow_mut();
        let timer = slot.get_or_insert_with(slint::Timer::default);
        let weak = ui.as_weak();
        timer.start(slint::TimerMode::SingleShot, Duration::from_millis(2600), move || {
            if let Some(ui) = weak.upgrade() {
                ui.global::<Toast>().set_visible(false);
            }
        });
    });
}

/// Предупредить один раз за сессию, если у аккаунта нет активной подписки
/// Яндекс Плюс: сервер в этом случае отдаёт рекламные вставки вместо треков.
pub(crate) fn warn_no_plus(ui: &App, s: &player::Shared) {
    if s.status == Status::Ready && !s.has_plus && !PLUS_WARNED.swap(true, Ordering::Relaxed) {
        log("подписка: Яндекс Плюс не активен");
        show_toast(ui, "Нет активной подписки Яндекс Плюс — сервер отдаёт рекламу вместо треков");
    }
}

/// Подложка плеера по настроению трека: три оттенка и размытая арка.
/// Пересобирается только при смене трека, а не каждые 300 мс.
fn sync_mood(ui: &App, track: Option<&api::Track>) {
    let id = track.map(|t| t.id.as_str()).unwrap_or("");
    let changed = MOOD_TRACK.with(|key| {
        let mut key = key.borrow_mut();
        if key.as_str() == id {
            return false;
        }
        *key = id.to_string();
        true
    });
    if !changed {
        return;
    }
    let palette = mood::palette(track.and_then(|t| t.mood));
    let color = |c: mood::Rgb| slint::Color::from_rgb_f32(c[0], c[1], c[2]);
    let now = ui.global::<Now>();
    now.set_mood_color_1(color(palette[0]));
    now.set_mood_color_2(color(palette[2]));
    now.set_mood_color_3(color(palette[4]));
    let tint = blob::tint(track.and_then(|t| t.color));
    let image = BLOBS.with(|b| b.borrow_mut().get(tint));
    now.set_mood_blob(image);
}

/// Строки «Далее» из `Shared.upcoming`. Ключ включает id текущего трека:
/// смена трека обновляет очередь, даже если хвост успел совпасть.
fn sync_queue(ui: &App, s: &player::Shared) {
    let mut ids: Vec<String> = Vec::with_capacity(s.upcoming.len() + 1);
    ids.push(s.track.as_ref().map(|track| track.id.clone()).unwrap_or_default());
    ids.extend(s.upcoming.iter().map(|track| track.id.clone()));
    let changed = QUEUE_IDS.with(|key| {
        let mut key = key.borrow_mut();
        if *key == ids {
            return false;
        }
        *key = ids;
        true
    });
    if !changed {
        return;
    }

    let now = ui.global::<Now>();
    let rows: Vec<Row> = s
        .upcoming
        .iter()
        .map(|track| Row {
            title: track.title.clone().into(),
            subtitle: track_artists(track).into(),
            cover: Image::default(),
            explicit: track.explicit,
            round: false,
        })
        .collect();
    let model = Rc::new(VecModel::from(rows));
    now.set_queue_rows(ModelRc::from(model.clone()));

    // 48 dp — размер обложки в `TrackRow`; строк не больше 30.
    let px = (48.0 * ui.window().scale_factor()).round().max(1.0) as u32;
    for (i, track) in s.upcoming.iter().take(30).enumerate() {
        let Some(url) = track.cover_url(px) else { continue };
        let id = track.id.clone();
        let model = model.clone();
        IMAGES.with(|images| {
            images.get(&url, px, move |img| {
                // Очередь уже сменилась — поздний ответ старого трека не нужен.
                let current =
                    QUEUE_IDS.with(|key| key.borrow().get(i + 1).is_some_and(|x| x == &id));
                if !current {
                    return;
                }
                let Some(mut row) = model.row_data(i) else { return };
                row.cover = img.clone();
                model.set_row_data(i, row);
            })
        });
    }
}

/// Перенести состояние общего плеера в Slint: заголовок, обложку, прогресс,
/// статус подключения и источник.
/// Подкаст, аудиокнига или сказка: у такого трека полезна перемотка на 15/30 с.
/// Подпись исполнителей трека; если сервер их не прислал — название альбома.
pub(crate) fn track_artists(t: &api::Track) -> String {
    if t.artists.is_empty() {
        t.album_title.clone()
    } else {
        t.artists.clone()
    }
}

fn is_spoken(t: &api::Track) -> bool {
    matches!(t.kind.as_str(), "podcast-episode" | "podcast" | "audiobook" | "fairy-tale")
}

fn sync_now(ui: &App, player: &Player) {
    let s = player.state();
    let now = ui.global::<Now>();
    if now.get_playing() != s.playing {
        log(format!("плеер: playing={}", s.playing));
    }
    now.set_playing(s.playing);
    // Пауза по воле слушателя: при загрузке следующего трека `playing` тоже
    // false, но показывать «На паузе» нельзя.
    now.set_user_paused(s.paused);
    now.set_loading(s.loading);
    now.set_has_track(s.track.is_some());
    now.set_spoken(s.track.as_ref().is_some_and(is_spoken));
    // Новый трек начал грузиться, запрос волны упал, трек уже сменился или
    // ожидание затянулось — индикатор больше не нужен.
    if now.get_wave_starting() {
        let started = WAVE_START.with(|slot| {
            let mut slot = slot.borrow_mut();
            let Some(wait) = slot.as_ref() else { return false };
            let track_changed =
                s.track.as_ref().map(|t| t.id.as_str()) != wait.track.as_deref();
            let timed_out = wait.at.elapsed() > Duration::from_secs(20);
            if track_changed || timed_out {
                *slot = None;
            }
            track_changed || timed_out
        });
        // `s.error` — видимая ошибка (в том числе «Не удалось получить треки
        // волны»): индикатор снимается сразу, не дожидаясь 20-секундного
        // таймаута. `Status::Failed` покрывает отказ входа, когда ошибки нет.
        if started || s.loading || s.error.is_some() || matches!(s.status, Status::Failed(_)) {
            now.set_wave_starting(false);
            WAVE_START.with(|slot| *slot.borrow_mut() = None);
        }
    }
    now.set_progress(if s.duration > 0.0 { (s.position / s.duration).clamp(0.0, 1.0) } else { 0.0 });
    now.set_position_text(time(s.position).into());
    now.set_duration_text(time(s.duration).into());
    now.set_source(
        match &s.source {
            Source::Wave => "Моя волна",
            Source::Seed { header, .. } => header.as_str(),
            Source::List { title, .. } => title.as_str(),
        }
        .into(),
    );
    // «Закрепить волну» в настройках: цель — station:SEED текущей волны.
    let wave_target = pins::wave_target(&s.source);
    ui.set_wave_can_pin(wave_target.is_some());
    ui.set_wave_pinned(wave_target.as_deref().is_some_and(pins::is_pinned));
    let status = match s.error.as_ref() {
        Some((e, _)) => netmsg::friendly(e),
        None => match &s.status {
            Status::LoggedOut => String::new(),
            Status::Connecting => "Подключаемся…".to_string(),
            Status::Ready if s.track.is_none() => "Можно включить «Мою волну»".to_string(),
            Status::Ready => String::new(),
            Status::Failed(e) => netmsg::friendly(e),
        },
    };
    now.set_status(status.into());
    if s.playing {
        warn_no_plus(ui, &s);
    }
    now.set_liked(s.track.as_ref().is_some_and(|t| player.is_liked(&t.id)));
    // Кнопка «⇩» показывает, качается ли текущий трек и лежит ли он в кэше.
    let (downloading, downloaded) = match &s.track {
        Some(t) => (download::is_downloading(&t.id), offline::has(&t.id)),
        None => (false, false),
    };
    now.set_downloading(downloading);
    now.set_downloaded(downloaded);
    now.set_repeat(match s.repeat {
        Repeat::Off => 0,
        Repeat::All => 1,
        Repeat::One => 2,
    });
    now.set_shuffle(s.shuffle);
    sync_queue(ui, &s);
    lyrics::sync(ui, &s);
    sync_mood(ui, s.track.as_ref());
    about::sync(s.track.as_ref());

    match &s.track {
        Some(track) => {
            now.set_title(track.title.clone().into());
            now.set_artists(track_artists(track).into());
            now.set_version(track.version.clone().into());
            now.set_artist_id(
                track
                    .artist_list
                    .iter()
                    .find(|a| !a.id.is_empty())
                    .map(|a| a.id.clone())
                    .unwrap_or_default()
                    .into(),
            );
            let changed = COVER_TRACK.with(|id| {
                let mut id = id.borrow_mut();
                if *id == track.id {
                    false
                } else {
                    *id = track.id.clone();
                    true
                }
            });
            if changed {
                now.set_cover(Image::default());
                let px = (96.0 * ui.window().scale_factor()).round().max(1.0) as u32;
                if let Some(url) = track.cover_url(px) {
                    let weak = ui.as_weak();
                    let id = track.id.clone();
                    IMAGES.with(|images| {
                        images.get(&url, px, move |img| {
                            let current = COVER_TRACK.with(|c| c.borrow().clone());
                            if current != id {
                                return;
                            }
                            if let Some(ui) = weak.upgrade() {
                                ui.global::<Now>().set_cover(img.clone());
                            }
                        })
                    });
                }
            }

            // Крупная обложка для полноэкранного плеера: отдельный размер,
            // запись в кэше и сторож поздних ответов.
            let big_changed = COVER_BIG_TRACK.with(|id| {
                let mut id = id.borrow_mut();
                if *id == track.id {
                    false
                } else {
                    *id = track.id.clone();
                    true
                }
            });
            if big_changed {
                now.set_cover_big(Image::default());
                // 600 px хватает и на 288-логических точках при scale 2, и на
                // большом экране; фиксированный размер не раздувает кэш.
                let px = 600u32;
                if let Some(url) = track.cover_url(px) {
                    let weak = ui.as_weak();
                    let id = track.id.clone();
                    IMAGES.with(|images| {
                        images.get(&url, px, move |img| {
                            let current = COVER_BIG_TRACK.with(|c| c.borrow().clone());
                            if current != id {
                                return;
                            }
                            if let Some(ui) = weak.upgrade() {
                                ui.global::<Now>().set_cover_big(img.clone());
                            }
                        })
                    });
                }
            }
        }
        None => {
            let had = COVER_TRACK.with(|id| {
                let mut id = id.borrow_mut();
                let had = !id.is_empty();
                id.clear();
                had
            });
            let had_big = COVER_BIG_TRACK.with(|id| {
                let mut id = id.borrow_mut();
                let had = !id.is_empty();
                id.clear();
                had
            });
            if had {
                now.set_title("Ничего не играет".into());
                now.set_artists("".into());
                now.set_version("".into());
                now.set_artist_id("".into());
                now.set_cover(Image::default());
            }
            if had_big {
                now.set_cover_big(Image::default());
            }
        }
    }
}

fn set_login_screen(weak: &slint::Weak<App>, gen: u64, code: String, hint: String) {
    let weak = weak.clone();
    let _ = slint::invoke_from_event_loop(move || {
        if LOGIN_GEN.load(Ordering::SeqCst) != gen {
            return;
        }
        if let Some(ui) = weak.upgrade() {
            ui.set_login_code(code.into());
            ui.set_login_hint(hint.into());
        }
    });
}

/// Выход в экран входа: убрать данные аккаунта, токен и скачанные треки.
/// `notice` объясняет, почему вход понадобился снова (например, истёк срок).
fn leave_account(ui: &App, player: &Player, sleep_timer: &Rc<RefCell<sleep::SleepTimer>>, notice: &str) {
    // Старый поток опроса не должен вернуть аккаунт после выхода.
    LOGIN_GEN.fetch_add(1, Ordering::SeqCst);
    session::invalidate();
    set_current_api(None);
    // Сначала останавливаем загрузку, иначе она допишет файл после очистки.
    download::cancel();
    offline::clear();
    // Обложки прошлого аккаунта не должны остаться ни в памяти, ни в кэше.
    IMAGES.with(|images| images.clear());
    BLOBS.with(|blobs| blobs.borrow_mut().clear());
    ui.global::<Now>().set_wave_starting(false);
    reset_wave_start();
    PLUS_WARNED.store(false, Ordering::Relaxed);
    devices::clear();
    ui.set_history_open(false);
    ui.set_playlists_open(false);
    ui.set_downloads_open(false);
    ui.set_legal_open(false);
    netretry::clear();
    {
        let downloads = ui.global::<Downloads>();
        downloads.set_busy(false);
        downloads.set_status("".into());
    }
    search::clear();
    collection::clear();
    artist::clear();
    profile::clear();
    offline_view::clear();
    about::clear();
    home::clear();
    nonmusic::clear();
    lyrics::clear();
    wave_tune::clear();
    track_menu::clear();
    pins::clear();
    // Таймер сна пережил бы выход и выключил чужую сессию.
    *sleep_timer.borrow_mut() = sleep::SleepTimer::default();
    sleep::remove();
    {
        let now = ui.global::<Now>();
        now.set_timer_on(false);
        now.set_timer_left("".into());
        now.set_timer_open(false);
        now.set_queue_open(false);
    }
    player.send(Cmd::Logout);
    let mut cfg = config::Config::load();
    cfg.forget_token();
    cfg.forget_refresh();
    cfg.token_expires = None;
    cfg.save();
    log("выход: токен удалён");
    start_login(ui, player.clone(), notice);
}

/// Сессия кончилась сама: вернуться на экран входа с объяснением.
pub(crate) fn expire_session(ui: &App, player: &Player, sleep_timer: &Rc<RefCell<sleep::SleepTimer>>, notice: &str) {
    log(format!("вход: сессия истекла ({notice})"));
    leave_account(ui, player, sleep_timer, notice);
}

/// Вход по коду устройства: приложение показывает код, пользователь вводит его
/// на ya.ru/device, поток ждёт подтверждения и сохраняет токен.
///
/// `notice` — почему пришлось войти заново (истёк срок); он показывается вместе
/// с кодом, чтобы экран входа не появился без объяснения.
fn start_login(ui: &App, player: Player, notice: &str) {
    let gen = LOGIN_GEN.fetch_add(1, Ordering::SeqCst) + 1;
    session::invalidate();
    offline::close();
    let notice = notice.trim().to_string();
    ui.set_logged_in(false);
    ui.global::<Now>().set_wave_starting(false);
    reset_wave_start();
    ui.set_login_code("".into());
    ui.set_login_hint("Получаем код…".into());

    let weak = ui.as_weak();
    // Плеер нужен коллекции и главной в UI-колбэке после входа: клонируем до `move`.
    let collection_player = player.clone();
    let home_player = player.clone();
    let search_player = player.clone();
    std::thread::Builder::new()
        .name("login".into())
        .spawn(move || {
            let set = |code: String, hint: String| set_login_screen(&weak, gen, code, hint);
            let dc = match auth::device_code(env!("APP_NAME"), sys::hostname().as_deref()) {
                Ok(dc) => dc,
                Err(e) => {
                    return set(
                        String::new(),
                        netmsg::friendly(&format!("Не удалось получить код: {e}")),
                    )
                }
            };
            log(format!("вход: код устройства {}", dc.user_code));
            set(
                dc.user_code.clone(),
                if notice.is_empty() {
                    "Откройте ya.ru/device и введите этот код. Можно на этом же телефоне.".into()
                } else {
                    format!("{notice} Откройте ya.ru/device и введите этот код. Можно на этом же телефоне.")
                },
            );
            let deadline = std::time::Instant::now() + Duration::from_secs(dc.expires_in);
            while std::time::Instant::now() < deadline {
                std::thread::sleep(Duration::from_secs(dc.interval));
                if LOGIN_GEN.load(Ordering::SeqCst) != gen {
                    return;
                }
                match auth::poll(&dc.device_code) {
                    auth::Poll::Pending => continue,
                    auth::Poll::Failed(e) => {
                        return set(
                            String::new(),
                            netmsg::friendly(&format!("Вход не удался: {e}")),
                        )
                    }
                    auth::Poll::Done(token) => {
                        let mut cfg = config::Config::load();
                        cfg.token = Some(token.access.clone());
                        cfg.refresh_token = token.refresh.clone();
                        cfg.token_expires = token.expires_in.map(|s| config::now_secs() + s);
                        cfg.save();
                        log("вход: токен получен и сохранён");
                        crate::offline::open();
                        let access = token.access.clone();
                        player.send(Cmd::Login(access.clone()));

                        let weak = weak.clone();
                        let _ = slint::invoke_from_event_loop(move || {
                            if LOGIN_GEN.load(Ordering::SeqCst) != gen {
                                return;
                            }
                            if let Some(ui) = weak.upgrade() {
                                ui.set_login_code("".into());
                                ui.set_login_hint("".into());
                                let api = Arc::new(api::Api::new(&access));
                                set_current_api(Some(api.clone()));
                                let images = IMAGES.with(|i| i.clone());
                                lyrics::start(&ui, api.clone());
                                search::start(&ui, api.clone(), images.clone(), search_player.clone());
                                nonmusic::start(&ui, api.clone(), images.clone(), home_player.clone());
                                pins::start(&ui, api.clone(), images.clone(), home_player.clone());
                                home::start(&ui, api.clone(), images.clone(), home_player);
                                artist::start(&ui, api.clone(), images.clone(), collection_player.clone());
                                profile::start(&ui, api.clone(), images.clone(), collection_player.clone());
                                wave_tune::start(&ui, api.clone(), images.clone(), collection_player.clone());
                                about::start(&ui, api.clone());
                                collection::start(&ui, api, images, collection_player);
                                home::ensure_loaded();
                                ui.set_logged_in(true);
                                session::ready();
                                session::refresh_if_needed();
                            }
                        });
                        return;
                    }
                }
            }
            set(String::new(), "Код устарел. Нажмите «Получить новый код».".into());
        })
        .expect("login thread");
}

/// Запустить приложение. Возвращает ошибку платформы, если окно не создалось.
pub fn run() -> Result<(), slint::PlatformError> {
    sys::init();
    sys::apply_scale_override();
    // Ядро не знает путей платформы: задаём папки и хранилище токенов до
    // первого Config::load и первого log(), иначе они уйдут во временный каталог.
    config::init(
        config::resolve_app_dir(&sys::config_base()),
        sys::cache_base().join("yamusic-rs"),
        config::Secrets { open: secret::open, seal: secret::seal, forget: secret::forget },
    );
    // cpal/ALSA на Авроре не видит PulseAudio: подставляем свой транспорт.
    yamusic_core::audio::output::set_default_output(output::open);
    // Подробный режим включается файлом `perf` рядом с log.txt: счётчик кадров
    // Slint читает переменную окружения при первом кадре.
    perf::init();
    perf::start();
    log("aurora: run()");

    let ui = App::new()?;
    // Кэш обложек (и его потоки) создаём сразу на UI-потоке, а не из таймера.
    IMAGES.with(|_| ());
    perf::mark("UI создан");
    // Аврора связывает окно с .desktop по Wayland app_id. Slint сам его не
    // выставляет, и без этого окно считается чужим: приложение запускается,
    // но остаётся обложкой на домашнем экране и не открывается на весь экран.
    // RuntimeManager передаёт AURORA_APP_ID; при ручном запуске берём имя пакета.
    let app_id = std::env::var("AURORA_APP_ID")
        .unwrap_or_else(|_| "ru.lifeteo.yamusicrs".to_string());
    match slint::set_xdg_app_id(app_id.clone()) {
        Ok(()) => log(format!("aurora: app_id={app_id}")),
        Err(err) => log(format!("aurora: app_id {app_id}: {err}")),
    }
    intents::start(app_id.clone());
    // Версия с номером сборки из spec: «1.1.9-72».
    ui.set_version(format!("{}-{}", env!("CARGO_PKG_VERSION"), env!("APP_BUILD")).into());
    // Каталог aurorarepos проверяем один раз за запуск: если там новее пара
    // `ver`+`release`, показываем тост и пометку в профиле. Сбой сети молчит.
    update::check(&ui);
    // На реальном устройстве окно рисуется под системным статус-баром.
    // На эмуляторе системной панели нет, оставляем 0. Панель занимает 44
    // физических пикселя, а Slint работает в логических: делим на scale.
    let scale = ui.window().scale_factor().max(1.0);
    ui.global::<Chrome>()
        .set_top_inset(if cfg!(target_arch = "aarch64") { 44.0 / scale } else { 0.0 });
    // На телефоне окно занимает весь экран; на эмуляторе это просто 360×800.
    ui.window().set_fullscreen(true);

    // Плеер живёт в своём потоке; MPRIS и системные ресурсы подключаются сразу,
    // ещё до входа в аккаунт.
    let player = Player::spawn(std::sync::Arc::new(|| {}));
    // Офлайн-кэш: плеер сначала спрашивает локальный файл, потом сеть.
    offline::init();
    player::set_local_track(Some(Arc::new(|t: &api::Track| offline::lookup(&t.id))));
    // Громкость на телефоне задают системные кнопки; свой ползунок не нужен.
    player.send(Cmd::Volume(1.0));
    media::start(player.clone());
    // Кнопки на карточке приложения в переключателе задач.
    cover_actions::start(player.clone());
    // Экран скачанного: читает локальный кэш и не зависит от сети.
    offline_view::start(&ui, player.clone());
    log("aurora: media запущен");
    perf::mark("плеер и медиа");
    // Шторка действий с треком нужна везде, где есть строки треков.
    track_menu::start(&ui, player.clone(), IMAGES.with(|i| i.clone()));
    // Выбор устройства воспроизведения через Ynison.
    devices::start(&ui, player.clone());
    // Таймер сна: остаток считается в общем тике 300 мс.
    let sleep_timer = Rc::new(RefCell::new(sleep::SleepTimer::default()));
    // Режим «по времени» переживает перезапуск; истёкший файл удаляется.
    sleep::load(&sleep_timer);
    // Продление входа: окно и плеер нужны, чтобы после продления обновить все
    // страницы и вернуть пользователя на экран входа, если сессия кончилась.
    session::start(&ui, player.clone(), sleep_timer.clone());

    // Сохранённый токен — сразу в аккаунт; иначе показываем код устройства.
    let cfg = config::Config::load();
    // Настройки звука применяем до входа: качество влияет на выбор потока,
    // кроссфейд — на запуск следующего трека.
    api::QUALITY.store(cfg.quality, Ordering::Relaxed);
    ui.global::<Now>().set_quality(cfg.quality.into());
    ui.set_quality_index(cfg.quality.into());
    ui.set_crossfade_on(cfg.crossfade_secs > 0);
    ui.set_crossfade_len(cfg.crossfade_len.clamp(1, 10) as i32);
    ui.set_wave_motion(cfg.wave_motion);
    player.send(Cmd::Crossfade(cfg.crossfade()));
    // Эквалайзер применяем до входа, как и остальные настройки звука: пресет
    // и полосы уже действуют на первый включённый трек.
    player.eq.set(cfg.eq_on, cfg.eq_preamp, &cfg.eq_gains);
    ui.set_eq_on(cfg.eq_on);
    let eq_preset = cfg.eq_preset.min(eq::PRESETS.len() - 1);
    ui.set_eq_preset(eq_preset as i32);
    let eq_names: Vec<slint::SharedString> =
        eq::PRESETS.iter().map(|(name, _)| (*name).into()).collect();
    ui.set_eq_presets(ModelRc::new(VecModel::from(eq_names)));
    ui.set_eq_gains(ModelRc::new(VecModel::from(cfg.eq_gains.to_vec())));
    if let Some(token) = cfg.token.clone() {
        log("вход: найден сохранённый токен");
        // Файлы прошлой сессии можно играть сразу, ещё до ответа профиля.
        offline::open();
        let api = Arc::new(api::Api::new(&token));
        set_current_api(Some(api.clone()));
        let images = IMAGES.with(|i| i.clone());
        lyrics::start(&ui, api.clone());
        search::start(&ui, api.clone(), images.clone(), player.clone());
        nonmusic::start(&ui, api.clone(), images.clone(), player.clone());
        pins::start(&ui, api.clone(), images.clone(), player.clone());
        home::start(&ui, api.clone(), images.clone(), player.clone());
        artist::start(&ui, api.clone(), images.clone(), player.clone());
        profile::start(&ui, api.clone(), images.clone(), player.clone());
        wave_tune::start(&ui, api.clone(), images.clone(), player.clone());
        about::start(&ui, api.clone());
        collection::start(&ui, api, images, player.clone());
        home::ensure_loaded();
        ui.set_logged_in(true);
        player.send(Cmd::Login(token));
        session::ready();
        // Токен мог истечь, пока приложение было закрыто: продлеваем заранее.
        session::refresh_if_needed();
        perf::mark("аккаунт");
    } else {
        // Токена нет: остатки офлайн-кэша не должны пережить выход.
        offline::clear();
        start_login(&ui, player.clone(), "");
        perf::mark("экран входа");
    }

    {
        let player = player.clone();
        ui.global::<Now>().on_play_pause(move || {
            player.send(Cmd::PlayPause);
            log("плеер: play/pause");
        });
    }

    {
        let player = player.clone();
        ui.global::<Now>().on_next(move || {
            player.send(Cmd::Next);
            log("плеер: следующий трек");
        });
    }

    {
        let player = player.clone();
        ui.global::<Now>().on_prev(move || {
            player.send(Cmd::Prev);
            log("плеер: предыдущий трек");
        });
    }

    {
        let player = player.clone();
        ui.global::<Now>().on_seek(move |value| {
            let s = player.state();
            if s.duration > 0.0 {
                player.seek(value.clamp(0.0, 1.0) * s.duration);
            }
        });
    }

    {
        // Перемотка выпуска подкаста или главы книги на 15/30 секунд.
        let player = player.clone();
        ui.global::<Now>().on_seek_by(move |delta| {
            let s = player.state();
            if s.duration > 0.0 {
                player.seek((s.position + delta).clamp(0.0, s.duration));
            }
        });
    }

    {
        // Тап по строке синхронного текста: переход на её время.
        let player = player.clone();
        ui.global::<Now>().on_seek_lyric(move |index| {
            if let Some(t) = lyrics::time_at(index) {
                log(format!("текст: переход на {t:.1} с"));
                player.seek(t);
            }
        });
    }

    {
        let player = player.clone();
        ui.global::<Now>().on_like(move || {
            let Some(track) = player.state().track.clone() else { return };
            log(format!("плеер: лайк {}", track.title));
            player.send(Cmd::LikeTrack(track, None));
        });
    }

    {
        let weak = ui.as_weak();
        let player = player.clone();
        ui.global::<Now>().on_toggle_repeat(move || {
            let next = match player.state().repeat {
                Repeat::Off => Repeat::All,
                Repeat::All => Repeat::One,
                Repeat::One => Repeat::Off,
            };
            player.send(Cmd::Repeat(next));
            // Не ждём тика 300 мс: подсветка кнопки переключается сразу.
            if let Some(ui) = weak.upgrade() {
                ui.global::<Now>().set_repeat(match next {
                    Repeat::Off => 0,
                    Repeat::All => 1,
                    Repeat::One => 2,
                });
            }
            log(format!("плеер: повтор {next:?}"));
        });
    }

    {
        let weak = ui.as_weak();
        let player = player.clone();
        ui.global::<Now>().on_toggle_shuffle(move || {
            let on = !player.state().shuffle;
            player.send(Cmd::Shuffle(on));
            if let Some(ui) = weak.upgrade() {
                ui.global::<Now>().set_shuffle(on);
            }
            log(format!("плеер: перемешивание {on}"));
        });
    }

    {
        let weak = ui.as_weak();
        ui.global::<Now>().on_toggle_queue(move || {
            if let Some(ui) = weak.upgrade() {
                let now = ui.global::<Now>();
                now.set_queue_open(!now.get_queue_open());
            }
        });
    }

    {
        let player = player.clone();
        let sleep_timer = sleep_timer.clone();
        ui.global::<Now>().on_start_timer(move |minutes, end_of_track| {
            let timer = if end_of_track {
                // «После трека» без текущего трека ставить не на что.
                let Some(id) = player.state().track.as_ref().map(|t| t.id.clone()) else {
                    log("таймер сна: нет трека");
                    return;
                };
                sleep::SleepTimer { at: None, after_track: Some(id) }
            } else {
                sleep::SleepTimer {
                    at: Some(Instant::now() + Duration::from_secs(minutes.clamp(1, 240) as u64 * 60)),
                    after_track: None,
                }
            };
            *sleep_timer.borrow_mut() = timer;
            // Сохраняем только режим «по времени»; «после трека» после
            // перезапуска не восстановить, поэтому `save` удалит файл.
            sleep::save(&sleep_timer);
            log(format!("таймер сна: {} мин, после трека={end_of_track}", minutes.clamp(1, 240)));
        });
    }

    {
        let weak = ui.as_weak();
        let sleep_timer = sleep_timer.clone();
        ui.global::<Now>().on_stop_timer(move || {
            *sleep_timer.borrow_mut() = sleep::SleepTimer::default();
            sleep::remove();
            // Не ждём тика 300 мс: панель и кнопка гаснут сразу.
            if let Some(ui) = weak.upgrade() {
                let now = ui.global::<Now>();
                now.set_timer_on(false);
                now.set_timer_left("".into());
            }
            log("таймер сна: выключен");
        });
    }

    {
        let weak = ui.as_weak();
        let player = player.clone();
        ui.global::<Now>().on_jump(move |index| {
            let index = index.max(0) as usize;
            let s = player.state();
            let Some(track) = s.upcoming.get(index) else { return };
            if s.status != Status::Ready {
                log("очередь: аккаунт ещё не готов");
                return;
            }
            log(format!("очередь: играем «{}»", track.title));
            player.send(Cmd::Jump(index));
            // Панель закрывается сразу, не дожидаясь следующего тика.
            if let Some(ui) = weak.upgrade() {
                ui.global::<Now>().set_queue_open(false);
            }
        });
    }

    // Скелет UI рисует состояние плеера по общему `Shared`.
    let timer = slint::Timer::default();
    let mut ticks = 0i32;
    {
        let weak = ui.as_weak();
        let player = player.clone();
        let sleep_timer = sleep_timer.clone();
        timer.start(slint::TimerMode::Repeated, Duration::from_millis(300), move || {
            let Some(ui) = weak.upgrade() else { return };
            // Повторный тап по иконке: RuntimeManager присылает Start уже
            // работающему экземпляру. hide/show заставляет композитор заново
            // показать окно; без этого оно остаётся свёрнутым или чёрным.
            if intents::take_restart() {
                log("интенты: Start — поднимаю окно");
                if let Err(err) = ui.show() {
                    log(format!("интенты: окно не поднялось: {err}"));
                }
                ui.window().set_fullscreen(true);
                ui.window().request_redraw();
            }
            if ticks == 10 {
                intents::arm();
            }
            // На Авроре первый show иногда не доходит до композитора, а после
            // сворачивания и повторного открытия окно поднимается без
            // перерисовки. Первые 9 секунд толкаем redraw часто, дальше —
            // примерно раз в секунду, чтобы вернувшееся окно получило кадр.
            if ticks < 30 || ticks % 3 == 0 {
                ui.window().request_redraw();
            }
            ticks += 1;
            sync_now(&ui, &player);
            cover_actions::sync(&ui, &player);
            cover::ensure_started(&ui);
            cover::sync(&ui);
            sleep::tick(&ui, &player, &sleep_timer);
            session::tick(&player);
            // Замеры старта, кадров и памяти: пишет только UI-поток.
            perf::tick(&ui);
            // Раз в час проверяем срок токена: приложение может работать сутками.
            if ticks > 0 && ticks % 12_000 == 0 {
                session::refresh_if_needed();
            }
            // Коллекция открыта раньше, чем плеер получил uid: повторяем
            // загрузку из общего таймера, пока аккаунт не подключится.
            if ui.get_tab() == 1 {
                collection::ensure_loaded();
            }
            if ui.get_tab() == 0 {
                home::ensure_loaded();
            }
            if ui.get_tab() == 3 {
                profile::ensure_loaded();
            }
            // Закрепы нужны только на главной, но грузятся один раз за вход.
            if ui.get_tab() == 0 {
                pins::ensure_loaded();
            }
            if ui.get_shelf_open() {
                nonmusic::ensure_loaded();
            }
            // Короткий обрыв сети: повторяем видимый экран без нажатия.
            netretry::tick(&ui, || start_login(&ui, player.clone(), ""));
        });
    }

    let weak = ui.as_weak();
    ui.on_select_tab(move |tab| {
        if let Some(ui) = weak.upgrade() {
            ui.set_history_open(false);
            ui.set_playlists_open(false);
            ui.set_downloads_open(false);
            ui.set_legal_open(false);
            ui.set_tab(tab.clamp(0, 3));
            if ui.get_tab() == 1 {
                collection::ensure_loaded();
            }
            if ui.get_tab() == 0 {
                home::ensure_loaded();
            }
            if ui.get_tab() == 3 {
                profile::ensure_loaded();
            }
        }
    });

    {
        // Экран «Скачанное»: данные только из локального кэша.
        let offline = ui.global::<Offline>();
        offline.on_retry(offline_view::refresh);
        offline.on_play(offline_view::play);
        offline.on_menu(offline_view::menu);
    }

    {
        let weak = ui.as_weak();
        let player = player.clone();
        ui.on_play_wave(move || {
            let Some(ui) = weak.upgrade() else { return };
            if ui.global::<Now>().get_wave_starting() {
                return;
            }
            if player.state().status != Status::Ready {
                log("плеер: аккаунт ещё не готов");
                ui.global::<Now>().set_status("Подключаемся…".into());
                return;
            }
            log("плеер: моя волна");
            note_wave_start(&player);
            ui.global::<Now>().set_wave_starting(true);
            player.send(Cmd::Wave(Source::Wave));
            // `Cmd::Wave` только наполняет очередь; играть начинает `Resume`.
            player.send(Cmd::Resume);
        });
    }

    {
        let weak = ui.as_weak();
        ui.on_open_current_artist(move || {
            let Some(ui) = weak.upgrade() else { return };
            let id = ui.global::<Now>().get_artist_id().to_string();
            if !id.is_empty() {
                artist::open(&id);
            }
        });
    }

    ui.on_open_vibe(nonmusic::open_vibe);
    ui.on_open_stash(nonmusic::open_stash);

    ui.on_search_submit(|text| search::submit(text.to_string()));
    ui.on_search_activate(search::activate);
    ui.on_search_edited(|text| search::edited(text.to_string()));
    ui.on_search_shown(search::shown);
    ui.on_search_clear_history(search::clear_history);

    ui.on_collection_select(collection::segment);
    ui.on_collection_open(collection::open);
    ui.on_collection_play(collection::play);
    ui.on_collection_back(collection::back);
    ui.on_collection_retry(collection::retry);
    ui.on_collection_download(collection::download_detail);
    ui.on_collection_toggle_pin(collection::toggle_pin);
    ui.on_artist_back(artist::back);
    ui.on_artist_view_back(artist::view_back);
    ui.on_artist_play_all(artist::play_all);
    ui.on_artist_play_track(artist::play_track);
    ui.on_artist_open_album(artist::open_album);
    ui.on_artist_open_similar(artist::open_similar);
    ui.on_artist_retry(artist::retry);
    ui.on_artist_all_tracks(artist::show_all_tracks);
    ui.on_artist_all_albums(artist::show_all_albums);
    ui.on_artist_list_retry(artist::retry_list);
    ui.on_artist_like(artist::toggle_like);
    ui.on_artist_wave(artist::play_wave);
    ui.on_artist_pin(artist::toggle_pin);
    ui.on_open_pin(pins::open);
    ui.on_unpin_pin(pins::unpin);
    ui.on_open_wave_settings(wave_tune::open);
    ui.on_close_wave_settings(wave_tune::close);
    ui.on_tune_wave(wave_tune::tune);
    ui.on_wave_reset(wave_tune::reset);
    ui.on_wave_pin(pins::toggle_wave);
    ui.on_search_menu(search::menu);
    ui.on_collection_menu(collection::menu);
    ui.on_artist_menu(artist::menu);
    ui.on_home_menu(home::menu);
    ui.on_close_track_menu(track_menu::close);
    ui.on_track_menu_action(|id| track_menu::action(&id));
    ui.on_close_playlist_picker(track_menu::close_playlists);
    ui.on_pick_playlist(track_menu::pick_playlist);
    ui.on_create_playlist(track_menu::create_playlist);
    ui.global::<Now>().on_queue_menu(track_menu::open_queue);
    ui.on_home_activate(home::activate);
    ui.on_home_retry(home::retry);
    ui.on_shelf_back(nonmusic::back);
    ui.on_shelf_retry(nonmusic::retry);
    ui.on_shelf_activate(nonmusic::activate);
    ui.on_shelf_menu(nonmusic::menu);

    ui.on_open_url(|url| sys::open_url(&url));
    ui.on_open_login(|| sys::open_url("https://ya.ru/device"));
    ui.on_test_sound(tone::start);

    {
        let profile = ui.global::<Profile>();
        profile.on_retry(profile::retry);
        profile.on_open_playlist(profile::open_playlist);
        profile.on_play_history(profile::play_history);
        profile.on_history_menu(profile::menu_history);
        profile.on_download_likes(profile::download_likes);
        profile.on_open_link(|url| sys::open_url(&url));
    }

    {
        let weak = ui.as_weak();
        let player = player.clone();
        ui.global::<Now>().on_download(move || {
            let Some(ui) = weak.upgrade() else { return };
            let Some(track) = player.state().track.clone() else {
                show_toast(&ui, "Сейчас ничего не играет");
                return;
            };
            warn_no_plus(&ui, &player.state());
            if offline::has(&track.id) {
                show_toast(&ui, "Трек уже скачан");
                return;
            }
            if download::is_downloading(&track.id) {
                show_toast(&ui, "Трек уже скачивается");
                return;
            }
            let Some(api) = current_api() else {
                show_toast(&ui, "Сначала войдите в аккаунт");
                return;
            };
            log(format!("скачивание: «{}»", track.title));
            // Кнопка сразу становится «…», не дожидаясь следующего тика.
            ui.global::<Now>().set_downloading(true);
            download::start(ui.as_weak(), api, vec![track]);
        });
    }

    {
        let weak = ui.as_weak();
        let player = player.clone();
        ui.global::<Now>().on_open_about(move || {
            let Some(ui) = weak.upgrade() else { return };
            let Some(track) = player.state().track.clone() else { return };
            about::open(&ui, track);
        });
    }
    ui.global::<Now>().on_close_about(about::close);
    ui.global::<Now>().on_retry_about(about::retry);
    ui.global::<Now>().on_load_devices(devices::load);
    ui.global::<Now>().on_select_device(devices::select);
    ui.global::<Now>().on_pick_playlists(track_menu::open_current);

    {
        let weak = ui.as_weak();
        ui.on_quality_changed(move |index| {
            let quality = index.clamp(0, 2) as u8;
            let mut cfg = config::Config::load();
            cfg.quality = quality;
            cfg.save();
            api::QUALITY.store(quality, Ordering::Relaxed);
            if let Some(ui) = weak.upgrade() {
                ui.set_quality_index(quality.into());
                ui.global::<Now>().set_quality(quality.into());
            }
            log(format!("настройки: качество {quality}"));
        });
    }

    {
        let weak = ui.as_weak();
        let player = player.clone();
        ui.on_crossfade_changed(move |on| {
            let mut cfg = config::Config::load();
            let len = cfg.crossfade_len.clamp(1, 10);
            cfg.crossfade_secs = if on { len } else { 0 };
            cfg.save();
            player.send(Cmd::Crossfade(cfg.crossfade()));
            if let Some(ui) = weak.upgrade() {
                ui.set_crossfade_on(on);
            }
            log(format!("настройки: кроссфейд {on}"));
        });
    }

    {
        let weak = ui.as_weak();
        let player = player.clone();
        ui.on_crossfade_len_changed(move |len| {
            let len = len.clamp(1, 10);
            let mut cfg = config::Config::load();
            cfg.crossfade_len = len as u32;
            if cfg.crossfade_secs > 0 {
                cfg.crossfade_secs = len as u32;
            }
            cfg.save();
            player.send(Cmd::Crossfade(cfg.crossfade()));
            if let Some(ui) = weak.upgrade() {
                ui.set_crossfade_len(len);
            }
            log(format!("настройки: длина кроссфейда {len} с"));
        });
    }

    {
        let weak = ui.as_weak();
        ui.on_wave_motion_changed(move |on| {
            let mut cfg = config::Config::load();
            cfg.wave_motion = on;
            cfg.save();
            if let Some(ui) = weak.upgrade() {
                ui.set_wave_motion(on);
            }
            log(format!("настройки: движение волны {on}"));
        });
    }

    {
        let weak = ui.as_weak();
        let player = player.clone();
        ui.on_eq_toggle(move || {
            let mut cfg = config::Config::load();
            cfg.eq_on = !cfg.eq_on;
            cfg.save();
            player.eq.set(cfg.eq_on, cfg.eq_preamp, &cfg.eq_gains);
            if let Some(ui) = weak.upgrade() {
                ui.set_eq_on(cfg.eq_on);
            }
            log(format!("настройки: эквалайзер {}", cfg.eq_on));
        });
    }

    {
        let weak = ui.as_weak();
        let player = player.clone();
        ui.on_eq_preset_pick(move |index| {
            let mut cfg = config::Config::load();
            let index = index.clamp(0, eq::PRESETS.len() as i32 - 1) as usize;
            cfg.eq_preset = index;
            // Нулевой пресет — «Своя настройка»: полосы не трогаем.
            if index > 0 {
                cfg.eq_gains = eq::PRESETS[index].1;
            }
            cfg.save();
            player.eq.set(cfg.eq_on, cfg.eq_preamp, &cfg.eq_gains);
            if let Some(ui) = weak.upgrade() {
                ui.set_eq_preset(index as i32);
                ui.set_eq_gains(ModelRc::new(VecModel::from(cfg.eq_gains.to_vec())));
            }
            log(format!("настройки: пресет эквалайзера {index}"));
        });
    }

    {
        let weak = ui.as_weak();
        let player = player.clone();
        ui.on_eq_band(move |index, value| {
            let index = index.clamp(0, 9) as usize;
            // Полшага по 0,5 дБ: палец не должен давать сотые.
            let value = ((value * 2.0).round() / 2.0).clamp(-12.0, 12.0);
            let mut cfg = config::Config::load();
            // Ничего не поменялось: не пишем файл на каждый пиксель движения.
            if (cfg.eq_gains[index] - value).abs() < f32::EPSILON && cfg.eq_preset == 0 {
                return;
            }
            cfg.eq_gains[index] = value;
            // Ручная правка полосы сбрасывает пресет на «Свою настройку».
            cfg.eq_preset = 0;
            cfg.save();
            player.eq.set(cfg.eq_on, cfg.eq_preamp, &cfg.eq_gains);
            if let Some(ui) = weak.upgrade() {
                let gains = ui.get_eq_gains();
                if index < gains.row_count() {
                    gains.set_row_data(index, value);
                }
                ui.set_eq_preset(0);
            }
        });
    }

    {
        let weak = ui.as_weak();
        ui.on_eq_open_panel(move || {
            if let Some(ui) = weak.upgrade() {
                ui.set_eq_open(true);
            }
        });
    }

    {
        let weak = ui.as_weak();
        ui.on_eq_close_panel(move || {
            if let Some(ui) = weak.upgrade() {
                ui.set_eq_open(false);
            }
        });
    }

    {
        let weak = ui.as_weak();
        let player = player.clone();
        ui.on_retry_login(move || {
            if let Some(ui) = weak.upgrade() {
                start_login(&ui, player.clone(), "");
            }
        });
    }

    {
        let weak = ui.as_weak();
        ui.on_copy_login_code(move || {
            if let Some(ui) = weak.upgrade() {
                let code = ui.get_login_code().to_string();
                if sys::copy_text(&code) {
                    log(format!("вход: код {code} скопирован в буфер обмена"));
                }
            }
        });
    }

    {
        let weak = ui.as_weak();
        let player = player.clone();
        let sleep_timer = sleep_timer.clone();
        ui.on_logout(move || {
            let Some(ui) = weak.upgrade() else { return };
            // Токен ещё действует: отзываем его на сервере, а затем убираем локально.
            let cfg = config::Config::load();
            if let Some(token) = cfg.token.clone() {
                std::thread::spawn(move || match auth::revoke(&token) {
                    Ok(()) => log("выход: токен отозван"),
                    Err(e) => log(format!("выход: токен не отозван: {e}")),
                });
            }
            leave_account(&ui, &player, &sleep_timer, "");
        });
    }

    // Диагностика первого экрана на устройстве: какой размер окна выдал
    // композитор. Полезно при разборе жалоб «не запускается».
    let diag = slint::Timer::default();
    {
        let weak = ui.as_weak();
        diag.start(slint::TimerMode::SingleShot, Duration::from_secs(2), move || {
            let Some(ui) = weak.upgrade() else { return };
            let window = ui.window();
            let size = window.size();
            log(format!(
                "aurora: окно {}x{}, scale={}, visible={}, fullscreen={}",
                size.width,
                size.height,
                window.scale_factor(),
                window.is_visible(),
                window.is_fullscreen()
            ));
        });
    }

    // Закрытие окна из переключателя задач: композитор присылает
    // qt_extended_surface::Close, а Slint по умолчанию только скрывает окно.
    // Процесс после этого живёт: MPRIS и аудиоресурс остаются на месте, а
    // повторный запуск попадает в уже работающий экземпляр и окно не
    // поднимается. Поэтому завершаемся штатно, а позицию сохраняем ещё до
    // выхода из цикла: на T1 система снимает процесс раньше, чем истекают
    // три секунды player.leave(). Ждём не дольше SAVE_TIMEOUT и пишем в
    // журнал, успели ли.
    const SAVE_TIMEOUT: Duration = Duration::from_millis(1200);
    let saved = Rc::new(RefCell::new(false));
    {
        let player = player.clone();
        let saved = saved.clone();
        ui.window().on_close_requested(move || {
            log("закрытие: запрос композитора — завершаем работу");
            if player.state().playing {
                player.send(Cmd::PlayPause);
            }
            let (done, wait) = std::sync::mpsc::channel();
            player.send(Cmd::Leave(done));
            match wait.recv_timeout(SAVE_TIMEOUT) {
                Ok(()) => log("закрытие: позиция сохранена"),
                Err(_) => log("закрытие: позиция не сохранилась за отведённое время"),
            }
            *saved.borrow_mut() = true;
            if let Err(err) = slint::quit_event_loop() {
                log(format!("закрытие: quit_event_loop: {err}"));
            }
            slint::CloseRequestResponse::HideWindow
        });
    }

    let result = ui.run();
    // Окно-обложка при выходе больше не нужно.
    cover::clear();
    // Если выход был не через композитор (или обработчик не успел),
    // сохраняем позицию штатным путём: не дольше трёх секунд.
    if !*saved.borrow() {
        player.leave();
    }
    log("aurora: ui.run() завершился");
    result
}
