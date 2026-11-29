//! Таймер сна: выключить музыку через заданное время или после текущего трека.

use crate::player::{Cmd, Player};
use crate::{time, App, Now};
use slint::ComponentHandle;
use std::cell::RefCell;
use std::rc::Rc;
use std::time::Instant;

#[derive(Default)]
pub struct SleepTimer {
    /// Момент выключения; None — таймер по времени не задан.
    pub at: Option<Instant>,
    /// id трека, после которого надо остановиться.
    pub after_track: Option<String>,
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
        now.set_timer_on(false);
        now.set_timer_left("".into());
        return;
    }
    now.set_timer_on(true);
    now.set_timer_left(time(left.ceil()).into());
}
