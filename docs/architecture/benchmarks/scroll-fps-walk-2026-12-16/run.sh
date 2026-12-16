#!/bin/bash
# usage: run.sh <photos|folder> <grid|masonry|photo_wall|honeycomb> <size> [rate]
set -u
S=/tmp/claude-1000/s/047890053523/scratchpad/walkbench
DB=$S/data/pic-rs/Walk.db
view=$1 layout=$2 size=$3 rate=${4:-12} bench=${5:-$1}
if [ "$view" = photos ]; then lastview=all; key=photo_layout.all; else lastview=folder:12; key=photo_layout.folders; fi
sqlite3 "$DB" "
insert or replace into settings(key,value) values('last-view','$lastview');
insert or replace into settings(key,value) values('$key','$layout');
insert or replace into settings(key,value) values('grid-thumbnail-size','$size');
insert or replace into settings(key,value) values('last-view-scroll','0'); delete from settings where key in ('last-view-photo-id','last-activated-photo-id');
insert or replace into settings(key,value) values('window-maximized','false');
insert or replace into settings(key,value) values('window-width','1920');
insert or replace into settings(key,value) values('window-height','1080');"
log=$S/logs/${view}_${layout}_${size}_r${rate}_b${bench}.log
cd /home/peet/PIC
XDG_DATA_HOME=$S/data XDG_CONFIG_HOME=$S/config \
PIC_SCROLL_BENCH=$bench PIC_SCROLL_BENCH_RATE=$rate PIC_SCROLL_FRAME_TRACE=1 \
  cargo run -q > "$log" 2>&1 &
cpid=$!
for i in $(seq 1 300); do
  [ $i -gt 25 ] && ! grep -q waiting_for_settle "$log" && { echo 'NOT STARTED in 25s' >> "$log"; break; }
  grep -q 'PIC_SCROLL_BENCH phase=\(done\|skipped\)' "$log" && break
  kill -0 $cpid 2>/dev/null || break
  sleep 1
done
sleep 1
pkill -TERM -P $cpid 2>/dev/null; kill $cpid 2>/dev/null; wait $cpid 2>/dev/null
echo "$view $layout $size $(grep -c PIC_SCROLL_FRAME "$log") frames $(grep 'PIC_SCROLL_BENCH phase=skipped' "$log")"
