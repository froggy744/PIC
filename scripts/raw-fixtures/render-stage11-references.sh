#!/usr/bin/env bash
# Render inputs from a private scratch directory. Never point this at an owner's library.
set -euo pipefail
umask 077
if (( $# < 2 )); then
    printf 'Usage: %s OUTPUT_DIR SCRATCH_RAW...\n' "$0" >&2
    exit 2
fi
output="$(realpath -m -- "$1")"
shift
mkdir -p "$output"/{refs,logs,dt-config,rt-config,rt-cache}
for raw in "$@"; do
    raw="$(realpath -- "$raw")"
    name="$(basename -- "$raw")"
    name="${name%.*}"
    for tag in JpgFromRaw PreviewImage; do
        exiftool -b "-$tag" "$raw" > "$output/refs/$name-camera.jpg"
        if [[ -s "$output/refs/$name-camera.jpg" ]]; then
            break
        fi
    done
    OMP_NUM_THREADS=4 darktable-cli "$raw" "$output/refs/$name-darktable.png" \
        --width 2400 --height 2400 --apply-custom-presets false \
        --core --configdir "$output/dt-config" --disable-opencl --conf write_sidecar_files=never \
        > "$output/logs/$name-darktable.log" 2>&1
    RT_SETTINGS="$output/rt-config" RT_CACHE="$output/rt-cache" OMP_NUM_THREADS=4 \
        rawtherapee-cli -d -n -b16 -o "$output/refs/$name-rawtherapee.png" -Y -c "$raw" \
        > "$output/logs/$name-rawtherapee.log" 2>&1
    printf '%s references ready\n' "$name"
done
