source "$(dirname "${BASH_SOURCE[0]}")"/fresh.sh
c() { glide $1 $2 ${3:-14}; sleep .25; xdotool click 1; }
wheel() { for i in $(seq 1 $2); do xdotool click $1; sleep .08; done; }
rec_start $CAP/out/take-views.mp4; mark start; sleep 1.5
mark wall;    glide 1000 600; wheel 5 6; sleep .8; wheel 4 6; sleep .6
mark masonry; c 1762 28; sleep 1.2; glide 1000 600; wheel 5 6; sleep .8; wheel 4 6; sleep .6
mark honey;   c 1762 28; sleep 1.2; glide 1000 600; wheel 5 6; sleep .8; wheel 4 6; sleep .6
mark grid;    c 1762 28; sleep 1.2; glide 1000 600; xdotool keydown ctrl; wheel 4 3; sleep .6; wheel 5 3; xdotool keyup ctrl; sleep .8
mark wall2;   c 1762 28; sleep 1.0
mark focus;   c 1562 28; sleep .8; glide 500 200 20; glide 1300 250 20; glide 900 650 20; glide 1500 700 20; sleep .5; c 1562 28; sleep .8
mark albums;  c 50 348; sleep 1.8
mark book;    c 1180 96; sleep .8; c 1226 182; sleep 2.5; glide 900 500 20; sleep .5
mark flow;    c 1180 96; sleep .8; c 1230 220; sleep 1.8; c 1310 640; sleep .4; park; for k in 1 2 3 4 5 6; do xdotool key Right; sleep .75; done; xdotool key Left; sleep .7; xdotool key Left; sleep 1.5
mark end; rec_stop
cat $CAP/marks
