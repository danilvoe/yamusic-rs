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
#[path = "../../src/mpris.rs"]
mod mpris;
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
use player::{Cmd, Player};
use slint::ComponentHandle;
use std::time::Duration;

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

    // Плеер живёт в своём потоке. Входа пока нет, поэтому он простаивает, но
    // MPRIS и системные ресурсы уже подключаются как на устройстве.
    let player = Player::spawn(std::sync::Arc::new(|| {}));
    media::start(player.clone());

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

    // Скелет UI рисует состояние плеера по общему `Shared`.
    let timer = slint::Timer::default();
    {
        let weak = ui.as_weak();
        let player = player.clone();
        timer.start(slint::TimerMode::Repeated, Duration::from_millis(300), move || {
            let Some(ui) = weak.upgrade() else { return };
            let s = player.state();
            let now = ui.global::<Now>();
            now.set_playing(s.playing);
            now.set_loading(s.loading);
            if let Some(track) = &s.track {
                now.set_title(track.title.clone().into());
                now.set_artists(track.artists.clone().into());
            }
            if s.duration > 0.0 {
                now.set_progress((s.position / s.duration).clamp(0.0, 1.0));
            }
        });
    }

    let weak = ui.as_weak();
    ui.on_select_tab(move |tab| {
        if let Some(ui) = weak.upgrade() {
            ui.set_tab(tab.clamp(0, 3));
        }
    });

    ui.on_open_url(|url| sys::open_url(&url));
    ui.on_open_login(|| sys::open_url("https://ya.ru/device"));
    ui.on_test_sound(|| {
        std::thread::Builder::new()
            .name("sound-test".into())
            .spawn(|| {
                use rodio::{Source as _, Sink};
                let out = match output::open_default() {
                    Ok(out) => out,
                    Err(e) => return log(format!("звук: выход не открылся: {e}")),
                };
                log(format!("звук: тестовый тон 440 Гц, {} Гц, 2 с", out.sample_rate()));
                let sink: Sink = out.sink();
                sink.append(
                    rodio::source::SineWave::new(440.0)
                        .take_duration(std::time::Duration::from_secs(2))
                        .amplify(0.2),
                );
                sink.sleep_until_end();
                log("звук: тестовый тон отыграл");
            })
            .ok();
    });

    ui.run()
}
