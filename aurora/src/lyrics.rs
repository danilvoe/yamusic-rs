//! Текст песни для полноэкранного плеера: синхронный и обычный.
//!
//! Строки качает фоновый поток при смене трека, а состояние живёт в UI-потоке.
//! Поздний ответ старого трека отбрасывается: он не должен перебить новый.

use crate::api::{Api, SyncLine};
use crate::config::log;
use crate::player;
use crate::{App, Now};
use slint::{ComponentHandle, ModelRc, VecModel};
use std::cell::RefCell;
use std::sync::Arc;

#[derive(Default)]
struct State {
    ui: slint::Weak<App>,
    api: Option<Arc<Api>>,
    /// Трек, для которого сейчас загружен или грузится текст.
    id: String,
    /// Строки синхронного текста: по ним считается поющаяся строка.
    lines: Vec<SyncLine>,
    /// Запрос уже отправлен: не повторять его на каждом тике.
    requested: bool,
    /// Загрузка не удалась: после продления токена её стоит повторить.
    failed: bool,
}

thread_local! {
    static STATE: RefCell<State> = RefCell::new(State::default());
}

/// Вход выполнен: запомнить окно и API для загрузки текста.
pub fn start(ui: &App, api: Arc<Api>) {
    STATE.with(|st| {
        let mut st = st.borrow_mut();
        st.ui = ui.as_weak();
        st.api = Some(api);
        st.id.clear();
        st.lines.clear();
        st.requested = false;
        st.failed = false;
    });
}

/// Токен продлён: следующий запрос текста пойдёт с новым ключом.
pub fn set_api(api: Arc<Api>) {
    STATE.with(|st| st.borrow_mut().api = Some(api));
}

/// Продление прошло: повторить текст, который не загрузился из-за токена.
pub fn retry_failed() {
    STATE.with(|st| {
        let mut st = st.borrow_mut();
        if st.failed {
            st.failed = false;
            st.requested = false;
            // Пустой id заставит общий тик загрузить текст заново.
            st.id.clear();
        }
    });
}

/// Время строки синхронного текста: тап по строке переходит на него.
pub fn time_at(index: i32) -> Option<f32> {
    if index < 0 {
        return None;
    }
    STATE.with(|st| st.borrow().lines.get(index as usize).map(|l| l.from))
}

fn empty_times() -> ModelRc<f32> {
    ModelRc::new(VecModel::from(Vec::<f32>::new()))
}

/// Выход из аккаунта: текста больше нет, панель закрывается.
pub fn clear() {
    let ui = STATE.with(|st| {
        let mut st = st.borrow_mut();
        let ui = st.ui.clone();
        *st = State { ui: ui.clone(), ..State::default() };
        ui
    });
    if let Some(ui) = ui.upgrade() {
        let now = ui.global::<Now>();
        now.set_lyrics_open(false);
        now.set_lyrics_rows(ModelRc::new(VecModel::from(Vec::<slint::SharedString>::new())));
        now.set_lyric(-1);
        now.set_has_lyrics(false);
        now.set_lyrics_loading(false);
        now.set_lyrics_synced(false);
        now.set_lyric_times(empty_times());
        now.set_lyrics_writers("".into());
        now.set_lyrics_source("".into());
    }
}

/// Смена трека — новый запрос; каждый тик — номер поющейся строки.
pub fn sync(ui: &App, s: &player::Shared) {
    let id = s.track.as_ref().map(|t| t.id.clone()).unwrap_or_default();
    let (changed, has_lyrics, api) = STATE.with(|st| {
        let mut st = st.borrow_mut();
        let changed = st.id != id;
        if changed {
            st.id = id.clone();
            st.lines.clear();
            st.requested = false;
        }
        (changed, s.track.as_ref().is_some_and(|t| t.lyrics), st.api.clone())
    });

    let now = ui.global::<Now>();
    if changed {
        now.set_lyric(-1);
        now.set_lyrics_synced(false);
        now.set_has_lyrics(has_lyrics);
        now.set_lyrics_rows(ModelRc::new(VecModel::from(Vec::<slint::SharedString>::new())));
        // Времена и подписи прошлого трека к новому не относятся.
        now.set_lyric_times(empty_times());
        now.set_lyrics_writers("".into());
        now.set_lyrics_source("".into());

        if !has_lyrics {
            // Текст не заявлен: панель остаётся открытой и показывает сообщение.
            now.set_lyrics_loading(false);
        } else if let Some(api) = api {
            let weak = STATE.with(|st| {
                let mut st = st.borrow_mut();
                if st.requested {
                    // Запрос уже ушёл: не дублируем его на каждом тике.
                    return None;
                }
                st.requested = true;
                Some(st.ui.clone())
            });
            if let Some(weak) = weak {
                now.set_lyrics_loading(true);
                let id = id.clone();
                std::thread::Builder::new()
                    .name("lyrics".into())
                    .spawn(move || {
                        let res = api.lyrics(&id);
                        let _ = slint::invoke_from_event_loop(move || deliver(weak, id, res));
                    })
                    .ok();
            }
        } else {
            now.set_lyrics_loading(false);
        }
    }

    // Номер поющейся строки: у обычного текста его нет.
    let line = STATE.with(|st| {
        let st = st.borrow();
        if st.lines.is_empty() {
            return -1;
        }
        st.lines
            .iter()
            .rposition(|l| l.from <= s.position + 0.2)
            .map_or(0, |i| i as i32)
    });
    if now.get_lyric() != line {
        now.set_lyric(line);
    }
}

/// Ответ фонового потока: применить, только если трек всё ещё тот же.
fn deliver(weak: slint::Weak<App>, id: String, res: crate::api::Res<crate::api::Lyrics>) {
    let current = STATE.with(|st| st.borrow().id == id);
    if !current {
        return;
    }
    let Some(ui) = weak.upgrade() else { return };
    let now = ui.global::<Now>();
    match res {
        Ok(l) => {
            let synced = !l.synced.is_empty();
            let lines: Vec<slint::SharedString> = if synced {
                l.synced.iter().map(|x| x.text.as_str().into()).collect()
            } else {
                // Пустые строки — проигрыши: в обычном тексте они не нужны.
                l.text
                    .iter()
                    .filter(|x| !x.trim().is_empty())
                    .map(|x| x.as_str().into())
                    .collect()
            };
            let times: Vec<f32> = if synced { l.synced.iter().map(|x| x.from).collect() } else { Vec::new() };
            let (writers, source) = (l.writers.clone(), l.source.clone());
            STATE.with(|st| {
                let mut st = st.borrow_mut();
                if st.id != id {
                    return;
                }
                st.lines = if synced { l.synced } else { Vec::new() };
                st.failed = false;
            });
            now.set_lyrics_synced(synced);
            now.set_has_lyrics(!lines.is_empty());
            now.set_lyrics_rows(ModelRc::new(VecModel::from(lines)));
            now.set_lyric_times(ModelRc::new(VecModel::from(times)));
            now.set_lyrics_writers(writers.into());
            now.set_lyrics_source(source.into());
            now.set_lyric(-1);
            now.set_lyrics_loading(false);
        }
        Err(e) => {
            log(format!("текст песни: {e}"));
            crate::session::note_error(&e);
            STATE.with(|st| {
                let mut st = st.borrow_mut();
                if st.id == id {
                    st.failed = true;
                }
            });
            // Панель остаётся открытой: UI покажет «Текст песни не найден».
            now.set_lyrics_synced(false);
            now.set_has_lyrics(false);
            now.set_lyrics_rows(ModelRc::new(VecModel::from(Vec::<slint::SharedString>::new())));
            now.set_lyric_times(empty_times());
            now.set_lyrics_writers("".into());
            now.set_lyrics_source("".into());
            now.set_lyric(-1);
            now.set_lyrics_loading(false);
        }
    }
}
