#!/usr/bin/env bash
# Toolbar action geometry (crate::toolbar_action) in every shipped theme:
# one Xvfb process per theme runs `toolbar_actions_share_one_geometry`.
# Usage: scripts/test-toolbar-actions.sh [SCREENSHOT_DIR] [THEME...]
# Set GDK_SCALE=2 to check HiDPI (the Xvfb screen doubles so the window keeps
# its logical 1600 px width). Requires Xvfb.
set -uo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")/.."
shots=${1:-}
shift || true
run_dir=$(mktemp -d /tmp/pic-toolbar-actions.XXXXXX)
cargo test --locked --no-run --message-format=json > "$run_dir/build.json" || exit 1
test_binary=$(python3 - "$run_dir/build.json" <<'PY'
import json, sys
for line in open(sys.argv[1]):
    item = json.loads(line)
    if item.get('executable') and item.get('profile', {}).get('test'):
        print(item['executable'])
PY
)
if [ $# -gt 0 ]; then
    themes=("$@")
else
    themes=()
    for directory in themes/*/; do
        theme=${directory#themes/}
        themes+=("${theme%/}")
    done
fi
[ -n "$shots" ] && mkdir -p "$shots"
failed=0
scale=${GDK_SCALE:-1}
screen="$((1920 * scale))x$((1080 * scale))x24"
for theme in "${themes[@]}"; do
    if xvfb-run -a -s "-screen 0 $screen" \
        env -u WAYLAND_DISPLAY GDK_BACKEND=x11 GSK_RENDERER=cairo GDK_SCALE="$scale" \
        PIC_TEST_THEME="$theme" ${shots:+PIC_TEST_SCREENSHOT="$shots"} \
        "$test_binary" window::responsive_window_tests::toolbar_actions_share_one_geometry --exact --ignored --nocapture --test-threads=1 \
        > "$run_dir/$theme.log" 2>&1; then
        printf 'PASS %s\n' "$theme"
    else
        printf 'FAIL %s: %s\n' "$theme" "$(grep -m1 -o "panicked.*\|$theme [a-zA-Z]*[^\"]*: [a-z].*" "$run_dir/$theme.log" | head -1)"
        failed=1
    fi
done
printf 'Logs: %s\n' "$run_dir"
exit $failed
