//! Поиск: запрос уходит в фоновый поток, обложки — через общий кэш `Images`.
//!
//! Результаты хранятся здесь же, чтобы индекс строки в UI совпадал с индексом
//! трека при запуске воспроизведения. Поздние ответы отбрасываются по номеру
//! запроса, а поздние обложки — по идентификатору трека.

use crate::api::{Api, Track};
use crate::config::log;
use crate::images::Images;
use crate::{App, Row};
use slint::{ComponentHandle, Image, Model, ModelRc, VecModel};
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

struct St {
    ui: slint::Weak<App>,
    api: Arc<Api>,
    images: Images,
    /// Номер последнего запроса: ответы старых запросов не показываются.
    seq: u64,
    tracks: Vec<Track>,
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
pub fn start(ui: &App, api: Arc<Api>, images: Images) {
    ST.with(|s| {
        *s.borrow_mut() = Some(St { ui: ui.as_weak(), api, images, seq: next_seq(), tracks: Vec::new() });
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
    let weak = ST.with(|s| s.borrow().as_ref().map(|st| st.ui.clone()));
    let Some(ui) = weak.and_then(|w| w.upgrade()) else { return };
    if ui.get_search_error().is_empty() {
        return;
    }
    let query = ui.get_search_query().to_string();
    if !query.trim().is_empty() {
        submit(query);
    }
}

/// Выполнить поиск. Пустой запрос просто сбрасывает результаты.
pub fn submit(text: String) {
    let text = text.trim().to_string();
    if text.is_empty() {
        clear();
        return;
    }

    let mut request = None;
    ST.with(|s| {
        let mut slot = s.borrow_mut();
        if let Some(st) = slot.as_mut() {
            st.seq = next_seq();
            st.tracks.clear();
            request = Some((st.seq, st.api.clone(), st.ui.clone()));
        }
    });
    let Some((seq, api, weak)) = request else { return };

    if let Some(ui) = weak.upgrade() {
        ui.set_search_query(text.clone().into());
        ui.set_search_rows(ModelRc::default());
        ui.set_search_loading(true);
        ui.set_search_error("".into());
        ui.set_search_done(false);
    }
    log(format!("поиск: «{text}»"));

    let spawned = std::thread::Builder::new().name("search".into()).spawn(move || {
        let res = api.search(&text, "all").map(|r| r.tracks);
        let _ = slint::invoke_from_event_loop(move || {
            // Забираем состояние и сразу отпускаем заимствование: загрузка
            // обложек может вызвать колбэк синхронно, если картинка в кэше.
            let state = ST.with(|s| {
                let mut slot = s.borrow_mut();
                let st = slot.as_mut()?;
                if st.seq != seq {
                    return None;
                }
                Some((st.ui.clone(), st.images.clone()))
            });
            let Some((weak, images)) = state else { return };
            let Some(ui) = weak.upgrade() else { return };
            ui.set_search_loading(false);
            ui.set_search_done(true);

            let tracks = match res {
                Ok(tracks) => tracks,
                Err(e) => {
                    let message = format!("Поиск не удался: {e}");
                    log(format!("поиск: {message}"));
                    crate::session::note_error(&message);
                    ui.set_search_error(crate::netmsg::friendly(&message).into());
                    return;
                }
            };
            ST.with(|s| {
                let mut slot = s.borrow_mut();
                if let Some(st) = slot.as_mut().filter(|st| st.seq == seq) {
                    st.tracks = tracks.clone();
                }
            });
            ui.set_search_error("".into());

            let rows: Vec<Row> = tracks
                .iter()
                .map(|t| Row {
                    title: t.title.clone().into(),
                    subtitle: t.artists.clone().into(),
                    cover: Image::default(),
                    explicit: t.explicit,
                    round: false,
                })
                .collect();
            let model = Rc::new(VecModel::from(rows));
            ui.set_search_rows(ModelRc::from(model.clone()));

            let px = (52.0 * ui.window().scale_factor()).round().max(1.0) as u32;
            for (i, track) in tracks.iter().enumerate() {
                let Some(url) = track.cover_url(px) else { continue };
                let id = track.id.clone();
                let model = model.clone();
                images.get(&url, px, move |img| {
                    // Пока грузилась картинка, мог прийти новый запрос.
                    let current = ST.with(|s| {
                        let slot = s.borrow();
                        let Some(st) = slot.as_ref() else { return false };
                        st.seq == seq && st.tracks.get(i).is_some_and(|t| t.id == id)
                    });
                    if !current {
                        return;
                    }
                    let Some(mut row) = model.row_data(i) else { return };
                    row.cover = img.clone();
                    model.set_row_data(i, row);
                });
            }
        });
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

/// Текущий список результатов — по нему считается индекс нажатой строки.
pub fn tracks() -> Vec<Track> {
    ST.with(|s| s.borrow().as_ref().map(|st| st.tracks.clone()).unwrap_or_default())
}

/// Шторка действий для трека из результатов поиска.
pub fn menu(index: i32) {
    let weak = ST.with(|s| s.borrow().as_ref().map(|st| st.ui.clone()));
    let Some(ui) = weak.and_then(|w| w.upgrade()) else { return };
    if let Some(t) = tracks().get(index.max(0) as usize) {
        crate::track_menu::open_track(&ui, t.clone());
    }
}

/// Выход из аккаунта: отменить поздние ответы и очистить экран.
pub fn clear() {
    let weak = ST.with(|s| {
        let mut slot = s.borrow_mut();
        let st = slot.as_mut()?;
        st.seq = next_seq();
        st.tracks.clear();
        Some(st.ui.clone())
    });
    if let Some(ui) = weak.and_then(|w| w.upgrade()) {
        reset(&ui);
    }
}
