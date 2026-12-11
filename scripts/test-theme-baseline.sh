#!/usr/bin/env bash
# Rendered theme baseline: for every theme (or the THEMEs given) render
# Library home, Albums, the grid, the viewer, the editor and Settings in
# three configurations, and record the activation state and picker order:
#   startup  saved at startup, light desktop, Balanced corners, default
#            window-control layout (right)
#   dark     saved at startup, dark desktop (ADW_DEBUG_COLOR_SCHEME),
#            Square corners, window controls on the left
#   switch   started in another theme and switched in Settings > Themes,
#            light desktop, Rounded corners
# Run it on two revisions into two folders, then compare them with
# scripts/compare-theme-baseline.py.
# Usage: scripts/test-theme-baseline.sh OUT_DIR [THEME...]
# Requires Xvfb and dbus-run-session. Each run gets a private HOME and XDG
# folders, so the real library is never read. PIC_BASELINE_JOBS sets how many
# runs go at once (default 3).
set -uo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")/.."
out=${1:?usage: scripts/test-theme-baseline.sh OUT_DIR [THEME...]}
shift
mkdir -p "$out"
out=$(cd "$out" && pwd)
run_dir=$(mktemp -d /tmp/pic-theme-baseline.XXXXXX)
cargo test --locked --no-run --message-format=json > "$run_dir/build.json" || exit 1
test_binary=$(python3 - "$run_dir/build.json" <<'PY'
import json, sys
for line in open(sys.argv[1]):
    item = json.loads(line)
    if item.get('executable') and item.get('profile', {}).get('test'):
        print(item['executable'])
PY
)
# A private copy, so a build during the run cannot replace it.
cp "$test_binary" "$run_dir/pic-tests" && test_binary="$run_dir/pic-tests"
if [ $# -gt 0 ]; then
    themes=("$@")
else
    themes=()
    for directory in themes/*/; do
        theme=${directory#themes/}
        themes+=("${theme%/}")
    done
fi

run_one() {
    local theme=$1 label=$2
    local extra=()
    case $label in
        startup) extra=(PIC_TEST_CORNERS=balanced) ;;
        dark) extra=(ADW_DEBUG_COLOR_SCHEME=prefer-dark PIC_TEST_CORNERS=square
                     PIC_TEST_DECORATION=close,minimize,maximize:) ;;
        switch)
            local start=standard
            [ "$theme" = standard ] && start=PIC-Dark
            extra=(PIC_TEST_START_THEME="$start" PIC_TEST_CORNERS=rounded) ;;
    esac
    # A fixed HOME per run: Library home shows paths below it.
    home="/tmp/pic-theme-baseline-home/$theme-$label"
    rm -rf "$home"
    mkdir -p "$home/config" "$home/data" "$home/cache"
    local attempt
    for attempt in 1 2; do
    if timeout 300 xvfb-run -a -s '-screen 0 1920x1080x24' dbus-run-session -- \
        env -u WAYLAND_DISPLAY HOME="$home" XDG_CONFIG_HOME="$home/config" \
        XDG_DATA_HOME="$home/data" XDG_CACHE_HOME="$home/cache" \
        GDK_BACKEND=x11 GSK_RENDERER=cairo PIC_TEST_THEME="$theme" \
        PIC_TEST_LABEL="$label" PIC_TEST_BASELINE="$out" "${extra[@]}" \
        "$test_binary" window::theme_baseline_tests::theme_appearance_baseline \
        --exact --ignored --nocapture --test-threads=1 \
        > "$run_dir/$theme-$label-$attempt.log" 2>&1 \
        && [ -f "$out/$theme--$label--state.txt" ]; then
        printf 'PASS %s %s%s\n' "$theme" "$label" "$([ $attempt = 2 ] && echo ' (retried)')"
        return
    else
        local status=$?
        printf 'FAIL %s %s attempt %s (exit %s): %s\n' "$theme" "$label" "$attempt" "$status" \
            "$(grep -m1 -A1 panicked "$run_dir/$theme-$label-$attempt.log" | tail -1)"
    fi
    done
}
export -f run_one
export run_dir out test_binary
for theme in "${themes[@]}"; do
    for label in startup dark switch; do
        printf '%s\0%s\0' "$theme" "$label"
    done
done | xargs -0 -n 2 -P "${PIC_BASELINE_JOBS:-3}" bash -c 'run_one "$1" "$2"' _ \
    | tee "$run_dir/summary.txt"
printf 'Logs: %s\nRenders: %s\n' "$run_dir" "$out"
! grep -q '^FAIL .* attempt 2' "$run_dir/summary.txt"
