#!/usr/bin/env bash
# Install, start and uninstall PIC's .deb, .rpm and Arch packages in throwaway
# Ubuntu 24.04, Fedora 44 and Arch containers (rootless podman).
# Each run uses a private Xvfb screen, a temporary HOME and its own D-Bus
# session, so the host's library and desktop are never touched.
set -Eeuo pipefail

ROOT="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.." && pwd -P)"
PKG_DIR=""
DISTROS="ubuntu fedora arch"
OUT_DIR="$ROOT/reports/package-tests"
WAIT_SECONDS=25

die() { printf 'ERROR: %s\n' "$*" >&2; exit 1; }
usage() {
    cat <<'HELP'
Usage: scripts/test-native-packages.sh --packages DIR [options]

  --packages DIR   folder with the pic-rs .deb, .rpm and .pkg.tar.zst
  --distro NAMES   ubuntu, fedora and/or arch (default: all three)
  --out DIR        screenshots and logs (default: reports/package-tests/)

Needs rootless podman. Pulls ubuntu:24.04, fedora:44 and archlinux:latest.
For each distro: install the package, open a photo, check that the PIC window
appears and the log has no panic or critical error, save a screenshot,
uninstall, and check that /usr/bin/pic-rs and /opt/pic are gone.
HELP
}

while (($#)); do
    case "$1" in
        --packages|--distro|--out)
            (($# >= 2)) || die "$1 needs a value."
            case "$1" in
                --packages) PKG_DIR="$2" ;;
                --distro) DISTROS="$2" ;;
                --out) OUT_DIR="$2" ;;
            esac
            shift 2 ;;
        -h|--help) usage; exit 0 ;;
        *) usage >&2; die "Unknown option: $1" ;;
    esac
done

[[ -d "$PKG_DIR" ]] || die "Package folder not found: ${PKG_DIR:-(--packages is required)}"
command -v podman >/dev/null || die "podman not found."

declare -A IMAGE=(
    [ubuntu]=docker.io/library/ubuntu:24.04
    [fedora]=registry.fedoraproject.org/fedora:44
    [arch]=docker.io/library/archlinux:latest
)
declare -A PATTERN=(
    [ubuntu]='pic-rs_*_amd64.deb'
    [fedora]='pic-rs-*.x86_64.rpm'
    [arch]='pic-rs-*-x86_64.pkg.tar.zst'
)

mkdir -p "$OUT_DIR"
OUT_DIR="$(realpath -- "$OUT_DIR")"
# Mount a private copy: :Z relabels what it mounts, so never mount the checkout.
WORK="$(mktemp -d)"
trap 'rm -rf -- "$WORK"' EXIT
mkdir -p "$WORK/pkgs" "$WORK/out"
cp -- "$ROOT/icon/pic-1024.png" "$WORK/test.png"

cat > "$WORK/inside.sh" <<'INSIDE'
#!/bin/sh
set -u
distro=$1 package=/pkgs/$2 wait=$3
fail() { echo "[$distro] FAIL: $*"; exit 1; }
case $distro in
  ubuntu) export DEBIAN_FRONTEND=noninteractive
          apt-get update -qq >/tmp/install.log 2>&1
          apt-get install -y -qq "$package" xvfb x11-utils imagemagick dbus >>/tmp/install.log 2>&1 ;;
  fedora) dnf install -y -q "$package" xorg-x11-server-Xvfb xwininfo ImageMagick dbus-daemon >/tmp/install.log 2>&1 ;;
  arch)   pacman -Syu --noconfirm >/tmp/install.log 2>&1 &&
          pacman -U --noconfirm "$package" >>/tmp/install.log 2>&1 &&
          pacman -S --noconfirm --needed xorg-server-xvfb xorg-xwininfo imagemagick >>/tmp/install.log 2>&1 ;;
esac || { tail -20 /tmp/install.log; fail "install"; }
command -v pic-rs >/dev/null || fail "pic-rs not on PATH after install"
echo "[$distro] installed $(basename "$package")"

export HOME=/tmp/home XDG_RUNTIME_DIR=/tmp/xdg DISPLAY=:99 GSK_RENDERER=cairo LIBGL_ALWAYS_SOFTWARE=1 NO_AT_BRIDGE=1
mkdir -p "$HOME/Pictures" "$XDG_RUNTIME_DIR" && chmod 700 "$XDG_RUNTIME_DIR"
cp /test.png "$HOME/Pictures/test.png"
Xvfb :99 -screen 0 1920x1080x24 >/dev/null 2>&1 &
sleep 2
# A relative photo argument also checks the launcher's path handling.
cd "$HOME/Pictures"
dbus-run-session -- pic-rs test.png >/out/$distro.log 2>&1 &
pic=$!
sleep "$wait"
kill -0 "$pic" 2>/dev/null || { tail -20 /out/$distro.log; fail "PIC exited within $wait s"; }
xwininfo -root -tree | grep -q '"PIC"' || fail "no PIC window"
import -window root /out/$distro.png 2>/dev/null || echo "[$distro] (no screenshot)"
if grep -qiE 'panick|CRITICAL' /out/$distro.log; then
    grep -iE 'panick|CRITICAL' /out/$distro.log | head -5; fail "panic or critical error in log"
fi
echo "[$distro] PIC window open after $wait s, log clean"
kill "$pic" 2>/dev/null; sleep 2

case $distro in
  ubuntu) apt-get remove -y -qq pic-rs >/dev/null 2>&1 ;;
  fedora) dnf remove -y -q pic-rs >/dev/null 2>&1 ;;
  arch)   pacman -R --noconfirm pic-rs >/dev/null 2>&1 ;;
esac || fail "uninstall"
[ ! -e /usr/bin/pic-rs ] && [ ! -e /opt/pic ] || fail "files left after uninstall"
echo "[$distro] uninstalled cleanly"
echo "[$distro] PASS"
INSIDE

failed=()
for distro in $DISTROS; do
    [[ -n "${IMAGE[$distro]:-}" ]] || die "Unknown distro: $distro"
    mapfile -t found < <(find "$PKG_DIR" -maxdepth 1 -name "${PATTERN[$distro]}" -printf '%f\n')
    ((${#found[@]} == 1)) || die "Expected one ${PATTERN[$distro]} in $PKG_DIR, found ${#found[@]}."
    cp -- "$PKG_DIR/${found[0]}" "$WORK/pkgs/"
    printf '\n== %s (%s)\n' "$distro" "${IMAGE[$distro]}"
    if ! podman run --rm --pull=newer \
        -v "$WORK/pkgs:/pkgs:ro,Z" -v "$WORK/test.png:/test.png:ro,Z" \
        -v "$WORK/inside.sh:/inside.sh:ro,Z" -v "$WORK/out:/out:Z" \
        "${IMAGE[$distro]}" sh /inside.sh "$distro" "${found[0]}" "$WAIT_SECONDS"; then
        failed+=("$distro")
    fi
done

cp -- "$WORK"/out/* "$OUT_DIR/" 2>/dev/null || true
printf '\nScreenshots and logs: %s\n' "$OUT_DIR"
((${#failed[@]} == 0)) || die "Failed: ${failed[*]}"
echo "All packages passed: $DISTROS"
