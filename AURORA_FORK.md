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
  `media.rs`. Их API совпадает с Android/десктопом, чтобы не править общий код.
- Форк `winit` (`lmaxyz/winit`, ветка `aurora`) зафиксирован по ревизии
  `897ac8db579a7df425baaffd185267744b397293` (0.30.12). Обновление — только
  вместе с прогоном на эмуляторе/устройстве.
- Релизы форка: теги `aurora-v<версия>`, подписанные RPM, исходники.

## Локальные модули

| Модуль | Почему свой |
|---|---|
| `sys.rs` | Нет JNI/Windows API: XDG-пути, `xdg-open`, hostname, общий экземпляр, `libappdir`/D-Bus на следующих этапах |
| `secret.rs` | Sailjail уже изолирует `config.json`; `seal()` возвращает `None`, токен лежит в файле с правами 0600 |
| `output.rs` | Сначала общий cpal/ALSA→Pulse; при проблемах в песочнице заменяется на `libpulse` без правок `player.rs` |
| `media.rs` | Вместо Android MediaService: MPRIS, `libaudioresource`, `libkeepalive` (этапы 0.7–0.8) |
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
- [ ] Звук на эмуляторе (0.6).
- [ ] MPRIS/audioresource/keepalive (0.7–0.8).
- [ ] `open_url`: `xdg-open`/`gio` вызываются, но Sailjail запускает приложение
  с `--private-bin`, внешние процессы не стартуют; в образе эмулятора ещё и
  нет браузера/обработчика https. Нужен D-Bus-вызов браузера (0.9).
- [ ] Перенос `android/ui` и рабочий MVP (фаза 2).

### Особенности эмулятора

- `audb app launch` может вернуть `Timeout was reached`, пока на экране висит
  системный диалог разрешений. Нужно нажать «Разрешить» (координаты 264,500 в
  QMP 360×800), после чего приложение запускается под `firejail`.
- Хостовый `rpmbuild` ALT (4.0.4) пишет пакет, который rpm 4.16 из PSDK и
  устройство не читают. `build.sh` собирает `rpmbuild` из Platform SDK с
  `LD_LIBRARY_PATH`, где сначала идут системные библиотеки.
- В песочнице приложения нет `/etc/hostname`, DMI и `/proc/sys/kernel/hostname`.
  Поэтому `SLINT_SCALE_FACTOR=2` включается для x86_64-сборки (эмулятор);
  на целевом aarch64 остаётся scale от композитора. Это временная эвристика,
  отмечена в README и плане.
