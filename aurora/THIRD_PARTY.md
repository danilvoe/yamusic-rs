# Сторонние компоненты и лицензии (сборка Авроры)

Перечень сторонних компонентов, которые входят в сборку `aurora/` (ОС Аврора
5.x) или используются при её создании, с указанием лицензий. Файл относится
только к крейту `aurora/`; лицензии десктопной/Android-сборки в корне
репозитория здесь не описываются.

## Проект

- Название: `yamusic-rs` / `yamusic-aurora` — неофициальный клиент Яндекс
  Музыки для ОС Аврора.
- Лицензия проекта: **GPL-3.0-only**.
- Исходный код: <https://github.com/danilvoe/yamusic-rs> (ветка `aurora`).
- Полный текст лицензии и copyright-уведомления — в корневом файле
  [`LICENSE`](../LICENSE) репозитория; в RPM — в
  `/usr/share/ru.lifeteo.yamusicrs/LICENSE`.

## Пропатченные и вендорные компоненты

Ниже — компоненты, важные для лицензионной картины. Не все они являются
локальными `path`-пакетами: `winit`, `dpi`, `skia-safe` и `i-slint-*`
подключены локальными путями (`source = null`), а `glutin` — git-зависимость;
`skia-bindings` и `maliit` — обычные registry-пакеты, поэтому они также есть
в таблице зависимостей ниже.

| Компонент | Версия / ревизия | Лицензия | Примечание |
|---|---|---|---|
| `winit` (форк `lmaxyz/winit`) | 0.30.12, ревизия `897ac8db579a7df425baaffd185267744b397293` | Apache-2.0 | `vendor/winit`; патчи портретной ориентации и `set_buffer_transform` под Аврору |
| `dpi` (часть форка winit) | 0.1.1 | Apache-2.0 | `vendor/winit/dpi` |
| `glutin` (форк `lmaxyz/glutin`) | 0.32.3, ветка `aurora_device_fix`, коммит `cc8a2277a9e4421bb2b2e4bbb51920856a1e8b6f` | Apache-2.0 | git-зависимость; правки EGL для Mali/устройства; также в таблице зависимостей |
| `skia-safe` (вендорная копия) | 0.157.0 | MIT | `vendor/skia-safe`; PDF отключён, freetype встроена |
| `skia-bindings` | 0.157.0 | MIT | собирает Skia из исходников; также в таблице зависимостей |
| Skia | m157.2 | BSD-3-Clause | графическая библиотека внутри `skia-safe`; используется рендерером Slint |
| Slint | 1.19.1 | GPL-3.0-only (используется GPL-вариант) | `i-slint-core` и `i-slint-compiler` — локальные копии из `../vendor` (выделяемый текст) |
| `maliit` (зависимость форка winit) | 0.1.2 | Apache-2.0 | виртуальная клавиатура Авроры, подключается компоновщиком; также в таблице зависимостей |
| Шаблоны spec/desktop/иконок | — | Apache-2.0 | `auroraos-rs/slint-aurora-template`, `keygenqt/aurora-rs` |

## Зависимости сборки aarch64

Полный список пакетов из `aurora/Cargo.lock`, которые попадают в граф
зависимостей для целевой платформы `aarch64-unknown-linux-gnu`. Учитываются
обычные, build- и dev-зависимости; локальные `path`-пакеты и вендорные
компоненты выше в таблицу не входят. Если поле лицензии в метаданных пустое,
указано «не указана».

| Пакет | Версия | Лицензия |
|---|---|---|
| `ab_glyph` | 0.2.32 | Apache-2.0 |
| `ab_glyph_rasterizer` | 0.1.10 | Apache-2.0 |
| `adler2` | 2.0.1 | 0BSD OR MIT OR Apache-2.0 |
| `ahash` | 0.8.14 | MIT OR Apache-2.0 |
| `aho-corasick` | 1.1.5 | Unlicense OR MIT |
| `allocator-api2` | 0.2.22 | MIT OR Apache-2.0 |
| `alsa` | 0.9.1 | Apache-2.0/MIT |
| `alsa-sys` | 0.3.1 | MIT |
| `annotate-snippets` | 0.12.18 | MIT OR Apache-2.0 |
| `anstyle` | 1.0.14 | MIT OR Apache-2.0 |
| `arboard` | 3.7.0 | MIT OR Apache-2.0 |
| `arrayref` | 0.3.9 | BSD-2-Clause |
| `arrayvec` | 0.7.8 | MIT OR Apache-2.0 |
| `as-raw-xcb-connection` | 1.0.1 | MIT OR Apache-2.0 |
| `ash` | 0.38.0+1.3.281 | MIT OR Apache-2.0 |
| `async-broadcast` | 0.7.2 | MIT OR Apache-2.0 |
| `async-channel` | 2.5.0 | Apache-2.0 OR MIT |
| `async-compression` | 0.4.54 | MIT OR Apache-2.0 |
| `async-executor` | 1.14.1 | Apache-2.0 OR MIT |
| `async-io` | 2.6.0 | Apache-2.0 OR MIT |
| `async-lock` | 3.5.0 | Apache-2.0 OR MIT |
| `async-process` | 2.5.0 | Apache-2.0 OR MIT |
| `async-recursion` | 1.2.0 | MIT OR Apache-2.0 |
| `async-signal` | 0.2.14 | Apache-2.0 OR MIT |
| `async-task` | 4.7.1 | Apache-2.0 OR MIT |
| `async-trait` | 0.1.92 | MIT OR Apache-2.0 |
| `atomic-waker` | 1.1.2 | Apache-2.0 OR MIT |
| `audio-codec-algorithms` | 0.8.1 | 0BSD OR Apache-2.0 |
| `audioadapter` | 5.0.0 | MIT OR Apache-2.0 |
| `audioadapter-buffers` | 5.2.0 | MIT OR Apache-2.0 |
| `audioadapter-sample` | 5.2.0 | MIT OR Apache-2.0 |
| `autocfg` | 1.5.1 | Apache-2.0 OR MIT |
| `base64` | 0.22.1 | MIT OR Apache-2.0 |
| `base64` | 0.23.1 | MIT OR Apache-2.0 |
| `bincode` | 2.0.1 | MIT |
| `bindgen` | 0.73.2 | BSD-3-Clause |
| `bit-set` | 0.10.0 | Apache-2.0 OR MIT |
| `bit-vec` | 0.9.1 | Apache-2.0 OR MIT |
| `bitflags` | 1.3.2 | MIT/Apache-2.0 |
| `bitflags` | 2.13.2 | MIT OR Apache-2.0 |
| `block-buffer` | 0.10.4 | MIT OR Apache-2.0 |
| `blocking` | 1.7.0 | Apache-2.0 OR MIT |
| `borsh` | 1.8.1 | MIT OR Apache-2.0 |
| `by_address` | 1.2.1 | MIT OR Apache-2.0 |
| `bytemuck` | 1.25.2 | Zlib OR Apache-2.0 OR MIT |
| `bytemuck_derive` | 1.12.1 | Zlib OR Apache-2.0 OR MIT |
| `byteorder-lite` | 0.1.0 | Unlicense OR MIT |
| `bytes` | 1.12.2 | MIT |
| `calloop` | 0.13.0 | MIT |
| `calloop` | 0.14.5 | MIT |
| `calloop-wayland-source` | 0.3.0 | MIT |
| `calloop-wayland-source` | 0.4.1 | MIT |
| `cc` | 1.12.0 | MIT OR Apache-2.0 |
| `cexpr` | 0.6.0 | Apache-2.0/MIT |
| `cfg-if` | 1.0.5 | MIT OR Apache-2.0 |
| `cfg_aliases` | 0.2.2 | MIT |
| `chacha20` | 0.10.2 | MIT OR Apache-2.0 |
| `chrono` | 0.4.45 | MIT OR Apache-2.0 |
| `clang-sys` | 1.9.1 | Apache-2.0 |
| `clru` | 0.6.3 | MIT |
| `codespan-reporting` | 0.13.1 | Apache-2.0 |
| `color_quant` | 1.1.0 | MIT |
| `compression-codecs` | 0.4.49 | MIT OR Apache-2.0 |
| `compression-core` | 0.4.34 | MIT OR Apache-2.0 |
| `concurrent-queue` | 2.5.0 | Apache-2.0 OR MIT |
| `const-field-offset` | 0.2.1 | MIT OR Apache-2.0 |
| `const-field-offset-macro` | 0.2.1 | MIT OR Apache-2.0 |
| `convert_case` | 0.10.0 | MIT |
| `countme` | 3.0.1 | MIT OR Apache-2.0 |
| `cpal` | 0.15.3 | Apache-2.0 |
| `cpufeatures` | 0.2.17 | MIT OR Apache-2.0 |
| `crc32fast` | 1.5.6 | MIT OR Apache-2.0 |
| `critical-section` | 1.2.0 | MIT OR Apache-2.0 |
| `crossbeam-deque` | 0.8.8 | MIT OR Apache-2.0 |
| `crossbeam-epoch` | 0.9.21 | MIT OR Apache-2.0 |
| `crossbeam-utils` | 0.8.23 | MIT OR Apache-2.0 |
| `crypto-common` | 0.1.7 | MIT OR Apache-2.0 |
| `ctor` | 0.10.1 | Apache-2.0 OR MIT |
| `cursor-icon` | 1.2.0 | MIT OR Apache-2.0 OR Zlib |
| `dasp_sample` | 0.11.0 | MIT OR Apache-2.0 |
| `data-encoding` | 2.11.1 | MIT |
| `data-url` | 0.3.2 | MIT OR Apache-2.0 |
| `dbus` | 0.9.12 | Apache-2.0/MIT |
| `derive_more` | 2.1.1 | MIT |
| `derive_more-impl` | 2.1.1 | MIT |
| `digest` | 0.10.7 | MIT OR Apache-2.0 |
| `displaydoc` | 0.2.7 | MIT OR Apache-2.0 |
| `dlib` | 0.5.3 | MIT |
| `document-features` | 0.2.12 | MIT OR Apache-2.0 |
| `downcast-rs` | 1.2.1 | MIT/Apache-2.0 |
| `drm` | 0.14.1 | MIT |
| `drm-ffi` | 0.9.1 | MIT |
| `drm-fourcc` | 2.2.0 | MIT |
| `drm-sys` | 0.8.1 | MIT |
| `dtor` | 0.8.1 | Apache-2.0 OR MIT |
| `either` | 1.19.0 | MIT OR Apache-2.0 |
| `encoding_rs` | 0.8.44 | (Apache-2.0 OR MIT) AND BSD-3-Clause |
| `endi` | 1.1.1 | MIT |
| `enumflags2` | 0.7.12 | MIT OR Apache-2.0 |
| `enumflags2_derive` | 0.7.12 | MIT OR Apache-2.0 |
| `equivalent` | 1.0.3 | Apache-2.0 OR MIT |
| `errno` | 0.3.15 | MIT OR Apache-2.0 |
| `euclid` | 0.22.14 | MIT OR Apache-2.0 |
| `event-listener` | 5.4.2 | Apache-2.0 OR MIT |
| `event-listener-strategy` | 0.5.4 | Apache-2.0 OR MIT |
| `fastrand` | 2.5.0 | Apache-2.0 OR MIT |
| `fdeflate` | 0.3.7 | MIT OR Apache-2.0 |
| `field-offset` | 0.3.6 | MIT OR Apache-2.0 |
| `filetime` | 0.2.30 | MIT/Apache-2.0 |
| `find-msvc-tools` | 0.1.16 | MIT OR Apache-2.0 |
| `fixed_decimal` | 0.7.3 | Unicode-3.0 |
| `flate2` | 1.1.11 | MIT OR Apache-2.0 |
| `float-cmp` | 0.9.0 | MIT |
| `foldhash` | 0.2.0 | Zlib |
| `font-types` | 0.12.7 | MIT OR Apache-2.0 |
| `fontdb` | 0.24.0 | MIT |
| `fontique` | 0.12.0 | Apache-2.0 OR MIT |
| `form_urlencoded` | 1.2.3 | MIT OR Apache-2.0 |
| `futures` | 0.3.34 | MIT OR Apache-2.0 |
| `futures-channel` | 0.3.34 | MIT OR Apache-2.0 |
| `futures-core` | 0.3.34 | MIT OR Apache-2.0 |
| `futures-executor` | 0.3.34 | MIT OR Apache-2.0 |
| `futures-io` | 0.3.34 | MIT OR Apache-2.0 |
| `futures-lite` | 2.6.1 | Apache-2.0 OR MIT |
| `futures-macro` | 0.3.34 | MIT OR Apache-2.0 |
| `futures-sink` | 0.3.34 | MIT OR Apache-2.0 |
| `futures-task` | 0.3.34 | MIT OR Apache-2.0 |
| `futures-util` | 0.3.34 | MIT OR Apache-2.0 |
| `gbm` | 0.18.0 | MIT |
| `gbm-sys` | 0.4.0 | MIT |
| `generic-array` | 0.14.7 | MIT |
| `gethostname` | 1.1.0 | Apache-2.0 |
| `getrandom` | 0.2.17 | MIT OR Apache-2.0 |
| `getrandom` | 0.3.4 | MIT OR Apache-2.0 |
| `getrandom` | 0.4.3 | MIT OR Apache-2.0 |
| `gif` | 0.14.2 | MIT OR Apache-2.0 |
| `gl_generator` | 0.14.0 | Apache-2.0 |
| `glob` | 0.3.4 | MIT OR Apache-2.0 |
| `glow` | 0.18.0 | MIT OR Apache-2.0 OR Zlib |
| `glutin` | 0.32.3 | Apache-2.0 |
| `glutin-winit` | 0.5.0 | MIT |
| `glutin_egl_sys` | 0.7.1 | Apache-2.0 |
| `glutin_glx_sys` | 0.6.1 | Apache-2.0 |
| `gpu-allocator` | 0.28.0 | MIT OR Apache-2.0 |
| `half` | 2.7.1 | MIT OR Apache-2.0 |
| `harfrust` | 0.12.0 | MIT |
| `hashbrown` | 0.14.5 | MIT OR Apache-2.0 |
| `hashbrown` | 0.16.1 | MIT OR Apache-2.0 |
| `hashbrown` | 0.17.2 | MIT OR Apache-2.0 |
| `heck` | 0.5.0 | MIT OR Apache-2.0 |
| `hex` | 0.4.3 | MIT OR Apache-2.0 |
| `hmac` | 0.12.1 | MIT OR Apache-2.0 |
| `htmlparser` | 0.2.1 | MIT OR Apache-2.0 |
| `http` | 1.5.0 | MIT OR Apache-2.0 |
| `http-body` | 1.1.0 | MIT |
| `http-body-util` | 0.1.5 | MIT |
| `httparse` | 1.10.1 | MIT OR Apache-2.0 |
| `hyper` | 1.13.0 | MIT |
| `hyper-rustls` | 0.27.10 | Apache-2.0 OR ISC OR MIT |
| `hyper-util` | 0.1.21 | MIT |
| `i-slint-backend-linuxkms` | 1.19.1 | GPL-3.0-only OR LicenseRef-Slint-Royalty-free-2.0 OR LicenseRef-Slint-Software-3.0 |
| `i-slint-backend-selector` | 1.19.1 | GPL-3.0-only OR LicenseRef-Slint-Royalty-free-2.0 OR LicenseRef-Slint-Software-3.0 |
| `i-slint-backend-testing` | 1.19.1 | GPL-3.0-only OR LicenseRef-Slint-Royalty-free-2.0 OR LicenseRef-Slint-Software-3.0 |
| `i-slint-backend-winit` | 1.19.1 | GPL-3.0-only OR LicenseRef-Slint-Royalty-free-2.0 OR LicenseRef-Slint-Software-3.0 |
| `i-slint-common` | 1.19.1 | GPL-3.0-only OR LicenseRef-Slint-Royalty-free-2.0 OR LicenseRef-Slint-Software-3.0 |
| `i-slint-core-macros` | 1.19.1 | GPL-3.0-only OR LicenseRef-Slint-Royalty-free-2.0 OR LicenseRef-Slint-Software-3.0 |
| `i-slint-renderer-skia` | 1.19.1 | GPL-3.0-only OR LicenseRef-Slint-Royalty-free-2.0 OR LicenseRef-Slint-Software-3.0 |
| `i-slint-renderer-software` | 1.19.1 | GPL-3.0-only OR LicenseRef-Slint-Royalty-free-2.0 OR LicenseRef-Slint-Software-3.0 |
| `iana-time-zone` | 0.1.65 | MIT OR Apache-2.0 |
| `icu_collections` | 2.4.0 | Unicode-3.0 |
| `icu_decimal` | 2.4.0 | Unicode-3.0 |
| `icu_decimal_data` | 2.4.0 | Unicode-3.0 |
| `icu_locale_core` | 2.4.0 | Unicode-3.0 |
| `icu_locale_fallback` | 2.4.0 | Unicode-3.0 |
| `icu_locale_fallback_data` | 2.4.0 | Unicode-3.0 |
| `icu_normalizer` | 2.4.0 | Unicode-3.0 |
| `icu_normalizer_data` | 2.4.0 | Unicode-3.0 |
| `icu_plurals` | 2.4.0 | Unicode-3.0 |
| `icu_plurals_data` | 2.4.0 | Unicode-3.0 |
| `icu_properties` | 2.4.0 | Unicode-3.0 |
| `icu_properties_data` | 2.4.0 | Unicode-3.0 |
| `icu_provider` | 2.4.0 | Unicode-3.0 |
| `icu_segmenter` | 2.4.0 | Unicode-3.0 |
| `icu_segmenter_data` | 2.4.0 | Unicode-3.0 |
| `idna` | 1.1.0 | MIT OR Apache-2.0 |
| `idna_adapter` | 1.2.2 | Apache-2.0 OR MIT |
| `image` | 0.25.10 | MIT OR Apache-2.0 |
| `image-webp` | 0.2.4 | MIT OR Apache-2.0 |
| `imagesize` | 0.15.0 | MIT |
| `indexmap` | 2.14.2 | Apache-2.0 OR MIT |
| `input` | 0.10.0 | MIT |
| `input-sys` | 1.19.0 | MIT |
| `io-lifetimes` | 1.0.11 | Apache-2.0 WITH LLVM-exception OR Apache-2.0 OR MIT |
| `ipnet` | 2.12.2 | MIT OR Apache-2.0 |
| `itertools` | 0.15.0 | MIT OR Apache-2.0 |
| `itoa` | 1.0.19 | MIT OR Apache-2.0 |
| `jobserver` | 0.1.35 | MIT OR Apache-2.0 |
| `khronos_api` | 3.1.0 | Apache-2.0 |
| `kurbo` | 0.13.1 | Apache-2.0 OR MIT |
| `lazy_static` | 1.5.1 | MIT OR Apache-2.0 |
| `libc` | 0.2.191 | MIT OR Apache-2.0 |
| `libdbus-sys` | 0.2.7 | Apache-2.0/MIT |
| `libloading` | 0.8.9 | ISC |
| `libm` | 0.2.16 | MIT |
| `libseat` | 0.2.4 | MIT |
| `libseat-sys` | 0.2.0 | MIT |
| `libudev-sys` | 0.1.4 | MIT |
| `linebender_resource_handle` | 0.1.1 | Apache-2.0 OR MIT |
| `linux-raw-sys` | 0.12.1 | Apache-2.0 WITH LLVM-exception OR Apache-2.0 OR MIT |
| `linux-raw-sys` | 0.4.15 | Apache-2.0 WITH LLVM-exception OR Apache-2.0 OR MIT |
| `linux-raw-sys` | 0.9.4 | Apache-2.0 WITH LLVM-exception OR Apache-2.0 OR MIT |
| `litemap` | 0.8.3 | Unicode-3.0 |
| `litrs` | 1.1.0 | MIT OR Apache-2.0 |
| `lock_api` | 0.4.14 | MIT OR Apache-2.0 |
| `log` | 0.4.35 | MIT OR Apache-2.0 |
| `lru-slab` | 0.1.3 | MIT OR Apache-2.0 OR Zlib |
| `lyon_algorithms` | 1.0.22 | MIT OR Apache-2.0 |
| `lyon_extra` | 1.1.0 | MIT OR Apache-2.0 |
| `lyon_geom` | 1.0.20 | MIT OR Apache-2.0 |
| `lyon_path` | 1.0.19 | MIT OR Apache-2.0 |
| `maliit` | 0.1.2 | Apache-2.0 |
| `md-5` | 0.10.6 | MIT OR Apache-2.0 |
| `memchr` | 2.8.3 | Unlicense OR MIT |
| `memmap2` | 0.9.12 | MIT OR Apache-2.0 |
| `memoffset` | 0.9.1 | MIT |
| `minimal-lexical` | 0.2.1 | MIT/Apache-2.0 |
| `miniz_oxide` | 0.8.9 | MIT OR Zlib OR Apache-2.0 |
| `miniz_oxide` | 0.9.1 | MIT OR Zlib OR Apache-2.0 |
| `mio` | 1.2.5 | MIT |
| `moxcms` | 0.8.1 | BSD-3-Clause OR Apache-2.0 |
| `mpris-server` | 0.10.0 | MPL-2.0 |
| `multiversion_no_op` | 1.0.0 | Apache-2.0 OR MIT |
| `naga` | 30.0.2 | MIT OR Apache-2.0 |
| `naga-types` | 30.0.2 | MIT OR Apache-2.0 |
| `natord` | 1.0.9 | MIT |
| `nix` | 0.31.4 | MIT |
| `nom` | 7.1.3 | MIT |
| `num-integer` | 0.1.47 | MIT OR Apache-2.0 |
| `num-traits` | 0.2.19 | MIT OR Apache-2.0 |
| `num_enum` | 0.7.6 | BSD-3-Clause OR MIT OR Apache-2.0 |
| `num_enum_derive` | 0.7.6 | BSD-3-Clause OR MIT OR Apache-2.0 |
| `once_cell` | 1.21.4 | MIT OR Apache-2.0 |
| `openssl-probe` | 0.2.2 | MIT OR Apache-2.0 |
| `ordered-float` | 5.5.1 | MIT |
| `ordered-stream` | 0.2.0 | MIT OR Apache-2.0 |
| `owned_ttf_parser` | 0.25.1 | Apache-2.0 |
| `parking` | 2.2.1 | Apache-2.0 OR MIT |
| `parking_lot` | 0.12.5 | MIT OR Apache-2.0 |
| `parking_lot_core` | 0.9.12 | MIT OR Apache-2.0 |
| `parlance` | 0.1.1 | Apache-2.0 OR MIT |
| `parley` | 0.12.0 | Apache-2.0 OR MIT |
| `parley_data` | 0.12.0 | Apache-2.0 OR MIT |
| `parley_emoji` | 0.12.0 | MIT |
| `parley_engine` | 0.12.0 | Apache-2.0 OR MIT |
| `percent-encoding` | 2.3.2 | MIT OR Apache-2.0 |
| `pico-args` | 0.5.0 | MIT |
| `pin-project` | 1.2.0 | Apache-2.0 OR MIT |
| `pin-project-internal` | 1.2.0 | Apache-2.0 OR MIT |
| `pin-project-lite` | 0.2.18 | Apache-2.0 OR MIT |
| `pin-utils` | 0.1.1 | MIT OR Apache-2.0 |
| `pin-weak` | 1.1.0 | MIT |
| `piper` | 0.2.5 | MIT OR Apache-2.0 |
| `pkg-config` | 0.3.34 | MIT OR Apache-2.0 |
| `png` | 0.18.1 | MIT OR Apache-2.0 |
| `polling` | 3.11.0 | Apache-2.0 OR MIT |
| `polycool` | 0.4.0 | MIT OR Apache-2.0 |
| `portable-atomic` | 1.15.0 | Apache-2.0 OR MIT |
| `potential_utf` | 0.1.6 | Unicode-3.0 |
| `ppv-lite86` | 0.2.21 | MIT OR Apache-2.0 |
| `presser` | 0.3.1 | MIT OR Apache-2.0 |
| `prettyplease` | 0.2.37 | MIT OR Apache-2.0 |
| `proc-macro-crate` | 3.5.0 | MIT OR Apache-2.0 |
| `proc-macro2` | 1.0.107 | MIT OR Apache-2.0 |
| `profiling` | 1.0.18 | MIT OR Apache-2.0 |
| `pulldown-cmark` | 0.13.6 | MIT |
| `pxfm` | 0.1.30 | BSD-3-Clause OR Apache-2.0 |
| `quick-error` | 2.0.1 | MIT/Apache-2.0 |
| `quick-xml` | 0.41.0 | MIT |
| `quinn` | 0.11.12 | MIT OR Apache-2.0 |
| `quinn-proto` | 0.11.19 | MIT OR Apache-2.0 |
| `quinn-udp` | 0.5.16 | MIT OR Apache-2.0 |
| `quote` | 1.0.47 | MIT OR Apache-2.0 |
| `rand` | 0.10.4 | MIT OR Apache-2.0 |
| `rand` | 0.9.5 | MIT OR Apache-2.0 |
| `rand_chacha` | 0.9.0 | MIT OR Apache-2.0 |
| `rand_core` | 0.10.1 | MIT OR Apache-2.0 |
| `rand_core` | 0.9.5 | MIT OR Apache-2.0 |
| `rand_pcg` | 0.10.3 | MIT OR Apache-2.0 |
| `raw-window-handle` | 0.6.2 | MIT OR Apache-2.0 OR Zlib |
| `rayon` | 1.12.0 | MIT OR Apache-2.0 |
| `rayon-core` | 1.13.0 | MIT OR Apache-2.0 |
| `read-fonts` | 0.41.0 | MIT OR Apache-2.0 |
| `regex` | 1.13.2 | MIT OR Apache-2.0 |
| `regex-automata` | 0.4.19 | MIT OR Apache-2.0 |
| `regex-syntax` | 0.8.12 | MIT OR Apache-2.0 |
| `renderdoc-sys` | 1.1.0 | MIT OR Apache-2.0 |
| `reqwest` | 0.12.28 | MIT OR Apache-2.0 |
| `resvg` | 0.49.0 | Apache-2.0 OR MIT |
| `rgb` | 0.8.53 | MIT |
| `ring` | 0.17.14 | Apache-2.0 AND ISC |
| `rodio` | 0.20.1 | MIT OR Apache-2.0 |
| `rowan` | 0.17.0 | MIT OR Apache-2.0 |
| `roxmltree` | 0.21.2 | MIT OR Apache-2.0 |
| `rspolib` | 0.1.2 | MIT |
| `rubato` | 5.1.0 | MIT OR Apache-2.0 |
| `rustc-hash` | 1.1.0 | Apache-2.0/MIT |
| `rustc-hash` | 2.1.3 | Apache-2.0 OR MIT |
| `rustc_version` | 0.4.1 | MIT OR Apache-2.0 |
| `rustix` | 0.38.44 | Apache-2.0 WITH LLVM-exception OR Apache-2.0 OR MIT |
| `rustix` | 1.1.6 | Apache-2.0 WITH LLVM-exception OR Apache-2.0 OR MIT |
| `rustls` | 0.23.46 | Apache-2.0 OR ISC OR MIT |
| `rustls-native-certs` | 0.8.5 | Apache-2.0 OR ISC OR MIT |
| `rustls-pki-types` | 1.16.0 | MIT OR Apache-2.0 |
| `rustls-webpki` | 0.103.17 | ISC |
| `rustversion` | 1.0.23 | MIT OR Apache-2.0 |
| `ryu` | 1.0.23 | Apache-2.0 OR BSL-1.0 |
| `scoped-tls` | 1.0.1 | MIT/Apache-2.0 |
| `scoped-tls-hkt` | 0.1.5 | MIT/Apache-2.0 |
| `scopeguard` | 1.2.0 | MIT OR Apache-2.0 |
| `sctk-adwaita` | 0.10.1 | MIT |
| `semver` | 1.0.28 | MIT OR Apache-2.0 |
| `serde` | 1.0.229 | MIT OR Apache-2.0 |
| `serde_core` | 1.0.229 | MIT OR Apache-2.0 |
| `serde_derive` | 1.0.229 | MIT OR Apache-2.0 |
| `serde_json` | 1.0.154 | MIT OR Apache-2.0 |
| `serde_repr` | 0.1.21 | MIT OR Apache-2.0 |
| `serde_spanned` | 1.1.3 | MIT OR Apache-2.0 |
| `serde_urlencoded` | 0.7.1 | MIT/Apache-2.0 |
| `sha1` | 0.10.7 | MIT OR Apache-2.0 |
| `sha2` | 0.10.9 | MIT OR Apache-2.0 |
| `shlex` | 2.0.1 | MIT OR Apache-2.0 |
| `signal-hook-registry` | 1.4.8 | MIT OR Apache-2.0 |
| `simd-adler32` | 0.3.10 | MIT |
| `simdutf8` | 0.1.5 | MIT OR Apache-2.0 |
| `simplecss` | 0.2.2 | Apache-2.0 OR MIT |
| `siphasher` | 1.0.4 | MIT OR Apache-2.0 |
| `skia-bindings` | 0.157.0 | MIT |
| `skrifa` | 0.44.0 | MIT OR Apache-2.0 |
| `slab` | 0.4.12 | MIT |
| `slint` | 1.19.1 | GPL-3.0-only OR LicenseRef-Slint-Royalty-free-2.0 OR LicenseRef-Slint-Software-3.0 |
| `slint-build` | 1.19.1 | GPL-3.0-only OR LicenseRef-Slint-Royalty-free-2.0 OR LicenseRef-Slint-Software-3.0 |
| `slint-macros` | 1.19.1 | GPL-3.0-only OR LicenseRef-Slint-Royalty-free-2.0 OR LicenseRef-Slint-Software-3.0 |
| `slotmap` | 1.1.1 | Zlib |
| `smallvec` | 1.16.6 | MIT OR Apache-2.0 |
| `smithay-client-toolkit` | 0.19.2 | MIT |
| `smithay-client-toolkit` | 0.20.0 | MIT |
| `smithay-clipboard` | 0.7.3 | MIT |
| `smol_str` | 0.2.2 | MIT OR Apache-2.0 |
| `smol_str` | 0.3.7 | MIT OR Apache-2.0 |
| `snafu` | 0.8.9 | MIT OR Apache-2.0 |
| `snafu-derive` | 0.8.9 | MIT OR Apache-2.0 |
| `socket2` | 0.6.5 | MIT OR Apache-2.0 |
| `softbuffer` | 0.4.8 | MIT OR Apache-2.0 |
| `spin_on` | 0.1.1 | Apache-2.0 OR MIT |
| `spirv` | 0.4.0+sdk-1.4.341.0 | Apache-2.0 |
| `stable_deref_trait` | 1.2.1 | MIT OR Apache-2.0 |
| `static_assertions` | 1.1.0 | MIT OR Apache-2.0 |
| `strict-num` | 0.1.1 | MIT |
| `strum` | 0.28.0 | MIT |
| `strum_macros` | 0.28.0 | MIT |
| `subtle` | 2.6.1 | BSD-3-Clause |
| `svgtypes` | 0.16.2 | Apache-2.0 OR MIT |
| `swash` | 0.2.10 | Apache-2.0 OR MIT |
| `symphonia` | 0.5.5 | MPL-2.0 |
| `symphonia-bundle-flac` | 0.5.5 | MPL-2.0 |
| `symphonia-bundle-mp3` | 0.5.5 | MPL-2.0 |
| `symphonia-codec-aac` | 0.5.5 | MPL-2.0 |
| `symphonia-core` | 0.5.5 | MPL-2.0 |
| `symphonia-format-isomp4` | 0.5.5 | MPL-2.0 |
| `symphonia-metadata` | 0.5.5 | MPL-2.0 |
| `symphonia-utils-xiph` | 0.5.5 | MPL-2.0 |
| `syn` | 2.0.119 | MIT OR Apache-2.0 |
| `syn` | 3.0.10 | MIT OR Apache-2.0 |
| `sync_wrapper` | 1.0.2 | Apache-2.0 |
| `synstructure` | 0.14.0 | MIT |
| `sys-locale` | 0.3.2 | MIT OR Apache-2.0 |
| `taffy` | 0.15.1 | MIT |
| `tar` | 0.4.46 | MIT OR Apache-2.0 |
| `text-size` | 1.1.1 | MIT OR Apache-2.0 |
| `thiserror` | 1.0.69 | MIT OR Apache-2.0 |
| `thiserror` | 2.0.21 | MIT OR Apache-2.0 |
| `thiserror-impl` | 1.0.69 | MIT OR Apache-2.0 |
| `thiserror-impl` | 2.0.21 | MIT OR Apache-2.0 |
| `tiny-skia` | 0.11.4 | BSD-3-Clause |
| `tiny-skia` | 0.12.0 | BSD-3-Clause |
| `tiny-skia-path` | 0.11.4 | BSD-3-Clause |
| `tiny-skia-path` | 0.12.0 | BSD-3-Clause |
| `tiny-xlib` | 0.2.5 | MIT OR Apache-2.0 OR Zlib |
| `tinystr` | 0.8.5 | Unicode-3.0 |
| `tinyvec` | 1.13.3 | Zlib OR Apache-2.0 OR MIT |
| `tokio` | 1.54.1 | MIT |
| `tokio-rustls` | 0.26.6 | MIT OR Apache-2.0 |
| `tokio-util` | 0.7.20 | MIT |
| `toml` | 1.2.3+spec-1.1.0 | MIT OR Apache-2.0 |
| `toml_datetime` | 1.1.3+spec-1.1.0 | MIT OR Apache-2.0 |
| `toml_edit` | 0.25.21+spec-1.1.0 | MIT OR Apache-2.0 |
| `toml_parser` | 1.1.7+spec-1.1.0 | MIT OR Apache-2.0 |
| `toml_writer` | 1.2.0+spec-1.1.0 | MIT OR Apache-2.0 |
| `tower` | 0.5.3 | MIT |
| `tower-http` | 0.6.11 | MIT |
| `tower-layer` | 0.3.3 | MIT |
| `tower-service` | 0.3.3 | MIT |
| `tracing` | 0.1.44 | MIT |
| `tracing-attributes` | 0.1.31 | MIT |
| `tracing-core` | 0.1.36 | MIT |
| `trait-variant` | 0.1.3 | MIT OR Apache-2.0 |
| `try-lock` | 0.2.5 | MIT |
| `ttf-parser` | 0.25.1 | MIT OR Apache-2.0 |
| `tungstenite` | 0.26.2 | MIT OR Apache-2.0 |
| `typed-index-collections` | 3.5.0 | MIT OR Apache-2.0 |
| `typenum` | 1.20.1 | MIT OR Apache-2.0 |
| `udev` | 0.9.3 | MIT |
| `unicase` | 2.10.0 | MIT OR Apache-2.0 |
| `unicode-bidi` | 0.3.18 | MIT OR Apache-2.0 |
| `unicode-ident` | 1.0.27 | (MIT OR Apache-2.0) AND Unicode-3.0 |
| `unicode-linebreak` | 0.1.5 | Apache-2.0 |
| `unicode-script` | 0.5.9 | MIT OR Apache-2.0 |
| `unicode-segmentation` | 1.13.3 | MIT OR Apache-2.0 |
| `unicode-vo` | 0.1.0 | MIT/Apache-2.0 |
| `unicode-width` | 0.2.3 | MIT OR Apache-2.0 |
| `unicode-xid` | 0.2.6 | MIT OR Apache-2.0 |
| `untrusted` | 0.9.0 | ISC |
| `unty` | 0.0.4 | MIT OR Apache-2.0 |
| `url` | 2.5.9 | MIT OR Apache-2.0 |
| `usvg` | 0.49.0 | Apache-2.0 OR MIT |
| `utf-8` | 0.7.6 | MIT OR Apache-2.0 |
| `utf8_iter` | 1.1.0 | Apache-2.0 OR MIT |
| `utf_types` | 1.0.0 | Apache-2.0 OR MIT |
| `uuid` | 1.29.3 | Apache-2.0 OR MIT |
| `version_check` | 0.9.5 | MIT/Apache-2.0 |
| `visibility` | 0.1.1 | Zlib OR MIT OR Apache-2.0 |
| `vtable` | 0.5.1 | MIT OR Apache-2.0 |
| `vtable-macro` | 0.5.1 | MIT OR Apache-2.0 |
| `want` | 0.3.2 | MIT |
| `wayland-backend` | 0.3.17 | MIT |
| `wayland-client` | 0.31.15 | MIT |
| `wayland-csd-frame` | 0.3.0 | MIT |
| `wayland-cursor` | 0.31.14 | MIT |
| `wayland-protocols` | 0.32.13 | MIT |
| `wayland-protocols-experimental` | 20250721.0.1 | MIT |
| `wayland-protocols-misc` | 0.3.12 | MIT |
| `wayland-protocols-plasma` | 0.3.12 | MIT |
| `wayland-protocols-wlr` | 0.3.12 | MIT |
| `wayland-scanner` | 0.31.11 | MIT |
| `wayland-sys` | 0.31.11 | MIT |
| `webbrowser` | 1.2.7 | MIT OR Apache-2.0 |
| `webpki-roots` | 0.26.11 | CDLA-Permissive-2.0 |
| `webpki-roots` | 1.0.12 | CDLA-Permissive-2.0 |
| `weezl` | 0.1.12 | MIT OR Apache-2.0 |
| `wgpu` | 30.0.2 | MIT OR Apache-2.0 |
| `wgpu-core` | 30.0.2 | MIT OR Apache-2.0 |
| `wgpu-core-deps-windows-linux-android` | 30.0.2 | MIT OR Apache-2.0 |
| `wgpu-hal` | 30.0.2 | MIT OR Apache-2.0 |
| `wgpu-naga-bridge` | 30.0.2 | MIT OR Apache-2.0 |
| `wgpu-types` | 30.0.2 | MIT OR Apache-2.0 |
| `windowfunctions` | 0.1.1 | MIT |
| `windows` | 0.62.2 | MIT OR Apache-2.0 |
| `windows-collections` | 0.3.2 | MIT OR Apache-2.0 |
| `windows-core` | 0.62.2 | MIT OR Apache-2.0 |
| `windows-future` | 0.3.2 | MIT OR Apache-2.0 |
| `windows-implement` | 0.60.2 | MIT OR Apache-2.0 |
| `windows-interface` | 0.59.3 | MIT OR Apache-2.0 |
| `windows-link` | 0.2.1 | MIT OR Apache-2.0 |
| `windows-numerics` | 0.3.1 | MIT OR Apache-2.0 |
| `windows-result` | 0.4.1 | MIT OR Apache-2.0 |
| `windows-strings` | 0.5.1 | MIT OR Apache-2.0 |
| `windows-threading` | 0.2.1 | MIT OR Apache-2.0 |
| `winnow` | 1.0.5 | MIT |
| `writeable` | 0.6.4 | Unicode-3.0 |
| `x11-dl` | 2.21.0 | MIT |
| `x11rb` | 0.13.2 | MIT OR Apache-2.0 |
| `x11rb-protocol` | 0.13.2 | MIT OR Apache-2.0 |
| `xattr` | 1.7.0 | MIT OR Apache-2.0 |
| `xcursor` | 0.3.11 | MIT |
| `xkbcommon` | 0.9.0 | MIT |
| `xkbcommon-dl` | 0.4.2 | MIT |
| `xkeysym` | 0.2.1 | MIT OR Apache-2.0 OR Zlib |
| `xml-rs` | 0.8.29 | MIT |
| `xmlwriter` | 0.1.0 | MIT |
| `yazi` | 0.2.2 | Apache-2.0 OR MIT |
| `yeslogic-fontconfig-sys` | 6.0.2 | MIT |
| `yoke` | 0.8.4 | Unicode-3.0 |
| `yoke-derive` | 0.8.4 | Unicode-3.0 |
| `zbus` | 5.19.0 | MIT |
| `zbus_macros` | 5.19.0 | MIT |
| `zbus_names` | 4.3.5 | MIT |
| `zcheapstr` | 1.4.0 | MIT |
| `zeno` | 0.3.3 | Apache-2.0 OR MIT |
| `zerocopy` | 0.8.66 | BSD-2-Clause OR Apache-2.0 OR MIT |
| `zerocopy-derive` | 0.8.66 | BSD-2-Clause OR Apache-2.0 OR MIT |
| `zerofrom` | 0.1.8 | Unicode-3.0 |
| `zerofrom-derive` | 0.1.8 | Unicode-3.0 |
| `zeroize` | 1.9.2 | Apache-2.0 OR MIT |
| `zerotrie` | 0.2.5 | Unicode-3.0 |
| `zerovec` | 0.11.9 | Unicode-3.0 |
| `zerovec-derive` | 0.11.7 | Unicode-3.0 |
| `zlib-rs` | 0.6.9 | Zlib |
| `zmij` | 1.0.23 | MIT |
| `zune-core` | 0.5.3 | MIT OR Apache-2.0 OR Zlib |
| `zune-jpeg` | 0.5.15 | MIT OR Apache-2.0 OR Zlib |
| `zvariant` | 5.15.1 | MIT |
| `zvariant_derive` | 5.15.1 | MIT |
| `zvariant_utils` | 4.2.0 | MIT |

## Примечания

- Список сгенерирован 2026-12-10 из `aurora/Cargo.lock` командой:

  ```sh
  cargo metadata --manifest-path aurora/Cargo.toml --format-version 1 \
    --offline --filter-platform aarch64-unknown-linux-gnu
  ```

  и `jq`; отбор — пакеты с `source != null`, сортировка по имени.
- Список нужно обновлять при изменении зависимостей (`Cargo.toml`,
  `Cargo.lock`, патчи, форки).
- Приведены только идентификаторы лицензий из метаданных пакетов. Полные
  тексты лицензий и copyright-уведомления находятся в исходных пакетах
  (крейты crates.io, git-репозитории, `vendor/`).
- Файл носит справочный характер и не заменяет юридическую экспертизу.
