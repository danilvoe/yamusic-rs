# Яндекс Музыка RS для ОС Аврора

Порт мобильного клиента на ОС Аврора 5.x. Отдельный крейт `aurora/`, общий код
берётся из корневого `src/` через `#[path]`; корневые `Cargo.toml`/`Cargo.lock`
не меняются.

Текущее состояние — **ранний MVP (фаза 2)**: окно Slint через форк winit,
нижняя навигация, мини-плеер, пустые страницы, RPM-упаковка и CI-проверка.
Работают вход по коду устройства, сохранение токена и выход из аккаунта,
запуск «Моей волны» с реальным воспроизведением и мини-плеер с обложкой,
исполнителем и прогрессом. Звук, MPRIS, `libaudioresource` и `libkeepalive`
подключены. Полноэкранный плеер с перемоткой, лайком, повтором и
перемешиванием работает; главная показывает реальную ленту сервера; поиск и
коллекция (плейлисты, «Мне нравится», альбомы) с запуском треков готовы.
Страницы артистов, текст песни и настройки — следующие этапы. Собрано,
установлено и проверено на реальном устройстве (TrustPhone T1, Aurora
5.2.2.110).

## Требования

- Rust 1.92+ (проверено на 1.95).
- Aurora SDK: `~/AuroraOS` (target `AuroraOS-5.2.0.180`).
- Для aarch64: `cross` (`cargo install cross --locked`) и **build-target** из
  Platform SDK `~/AuroraPlatformSDK/targets/AuroraOS-*-base-aarch64.default`.
  Runtime-target из `~/AuroraOS/mersdk/targets` для линковки не годится: в нём
  нет `crt1.o` и `libc_nonshared.a`. `build.sh` берёт PSDK-таргет сам, если он
  есть; переопределяется через `AURORA_SYSROOT`.
- Для подписи/валидации: ключ и сертификат `regular_key.pem`/`regular_cert.pem`
  (по умолчанию в `~/AuroraProject`), `rpmsign-external` и `rpm-validator` из
  Platform SDK.
- Для установки в эмулятор: `audb` (`cargo install audb-client --version 0.4.2 --locked`).
- Docker для aarch64: `cross` собирает образ из `Dockerfile.aarch64`
  (Ubuntu 22.04, GCC 12, clang/ninja/python3) и собирает Skia из исходников.

## Сборка

```sh
# x86_64 для эмулятора: нативная сборка на x86_64-хосте (glibc 2.38 совпадает)
cd aurora
./build.sh x86_64

# aarch64 для устройства: cross + sysroot Aurora
./build.sh aarch64

# то же, но x86_64 тоже через cross
AURORA_CROSS=1 ./build.sh x86_64

# установить в запущенный эмулятор и запустить
AURORA_INSTALL=1 AURORA_RUN=1 ./build.sh x86_64
```

Артефакты:

- `aurora/bin/<arch>/yamusic-rs` — бинарник;
- `aurora/.rpmbuild/RPMS/<arch>/ru.lifeteo.yamusicrs-<версия>-1.<arch>.rpm`.

Без подписи RPM не установится на обычном устройстве. Подпись можно отключить
(`AURORA_SIGN=0`), если нужен только локальный `rpmbuild`.

`build.sh` использует `rpmbuild`, `rpmsign-external` и `rpm-validator` из
Platform SDK (`$PSDK_DIR`), а не хостовый `rpmbuild`: ALT-сборка 4.0.4 пишет
заголовок, который rpm 4.16 из PSDK и устройство не читают. Ключ и сертификат
по умолчанию — `~/AuroraProject/regular_key.pem` и `regular_cert.pem`,
переопределяются через `AURORA_KEY`/`AURORA_CERT`.

Для aarch64 первый прогон собирает Skia из исходников (~15–20 минут). Кросс-
артефакты кладутся в `target-cross-<arch>`, отдельно от нативных `target/`:
host-бинарники, собранные в контейнере со старой glibc, нельзя переиспользовать
на хосте и наоборот.

Рендерер на устройстве — `renderer-skia` (дефолтная фича `skia`). В CI и для
быстрых проверок на хосте используется программный рендерер:
`--no-default-features --features software` — Skia при этом не собирается.

`cross` монтирует в контейнер sysroot и корень репозитория (иначе не виден
общий `../src`). В sysroot Авроры нет `alsa.pc` и dev-симлинка `libasound.so`,
а cpal всегда ищет ALSA: `build.sh` создаёт `.cross/<arch>/pkgconfig/alsa.pc`
с `-l:libasound.so.2`. Звук на Авроре всё равно идёт через PulseAudio.

## Проверено на эмуляторе

- `sfdk emulator start` (обычный, не `--headless`) — AuroraOS-5.2.0.180 x86_64.
- Wayland: `wl_shell` v1, `xdg_wm_base` нет, `wl_seat` v4 (touch), Maliit через
  `zwp_text_input_manager_v2` + D-Bus.
- Скелет открывается во весь экран, нижняя навигация и мини-плеер работают.
- Поле поиска получает фокус, клавиатура Maliit появляется, окно
  перестраивается (1600 → 1129 px по высоте).
- Звук: кнопка «Проверить звук (2 с)» на странице профиля играет тон 440 Гц
  через `libpulse-simple`; поток «Яндекс Музыка RS» виден в
  `pactl list sink-inputs`.
- MPRIS: `org.mpris.MediaPlayer2.yamusic_rs` на сессионной шине отвечает на
  `dbus-send` (Identity, DesktopEntry, PlaybackStatus, Volume, PlayPause).
- aarch64: `./build.sh aarch64` собирает бинарник через cross, RPM подписан и
  проходит `rpm-validator`; требуется 2.35, на устройстве glibc 2.38.
- RPM подписан, `rpm-validator -p regular` проходит, пакет ставится через APM
  и запускается под `firejail`.

Первый запуск после установки показывает системный диалог разрешений
(Internet, Audio, Music, Pictures, UserDirs, уведомления). `audb app launch`
в это время может вернуть timeout — нажмите «Разрешить» и подождите.

## Проверено на устройстве

TrustPhone T1, Aurora 5.2.2.110 (Khabarovsk), aarch64, RPM 1.1.9-42:

- Установка через APM (`ru.omp.APM.Install`); файлы в
  `/opt/app/ru.lifeteo.yamusicrs/`.
- Приложение открывается на весь экран (720×1600, портрет), нижняя навигация
  и мини-плеер видны; статус-бар не перекрывает контент. Проверено скриншотом
  lipstick.
- Запуск с лончера работает после перехода на `renderer-skia` + форк
  `glutin`: холодный запуск с иконки в меню приложений, сворачивание свайпом и
  повторное открытие тапом по обложке дают `State: Active` и полный UI.
- Чтобы это заработало, понадобились: Wayland `app_id`
  (`slint::set_xdg_app_id`), `request_redraw()` первые секунды после старта,
  две правки форка winit — `PortraitOrientation` и
  `set_buffer_transform(Normal)` — и Skia вместо software-рендерера.
  Подробности — в `AURORA_FORK.md` и журнале `AURORA_PLAN.md`.
- Звук и сеть: кнопка «Проверить звонок (MP3)» скачивает 8,7 МБ по HTTPS и
  играет через `libpulse-simple`; rustls и декодирование MP3 в Sailjail
  работают.
- Звонок: `libaudioresource` забирает аудио — трек ставится на паузу, после
  звонка продолжается (`аудио-ресурс забран/получен` в журнале).
- `open_url`: кнопка «Открыть ya.ru/device» открывает браузер по умолчанию.
- Вход: приложение запрашивает `/device/code`, показывает код, ждёт
  подтверждения и сохраняет токен. Вход, выход и `/account/status` проверены
  на устройстве; keepalive при погашенном экране работает.
- «Моя волна»: карточка на главной запускает реальный поток (`Cmd::Wave` +
  `Cmd::Resume`), мини-плеер показывает трек, исполнителя, обложку и прогресс.
  Проверено на устройстве; MPRIS отдаёт метаданные трека.
- Полноэкранный плеер: тап по мини-плееру, крупная обложка, перемотка,
  play/pause, next/prev, лайк, повтор и перемешивание. Проверено на
  устройстве (RPM 1.1.9-34).
- Очередь: кнопка «Очередь» в плеере, список следующих треков с обложками,
  тап по строке переключает трек (`Cmd::Jump`). Проверено на устройстве
  (RPM 1.1.9-40): 19 треков, переход работает.
- Масштаб: панель 720×1600 отдаёт Wayland scale 1, поэтому принудительно
  включён `SLINT_SCALE_FACTOR=2`, как на эмуляторе; верхний отступ статус-бара
  пересчитывается в логические пиксели.
- Настройки звука: качество (высокое/оптимальное/экономичное) пишется в
  `api::QUALITY` и `config.json`, кроссфейд — 6 секунд через
  `Cmd::Crossfade`. Проверено на устройстве (RPM 1.1.9-42): выбор качества и
  переключатель кроссфейда сохраняются в конфиг.
- Поиск: запрос уходит в `/search`, результаты показываются с обложками,
  тап по строке играет трек (`Cmd::PlayList` + `Cmd::Resume`). Проверено на
  устройстве: поиск, Maliit и воспроизведение выбранного трека работают
  (`muse` → 20 треков).
- Коллекция: «Плейлисты» (созданные и понравившиеся), «Мне нравится» и
  «Альбомы»; открытие плейлиста/альбома, возврат назад и запуск трека.
  Проверено на устройстве (RPM 1.1.9-38): плейлист «Распознано» → «Bad Guy»,
  альбом «Tales From A Parallel Universe» → «Cluster Anthem», MPRIS Playing.
- Главная: плоская лента из `/landing/skeleton/main`, до 8 непустых блоков
  по 12 элементов. Карточка плейлиста/альбома/артиста запускает музыку,
  станция — seeded-волну, ссылка открывает браузер. Проверено на устройстве
  (RPM 1.1.9-41): «Больше открытий» → «Саундтреки» → «The Wolf», MPRIS Playing.

## Эмулятор

```sh
export PATH="$HOME/AuroraOS/bin:$PATH"
sfdk emulator start          # обычный запуск с окном
sfdk emulator status
sfdk emulator exec -- uname -a
```

`sfdk emulator start --headless` в этом окружении падает на `egl: not available`:
QEMU получает `-display egl-headless` без рабочего EGL. Для скелета используйте
обычный запуск (на хосте есть `DISPLAY`) или обёртку `audb`, которая заменяет
`egl-headless`/`gl=on` на программную поверхность и добавляет QMP.

Проверенные глобалы Wayland (AuroraOS-5.2.0.180, x86_64):

- `wl_shell` v1 — **есть**, `xdg_wm_base` — **нет**;
- `wl_seat` v4: pointer, keyboard, touch;
- `zwp_text_input_manager_v2` (v3 нет), отдельный Maliit через D-Bus;
- `qt_surface_extension`, `qt_windowmanager`, `zwlr_layer_shell_v1`;
- output 720×1600, scale 1 (Qt при этом сообщает EGLFS scale 2).

Поэтому нужен `lmaxyz/winit` с `wl_shell` и Maliit, а не стоковый winit.

## Структура

```
aurora/
  Cargo.toml/.cargo/config.toml/Cross.toml/build.rs
  build.sh
  src/
    lib.rs          #[path] на общий src/, запуск окна
    main.rs
    sys.rs          XDG-пути, open_url, hostname, память, FLATPAK_ID для zbus
    secret.rs       seal/open/forget = None → токен в config.json (0600)
    output.rs       PulseAudio напрямую через libpulse-simple (dlopen)
    media.rs        MPRIS, libaudioresource, libkeepalive-glib
  ui/app.slint      окно, навигация, мини-плеер, пустые страницы
  vendor/winit/     форк lmaxyz/winit + портрет/transform-патчи (см. AURORA_FORK)
  rpm/              spec, desktop, иконки 86/108/128/172, manifest.json
```

## Ограничения текущего этапа

- Страницы артистов, текст песни и таймер сна пока заглушки.
- Приложение остаётся тёмным: в Авроре нет пользовательских тем, есть системная
  «Атмосфера». Читать её акцент/схему из песочницы можно только с широкими
  разрешениями (`BaseTask`/`Privileged`) из-за dconf, поэтому следование
  атмосфере отложено.
- Главная не поддерживает цели `tag:`, `likes`, `history` и `concert:` —
  такие карточки логируются и ничего не делают. Лента грузится последовательно
  (скелет + до 8 блоков), поэтому на медленной сети первый экран ждёт.
- «Мне нравится» ограничено 300 треками, обложки грузятся для первых 60
  строк. Полная лента и ленивая подгрузка обложек — позже.
- Списки поиска и коллекции не виртуализированы: `Flickable` + `for` создаёт
  все строки сразу. Для поисковой выдачи и 300 лайков приемлемо, для больших
  страниц понадобится `ListView` или постраничная загрузка.
- «Проверить звонок (MP3)» остаётся отдельным тестом сети, MP3 и обработки
  звонка: он не связан с `Player` и не обновляет мини-плеер.
- Звук идёт не через ALSA/cpal, а через `libpulse-simple`: в образе Авроры нет
  `libasound_module_pcm_pulse.so`. Зависимость объявлена в spec явно, потому
  что dlopen не создаёт `DT_NEEDED`.
- `libaudioresource` и `libkeepalive-glib` подключены через dlopen. На
  эмуляторе они загружаются, но звонок и гашение экрана нужно проверить на
  устройстве; keepalive дополнительно крутит GLib-контекст в потоке media.
- MPRIS поднимается только после разрешения `Audio` в первом диалоге
  (до этого Sailjail не подключает `Audio.permission`).
- `sys::init` выставляет `FLATPAK_ID`: иначе zbus пайплайнит
  `NEGOTIATE_UNIX_FD` и `xdg-dbus-proxy` из firejail 0.9.72 рвёт соединение.
- Нет `libappdir` и D-Bus `DeviceInfo`: используются XDG-пути, а `hostname`
  в песочнице недоступен.
- `open_url` вызывает интент `OpenURI` через `ru.omp.RuntimeManager`
  (`requestData["uri"]`), как Aurora WebView. В эмуляторе нет браузера и
  обработчика `x-scheme-handler/https`, поэтому возвращается `Operation failed`
  и в лог пишется резервная попытка `xdg-open`/`gio` (в Sailjail — EACCES).
  На устройстве ссылку `ya.ru/device` должен открыть браузер по умолчанию.
- Кнопка «Проверить звонок (MP3)» скачивает SoundHelix Song 1 (CC BY 4.0)
  и повторяет его до 10 минут через `audioresource`: входящий звонок ставит
  трек на паузу, после звонка воспроизведение продолжается. Повторное
  нажатие останавливает тест. Так проверяются HTTPS/rustls, декодирование
  MP3 и обработка звонка. Если после разговора система не присылает
  финальный advice, приложение раз в ~2,4 с перезапрашивает аудиоресурс
  (`release`+`acquire`), и воспроизведение продолжается.
- По умолчанию — `renderer-skia`: без него окно не открывается с лончера.
  `renderer-software` остался фичей `software` для CI/хоста; в нём тени
  (`draw_box_shadow`) не рисуются.
- `libasound`/`libxkbcommon` исключены из `Requires` в spec: на устройстве они
  есть, но отсутствуют в allowed-списке валидатора.
- Масштаб: эмулятор отдаёт Wayland output со scale 1 при EGLFS scale 2, а
  файл `QT_QPA_EGLFS_SCALE` в песочницу не пробрасывается. Для x86_64-сборки
  (эмулятор) выставляется `SLINT_SCALE_FACTOR=2`; на aarch64 используется
  scale композитора. Реальное x86_64-устройство потребует калибровки.
- `Cargo.lock` в `aurora/` свой; `SLINT_SCALE_FACTOR` влияет только на запуск,
  не на сборку.

## Лицензии сторонних артефактов

- `lmaxyz/winit` — Apache-2.0/MIT, ревизия зафиксирована в
  `vendor/winit` (копия форка с двумя правками под Аврору).
- `maliit` (зависимость форка winit) — MIT/Apache-2.0.
- Шаблоны spec/desktop/иконок — Apache-2.0 (`auroraos-rs/slint-aurora-template`,
  `keygenqt/aurora-rs`).
- `lmaxyz/glutin` — Apache-2.0/MIT, ветка `aurora_device_fix`.
- `Skia` — BSD-3-Clause, `skia-safe`/`skia-bindings` — MIT.
- Тестовый трек SoundHelix Song 1 (`soundhelix.com`) — CC BY 4.0;
  используется только кнопкой «Проверить звонок (MP3)», в RPM не входит.
- Сам проект — GPL-3.0-only.
