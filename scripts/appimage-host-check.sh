#!/usr/bin/env bash
# AppImage host check: run a packaged AppImage on this host, isolated, and
# check what only a real host can show.
#
#   scripts/appimage-host-check.sh [--release] [--backend x11|wayland|all]
#       [--network-root URI]... [--out DIR] FILE.AppImage
#
# 1. The bundle rules (scripts/check-appimage.sh, --release passed through).
# 2. Per display backend (default: all), in a private D-Bus session, HOME and
#    display (Xvfb for x11; headless mutter, no Xwayland, for native wayland):
#    - a library whose one local root is on a FUSE drive image (fuse2fs, no
#      root needed) plus an unreachable NFS share (192.0.2.1, RFC 5737);
#    - cold start with the drive unmounted: the local root is offline;
#    - drive mounted during startup: the root comes online;
#    - unmount: offline; remount: online again (mount monitor);
#    - GTK main-loop lag while that happens (org.gtk.Actions round trips);
#    - no GLib/GIO warnings or criticals, the app still running;
#    - wayland: GTK renders on a native Wayland surface (default renderer),
#      and the OpenGL renderer gets an EGL context (PIC's editor needs GL).
#    --network-root URI adds a share that must come online (live NFS/SMB).
# Reports to DIR (default reports/appimage-host-check/<time>/report.md).
# Exit 0 pass, 1 fail, 2 blocked (a tool is missing). Never touches the
# real library, desktop session or display.
set -Eeuo pipefail

repo_root="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.." && pwd -P)"
self="$repo_root/scripts/appimage-host-check.sh"
APP_ID=io.github.froggy744.PIC
DEAD_SHARE="nfs://192.0.2.1/pic-host-check"
MOUNT_WAIT=15      # seconds for a mount or unmount to reach the folders
LAG_LIMIT_MS=250   # worst GTK main-loop round trip allowed while mounting

# ---------------------------------------------------------------- inner run
# Runs inside the private D-Bus session with a display already up.
inner() {
    local backend="$1" appimage="$2" out="$3"; shift 3
    local -a network_roots=("$@")
    mkdir -p "$out"
    local work; work="$(mktemp -d "$out/work.XXXX")"
    export HOME="$work/home" XDG_DATA_HOME="$work/home/.local/share" \
        XDG_CONFIG_HOME="$work/home/.config" XDG_CACHE_HOME="$work/home/.cache" \
        XDG_STATE_HOME="$work/home/.local/state"
    mkdir -p "$XDG_DATA_HOME" "$XDG_CONFIG_HOME" "$XDG_CACHE_HOME" "$XDG_STATE_HOME"
    local result="$out/result.txt" status=PASS app_pid=""
    : >"$result"
    step() { # name verdict [detail]
        printf '%-6s %-40s %s\n' "$2" "$1" "${3:-}" | tee -a "$result"
        [[ "$2" != FAIL ]] || status=FAIL
    }

    # The drive image holds Photos/one.jpg; the root is Photos on it.
    mkdir -p "$work/seed/Photos" "$work/drive"
    python3 -I -c "from PIL import Image; Image.new('RGB', (640, 480), (200, 120, 40)).save('$work/seed/Photos/one.jpg')"
    truncate -s 8M "$work/drive.img"
    /usr/sbin/mkfs.ext2 -q -F -d "$work/seed" "$work/drive.img"
    local root="$work/drive/Photos"
    mount_drive() { fuse2fs -o fakeroot "$work/drive.img" "$work/drive" >/dev/null; }
    unmount_drive() { fusermount3 -u "$work/drive"; }
    stop_app() { [[ -z "$app_pid" ]] || { kill "$app_pid" 2>/dev/null || true; wait "$app_pid" 2>/dev/null || true; app_pid=""; }; }
    trap 'stop_app; mountpoint -q "$work/drive" && fusermount3 -u "$work/drive"; true' RETURN
    # Every log line gets a wall-clock timestamp; mark() adds the checker's
    # own actions on the same clock.
    start_app() { # log [env...]
        local log="$1"; shift
        : >"$log"
        env "$@" "$appimage" > >(python3 -I -u -c 'import sys, time
for line in sys.stdin:
    sys.stdout.write(f"{time.time():.3f} {line}")' >>"$log") 2>&1 &
        app_pid=$!
    }
    mark() { printf '%s HOSTCHECK %s\n' "$(date +%s.%3N)" "$2" >>"$1"; }
    wait_log() { # log regex seconds from-line
        local deadline=$((SECONDS + $3))
        while ((SECONDS < deadline)); do
            tail -n +"$4" "$1" | grep -Eq "$2" && return 0
            kill -0 "$app_pid" 2>/dev/null || return 1
            sleep 0.1
        done
        return 1
    }
    elapsed() { awk -v a="$1" -v b="$(date +%s.%N)" 'BEGIN { printf "%.2f s", b - a }'; }

    # First launch creates the isolated library database.
    start_app "$out/first-run.log"
    local db="$XDG_DATA_HOME/pic-rs/library.db" i
    for i in $(seq 150); do [[ -s "$db" ]] && break; sleep 0.2; done
    sleep 2; stop_app
    if [[ ! -s "$db" ]]; then step "start: library database created" FAIL "see first-run.log"; echo "$status" >"$out/status"; return; fi

    # Seed: the local root, the dead share, and any live shares.
    python3 -I - "$db" "$root" "$DEAD_SHARE" "${network_roots[@]}" <<'EOF'
import sqlite3, sys, time
db, root, *shares = sys.argv[1:]
c = sqlite3.connect(db)
now = int(time.time())
for path in [root, *shares]:
    c.execute("INSERT INTO folders(path,name,imported_root) VALUES(?,?,1)", (path, path.rstrip('/').rsplit('/', 1)[-1]))
fid = c.execute("SELECT id FROM folders WHERE path=?", (root,)).fetchone()[0]
c.execute("INSERT INTO photos(path,folder_id,width,height,size_bytes,mtime,added_at) VALUES(?,?,?,?,?,?,?)",
          (root + "/one.jpg", fid, 640, 480, 1000, now, now))
c.commit()
EOF
    local roots=$((2 + ${#network_roots[@]}))

    local log="$out/run.log" -a debug_env=()
    [[ "$backend" == wayland ]] && debug_env=(GDK_DEBUG=opengl,vulkan GSK_DEBUG=renderer)
    start_app "$log" PICASA_TRACE=1 PIC_STARTUP_TRACE=1 "${debug_env[@]}"

    # Cold start: the unmounted root is offline, and so are the shares: they
    # are probed in the background and never assumed online before that.
    if wait_log "$log" "stage=folder_availability roots=$roots unavailable=$roots " 60 1; then
        step "cold start: unmounted root offline" ok "$(grep -oE 'max_root_check_us=[0-9]+' "$log" | head -1)"
    else
        step "cold start: unmounted root offline" FAIL "$(grep -m1 'stage=folder_availability' "$log" || echo 'no startup availability trace')"
    fi

    # Each drive change must reach the folders (offline count: the drive's
    # root plus the dead share; live shares online) within MOUNT_WAIT.
    # expect_refresh name action expected-offline
    expect_refresh() {
        local name="$1" action="$2" expected="$3" n t0
        n=$(wc -l <"$log"); t0=$(date +%s.%N)
        mark "$log" "$name"
        $action
        if wait_log "$log" "availability_refresh .*offline_folders=$expected$" "$MOUNT_WAIT" "$((n + 1))"; then
            step "$name" ok "$(elapsed "$t0")"
        else
            step "$name" FAIL "no refresh to offline_folders=$expected within ${MOUNT_WAIT} s: $(tail -n +"$((n + 1))" "$log" | grep -m1 availability_refresh | cut -c1-120)"
        fi
    }
    # A drive mounted during startup (right after the first folder read, the
    # window not built yet) comes online with no later mount event: PIC
    # watches mounts from the start of window building.
    expect_refresh "startup mount: root comes online" mount_drive 1

    # Wait for the window, then let it settle.
    if ! wait_log "$log" 'stage=window_present_call' 60 1; then
        step "window presented" FAIL "no window_present_call trace"
    fi
    sleep 1

    # GTK main-loop lag: org.gtk.Actions.List is answered on the main thread.
    python3 -I - "$APP_ID" "$out/lag.txt" <<'EOF' &
import sys, time
from gi.repository import Gio, GLib
app_id, out = sys.argv[1], sys.argv[2]
bus = Gio.bus_get_sync(Gio.BusType.SESSION)
path = "/" + app_id.replace(".", "/")
worst, samples, stop = 0.0, 0, time.monotonic() + 600
while time.monotonic() < stop:
    started = time.monotonic()
    try:
        bus.call_sync(app_id, path, "org.gtk.Actions", "List", None, None, 0, 5000, None)
    except GLib.Error:
        break
    worst = max(worst, (time.monotonic() - started) * 1000)
    samples += 1
    with open(out, "w") as f:
        f.write(f"{worst:.0f} {samples}\n")
    time.sleep(0.1)
EOF
    local lag_pid=$!

    # The dead share is probed in the background from startup and reported
    # unreachable (its probe fails or stalls) without any mount event.
    if wait_log "$log" "root_probe .*(reachable=false|stalled=true).* root=$DEAD_SHARE" 15 1; then
        step "probe: dead share offline at startup" ok
    else
        step "probe: dead share offline at startup" FAIL "no root_probe answer for $DEAD_SHARE"
    fi
    expect_refresh "unmount: root goes offline" unmount_drive 2
    sleep 1
    expect_refresh "remount: root comes online again" mount_drive 1
    sleep 1
    unmount_drive
    kill "$lag_pid" 2>/dev/null || true; wait "$lag_pid" 2>/dev/null || true
    local worst samples
    read -r worst samples <"$out/lag.txt" 2>/dev/null || { worst=""; samples=0; }
    if [[ -z "$worst" || "$samples" -lt 10 ]]; then
        step "GTK main loop answers while mounting" FAIL "only ${samples:-0} samples"
    elif ((worst > LAG_LIMIT_MS)); then
        step "GTK main loop answers while mounting" FAIL "worst ${worst} ms > ${LAG_LIMIT_MS} ms ($samples samples)"
    else
        step "GTK main loop answers while mounting" ok "worst ${worst} ms ($samples samples)"
    fi

    if kill -0 "$app_pid" 2>/dev/null; then
        step "app still running" ok; echo yes >"$out/app-alive"
    else
        step "app still running" FAIL; echo no >"$out/app-alive"
    fi
    stop_app
    local gio
    gio="$(grep -E 'GLib-GIO-(WARNING|CRITICAL)|GLib-(WARNING|CRITICAL)|Error creating IO channel' "$log" "$out/first-run.log" | head -3 || true)"
    if [[ -z "$gio" ]]; then step "no GLib/GIO warnings" ok; else step "no GLib/GIO warnings" FAIL "${gio//$'\n'/ | }"; fi

    if [[ "$backend" == wayland ]]; then
        # No DISPLAY and GDK_BACKEND=wayland: GTK has no X11 to fall back to,
        # so a presented window that keeps running is a native Wayland one.
        # Newer GTK also names its renderer; the GPU comes from Vulkan or EGL.
        local renderer device
        renderer="$(grep -m1 -oE "Using renderer '[A-Za-z]+' for surface '[A-Za-z]+'" "$log" || true)"
        device="$(grep -A1 -m1 'Vulkan Device 0:' "$log" | tail -1 | sed -E 's/^[0-9.]+ +//' || true)"
        [[ -n "$device" ]] || device="$(grep -m1 -oE 'Device: [^,]+' "$log" || true)"
        if grep -q 'stage=window_present_call' "$log" && [[ "$renderer" != *"surface '"* || "$renderer" == *GdkWaylandToplevel* ]] \
            && [[ "$(cat "$out/app-alive" 2>/dev/null)" == yes ]]; then
            step "native Wayland surface" ok "${renderer:+${renderer#Using renderer } }${device:+on $device}"
        else
            step "native Wayland surface" FAIL "${renderer:-window not presented or app exited}"
        fi
        # OpenGL through EGL on Wayland (uses the bundled libwayland-egl).
        start_app "$out/gl.log" GDK_DEBUG=opengl GSK_DEBUG=renderer GSK_RENDERER=gl
        if wait_log "$out/gl.log" 'Using OpenGL backend EGL' 40 1 && wait_log "$out/gl.log" 'OpenGL( ES)? version: [0-9]' 10 1; then
            step "OpenGL (EGL) renderer on Wayland" ok "$(grep -m1 -oE 'OpenGL( ES)? version: [0-9.]+' "$out/gl.log"), $(grep -m1 -oE 'Device: [^,]+' "$out/gl.log" || echo 'device not reported')"
        else
            step "OpenGL (EGL) renderer on Wayland" FAIL "$(grep -m1 -iE 'error|fail' "$out/gl.log" || echo 'no EGL context')"
        fi
        stop_app
    fi
    echo "$status" >"$out/status"
}

# ---------------------------------------------------------------- per backend
# Runs inside dbus-run-session: brings up the display, then the inner run.
session() {
    local backend="$1"; shift
    if [[ "$backend" == x11 ]]; then
        xvfb-run -a -s "-screen 0 1920x1080x24" \
            env -u WAYLAND_DISPLAY GDK_BACKEND=x11 "$self" --inner x11 "$@"
        return
    fi
    local socket="pic-host-check-$$" mutter_pid
    mutter --headless --wayland --no-x11 --virtual-monitor 1920x1080 \
        --wayland-display "$socket" >"$2/mutter.log" 2>&1 &
    mutter_pid=$!
    for _ in $(seq 100); do [[ -S "$XDG_RUNTIME_DIR/$socket" ]] && break; sleep 0.1; done
    if [[ ! -S "$XDG_RUNTIME_DIR/$socket" ]]; then
        echo "BLOCKED" >"$2/status"; echo "headless mutter did not start" >"$2/result.txt"
        kill "$mutter_pid" 2>/dev/null || true; return
    fi
    env -u DISPLAY WAYLAND_DISPLAY="$socket" GDK_BACKEND=wayland "$self" --inner wayland "$@" || true
    kill "$mutter_pid" 2>/dev/null || true; wait "$mutter_pid" 2>/dev/null || true
}

case "${1:-}" in
    --inner) shift; mkdir -p "$3"; inner "$@" || echo FAIL >"$3/status"; exit 0 ;;
    --session) shift; mkdir -p "$3"; session "$@"; exit 0 ;;
esac

# ---------------------------------------------------------------- main
release=() backends=(x11 wayland) network_roots=() out="" appimage=""
while (($#)); do
    case "$1" in
        --release) release=(--release) ;;
        --backend) case "$2" in all) backends=(x11 wayland) ;; x11|wayland) backends=("$2") ;;
                       *) echo "unknown backend: $2" >&2; exit 2 ;; esac; shift ;;
        --network-root) network_roots+=("$2"); shift ;;
        --out) out="$2"; shift ;;
        -h|--help) sed -n '2,23p' "$0"; exit 0 ;;
        *) appimage="$1" ;;
    esac
    shift
done
[[ -f "$appimage" && -x "$appimage" ]] || { echo "usage: appimage-host-check.sh [options] FILE.AppImage (executable)" >&2; exit 2; }
appimage="$(cd -- "$(dirname -- "$appimage")" && pwd -P)/$(basename -- "$appimage")"
out="${out:-$repo_root/reports/appimage-host-check/$(date +%Y%m%d-%H%M%S)}"
mkdir -p "$out"

missing=()
for tool in dbus-run-session xvfb-run mutter fuse2fs fusermount3 python3 nm strings ldd; do
    command -v "$tool" >/dev/null || missing+=("$tool")
done
[[ -x /usr/sbin/mkfs.ext2 ]] || missing+=(mkfs.ext2)
python3 -I -c 'import PIL, gi' 2>/dev/null || missing+=("python3 PIL and gi")
if ((${#missing[@]})); then
    printf 'BLOCKED: missing %s\n' "${missing[*]}" | tee "$out/report.md"; exit 2
fi

overall=PASS
{
    echo "# AppImage host check"
    echo
    echo "- AppImage: \`$(basename "$appimage")\`"
    echo "- Host: $(. /etc/os-release && echo "$PRETTY_NAME"), kernel $(uname -r)"
    echo "- Date: $(date -Iseconds)"
    echo
    echo "## Bundle rules"
    echo
    echo '```'
} >"$out/report.md"
if ! "$repo_root/scripts/check-appimage.sh" "${release[@]}" "$appimage" >>"$out/report.md"; then overall=FAIL; fi
echo '```' >>"$out/report.md"

for backend in "${backends[@]}"; do
    dir="$out/$backend"
    rm -rf "$dir"; mkdir -p "$dir"
    printf '\n== %s\n' "$backend"
    timeout --kill-after=10s 300s dbus-run-session -- "$self" --session "$backend" "$appimage" "$dir" \
        "${network_roots[@]}" >"$dir/session.log" 2>&1 || true
    cat "$dir/result.txt" 2>/dev/null || true
    verdict="$(cat "$dir/status" 2>/dev/null || echo FAIL)"
    case "$verdict" in
        PASS) ;;
        BLOCKED) [[ "$overall" == FAIL ]] || overall=BLOCKED ;;
        *) overall=FAIL ;;
    esac
    {
        echo
        echo "## $backend: $verdict"
        echo
        echo '```'
        cat "$dir/result.txt" 2>/dev/null || echo "no result (see $backend/session.log)"
        echo '```'
    } >>"$out/report.md"
done
printf '\n**Overall: %s**\n' "$overall" >>"$out/report.md"
printf '\nOverall: %s. Report: %s\n' "$overall" "$out/report.md"
case "$overall" in PASS) exit 0 ;; BLOCKED) exit 2 ;; *) exit 1 ;; esac
