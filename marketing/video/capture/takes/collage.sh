source "$(dirname "${BASH_SOURCE[0]}")"/fresh.sh
c() { glide $1 $2 ${3:-14}; sleep .25; xdotool click 1; }
rec_start $CAP/out/take-collage.mp4; mark start; sleep 1.5
mark album;   c 80 593; sleep 2
mark select;  xdotool key ctrl+a; sleep 1.5
mark open;    c 895 1046; sleep 1.5; c 960 598; sleep 3.5
mark mosaic;  c 348 210; sleep 2.2
mark grid;    c 572 210; sleep 2.2
mark smart;   c 446 210; sleep 2.0
mark shuffle; c 580 146; sleep 1.6; xdotool click 1; sleep 1.8
mark portrait; c 514 330; sleep 2.2
mark landscape; c 584 330; sleep 2.0
mark black;   c 542 444; sleep 2.0
mark corners; drag 312 560 430; sleep 1.5
mark spacing; drag 378 636 470; sleep 1.5
mark border;  c 506 684; sleep 1.2; drag 492 730 560; sleep 2.0
mark end;     glide 460 982; sleep 2.0
rec_stop; mark stop
cat $CAP/marks
