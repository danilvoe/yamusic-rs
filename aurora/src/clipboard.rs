//! Буфер обмена через Wayland.
//!
//! Slint на Авроре копирует через `arboard`, а тот ищет `zwlr_data_control`,
//! которого в Lipstick нет, и молча ничего не делает. Поэтому держим своё
//! подключение к компоновщику, создаём `wl_data_source` и отдаём текст по
//! запросу. Выделение общее для места (seat), так что вставлять можно в любом
//! приложении, включая браузер.

use std::io::Write;
use std::sync::{Mutex, OnceLock};

use wayland_client::globals::{registry_queue_init, GlobalListContents};
use wayland_client::protocol::{
    wl_data_device, wl_data_device_manager, wl_data_source, wl_registry, wl_seat,
};
use wayland_client::{Connection, Dispatch, QueueHandle};

use crate::config::log;

/// Состояние очереди событий: все данные лежат в объектах и их user data.
struct State;

impl Dispatch<wl_registry::WlRegistry, GlobalListContents> for State {
    fn event(
        _state: &mut Self,
        _proxy: &wl_registry::WlRegistry,
        _event: wl_registry::Event,
        _data: &GlobalListContents,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<wl_seat::WlSeat, ()> for State {
    fn event(
        _state: &mut Self,
        _proxy: &wl_seat::WlSeat,
        _event: wl_seat::Event,
        _data: &(),
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<wl_data_device_manager::WlDataDeviceManager, ()> for State {
    fn event(
        _state: &mut Self,
        _proxy: &wl_data_device_manager::WlDataDeviceManager,
        _event: wl_data_device_manager::Event,
        _data: &(),
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<wl_data_device::WlDataDevice, ()> for State {
    fn event(
        _state: &mut Self,
        _proxy: &wl_data_device::WlDataDevice,
        _event: wl_data_device::Event,
        _data: &(),
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<wl_data_source::WlDataSource, String> for State {
    fn event(
        _state: &mut Self,
        _proxy: &wl_data_source::WlDataSource,
        event: wl_data_source::Event,
        text: &String,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
    ) {
        // Компоновщик присылает канал и ждёт, пока мы запишем текст и закроем
        // его. Данные маленькие, поэтому пишем прямо в потоке событий.
        if let wl_data_source::Event::Send { fd, .. } = event {
            let mut file = std::fs::File::from(fd);
            if let Err(e) = file.write_all(text.as_bytes()) {
                log(format!("буфер обмена: не удалось записать: {e}"));
            }
        }
    }
}

/// Живое подключение и текущий источник выделения.
struct Slot {
    conn: Connection,
    manager: wl_data_device_manager::WlDataDeviceManager,
    device: wl_data_device::WlDataDevice,
    qh: QueueHandle<State>,
    /// Источник нельзя отпускать: вместе с ним пропадёт выделение.
    source: Option<wl_data_source::WlDataSource>,
    /// Seat держим, чтобы прокси не отправил `release` раньше времени.
    _seat: wl_seat::WlSeat,
}

static SLOT: OnceLock<Mutex<Option<Slot>>> = OnceLock::new();

/// Скопировать текст в буфер обмена. Возвращает `false`, если Wayland
/// недоступен и выделение выставить не удалось.
pub fn set(text: &str) -> bool {
    if text.is_empty() {
        return false;
    }
    let mut slot = SLOT.get_or_init(|| Mutex::new(None)).lock().unwrap_or_else(|e| e.into_inner());
    if slot.is_none() {
        match start() {
            Ok(started) => *slot = Some(started),
            Err(e) => {
                log(format!("буфер обмена: {e}"));
                return false;
            }
        }
    }
    let failed = {
        let Some(active) = slot.as_mut() else { return false };
        let source = active.manager.create_data_source(&active.qh, text.to_string());
        // Qt-приложения просят text/plain;charset=utf-8, остальные — text/plain.
        source.offer("text/plain;charset=utf-8".into());
        source.offer("text/plain".into());
        source.offer("UTF8_STRING".into());
        // Serial Lipstick не проверяет (QtWayland его игнорирует), а настоящий
        // номер события из winit не достать.
        active.device.set_selection(Some(&source), 0);
        active.source = Some(source);
        match active.conn.flush() {
            Ok(()) => false,
            Err(e) => {
                log(format!("буфер обмена: {e}"));
                true
            }
        }
    };
    if failed {
        // Компоновщик перезапустился — следующее копирование подключится заново.
        *slot = None;
        return false;
    }
    true
}

/// Поднять отдельное подключение: своё место, свой `wl_data_device`.
fn start() -> Result<Slot, String> {
    let conn = Connection::connect_to_env().map_err(|e| format!("Wayland недоступен: {e}"))?;
    let (globals, mut queue) = registry_queue_init::<State>(&conn).map_err(|e| format!("реестр: {e}"))?;
    let qh = queue.handle();
    let seat = globals
        .bind::<wl_seat::WlSeat, State, ()>(&qh, 1..=9, ())
        .map_err(|e| format!("нет wl_seat: {e}"))?;
    let manager = globals
        .bind::<wl_data_device_manager::WlDataDeviceManager, State, ()>(&qh, 1..=3, ())
        .map_err(|e| format!("нет wl_data_device_manager: {e}"))?;
    let device = manager.get_data_device(&seat, &qh, ());
    queue.roundtrip(&mut State).map_err(|e| format!("wl_data_device: {e}"))?;

    // Запросы на выдачу текста приходят асинхронно, поэтому очередь должна
    // крутиться всё время жизни приложения.
    std::thread::Builder::new()
        .name("clipboard".into())
        .spawn(move || {
            let mut state = State;
            loop {
                if queue.blocking_dispatch(&mut state).is_err() {
                    log("буфер обмена: соединение с Wayland закрылось");
                    break;
                }
            }
        })
        .map_err(|e| format!("поток: {e}"))?;

    Ok(Slot { conn, manager, device, qh, source: None, _seat: seat })
}
