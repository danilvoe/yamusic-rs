//! Кнопки на карточке приложения в переключателе задач.
//!
//! Аврора показывает действия обложки через свойство окна
//! `_APP_COVER_ACTION` (протокол `qt_extended_surface`). Строка — по четыре
//! поля на действие: имя D-Bus-сервиса, имя метода (`trigger`), номер
//! действия и URL иконки; общий флаг фона идёт последним. Путь объекта
//! переключатель строит сам из имени сервиса: точки заменяет на `/`, а в
//! начало добавляет `/`.
//!
//! Переключатель вызывает метод без поля интерфейса, а `zbus::ObjectServer`
//! требует имя интерфейса и такой вызов отвергает. Поэтому соединение само
//! читает входящие сообщения и отбирает `trigger` по пути и имени метода.
//!
//! Список строится из состояния общего плеера и обновляется общим таймером
//! UI. Сеть для этого не нужна: кнопки работают и с офлайн-треком.

use crate::config::log;
use crate::player::{Cmd, Player};
use slint::winit_030::WinitWindowAccessor;
use slint::ComponentHandle;
use std::cell::RefCell;

const APP_ID: &str = env!("APP_DESKTOP_ID");
const COVER_ID: u32 = 1;
/// Имя метода, который переключатель вызывает при нажатии на иконку.
const METHOD: &str = "trigger";

thread_local! {
    /// Последняя отправленная строка: не дёргаем композитор каждые 300 мс.
    static LAST: RefCell<String> = const { RefCell::new(String::new()) };
}

fn service_name() -> String {
    format!("org.sailfishos.coveraction.{APP_ID}.pid{}.id{COVER_ID}", std::process::id())
}

/// Путь объекта выводится из имени сервиса: переключатель делает то же самое.
fn object_path() -> String {
    format!(
        "/org/sailfishos/coveraction/{}/pid{}/id{COVER_ID}",
        APP_ID.replace('.', "/"),
        std::process::id()
    )
}

/// Строка действий для композитора: prev, play/pause, next.
fn actions(player: &Player) -> String {
    let playing = player.state().playing;
    // Значки «предыдущий/следующий» — как на экране блокировки: полоска и
    // треугольник, без кружка. Play/pause остаются плотными, как на карточке.
    let icons = [
        "image://theme/icon-m-previous-song",
        if playing { "image://theme/icon-cover-pause" } else { "image://theme/icon-cover-play" },
        "image://theme/icon-m-next-song",
    ];
    let service = service_name();
    let mut out = String::new();
    for (id, icon) in icons.iter().enumerate() {
        out.push_str(&service);
        out.push('\n');
        out.push_str(METHOD);
        out.push('\n');
        out.push_str(&id.to_string());
        out.push('\n');
        out.push_str(icon);
        out.push('\n');
    }
    // Фон под иконками не затемняем: на карточке остаются обложка, название и
    // исполнитель. Иконки белые на тёмной подложке плеера читаются и так.
    out.push('0');
    out
}

/// Подключить D-Bus-сервис кнопок. Вызывается один раз после создания плеера.
pub fn start(player: Player) {
    let spawned = std::thread::Builder::new().name("cover-actions".into()).spawn(move || {
        let service = service_name();
        let path = object_path();
        let run = || -> Result<(), zbus::Error> {
            let conn = zbus::blocking::connection::Builder::session()?
                .name(service.as_str())?
                .build()?;
            // Сервер объектов не используем: переключатель не передаёт
            // интерфейс, поэтому разбираем сообщения сами.
            let mut messages = zbus::blocking::MessageIterator::from(&conn);
            for msg in messages.by_ref().flatten() {
                if msg.message_type() != zbus::message::Type::MethodCall {
                    continue;
                }
                let hdr = msg.header();
                if hdr.member().map(|m| m.as_str()) != Some(METHOD)
                    || hdr.path().map(|p| p.as_str()) != Some(path.as_str())
                {
                    continue;
                }
                let id = match msg.body().deserialize::<i32>() {
                    Ok(id) => id,
                    Err(e) => {
                        log(format!("обложка: не разобрал номер действия: {e}"));
                        continue;
                    }
                };
                // Ответ не обязателен, но без него QDBus пишет ошибку в лог.
                let _ = conn.reply(&hdr, &());
                match id {
                    0 => player.send(Cmd::Prev),
                    1 => player.send(Cmd::PlayPause),
                    2 => player.send(Cmd::Next),
                    _ => log(format!("обложка: неизвестное действие {id}")),
                }
            }
            Ok(())
        };
        if let Err(e) = run() {
            log(format!("обложка: D-Bus: {e}"));
        }
    });
    if let Err(e) = spawned {
        log(format!("обложка: поток D-Bus не запустился: {e}"));
    }
}

/// Обновить иконки на карточке, если состояние плеера изменилось.
pub fn sync(ui: &crate::App, player: &Player) {
    let raw = actions(player);
    let changed = LAST.with(|last| {
        let mut last = last.borrow_mut();
        if *last == raw {
            return false;
        }
        *last = raw.clone();
        true
    });
    if !changed {
        return;
    }
    let mut sent = false;
    ui.window().with_winit_window(|window| {
        window.set_cover_actions(&raw);
        sent = true;
    });
    if !sent {
        // Окна ещё нет: в следующий тик попробуем снова.
        LAST.with(|last| last.borrow_mut().clear());
    }
}
