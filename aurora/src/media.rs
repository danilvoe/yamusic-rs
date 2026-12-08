//! Системная интеграция плеера на Авроре.
//!
//! * MPRIS — общий `src/platform/mpris.rs` на сессионной шине: кнопки в шторке и на
//!   экране блокировки, метаданные текущего трека.
//! * `libaudioresource` — пауза, когда система забирает звук (звонок).
//! * `libkeepalive-glib` — экран не гаснет, пока играет музыка.
//!
//! Библиотеки Авроры загружаются через dlopen: на хосте разработчика их нет,
//! а `cargo check`/`clippy` должны работать без Aurora SDK. Если какого-то
//! модуля в прошивке нет, приложение продолжает работать без него.

use crate::config::log;
use crate::mpris::{self, Event};
use crate::player::{Cmd, Player, Shared};
use libloading::Library;
use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

/// Сколько держать аудиоресурс после паузы. При смене трека `playing` на миг
/// становится `false`; если отпустить ресурс сразу, следующий `acquire` может
/// получить `available=false`, и трек встанет на паузу через несколько секунд.
const RESOURCE_HOLD: Duration = Duration::from_secs(3);

/// Плеер что-то изменил. MPRIS сам опрашивает состояние раз в 500 мс, а
/// системные ресурсы — раз в 400 мс; отдельный сигнал не нужен.
pub fn changed() {}

/// Ручное воспроизведение вне `Player` (тестовый MP3): пока флаг стоит,
/// платформенный поток держит аудиоресурс и экран, как при обычной музыке.
static MANUAL_PLAYING: AtomicBool = AtomicBool::new(false);

/// Что делать при звонке, если играет ручной тест. `true` — звук вернулся,
/// `false` — система забрала аудио.
type ManualCallback = Arc<dyn Fn(bool) + Send + Sync>;
static MANUAL_CALLBACK: Mutex<Option<ManualCallback>> = Mutex::new(None);

pub fn set_manual_playing(playing: bool) {
    MANUAL_PLAYING.store(playing, Ordering::SeqCst);
}

pub fn set_manual_callback(callback: Option<ManualCallback>) {
    *MANUAL_CALLBACK.lock().unwrap() = callback;
}

/// Подключить MPRIS и системные ресурсы. Вызывать один раз после создания плеера.
pub fn start(player: Player) {
    let commands = player.clone();
    mpris::spawn(player.clone(), move |event| command(&commands, event));

    thread::Builder::new()
        .name("platform".into())
        .spawn(move || platform(player))
        .ok();
}

/// Команды, которые пришли от системы через MPRIS.
fn command(player: &Player, event: Event) {
    match event {
        Event::PlayPause => player.send(Cmd::PlayPause),
        Event::Play => player.send(Cmd::Resume),
        Event::Pause => {
            if player.state().playing {
                player.send(Cmd::PlayPause);
            }
        }
        Event::Next => player.send(Cmd::Next),
        Event::Prev => player.send(Cmd::Prev),
        Event::Seek(seconds) => {
            player.seek(seconds);
        }
        Event::SeekBy(delta) => {
            let state = player.state();
            player.seek(state.position + delta);
        }
        Event::Volume(volume) => player.send(Cmd::Volume(volume)),
        Event::Repeat(repeat) => player.send(Cmd::Repeat(repeat)),
        Event::Shuffle(on) => player.send(Cmd::Shuffle(on)),
        // Поднимать окно и выходить из приложения по MPRIS пока не умеем:
        // окно живёт в потоке Slint, а выход должен сохранить позицию в Ynison.
        Event::Raise | Event::Quit => {}
    }
}

/// Следить за воспроизведением: пока играет — держим звуковой ресурс и экран.
fn platform(player: Player) {
    let mut platform = Platform::new(player.clone());
    platform.set_playing(platform.playing);
    loop {
        thread::sleep(Duration::from_millis(400));
        let s = state(&player);
        // Ресурс держим, пока выбран трек: иначе после долгой паузы звук
        // стартует раньше, чем система снова выдала разрешение, и через
        // несколько секунд система забирает его и ставит трек на паузу.
        let wanted = s.track.is_some() || s.loading || MANUAL_PLAYING.load(Ordering::SeqCst);
        if wanted != platform.playing {
            platform.set_playing(wanted);
        }
        let active = s.playing || MANUAL_PLAYING.load(Ordering::SeqCst);
        // Ресурс забрали, пока трек стоял на паузе: просим его снова перед
        // возобновлением, а не после того, как звук уже пошёл.
        if active && !platform.active && !platform.available() {
            log("медиа: ресурс забрали на паузе — запрашиваю перед игрой");
            platform.acquire();
        }
        platform.set_active(active);
        platform.tick();
    }
}

fn state(player: &Player) -> Shared {
    player.state()
}

// ---------- audioresource + keepalive ----------

/// Системные интеграции, которые включаются на время воспроизведения.
struct Platform {
    audio: Option<AudioResource>,
    keepalive: Option<KeepAlive>,
    /// Ресурс нужен: выбран трек (играем, грузим или стоим на паузе).
    playing: bool,
    /// Прямо сейчас звук действительно идёт.
    active: bool,
    /// Когда отпустить ресурс, если трек так и не вернулся.
    release_at: Option<Instant>,
    ticks: u32,
    kicked: bool,
}

impl Platform {
    fn new(player: Player) -> Platform {
        Platform {
            audio: AudioResource::new(player),
            keepalive: KeepAlive::new(),
            playing: false,
            active: false,
            release_at: None,
            ticks: 0,
            kicked: false,
        }
    }

    fn available(&self) -> bool {
        self.audio.as_ref().map(AudioResource::available).unwrap_or(true)
    }

    fn acquire(&self) {
        if let Some(audio) = &self.audio {
            audio.acquire();
        }
    }

    fn set_playing(&mut self, playing: bool) {
        if playing == self.playing {
            return;
        }
        self.playing = playing;
        if playing {
            self.release_at = None;
            log("медиа: запрашиваю аудиоресурс");
            self.acquire();
        } else {
            // Не отпускаем сразу: смена трека даёт короткий `playing=false`.
            self.release_at = Some(Instant::now() + RESOURCE_HOLD);
        }
    }

    /// Экран держим только пока звук действительно идёт, а не на паузе.
    fn set_active(&mut self, active: bool) {
        if active == self.active {
            return;
        }
        self.active = active;
        if let Some(keepalive) = &mut self.keepalive {
            if active {
                keepalive.start();
            } else {
                keepalive.stop();
            }
        }
    }

    fn release_if_idle(&mut self) {
        if self.playing {
            return;
        }
        if self.release_at.is_some_and(|at| Instant::now() >= at) {
            self.release_at = None;
            log("медиа: отпускаю аудиоресурс");
            if let Some(audio) = &self.audio {
                audio.release();
            }
        }
    }

    /// GLib-таймеры libkeepalive крутятся на этом же потоке.
    fn tick(&mut self) {
        self.ticks = self.ticks.wrapping_add(1);
        self.release_if_idle();
        let available = self.available();
        if self.active {
            if available {
                self.kicked = false;
            } else {
                if !self.kicked {
                    log("медиа: звук забрали (звонок) — перезапрашиваю ресурс");
                    self.kicked = true;
                }
                // libresource не всегда присылает advice после звонка, если
                // запрос уже отправлен. Раз в ~2,4 с сбрасываем и просим заново.
                if self.ticks.is_multiple_of(6) {
                    if let Some(audio) = &self.audio {
                        audio.kick();
                    }
                }
            }
        }
        if let Some(keepalive) = &mut self.keepalive {
            keepalive.tick();
        }
    }
}

struct AudioState {
    player: Mutex<Player>,
    paused_by_system: AtomicBool,
    /// Последний advice: `true` — звук можно играть, `false` — забрали (звонок).
    available: AtomicBool,
}

type AudioInit = unsafe extern "C" fn(i32, Option<AudioCallback>, *mut c_void) -> *mut c_void;
type AudioCallback = unsafe extern "C" fn(*mut c_void, bool, *mut c_void);
type AudioVoid = unsafe extern "C" fn(*mut c_void);

struct AudioResource {
    _lib: Library,
    resource: *mut c_void,
    state: Box<AudioState>,
    acquire_fn: AudioVoid,
    release_fn: AudioVoid,
    free_fn: AudioVoid,
}

// resource живёт в потоке `platform`; сырые указатели не пересекают границы потоков.
unsafe impl Send for AudioResource {}

impl AudioResource {
    fn new(player: Player) -> Option<AudioResource> {
        unsafe {
            let lib = match Library::new("libaudioresource.so.1") {
                Ok(lib) => lib,
                Err(e) => {
                    log(format!("медиа: libaudioresource: {e}"));
                    return None;
                }
            };
            let init: AudioInit = match lib.get(b"audioresource_init\0") {
                Ok(f) => *f,
                Err(e) => {
                    log(format!("медиа: audioresource_init: {e}"));
                    return None;
                }
            };
            let acquire = match lib.get::<AudioVoid>(b"audioresource_acquire\0") {
                Ok(f) => *f,
                Err(e) => {
                    log(format!("медиа: audioresource_acquire: {e}"));
                    return None;
                }
            };
            let release = match lib.get::<AudioVoid>(b"audioresource_release\0") {
                Ok(f) => *f,
                Err(e) => {
                    log(format!("медиа: audioresource_release: {e}"));
                    return None;
                }
            };
            let free = match lib.get::<AudioVoid>(b"audioresource_free\0") {
                Ok(f) => *f,
                Err(e) => {
                    log(format!("медиа: audioresource_free: {e}"));
                    return None;
                }
            };
            let mut state = Box::new(AudioState {
                player: Mutex::new(player),
                paused_by_system: AtomicBool::new(false),
                available: AtomicBool::new(true),
            });
            let user = &mut *state as *mut AudioState as *mut c_void;
            // AUDIO_RESOURCE_MEDIA = 2.
            let resource = init(2, Some(acquired), user);
            if resource.is_null() {
                log("медиа: audioresource_init вернул NULL");
                return None;
            }
            Some(AudioResource { _lib: lib, resource, state, acquire_fn: acquire, release_fn: release, free_fn: free })
        }
    }

    fn acquire(&self) {
        unsafe { (self.acquire_fn)(self.resource) }
    }

    fn release(&self) {
        unsafe { (self.release_fn)(self.resource) }
    }

    fn available(&self) -> bool {
        self.state.available.load(Ordering::SeqCst)
    }

    /// Перезапросить ресурс. libresource не присылает advice после звонка,
    /// если запрос уже был отправлен: `acquire` при выставленном флаге — no-op.
    /// Поэтому сбрасываем и запрашиваем заново.
    fn kick(&self) {
        self.release();
        self.acquire();
    }
}

impl Drop for AudioResource {
    fn drop(&mut self) {
        unsafe { (self.free_fn)(self.resource) }
    }
}

/// Система забрала звук (звонок) или вернула его. Плеер ставим на паузу и
/// снимаем её только если паузу вызвали мы, а не пользователь.
unsafe extern "C" fn acquired(_resource: *mut c_void, acquired: bool, user: *mut c_void) {
    // Ручной тест (MP3) не связан с `Player`, ему колбэк нужен отдельно.
    let manual = MANUAL_CALLBACK.lock().unwrap().clone();
    if let Some(callback) = manual {
        callback(acquired);
    }

    if user.is_null() {
        return;
    }
    let state = &*(user as *const AudioState);
    state.available.store(acquired, Ordering::SeqCst);
    let player = state.player.lock().unwrap();
    let playing = player.state().playing;
    log(format!("медиа: совет available={acquired}, играет={playing}"));
    if acquired {
        if state.paused_by_system.swap(false, Ordering::SeqCst) {
            player.send(Cmd::Resume);
        }
    } else if playing {
        state.paused_by_system.store(true, Ordering::SeqCst);
        player.send(Cmd::PlayPause);
    }
}

type KeepNew = unsafe extern "C" fn() -> *mut c_void;
type KeepVoid = unsafe extern "C" fn(*mut c_void);
type GlibIteration = unsafe extern "C" fn(*mut c_void, i32) -> i32;

struct KeepAlive {
    display: KeepHandle,
    /// Не даёт процессору заснуть, пока играет музыка: без него система
    /// забирает аудиоресурс после гашения экрана.
    cpu: Option<KeepHandle>,
    _lib: Library,
    _glib: Library,
    iterate: GlibIteration,
}

/// Один объект libkeepalive: display или cpu. Освобождается до библиотеки.
struct KeepHandle {
    ptr: *mut c_void,
    start_fn: KeepVoid,
    stop_fn: KeepVoid,
    unref_fn: KeepVoid,
    started: bool,
}

// Указатели GLib/keepalive живут в потоке `platform`.
unsafe impl Send for KeepHandle {}

impl KeepHandle {
    unsafe fn load(lib: &Library, new_name: &[u8], start_name: &[u8], stop_name: &[u8], unref_name: &[u8]) -> Option<KeepHandle> {
        let new: KeepNew = *lib.get(new_name).ok()?;
        let start = *lib.get::<KeepVoid>(start_name).ok()?;
        let stop = *lib.get::<KeepVoid>(stop_name).ok()?;
        let unref = *lib.get::<KeepVoid>(unref_name).ok()?;
        let ptr = new();
        if ptr.is_null() {
            return None;
        }
        Some(KeepHandle { ptr, start_fn: start, stop_fn: stop, unref_fn: unref, started: false })
    }

    fn start(&mut self) {
        if !self.started {
            unsafe { (self.start_fn)(self.ptr) };
            self.started = true;
        }
    }

    fn stop(&mut self) {
        if self.started {
            unsafe { (self.stop_fn)(self.ptr) };
            self.started = false;
        }
    }
}

impl Drop for KeepHandle {
    fn drop(&mut self) {
        self.stop();
        unsafe { (self.unref_fn)(self.ptr) }
    }
}

impl KeepAlive {
    fn new() -> Option<KeepAlive> {
        unsafe {
            let lib = match Library::new("libkeepalive-glib.so.1") {
                Ok(lib) => lib,
                Err(e) => {
                    log(format!("медиа: libkeepalive-glib: {e}"));
                    return None;
                }
            };
            let glib = match Library::new("libglib-2.0.so.0") {
                Ok(lib) => lib,
                Err(e) => {
                    log(format!("медиа: libglib-2.0: {e}"));
                    return None;
                }
            };
            let display = match KeepHandle::load(
                &lib,
                b"displaykeepalive_new\0",
                b"displaykeepalive_start\0",
                b"displaykeepalive_stop\0",
                b"displaykeepalive_unref\0",
            ) {
                Some(handle) => handle,
                None => {
                    log("медиа: displaykeepalive недоступен");
                    return None;
                }
            };
            let cpu = KeepHandle::load(
                &lib,
                b"cpukeepalive_new\0",
                b"cpukeepalive_start\0",
                b"cpukeepalive_stop\0",
                b"cpukeepalive_unref\0",
            );
            if cpu.is_none() {
                log("медиа: cpukeepalive недоступен");
            }
            let iterate = match glib.get::<GlibIteration>(b"g_main_context_iteration\0") {
                Ok(f) => *f,
                Err(e) => {
                    log(format!("медиа: g_main_context_iteration: {e}"));
                    return None;
                }
            };
            Some(KeepAlive { display, cpu, _lib: lib, _glib: glib, iterate })
        }
    }

    fn start(&mut self) {
        self.display.start();
        if let Some(cpu) = &mut self.cpu {
            cpu.start();
        }
    }

    fn stop(&mut self) {
        self.display.stop();
        if let Some(cpu) = &mut self.cpu {
            cpu.stop();
        }
    }

    fn tick(&mut self) {
        if self.display.started || self.cpu.as_ref().is_some_and(|c| c.started) {
            unsafe { (self.iterate)(std::ptr::null_mut(), 0) };
        }
    }
}
