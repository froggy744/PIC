#!/usr/bin/env bash
# Build PIC's ARM64 .deb for Debian 13 (trixie) on an x86_64 computer (#334).
# Cross-compiles PIC in a throwaway Debian 13 container (rootless
# podman); nothing is emulated and nothing is installed on this computer.
# Unlike the amd64 .deb, which carries Ubuntu's GTK from the AppImage, this one
# uses the system's own GTK and libadwaita, so it is small. Tested on Debian 13
# only.
set -Eeuo pipefail

ROOT="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.." && pwd -P)"
IMAGE=docker.io/library/debian:trixie
VERSION=""
DIST_DIR=""
SOURCE=""

die() { printf 'ERROR: %s\n' "$*" >&2; exit 1; }
usage() {
    cat <<'HELP'
Usage: scripts/build-arm64-deb.sh --version X.Y.Z [--dist DIR] [--source DIR]

  --version X.Y.Z   package version, numbers and dots only; must be higher
                    than the installed one or apt will not update it
  --dist DIR        output folder (default: dist/vX.Y.Z-packages)
  --source DIR      build this Git checkout as it is now, with its uncommitted
                    changes (PIC-build-linux-one-script.sh uses this)

Without --source it builds the last commit and leaves uncommitted changes out.
Needs podman and an
internet connection. Works in TMPDIR (default /tmp), which needs several GB
free. Runs no tests.
HELP
}

while (($#)); do
    case "$1" in
        --version|--dist|--source)
            (($# >= 2)) || die "$1 needs a value."
            case "$1" in
                --version) VERSION="$2" ;;
                --dist) DIST_DIR="$2" ;;
                --source) SOURCE="$2" ;;
            esac
            shift 2 ;;
        -h|--help) usage; exit 0 ;;
        *) usage >&2; die "Unknown option: $1" ;;
    esac
done

# Fail before the long build, not after it.
[[ "$VERSION" =~ ^[0-9]+(\.[0-9]+)*$ ]] || die "--version must look like 1.0.9.3"
[[ "$(uname -m)" == x86_64 ]] || die "This script cross-compiles from x86_64."
DIST_DIR="${DIST_DIR:-$ROOT/dist/v$VERSION-packages}"
DEB="pic-rs_$VERSION-1_arm64.deb"
[[ ! -e "$DIST_DIR/$DEB" ]] || die "Already exists: $DIST_DIR/$DEB. Use a higher version."
for tool in podman git; do
    command -v "$tool" >/dev/null || die "$tool not found."
done
if [[ -n "$SOURCE" ]]; then
    SOURCE="$(git -C "$SOURCE" rev-parse --show-toplevel)" || die "--source needs a Git checkout."
elif [[ -n "$(git -C "$ROOT" status --porcelain --untracked-files=no)" ]]; then
    printf 'WARNING: uncommitted changes are NOT in this build.\n' >&2
fi

WORK="$(mktemp -d)"
CONTAINER="pic-arm64-deb-$$"
cleanup() {
    podman rm -f "$CONTAINER" >/dev/null 2>&1 || true
    rm -rf -- "$WORK"
}
trap cleanup EXIT
trap 'exit 130' INT TERM

# Mount a private clone: :Z relabels what it mounts, so never mount the checkout.
git clone -q "${SOURCE:-$ROOT}" "$WORK/src"
if [[ -n "$SOURCE" ]]; then
    # Bring the clone to the state of the checkout: changed, new, then deleted.
    { git -C "$SOURCE" diff HEAD --name-only --no-renames --diff-filter=d -z
      git -C "$SOURCE" ls-files --others --exclude-standard -z
    } | tar -C "$SOURCE" --null --verbatim-files-from -T - -cf - | tar -C "$WORK/src" -xf -
    git -C "$SOURCE" diff HEAD --name-only --no-renames --diff-filter=D -z |
        (cd "$WORK/src" && xargs -0 -r rm -f --)
fi
mkdir "$WORK/out"
printf 'Building %s\n' "$(git -C "$WORK/src" log --oneline -1)"

cat > "$WORK/inside.sh" <<'INSIDE'
#!/bin/bash
set -euo pipefail
version=$1 deb=$2
app_id=io.github.froggy744.PIC
triple=aarch64-linux-gnu
export DEBIAN_FRONTEND=noninteractive HOME=/root

# Compilers and tools run here (amd64); the libraries PIC links are arm64.
echo force-unsafe-io > /etc/dpkg/dpkg.cfg.d/speed
dpkg --add-architecture arm64
{ apt-get update -qq && apt-get install -y -qq --no-install-recommends \
    build-essential gcc-$triple g++-$triple mold cmake nasm pkg-config \
    curl git ca-certificates python3 dpkg-dev libglib2.0-dev-bin libglib2.0-bin \
    libc6-dev:arm64 libgtk-4-dev:arm64 libadwaita-1-dev:arm64 \
    libsmbclient-dev:arm64 libnfs-dev:arm64 \
    libgstreamer1.0-dev:arm64 libgstreamer-plugins-base1.0-dev:arm64
} >/tmp/apt.log 2>&1 || { tail -30 /tmp/apt.log; exit 1; }

# Debian 13's Rust (1.85) is older than third-party/rawler needs.
curl -fsSL -o /tmp/rustup-init \
    https://static.rust-lang.org/rustup/dist/x86_64-unknown-linux-gnu/rustup-init
chmod +x /tmp/rustup-init
/tmp/rustup-init -y -q --profile minimal --default-toolchain stable \
    --target aarch64-unknown-linux-gnu >/tmp/rustup.log 2>&1 || { cat /tmp/rustup.log; exit 1; }
. /root/.cargo/env

cd /src
git config --global --add safe.directory /src
# .cargo/config.toml names clang for x86_64, which here only links build scripts.
export CARGO_TARGET_X86_64_UNKNOWN_LINUX_GNU_LINKER=gcc
export CARGO_TARGET_AARCH64_UNKNOWN_LINUX_GNU_LINKER=$triple-gcc
export PKG_CONFIG_ALLOW_CROSS=1
export PKG_CONFIG_LIBDIR=/usr/lib/$triple/pkgconfig:/usr/share/pkgconfig
cargo build --release --locked --target aarch64-unknown-linux-gnu

pkg=/tmp/pkg prefix=/tmp/pkg/opt/pic/usr
install -Dm755 target/aarch64-unknown-linux-gnu/release/pic-rs "$prefix/libexec/pic-rs"
$triple-strip --strip-debug "$prefix/libexec/pic-rs"
bash scripts/install-runtime-files.sh /src "$prefix/share/pic-rs"
install -Dm644 icon/pic-256.png "$pkg/usr/share/icons/hicolor/256x256/apps/$app_id.png"
install -Dm644 LICENSE "$pkg/usr/share/doc/pic-rs/copyright"

# The same argument handling as the launcher in build-native-packages.sh, which
# also explains APPDIR: PIC recognises an installed package by it.
install -d "$pkg/usr/bin"
cat > "$pkg/usr/bin/pic-rs" <<'LAUNCHER'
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
cd /opt/pic/usr/share/pic-rs
APPDIR=/opt/pic exec /opt/pic/usr/libexec/pic-rs "$@"
LAUNCHER
chmod 755 "$pkg/usr/bin/pic-rs"

# Same entry as write_desktop_file in PIC-build-linux-one-script.sh.
install -d "$pkg/usr/share/applications" "$pkg/usr/share/metainfo"
cat > "$pkg/usr/share/applications/$app_id.desktop" <<DESKTOP
[Desktop Entry]
Type=Application
Name=PIC — Personal Image Catalogue
Comment=Fast local photo manager inspired by Picasa and iPhoto
Exec=pic-rs %F
Icon=$app_id
Terminal=false
StartupNotify=true
Categories=Graphics;Photography;
MimeType=image/jpeg;image/png;image/webp;image/gif;image/tiff;image/bmp;image/avif;image/heif;
DESKTOP
python3 - "$version" "$pkg/usr/share/metainfo/$app_id.metainfo.xml" <<'METAINFO'
import sys
import xml.etree.ElementTree as ET
version, destination = sys.argv[1:]
tree = ET.parse('/src/resources/io.github.froggy744.PIC.metainfo.xml')
tree.getroot().find('releases/release').set('version', version)
tree.write(destination, encoding='utf-8', xml_declaration=True)
METAINFO

# Linked libraries come from the program itself. The rest is opened while PIC
# runs, or is data GTK needs; see HOST_LIBRARIES in build-native-packages.sh.
mkdir -p /tmp/deps/debian
printf 'Source: pic-rs\n\nPackage: pic-rs\nArchitecture: arm64\n' > /tmp/deps/debian/control
linked="$(cd /tmp/deps && DEB_HOST_ARCH=arm64 dpkg-shlibdeps -O "$prefix/libexec/pic-rs" |
    sed -n 's/^shlibs:Depends=//p')"
[[ -n "$linked" ]] || { echo "Could not read the linked libraries."; exit 1; }
runtime="libgl1, libegl1, libgles2, libfontconfig1, libpulse0, librsvg2-common, \
adwaita-icon-theme, dconf-gsettings-backend, gsettings-desktop-schemas, \
shared-mime-info, hicolor-icon-theme, gstreamer1.0-plugins-base, \
gstreamer1.0-gl, gstreamer1.0-plugins-good, gstreamer1.0-plugins-bad, \
gstreamer1.0-libav"

chmod -R u+rwX,go+rX,go-w "$pkg"
install -d "$pkg/DEBIAN"
(cd "$pkg" && find opt usr -type f -print0 | sort -z | xargs -0 md5sum) > "$pkg/DEBIAN/md5sums"
cat > "$pkg/DEBIAN/control" <<CONTROL
Package: pic-rs
Version: $version-1
Section: graphics
Priority: optional
Architecture: arm64
Maintainer: Petrus Rademeyer <froggy744@users.noreply.github.com>
Installed-Size: $(du -sk --exclude=DEBIAN "$pkg" | cut -f1)
Depends: $linked, $runtime
Homepage: https://github.com/froggy744/PIC
Description: Fast local photo manager inspired by Picasa and iPhoto
 Browse, organise and edit your own photo collection.
CONTROL
dpkg-deb --root-owner-group --build "$pkg" "/out/$deb"
INSIDE

podman run --rm --init --name "$CONTAINER" \
    -v "$WORK/src:/src:Z" -v "$WORK/out:/out:Z" -v "$WORK/inside.sh:/inside.sh:ro,Z" \
    "$IMAGE" bash /inside.sh "$VERSION" "$DEB"

[[ -s "$WORK/out/$DEB" ]] || die "The package was not written: $DEB"
mkdir -p "$DIST_DIR"
cp -- "$WORK/out/$DEB" "$DIST_DIR/"
printf '\nReady: %s\n' "$DIST_DIR/$DEB"
