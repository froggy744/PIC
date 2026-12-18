#!/bin/bash
# Stop only what setup.sh / lib.sh started (by recorded pid), never the owner's PIC.
CAP=${PIC_CAPTURE_DIR:-$HOME/.cache/pic-capture}
for f in rec pic openbox; do [ -s "$CAP/$f.pid" ] && kill "$(cat "$CAP/$f.pid")" 2>/dev/null; rm -f "$CAP/$f.pid"; done
[ -s "$CAP/dbus.pid" ] && kill "$(cat "$CAP/dbus.pid")" 2>/dev/null; rm -f "$CAP/dbus.pid"
pkill -f "Xvfb :99" 2>/dev/null
echo stopped
