//! Яндекс Музыка RS для ОС Аврора.
//!
//! Общий с десктопом и Android код берётся из `../src` через `#[path]`. Локально
//! живут только системные вызовы Авроры (`sys`, `secret`, `output`, `media`) и
//! мобильный UI. Десктопный `gui.rs`, трей, Discord и Windows-обновлялка сюда не
//! попадают.

#[path = "../../src/ahead.rs"]
mod ahead;
#[path = "../../src/api.rs"]
#[allow(dead_code)]
mod api;
#[path = "../../src/assets.rs"]
#[allow(dead_code)]
mod assets;
#[path = "../../src/auth.rs"]
#[allow(dead_code)]
mod auth;
#[path = "../../src/client.rs"]
#[allow(dead_code)]
mod client;
#[path = "../../src/config.rs"]
#[allow(dead_code)]
mod config;
#[path = "../../src/eq.rs"]
#[allow(dead_code)]
mod eq;
#[path = "../../src/fade.rs"]
mod fade;
#[path = "../../src/flac.rs"]
#[allow(dead_code)]
mod flac;
#[path = "../../src/history.rs"]
#[allow(dead_code)]
mod history;
#[path = "../../src/images.rs"]
#[allow(dead_code)]
mod images;
#[path = "../../src/landing.rs"]
#[allow(dead_code)]
mod landing;
#[path = "../../src/net.rs"]
#[allow(dead_code)]
mod net;
#[path = "../../src/palette.rs"]
#[allow(dead_code)]
mod palette;
#[path = "../../src/player.rs"]
#[allow(dead_code)]
// Линт новый в Rust 1.95; выражение живёт в общем коде и чинится отдельно в апстриме.
#[allow(clippy::nonminimal_bool)]
mod player;
#[path = "../../src/save.rs"]
#[allow(dead_code)]
mod save;
#[path = "../../src/stream.rs"]
#[allow(dead_code)]
mod stream;
#[path = "../../src/tags.rs"]
#[allow(dead_code)]
mod tags;
// update.rs — обновлялка Windows-сборки; на Авроре обновления идут через RPM.
#[path = "../../src/ynison.rs"]
#[allow(dead_code)]
mod ynison;

#[allow(dead_code)]
mod media;
mod output;
#[allow(dead_code)]
mod secret;
mod sys;

use config::log;
use slint::ComponentHandle;

slint::include_modules!();

/// Запустить приложение. Возвращает ошибку платформы, если окно не создалось.
pub fn run() -> Result<(), slint::PlatformError> {
    sys::init();
    sys::apply_scale_override();

    let ui = App::new()?;
    ui.set_logged_in(true);
    ui.set_version(env!("CARGO_PKG_VERSION").into());
    // На телефоне окно занимает весь экран; на эмуляторе это просто 360×800.
    ui.window().set_fullscreen(true);

    let weak = ui.as_weak();
    ui.global::<Now>().on_play_pause(move || {
        let Some(ui) = weak.upgrade() else { return };
        let now = ui.global::<Now>();
        now.set_playing(!now.get_playing());
        log("плеер: play/pause (скелет, звук появится на этапе 0.6)");
    });

    let weak = ui.as_weak();
    ui.global::<Now>().on_next(move || {
        if weak.upgrade().is_some() {
            log("плеер: следующий трек (скелет)");
        }
    });

    let weak = ui.as_weak();
    ui.global::<Now>().on_prev(move || {
        if weak.upgrade().is_some() {
            log("плеер: предыдущий трек (скелет)");
        }
    });

    let weak = ui.as_weak();
    ui.global::<Now>().on_seek(move |value| {
        if let Some(ui) = weak.upgrade() {
            ui.global::<Now>().set_progress(value.clamp(0.0, 1.0));
        }
    });

    let weak = ui.as_weak();
    ui.on_select_tab(move |tab| {
        if let Some(ui) = weak.upgrade() {
            ui.set_tab(tab.clamp(0, 3));
        }
    });

    ui.on_open_url(|url| sys::open_url(&url));
    ui.on_open_login(|| sys::open_url("https://ya.ru/device"));

    ui.run()
}
