cd "$(dirname "${BASH_SOURCE[0]}")/.."
export PIC_CAPTURE_DIR=${PIC_CAPTURE_DIR:-$HOME/.cache/pic-capture}
source lib.sh
pic_stop
for p in $(pgrep -f /opt/pic/usr/libexec/pic-rs); do tr "\0" "\n" </proc/$p/environ 2>/dev/null | grep -qx "HOME=$CAP/home" && kill $p; done; sleep 1
./setup.sh Demo >/dev/null; source lib.sh
set_setting last-view all; set_setting start-on-home false
source "$(dirname "${BASH_SOURCE[0]}")"/extra-libs.sh
pic_start; park; rm -f $CAP/marks
c() { glide $1 $2 ${3:-14}; sleep .25; xdotool click 1; }
rec_start $CAP/out/take-settings.mp4; mark start; sleep 1.2
mark open;    c 1540 1046; sleep 2.2
mark search;  c 268 117; sleep .5; xdotool type --delay 150 "thumb"; sleep 1.2; c 360 330; sleep 1.8; c 268 117; sleep .8
mark libs;    c 320 485; sleep 3.0
mark props;   c 1532 312; sleep 3.2; xdotool key Escape; sleep .6
mark new;     c 1580 190; sleep 1.0; c 958 515; xdotool type --delay 110 "Holidays 2026"; c 958 563; xdotool type --delay 90 "Summer trip"; sleep .5; c 1025 635; sleep 3.0
mark switch;  c 1298 937; sleep 2.0; c 608 478; sleep .6; c 1555 400; sleep 2.5
mark themes;  c 1540 1046; sleep 2.0; c 318 365; sleep 1.5; c 1173 877; sleep 2.2; c 1651 117; sleep .4; park; sleep 2.8
mark end; rec_stop
cat $CAP/marks
