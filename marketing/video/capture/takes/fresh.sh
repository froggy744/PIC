# fresh.sh: restart PIC on :99 with a fresh copy of a library (LIBRARY, default Demo; theme standard, All Photos)
cd "$(dirname "${BASH_SOURCE[0]}")/.."
export PIC_CAPTURE_DIR=${PIC_CAPTURE_DIR:-$HOME/.cache/pic-capture}
source lib.sh
pic_stop
for p in $(pgrep -f /opt/pic/usr/libexec/pic-rs); do tr "\0" "\n" </proc/$p/environ 2>/dev/null | grep -qx "HOME=$CAP/home" && kill $p; done; sleep 1
./setup.sh "${LIBRARY:-Demo}" >/dev/null; source lib.sh
set_setting last-view all; set_setting start-on-home false
type before_start >/dev/null 2>&1 && before_start   # extra settings or library edits, PIC stopped
pic_start; park; rm -f $CAP/marks
