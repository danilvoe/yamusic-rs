//! Выбор устройства воспроизведения через Ynison.
//!
//! Список других устройств запрашивается в фоне по токену текущего входа;
//! перевод отправляет `Cmd::TransferDevice` общему плееру. Поздние ответы
//! отбрасываются по номеру запроса, выход из аккаунта очищает список.

use crate::api;
use crate::config::log;
use crate::player::{Cmd, Player};
use crate::{App, DeviceRow, Now};
use slint::{ComponentHandle, ModelRc, VecModel};
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};

struct St {
    ui: slint::Weak<App>,
    player: Player,
    seq: u64,
    devices: Vec<api::ynison::Device>,
}

thread_local! {
    static ST: RefCell<Option<St>> = const { RefCell::new(None) };
}

static SEQ: AtomicU64 = AtomicU64::new(0);

fn next_seq() -> u64 {
    SEQ.fetch_add(1, Ordering::SeqCst) + 1
}

/// Подключить выбор устройств к окну. Вызывается на UI-потоке после создания плеера.
pub fn start(ui: &App, player: Player) {
    ST.with(|s| {
        *s.borrow_mut() = Some(St {
            ui: ui.as_weak(),
            player,
            seq: next_seq(),
            devices: Vec::new(),
        });
    });
}

/// Запросить актуальный список других устройств аккаунта.
pub fn load() {
    let snap = ST.with(|s| {
        let mut slot = s.borrow_mut();
        let st = slot.as_mut()?;
        st.seq = next_seq();
        st.devices.clear();
        Some((st.ui.clone(), st.seq))
    });
    let Some((weak, seq)) = snap else { return };
    let Some(api) = crate::current_api() else {
        if let Some(ui) = weak.upgrade() {
            let now = ui.global::<Now>();
            now.set_devices_loading(false);
            now.set_devices_hint("Сначала войдите в аккаунт".into());
        }
        return;
    };
    if let Some(ui) = weak.upgrade() {
        let now = ui.global::<Now>();
        now.set_devices_loading(true);
        now.set_devices_hint("".into());
        now.set_devices(ModelRc::default());
    }
    let token = api.token().to_string();
    let spawned = std::thread::Builder::new().name("ynison-devices".into()).spawn(move || {
        let res = api::ynison::devices(&token, &api::ynison::device_id());
        let _ = slint::invoke_from_event_loop(move || apply(seq, res));
    });
    if let Err(e) = spawned {
        log(format!("устройства ynison: поток не запустился: {e}"));
        apply(seq, Err(format!("не удалось запустить загрузку: {e}")));
    }
}

fn rows(list: &[api::ynison::Device]) -> Vec<DeviceRow> {
    list.iter()
        .map(|d| DeviceRow {
            title: d.title.clone().into(),
            subtitle: d.kind.clone().into(),
            active: d.active,
        })
        .collect()
}

fn set_list(ui: &App, list: Vec<api::ynison::Device>) {
    let rows = rows(&list);
    let now = ui.global::<Now>();
    now.set_remote_device_active(list.iter().any(|d| d.active));
    let model = Rc::new(VecModel::from(rows));
    now.set_devices(ModelRc::from(model));
    ST.with(|s| {
        if let Some(st) = s.borrow_mut().as_mut() {
            st.devices = list;
        }
    });
}

fn apply(seq: u64, res: Result<Vec<api::ynison::Device>, String>) {
    let weak = ST.with(|s| {
        let slot = s.borrow();
        let st = slot.as_ref()?;
        if st.seq != seq {
            return None;
        }
        Some(st.ui.clone())
    });
    let Some(ui) = weak.and_then(|w| w.upgrade()) else { return };
    let now = ui.global::<Now>();
    now.set_devices_loading(false);
    match res {
        Ok(list) => {
            let empty = list.is_empty();
            set_list(&ui, list);
            now.set_devices_hint(
                if empty {
                    "Другие устройства не найдены. Откройте Яндекс Музыку на другом устройстве с тем же аккаунтом"
                } else {
                    ""
                }
                .into(),
            );
        }
        Err(e) => {
            log(format!("устройства ynison: {e}"));
            set_list(&ui, Vec::new());
            now.set_devices_hint(format!("Не удалось загрузить устройства: {e}").into());
        }
    }
}

/// Отметить активное устройство в уже загруженном списке; `None` — этот телефон.
fn mark_active(ui: &App, active_id: Option<&str>) {
    let list = ST.with(|s| {
        let mut slot = s.borrow_mut();
        let st = slot.as_mut()?;
        for d in &mut st.devices {
            d.active = active_id == Some(d.id.as_str());
        }
        Some(st.devices.clone())
    });
    if let Some(list) = list {
        set_list(ui, list);
    } else {
        ui.global::<Now>().set_remote_device_active(active_id.is_some());
    }
}

/// Выбрать устройство: `-1` — этот телефон, иначе индекс строки списка.
pub fn select(index: i32) {
    let snap = ST.with(|s| {
        let st = s.borrow();
        let st = st.as_ref()?;
        let device = if index < 0 {
            None
        } else {
            Some(st.devices.get(index as usize)?.clone())
        };
        Some((st.ui.clone(), st.player.clone(), device))
    });
    let Some((weak, player, device)) = snap else { return };
    let (target, title) = match device {
        Some(d) => (Some(d.id), Some(d.title)),
        None => (None, None),
    };
    let mark = target.clone();
    let weak_cb = weak.clone();
    player.send(Cmd::TransferDevice(
        target,
        Box::new(move |res| {
            let _ = slint::invoke_from_event_loop(move || {
                let Some(ui) = weak_cb.upgrade() else { return };
                match res {
                    Ok(()) => {
                        mark_active(&ui, mark.as_deref());
                        if let Some(title) = title {
                            log(format!("устройства: переведено на «{title}»"));
                            crate::show_toast(&ui, &format!("Воспроизведение переведено на «{title}»"));
                        } else {
                            log("устройства: переведено на этот телефон");
                        }
                    }
                    Err(e) => {
                        log(format!("устройства: не удалось переключить: {e}"));
                        crate::show_toast(&ui, &format!("Не удалось переключить: {e}"));
                    }
                }
            });
        }),
    ));
}

/// Выход из аккаунта: отменить поздние ответы и убрать список устройств.
pub fn clear() {
    let weak = ST.with(|s| {
        let mut slot = s.borrow_mut();
        let st = slot.as_mut()?;
        st.seq = next_seq();
        st.devices.clear();
        Some(st.ui.clone())
    });
    if let Some(ui) = weak.and_then(|w| w.upgrade()) {
        let now = ui.global::<Now>();
        now.set_devices(ModelRc::default());
        now.set_devices_loading(false);
        now.set_devices_hint("".into());
        now.set_remote_device_active(false);
        now.set_devices_open(false);
    }
}
