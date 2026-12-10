//! Системная обложка приложения — карточка трека на домашнем экране.
//!
//! Домашний экран и переключатель показывают не живое окно, а кадр обложки.
//! Аврора поддерживает отдельное окно-обложку: оно создаётся как transient к
//! основному, получает категорию `cover` и `WINID`, а основное окно сообщает
//! композитору `SAILFISH_HAVE_COVER` и `SAILFISH_COVER_WINDOW` в виде
//! `__winref:<WINID>`. Композитор находит окно по паре (процесс, WINID), рисует
//! его вместо снимка и сам добавляет шапку и кнопки.
//!
//! Окно-обложка живёт всё время работы приложения; содержимое обновляется из
//! общего тика UI. Сеть не нужна.

use crate::config::log;
use crate::{App, CoverWindow};
use slint::winit_030::WinitWindowAccessor;
use slint::ComponentHandle;
use std::cell::RefCell;

thread_local! {
    static COVER: RefCell<Option<CoverWindow>> = const { RefCell::new(None) };
    static STARTED: RefCell<bool> = const { RefCell::new(false) };
    static LAST_SIZE: RefCell<(u32, u32)> = const { RefCell::new((0, 0)) };
}

/// Идентификатор окна для композитора. Lipstick читает его через `toUInt()`,
/// поэтому значение обязано влезать в 32 бита; ссылка на обложку идёт строкой
/// `__winref:<WINID>`.
fn winid(slot: u64) -> u64 {
    ((std::process::id() as u64) << 16) | slot
}

/// Создать окно-обложку. Вызывать из таймера: к этому моменту основное
/// winit-окно уже существует.
pub fn ensure_started(ui: &App) {
    if STARTED.with(|s| *s.borrow()) {
        return;
    }
    let app_winid = winid(0);
    let cover_winid = winid(1);
    let prepared = ui
        .window()
        .with_winit_window(|w| w.prepare_cover(cover_winid, app_winid));
    if prepared != Some(true) {
        // Основного окна ещё нет или композитор не умеет обложки (хост).
        return;
    }
    STARTED.with(|s| *s.borrow_mut() = true);

    let cover = match CoverWindow::new() {
        Ok(cover) => cover,
        Err(e) => {
            log(format!("обложка: не создал окно: {e}"));
            return;
        }
    };
    // show() создаёт winit-окно; Window::new забирает подготовленный запрос.
    if let Err(e) = cover.show() {
        log(format!("обложка: не показал окно: {e}"));
        return;
    }
    // Композитор рисует обложку в кадре 2× (панель 720×1600 при
    // Wayland-scale 1). Окно-обложка невидимо, поэтому winit сам масштаб не
    // получает — задаём его явно, иначе Slint отрисует кадр 1:1.
    cover
        .window()
        .dispatch_event(slint::platform::WindowEvent::ScaleFactorChanged { scale_factor: 2.0 });
    // Ссылка `__winref` резолвится только когда окно-обложка уже есть в
    // списке окон композитора, поэтому объявляем её ещё раз.
    ui.window()
        .with_winit_window(|w| w.announce_cover(cover_winid, app_winid));
    COVER.with(|c| *c.borrow_mut() = Some(cover));
    log("обложка: системная карточка создана");
}

/// Убрать окно-обложку: приложение завершается, карточка композитору не нужна.
pub fn clear() {
    COVER.with(|c| {
        if c.borrow().is_some() {
            *c.borrow_mut() = None;
            log("обложка: окно закрыто");
        }
    });
}

/// Перенести текущее состояние плеера в окно-обложку.
pub fn sync(ui: &App) {
    let now = ui.global::<crate::Now>();
    let title = now.get_title();
    let artists = now.get_artists();
    let has_track = now.get_has_track();
    let image = now.get_cover_big();
    let dark = ui.global::<crate::Theme>().get_dark();
    COVER.with(|c| {
        let c = c.borrow();
        let Some(cover) = c.as_ref() else {
            return;
        };
        let size = cover.window().size();
        LAST_SIZE.with(|last| {
            let mut last = last.borrow_mut();
            if *last != (size.width, size.height) {
                *last = (size.width, size.height);
                log(format!("обложка: окно {}x{}", size.width, size.height));
            }
        });
        cover.set_song_title(title);
        cover.set_song_artists(artists);
        cover.set_has_track(has_track);
        cover.set_cover(image);
        cover.set_dark(dark);
        cover.window().request_redraw();
    });
}
