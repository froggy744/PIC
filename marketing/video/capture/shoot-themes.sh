#!/bin/bash
# One screenshot per theme and view: out/themes/<theme>_<view>.png
# usage: capture/shoot-themes.sh [VIEW...]   (default: library all)
source "$(dirname "$0")/lib.sh"
VIEWS=${*:-library all}
mkdir -p "$CAP/out/themes"
for dir in "$PIC_SHARE"/themes/*/; do
  t=$(basename "$dir")
  for v in $VIEWS; do
    pic_stop
    set_setting appearance-theme "$t"; set_setting last-view "$v"; set_setting last-view-scroll 0
    set_setting start-on-home "$([ "$v" = library ] && echo true || echo false)"
    PIC_SETTLE=3 pic_start; park; sleep 0.5
    shot "$CAP/out/themes/${t// /_}_$v.png"
  done
done
pic_stop
