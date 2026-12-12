# RAW gamut compression experiment

Stage 1.2 operates on a diagnostic dump from the existing Scene2 engine. The dump contains exposed, white-balanced and camera-profiled **linear sRGB** on the Stage 1.1 sample grid. It preserves negative components and values above one. All alternatives use the same input, 1.12 chroma boost, exposure anchor, tone curve and highlight-to-white parameters. The display-ray alternatives apply gamut mapping after tone, so tone is evaluated using the input luminance. The peak methods change the luminance seen by tone. This ordering effect is measured under the gamut experiment. The exposure heuristic itself stays fixed.

## Reproduce

Work in a private directory and keep all generated images and RAW files outside Git. Start with the Stage 1.1 corpus, outputs and masks. Dependencies are the Stage 1.1 dependencies plus a C compiler, EGL and desktop OpenGL 4.3 for the diagnostic compute shader. Nothing in this diagnostic enters the app binary.

1. Capture exposed linear RGB from each scratch RAW. Compile the test binary once with `cargo test --locked --no-run`. Set `PIC_TEST_BIN` to the executable path printed by Cargo. Use the same seven names as Stage 1.1.

   ```bash
   mkdir -p "$PIC_STAGE12"/{scene,out,hardware,software,logs}
   for raw in "$PIC_STAGE11"/inputs/*; do
     PIC_RAW_BASELINE_INPUT="$raw" PIC_RAW_BASELINE_OUTPUT="$PIC_STAGE12/scene" \
       RAYON_NUM_THREADS=6 xvfb-run -a -s "-screen 0 1920x1080x24" \
       env -u WAYLAND_DISPLAY GDK_BACKEND=x11 GSK_RENDERER=cairo \
       "$PIC_TEST_BIN" raw_gamut_stage12_input --ignored --test-threads=1 --nocapture || break
   done
   ```

2. Validate ΔE00 against the published pairs. Generate registered photos, patch measurements, synthetic sweeps and matched CPU reference floats.

   ```bash
   curl --fail --location --output "$PIC_STAGE12/de00-pairs.txt" \
     https://hajim.rochester.edu/ece/sites/gsharma/ciede2000/dataNprograms/ciede2000testdata.txt
   OPENBLAS_NUM_THREADS=1 /usr/bin/time -v python3 -I scripts/raw-fixtures/gamut-stage12.py \
     "$PIC_STAGE12/out" --stage11 "$PIC_STAGE11" --scene "$PIC_STAGE12/scene" \
     --de00-pairs "$PIC_STAGE12/de00-pairs.txt"
   ```

3. Verify the independent GLSL implementation and record dispatch time and process RSS. Use the renderer reported by the driver to identify the device. Run software and hardware separately. The example hardware node is machine-specific.

   ```bash
   cc -std=c17 -O2 -Wall -Wextra -Werror scripts/raw-fixtures/gamut-stage12-gl.c \
     -lEGL -lGL -o "$PIC_STAGE12/gamut-gl"
   LIBGL_ALWAYS_SOFTWARE=true /usr/bin/time -v "$PIC_STAGE12/gamut-gl" surfaceless \
     scripts/raw-fixtures/gamut-stage12.comp "$PIC_STAGE12/out/gpu-input.rgba32f" "$PIC_STAGE12/software"
   env -u LIBGL_ALWAYS_SOFTWARE /usr/bin/time -v "$PIC_STAGE12/gamut-gl" /dev/dri/renderD128 \
     scripts/raw-fixtures/gamut-stage12.comp "$PIC_STAGE12/out/gpu-input.rgba32f" "$PIC_STAGE12/hardware"
   OPENBLAS_NUM_THREADS=1 python3 -I scripts/raw-fixtures/gamut-stage12-parity.py \
     "$PIC_STAGE12/out" "$PIC_STAGE12/software"
   OPENBLAS_NUM_THREADS=1 python3 -I scripts/raw-fixtures/gamut-stage12-parity.py \
     "$PIC_STAGE12/out" "$PIC_STAGE12/hardware"
   ```

## How to read the output

- `gamut-data.json` reports mean, median, p95 and maximum CIE76, CIEDE2000, OKLab hue deviation, OKLab chroma change and linear luminance error. Hue is omitted for samples below 0.02 OKLab chroma in either image. Comparisons on photographs use the same Stage 1.1 registration and a regular five-pixel sample of the common overlap. The stage test independently checks each reconstructed stock image against the Rust renderer within one 8-bit level.
- Photographic difference from Scene2 measures how much the result changes. The unconstrained display intent is the same input after the stock chroma boost and tone with no gamut constraints. It measures displacement from the authored signal. Out-of-gamut colors in that reference are numerical comparisons, not measurable sRGB patches. The nominal Sony ColorChecker measures a separate question.
- `chart-patches.csv` lists all 24 patches per method with measured Lab, ΔE76/00, signed hue and chroma shifts and encoded rail percentage. Neutral patch hue is unstable at near-zero chroma. The D50 values are nominal and the capture illumination is unverified.
- Rail percentages use a tolerance of 0.000001 in linear light before quantization on the complete synthetic set or unwarped RAW grid. A rail hit can result from fitting and does not establish sensor clipping. Exposure follow-up uses the separately recorded 8-bit channel rails from Stage 1.1.
- Synthetic analysis sweeps 180 hues, 12 luminance levels from 0.002 to 4.0 and 107 normalized chroma distances, including samples near the knee and the gamut boundary. Results include named hues, highlights and neutrals. The GPU input also samples every 121st pixel from each pre-look RAW grid.
- The prototype CPU numbers are NumPy timings and include array allocations. The GPU numbers include dispatch, synchronization, and completion, with one warm-up excluded. They exclude uploads, readbacks, GTK overhead and the editor's texture work. Explicit buffer bytes and host RSS are recorded separately. Host RSS does not report VRAM.

## Sources

- [ACES Reference Gamut Compression specification](https://docs.acescentral.com/rgc/specification/)
- [Björn Ottosson’s OKLab matrices](https://bottosson.github.io/posts/oklab/)
- [Sharma, Wu and Dalal’s CIEDE2000 implementation notes and test pairs](https://www.hajim.rochester.edu/ece/sites/gsharma/ciede2000/)
