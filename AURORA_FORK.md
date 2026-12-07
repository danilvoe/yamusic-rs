# AURORA_FORK: что и зачем отличается от апстрима

Ветка `aurora` — постоянный форк `SpolzerMod/yamusic-rs` для ОС Аврора.
Решение принято: проект живёт форком и в общую кодовую базу не сливается;
апстрим — источник ванильного кода и исправлений, а не целевое дерево.

## Правила

- **Правки общего `src/` нежелательны и это главное ограничение.** Сначала
  решение ищется в `aurora/` (свой модуль, адаптер, `#[path]`-обёртка); правка
  корневого кода — только если иначе нельзя и изменение полезно всем платформам.
  Такая правка минимальна, проверяется корневой сборкой и фиксируется здесь.
- Корневой `Cargo.toml`/`Cargo.lock` не меняются. `aurora/` — отдельное рабочее
  пространство со своим lock, как `android/`.
- Общее ядро `yamusic-core` (`crates/core`: `api`, `player`, `audio`, `data`,
  `config`) подключается path-зависимостью. Десктопные `src/gui`,
  `src/platform/{discord,tray,smtc,update}.rs` в сборку Авроры не входят.
  `src/platform/mpris.rs` подключается как платформенный адаптер.
- Локальные отличия держим в `aurora/src`: `sys.rs`, `secret.rs`, `output.rs`,
  `media.rs`. Их API совпадает с Android/десктопом; в общем коде только вынесена
  точка входа аудиовыхода (`output::open_default`) и параметризован DesktopEntry
  MPRIS, чтобы не дублировать плеер и сервер.
- Если апстрим реализовал функционал, который мы сделали раньше, — переходим
  на ванильную реализацию, локальный дубль удаляем (правило 16 в `AGENTS.md`).
- Форк `winit` (`lmaxyz/winit`, ветка `aurora`, ревизия
  `897ac8db579a7df425baaffd185267744b397293`, 0.30.12) лежит в
  `aurora/vendor/winit` с двумя правками под Аврору (см. «Патчи winit»).
  Копия в репозитории нужна потому, что `cross` собирает git-зависимости из
  своего кэша и не видит правку checkout'а. Обновление — только вместе с
  прогоном на эмуляторе/устройстве.
- Релизы форка: теги `aurora-v<версия>`, подписанные RPM, исходники.

## Локальные модули

| Модуль | Почему свой |
|---|---|
| `sys.rs` | Нет JNI/Windows API: XDG-пути, `xdg-open`, hostname, общий экземпляр, `libappdir`/D-Bus на следующих этапах |
| `secret.rs` | Sailjail уже изолирует `config.json`; `seal()` возвращает `None`, токен лежит в файле с правами 0600 |
| `output.rs` | В образе нет `libasound_module_pcm_pulse.so`, поэтому вместо cpal/ALSA — `libpulse-simple` через dlopen; `player.rs` видит тот же `Output` |
| `media.rs` | Вместо Android MediaService: запускает общий `src/platform/mpris.rs`, `libaudioresource`, `libkeepalive-glib` |
| `ui/` | Мобильный UI на базе `android/ui`; перенос — фаза 2 |

## Реестр отличий

Заполняется и пересматривается на каждом синке с `upstream/main`. Статусы:

- `нет` — в апстриме этого функционала нет;
- `появилось — перейти` — апстрим догнал, локальную реализацию нужно заменить;
- `заменено` — локальная реализация удалена, используется ванильная;
- `оставляем: причина` — отличие сохраняется осознанно, причина записана;
- `платформенное` — аналога в апстриме нет и не ожидается (Аврора, Wayland,
  Sailjail, RPM).

| Что | Где | Зачем | Статус в `upstream/main` |
|---|---|---|---|
| `Buf::local` | `crates/core/src/audio/stream.rs` | чтение локального файла для офлайн-плеера | `нет` |
| `set_local_track` | `crates/core/src/player/mod.rs` | локальный источник в `load_track` | `нет` |
| `audio::output::Transport` + `set_default_output` | `crates/core/src/audio/output.rs` | выбор аудиовыхода платформой | `нет` |
| Фича `cpal` в ядре | `crates/core/Cargo.toml` | без неё в сборку Авроры не тянется ALSA | `нет` |
| MPRIS DesktopEntry | `src/platform/mpris.rs` | имя MPRIS-сервиса для Авроры | `нет` |
| `yamusic-core` path-зависимость | `aurora/Cargo.toml` | ванильное ядро 1.2.0 вместо `#[path]` | `нет (архитектура форка)` |
| «Моя полка» (вкладка) | `aurora/src/nonmusic.rs` | данные полки и разбиение на разделы | `заменено`: берём ванильный `Api::bookshelf` (1.1.11); свои ленты книг/подкастов остаются — мобильного UI в апстриме нет |
| Автоповтор входа после сетевой ошибки | `aurora/src/netretry.rs` | повтор упавших экранов и получения кода входа | `оставляем: причина`: ванильный повтор в `player.rs` работает только при готовом `api`, а код устройства наш слой получает заново |
| «Движение волны» | `aurora/src/blob.rs`, `mood.rs`, `ui/app.slint` | градиенты без GL | `оставляем: причина`: шейдер апстрима требует GL/wgpu, на Авроре контекст занят Skia |
| `sys.rs` | `aurora/src` | XDG-пути, интенты, масштаб | `платформенное` |
| `secret.rs` | `aurora/src` | токены файлами 0600 | `платформенное` |
| `output.rs` | `aurora/src` | PulseAudio через `libpulse-simple` | `платформенное` |
| `media.rs` | `aurora/src` | MPRIS, audioresource, keepalive | `платформенное` |
| `session.rs` | `aurora/src` | продление токена и возврат на вход | `платформенное` |
| `clipboard.rs` | `aurora/src` | `wl_data_device` вместо arboard | `платформенное` |
| `ui/` | `aurora/ui` | мобильный UI на Slint | `аналога нет` |
| Патчи winit | `aurora/vendor/winit` | портрет и transform | `аналога нет (форк)` |
| RPM-упаковка | `aurora/rpm` | APM, подпись | `платформенное` |
| Корневой `/manifest.json` не упаковывается | `aurora/rpm/*.spec` | валидатор 5.1 не разрешает этот путь, APM отклоняет пакет | `платформенное` |
| Сборка armv7hl | `aurora/Dockerfile.armv7hl`, `Cross.toml`, `.cargo/config.toml` | 32-битные устройства Авроры | `платформенное` |

Если статус меняется на `появилось — перейти`, действует правило 16 из
`AGENTS.md`: сначала сравнение, затем переход на ванильный код и удаление
дубля. `заменено` и устаревшие строки удаляются из таблицы при синке.

### Сверка с `upstream/main` (2026-12-01)

- База форка — `bb98fa9` (1.1.9). `upstream/main` — `37a8026` (1.1.11): на
  момент сверки форк отставал на 60 коммитов, в общем `src/` у апстрима было
  +5269/−423 строки, новые модули `decode.rs`, `i18n.rs`, `vibe.rs`,
  `thumbbar.rs`, `src/gui/*`. После merge `35eb89b` отставание — 0 коммитов.
- Четыре локальные правки общего кода в апстриме по-прежнему отсутствуют
  (строки `нет` выше).
- Merge 1.1.11 выполнен в worktree `merge-upstream-1.1.11`: конфликты только
  в `src/output.rs` и `src/player.rs`, четыре локальные правки сохранены,
  `decode.rs` подключён, Slint/skia/symphonia обновлены.
- Из новых модулей апстрима порт использует только `decode` (его требует общий
  `player.rs`). `vibe`, `i18n`, `thumbbar`, `yandex_id` и `src/gui/*` — код
  десктопного UI, в сборку Авроры не входят.
- «Моя полка» переведена на ванильный `Api::bookshelf`; автоповтор входа
  оставлен — ванильный покрывает только случай, когда `api` уже создан.
- Новые цели карточек `shelf`, `new-episodes`, `nm-category:` из
  `landing::web_target` обработаны в `aurora/`: полка открывается внутри,
  остальные две пока уходят в браузер.
- Что осталось до релиза — `AURORA_PLAN.md`, раздел «Merge 1.1.11: что
  осталось»; ход работ — `AURORA_HISTORY.md`.

### Сверка с `upstream/main` (2026-12-07, 1.2.0)

- `upstream/main` — `7e7550d` (`v1.2.0`). Апстрим перестроил код в крейт
  `yamusic-core` (`crates/core`) и слой `src/platform`; в общем ядре больше нет
  Slint и привязки к ОС. Локальный `main` переведён на тег fast-forward.
- Порт переведён с 21 `#[path]` на path-зависимость `yamusic-core`: экраны
  получают прежние пути через реэкспорты в `aurora/src/lib.rs`.
- Патчи ядра из реестра выше перенесены в новые файлы. Звуковой выход теперь
  платформенный `Transport`, cpal включается фичей `cpal` и на Авроре выключен;
  иначе в бинарник тянулся ALSA и валидатор запрещал `libasound.so.2`.
- `save_track`/`saved_already` получили `Naming` и `vendor`; офлайн-кэш Авроры
  хранит файлы в «Исполнитель/Альбом» и ведёт `offline/index.json` (id → путь).
- В мобильный UI перенесены: длина кроссфейда 1–10 с, ±15/30 с для подкастов,
  обновление истории после прослушивания, переход к исполнителю с волны,
  «Тайник» и «Моя волна на двоих».
- Не переносим: классическую тему, Discord и оконные фиксы десктопа. Выделение
  текста через vendored Slint и загрузка своих треков остаются в плане.
- Ход работ и проверки — `AURORA_HISTORY.md`; остаток — `AURORA_PLAN.md`.

## Статус

- [x] Ветка `aurora`, этот документ.
- [x] Эмулятор AuroraOS-5.2.0.180 запускается. `sfdk emulator start
  --headless` падает на `egl: not available`; обычный `sfdk emulator start`
  работает (на хосте есть `DISPLAY`), SSH/QMP доступны через `audb`.
- [x] Wayland-глобалы зафиксированы: `wl_shell` v1 есть, `xdg_wm_base` нет,
  `wl_seat` v4 (pointer/keyboard/touch), `zwp_text_input_manager_v2` (v3 нет),
  `qt_surface_extension`, output 720×1600 scale 1 (EGLFS scale 2).
- [x] Скелет `aurora/`: Cargo.toml + pin winit + renderer-software, `sys`,
  `secret`, `output`, `media`, окно/навигация/мини-плеер, RPM-упаковка.
- [x] Maliit: `TextInput` на странице поиска получает фокус, клавиатура
  появляется, окно перестраивается (1600 → 1129 px).
- [x] RPM собирается, подписывается `regular`-ключом, проходит
  `rpm-validator -p regular`, ставится и запускается на эмуляторе.
- [x] Звук (0.6): `libpulse-simple` через dlopen, тестовый тон 440 Гц играет,
  поток виден в `pactl list sink-inputs`.
- [x] MPRIS (0.8): `org.mpris.MediaPlayer2.yamusicrs`, свойства и методы
  проверены `dbus-send` на эмуляторе.
- [x] audioresource/keepalive (0.7): библиотеки загружаются и
  инициализируются; звонок и гашение экрана проверяются на устройстве.
- [x] Реальное устройство TrustPhone T1 (Aurora 5.2.2.110, aarch64): RPM
  1.1.9-10 ставится через APM и открывается на весь экран в портрете. Проверено
  скриншотом lipstick. Причины «не запускается» и исправления — в журнале
  `AURORA_HISTORY.md` (Wayland app_id, первый redraw, orientation/transform).
- [x] `open_url`: интент `OpenURI` через RuntimeManager; на устройстве
  открывает браузер по умолчанию (0.9).
- [x] Перенос `android/ui` и рабочий MVP (фаза 2).

### Патчи winit

Обе правки — в `vendor/winit/src/platform_impl/linux/wayland/window/state.rs`,
обе проявляются только на реальном устройстве (на эмуляторе output transform
равен `Normal`):

- `set_content_orientation_mask(Orientation::PortraitOrientation)` вместо
  `LandscapeOrientation`. Иначе портретный UI показывается боком, сколько бы
  ни стояло `Orientation=Portrait` в `.desktop`.
- `set_buffer_transform(Transform::Normal)` вместо `self.transform`. Аврора
  отдаёт выход с transform=1: панель физически landscape, но экран портретный.
  Slint рисует буфер в логических координатах окна (720×1600), и если объявить
  буфер повёрнутым, композитор крутит уже готовый UI.

Отдельно, не в winit: первый `show()` на устройстве иногда не доходит до
композитора, и висит splash. В `aurora/src/lib.rs` первые 9 секунд
запрашивается `request_redraw()` из таймера обновления UI.

### Запуск с лончера: Skia/glutin вместо software

На Aurora 5.2.2 с `renderer-software` запуск с иконки давал splash → живую
обложку и `State: Inactive`, повторный тап — чёрный экран. То же
воспроизводилось минимальным Slint/winit-приложением, а Qt-приложения
открывались: проблема в оконной интеграции software-пути с wl_shell.

Рабочее решение — как в официальном шаблоне: `renderer-skia` + форк
`glutin` (`lmaxyz/glutin`, ветка `aurora_device_fix`). На устройстве
проверены холодный запуск с иконки, сворачивание и повторное открытие из
обложки — везде `Active` и полный UI.

Особенности сборки Skia (`aurora/Dockerfile.aarch64`, `Cross.toml`):

- образ `ubuntu:22.04`: glibc 2.35 уже без `__libc_csu_init`, поэтому
  crt-объекты сходятся с libc из sysroot Авроры при `--sysroot`;
- кросс-GCC 12 (libstdc++ 6.0.30, как на устройстве) и clang/ninja/python3;
- в vendored `vendor/skia-safe` отключён `pdf`: на m153 он не собирался
  clang'ом с libstdc++ (`std::views::reverse` в `SkPDFTag.cpp`), для m157
  конфигурация сохранена — PDF приложению не нужен, а проверять лишний путь
  сборки на устройстве нечем;
- Skia собирается со встроенной freetype (`embed-freetype`): иначе бинарник
  требует `libfreetype.so.6`, которой нет в allowed-списке валидатора
  Авроры;
- кросс-сборка идёт в отдельный `target-cross-<arch>`: нативные host-артефакты
  с glibc 2.39 нельзя переиспользовать в контейнере со старой glibc;
- `renderer-software` остался фичей `software` для CI и быстрых проверок на
  хосте; на устройстве по умолчанию `skia`.
- clang 14 из образа не разбирает function-level `target("arch=…+crc")`,
  которым zlib в Skia m157 включает ARM CRC, и падает на интринсике `crc32`.
  `build.sh` передаёт `SKIA_GN_ARGS='extra_cflags_c=["-UCRC32_ARMV8_CRC32"]'`
  (`Cross.toml` пропускает переменную в контейнер): ARM CRC-оптимизация zlib
  отключена, на скорость приложения это не влияет;
- `build.sh` глушит хостовые rpm-макросы, которые подмешиваются к PSDK для
  armv7hl: `__spec_install_custom_pre`, `__spec_check_custom_pre`,
  `__os_install_post` (иначе берётся отсутствующий `brp-alt`) и `vendor`
  (валидатор Авроры запрещает задавать Vendor);
- в `aurora/Cargo.lock` `bindgen 0.73.2` (его требует `skia-bindings` 0.157)
  сведён на `syn 2`: у пакета требование `>=2,<4`, cargo выбирал `syn 3`, а
  `prettyplease` внутри собран с `syn 2`, и сборка падала на несовпадении
  типов. Ручная правка lock переживает `cargo build`, но не `cargo update`:
  после обновления зависимостей пин нужно проверить.

### Сборка под armv7hl

32-битные устройства Авроры (ядро aarch64, userspace armv7hl) собираются тем же
`cross`:

- `aurora/Dockerfile.armv7hl` — Ubuntu 22.04 с multiarch `armhf`, кросс-GCC 12
  (`libstdc++ 6.0.30`, как в sysroot и на устройстве), clang/ninja и заголовки
  freetype/fontconfig/dbus/gbm/xkbcommon. Симлинк
  `/usr/armv7-linux-gnueabihf` → `/usr/arm-linux-gnueabihf` закрывает
  несовпадение триплета, из которого `skia-bindings` строит `-I`-пути;
- `Cross.toml` — блок `armv7-unknown-linux-gnueabihf` с тем же пробросом
  sysroot и корня репозитория, что у aarch64;
- `.cargo/config.toml` — линкер `arm-linux-gnueabihf-gcc-12`; NEON намеренно не
  включается (базовый armhf), Skia m153 умеет скалярный путь;
- sysroot — `AuroraOS-*-base-armv7hl.default` из Platform SDK;
- в spec `Requires: libpulse-simple.so.0` задаётся через `%ifarch`: на 32 битах
  у зависимости нет суффикса `(64bit)`.

Проверено: RPM 1.1.9-82 ставится на Aurora 5.1.6.110 (armv7hl) и запускается.

### Упаковка и корневой манифест

`/manifest.json` в корне пакета понимает валидатор Aurora 5.2, но не 5.1: в
конфигурации 5.1 разрешены только `/usr/bin/*` и штатные каталоги
desktop/icons, и APM отвечает `BadPackage: Failed to install package`.
Отсутствие манифеста документацией допускается, поэтому spec его не
устанавливает — один RPM ставится и на 5.1, и на 5.2. Цена: APM не проверяет
`minOSVersion`.

Подпись `rpmsign-external` — внешняя PKCS#7 в конце файла. Поэтому `rpm
--checksig` на хосте и на устройстве показывает `MD5 digest: BAD` и BAD для
payload-digest; это нормально для данного формата, авторитетны
`rpmsign-external` и `rpm-validator`.

### Звонок и audioresource

`libaudioresource` (обёртка над `libresource-glib`) сообщает о звонке через
advice. На Aurora 5.2.2 после разговора финальный advice «можно играть»
приходит не всегда, и трек оставался на паузе. Пока ресурс забран, `media.rs`
раз в ~2,4 с делает `release` + `acquire`: libresource переоценивает
состояние, приходит advice «получен», и воспроизведение продолжается.
Проверено на устройстве на реальном звонке (тест MP3: пауза во время
разговора, возобновление после).

Отдельная ловушка: при смене трека `Shared.playing` на мгновение становится
`false`. Если в этот момент сразу вызвать `audioresource_release`, а затем
`acquire`, система может ответить `available=false`, и новый трек встанет на
паузу через несколько секунд. Поэтому `media.rs` держит ресурс, пока выбран
трек (включая паузу), и отпускает его только через 3 секунды после исчезновения
трека. `libkeepalive` при этом включается только на время реального
воспроизведения. Так не ломаются ни старт волны, ни возобновление с паузы.

### Масштаб интерфейса

Панель TrustPhone T1 — 720×1600, но Wayland output сообщает scale 1; эмулятор
рисовал в 2x через `QT_QPA_EGLFS_SCALE`. Из-за этого на телефоне интерфейс был
вдвое мельче эмуляторного. `aurora/src/sys.rs` теперь выставляет
`SLINT_SCALE_FACTOR=2` и на aarch64 (переменная окружения может
переопределить), а `lib.rs` считает верхний отступ статус-бара как
`44 / scale`, то есть 22 логических пикселя. Лог `aurora: окно … scale=2`
подтверждает режим. На другой панели с настоящим scale 2 поправка не нужна —
её можно отключить той же переменной.

### Оформление и атмосфера

В Авроре нет пользовательских тем «светлая/тёмная»: приложение следует
системной «Атмосфере» (ambience), у которой есть акцент `highlightColor` и
цветовая схема. Текущая атмосфера хранится в dconf
(`desktop/jolla/theme/color/*`, `active_ambience`), но Sailjail запускает
приложение с `--private-bin` и закрытым `~/.config/dconf`. Разрешения
`BaseTask`/`Privileged` открывают dconf, но дают широкий доступ к системным
данным, поэтому пока оформление приложения тёмное, а цвета сведены в
`Theme`-палитру. `com.jolla.ambienced` доступен только с разрешением
`Ambience` и умеет менять атмосферу, но не отдаёт текущие цвета.

### Особенности эмулятора

- `audb app launch` может вернуть `Timeout was reached`, пока на экране висит
  системный диалог разрешений. Нужно нажать «Разрешить» (координаты 264,500 в
  QMP 360×800), после чего приложение запускается под `firejail`.
- `xdg-dbus-proxy` из firejail 0.9.72 не выдерживает пайплайн zbus
  (`NEGOTIATE_UNIX_FD` + `BEGIN` + Hello) и рвёт соединение с
  `failed to read from socket`. Поэтому `sys::init` выставляет `FLATPAK_ID`:
  zbus уходит в ветку для flatpak и отправляет команды по одной. Проверено
  отдельным клиентом: без флага — BrokenPipe, с флагом — 17 имён в ListNames.
- MPRIS и другие D-Bus-сервисы приложения поднимаются только после того, как
  пользователь разрешил `Audio` в первом диалоге. До этого `Audio.permission`
  не подключён и `org.mpris.*` на шине нет.
- Хостовый `rpmbuild` ALT (4.0.4) пишет пакет, который rpm 4.16 из PSDK и
  устройство не читают. `build.sh` собирает `rpmbuild` из Platform SDK с
  `LD_LIBRARY_PATH`, где сначала идут системные библиотеки.
- В песочнице приложения нет `/etc/hostname`, DMI и `/proc/sys/kernel/hostname`.
  Поэтому `SLINT_SCALE_FACTOR=2` включается для x86_64-сборки (эмулятор);
  на целевом aarch64 остаётся scale от композитора. Это временная эвристика,
  отмечена в README и плане.
- aarch64 собирается через `cross` против build-target из Platform SDK, а не
  против runtime-target из `~/AuroraOS/mersdk`: в последнем нет `crt1.o` и
  `libc_nonshared.a`. В контейнер монтируются sysroot и корень репозитория;
  `.cross/<arch>/pkgconfig/alsa.pc` закрывает отсутствие ALSA-dev в sysroot.
  Бинарник требует glibc ≤ 2.35, на устройстве 2.38.
