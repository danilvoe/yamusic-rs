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

mod intents;
#[allow(dead_code)]
mod media;
mod output;
#[allow(dead_code)]
mod secret;
mod sys;
mod tone;

use config::log;
use player::{Cmd, Player};
use slint::ComponentHandle;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

slint::include_modules!();

/// Номер попытки входа: старый поток опроса не должен перебить новый код или
/// вернуть пользователя в аккаунт после выхода.
static LOGIN_GEN: AtomicU64 = AtomicU64::new(0);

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

/// Вход по коду устройства: приложение показывает код, пользователь вводит его
/// на ya.ru/device, поток ждёт подтверждения и сохраняет токен.
fn start_login(ui: &App, player: Player) {
    let gen = LOGIN_GEN.fetch_add(1, Ordering::SeqCst) + 1;
    ui.set_logged_in(false);
    ui.set_login_code("".into());
    ui.set_login_hint("Получаем код…".into());

    let weak = ui.as_weak();
    std::thread::Builder::new()
        .name("login".into())
        .spawn(move || {
            let set = |code: String, hint: String| set_login_screen(&weak, gen, code, hint);
            let dc = match auth::device_code() {
                Ok(dc) => dc,
                Err(e) => return set(String::new(), format!("Не удалось получить код: {e}")),
            };
            log(format!("вход: код устройства {}", dc.user_code));
            set(
                dc.user_code.clone(),
                "Откройте ya.ru/device и введите этот код. Можно на этом же телефоне.".into(),
            );
            let deadline = std::time::Instant::now() + Duration::from_secs(dc.expires_in);
            while std::time::Instant::now() < deadline {
                std::thread::sleep(Duration::from_secs(dc.interval));
                if LOGIN_GEN.load(Ordering::SeqCst) != gen {
                    return;
                }
                match auth::poll(&dc.device_code) {
                    auth::Poll::Pending => continue,
                    auth::Poll::Failed(e) => return set(String::new(), format!("Вход не удался: {e}")),
                    auth::Poll::Done(token) => {
                        let mut cfg = config::Config::load();
                        cfg.token = Some(token.access.clone());
                        cfg.refresh_token = token.refresh.clone();
                        cfg.token_expires = token.expires_in.map(|s| config::now_secs() + s);
                        cfg.save();
                        log("вход: токен получен и сохранён");
                        player.send(Cmd::Login(token.access.clone()));

                        let weak = weak.clone();
                        let _ = slint::invoke_from_event_loop(move || {
                            if LOGIN_GEN.load(Ordering::SeqCst) != gen {
                                return;
                            }
                            if let Some(ui) = weak.upgrade() {
                                ui.set_login_code("".into());
                                ui.set_login_hint("".into());
                                ui.set_logged_in(true);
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
    log("aurora: run()");

    let ui = App::new()?;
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
    ui.set_version(env!("CARGO_PKG_VERSION").into());
    // На реальном устройстве окно рисуется под системным статус-баром.
    // На эмуляторе системной панели нет, оставляем 0.
    ui.global::<Chrome>()
        .set_top_inset(if cfg!(target_arch = "aarch64") { 44.0 } else { 0.0 });
    // На телефоне окно занимает весь экран; на эмуляторе это просто 360×800.
    ui.window().set_fullscreen(true);

    // Плеер живёт в своём потоке. Входа пока нет, поэтому он простаивает, но
    // MPRIS и системные ресурсы уже подключаются как на устройстве.
    let player = Player::spawn(std::sync::Arc::new(|| {}));
    media::start(player.clone());
    log("aurora: media запущен");

    // Сохранённый токен — сразу в аккаунт; иначе показываем код устройства.
    let cfg = config::Config::load();
    if let Some(token) = cfg.token.clone() {
        log("вход: найден сохранённый токен");
        ui.set_logged_in(true);
        player.send(Cmd::Login(token));
    } else {
        start_login(&ui, player.clone());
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

    // Скелет UI рисует состояние плеера по общему `Shared`.
    let timer = slint::Timer::default();
    let mut ticks = 0i32;
    {
        let weak = ui.as_weak();
        let player = player.clone();
        timer.start(slint::TimerMode::Repeated, Duration::from_millis(300), move || {
            let Some(ui) = weak.upgrade() else { return };
            // Повторный тап по иконке: RuntimeManager присылает Start уже
            // работающему экземпляру. hide/show заставляет композитор заново
            // показать окно; без этого оно остаётся свёрнутым или чёрным.
            if intents::take_restart() {
                log("интенты: Start — поднимаю окно");
                let _ = ui.show();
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
    ui.on_test_sound(tone::start);

    {
        let weak = ui.as_weak();
        let player = player.clone();
        ui.on_retry_login(move || {
            if let Some(ui) = weak.upgrade() {
                start_login(&ui, player.clone());
            }
        });
    }

    {
        let weak = ui.as_weak();
        let player = player.clone();
        ui.on_logout(move || {
            let Some(ui) = weak.upgrade() else { return };
            // Старый поток опроса не должен вернуть аккаунт после выхода.
            LOGIN_GEN.fetch_add(1, Ordering::SeqCst);
            player.send(Cmd::Logout);
            let mut cfg = config::Config::load();
            if let Some(token) = cfg.token.clone() {
                std::thread::spawn(move || match auth::revoke(&token) {
                    Ok(()) => log("выход: токен отозван"),
                    Err(e) => log(format!("выход: токен не отозван: {e}")),
                });
            }
            cfg.forget_token();
            cfg.forget_refresh();
            cfg.token_expires = None;
            cfg.save();
            log("выход: токен удалён");
            start_login(&ui, player.clone());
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
                "aurora: окно {}x{}, visible={}, fullscreen={}",
                size.width,
                size.height,
                window.is_visible(),
                window.is_fullscreen()
            ));
        });
    }

    let result = ui.run();
    log("aurora: ui.run() завершился");
    result
}
