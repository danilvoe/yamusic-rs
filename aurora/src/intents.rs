//! Обработчик интентов RuntimeManager.
//!
//! Аврора запускает приложение через RuntimeManager и при повторном тапе по
//! иконке шлёт интент `Start` уже работающему экземпляру. Без зарегистрированного
//! `IntentHandler1` RM отвечает `ApplicationAlreadyRunning`, окно остаётся
//! свёрнутым (а на 5.2.2 — чёрным). Здесь мы принимаем `Start` и просим UI
//! поднять окно заново.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};

use zbus::zvariant::OwnedValue;

use crate::config::log;

const PATH: &str = "/ru/omp/RuntimeManager/IntentHandler1";

static RESTART: AtomicBool = AtomicBool::new(false);
static ARMED: AtomicBool = AtomicBool::new(false);

/// Разрешить реакцию на `Start` (чтобы не дёргать окно во время первого показа).
pub fn arm() {
    ARMED.store(true, Ordering::Release);
}

/// Забрать запрос на повторное открытие, если он был.
pub fn take_restart() -> bool {
    ARMED.load(Ordering::Acquire) && RESTART.swap(false, Ordering::AcqRel)
}

/// Зарегистрировать обработчик интентов на сессионной шине.
pub fn start(app_id: String) {
    let spawned = std::thread::Builder::new()
        .name("intents".into())
        .spawn(move || {
            if let Err(err) = run(&app_id) {
                log(format!("интенты: сервис не поднялся: {err}"));
            }
        });
    if let Err(err) = spawned {
        log(format!("интенты: поток не запустился: {err}"));
    }
}

fn run(app_id: &str) -> zbus::Result<()> {
    async_io::block_on(async {
        let _connection = zbus::connection::Builder::session()?
            .name(app_id.to_string())?
            .serve_at(PATH, Handler)?
            .build()
            .await?;
        log(format!("интенты: IntentHandler1 на {app_id}"));
        futures_lite::future::pending::<()>().await;
        Ok(())
    })
}

struct Handler;

#[zbus::interface(name = "ru.omp.RuntimeManager.IntentHandler1")]
impl Handler {
    #[zbus(name = "HandleIntent")]
    fn handle_intent(&self, intent_name: String, _params: HashMap<String, OwnedValue>) {
        log(format!("интенты: {intent_name}"));
        if intent_name == "Start" {
            RESTART.store(true, Ordering::Release);
        }
    }
}
