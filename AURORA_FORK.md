# AURORA_FORK: что и зачем отличается от апстрима

Ветка `aurora` — порт `SpolzerMod/yamusic-rs` на ОС Аврора. Работа над портом
идёт независимо от апстрима: отказ мейнтейнера не меняет архитектуру и сроки.

## Правила

- Корневой `Cargo.toml`/`Cargo.lock` не меняются. `aurora/` — отдельное рабочее
  пространство со своим lock, как `android/`.
- Общий код (`api`, `player`, `stream`, `client`, `ynison`, `assets`, …)
  подключается через `#[path = "../../src/…"]`. Десктопный `gui.rs`, `discord.rs`,
  `tray.rs`, `smtc.rs` в сборку Авроры не входят.
- Локальные отличия держим в `aurora/src`: `sys.rs`, `secret.rs`, `output.rs`,
  `media.rs`. Их API совпадает с Android/десктопом; в общем коде только вынесена
  точка входа аудиовыхода (`output::open_default`) и параметризован DesktopEntry
  MPRIS, чтобы не дублировать плеер и сервер.
- Форк `winit` (`lmaxyz/winit`, ветка `aurora`) зафиксирован по ревизии
  `897ac8db579a7df425baaffd185267744b397293` (0.30.12). Обновление — только
  вместе с прогоном на эмуляторе/устройстве.
- Релизы форка: теги `aurora-v<версия>`, подписанные RPM, исходники.

## Локальные модули

| Модуль | Почему свой |
|---|---|
| `sys.rs` | Нет JNI/Windows API: XDG-пути, `xdg-open`, hostname, общий экземпляр, `libappdir`/D-Bus на следующих этапах |
| `secret.rs` | Sailjail уже изолирует `config.json`; `seal()` возвращает `None`, токен лежит в файле с правами 0600 |
| `output.rs` | В образе нет `libasound_module_pcm_pulse.so`, поэтому вместо cpal/ALSA — `libpulse-simple` через dlopen; `player.rs` видит тот же `Output` |
| `media.rs` | Вместо Android MediaService: запускает общий `src/mpris.rs`, `libaudioresource`, `libkeepalive-glib` |
| `ui/` | Мобильный UI на базе `android/ui`; перенос — фаза 2 |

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
- [ ] `open_url`: интент `OpenURI` через RuntimeManager реализован, но в
  эмуляторе нет браузера/обработчика (`Operation failed`); резервные
  `xdg-open`/`gio` в Sailjail дают EACCES. Проверить на устройстве (0.9).
- [ ] Перенос `android/ui` и рабочий MVP (фаза 2).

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
