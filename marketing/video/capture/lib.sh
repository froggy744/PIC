#!/bin/bash
# Helpers for capture scripts: `source capture/lib.sh`.
# All input goes to the private Xvfb display :99 only; never to the desktop.
CAP=${PIC_CAPTURE_DIR:-$HOME/.cache/pic-capture}
PIC_BIN=${PIC_BIN:-/opt/pic/usr/bin/pic-rs}               # the launcher: it sets up the bundled icons (needs APPDIR)
PIC_SHARE=${PIC_SHARE:-/opt/pic/usr/share/pic-rs}   # themes/ resolve from the working directory
DB=$(cat "$CAP/db")
export DISPLAY=:99

# set KEY VALUE: write one setting into the library copy (PIC must be stopped)
set_setting() { sqlite3 "$DB" "insert or replace into settings(key,value) values('$1','$2')"; }

pic_start() {   # start PIC on :99; waits for the first scan to finish
  local H=$CAP/home
  ( cd "$PIC_SHARE" && env -i PATH=/usr/bin:/bin HOME=$H XDG_DATA_HOME=$H/.local/share XDG_CONFIG_HOME=$H/.config \
      XDG_CACHE_HOME=$H/.cache XDG_RUNTIME_DIR=$CAP/rt DISPLAY=:99 GDK_BACKEND=x11 GSK_RENDERER=${GSK_RENDERER:-cairo} \
      LIBGL_ALWAYS_SOFTWARE=1 LANG=en_US.UTF-8 NO_AT_BRIDGE=1 APPDIR=${PIC_APPDIR:-/opt/pic} DBUS_SESSION_BUS_ADDRESS=$(cat "$CAP/dbus.addr") \
      "$PIC_BIN" >"$CAP/pic.log" 2>&1 & echo $! >"$CAP/pic.pid" )
  for _ in $(seq 1 40); do grep -q "SCAN COMPLETE" "$CAP/pic.log" 2>/dev/null && break; sleep 0.5; done
  sleep "${PIC_SETTLE:-2}"
}
pic_stop() {
  local p; p=$(cat "$CAP/pic.pid" 2>/dev/null) || return 0
  kill "$p" 2>/dev/null; for _ in $(seq 1 20); do kill -0 "$p" 2>/dev/null || return 0; sleep 0.3; done; kill -9 "$p" 2>/dev/null; true
}
shot() { import -window root "$1"; }                       # full-screen PNG
park() { xdotool mousemove 140 950; }                       # pointer off the photos (no hover labels)
glide() {   # glide X Y [STEPS]: visible, smooth pointer move
  local cx cy n i; read -r cx cy < <(xdotool getmouselocation --shell | awk -F= '/^X|^Y/{printf "%s ",$2}')
  n=${3:-18}; for i in $(seq 1 "$n"); do xdotool mousemove $((cx+(($1-cx)*i)/n)) $((cy+(($2-cy)*i)/n)); sleep 0.02; done
}
drag() {    # drag X1 Y1 X2 [Y2]: press, move in 30 steps, release
  local y2=${4:-$2} i; glide "$1" "$2"; xdotool mousedown 1; sleep 0.1
  for i in $(seq 1 30); do xdotool mousemove $(($1+(($3-$1)*i)/30)) $(($2+((y2-$2)*i)/30)); sleep 0.03; done; xdotool mouseup 1
}
rec_start() { ffmpeg -loglevel error -y -f x11grab -framerate 30 -video_size 1920x1080 -i :99 \
                -c:v libx264 -preset ultrafast -crf 16 -pix_fmt yuv420p "$1" & echo $! >"$CAP/rec.pid"; sleep 0.5; }
rec_stop() { local p; p=$(cat "$CAP/rec.pid"); kill -INT "$p"; while kill -0 "$p" 2>/dev/null; do sleep 0.2; done; }
mark() { echo "$1 $(date +%s.%N)" >>"$CAP/marks"; }        # timestamps to cut the take later
