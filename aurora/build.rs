//! Сборка UI и, при кросс-сборке через Aurora sysroot, параметры линковки.
//!
//! На обычной машине `PKG_CONFIG_SYSROOT_DIR` не задан, поэтому build.rs ничего
//! не добавляет: `cargo check`/`clippy` работают без Aurora SDK.

use std::{env, path::PathBuf};

fn main() {
    println!("cargo:rustc-env=APP_NAME=Яндекс Музыка RS");
    println!("cargo:rustc-env=APP_DESKTOP_ID=ru.lifeteo.yamusicrs");
    // Номер сборки — `Release` из RPM spec: в профиле показываем «1.1.9-72».
    // Читаем файл, чтобы номер не приходилось дублировать руками.
    let spec = PathBuf::from(env::var("CARGO_MANIFEST_DIR").unwrap())
        .join("rpm/ru.lifeteo.yamusicrs.spec");
    println!("cargo:rerun-if-changed={}", spec.display());
    let release = std::fs::read_to_string(&spec)
        .ok()
        .and_then(|text| {
            text.lines().find_map(|line| {
                line.strip_prefix("Release:")
                    .map(|rest| rest.trim().to_string())
            })
        })
        .filter(|release| !release.is_empty())
        .unwrap_or_else(|| "0".to_string());
    println!("cargo:rustc-env=APP_BUILD={release}");
    slint_build::compile("ui/app.slint").expect("slint: ui/app.slint");

    // Если библиотеки когда-нибудь поедут рядом с приложением, rpath уже готов.
    // На текущем этапе libasound/libxkbcommon берутся из системы, но пустой
    // rpath валидатор Авроры считает предупреждением.
    println!("cargo:rustc-link-arg=-Wl,--disable-new-dtags,-rpath=/usr/share/ru.lifeteo.yamusicrs/lib");


    let Ok(sysroot) = env::var("PKG_CONFIG_SYSROOT_DIR") else { return };
    let sysroot = PathBuf::from(sysroot);
    if !sysroot.is_dir() {
        return;
    }

    // Линкуем с sysroot Авроры: libm/libc там оформлены абсолютными путями
    // (/lib/...), и без --sysroot линкер их не находит. Кросс-образ должен
    // быть на glibc >= 2.34, иначе его crt-объекты требуют __libc_csu_init,
    // которого в libc Авроры уже нет.
    println!("cargo:rustc-link-arg=--sysroot={}", sysroot.display());
    // fontconfig/freetype в sysroot ссылаются на libpng/bz2/expat/uuid, но
    // pkg-config без --static не отдаёт Libs.private. Для shared-библиотек
    // символы разрешит загрузчик, поэтому линкеру достаточно не считать их
    // ошибкой (Ubuntu-кросс-ld строже нативного).
    println!("cargo:rustc-link-arg=-Wl,--allow-shlib-undefined");
    for dir in ["usr/lib", "usr/lib64", "lib", "lib64"] {
        let dir = sysroot.join(dir);
        if dir.is_dir() {
            println!("cargo:rustc-link-search=native={}", dir.display());
        }
    }
}
