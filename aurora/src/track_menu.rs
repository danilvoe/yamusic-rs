//! Шторка действий с треком: нравится, очередь, скачивание, переходы и
//! добавление в плейлист.
//!
//! Список треков на экране знает только индекс строки; по нему модуль берёт
//! сохранённый `Track` и запоминает его до нажатия кнопки. Действия выполняются
//! через общий плеер и существующие экраны; сеть нужна только для скачивания и
//! выбора плейлиста.

use crate::api::{self, Track};
use crate::config::log;
use crate::images::Images;
use crate::player::{Cmd, Player};
use crate::{App, Now, PlaylistRow};
use slint::{ComponentHandle, Image, Model, ModelRc, VecModel};
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};

struct St {
    ui: slint::Weak<App>,
    player: Player,
    images: Images,
    /// Трек, для которого открыта шторка.
    track: Option<Track>,
    /// Свои плейлисты аккаунта и признак «трек уже внутри» для выбора.
    playlists: Vec<api::Playlist>,
    has: Vec<bool>,
    /// Номер запроса списка плейлистов: поздний ответ не подменяет новый выбор.
    seq: u64,
}

thread_local! {
    static ST: RefCell<Option<St>> = const { RefCell::new(None) };
}

static SEQ: AtomicU64 = AtomicU64::new(0);

fn next_seq() -> u64 {
    SEQ.fetch_add(1, Ordering::SeqCst) + 1
}

/// Подпись действия «Скачать»: трек уже в кэше или качается прямо сейчас.
fn download_label(id: &str) -> &'static str {
    if crate::offline::has(id) {
        "Уже скачано"
    } else if crate::download::is_downloading(id) {
        "Скачивается…"
    } else {
        "Скачать"
    }
}

/// Подключить шторку к окну. Вызывается на UI-потоке после создания плеера.
pub fn start(ui: &App, player: Player, images: Images) {
    ST.with(|s| {
        *s.borrow_mut() = Some(St {
            ui: ui.as_weak(),
            player,
            images,
            track: None,
            playlists: Vec::new(),
            has: Vec::new(),
            seq: next_seq(),
        });
    });
}

/// Открыть шторку для трека из списка.
pub fn open_track(ui: &App, track: Track) {
    let liked = ST.with(|s| s.borrow().as_ref().is_some_and(|st| st.player.is_liked(&track.id)));
    ST.with(|s| {
        if let Some(st) = s.borrow_mut().as_mut() {
            st.track = Some(track.clone());
        }
    });
    ui.set_playlist_picker_open(false);
    ui.set_track_menu_title(track.title.clone().into());
    ui.set_track_menu_subtitle(crate::track_artists(&track).into());
    ui.set_track_menu_liked(liked);
    // Сразу показываем состояние: скачан ли трек и не качается ли он сейчас.
    ui.set_track_menu_download_label(download_label(&track.id).into());
    ui.set_track_menu_has_artist(track.artist_list.first().is_some_and(|a| !a.id.is_empty()));
    ui.set_track_menu_has_album(track.album_id.as_deref().is_some_and(|id| !id.is_empty()));
    ui.set_track_menu_open(true);
}

/// Открыть выбор плейлиста для текущего трека прямо из плеера.
pub fn open_current() {
    let snap = ST.with(|s| {
        let mut slot = s.borrow_mut();
        let st = slot.as_mut()?;
        let track = st.player.state().track?;
        st.track = Some(track);
        Some(st.ui.clone())
    });
    let Some(ui) = snap.and_then(|w| w.upgrade()) else { return };
    ui.set_track_menu_open(false);
    open_playlists(&ui);
}

/// Открыть шторку для трека из очереди «Далее».
pub fn open_queue(index: i32) {
    let snap = ST.with(|s| {
        let st = s.borrow();
        let st = st.as_ref()?;
        Some((st.ui.clone(), st.player.clone()))
    });
    let Some((weak, player)) = snap else { return };
    let Some(ui) = weak.upgrade() else { return };
    let track = player.state().upcoming.get(index.max(0) as usize).cloned();
    if let Some(t) = track {
        open_track(&ui, t);
    }
}

/// Выполнить действие из шторки. Шторка закрывается сразу: итог виден по тосту.
pub fn action(id: &str) {
    let snap = ST.with(|s| {
        let st = s.borrow();
        let st = st.as_ref()?;
        Some((st.ui.clone(), st.player.clone(), st.track.clone()?))
    });
    let Some((weak, player, track)) = snap else { return };
    let Some(ui) = weak.upgrade() else { return };
    ui.set_track_menu_open(false);

    match id {
        "like" => {
            let liked = player.is_liked(&track.id);
            player.send(Cmd::LikeTrack(track.clone(), None));
            let text = if liked { "Убрано из «Мне нравится»" } else { "Добавлено в «Мне нравится»" };
            log(format!("меню трека: {}", if liked { "снят лайк" } else { "лайк" }));
            crate::show_toast(&ui, text);
        }
        "next" => {
            log("меню трека: играть следующим");
            player.send(Cmd::Enqueue { tracks: vec![track], next: true });
            crate::show_toast(&ui, "Играет следующим");
        }
        "last" => {
            log("меню трека: в конец очереди");
            player.send(Cmd::Enqueue { tracks: vec![track], next: false });
            crate::show_toast(&ui, "Добавлено в конец очереди");
        }
        "download" => {
            crate::warn_no_plus(&ui, &player.state());
            if crate::offline::has(&track.id) {
                crate::show_toast(&ui, "Трек уже скачан");
            } else if crate::download::is_downloading(&track.id) {
                crate::show_toast(&ui, "Трек уже скачивается");
            } else {
                match crate::current_api() {
                    Some(api) => {
                        log(format!("меню трека: скачиваем «{}»", track.title));
                        crate::download::start(ui.as_weak(), api, vec![track]);
                    }
                    None => crate::show_toast(&ui, "Сначала войдите в аккаунт"),
                }
            }
        }
        "artist" => {
            if let Some(a) = track.artist_list.first().filter(|a| !a.id.is_empty()) {
                log(format!("меню трека: исполнитель «{}»", a.name));
                crate::artist::open(&a.id);
            }
        }
        "album" => {
            if let Some(id) = track.album_id.clone().filter(|id| !id.is_empty()) {
                log(format!("меню трека: альбом «{}»", track.album_title));
                // Альбом живёт во вкладке коллекции: полноэкранный плеер и
                // страница артиста закрываются, иначе она останется под ними.
                crate::artist::close();
                let now = ui.global::<Now>();
                now.set_lyrics_open(false);
                now.set_timer_open(false);
                now.set_queue_open(false);
                now.set_about_open(false);
                ui.set_player_open(false);
                ui.set_tab(1);
                crate::collection::open_album(&id, &track.album_title);
            }
        }
        "playlist" => open_playlists(&ui),
        _ => {}
    }
}

/// Показать свои плейлисты аккаунта и загрузить галочки «трек уже внутри».
fn open_playlists(ui: &App) {
    let snap = ST.with(|s| {
        let mut slot = s.borrow_mut();
        let st = slot.as_mut()?;
        let track = st.track.clone()?;
        let uid = st.player.state().uid.trim().to_string();
        let api = crate::current_api()?;
        st.seq = next_seq();
        st.playlists.clear();
        st.has.clear();
        Some((st.seq, track, uid, api))
    });
    let Some((seq, track, uid, api)) = snap else { return };
    if uid.is_empty() {
        crate::show_toast(ui, "Подключаемся к аккаунту, попробуйте ещё раз");
        return;
    }
    ui.set_playlist_picker_title(track.title.clone().into());
    ui.set_playlist_picker_open(true);
    ui.set_playlist_picker_loading(true);
    ui.set_playlist_picker_error("".into());
    ui.set_playlist_picker_rows(ModelRc::default());
    log(format!("плейлисты: выбор для «{}»", track.title));

    let spawned = std::thread::Builder::new().name("track-playlists".into()).spawn(move || {
        let res = (|| {
            let playlists: Vec<api::Playlist> =
                api.playlists(&uid)?.into_iter().filter(|p| p.uid == uid).collect();
            let kinds: Vec<String> = playlists.iter().map(|p| p.kind.clone()).collect();
            let has = if kinds.is_empty() {
                Vec::new()
            } else {
                api.playlists_with_track(&uid, &kinds, &track.id)?
            };
            Ok::<_, String>((playlists, has))
        })();
        let _ = slint::invoke_from_event_loop(move || apply_playlists(seq, res));
    });
    if let Err(e) = spawned {
        log(format!("плейлисты: поток не запустился: {e}"));
        ui.set_playlist_picker_loading(false);
        ui.set_playlist_picker_error("Не удалось запустить загрузку плейлистов".into());
    }
}

fn apply_playlists(seq: u64, res: Result<(Vec<api::Playlist>, Vec<String>), String>) {
    let state = ST.with(|s| {
        let mut slot = s.borrow_mut();
        let st = slot.as_mut()?;
        if st.seq != seq {
            return None;
        }
        match res {
            Ok((playlists, has)) => {
                st.has = playlists.iter().map(|p| has.contains(&p.kind)).collect();
                st.playlists = playlists;
                Some((st.ui.clone(), st.images.clone(), Ok(())))
            }
            Err(e) => Some((st.ui.clone(), st.images.clone(), Err(e))),
        }
    });
    let Some((weak, images, result)) = state else { return };
    let Some(ui) = weak.upgrade() else { return };
    ui.set_playlist_picker_loading(false);
    match result {
        Ok(()) => {
            ui.set_playlist_picker_error("".into());
            let Some((weak, model)) = build_playlists(seq) else { return };
            let px = (40.0 * ui.window().scale_factor()).round().max(1.0) as u32;
            load_playlist_covers(seq, weak, images, px, model);
        }
        Err(e) => {
            log(format!("плейлисты: не загрузились: {e}"));
            crate::session::note_error(&e);
            ui.set_playlist_picker_error(
                crate::netmsg::friendly(&format!("Не удалось загрузить плейлисты: {e}")).into(),
            );
        }
    }
}

/// Собрать строки выбора плейлиста. Обложки подставляются отдельно.
fn build_playlists(seq: u64) -> Option<(slint::Weak<App>, Rc<VecModel<PlaylistRow>>)> {
    let built = ST.with(|s| {
        let slot = s.borrow();
        let st = slot.as_ref()?;
        if st.seq != seq {
            return None;
        }
        let rows: Vec<PlaylistRow> = st
            .playlists
            .iter()
            .zip(&st.has)
            .map(|(p, has)| PlaylistRow {
                title: p.title.as_str().into(),
                subtitle: if *has {
                    format!("Уже добавлен · {}", crate::fmt::tracks_word(p.track_count)).into()
                } else {
                    crate::fmt::tracks_word(p.track_count).into()
                },
                cover: Image::default(),
                has: *has,
            })
            .collect();
        let model = Rc::new(VecModel::from(rows));
        Some((st.ui.clone(), model))
    });
    let (weak, model) = built?;
    if let Some(ui) = weak.upgrade() {
        ui.set_playlist_picker_rows(ModelRc::from(model.clone()));
    }
    Some((weak, model))
}

fn load_playlist_covers(
    seq: u64,
    weak: slint::Weak<App>,
    images: Images,
    px: u32,
    model: Rc<VecModel<PlaylistRow>>,
) {
    let jobs: Vec<(usize, String)> = ST.with(|s| {
        let slot = s.borrow();
        let Some(st) = slot.as_ref() else { return Vec::new() };
        if st.seq != seq {
            return Vec::new();
        }
        st.playlists
            .iter()
            .enumerate()
            .filter_map(|(i, p)| Some((i, api::pic(p.covers.first()?, px))))
            .collect()
    });
    for (i, url) in jobs {
        let model = model.clone();
        let weak = weak.clone();
        images.get(&url, px, move |img| {
            let current = ST.with(|s| {
                let st = s.borrow();
                let Some(st) = st.as_ref() else { return false };
                st.seq == seq
            });
            // Поздняя картинка не должна перерисовать список после выхода.
            if !current || weak.upgrade().is_none() {
                return;
            }
            if let Some(mut row) = model.row_data(i) {
                row.cover = img.clone();
                model.set_row_data(i, row);
            }
        });
    }
}

/// Добавить трек в выбранный плейлист или убрать его оттуда (повторный выбор).
pub fn pick_playlist(index: i32) {
    let snap = ST.with(|s| {
        let st = s.borrow();
        let st = st.as_ref()?;
        let i = index.max(0) as usize;
        let playlist = st.playlists.get(i)?.clone();
        let has = *st.has.get(i)?;
        let track = st.track.clone()?;
        let uid = st.player.state().uid.trim().to_string();
        let api = crate::current_api()?;
        Some((st.ui.clone(), playlist, has, track, uid, api))
    });
    let Some((weak, playlist, has, track, uid, api)) = snap else { return };
    let Some(ui) = weak.upgrade() else { return };
    if uid.is_empty() {
        crate::show_toast(&ui, "Подключаемся к аккаунту, попробуйте ещё раз");
        return;
    }
    ui.set_playlist_picker_open(false);
    let title = playlist.title.clone();
    log(format!(
        "плейлисты: {} «{}»",
        if has { "убираем из" } else { "добавляем в" },
        title
    ));

    let spawned = std::thread::Builder::new().name("playlist-edit".into()).spawn(move || {
        let res = if has {
            api.remove_from_playlist(&uid, &playlist.kind, &track.detached())
        } else {
            api.add_to_playlist(&uid, &playlist.kind, std::slice::from_ref(&track))
        };
        let _ = slint::invoke_from_event_loop(move || {
            let Some(ui) = weak.upgrade() else { return };
            match res {
                Ok(()) => {
                    let text = if has {
                        format!("Убрано из «{title}»")
                    } else {
                        format!("Добавлено в «{title}»")
                    };
                    crate::show_toast(&ui, &text);
                }
                Err(e) => {
                    log(format!("плейлисты: не удалось изменить «{title}»: {e}"));
                    crate::session::note_error(&e);
                    crate::show_toast(&ui, "Не удалось изменить плейлист");
                }
            }
        });
    });
    if let Err(e) = spawned {
        log(format!("плейлисты: поток правки не запустился: {e}"));
        crate::show_toast(&ui, "Не удалось изменить плейлист");
    }
}

/// Название нового плейлиста по умолчанию — как в ванильном меню.
const NEW_PLAYLIST_TITLE: &str = "Новый плейлист";

/// Имя для тоста: пустой ответ сервера подменяем названием по умолчанию.
fn created_title(title: &str) -> &str {
    let title = title.trim();
    if title.is_empty() { NEW_PLAYLIST_TITLE } else { title }
}

/// «Создать плейлист»: новый плейлист с текущим треком. Шторки закрываются
/// сразу, итог виден по тосту.
pub fn create_playlist() {
    let snap = ST.with(|s| {
        let mut slot = s.borrow_mut();
        let st = slot.as_mut()?;
        let track = st.track.clone()?;
        let uid = st.player.state().uid.trim().to_string();
        let api = crate::current_api()?;
        // Список плейлистов больше не нужен: старый ответ загрузки не должен
        // перерисовать выбор после создания.
        st.seq = next_seq();
        st.playlists.clear();
        st.has.clear();
        Some((st.ui.clone(), track, uid, api))
    });
    let Some((weak, track, uid, api)) = snap else { return };
    let Some(ui) = weak.upgrade() else { return };
    // Закрываем выбор плейлиста, иначе повторное нажатие запустит второй поток.
    ui.set_playlist_picker_open(false);
    if uid.is_empty() {
        crate::show_toast(&ui, "Подключаемся к аккаунту, попробуйте ещё раз");
        return;
    }
    log(format!("плейлисты: создаём для «{}»", track.title));

    let spawned = std::thread::Builder::new().name("playlist-create".into()).spawn(move || {
        let res = (|| {
            let pl = api.create_playlist(&uid, NEW_PLAYLIST_TITLE)?;
            api.add_to_playlist(&uid, &pl.kind, std::slice::from_ref(&track))?;
            Ok::<_, String>(pl)
        })();
        let _ = slint::invoke_from_event_loop(move || {
            let Some(ui) = weak.upgrade() else { return };
            match res {
                Ok(pl) => {
                    let title = created_title(&pl.title);
                    log(format!("плейлисты: создан «{title}»"));
                    crate::show_toast(&ui, &format!("Создан плейлист «{title}»"));
                }
                Err(e) => {
                    log(format!("плейлисты: не удалось создать: {e}"));
                    crate::session::note_error(&e);
                    crate::show_toast(&ui, "Не удалось создать плейлист");
                }
            }
        });
    });
    if let Err(e) = spawned {
        log(format!("плейлисты: поток создания не запустился: {e}"));
        crate::show_toast(&ui, "Не удалось создать плейлист");
    }
}

/// Закрыть шторку.
pub fn close() {
    let weak = ST.with(|s| s.borrow().as_ref().map(|st| st.ui.clone()));
    if let Some(ui) = weak.and_then(|w| w.upgrade()) {
        ui.set_track_menu_open(false);
    }
}

/// Закрыть выбор плейлиста.
pub fn close_playlists() {
    let weak = ST.with(|s| s.borrow().as_ref().map(|st| st.ui.clone()));
    if let Some(ui) = weak.and_then(|w| w.upgrade()) {
        ui.set_playlist_picker_open(false);
    }
}

/// Выход из аккаунта: закрыть шторки и забыть трек.
pub fn clear() {
    let weak = ST.with(|s| {
        let mut slot = s.borrow_mut();
        let st = slot.as_mut()?;
        st.seq = next_seq();
        st.track = None;
        st.playlists.clear();
        st.has.clear();
        Some(st.ui.clone())
    });
    if let Some(ui) = weak.and_then(|w| w.upgrade()) {
        ui.set_track_menu_open(false);
        ui.set_playlist_picker_open(false);
        ui.set_playlist_picker_rows(ModelRc::default());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn created_title_falls_back_to_default() {
        assert!(!NEW_PLAYLIST_TITLE.trim().is_empty());
        assert_eq!(created_title("  "), NEW_PLAYLIST_TITLE);
        assert_eq!(created_title(" Дорога "), "Дорога");
    }
}
