# Edit > Tools (v1.0.9): Light, Colour Mixer, Grading, Detail, side by side; "Demo Showcase" library, fireworks photo
LIBRARY="Demo Showcase"
before_start() {   # start from the untouched photo, on the first tab (library copy only)
  sqlite3 "$DB" "update photos set edit_recipe='' where path like '%/232_Fireworks_Lakeside.jpg'"
  set_setting editor-tools-tab light; set_setting editor-colour-view adjust; set_setting show-photostrip false
}
source "$(dirname "${BASH_SOURCE[0]}")"/fresh.sh
c() { glide $1 $2 ${3:-14}; sleep .2; xdotool click 1; }
arc() {   # arc FROM_DEG TO_DEG RADIUS: drag a grading dot round the wheel (centre 185,486; degrees anticlockwise)
  local p; p() { awk -v a=$1 -v r=$2 'BEGIN{a*=3.14159265/180; printf "%d %d", 185+r*cos(a), 486-r*sin(a)}'; }
  glide $(p $1 $3); sleep .15; xdotool mousedown 1; sleep .1
  local i; for i in $(seq 1 45); do xdotool mousemove $(p $(($1+($2-$1)*i/45)) $3); sleep .03; done; xdotool mouseup 1
}
c 222 28; sleep .5; glide 1330 28; sleep 1.5          # hide the sidebar: more room for the photo
PX=${PX:-1760}; PY=${PY:-640}               # the fireworks photo in the gallery
[ -n "${LOOK:-}" ] && { shot $CAP/look.png; exit; }
rec_start $CAP/out/take-editor.mp4; mark start; sleep 1
mark open;     c $PX $PY 20; sleep .5; xdotool key shift+e; sleep 2.5
mark light;    drag 120 448 120 425; sleep .5; drag 186 448 186 444; sleep .4; drag 251 448 251 472; sleep .5
               drag 115 319 108 330; sleep .3; drag 225 261 220 247; sleep 1.2      # an S on the curve
mark mixer;    c 185 120; sleep .8; c 315 525; sleep .3; glide 800 250 25; sleep .7; xdotool click 1; sleep .7
               drag 203 630 262; sleep .5; drag 203 668 222; sleep 1.2
mark grading;  c 268 242; sleep .8; c 251 320; sleep 1.1; c 118 320; sleep .9
               drag 159 644 212; sleep .8; mark wheel; arc ${ARC:-60 -20 50}; sleep .5; arc ${ARC2:--20 45 50}; sleep 1
mark detail;   c 294 120; sleep .7; drag 203 275 250; sleep .4; drag 203 313 236; sleep .4; drag 203 351 222; sleep .4; drag 203 578 226; sleep 1.2
mark compare;  c 1584 75 25; sleep .6; glide 1100 700 20; sleep 3.5
mark end; sleep .5
rec_stop; mark stop
shot $CAP/last.png; cat $CAP/marks
