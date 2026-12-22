#!/usr/bin/env bash
# Runs a drag test (the photo drag one unless named) on native Wayland: a headless Mutter on its own
# D-Bus and runtime directory, so the real desktop and pointer are untouched.
# Build first: cargo test --locked --no-run
#   scripts/test-wayland-drag.sh TEST-BINARY [TEST-NAME]   (its Executable line)
set -euo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")/.."
test_name="${3:-selected_photos_drag_onto_an_album_and_clicks_still_work}"
[[ "${1:-}" == "--session" ]] || test_name="${2:-$test_name}"

if [[ "${1:-}" != "--session" ]]; then
    binary="${1:-}"
    [[ -x "$binary" ]] && "$binary" --list --ignored 2>/dev/null | grep -- "$test_name: test" >/dev/null ||
        { echo "usage: $0 TEST-BINARY [TEST-NAME] (the Executable line of cargo test --locked --no-run)" >&2; exit 2; }
    runtime="$(mktemp -d)"
    trap 'rm -rf "$runtime"' EXIT
    chmod 700 "$runtime"
    env -u DISPLAY -u WAYLAND_DISPLAY -u DBUS_SESSION_BUS_ADDRESS XDG_RUNTIME_DIR="$runtime" HOME="$runtime" \
        timeout --kill-after=5s 110s dbus-run-session -- "$0" --session "$(realpath "$binary")" "$test_name"
    exit
fi

socket=pic-drag-test
mutter --headless --wayland --no-x11 --virtual-monitor 1920x1080 \
    --wayland-display "$socket" >"$XDG_RUNTIME_DIR/mutter.log" 2>&1 &
mutter_pid=$!
trap 'kill "$mutter_pid" 2>/dev/null || true' EXIT
for _ in $(seq 100); do [[ -S "$XDG_RUNTIME_DIR/$socket" ]] && break; sleep 0.1; done
[[ -S "$XDG_RUNTIME_DIR/$socket" ]] || { cat "$XDG_RUNTIME_DIR/mutter.log" >&2; exit 1; }
# The remote pointer comes up a little after the display.
gdbus wait --session --timeout 15 org.gnome.Mutter.RemoteDesktop
WAYLAND_DISPLAY="$socket" GDK_BACKEND=wayland GSK_RENDERER=cairo PIC_PRIVATE_DISPLAY=1 \
    "$2" "$test_name" --ignored --test-threads=1 --nocapture
