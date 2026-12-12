# RAW automatic exposure placement experiment

Stage 1.3 varies one gain before the Scene2 look. The as-shot white balance and camera transform are unchanged. The original chroma boost, gamut compression, base tone, highlight roll and upper fit are applied in their original order. Nothing in the experiment is reachable through PIC’s editor or changes saved output.

## Reproduce

Use the seven Stage 1.1 scratch RAWs plus the Sony illuminant-A ColorChecker from `fixtures.json` and these private Nikon Z 5 files from the owner's same-morning sequence. Do not add private photos or generated images to Git. The local owner’s source is the same Z 5 directory as `DSC_6794.NEF`.

| Additional fixture | SHA-256 |
| --- | --- |
| `DSC_6790.NEF` | `1309620821c56f0526f34e5877c998d955b20e797a5dae85fefc532dbf30d1d8` |
| `DSC_6795.NEF` | `1a985631d06df4cdd981e1bac31a9f4f97a4c9831982cc6fd9a4fceb3b61a7f8` |
| `DSC_6797.NEF` | `3cf1b155c9d23412479b1d542f9ab0ecff0e58af94c37867615a478029ec06fb` |
| `Sony_A7II_Chart_StdA.ARW` | `c9a827adf0cd6fd14e47b1d6400c87ecc3e558642831e1ba34e310426ce01fd8` |

1. Set `PIC_STAGE13` to a private directory with the eleven RAWs copied to `inputs/`. Set `PIC_STAGE11` to the completed Stage 1.1 scratch directory. The illuminant-A chart masks use a Darktable reference image for landmark registration. Render it with the same settings.

   ```bash
   mkdir -p "$PIC_STAGE13"/{scene,logs,software,hardware}
   bash scripts/raw-fixtures/render-stage11-references.sh "$PIC_STAGE13" \
     "$PIC_STAGE13/inputs/Sony_A7II_Chart_StdA.ARW"
   exiftool -j -n -FileName -Model -ISO -ExposureTime -FNumber -ExposureCompensation \
     -LightSource -WhiteBalance -ColorTempAsShot "$PIC_STAGE13"/inputs/* > "$PIC_STAGE13/metadata.json"
   ```

2. Compile the ignored test once with `cargo test --locked --no-run`. Set `PIC_TEST_BIN` to its executable path. Dump the actual cached tile summary after the fixed profile and recorded WB. Write an unexposed float sample grid. The production renderer’s chosen gain, neutral, and preparation timing are recorded for verification.

   ```bash
   for raw in "$PIC_STAGE13"/inputs/*; do
     name="$(basename "$raw")"
     name="${name%.*}"
     PIC_RAW_BASELINE_INPUT="$raw" PIC_RAW_BASELINE_OUTPUT="$PIC_STAGE13/scene" \
       RAYON_NUM_THREADS=6 xvfb-run -a -s "-screen 0 1920x1080x24" \
       env -u WAYLAND_DISPLAY GDK_BACKEND=x11 GSK_RENDERER=cairo \
       "$PIC_TEST_BIN" raw_exposure_stage13_input --ignored --test-threads=1 --nocapture \
       > "$PIC_STAGE13/logs/$name-pic.log" 2>&1 || break
   done
   OPENBLAS_NUM_THREADS=1 /usr/bin/time -v python3 -I scripts/raw-fixtures/exposure-stage13.py \
     "$PIC_STAGE13" "$PIC_STAGE11"
   ```

3. Reuse the standalone Stage 1.2 Scene2 compute shader with the tested exposure gain passed per pixel. Its generated source differs by a single RGB multiplication. The harness holds gain estimation on the CPU, just as Scene2 does. Run hardware and software separately.

   ```bash
   cc -std=c17 -O2 -Wall -Wextra -Werror scripts/raw-fixtures/gamut-stage12-gl.c \
     -lEGL -lGL -o "$PIC_STAGE13/exposure-gl"
   LIBGL_ALWAYS_SOFTWARE=true /usr/bin/time -v "$PIC_STAGE13/exposure-gl" surfaceless \
     "$PIC_STAGE13/out/exposure-input-gain.comp" "$PIC_STAGE13/out/gpu-input.rgba32f" \
     "$PIC_STAGE13/software" scene2
   env -u LIBGL_ALWAYS_SOFTWARE /usr/bin/time -v "$PIC_STAGE13/exposure-gl" /dev/dri/renderD128 \
     "$PIC_STAGE13/out/exposure-input-gain.comp" "$PIC_STAGE13/out/gpu-input.rgba32f" \
     "$PIC_STAGE13/hardware" scene2
   OPENBLAS_NUM_THREADS=1 python3 -I scripts/raw-fixtures/exposure-stage13.py \
     "$PIC_STAGE13" "$PIC_STAGE11" --verify-readbacks
   ```

## Methods

- **Scene2.** Sort eligible fixed-grid block means by luminance. The automatic gain is the geometric mean of the gain required to bring p50 to 0.23 and p85 to 0.68. The experimental script reproduces the original rank and floors and verifies the result against the production matrix.
- **Unit and fixed offsets.** No anchor, −0.5 EV and +0.5 EV. The offsets are relative to unit gain. They are controls for composition dependence and brightness trade-offs.
- **Robust midtones.** Place the geometric mean of p35, p50 and p65 at 0.18. Using three central percentiles limits reliance on p85 and retains a single interpretable gray target. Percentile metering is established in RAW processing. The targets here define an experiment. [Darktable exposure documentation](https://docs.darktable.org/usermanual/5.6/en/module-reference/processing-modules/exposure/)
- **Highlight luminance.** Apply the robust estimate, capped to keep the 98th-percentile tile luminance at or below 0.82.
- **Highlight channel.** Apply the robust estimate, capped to keep the 99th percentile of the maximum RGB channel at or below 0.95. It is calculated after the fixed chroma boost on a sparse pixel grid to capture small high-channel areas that tile means can smooth out. It needs extra pixel statistics.
- **Half Scene2.** Shrink the existing correction halfway toward unit exposure in EV, equivalent to square-root gain. It retains the frame’s ordering and limits the amplitude of frame-dependent changes without changing which frame statistics are needed.

The three new adaptive gains use the same 0.65–2.70× limits as Scene2. Half Scene2 inherits narrower limits from its derivation. Controls and targets were chosen before examining the Stage 1.3 results.

## Measurement definitions

- All candidate renders share the same grid. Per-frame metrics use every fourth row and column. The original chart and fabric masks are inherited from Stage 1.1. The second chart uses identical patch masks after registration against Darktable. The Nikon sequence aligns the same sky patch using features in the top half of the frame. It is a short sequence with matching camera settings and moving subjects, not a calibrated bracket. The synthetic exposure bracket multiplies one linear scene by known EV offsets without introducing sensor clipping.
- Shadow, middle and highlight placement is reported in display L* and scene-linear Y. Highlight separation uses P95–P05 L* within the top five percent of unexposed luminance. A median and p95 neighboring-pixel difference in that same fixed band provide a detail proxy. Neither metric recovers detail lost at the sensor.
- Track high channels after the 1.12 chroma boost, high channels in the tone-adjusted signal before gamut constraints, upper fitting after stock gamut compression and tone, and final float and encoded rails. Scene RGB above one is permitted. An output rail or a change in high-channel percentage is not a RAW sensor-clipping measurement.
- Summary-level scene color is measured under fixed white balance and profile. The same saturation mask is applied before and after mapping, with OKLab hue and chroma changes reported relative to the unconstrained display intent at the tested gain. The chart also reports nominal D50 ΔE00, ΔE76 and neutral L*/a*/b*. Published chart values and unverified field illumination make this diagnostic rather than an absolute camera ranking. [Nominal ColorChecker reference](https://babelcolor.com/colorchecker-2.htm)
- CPU timing distinguishes the native Rust matrix preparation from the offline NumPy estimators and the matched CPU pixel workload. GPU dispatch timings exclude uploads, readbacks and editor work. Report the renderer identity, both readback comparisons and peak host RSS.
