#!/usr/bin/env bash
# Build PIC's .deb for Ubuntu 24.04 on any distribution, without GitHub.
# Compiles the last commit in a throwaway Ubuntu 24.04 container (rootless
# podman), so the package needs Ubuntu's glibc and not the host's, then
# repackages that AppImage with build-native-packages.sh. For testing between
# releases; a release uses the GitHub-built AppImage.
set -Eeuo pipefail

ROOT="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.." && pwd -P)"
IMAGE=docker.io/library/ubuntu:24.04
VERSION=""
DIST_DIR=""

die() { printf 'ERROR: %s\n' "$*" >&2; exit 1; }
usage() {
    cat <<'HELP'
Usage: scripts/build-ubuntu-deb.sh --version X.Y.Z [--dist DIR]

  --version X.Y.Z   package version, numbers and dots only; must be higher
                    than the installed one or apt will not update it
  --dist DIR        output folder (default: dist/vX.Y.Z-packages)

Builds the last commit; uncommitted changes are left out. Needs podman, nFPM
(or PIC_NFPM=/path/to/nfpm), binutils and an internet connection. Works in
TMPDIR (default /tmp), which needs several GB free. Runs no tests.
HELP
}

while (($#)); do
    case "$1" in
        --version|--dist)
            (($# >= 2)) || die "$1 needs a value."
            case "$1" in
                --version) VERSION="$2" ;;
                --dist) DIST_DIR="$2" ;;
            esac
            shift 2 ;;
        -h|--help) usage; exit 0 ;;
        *) usage >&2; die "Unknown option: $1" ;;
    esac
done

# Fail before the long build, not after it.
[[ "$VERSION" =~ ^[0-9]+(\.[0-9]+)*$ ]] || die "--version must look like 1.0.9.3"
DIST_DIR="${DIST_DIR:-$ROOT/dist/v$VERSION-packages}"
DEB="$DIST_DIR/pic-rs_$VERSION-1_amd64.deb"
[[ ! -e "$DEB" ]] || die "Already exists: $DEB. Use a higher version."
for tool in podman git readelf "${PIC_NFPM:-nfpm}"; do
    command -v "$tool" >/dev/null || die "$tool not found."
done
[[ -z "$(git -C "$ROOT" status --porcelain --untracked-files=no)" ]] || \
    printf 'WARNING: uncommitted changes are NOT in this build.\n' >&2

WORK="$(mktemp -d)"
CONTAINER="pic-ubuntu-deb-$$"
cleanup() {
    podman rm -f "$CONTAINER" >/dev/null 2>&1 || true
    rm -rf -- "$WORK"
}
trap cleanup EXIT
trap 'exit 130' INT TERM

# Mount a private clone: :Z relabels what it mounts, so never mount the checkout.
git clone -q "$ROOT" "$WORK/src"
printf 'Building %s\n' "$(git -C "$WORK/src" log --oneline -1)"

# The package list matches .github/workflows/appimage-release.yml.
cat > "$WORK/inside.sh" <<'INSIDE'
#!/bin/bash
set -euo pipefail
export DEBIAN_FRONTEND=noninteractive PIC_GNOME_INTEGRATE=0 HOME=/root
{ apt-get update -qq && apt-get install -y -qq \
    build-essential clang mold cmake nasm patchelf pkg-config \
    libgtk-4-dev libadwaita-1-dev libsmbclient-dev libnfs-dev \
    libgstreamer1.0-dev libgstreamer-plugins-base1.0-dev \
    gstreamer1.0-plugins-base gstreamer1.0-gl gstreamer1.0-plugins-good \
    gstreamer1.0-plugins-bad gstreamer1.0-libav \
    librsvg2-common libgdk-pixbuf2.0-bin dconf-gsettings-backend \
    imagemagick file curl python3 git ca-certificates desktop-file-utils
} >/tmp/apt.log 2>&1 || { tail -30 /tmp/apt.log; exit 1; }
curl -fsSL -o /tmp/rustup-init \
    https://static.rust-lang.org/rustup/dist/x86_64-unknown-linux-gnu/rustup-init
chmod +x /tmp/rustup-init
/tmp/rustup-init -y -q --profile minimal --default-toolchain stable
. /root/.cargo/env
cd /src
printf 'yes\n' | ./scripts/PIC-build-linux-one-script.sh local --appimage-only --check-dependencies
./scripts/PIC-build-linux-one-script.sh local --appimage-only --skip-tests
INSIDE

podman run --rm --init --name "$CONTAINER" \
    -v "$WORK/src:/src:Z" -v "$WORK/inside.sh:/inside.sh:ro,Z" \
    "$IMAGE" bash /inside.sh

mapfile -t appimages < <(find "$WORK/src/dist" -maxdepth 1 -name '*.AppImage')
((${#appimages[@]} == 1)) || die "Expected one AppImage, found ${#appimages[@]}."
# Refuses an AppImage that needs a glibc newer than Ubuntu 24.04's.
"$ROOT/scripts/build-native-packages.sh" --appimage "${appimages[0]}" \
    --version "$VERSION" --format deb --dist "$DIST_DIR"
[[ -s "$DEB" ]] || die "The package was not written: $DEB"
printf '\nReady: %s\nTest it: scripts/test-native-packages.sh --packages %q --distro ubuntu\n' \
    "$DEB" "$DIST_DIR"
