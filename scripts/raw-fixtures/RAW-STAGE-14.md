# RAW base tone and highlight roll-off experiment

The experiment starts from the eleven saved Stage 1.3 pre-look linear RGB grids. It restores each fixture’s verified Scene2 exposure gain and reuses the stock chroma, gamut compression and output fit. White balance, profile and sensor reconstruction are already in the frozen inputs. No experimental curve is reachable by a PIC recipe.

## Reproduce

Complete the [Stage 1.1 baseline](RAW-STAGE-11.md) and [Stage 1.3 capture](RAW-STAGE-13.md). Set the variables below to private scratch directories. Keep generated RAWs and images outside Git.

```bash
mkdir -p "$PIC_STAGE14"/{out,logs,software,hardware}
OPENBLAS_NUM_THREADS=1 /usr/bin/time -v python3 -I scripts/raw-fixtures/tone-stage14.py \
  "$PIC_STAGE14" --stage13 "$PIC_STAGE13" --stage11 "$PIC_STAGE11"
OPENBLAS_NUM_THREADS=1 python3 -I scripts/raw-fixtures/tone-stage14.py \
  "$PIC_STAGE14" --stage13 "$PIC_STAGE13" --real-ev-brackets
OPENBLAS_NUM_THREADS=1 python3 -I scripts/raw-fixtures/tone-stage14.py "$PIC_STAGE14" --smoothness
OPENBLAS_NUM_THREADS=1 python3 -I scripts/raw-fixtures/tone-stage14.py \
  "$PIC_STAGE14" --stage13 "$PIC_STAGE13" --highlight-color
```

The independent shader reuses the diagnostic Stage 1.2 stock gamut prefix and appends the selected experimental tone. The driver runs one mode per process for each renderer. Replace the DRM render node if required.

```bash
cc -std=c17 -O2 -Wall -Wextra -Werror scripts/raw-fixtures/gamut-stage12-gl.c \
  -lEGL -lGL -o "$PIC_STAGE14/tone-gl"
for curve in scene2 no-s rational-shoulder filmic sigmoid late-roll; do
  mkdir -p "$PIC_STAGE14"/{software,hardware}/"$curve"
  LIBGL_ALWAYS_SOFTWARE=true /usr/bin/time -v "$PIC_STAGE14/tone-gl" surfaceless \
    "$PIC_STAGE14/out/$curve.comp" "$PIC_STAGE14/out/gpu-input.rgba32f" \
    "$PIC_STAGE14/software/$curve" scene2 > "$PIC_STAGE14/logs/software-$curve.log" 2>&1
  env -u LIBGL_ALWAYS_SOFTWARE /usr/bin/time -v "$PIC_STAGE14/tone-gl" /dev/dri/renderD128 \
    "$PIC_STAGE14/out/$curve.comp" "$PIC_STAGE14/out/gpu-input.rgba32f" \
    "$PIC_STAGE14/hardware/$curve" scene2 > "$PIC_STAGE14/logs/hardware-$curve.log" 2>&1
done
OPENBLAS_NUM_THREADS=1 python3 -I scripts/raw-fixtures/tone-stage14.py "$PIC_STAGE14" --verify
```

## What the metrics mean

- Fixture bands are fixed on **stock post-gamut luminance**, then held across candidates and EV brackets. Shadows use the bottom 10%, midtones the 40th–60th percentiles, and highlights the top 5%. Report each band's median display L*. Highlight separation is the fixed highlight band's P95–P05 L* spread. A neighboring-pixel p95 L* difference provides a separate local-contrast proxy. The highlight color file reports OKLab chroma in that same fixed bright band, plus the fraction with a*>0, b*<0 and chroma>0.02 in OKLab coordinates. These endpoints do not measure recovered sensor detail.
- At each sample, the analysis records the curve's intended luminance, the error after the uniform gain and white blend, and the loss after the upper fit. A channel near one is a display-output rail. Encoded 255 counts and float rail counts are recorded separately.
- The fixed saturated mask requires post-gamut max > 0.025 and range greater than 65% of the max. The analysis compares display colors with the stock rendering and with their own pure-luminance-scaled value before blending to white and fitting. Hue and chroma use OKLab. Near-neutrals below 0.02 OKLab chroma are excluded from hue statistics. Distances from an unconstrained signal are stress measurements, especially if that signal is outside the display gamut.
- The two charts reuse the Stage 1.3 registered patch masks and nominal D50 references. Compare ΔE00 and ΔE76 alongside neutral chroma and lightness. The real chart formulation and actual illumination are unverified. All 288 rows and per-method percentile summaries are saved.
- The synthetic sets include 4,097 neutral steps, 61,440 color steps across 60 hue directions and four chroma levels, 63 neutral-bracket samples, and 36 color-bracket samples. Repeat each at recovery 0, 0.5 and 1. The virtual RAW brackets apply −2, −1, 0, +1, +2 EV to the same recorded data and frozen anchor. They test rendering headroom. They cannot model sensor clipping, noise changes or a camera’s response to a newly captured bracket.
- The CPU and GPU benchmark shares the 458,135 exposed linear RGB samples and recovery values. CPU timing is the NumPy diagnostic, including its working arrays. The software and hardware shader timings measure dispatch and completion. They exclude upload, readback, GTK work and VRAM accounting.
