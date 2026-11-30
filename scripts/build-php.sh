#!/usr/bin/env bash
# Builds the static PHP that speedyspec-server embeds (copied from packages/speedyspec-cli and extended).
#
# Downloads a pinned static-php-cli (`spc`) binary for the host, writes
# craft.yml from the version speedyspec-php pins (scripts/php-version.sh), and runs `spc craft`. The result
# is .php-build/buildroot with lib/libphp.a (embed SAPI) and bin/php-config.
# See docs/php-embed.md for why each setting is what it is.
#
# By default nothing outside the repository is installed or changed: missing
# build tools are reported with an install hint and the script fails. Set
# SPEEDYSPEC_ALLOW_HOST_INSTALL=1 to let `spc doctor --auto-fix` install them
# (Homebrew on macOS, the distro package manager on Linux); scripts/linux.sh
# and CI do, since they run in throwaway environments.
set -euo pipefail

repo="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
build_dir="$repo/.php-build"

# static-php-cli 2.8.5, the release tarballs on GitHub (released 2026-04-18). A release asset can't be replaced, so
# the URL is fixed; both checksums are checked anyway: the tarball's (as GitHub records it in the release) when it is
# fetched, and the spc binary's inside it before it is used. The nightly channel on dl.static-php.dev was pinned
# before; its files are rebuilt in place from upstream's main, so its checksums broke without notice.
spc_version="2.8.5"
spc_base_url="https://github.com/crazywhalecc/static-php-cli/releases/download/$spc_version"

case "$(uname -s)-$(uname -m)" in
    Darwin-arm64)
        spc_name="spc-macos-aarch64"
        spc_tarball_sha256="acf2f25d56d0cbf8e65aa82e5054fef555f7be7c5c38046c6e0819f266d83225"
        spc_sha256="f21cd8e5032a27000369470909fbe724fa81d7b41e1de35fa9288e6115a557e1" ;;
    Darwin-x86_64)
        spc_name="spc-macos-x86_64"
        spc_tarball_sha256="e8b798048f62ca4960764196543b60ae703f7174aa418824cf542aeec1d2cd6a"
        spc_sha256="c5f1ec6285fc259e4a081909183f1f458ffdfbf4ab05b097fc082bd21130d43c" ;;
    Linux-x86_64)
        spc_name="spc-linux-x86_64"
        spc_tarball_sha256="523ba4279c54c7a377156c0dd3a36adf92ee64b01e9a7f5e9e2ec084b8e458e5"
        spc_sha256="d1e8815bbf6b1c98324d3a0c93af3a40b9ba1e4a1af4021921d19d14b244afcd" ;;
    Linux-aarch64)
        spc_name="spc-linux-aarch64"
        spc_tarball_sha256="675a3840dcdc4ed041fe20eaa54310ce019a9984c1c03951df9ec66df5795213"
        spc_sha256="e82524fa737790c8189eb8211a53298e63ccd81b8b87f776c9fa45180d62c43b" ;;
    *) echo "build-php.sh: unsupported host $(uname -s)-$(uname -m)" >&2; exit 1 ;;
esac

# libsodium 1.0.22, which ext-sodium links and the Rust crypto port calls (one copy for both). spc would otherwise
# fetch whatever libsodium its source list resolves to at download time, so the build fetches this exact tarball
# itself, checks it, and hands it to spc. The checksum was checked against the release's minisign signature
# (libsodium's key RWQf6LRCGA9i53mlYecO4IzT51TGPpvWucNSCh1CBM0QTaLn73Y7GFO3). WordPress needs ext-sodium and the
# runtime refuses to start without it, so a build without this exact libsodium fails.
libsodium_version="1.0.22"
libsodium_url="https://download.libsodium.org/libsodium/releases/libsodium-$libsodium_version.tar.gz"
libsodium_sha256="adbdd8f16149e81ac6078a03aca6fc03b592b89ef7b5ed83841c086191be3349"

# libaom 3.14.1, the AV1 codec libavif encodes and decodes with (gd's AVIF support). spc 2.8.5 builds libaom from the
# tip of its git main, a branch that moves, and libaom 3.15 reworked the CMakeLists.txt block spc's
# libaom_posix_implict.patch edits, so fresh builds stopped extracting it. 3.14.1 is the newest release that patch
# applies to. Its checksum was checked against the release's signature (the AOMedia release signing key,
# B002F08B74A148DAA01F7123A48E86DB0B830498). A newer spc whose patch fits a newer libaom re-pins both together.
libaom_version="3.14.1"
libaom_url="https://storage.googleapis.com/aom-releases/libaom-$libaom_version.tar.gz"
libaom_sha256="44bf90dbd23e734d50e70a8c41c285193922938bd0d3bc2ee56764d181d55ef5"

# sha256_of, fetch_pinned, unpack_pinned and check_spc_libsodium.
# shellcheck source=lib/pinned-downloads.sh
source "$repo/scripts/lib/pinned-downloads.sh"

# The php-version file of the speedyspec-php crate Cargo resolved (crates.io, or a patched platform checkout).
php_version="$("$repo/scripts/php-version.sh")"

# The oldest macOS the binary runs on. Must match .cargo/config.toml, which sets
# it for the Rust side; it is part of the stamp so a change rebuilds PHP.
deployment_target=""
if [ "$(uname -s)" = "Darwin" ]; then
    export MACOSX_DEPLOYMENT_TARGET="${MACOSX_DEPLOYMENT_TARGET:-12.0}"
    deployment_target="$MACOSX_DEPLOYMENT_TARGET"
fi
# Every extension WordPress's Site Health checks for, plus what WordPress otherwise relies on
# (docs/superpowers/specs/2026-11-18-speedyspec-php-foundation-design.md, "The PHP build"). A hard requirement:
# if one will not build, stop; never drop it quietly.
extensions="bcmath,ctype,curl,dom,exif,fileinfo,filter,gd,iconv,imagick,intl,mbstring,mysqli,mysqlnd,opcache,openssl,pdo,pdo_mysql,pdo_sqlite,phar,session,simplexml,sodium,sqlite3,tokenizer,xml,xmlreader,xmlwriter,zip,zlib"
# gd's optional formats WordPress uses: JPEG, PNG, WebP, AVIF and FreeType fonts.
libs="libjpeg,libpng,libwebp,libavif,freetype"

# `cli` is built only because ext-php-rs's build script runs `php -i` to read
# the API version and thread safety. The CLI binary is never shipped.
#
# On Linux the CLI links static-pie with --export-dynamic. Exporting libstdc++'s
# thread-local std::__once_call leaves R_X86_64_TPOFF64 relocations that musl's
# static-pie startup never applies, so ICU's first std::call_once jumps to garbage
# and every intl call that loads ICU data crashes (x86_64 only; aarch64's linker
# resolves them). --exclude-libs,ALL keeps static archives' symbols out of the
# export list. spc puts EXTRA_CFLAGS on the CLI's link line, so the flag rides
# there; the rest is spc's Linux default.
extra_env=""
if [ "$(uname -s)" = "Linux" ]; then
    extra_env='extra-env:
  SPC_CMD_VAR_PHP_MAKE_EXTRA_CFLAGS: "-g -fstack-protector-strong -fno-ident -fPIE -fPIC -Os -Wl,--exclude-libs,ALL"'
fi
mkdir -p "$build_dir"
libsodium_tarball="$build_dir/pinned/libsodium-$libsodium_version.tar.gz"
libaom_tarball="$build_dir/pinned/libaom-$libaom_version.tar.gz"
cat > "$repo/craft.yml" <<EOF
# Generated by scripts/build-php.sh from speedyspec-php's php-version. Do not edit by hand.
php-version: "$php_version"
extensions: "$extensions"
libs: "$libs"
sapi:
  - embed
  - cli
# craft must not run spc doctor --auto-fix, which installs host packages;
# build-php.sh checks the tools itself (see SPEEDYSPEC_ALLOW_HOST_INSTALL).
craft-options:
  doctor: false
# The pinned libsodium and libaom, fetched and checked by build-php.sh (see libsodium_sha256, libaom_sha256).
download-options:
  custom-url:
    - "libsodium:file://$libsodium_tarball"
    - "libaom:file://$libaom_tarball"
EOF
if [ -n "$extra_env" ]; then
    printf '%s\n' "$extra_env" >> "$repo/craft.yml"
fi

# A buildroot made from this exact craft.yml by this exact spc is reused (CI
# restores it from cache); anything else, a re-pinned spc included, is rebuilt.
stamp="$build_dir/buildroot/.craft.yml"
stamp_content="$(cat "$repo/craft.yml")
# spc: $spc_name $spc_version sha256=$spc_sha256
# macOS deployment target: ${deployment_target:-none}
# libsodium: $libsodium_version sha256=$libsodium_sha256
# libaom: $libaom_version sha256=$libaom_sha256"

# Fails unless the buildroot has ext-sodium on the pinned libsodium: the archive, its link flag, and the version
# PHP reports.
check_sodium() {
    local lib="$build_dir/buildroot/lib/libsodium.a" got
    if [ ! -f "$lib" ]; then
        echo "build-php.sh: sodium: $lib was not produced; ext-sodium is required" >&2
        exit 1
    fi
    if ! grep -Eq '(^|[[:space:]])-lsodium([[:space:]]|$)' "$build_dir/buildroot/link-flags.txt"; then
        echo "build-php.sh: sodium: link-flags.txt has no -lsodium; ext-sodium is required" >&2
        exit 1
    fi
    got="$("$build_dir/buildroot/bin/php" -n -r 'echo extension_loaded("sodium") ? SODIUM_LIBRARY_VERSION : "none";')"
    if [ "$got" != "$libsodium_version" ]; then
        echo "build-php.sh: sodium: expected libsodium $libsodium_version, PHP reports $got" >&2
        exit 1
    fi
}
# FFmpeg (media metadata) links this PHP's libz.a, so it is built from here, after PHP, in both the up-to-date and the
# fresh path. It keeps its own stamp and skips work when nothing changed.
build_ffmpeg() {
    SPEEDYSPEC_PHP_PREFIX="$build_dir/buildroot" SPEEDYSPEC_FFMPEG_DIR="$build_dir/ffmpeg" "$repo/scripts/build-ffmpeg.sh"
}

if [ -f "$build_dir/buildroot/lib/libphp.a" ] && [ -f "$stamp" ] \
    && [ "$(cat "$stamp")" = "$stamp_content" ]; then
    check_sodium
    echo "build-php.sh: $build_dir/buildroot is up to date"
    build_ffmpeg
    exit 0
fi

# Read-only check for the host tools static-php-cli needs (the commands its
# `spc doctor` checks for). Fails with an install hint instead of installing.
preflight() {
    local missing=() tools cmd bison_ok=""
    case "$(uname -s)" in
        Darwin) tools="curl make re2c flex git autoconf automake tar libtool unzip xz gzip bzip2 cmake glibtoolize" ;;
        *)      tools="curl make re2c flex git autoconf automake tar unzip xz gzip bzip2 cmake gcc g++ patch libtoolize perl which" ;;
    esac
    for cmd in $tools; do
        command -v "$cmd" >/dev/null 2>&1 || missing+=("$cmd")
    done
    # PHP needs bison 3+. macOS ships 2.3; Homebrew's bison is keg-only, and
    # spc looks in its keg directory too.
    for cmd in "$(command -v bison || true)" /opt/homebrew/opt/bison/bin/bison /usr/local/opt/bison/bin/bison; do
        if [ -n "$cmd" ] && [ -x "$cmd" ] && "$cmd" --version 2>/dev/null | head -1 | grep -Eq ' [3-9]\.'; then
            bison_ok=1
            break
        fi
    done
    [ -n "$bison_ok" ] || missing+=("bison>=3")

    if [ "${#missing[@]}" -gt 0 ]; then
        echo "build-php.sh: missing build tools: ${missing[*]}" >&2
        case "$(uname -s)" in
            Darwin) echo "  install with: brew install autoconf automake bison bzip2 cmake flex git libtool make re2c xz" >&2 ;;
            *)      echo "  install them with your package manager, or run the build in a container: scripts/linux.sh scripts/build-php.sh" >&2 ;;
        esac
        echo "  or rerun with SPEEDYSPEC_ALLOW_HOST_INSTALL=1 to let spc install them on this machine" >&2
        exit 1
    fi
}

if [ "${SPEEDYSPEC_ALLOW_HOST_INSTALL:-}" != "1" ]; then
    preflight
fi

spc="$build_dir/spc"
spc_tarball="$build_dir/pinned/$spc_name-$spc_version.tar.gz"

if [ ! -x "$spc" ] || [ "$(sha256_of "$spc")" != "$spc_sha256" ]; then
    if [ ! -f "$spc_tarball" ] || [ "$(sha256_of "$spc_tarball")" != "$spc_tarball_sha256" ]; then
        fetch_pinned "$spc_base_url/$spc_name.tar.gz" "$spc_tarball_sha256" "$spc_tarball" "$spc_name-$spc_version.tar.gz"
    fi
    unpack_pinned "$spc_tarball" spc "$spc_sha256" "$spc" "$spc_name-$spc_version.tar.gz"
fi

if [ ! -f "$libsodium_tarball" ] || [ "$(sha256_of "$libsodium_tarball")" != "$libsodium_sha256" ]; then
    fetch_pinned "$libsodium_url" "$libsodium_sha256" "$libsodium_tarball" "libsodium-$libsodium_version.tar.gz"
fi
if [ ! -f "$libaom_tarball" ] || [ "$(sha256_of "$libaom_tarball")" != "$libaom_sha256" ]; then
    fetch_pinned "$libaom_url" "$libaom_sha256" "$libaom_tarball" "libaom-$libaom_version.tar.gz"
fi

cd "$build_dir"
if [ "${SPEEDYSPEC_ALLOW_HOST_INSTALL:-}" = "1" ]; then
    "$spc" doctor --auto-fix
elif ! ls "$build_dir"/pkgroot/*/bin/pkg-config >/dev/null 2>&1; then
    # spc looks for pkg-config only in its own .php-build/pkgroot, whatever is on PATH, so it builds one there
    # (inside the repo).
    "$spc" install-pkg pkg-config
fi
"$spc" craft "$repo/craft.yml"

if [ ! -f "$build_dir/buildroot/lib/libphp.a" ]; then
    echo "build-php.sh: $build_dir/buildroot/lib/libphp.a was not produced" >&2
    exit 1
fi

# `php-config --libs` omits libraries that spc's dependencies need (libxml2,
# libiconv, macOS frameworks), so record spc's own list for build.rs.
"$spc" spc-config "$extensions" --with-libs="$libs" --libs --no-motd > "$build_dir/buildroot/link-flags.txt"

check_sodium
check_spc_libsodium "$build_dir/downloads" "$libsodium_version" "$libsodium_sha256"

printf '%s\n' "$stamp_content" > "$stamp"
echo "build-php.sh: built PHP $("$build_dir/buildroot/bin/php-config" --version) in $build_dir/buildroot"
build_ffmpeg
