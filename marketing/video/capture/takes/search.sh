source "$(dirname "${BASH_SOURCE[0]}")"/fresh.sh
c() { glide $1 $2 ${3:-14}; sleep .25; xdotool click 1; }
rec_start $CAP/out/take-search.mp4; mark start; sleep 1.5
mark name;   c 1000 28; sleep .4; xdotool type --delay 140 "christmas"; sleep 2.5
mark date;   xdotool key ctrl+a; sleep .3; xdotool type --delay 140 "Oct 2026"; sleep 2.8
mark album;  xdotool key ctrl+a; sleep .3; xdotool type --delay 160 "landsc"; sleep 1.8; xdotool key Down; sleep .6; xdotool key Return; sleep 3
mark clear;  c 50 135; sleep 1.5
mark filter; c 1682 28; sleep 1.2; c 813 78; sleep 1.0; c 795 179; sleep 1.5; xdotool key Escape; sleep .4; park; sleep 2.5
mark end; rec_stop
cat $CAP/marks
