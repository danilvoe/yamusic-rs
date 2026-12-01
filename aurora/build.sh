#!/usr/bin/env bash
# Сборка aurora/ и RPM. По умолчанию — x86_64 для эмулятора на этой же машине.
#
#   ./build.sh                 # x86_64, нативная сборка (быстрый путь для эмулятора)
#   ./build.sh aarch64         # aarch64 через cross
#   AURORA_CROSS=1 ./build.sh x86_64   # x86_64 тоже через cross и Aurora sysroot
#   AURORA_SIGN=0 ./build.sh   # не подписывать
#   AURORA_INSTALL=1 ./build.sh x86_64 # установить в запущенный эмулятор через audb
#   AURORA_RUN=1 ./build.sh    # после установки запустить приложение
#
# Переменные:
#   AURORA_ARCH        архитектура (x86_64/aarch64/armv7hl)
#   AURORA_SDK_VERSION версия target в ~/AuroraOS (по умолчанию 5.2.0.180)
#   AURORA_SYSROOT     путь к sysroot Aurora для cross
#   AURORA_KEY/CERT    ключ и сертификат (по умолчанию regular_* в ~/AuroraProject)

set -euo pipefail

ROOT="$(cd "$(dirname "$(realpath "$0")")" && pwd)"
cd "$ROOT"

ARCH="${1:-${AURORA_ARCH:-$(uname -m)}}"
case "$ARCH" in
    x86_64|aarch64|armv7hl) ;;
    *) echo "Неизвестная архитектура: $ARCH (ожидается x86_64, aarch64 или armv7hl)" >&2; exit 2 ;;
esac

case "$ARCH" in
    x86_64)  TARGET="x86_64-unknown-linux-gnu" ;;
    aarch64) TARGET="aarch64-unknown-linux-gnu" ;;
    armv7hl) TARGET="armv7-unknown-linux-gnueabihf" ;;
esac

SDK_VERSION="${AURORA_SDK_VERSION:-5.2.0.180}"
if [ -n "${AURORA_SYSROOT:-}" ]; then
    SYSROOT="$AURORA_SYSROOT"
else
    # В mersdk-target лежит только runtime: нет crt1.o и libc_nonshared.a,
    # поэтому линковка с --sysroot падает. В Platform SDK есть полный
    # build-target, его и берём для cross; mersdk остаётся запасным.
    SYSROOT=""
    for candidate in "$HOME"/AuroraPlatformSDK/targets/AuroraOS-*-base-"$ARCH".default \
                     "$HOME/AuroraOS/mersdk/targets/AuroraOS-$SDK_VERSION-$ARCH.default"; do
        if [ -d "$candidate" ]; then
            SYSROOT="$candidate"
            break
        fi
    done
fi
PKG="${ROOT}/../packaging"
CROSS="${AURORA_CROSS:-0}"

# Нативная сборка под ту же архитектуру — самый короткий путь к эмулятору:
# host и гостевой Aurora x86_64 используют одну glibc 2.38.
if [ "$ARCH" = "$(uname -m)" ] && [ "$CROSS" != "1" ]; then
    TARGET_DIR="${ROOT}/target"
    echo "==> cargo build ($TARGET, нативно)"
    cargo build --release --target "$TARGET"
else
    command -v cross >/dev/null || {
        echo "Нужен cross: cargo install cross --git https://github.com/cross-rs/cross" >&2
        exit 1
    }
    [ -d "$SYSROOT" ] || {
        echo "Нет sysroot: $SYSROOT" >&2
        echo "Укажите AURORA_SYSROOT или AURORA_SDK_VERSION." >&2
        exit 1
    }
    echo "==> cross build ($TARGET, sysroot $SYSROOT)"
    # В sysroot Авроры есть libasound.so.2, но нет dev-симлинка и alsa.pc,
    # а cpal (зависимость rodio) на Linux всегда ищет ALSA через pkg-config.
    # Готовим минимальный shim: реальный код ALSA на Авроре не используется,
    # звук идёт через PulseAudio, но ссылка при линковке нужна.
    CROSS_PC="${ROOT}/.cross/${ARCH}"
    mkdir -p "${CROSS_PC}/pkgconfig"
    cat > "${CROSS_PC}/pkgconfig/alsa.pc" <<EOF
prefix=/usr
libdir=/usr/lib
includedir=/usr/include
Name: alsa
Description: ALSA library from the Aurora sysroot
Version: 1.2.13
Libs: -L\${libdir} -l:libasound.so.2
Cflags: -I\${includedir}
EOF
    AURORA_REPO_ROOT="$(dirname "$ROOT")"
    export AURORA_REPO_ROOT
    # Отдельный target-каталог для кросс-сборки. Host-артефакты (build-скрипты,
    # proc-macro) собираются внутри контейнера со старой glibc и не должны
    # переиспользоваться нативными сборками на хосте (и наоборот): иначе
    # бинарь с glibc 2.39 запускается в контейнере с glibc 2.31 и падает.
    TARGET_DIR="${ROOT}/target-cross-${ARCH}"
    export CARGO_TARGET_DIR="$TARGET_DIR"
    # clang 14 из образа не разбирает function-level target("arch=…+crc"),
    # которым zlib в Skia m157 включает ARM CRC: LLVM падает на интринсике
    # crc32. Для C-файлов Skia отключаем определяющий его макрос; на скорость
    # приложения это не влияет, а C++-объекты пересобирать не нужно.
    export SKIA_GN_ARGS='extra_cflags_c=["-UCRC32_ARMV8_CRC32"]'
    PKG_CONFIG_SYSROOT_DIR="$SYSROOT" \
    PKG_CONFIG_PATH="${CROSS_PC}/pkgconfig:$SYSROOT/usr/lib/pkgconfig:$SYSROOT/usr/lib64/pkgconfig:$SYSROOT/usr/share/pkgconfig" \
    cross build --release --target "$TARGET"
fi

mkdir -p "${ROOT}/bin/${ARCH}"
install -m 0755 "${TARGET_DIR}/${TARGET}/release/yamusic-rs" "${ROOT}/bin/${ARCH}/yamusic-rs"
echo "==> бинарник: aurora/bin/${ARCH}/yamusic-rs ($(stat -c%s "${ROOT}/bin/${ARCH}/yamusic-rs") байт)"

# --- rpmbuild ---------------------------------------------------------------
# Хостовый rpmbuild на ALT (4.0.4) пишет заголовок, который rpm 4.16 из PSDK
# и устройство не читают. Если есть PSDK, собираем его rpmbuild. В
# LD_LIBRARY_PATH сначала идут системные библиотеки: так install/cp/elfdeps
# берут совместимый libattr, а librpm/librpmio — из PSDK.
psdk="${PSDK_DIR:-$HOME/AuroraPlatformSDK/sdks/aurora_psdk}"
libpath="/lib64:/usr/lib64:$psdk/usr/lib:$psdk/lib64:$psdk/usr/lib64"
psdk_rpmbuild="$psdk/usr/bin/rpmbuild"
sign_tool="$psdk/usr/bin/rpmsign-external"
validator="$psdk/usr/bin/rpm-validator"
rpm_configdir="$psdk/usr/lib/rpm"

echo "==> rpmbuild ($ARCH)"
rm -rf "${ROOT}/.rpmbuild" "${ROOT}/.rpmtmp"
mkdir -p "${ROOT}/.rpmtmp"

# Для armv7hl rpmbuild берёт platform-макросы из хоста, а те ссылаются на
# __spec_*_custom_pre, которых в конфигурации PSDK нет. Пустые хуки безопасны
# и для остальных архитектур.
RPM_MACROS=(--define "__spec_install_custom_pre %{nil}"
            --define "__spec_check_custom_pre %{nil}"
            # Хостовые platform-макросы подставляют для armv7hl Vendor=ALT,
            # а валидатор Авроры запрещает задавать vendor.
            --define "vendor %{nil}"
            # Хостовые platform-макросы ALT для armv7hl подменяют
            # __os_install_post на отсутствующий в PSDK brp-alt. Цепочка ниже
            # повторяет штатную из PSDK/хоста (compress, strip, note).
            --define "__os_install_post %{_rpmconfigdir}/brp-compress %{?_prefix}; %{_rpmconfigdir}/brp-strip %{__strip}; %{_rpmconfigdir}/brp-strip-static-archive %{__strip}; %{_rpmconfigdir}/brp-strip-comment-note %{__strip} %{__objdump}")

if [ -x "$psdk_rpmbuild" ]; then
    LD_LIBRARY_PATH="$libpath" RPM_CONFIGDIR="$rpm_configdir" \
        "$psdk_rpmbuild" -bb \
        --target "$ARCH" \
        "${RPM_MACROS[@]}" \
        --define "_topdir ${ROOT}/.rpmbuild" \
        --define "_tmpdir ${ROOT}/.rpmtmp" \
        --define "aurora_root ${ROOT}" \
        "${ROOT}/rpm/ru.lifeteo.yamusicrs.spec"
else
    rpmbuild -bb \
        --target "$ARCH" \
        "${RPM_MACROS[@]}" \
        --define "_topdir ${ROOT}/.rpmbuild" \
        --define "_tmpdir ${ROOT}/.rpmtmp" \
        --define "aurora_root ${ROOT}" \
        "${ROOT}/rpm/ru.lifeteo.yamusicrs.spec"
fi

RPM="$(find "${ROOT}/.rpmbuild/RPMS" -name '*.rpm' | head -1)"
[ -n "$RPM" ] || { echo "RPM не собрался" >&2; exit 1; }
echo "==> RPM: $RPM"

# --- подпись и валидация -----------------------------------------------------
KEY="${AURORA_KEY:-$HOME/AuroraProject/regular_key.pem}"
CERT="${AURORA_CERT:-$HOME/AuroraProject/regular_cert.pem}"

run_psdk() {
    local tool="$1"; shift
    LD_LIBRARY_PATH="$libpath" \
    OPENSSL_CONF="$psdk/etc/pki/tls/openssl.cnf" \
    OPENSSL_ENGINES="$psdk/usr/lib/engines-1.1" \
        "$tool" "$@"
}

if [ "${AURORA_SIGN:-1}" = "1" ] && [ -x "$sign_tool" ] && [ -f "$KEY" ] && [ -f "$CERT" ]; then
    echo "==> подпись"
    run_psdk "$sign_tool" sign --key "$KEY" --cert "$CERT" "$RPM" || \
        echo "!! подпись не удалась (см. сообщение выше)" >&2
else
    echo "==> подпись пропущена (нет $sign_tool, ключа или сертификата)"
fi

if [ -x "$validator" ]; then
    echo "==> rpm-validator -p regular"
    run_psdk "$validator" -p regular "$RPM" || echo "!! валидатор вернул ошибку" >&2
else
    echo "==> rpm-validator не найден, проверка пропущена"
fi

# --- установка и запуск в эмуляторе -----------------------------------------
if [ "${AURORA_INSTALL:-0}" = "1" ]; then
    command -v audb >/dev/null || { echo "Нужен audb: cargo install audb-client --version 0.4.2 --locked" >&2; exit 1; }
    echo "==> установка через audb"
    audb package install "$RPM"
    if [ "${AURORA_RUN:-0}" = "1" ]; then
        audb app launch ru.lifeteo.yamusicrs || true
    fi
fi
