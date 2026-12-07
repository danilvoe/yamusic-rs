//! Настройки «Моей волны»: «Под занятие», разнообразие, настроение и язык.
//!
//! Варианты и картинки приходят с сервера (`/rotor/wave/settings`), текущий
//! выбор — из последней волны аккаунта (`/rotor/wave/last`) и источника плеера
//! (станция `activity:…`). Выбор сразу перезапускает волну: обычные настройки
//! уходят в `Cmd::TuneWave`, занятие — отдельной станцией `Cmd::Wave`.
//! Поздние ответы отбрасываются по номеру запроса, выход из аккаунта закрывает
//! панель и отменяет загрузку.

use crate::api::types::WaveSettingOption;
use crate::api::{Api, WaveSettingGroup};
use crate::config::log;
use crate::images::Images;
use crate::player::{Cmd, Player, Source, Status};
use crate::{App, Now, WaveGroup, WaveOption};
use slint::{ComponentHandle, Image, ModelRc, VecModel};
use std::cell::RefCell;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

/// «Ничего не выбрано»: так у группы занятий, пока не выбрана станция.
const NOTHING: usize = usize::MAX;

struct Group {
    name: String,
    options: Vec<WaveSettingOption>,
    /// Индекс выбранного варианта; `NOTHING` — ни один не выбран.
    chosen: usize,
    /// Обложки вариантов: грузятся отдельно и подставляются по месту.
    images: Vec<Image>,
}

struct St {
    ui: slint::Weak<App>,
    api: Arc<Api>,
    images: Images,
    player: Player,
    /// Номер последнего запроса: ответы старых запросов не показываются.
    seq: u64,
    /// Аккаунт активен: после выхода старый ответ не должен открыть панель.
    active: bool,
    loading: bool,
    groups: Vec<Group>,
}

thread_local! {
    static ST: RefCell<Option<St>> = const { RefCell::new(None) };
}

/// Номера запросов общие для всех сессий: после повторного входа ответ старого
/// аккаунта не должен совпасть с номером нового запроса.
static SEQ: AtomicU64 = AtomicU64::new(0);

fn next_seq() -> u64 {
    SEQ.fetch_add(1, Ordering::SeqCst) + 1
}

/// Занятие — отдельная станция `activity:…`, а не seed настройки волны.
fn is_activity(seed: &str) -> bool {
    seed.starts_with("activity:")
}

/// Подключить панель к окну. Вызывается на UI-потоке после входа.
pub fn start(ui: &App, api: Arc<Api>, images: Images, player: Player) {
    ST.with(|s| {
        *s.borrow_mut() = Some(St {
            ui: ui.as_weak(),
            api,
            images,
            player,
            seq: next_seq(),
            active: true,
            loading: false,
            groups: Vec::new(),
        });
    });
    reset_ui(ui);
}

fn reset_ui(ui: &App) {
    ui.set_wave_open(false);
    ui.set_wave_loading(false);
    ui.set_wave_error("".into());
    ui.set_wave_groups(ModelRc::default());
}

/// Токен продлён: следующие запросы пойдут с новым ключом.
pub fn set_api(api: Arc<Api>) {
    ST.with(|s| {
        if let Some(st) = s.borrow_mut().as_mut() {
            st.api = api;
        }
    });
}

/// Продление прошло: перезагрузить настройки, если панель не смогла их получить.
pub fn retry_failed() {
    let weak = ST.with(|s| s.borrow().as_ref().map(|st| st.ui.clone()));
    let Some(ui) = weak.and_then(|w| w.upgrade()) else { return };
    if !ui.get_wave_error().is_empty() {
        open();
    }
}

/// Открыть панель и загрузить варианты с сервера.
pub fn open() {
    let request = ST.with(|s| {
        let mut slot = s.borrow_mut();
        let st = slot.as_mut()?;
        if !st.active || st.loading {
            return None;
        }
        let status = st.player.state().status;
        // Занятие — часть источника плеера, а не `wave_settings()`: сервер
        // хранит последнюю волну без привязки к станции.
        let station = st.player.state().source.station().map(str::to_string);
        let activity = station.filter(|s| is_activity(s)).unwrap_or_default();
        Some((st.ui.clone(), st.api.clone(), st.seq, activity, status))
    });
    let Some((weak, api, seq, activity, status)) = request else { return };
    let Some(ui) = weak.upgrade() else { return };
    if status != Status::Ready {
        crate::show_toast(&ui, "Подключаемся к аккаунту, попробуйте ещё раз");
        return;
    }
    ST.with(|s| {
        if let Some(st) = s.borrow_mut().as_mut() {
            if st.seq == seq {
                st.loading = true;
            }
        }
    });
    ui.set_wave_open(true);
    ui.set_wave_loading(true);
    ui.set_wave_error("".into());
    log("волна: открываем настройки");

    let spawned = std::thread::Builder::new().name("wave-tune".into()).spawn(move || {
        let groups = api.wave_setting_groups();
        let current = api.wave_settings();
        let _ = slint::invoke_from_event_loop(move || apply(seq, groups, current, activity));
    });
    if let Err(e) = spawned {
        log(format!("волна: поток настроек не запустился: {e}"));
        ST.with(|s| {
            if let Some(st) = s.borrow_mut().as_mut() {
                if st.seq == seq {
                    st.loading = false;
                }
            }
        });
        ui.set_wave_loading(false);
        ui.set_wave_error("Не удалось запустить загрузку настроек".into());
    }
}

/// Ответ сервера на UI-потоке: собрать группы и выбранные варианты.
fn apply(seq: u64, res: Result<Vec<WaveSettingGroup>, String>, current: Vec<String>, activity: String) {
    let state = ST.with(|s| {
        let mut slot = s.borrow_mut();
        let st = slot.as_mut()?;
        if st.seq != seq || !st.active {
            return None;
        }
        st.loading = false;
        let groups = match res {
            Ok(groups) if !groups.is_empty() => groups,
            Ok(_) => return Some((st.ui.clone(), Err("Сервер не вернул настройки волны".to_string()))),
            Err(e) => return Some((st.ui.clone(), Err(e))),
        };
        let mut wanted = current;
        if !activity.is_empty() {
            wanted.push(activity);
        }
        st.groups = groups
            .into_iter()
            .map(|g| {
                let chosen = choose(&g, &wanted);
                let images = vec![Image::default(); g.options.len()];
                Group { name: g.name, options: g.options, chosen, images }
            })
            .collect();
        Some((st.ui.clone(), Ok(())))
    });
    let Some((weak, result)) = state else { return };
    let Some(ui) = weak.upgrade() else { return };
    ui.set_wave_loading(false);
    match result {
        Ok(()) => {
            ui.set_wave_error("".into());
            show();
            // 24 dp — картинка в чипе; на Авроре scale 2, значит 48 физических.
            let px = (24.0 * ui.window().scale_factor()).round().max(1.0) as u32;
            load_images(seq, px);
        }
        Err(e) => {
            log(format!("волна: настройки не загрузились: {e}"));
            crate::session::note_error(&e);
            ui.set_wave_error(
                crate::netmsg::friendly(&format!("Не удалось загрузить настройки: {e}")).into(),
            );
        }
    }
}

/// Выбранный вариант группы: текущая настройка, «Любое», затем первый.
fn choose(group: &WaveSettingGroup, current: &[String]) -> usize {
    if let Some(i) = group.options.iter().position(|o| current.iter().any(|s| s == &o.seed)) {
        return i;
    }
    if let Some(i) = group.options.iter().position(|o| o.any) {
        return i;
    }
    if group.options.iter().any(|o| is_activity(&o.seed)) {
        NOTHING
    } else {
        0
    }
}

/// Пересобрать модель Slint из сохранённых групп.
fn show() {
    let built = ST.with(|s| {
        let slot = s.borrow();
        let st = slot.as_ref()?;
        let groups: Vec<WaveGroup> = st
            .groups
            .iter()
            .map(|g| WaveGroup {
                name: g.name.as_str().into(),
                options: ModelRc::new(VecModel::from(
                    g.options
                        .iter()
                        .zip(g.images.iter())
                        .enumerate()
                        .map(|(i, (o, image))| WaveOption {
                            name: o.name.as_str().into(),
                            image: image.clone(),
                            selected: i == g.chosen,
                        })
                        .collect::<Vec<_>>(),
                )),
            })
            .collect();
        Some((st.ui.clone(), ModelRc::new(VecModel::from(groups))))
    });
    if let Some((weak, model)) = built {
        if let Some(ui) = weak.upgrade() {
            ui.set_wave_groups(model);
        }
    }
}

/// Обложки вариантов: поздний ответ старого запроса подменяется проверкой `seq`.
fn load_images(seq: u64, px: u32) {
    let state = ST.with(|s| {
        let slot = s.borrow();
        let st = slot.as_ref()?;
        if st.seq != seq {
            return None;
        }
        let jobs: Vec<(usize, usize, String)> = st
            .groups
            .iter()
            .enumerate()
            .flat_map(|(gi, g)| {
                g.options
                    .iter()
                    .enumerate()
                    .filter_map(move |(oi, o)| Some((gi, oi, o.image.clone()?)))
            })
            .collect();
        Some((st.images.clone(), jobs))
    });
    let Some((images, jobs)) = state else { return };
    for (gi, oi, url) in jobs {
        images.get(&url, px, move |img| {
            let fresh = ST.with(|s| {
                let mut slot = s.borrow_mut();
                let Some(st) = slot.as_mut() else { return false };
                if st.seq != seq {
                    return false;
                }
                let Some(slot) = st.groups.get_mut(gi).and_then(|g| g.images.get_mut(oi)) else {
                    return false;
                };
                *slot = img.clone();
                true
            });
            if fresh {
                show();
            }
        });
    }
}

/// Панель можно трогать: аккаунт активен и готов, загрузки нет.
fn ready() -> Option<bool> {
    ST.with(|s| {
        let slot = s.borrow();
        let st = slot.as_ref()?;
        Some(st.active && !st.loading && st.player.state().status == Status::Ready)
    })
}

fn not_ready_toast() {
    let weak = ST.with(|s| s.borrow().as_ref().map(|st| st.ui.clone()));
    if let Some(ui) = weak.and_then(|w| w.upgrade()) {
        crate::show_toast(&ui, "Подключаемся к аккаунту, попробуйте ещё раз");
    }
}

/// Выбрать вариант: обычная настройка перезапускает волну с seeds, занятие —
/// отдельной станцией. Повторное нажатие на занятие снимает выбор.
pub fn tune(group: i32, option: i32) {
    match ready() {
        None => return,
        Some(false) => return not_ready_toast(),
        Some(true) => {}
    }
    let snap = ST.with(|s| {
        let mut slot = s.borrow_mut();
        let st = slot.as_mut()?;
        let g = usize::try_from(group).ok()?;
        let o = usize::try_from(option).ok()?;
        let picked = st.groups.get(g)?.options.get(o)?.clone();
        let mut played = None;
        if is_activity(&picked.seed) {
            let entry = &mut st.groups[g];
            let chosen = if entry.chosen == o { NOTHING } else { o };
            entry.chosen = chosen;
            if chosen == o {
                played = Some(picked);
            }
        } else {
            st.groups[g].chosen = o;
            // Обычная настройка возвращает к «Моей волне»: занятие снимается.
            for grp in st.groups.iter_mut() {
                if grp.options.iter().any(|x| is_activity(&x.seed)) {
                    grp.chosen = NOTHING;
                }
            }
        }
        let settings: Vec<String> = st
            .groups
            .iter()
            .filter_map(|grp| grp.options.get(grp.chosen))
            .filter(|o| !o.any && !is_activity(&o.seed))
            .map(|o| o.seed.clone())
            .collect();
        Some((st.ui.clone(), st.player.clone(), played, settings))
    });
    let Some((weak, player, played, settings)) = snap else { return };
    let Some(ui) = weak.upgrade() else { return };
    show();
    crate::note_wave_start(&player);
    match played {
        Some(a) => {
            log(format!("волна: занятие «{}»", a.name));
            player.send(Cmd::Wave(Source::Seed {
                station: a.seed,
                header: "Моя волна".into(),
                title: a.name,
            }));
        }
        None => {
            log(format!("волна: настроек выбрано {}", settings.len()));
            player.send(Cmd::TuneWave(settings));
        }
    }
    player.send(Cmd::Resume);
    ui.global::<Now>().set_wave_starting(true);
}

/// Сбросить все настройки и включить «Мою волну» без ограничений.
pub fn reset() {
    match ready() {
        None => return,
        Some(false) => return not_ready_toast(),
        Some(true) => {}
    }
    let snap = ST.with(|s| {
        let mut slot = s.borrow_mut();
        let st = slot.as_mut()?;
        for grp in st.groups.iter_mut() {
            grp.chosen = if grp.options.iter().any(|o| is_activity(&o.seed)) {
                NOTHING
            } else {
                grp.options.iter().position(|o| o.any).unwrap_or(0)
            };
        }
        Some((st.ui.clone(), st.player.clone()))
    });
    let Some((weak, player)) = snap else { return };
    let Some(ui) = weak.upgrade() else { return };
    show();
    log("волна: настройки сброшены");
    crate::note_wave_start(&player);
    player.send(Cmd::Wave(Source::Wave));
    player.send(Cmd::Resume);
    ui.global::<Now>().set_wave_starting(true);
}

/// Закрыть панель, не отменяя уже загруженные настройки.
pub fn close() {
    let weak = ST.with(|s| s.borrow().as_ref().map(|st| st.ui.clone()));
    if let Some(ui) = weak.and_then(|w| w.upgrade()) {
        ui.set_wave_open(false);
    }
}

/// Выход из аккаунта: закрыть панель и отбросить поздние ответы.
pub fn clear() {
    let weak = ST.with(|s| {
        let mut slot = s.borrow_mut();
        let st = slot.as_mut()?;
        st.seq = next_seq();
        st.active = false;
        st.loading = false;
        st.groups.clear();
        Some(st.ui.clone())
    });
    if let Some(ui) = weak.and_then(|w| w.upgrade()) {
        reset_ui(&ui);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn group(name: &str, options: &[(&str, &str, bool)]) -> WaveSettingGroup {
        WaveSettingGroup {
            name: name.into(),
            options: options
                .iter()
                .map(|(name, seed, any)| WaveSettingOption {
                    name: (*name).into(),
                    seed: (*seed).into(),
                    image: None,
                    any: *any,
                })
                .collect(),
        }
    }

    #[test]
    fn activity_seed_is_detected() {
        assert!(is_activity("activity:sport"));
        assert!(!is_activity("settingLanguage:ru"));
    }

    #[test]
    fn current_setting_wins_over_any() {
        let g = group("Язык", &[("Любое", "", true), ("Русский", "settingLanguage:ru", false)]);
        assert_eq!(choose(&g, &["settingLanguage:ru".to_string()]), 1);
    }

    #[test]
    fn any_is_default_and_activity_starts_unselected() {
        let g = group("Настроение", &[("Любое", "", true), ("Бодрое", "settingMoodEnergy:active", false)]);
        assert_eq!(choose(&g, &[]), 0);
        let a = group("Под занятие", &[("Спорт", "activity:sport", false), ("Работа", "activity:work", false)]);
        assert_eq!(choose(&a, &[]), NOTHING);
        assert_eq!(choose(&a, &["activity:work".to_string()]), 1);
    }
}
