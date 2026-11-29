# План: клиент Яндекс Музыки RS для ОС Аврора (форк + попытка апстрима)

Документ описывает реализацию порта в этом форке (`danilvoe/yamusic-rs`) и параллельную,
неблокирующую попытку отправить изменения в апстрим (`SpolzerMod/yamusic-rs`).
Исходное состояние: `main` = `bb98fa9` (1.1.9), совпадает с апстримом.

Главное правило: **работа над портом идёт независимо от апстрима.** Отказ мейнтейнера
не меняет ни архитектуру, ни сроки. В апстрим уходят только те изменения, которые
полезны без порта или почти не увеличивают его стоимость.

---

## 1. Цели и ограничения

### Цели

1. Рабочий клиент под ОС Аврора 5.x (сначала aarch64, эмулятор x86_64 для разработки).
2. Общий код ядра (`src/api.rs`, `src/player.rs`, `src/stream.rs`, `src/client.rs`,
   `src/ynison.rs`, `src/assets.rs`…) не дублируется — подключается через `#[path]`,
   как в `android/`.
3. Мобильный UI на базе `android/ui` (портрет, touch), без десктопного хрома.
4. Установка подписанным RPM, прохождение `rpm-validator`.
5. Публикация форка с регулярными сборками и исходниками (GPL-3.0-only).

### Ограничения / не-цели

- Не править корневой `Cargo.toml` / `Cargo.lock` под Аврору: форк `winit` несовместим
  с десктопным Wayland и не должен попадать в Windows/Linux/Android-сборки и их
  воспроизводимые релизы.
- Skia/`glutin` подключаются только в `aurora/`: это единственный рабочий
  путь окна на Авроре, но он не должен влиять на десктопные сборки.
- Не пытаться собирать RPM в публичном GitHub CI: Aurora SDK не распространяется.
- Не делать Qt/QML-фронтенд и не полагаться на «Авроид»/Android-runtime.
- Не блокировать релизы форка ожиданием ревью апстрима.

### Ключевые факты из исследования

| Область | Факт | Следствие |
|---|---|---|
| Slint на Авроре | `auroraos-rs/slint-aurora-template` и `aurora_slint_demo` — рабочие примеры (Slint 1.14/1.15, Skia) | порт не «с нуля», есть рецепты сборки и упаковки |
| Rust-пример | `/home/lifeteo/AuroraProject/aurora-rs` (keygenqt): `cross` + sysroot, `softbuffer`, `libappdir`, D-Bus, PSDK | готовый скелет для `sys.rs` и скриптов |
| Wayland (проверено) | `wl_shell` v1 есть, `xdg_wm_base` нет; `wl_seat` v4 (pointer/keyboard/touch); `zwp_text_input_manager_v2`; `qt_surface_extension`; output 720×1600 scale 1 при EGLFS scale 2 | нужен `lmaxyz/winit` ветка `aurora` (0.30.12); DPI на эмуляторе требует поправки |
| IME | Maliit 0.99.1, клавиатура через D-Bus; в форке `winit` стандартный `zwp_text_input_v3` отключён | без `maliit` не будет клавиатуры для поиска/входа |
| Рендер | `renderer-software` на wl_shell не выводит первый кадр под splash лончера; Qt/Skia открываются | рабочий путь: `renderer-skia` + форк `glutin` (`lmaxyz/glutin`), как в официальном шаблоне |
| Звук | `rodio` 0.20.1 жёстко зависит от `cpal`/ALSA; `libasound` нет в allowed-списке Авроры, но на устройстве есть; документация: ALSA-программы идут в PulseAudio | MVP: cpal→ALSA→Pulse, `__requires_exclude`; запасной путь — `libpulse` |
| Выход звука | `Output::sink()` = `Sink::new_idle()` + `mixer.add(queue)`, Sink не привязан к потоку cpal | Pulse-бэкенд пишется без правок `player.rs` (~200 строк) |
| Токен | `config.rs` при `seal() == None` пишет токен открытым текстом с правами 0600 | достаточно своего `secret.rs`, возвращающего `None` |
| MPRIS | разрешение `Audio` включает управление аудио на экране блокировки; BlueZ-доки упоминают MPRIS 2.2 | проверить `src/mpris.rs` на устройстве |
| Фокус/фон | `libaudioresource.so.1` и `libkeepalive-glib.so.1` разрешены; Godot использует `libaudioresource` | FFI для паузы на звонок и игры при погашенном экране |
| Пакет | обратная доменная нотация, `[X-Application]`, иконки 86/108/128/172, `manifest.json`, подпись, валидатор | готовые spec/desktop у template и `aurora-rs` |
| Сборка RPM | хостовый `rpmbuild` ALT 4.0.4 пишет заголовок, который rpm 4.16 из PSDK и устройство не читают; `rpmsign-external` требует gost-движок из PSDK | `build.sh` использует PSDK rpmbuild/подпись/валидатор с `LD_LIBRARY_PATH` |
| Окружение | `~/AuroraOS`, target `AuroraOS-5.2.0.180` (x86_64/aarch64/armv7hl), эмулятор, `regular_key.pem`/`regular_cert.pem` в `~/AuroraProject`, Platform SDK в `~/AuroraPlatformSDK` | всё для сборки и подписи есть |
| Эмулятор | `sfdk emulator start --headless` падает на `egl: not available`; обычный `sfdk emulator start` работает, SSH/QMP — через `audb` | headless оставлен как отдельная задача; для spike хватает обычного запуска |
| Масштаб | Wayland output 720×1600 scale 1, но EGLFS scale 2; в песочнице нет hostname/DMI, файл `QT_QPA_EGLFS_SCALE` не виден | `SLINT_SCALE_FACTOR=2` для x86_64 (эмулятор); на aarch64 — scale композитора |

---

## 2. Архитектура

Новый каталог `aurora/` — отдельный крейт по образцу `android/`:

```
aurora/
  Cargo.toml            # slint 1.18: backend-winit-wayland, renderer-software,
                        #   unstable-fontique-011, unstable-winit-030, compat-1-2, std
                        # [patch.crates-io] winit = { path = "vendor/winit" }
                        #   (форк lmaxyz/winit + portrait/transform-патчи)
  Cargo.lock            # свой, с зафиксированным rev
  build.rs              # slint-build + bindgen для libaudioresource/libappdir (если нужно)
  Cross.toml / Dockerfile.aarch64 / build.sh / .cargo/config.toml
  src/
    lib.rs              # #[path] на общий src/ (см. ниже)
    main.rs             # BackendSelector: winit + software; fullscreen; app_id
    sys.rs              # пути (XDG + libappdir), open_url, share, hostname, clipboard,
                        #   один экземпляр (Unix-сокет), без zenity/kdialog
    secret.rs           # seal/open/forget = None → токен в config.json (0600)
    output.rs           # API как у src/output.rs; сначала cpal/ALSA, затем Pulse
    media.rs            # MPRIS + libaudioresource + libkeepalive
    pages.rs / profile.rs / now.rs / mood.rs / home.rs / download.rs / blob.rs
    wave.rs             # фон волны без GL (градиенты вместо wave_gl)
  ui/                   # из android/ui, без Android-специфики
  rpm/
    <org>.yamusicrs.spec
    applications/<org>.yamusicrs.desktop
    icons/{86x86,108x108,128x128,172x172}/<org>.yamusicrs.png
    manifest.json
    lib/                # при необходимости: libfreetype.so.6, libxkbcommon.so.0
```

Общий код через `#[path = "../../src/…"]`: `ahead, api, assets, auth, client, config,
eq, fade, flac, history, images, landing, net, player, save, stream, tags, ynison,
mpris?, update?`. `gui.rs` (4941 строка, десктоп) не включается. `discord.rs`, `tray.rs`,
`smtc.rs` не включаются.

Модули, заменяемые локально: `sys`, `secret`, `output`, `media` (вместо Android `media.rs`),
`original` → не нужен (шрифты/иконки из `assets.rs` с music.yandex.ru), `vector` → не нужен,
`wave_gl` → `wave.rs`, `download` → свой (без DownloadManager).

Имя пакета: `ru.lifeteo.yamusicrs` (либо `io.github.spolzermod.yamusicrs` при апстриме).
`ApplicationName` без дефиса, бинарь — `yamusic-rs`, `Exec=/usr/bin/ru.lifeteo.yamusicrs`.
Разрешения в `.desktop`: `Internet;Audio;UserDirs;Music;Pictures` (+`DeviceInfo`, если
используем модель устройства в имени устройства Яндекса).

Сборка: `cross build --release --target aarch64-unknown-linux-gnu` (или
`x86_64-unknown-linux-gnu` для эмулятора) + упаковка через `mb2`/`sfdk` + `rpmsign-external`
+ `rpm-validator -p regular`. Для компиляции `rodio/cpal` нужен `alsa-lib-devel` в
окружении сборки; линковка с `--as-needed`, в spec — `__requires_exclude` для
`libasound`/`libxkbcommon`, при необходимости бандлинг в `%{_datadir}/%{name}/lib` с
`rpath=$ORIGIN/../share/<pkg>/lib` (как у `aurora-rs` и шаблона).

---

## 3. Этапы и критерии готовности

### Фаза 0 — Spike (1–2 недели)

Цель: ответить на все неизвестные до начала полноценного UI.

| # | Задача | Результат | Статус |
|---|---|---|---|
| 0.1 | Запустить эмулятор (разобраться с `kvm`/`render`/`egl`) или подключить устройство | эмулятор/устройство доступно по SSH | ✅ Обычный `sfdk emulator start` работает; `--headless` падает на `egl: not available`. SSH/QMP — через `audb`. |
| 0.2 | Проверить глобалы Wayland: `wayland-info` (`wl_shell` vs `xdg_wm_base`); какой shell-плагин грузят Qt-приложения (`grep wayland-shell-integration /proc/*/maps`) | зафиксирован факт, обновлён план | ✅ `wl_shell` v1 есть, `xdg_wm_base` нет; `wl_seat` v4 (pointer/keyboard/touch), `zwp_text_input_manager_v2`, `qt_surface_extension`, output 720×1600 scale 1. |
| 0.3 | Минимальный Slint-проект: (а) стоковый winit, (б) `lmaxyz/winit` rev, `renderer-software` | окно, touch, DPI, ориентация | ✅ Форк winit + software: полноэкранное окно, touch, DPI-эвристика для эмулятора. Стоковый winit не подходит из-за отсутствия `xdg_wm_base`. |
| 0.4 | Текстовое поле: Maliit (как в форке) | клавиатура появляется, resize корректный | ✅ Поле поиска получает фокус, Maliit появляется, окно перестраивается 1600 → 1129 px. |
| 0.5 | Бенчмарк: software vs `skia` на 720×1280 (FPS, CPU, память) | выбран рендерер по умолчанию | ✅ Выбран `renderer-skia`: software-путь не открывает окно с лончера. FPS/CPU померить на экране плеера в фазе 2. |
| 0.6 | Аудио: cpal/ALSA→Pulse; затем при необходимости `libpulse-simple` | стабильное воспроизведение | ✅ В образе нет `libasound_module_pcm_pulse.so`, поэтому `aurora/src/output.rs` говорит с PulseAudio напрямую через `libpulse-simple` (dlopen). Тестовый тон 440 Гц отыграл, поток виден в `pactl list sink-inputs`. Реальный трек — после входа (фаза 2). |
| 0.7 | `libaudioresource` (пауза на звонок) + `libkeepalive` (игра при погашенном экране) | корректное поведение | ✅ audioresource подключён через dlopen (`media.rs`). На устройстве реальный звонок забирает аудио — тест MP3 ставится на паузу, после звонка продолжается (добавлен периодический `release`+`acquire`, если advice не приходит). keepalive стартует вместе с воспроизведением и проверен при погашенном экране. |
| 0.8 | MPRIS: `src/mpris.rs` на сессионной шине, кнопки на экране блокировки | работает / задокументировано ограничение | ✅ Общий `src/mpris.rs` поднимает `org.mpris.MediaPlayer2.yamusic_rs`: свойства Identity/DesktopEntry/PlaybackStatus/Metadata/Position/Volume, методы Play/Pause/PlayPause/Next/Previous/Seek/SetPosition, сигналы. Проверено `dbus-send` на эмуляторе. |
| 0.9 | `open_url` (ya.ru/device), сеть/rustls в Sailjail, шрифты `assets.rs` + fontique (кириллица) | вход и шрифты работают | ✅ Шрифты и кириллица работают. На устройстве `open_url` открывает браузер по умолчанию. Сеть/rustls проверены загрузкой MP3 по HTTPS (8,7 МБ) в Sailjail. |
| 0.10 | Минимальный RPM: spec, desktop, иконки, manifest, подпись, `rpm-validator` | пакет ставится и запускается | ✅ RPM собран через PSDK rpmbuild, подписан regular-ключом, `rpm-validator -p regular` пройден, установлен и запущен на эмуляторе и на реальном TrustPhone T1 (Aurora 5.2.2.110). |

**DoD:** на эмуляторе работает окно Slint с текстовым полем и Maliit, играет тестовый
трек, пакет проходит валидатор. По итогам обновляются разделы 2 и 6 (риски).

Итог фазы 0 на 2026-11-27: окно, touch, Maliit, звук, MPRIS, RPM и валидатор —
работают. На устройстве подтверждены сеть/rustls, `open_url` и пауза на звонок
через `libaudioresource`, keepalive при погашенном экране и вход по коду.
Остался бенчмарк рендерера (0.5) и MPRIS с реальным треком.

### Фаза 1 — Скелет порта (1–2 недели)

- [x] `aurora/Cargo.toml` + lock (pin rev форка), `build.rs`, `main.rs`, `sys.rs`, `secret.rs`,
  `output.rs` (PulseAudio), `media.rs` (MPRIS + audioresource + keepalive).
- [x] Скрипты `build.sh` (cross → RPM → подпись → установка → запуск), `Cross.toml`,
  `.cargo/config.toml` (rpath, `--as-needed`, `--export-dynamic`).
- [x] `aurora/README.md`: сборка, таргеты, ограничения, структура, лицензии сторонних
  артефактов (`lmaxyz/winit` Apache/MIT, шаблон Apache-2.0).
- [x] `aurora/rpm/` — полноценная упаковка из фазы 0.
- [x] CI (в форке): job `aurora-check` на Ubuntu — только `cargo check`/`clippy` для `aurora/`
  (без PSDK, без запуска). Это же будет предложено в апстрим. Первый прогон
  на GitHub (`62a4c0f`) зелёный: check, clippy и test.
- [x] Скелет UI: окно, нижняя навигация, мини-плеер, пустые страницы.

**DoD:** `cargo clippy` проходит локально и в CI форка, RPM ставится, показывает скелет.

Локально на 2026-11-27: `cargo clippy --all-targets -- -D warnings` и
`cargo test` проходят; RPM подписан, валидатор пройден, пакет установлен и
показывает скелет на эмуляторе. Прогон `aurora-check` в GitHub Actions —
следующий шаг после push ветки.

### Журнал выполнения (2026-11-27)

Сделано в этой итерации:

1. Ветка `aurora`, `AURORA_FORK.md`, отдельное рабочее пространство `aurora/`.
2. Эмулятор: `sfdk emulator start` (без `--headless`) поднял
   AuroraOS-5.2.0.180; `wayland-info` показал `wl_shell` v1, отсутствие
   `xdg_wm_base`, `wl_seat` v4 с touch, `zwp_text_input_manager_v2`,
   `qt_surface_extension`, output 720×1600 scale 1.
3. Скелет: Slint 1.18 + `lmaxyz/winit` rev `897ac8d` + `renderer-software`,
   общий `src/` через `#[path]`, локальные `sys`/`secret`/`output`/`media`,
   экран с навигацией и мини-плеером, поле поиска.
4. Maliit: клавиатура появляется по фокусу, окно перестраивается (1600 → 1129).
5. RPM: хостевый rpmbuild ALT 4.0.4 оказался несовместим с rpm 4.16 из PSDK;
   `build.sh` переведён на PSDK rpmbuild + `rpmsign-external` + `rpm-validator`.
   Пакет подписан regular-ключом, валидатор пройден, установлен через APM/audb,
   запускается под firejail.
6. Масштаб: в песочнице недоступны hostname/DMI, Wayland отдаёт scale 1 при
   EGLFS scale 2. Для x86_64-сборки (эмулятор) включается
   `SLINT_SCALE_FACTOR=2`; на aarch64 — scale композитора.
7. CI: добавлен `.github/workflows/aurora-check.yml` (check/clippy/test без SDK).

Открытые вопросы к следующей итерации: бенчмарк software (0.5), проверка
`open_url` и сети на устройстве (0.9), первый прогон CI.

### Журнал выполнения (2026-11-27, продолжение)

1. Звук (0.6). В образе Авроры нет `libasound_module_pcm_pulse.so`, поэтому
   ALSA/cpal не видят PulseAudio. `aurora/src/output.rs` переписан на
   `libpulse-simple` (dlopen, `libloading`): микшер rodio отдаёт 48 кГц stereo
   s16le в поток PulseAudio. В общий `src/output.rs` вынесена функция
   `open_default()`, чтобы плеер не знал о бэкенде. Кнопка «Проверить звук» на
   странице профиля играет тон 440 Гц: в `pactl list sink-inputs` появляется
   поток «Яндекс Музыка RS».
2. Плеер подключён к скелету: `Player::spawn`, таймер 300 мс обновляет
   play/loading/progress, кнопки шлют `Cmd::PlayPause/Next/Prev`, seek —
   `Player::seek`. Без входа плеер простаивает, но весь путь уже собран.
3. MPRIS (0.8). `aurora/src/media.rs` запускает общий `src/mpris.rs`
   (`mpris-server` + `async-io`): `org.mpris.MediaPlayer2.yamusic_rs` на
   сессионной шине, свойства Identity/PlaybackStatus/Metadata/Position/Volume,
   методы Play/Pause/PlayPause/Stop/Next/Previous/Seek/SetPosition, сигналы
   PropertiesChanged/Seeked. Для Авроры через `APP_DESKTOP_ID` подставляется
   `DesktopEntry=ru.lifeteo.yamusicrs`. Проверено `dbus-send` на эмуляторе:
   имя на шине, Identity, DesktopEntry, Stopped, Volume 0.6, PlayPause отвечает.
4. `libaudioresource` и `libkeepalive-glib` (0.7) подключены через dlopen.
   audioresource_init(MEDIA) с колбэком: acquired=false → пауза, acquired=true →
   `Cmd::Resume`, если паузу вызвала система. displaykeepalive стартует вместе
   с воспроизведением; GLib-контекст прокручивается в потоке media, потому что
   у приложения нет GLib main loop.
5. Найдена несовместимость: zbus пайплайнит `NEGOTIATE_UNIX_FD`+`BEGIN`+Hello,
   а `xdg-dbus-proxy` из firejail 0.9.72 на этом рвёт соединение
   (`failed to read from socket`). Решение: в `sys::init` выставляется
   `FLATPAK_ID` — zbus выбирает рукопожатие без пайплайна (эта же ветка
   предназначена для flatpak). Проверено отдельным zbus-клиентом: через прокси
   без флага — BrokenPipe, с флагом — 17 имён.
6. В spec добавлен явный `Requires: libpulse-simple.so.0()(64bit)`: библиотека
   грузится dlopen, и rpmbuild не выводит зависимость сам. Валидатор проходит.
7. `open_url` (0.9): вместо `xdg-open` — интент `OpenURI` через
   `ru.omp.RuntimeManager.Intents1.InvokeIntent`, URL в `requestData["uri"]`
   (так же делает Aurora WebView). Base.permission разрешает этот вызов.
   В эмуляторе нет браузера, поэтому интент возвращает `Operation failed`;
   резервные `xdg-open`/`gio` дают EACCES из-за `--private-bin`. Проверка
   открытия ссылки — на устройстве.
8. aarch64: cross-сборка заработала. mersdk runtime-target не годится для
   линковки (нет `crt1.o`/`libc_nonshared.a`), поэтому `build.sh` берёт build-
   target из Platform SDK. Cross-контейнеру пробрасываются sysroot и корень
   репозитория (`../src` через `#[path]`), а в `.cross/<arch>` создаётся
   `alsa.pc` с `-l:libasound.so.2`. Для fontconfig/freetype добавлен
   `--allow-shlib-undefined`: их `Libs.private` pkg-config без `--static` не
   отдаёт. Бинарник требует glibc ≤ 2.35 (на устройстве 2.38), RPM подписан и
   прошёл валидатор.

Открытые вопросы: бенчмарк рендерера (0.5, отложен до появления экрана
плеера) и MPRIS с реальным треком. Открытие ссылки, сеть/rustls,
audioresource/keepalive, звук и вход проверены на реальном телефоне. CI
`aurora-check` на GitHub (check/clippy/test) — зелёный.

### Журнал выполнения (2026-11-27, реальное устройство)

Проверка на TrustPhone T1: Aurora 5.2.2.110, aarch64, RPM 1.1.9-10.
«Не запускается» выглядело так: показывается splash, затем приложение уходит
на домашний экран и остаётся обложкой.

1. Пакет ставится через APM (`ru.omp.APM.Install`). `rpm -q` его не видит — это
   нормально для APM: файлы лежат в `/opt/app/ru.lifeteo.yamusicrs/<ver>/`.
2. `journalctl --namespace=apps` (с 5.2.1 логи песочницы отдельные) показал,
   что процесс жив и получает `Surface entered`; `runtime-manager-tool Control
   start` запускает приложение, но состояние `Inactive`.
3. Причина 1 — окно не связано с приложением: Slint не выставляет Wayland
   `app_id`. Добавлен `slint::set_xdg_app_id()` (значение из `AURORA_APP_ID`,
   fallback `ru.lifeteo.yamusicrs`) до показа окна.
4. Причина 2 — первый кадр не доходит до композитора: splash висит до
   таймаута, приложение уходит в фон. В `lib.rs` первые 9 секунд таймер UI
   вызывает `request_redraw()`.
5. Причина 3 — форк `winit` жёстко ставил `LandscapeOrientation` и
   `set_buffer_transform(self.transform)`. На портретном экране transform=1,
   поэтому готовый портретный UI поворачивался боком. В `vendor/winit`
   оставлены `PortraitOrientation` и `set_buffer_transform(Normal)`.
6. Проверено скриншотом lipstick (`org.nemomobile.lipstick.saveScreenshot`):
   окно 720×1600, портрет, на весь экран, статус-бар не перекрывает контент;
   `State: Active`, обложка не появляется. Для статус-бара добавлен
   `Chrome.top-inset` (44 px только на aarch64).
7. `winit` теперь лежит в `aurora/vendor/winit`: `cross` собирает
   git-зависимости из своего кэша и правку checkout'а не видит.
8. CI `aurora-check` на `d2130b7` (check/clippy/test с вендорным winit) —
   зелёный.

Следующее на устройстве: MPRIS/звук, звонок и keepalive, `open_url`,
сеть/rustls, вход по коду (сделано позже, см. журнал ниже).

### Журнал (2026-11-27, повторный запуск с лончера)

Симптом: запуск с иконки → splash → живая обложка, `State: Inactive`;
повторный тап — чёрный экран (окно поднимается, но не перерисовывается).

- Минимальный Slint/winit + `renderer-software` с desktop из официального
  шаблона (`silica-qt5`, без `Permissions`) воспроизводит то же самое:
  splash → обложка. Значит дело не в коде Яндекс Музыки и не в permissions.
- Qt-приложение (Настройки) открывается и из иконки, и из обложки — разница
  в оконной интеграции Qt.
- В журнале: `Minimizing is not supported on wl-shell. Consider using
  xdg-shell instead.`; `InvokeIntent Start` уходит, но наш
  `IntentHandler1.HandleIntent` не вызывается, RM отвечает
  `ApplicationAlreadyRunning`.
- Проверены и не помогли: Wayland `app_id`, `Intents=Start`,
  `X-Nemo-Application-Type=no-invoker`, `set_maximized`, отключение
  frame callback в winit. Runtime `set_fullscreen` на wl_shell игнорируется.
- Официальный шаблон (`auroraos-rs/slint-aurora-template`) использует
  `renderer-skia` + glutin (`lmaxyz/glutin`), а не `renderer-software`.
  Это единственное существенное оставшееся отличие; нужна Skia-сборка.

Итог: перешли на `renderer-skia` + форк `glutin`. На устройстве проверено:
холодный запуск с иконки в меню приложений, сворачивание свайпом и повторное
открытие тапом по обложке — во всех случаях `State: Active` и полноценный UI,
чёрного экрана и splash-зависания нет. Подробности сборки Skia —
в `AURORA_FORK.md`.

- Обходной путь `runtime-manager-tool Control start` больше не нужен.

### Журнал (2026-11-27, звук, звонок, сеть)

- Звук: MP3 с публичного URL (SoundHelix, CC BY 4.0) скачивается по HTTPS
  (8,7 МБ) и играет через `libpulse-simple`; сеть/rustls в Sailjail работают.
- `open_url`: ссылка `ya.ru/device` открывает браузер по умолчанию.
- Звонок: `libaudioresource` забирает аудио, трек встаёт на паузу. После
  разговора libresource не всегда присылает финальный advice — добавлен
  периодический `release`+`acquire` (~2,4 с), после чего воспроизведение
  продолжается. Проверено на реальном звонке.
- Кнопка «Проверить звонок (MP3)» повторяет трек до 10 минут; повторное
  нажатие останавливает. Так проверяются сеть, MP3 и обработка звонка без
  входа в аккаунт.
- keepalive: воспроизведение не прерывается при погашенном экране.

### Журнал (2026-11-27, вход по коду устройства)

- Раньше кнопка «Открыть ya.ru/device» просто открывала браузер, а код
  устройства приложение не запрашивало — браузеру было нечего вводить.
- Добавлен полный device-code flow: `auth::device_code` → крупный код в UI →
  кнопка копирует код и открывает `ya.ru/device` → опрос `auth::poll` →
  сохранение токена в `config.json` → `Cmd::Login`.
- При старте сохранённый токен сразу поднимает аккаунт; в профиле есть выход
  с отзывом токена (`auth::revoke`). Поколение `LOGIN_GEN` не даёт старому
  потоку опроса вернуть аккаунт после выхода или нового кода.
- Проверено на TrustPhone T1 (RPM 1.1.9-25): вход выполнен, токен сохранён,
  `/account/status` вернул логин, uid и `hasPlus=true`. `keepalive` при
  погашенном экране также подтверждён.

### Журнал (2026-11-27, «Моя волна» и мини-плеер)

- Первый срез фазы 2: карточка «Моя волна» на главной отправляет
  `Cmd::Wave(Source::Wave)` и `Cmd::Resume`, то есть играет реальный поток
  Яндекса, а не тестовый MP3.
- `sync_now` переносит в Slint `Shared`: трек, исполнителя, обложку, прогресс,
  позицию/длительность, источник, статус подключения и ошибки. `time()`
  поддерживает часы для подкастов.
- Обложки грузятся через общий `Images::new(true)` на UI-потоке (размер 96 px
  с учётом scale), поздний ответ старого трека отбрасывается по `COVER_TRACK`.
- Кнопка волны показывает «Включаем…», блокируется от повторного нажатия и
  снимает индикатор, когда пошёл новый трек или пришла ошибка.
- Проверено на устройстве (RPM 1.1.9-28): после входа трек из Ynison
  показывается на паузе; нажатие «Моя волна» запускает «Шаги за спиной»
  (Vita Montgomery), мини-плеер показывает обложку, кнопку паузы и прогресс.
  MPRIS отдаёт метаданные и управление.
- Найден и исправлен баг «трек играет ~4 секунды и встаёт на паузу»: при
  смене трека `playing` на миг становится `false`, `media.rs` сразу отпускал
  `audioresource` и тут же запрашивал снова — приходил `available=false` и
  пауза. Теперь ресурс держится, пока выбран трек (включая паузу), и
  отпускается только через 3 секунды после исчезновения трека; `libkeepalive`
  включается только на время реального воспроизведения. Проверено: 3 минуты
  непрерывной игры, смена трека и пауза → play без паузы через 4 секунды.
- Дальше: полноэкранный плеер, затем поиск/коллекция из `android/ui`.

### Журнал (2026-11-27, полноэкранный плеер)

- Тап по мини-плееру открывает оверлей внутри единственного окна `App`;
  отдельного Wayland-окна нет, поэтому не ломается запуск с лончера.
- В оверлее: крупная обложка 600 px (свой кэш и сторож поздних ответов),
  заголовок, исполнитель, источник, перемотка тапом/перетаскиванием,
  play/pause, next/prev, лайк, повтор и перемешивание. Лайк и повтор
  обновляются оптимистично, затем сверяются с `Shared`.
- В Slint 1.18 элемент без явного `x` в некоторых вложенных раскладках
  центрируется: «Назад» и полоса прогресса наезжали друг на друга. Помогли
  явные `x: 0` и `vertical-stretch: 0` у заголовка/исполнителя.
- Проверено на устройстве (RPM 1.1.9-34): оверлей открывается, обложка и
  текст на месте; play запускает трек, кнопки next/prev/like/repeat/shuffle
  вызывают команды `Player`.

### Журнал (2026-11-27, поиск)

- Добавлен `aurora/src/search.rs`: запрос `Api::search(text, "all")` уходит в
  отдельный поток, ответ возвращается через `invoke_from_event_loop`, поздние
  ответы отбрасываются по номеру запроса. Обложки грузятся общим `Images`
  (52 px × scale) с проверкой `seq` и `track.id`.
- Экран поиска: поле ввода и кнопка «Найти» остаются вне `Flickable`, чтобы
  Maliit не прокручивал поле; результаты — `Flickable` + `for` со строками
  48 dp, названием, исполнителями и меткой 18+.
- Тап по результату отправляет `Cmd::PlayList` (`ListKind::Tracks`) и
  `Cmd::Resume`, поэтому играет выбранный трек, а не только волна.
- Проверено на устройстве (RPM 1.1.9-36): поиск `muse` возвращает 20 треков,
  Maliit вводит запрос, тап по строке запускает выбранный трек
  (`поиск: играем «Линда»` в журнале, MPRIS Playing).

### Журнал (2026-11-27, коллекция)

- Добавлен `aurora/src/collection.rs`: плейлисты через
  `collection_tabs("playlists-liked-and-playlists-created")`, «Мне нравится»
  через `liked_ids` (до 300) + `tracks` с сохранением порядка лайков.
- Экран коллекции: сегменты «Плейлисты»/«Мне нравится», строки с обложками,
  открытие плейлиста через `api.playlist(uid, kind)`, кнопка «Назад».
  Обложки грузятся для первых 60 строк, поздние ответы отбрасываются по
  `seq` и id.
- uid берётся из `Player::state()`; если аккаунт ещё подключается, экран
  показывает «Подключаемся…» и повторяет загрузку из общего 300-мс таймера,
  поэтому `/users//likes` не уходит.
- Тап по треку запускает `Cmd::PlayList` с `ListKind::Playlist` или
  `ListKind::Likes` и `Cmd::Resume`.
- Проверено на устройстве (RPM 1.1.9-37): 6 плейлистов (созданные и
  понравившиеся), 20+ любимых треков с обложками, «Распознано» открывается,
  «Bad Guy» играет (MPRIS Playing), «Назад» возвращает к списку.
- Добавлен третий сегмент «Альбомы»: `collection_tabs("albums-liked-and-
  albums-presaved")`, деталь через `api.album(id)`, запуск с
  `ListKind::Album`. `Detail` сведён к `DetailSource::{Playlist, Album}`.
- Проверено на устройстве (RPM 1.1.9-38): 11 альбомов с обложками, альбом
  «Tales From A Parallel Universe» открывается, «Cluster Anthem» играет
  (MPRIS Playing).
- Добавлена очередь в полноэкранном плеере: `Now.queue-rows` из
  `Shared.upcoming`, обложки 48 dp, модель пересобирается только при смене
  id текущего трека/очереди, тап отправляет `Cmd::Jump`. «Назад» сначала
  закрывает очередь, потом плеер; пустые тапы перехватывает фоновый
  `TouchArea`.
- Проверено на устройстве (RPM 1.1.9-39): 19 следующих треков с обложками,
  переход по строке работает.
- Масштаб: TrustPhone отдаёт Wayland scale 1 при панели 720×1600, поэтому
  интерфейс был вдвое мельче эмуляторного. `sys::apply_scale_override` теперь
  ставит `SLINT_SCALE_FACTOR=2` и на aarch64; верхний отступ считается как
  44 физических / scale = 22 логических. Проверено (RPM 1.1.9-40): лог
  `scale=2`, интерфейс и плеер совпадают с эмуляторным.

### Журнал (2026-11-27, лента главной)

- `aurora/src/home.rs`: `/landing/skeleton/main?showWizard=false` →
  `landing::parse_skeleton`, затем до 8 непустых блоков по их `source.uri`
  последовательно в одном фоновом потоке. Плоская лента: заголовок блока +
  до 12 карточек или треков.
- Карточки: `playlist:`/`album:`/`artist:` грузятся и играются через
  `Cmd::PlayList`; `station:` запускает `Cmd::Wave(Source::Seed)`; `url:`
  открывает браузер; `tag:`/`likes`/`history`/`concert:` пока логируются.
- Обложки 52 dp × scale для первых 80 строк, поздние ответы отбрасываются по
  seq и заголовку строки. «Моя волна» осталась карточкой над лентой.
- Проверено на устройстве (RPM 1.1.9-41): «Ваша музыка», «Свели в AI-сет»,
  «Больше открытий»; прокрутка работает, «Саундтреки» → seeded-волна →
  «The Wolf» (MPRIS Playing).

### Журнал (2026-11-27, настройки: качество и кроссфейд)

- `ProfilePage` стал прокручиваемым: качество звука (высокое/оптимальное/
  экономичное) и переключатель кроссфейда на 6 секунд. Значения пишутся в
  `config.json`; качество сразу уходит в `api::QUALITY`, кроссфейд — в
  `Cmd::Crossfade`.
- Переключатель «Системная/Светлая/Тёмная» убран: в Авроре нет пользовательских
  тем, есть системная «Атмосфера». Читать её акцент/схему из Sailjail нельзя:
  dconf закрыт, а `BaseTask`/`Privileged` дают широкие права. Оформление пока
  тёмное; цвета сведены в `Theme`-палитру без выбора.
- Проверено на устройстве (RPM 1.1.9-42): профиль выглядит корректно, выбор
  «Оптимальное» даёт `quality: 1`, кроссфейд — `crossfade_secs: 6` в конфиге.

### Журнал (2026-11-27, эквалайзер)

- В профиле появилась секция «Эквалайзер»: переключатель, кнопка настройки и
  строка состояния с текущим пресетом.
- Полноэкранная панель: 19 пресетов (`eq::PRESETS`) горизонтальной лентой,
  10 вертикальных полос ±12 дБ с подписями 60…16K, `EqSlider` с тапом/драгом.
  Ручная правка полосы сбрасывает пресет на «Свою настройку».
- Значения пишутся в `config.json` (`eq_on`, `eq_preset`, `eq_gains`,
  `eq_preamp`) и сразу применяются через `player.eq.set`; при старте
  настройки действуют до входа.
- Проверено на устройстве (RPM 1.1.9-43): EQ включился, пресет
  «Классическая музыка» сохранил гейны, правка первой полосы до +8.5 дБ
  сбросила пресет на «Свою настройку».

### Фаза 2 — MVP (4–6 недель)

- Перенос `android/ui` + обвязки (`lib.rs`, `pages/profile/now/mood/home/download/blob`).
- Вход по device-code (код + `open_url`), выход, восстановление сессии.
  ✅ Вход, выход и сохранение токена проверены на устройстве; продление токена
  по `refresh_token` и восстановление после истечения — вместе с реальным
  плеером.
- Главная (лендинг), поиск, коллекция (плейлисты/альбомы/артисты), страница плейлиста.
  ✅ «Моя волна» играет с главной; главная показывает серверный лендинг;
  поиск и коллекция (плейлисты, «Мне нравится», альбомы, детали) готовы.
  Страницы артистов — следующие.
- Плеер: очередь, play/pause/next/prev, громкость, seek, лайки, shuffle/repeat.
- Полный экран плеера, текст песни, таймер сна.
- MPRIS + фокус аудио + keepalive (по результатам 0.7/0.8).
- Скачивание треков в `~/Music` (через `save.rs` + свой `download.rs`).
- Базовые настройки: качество, громкость, режим («Плавный»/«Лёгкий»), эквалайзер.
  ✅ Качество, кроссфейд и эквалайзер готовы. Пользовательских тем в Авроре
  нет: оформление тёмное, системная «Атмосфера» требует доступа к dconf вне
  песочницы.

**DoD:** ежедневный сценарий «войти → найти → слушать → управлять с локскрина» работает
на эмуляторе; регрессионный чек-лист из ~25 пунктов; `cargo test --release` проходит.

### Фаза 3 — Паритет с Android (4–6 недель)

- «Моя волна»: сессии ротора, настройки волны, фоновый градиент/анимация (без GL).
- Профиль: подписка, плейлисты пользователя, обложки, участники записи, история.
- Подкасты/книги, «Под занятие», закрепы, контекстные меню/шторки.
- Производительность: бюджеты кэшей, `Images::new(true)`, FPS на устройстве aarch64,
  старт < 2 c, память < 150 МБ.
- Обработка сети/офлайна, повторы запросов, `ynison`.
- Локализация/шрифты: проверка первого запуска без сети и с пустым кэшем.

**DoD:** функциональность соответствует Android-сборке на том же коммите (список
расхождений задокументирован).

### Фаза 4 — Релиз и эксплуатация (2–4 недели)

- Проверка на устройстве aarch64 (не только эмулятор): FPS, батарея, фон, BT-наушники.
- Иконки/сплэш, ориентация `Portrait`, `manifest.json` (`minOSVersion` по target SDK).
- Подпись и канал распространения (сайдлоад; RuStore — отдельная оценка: требует armv7hl
  и aarch64 и может не пропустить неофициальный клиент).
- Релизный процесс форка: теги `aurora-v<версия>`, артефакты RPM, changelog.
- Документация: установка, разрешения, известные ограничения (без QML-обложки, без
  выбора обложки из галереи, без автозапуска/трея).

**DoD:** публичный релиз форка с подписанными RPM и исходниками.

---

## 4. Апстрим (неблокирующий трек)

### Принципы

- Все действия по апстриму — **после** рабочего spike/MVP и параллельно разработке.
- В апстрим уходит только то, что маленькое, проверяемое и полезное без Авроры.
- Отказ апстрима = продолжение форка (модель macOS-порта `rnikitin/yamusic-rs`).

### Последовательность

1. **Issue-предложение** (на русском) с видео/скриншотами, списком изменений,
   предложением со-мейнтенанса и вопросом «в дерево или отдельным форком?».
   Приложить ссылку на этот план и на ветку форка.
2. **PR-1 (маленький):** `aurora/`-скелет + job `cargo check/clippy` на Ubuntu.
   Не трогает общий код и релизы. Цель — зафиксировать место порта в дереве.
3. **PR-2 (мобильный UI):** либо `aurora/ui` копией `android/ui`, либо общий `mobile/`
   (обсудить отдельно — рискованнее для Android).
4. **PR-3+ (интеграции):** MPRIS, `libaudioresource`, `libkeepalive`, Pulse-бэкенд,
   документация. Каждый небольшой, с тестами.
5. **Параллельные PR в сторонние проекты:**
   - `lmaxyz/winit` → `rust-windowing/winit`: Maliit IME и `qt_surface_extension`
     (опциональные фичи); `wl_shell` — низкая вероятность, пробовать только после (1)/(2).
   - `lmaxyz/glutin` → `rust-windowing/glutin`: EGL-фикс для Hybris/Android-драйверов
     на Wayland (нужен только для GL-рендера).
   - `auroraos-rs/maliit`: стабилизация и документация крейта.

### Ограничения для апстрима

- В публичный CI апстрима — только компиляция `aurora/`; упаковка/подпись/валидатор —
  self-hosted runner или ручная сборка (SDK нельзя перераспределять).
- Релизные артефакты Авроры не включать в воспроизводимые релизы апстрима до отдельной
  договорённости (git-зависимость `winit`, подпись, PSDK).
- Не предлагать изменения корневого `Cargo.toml`/lock.

### Форк как постоянная модель

- Ветка `aurora` (разработка) + регулярный ребейз на `upstream/main`.
- Локальные патчи общего кода минимизировать и фиксировать в `AURORA_FORK.md`
  (что и зачем отличается от апстрима).
- Еженедельный синк; конфликты в `android/ui` — ручной перенос в `aurora/ui`.
- Теги/релизы форка: `aurora-v<версия>`, подпись своими сертификатами, публичные исходники.

---

## 5. Риски и меры

| Риск | Вероятность | Влияние | Мера |
|---|---|---|---|
| Эмулятор не стартует (kvm/render/EGL) | Снят для обычного запуска | Блокировал spike | `sfdk emulator start` без `--headless` работает; headless (`egl-headless`) оставлен отдельной задачей |
| Форк `winit` отстаёт/несовместим с Slint 1.18 | Средняя | Высокое | pin rev, ребейз 0.30.12→0.30.13, тест `wayland-info` + hello |
| Maliit не поднимается / ломает layout | Средняя | Высокое | тест в фазе 0, resize-логика из форка |
| ALSA не играет в Sailjail | Снят | Высокое | в образе нет `libasound_module_pcm_pulse.so`; `aurora/src/output.rs` говорит с PulseAudio через `libpulse-simple`, общий `player.rs` не менялся |
| Нет управления на локскрине/фокусе | Снят | Среднее | MPRIS проверен на эмуляторе; `libaudioresource` (пауза на звонок) и `libkeepalive` (экран) проверены на устройстве |
| `xdg-dbus-proxy` рвёт zbus | Уже случилось | Блокировал MPRIS | zbus пайплайнит `NEGOTIATE_UNIX_FD`+`BEGIN`; включаем `FLATPAK_ID`, чтобы он отправлял команды по одной. Проверено на эмуляторе |
| cross-сборка aarch64 | Снят | Высокое | build-target Platform SDK вместо runtime-target; sysroot и корень репозитория монтируются в контейнер; `alsa.pc`-шим и `--allow-shlib-undefined` |
| Производительность software-рендера на ARM | Средняя | Среднее | «Лёгкий» режим, бюджеты кэшей, `skia-software`/`skia-opengl` запасом |
| DPI/масштаб | Снят | Среднее | Панель 720×1600 и эмулятор, и TrustPhone отдают Wayland scale 1, хотя рисуют в 2x. Теперь `SLINT_SCALE_FACTOR=2` для обоих, верхний отступ статус-бара 44/scale = 22 логических. Проверено на TrustPhone T1: интерфейс совпадает с эмуляторным. |
| Несовместимый rpmbuild/подпись | Уже случилось | Блокирует установку | PSDK rpmbuild + `rpmsign-external` с gost-движком; `rpm-validator` проходит |
| `open_url` не работает в Sailjail | Снят (нужна проверка на устройстве) | Низкое | интент `OpenURI` через RuntimeManager; резервные `xdg-open`/`gio` блокированы `--private-bin`, в эмуляторе нет браузера |
| Дрейф UI относительно Android | Высокая | Среднее | общий `mobile/` (если примут) или регулярный перенос |
| Апстрим откажет | Средняя | Низкое (по дизайну) | форк продолжается, общие PR отдельно |
| RuStore/бренд Яндекса | Средняя | Среднее | сайдлоад, дисклеймер, отдельная оценка публикации |

---

## 6. Что проверять при ревью этапов

- `cargo clippy --release --all-targets -- -D warnings` и `cargo test --release`
  для общего кода (без изменений) и для `aurora/`.
- Компиляция Windows/Linux/Android-сборок не затронута: в общем коде только
  вынесена `output::open_default()` и `NO_OUTPUT`; корневые `Cargo.toml`/lock
  не менялись, `cargo check --all-targets` в корне проходит.
- `rpm-validator -p regular` без ошибок; предупреждения разобраны.
- Установка/удаление RPM, права 0600 у `config.json`, отсутствие записи вне песочницы.
- Чек-лист UX: вход, выход, поиск, плейлисты, очередь, лайки, текст песни, локскрин,
  звонок во время игры, погасший экран, BT-наушники, поворот, клавиатура, офлайн.

---

## 7. Первые действия

1. ✅ Разобраться с запуском эмулятора (`kvm`/`render`/EGL) или подключить устройство.
   Обычный `sfdk emulator start` работает; headless — отдельная задача.
2. ✅ `wayland-info` на устройстве: `wl_shell` есть, `xdg_wm_base` нет,
   `wl_seat` v4 с touch, `zwp_text_input_manager_v2`, output 720×1600.
3. ✅ Скелет `aurora/`: `Cargo.toml` + pin `winit` rev + `renderer-software` + hello-окно.
4. ✅ Maliit (клавиатура и resize), звук через `libpulse-simple`, MPRIS,
   audioresource/keepalive, интент `OpenURI` — проверены на эмуляторе,
   кроме поведения звонка/экрана и открытия ссылки (нужно устройство).
5. ✅ Ветка `aurora` и `AURORA_FORK.md`; план — в этот файл.
