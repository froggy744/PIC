#!/bin/bash
# Start a private capture session: a copy of one PIC library, Xvfb :99,
# openbox and a private D-Bus. Never touches the desktop or the real library.
#
# usage: capture/setup.sh [LIBRARY_NAME]   (default: Demo)
# env:   PIC_CAPTURE_DIR (default ~/.cache/pic-capture)
set -euo pipefail
CAP=${PIC_CAPTURE_DIR:-$HOME/.cache/pic-capture}
LIB=${1:-Demo}
REAL=$HOME/.local/share/pic-rs
H=$CAP/home
mkdir -p "$H/.local/share/pic-rs/libraries" "$H/.cache/pic-rs" "$CAP/rt" "$CAP/out"
chmod 700 "$CAP/rt"

# Registry with only that library, pointing at the copy.
read -r SRC DB < <(python3 -c '
import json, sys, os
src, dst, name, libdir = sys.argv[1:]
d = json.load(open(src))
lib = [l for l in d["libraries"] if l["name"] == name]
if not lib: sys.exit("no library named %r" % name)
lib = lib[0]; orig = lib["path"]
lib["path"] = os.path.join(libdir, os.path.basename(orig))
d["libraries"] = [lib]; d["current"] = lib["id"]
json.dump(d, open(dst, "w"), indent=1)
print(orig, lib["path"])
' "$REAL/libraries.json" "$H/.local/share/pic-rs/libraries.json" "$LIB" "$H/.local/share/pic-rs/libraries")

rm -f "$DB" "$DB-wal" "$DB-shm"
sqlite3 "$SRC" ".backup '$DB'"              # consistent copy, even while PIC runs
[ -d "$H/.cache/pic-rs/thumbs" ] || cp -r --reflink=auto "$HOME/.cache/pic-rs/thumbs" "$H/.cache/pic-rs/" 2>/dev/null || true
sqlite3 "$DB" "update settings set value='true' where key='window-maximized'"
echo "$DB" >"$CAP/db"

pgrep -f "Xvfb :99" >/dev/null || { Xvfb :99 -screen 0 1920x1080x24 -nolisten tcp >"$CAP/xvfb.log" 2>&1 & sleep 1; }
if ! { [ -s "$CAP/dbus.pid" ] && kill -0 "$(cat "$CAP/dbus.pid")" 2>/dev/null; }; then
  dbus-daemon --session --fork --print-address=1 --print-pid=2 >"$CAP/dbus.addr" 2>"$CAP/dbus.pid"
fi
DISPLAY=:99 openbox >"$CAP/openbox.log" 2>&1 & echo $! >"$CAP/openbox.pid"
sleep 1
echo "capture session ready: $CAP (copy of $SRC)"
