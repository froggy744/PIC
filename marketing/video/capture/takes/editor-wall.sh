# Title wall for the editor video: Showcase photos open in Edit, a different tool on each -> $CAP/wall/NN.jpg
LIBRARY="Demo Showcase"
before_start() { sqlite3 "$DB" "update photos set edit_recipe=''"; set_setting editor-tools-tab light; set_setting editor-colour-view adjust; set_setting show-photostrip false; }
source "$(dirname "${BASH_SOURCE[0]}")"/fresh.sh
q() { xdotool mousemove $1 $2; sleep .15; xdotool click 1; sleep .35; }
q 222 28; sleep .5; mkdir -p $CAP/wall; rm -f $CAP/wall/*
n=0
snap() {   # X Y: open the photo there in Edit, choose a tool, shoot, leave without changes
  q $1 $2; xdotool mousemove 1330 28 key shift+e; sleep 1.6
  case $((n%5)) in 0) q 75 120;; 1) q 185 120; q 101 242;; 2) q 185 120; q 268 242; q $((118+66*(n%3))) 320;; 3) q 294 120;; 4) q 105 75; sleep 1.2;; esac
  xdotool mousemove 1330 28; sleep .5; import -window root -resize 960x -quality 88 $CAP/wall/$(printf %02d $n).jpg
  [ $((n%5)) = 4 ] && q 45 75
  n=$((n+1)); q 1791 75; sleep .7
}
for page in 1 2 3; do
  [ $page -gt 1 ] && { xdotool mousemove 960 600; for i in $(seq 14); do xdotool click 5; sleep .04; done; sleep 1.2; }
  for p in "200 500" "580 500" "960 430" "1340 430" "1720 430" "960 690"; do snap $p; done
done
magick montage $CAP/wall/*.jpg -tile 6x -geometry 480x+4+4 $CAP/wall.jpg
