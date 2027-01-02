#!/usr/bin/env bash
# Repackage a finished PIC AppImage as .deb, .rpm and Arch packages.
# Nothing is compiled: the AppImage's own files are installed under /opt/pic.
# For releases use the GitHub-built AppImage; one built on Fedora needs
# Fedora's newer glibc, and the packages inherit that requirement.
set -Eeuo pipefail

ROOT="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.." && pwd -P)"
APP_ID="io.github.froggy744.PIC"
NFPM="${PIC_NFPM:-nfpm}"
DIST_DIR="${PIC_DIST_DIR:-$ROOT/dist}"
FORMATS="deb rpm archlinux"
APPIMAGE=""
VERSION=""
# Ubuntu 24.04's glibc, the same ceiling appimage-release.yml enforces.
MAX_GLIBC="2.39"
ALLOW_NEW_GLIBC=0

die() { printf 'ERROR: %s\n' "$*" >&2; exit 1; }
usage() {
    cat <<'HELP'
Usage: scripts/build-native-packages.sh --appimage FILE --version X.Y.Z [options]

  --format FORMAT   deb, rpm or archlinux (default: all three)
  --dist DIR        output folder (default: dist/)
  --allow-new-glibc package an AppImage that needs glibc newer than 2.39,
                    e.g. one built on Fedora; for local tests, not releases

Needs nFPM (https://nfpm.goreleaser.com) in PATH, or PIC_NFPM=/path/to/nfpm.
The AppImage is executed only to unpack itself.
HELP
}

while (($#)); do
    case "$1" in
        --appimage|--version|--format|--dist)
            (($# >= 2)) || die "$1 needs a value."
            case "$1" in
                --appimage) APPIMAGE="$2" ;;
                --version) VERSION="$2" ;;
                --format) FORMATS="$2" ;;
                --dist) DIST_DIR="$2" ;;
            esac
            shift 2 ;;
        --allow-new-glibc) ALLOW_NEW_GLIBC=1; shift ;;
        -h|--help) usage; exit 0 ;;
        *) usage >&2; die "Unknown option: $1" ;;
    esac
done

[[ -f "$APPIMAGE" ]] || die "AppImage not found: ${APPIMAGE:-(--appimage is required)}"
# Hyphens mean different things to each package manager, so refuse them.
[[ "$VERSION" =~ ^[0-9]+(\.[0-9]+)*$ ]] || die "--version must look like 1.0.5"
for format in $FORMATS; do
    case "$format" in deb|rpm|archlinux) ;; *) die "Unknown format: $format" ;; esac
done
command -v "$NFPM" >/dev/null || die "nFPM not found. Install it or set PIC_NFPM."
command -v readelf >/dev/null || die "readelf not found (binutils)."
[[ "$(readelf -h "$APPIMAGE" | sed -n 's/.*Machine: *//p')" == *X86-64* ]] || \
    die "Only x86_64 AppImages are supported."

APPIMAGE="$(realpath -- "$APPIMAGE")"
WORK="$(mktemp -d)"
trap 'printf "ERROR: failed at line %s\n" "$LINENO" >&2' ERR
trap 'rm -rf -- "$WORK"' EXIT
mkdir -p "$DIST_DIR"
DIST_DIR="$(realpath -- "$DIST_DIR")"

cp -- "$APPIMAGE" "$WORK/pic.AppImage"
chmod +x "$WORK/pic.AppImage"
(cd "$WORK" && ./pic.AppImage --appimage-extract >/dev/null) || die "Could not unpack the AppImage."
APPDIR="$WORK/squashfs-root"
for required in usr/bin/pic-rs usr/libexec/pic-rs usr/share/pic-rs/themes \
    usr/share/pic-rs/images "usr/share/applications/$APP_ID.desktop" \
    "usr/share/metainfo/$APP_ID.metainfo.xml" \
    "usr/share/icons/hicolor/256x256/apps/$APP_ID.png"; do
    [[ -e "$APPDIR/$required" ]] || die "Not a PIC AppImage, missing: $required"
done
# AppImage extraction follows the caller's umask and leaves private folders.
chmod -R u+rwX,go+rX,go-w "$APPDIR"
# These packages are not AppImages: no manager may update them as one.
sed -i '/^X-AppImage-/d' "$APPDIR/usr/share/applications/$APP_ID.desktop"

cat > "$WORK/launcher" <<'LAUNCHER'
#!/bin/sh
# PIC starts inside its resource folder, so make file arguments absolute first.
set -eu
count=$#
while [ "$count" -gt 0 ]; do
    argument=$1
    shift
    case $argument in
        /*|-*|*://*) ;;
        *) if [ -e "$argument" ]; then argument=$PWD/$argument; fi ;;
    esac
    set -- "$@" "$argument"
    count=$((count - 1))
done
APPDIR=/opt/pic exec /opt/pic/usr/bin/pic-rs "$@"
LAUNCHER

# Libraries the AppImage expects from the host: soname, Debian, Arch package.
# RPM depends on the soname itself.
HOST_LIBRARIES="
ld-linux-x86-64.so.2 libc6 glibc
libc.so.6 libc6 glibc
libm.so.6 libc6 glibc
libresolv.so.2 libc6 glibc
libdl.so.2 libc6 glibc
libpthread.so.0 libc6 glibc
librt.so.1 libc6 glibc
libutil.so.1 libc6 glibc
libgcc_s.so.1 libgcc-s1 gcc-libs
libstdc++.so.6 libstdc++6 gcc-libs
libcom_err.so.2 libcom-err2 e2fsprogs
libmount.so.1 libmount1 util-linux-libs
libdrm.so.2 libdrm2 libdrm
libEGL.so.1 libegl1 libglvnd
libGL.so.1 libgl1 libglvnd
libGLESv2.so.2 libgles2 libglvnd
libGLX.so.0 libglx0 libglvnd
libgbm.so.1 libgbm1 mesa
libfontconfig.so.1 libfontconfig1 fontconfig
libfreetype.so.6 libfreetype6 freetype2
libfribidi.so.0 libfribidi0 fribidi
libgmp.so.10 libgmp10 gmp
libharfbuzz.so.0 libharfbuzz0b harfbuzz
libwayland-client.so.0 libwayland-client0 wayland
libX11.so.6 libx11-6 libx11
libX11-xcb.so.1 libx11-xcb1 libx11
libxcb.so.1 libxcb1 libxcb
libz.so.1 zlib1g zlib
libexpat.so.1 libexpat1 expat
libgpg-error.so.0 libgpg-error0 libgpg-error
libp11-kit.so.0 libp11-kit0 libp11-kit
libasound.so.2 libasound2t64 alsa-lib
libpulse-simple.so.0 libpulse0 libpulse
libpulse.so.0 libpulse0 libpulse
"

mapfile -d '' elf_files < <(find "$APPDIR/usr" -type f -print0)
dynamic="$(readelf -dW "${elf_files[@]}" 2>/dev/null || true)"
bundled="$(find "$APPDIR/usr/lib" -printf '%f\n')"
# These are opened at run time and never appear as NEEDED. With libEGL but
# without libGLESv2, PIC stops at startup. libpulse-simple plays the
# screensaver's music.
needed="$(
    { sed -n 's/.*(NEEDED).*\[\(.*\)\]/\1/p' <<<"$dynamic"
      printf '%s\n' libGL.so.1 libEGL.so.1 libGLESv2.so.2 libfontconfig.so.1 \
          libpulse-simple.so.0; } | sort -u |
        grep -vxFf <(printf '%s\n' "$bundled")
)"
glibc="$({ readelf -VW "${elf_files[@]}" 2>/dev/null || true; } | grep -oE 'GLIBC_[0-9]+\.[0-9]+' |
    sed 's/GLIBC_//' | sort -Vu | tail -n1)"
[[ -n "$glibc" ]] || die "Could not determine the required glibc version."
# A newer glibc would make the .deb uninstallable on Ubuntu 24.04.
if [[ "$(printf '%s\n' "$MAX_GLIBC" "$glibc" | sort -V | tail -n1)" != "$MAX_GLIBC" ]]; then
    ((ALLOW_NEW_GLIBC)) || die "This AppImage needs glibc $glibc, newer than $MAX_GLIBC: \
its packages will not install on Ubuntu 24.04. Use the AppImage \
built by GitHub, or pass --allow-new-glibc for a local test package."
    printf 'WARNING: packages need glibc %s; for local tests only, do not publish.\n' "$glibc" >&2
fi

# Without the desktop schemas GTK has no text DPI on Wayland and libadwaita's
# sidebar widths become 0.
deb=("libc6 (>= $glibc)" shared-mime-info hicolor-icon-theme gsettings-desktop-schemas)
rpm=("glibc >= $glibc" shared-mime-info hicolor-icon-theme gsettings-desktop-schemas)
# Arch's fontconfig installs no font; without one PIC falls back to Scrapbook's.
arch=("glibc>=$glibc" shared-mime-info hicolor-icon-theme gsettings-desktop-schemas ttf-font)
while read -r soname; do
    entry="$(awk -v name="$soname" '$1 == name { print $2, $3 }' <<<"$HOST_LIBRARIES")"
    # An unlisted library must not silently become a missing dependency.
    [[ -n "$entry" ]] || die "No package known for host library $soname; add it to HOST_LIBRARIES."
    read -r deb_package arch_package <<<"$entry"
    [[ "$deb_package" == libc6 ]] && continue
    deb+=("$deb_package")
    arch+=("$arch_package")
    rpm+=("${soname}()(64bit)")
done <<<"$needed"

yaml_list() { printf '%s\n' "$@" | sort -u | sed 's/.*/      - "&"/'; }

cat > "$WORK/nfpm.yaml" <<YAML
name: pic-rs
arch: amd64
platform: linux
version: "$VERSION"
version_schema: none
release: "1"
section: graphics
priority: optional
maintainer: "Petrus Rademeyer <froggy744@users.noreply.github.com>"
description: |
  Fast local photo manager inspired by Picasa and iPhoto
  Browse, organise and edit your own photo collection.
homepage: https://github.com/froggy744/PIC
license: MIT
contents:
  # RPM removes only folders it owns, so list the ones tree entries leave out.
  - dst: /opt/pic
    type: dir
    file_info: { mode: 0755 }
  - dst: /usr/share/licenses/pic-rs
    type: dir
    file_info: { mode: 0755 }
  - src: "$APPDIR/usr"
    dst: /opt/pic/usr
    type: tree
  - src: "$WORK/launcher"
    dst: /usr/bin/pic-rs
    file_info: { mode: 0755 }
  - src: "$APPDIR/usr/share/applications/$APP_ID.desktop"
    dst: /usr/share/applications/$APP_ID.desktop
    file_info: { mode: 0644 }
  - src: "$APPDIR/usr/share/metainfo/$APP_ID.metainfo.xml"
    dst: /usr/share/metainfo/$APP_ID.metainfo.xml
    file_info: { mode: 0644 }
  - src: "$APPDIR/usr/share/icons/hicolor/256x256/apps/$APP_ID.png"
    dst: /usr/share/icons/hicolor/256x256/apps/$APP_ID.png
    file_info: { mode: 0644 }
  - src: "$ROOT/LICENSE"
    dst: /usr/share/licenses/pic-rs/LICENSE
    file_info: { mode: 0644 }
overrides:
  deb:
    depends:
$(yaml_list "${deb[@]}")
  rpm:
    depends:
$(yaml_list "${rpm[@]}")
  archlinux:
    depends:
$(yaml_list "${arch[@]}")
YAML

printf 'Requires glibc %s or newer\n' "$glibc"
for format in $FORMATS; do
    "$NFPM" package --config "$WORK/nfpm.yaml" --packager "$format" --target "$DIST_DIR"
done
