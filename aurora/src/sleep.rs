//! Таймер сна: выключить музыку через заданное время или после текущего трека.

use crate::config::{self, log};
use crate::player::{Cmd, Player};
use crate::{time, App, Now};
use serde::{Deserialize, Serialize};
use slint::ComponentHandle;
use std::cell::RefCell;
use std::rc::Rc;
use std::time::{Duration, Instant};

#[derive(Default)]
pub struct SleepTimer {
    /// Момент выключения; None — таймер по времени не задан.
    pub at: Option<Instant>,
    /// id трека, после которого надо остановиться.
    pub after_track: Option<String>,
}

/// Содержимое `sleep.json`: только режим «по времени». Режим «после трека»
/// после перезапуска не восстановить — очередь к этому моменту уже другая.
#[derive(Serialize, Deserialize)]
struct Saved {
    at: u64,
}

fn path() -> std::path::PathBuf {
    config::dir().join("sleep.json")
}

/// Сохранить таймер по времени. Режим «после трека» файл не пишет: при
/// перезапуске такого таймера не будет, поэтому старый файл удаляем.
pub fn save(sleep: &Rc<RefCell<SleepTimer>>) {
    let at = {
        let t = sleep.borrow();
        t.at.map(|at| config::now_secs() + at.saturating_duration_since(Instant::now()).as_secs())
    };
    let Some(at) = at else {
        remove();
        return;
    };
    match serde_json::to_string(&Saved { at }) {
        Ok(text) => {
            let _ = std::fs::create_dir_all(config::dir());
            if let Err(e) = std::fs::write(path(), text) {
                log(format!("таймер сна: не сохранился: {e}"));
            }
        }
        Err(e) => log(format!("таймер сна: не сериализовался: {e}")),
    }
}

/// Восстановить таймер после запуска. Истёкший или битый файл удаляется.
pub fn load(sleep: &Rc<RefCell<SleepTimer>>) {
    let text = match std::fs::read_to_string(path()) {
        Ok(text) => text,
        Err(_) => return,
    };
    let Ok(saved) = serde_json::from_str::<Saved>(&text) else {
        remove();
        return;
    };
    let now = config::now_secs();
    if saved.at <= now {
        remove();
        return;
    }
    let left = Duration::from_secs(saved.at - now);
    *sleep.borrow_mut() = SleepTimer { at: Some(Instant::now() + left), after_track: None };
    log(format!("таймер сна: восстановлен, {} с", left.as_secs()));
}

/// Убрать сохранённый таймер: остановка, срабатывание, выход из аккаунта.
pub fn remove() {
    let _ = std::fs::remove_file(path());
}

/// Каждый тик: посчитать остаток и на нуле поставить паузу.
pub fn tick(ui: &App, player: &Player, sleep: &Rc<RefCell<SleepTimer>>) {
    let mut t = sleep.borrow_mut();
    let s = player.state();
    let now = ui.global::<Now>();
    let left = match (&t.at, &t.after_track) {
        (Some(at), _) => at.saturating_duration_since(Instant::now()).as_secs_f32(),
        (None, Some(id)) if s.track.as_ref().is_some_and(|tr| &tr.id == id) => {
            (s.duration - s.position).max(0.1)
        }
        // Заиграл следующий трек: тот, на котором ставили таймер, доиграл.
        (None, Some(_)) => 0.0,
        (None, None) => {
            now.set_timer_on(false);
            return;
        }
    };
    if left <= 0.0 {
        if s.playing {
            player.send(Cmd::PlayPause);
        }
        *t = SleepTimer::default();
        // Таймер отработал: сохранённый файл больше не нужен.
        remove();
        now.set_timer_on(false);
        now.set_timer_left("".into());
        return;
    }
    now.set_timer_on(true);
    now.set_timer_left(time(left.ceil()).into());
}
