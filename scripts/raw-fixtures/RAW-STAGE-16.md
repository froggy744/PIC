# RAW combined rendering experiments (Stage 1.6)

Diagnostic only. `combined-stage16.py` reuses the unchanged Stage 1.2 gamut functions, the Stage 1.3 exposure estimators, the Stage 1.4 tone curves and the Stage 1.5 trace inputs, and combines them in one frozen table (`VARIANTS`). No variant is reachable from PIC or a recipe. Keep every RAW, capture and rendered image outside Git.

## Inputs

- Training: the eleven Stage 1.3 fixtures (`$PIC_STAGE13/scene`), the Stage 1.1 chart masks and references, and the Stage 1.5 captures and fixed Nikon masks (`$PIC_STAGE15/capture`, `$PIC_STAGE15/out/DSC_6794-masks.npz`).
- Validation, unseen in Stages 1.1–1.5 (13 supported files): `Canon_EOS_RP.CR3`, `Nikon_D800.NEF`, `Nikon_D850.NEF`, `Panasonic_DC-G9.RW2`, `Ricoh_GR_III.DNG` (public, `fixtures.json`), the owner's private `Z5_DX_lossless.NEF`, and seven CC BY-SA 4.0 portraits from discuss.pixls.us Play Raw (first post of each thread states the licence):

  | Local name | Thread | Camera |
  | --- | --- | --- |
  | `PlayRaw_statue_fair.NEF` | https://discuss.pixls.us/t/portrait-at-a-live-statue-fair/61227 | Nikon Z6III |
  | `PlayRaw_schoena.NEF` | https://discuss.pixls.us/t/schoena-at-the-cottage/57266 | Nikon Z50, ISO 18000 (a cat) |
  | `PlayRaw_golden_hour.ARW` | https://discuss.pixls.us/t/cinematic-portrait-in-golden-hour/54881 | Sony ZV-E10 |
  | `PlayRaw_home_portrait.ARW` | https://discuss.pixls.us/t/home-portrait-give-me-your-version/54329 | Sony ZV-E10 |
  | `PlayRaw_skin_pitfall.NEF` | https://discuss.pixls.us/t/skin-tone-pitfall/24902 | Nikon D7000 |
  | `PlayRaw_reflections.RW2` | https://discuss.pixls.us/t/portrait-with-reflections-attempt-to-copy-style-of-another-photo/59830 | Panasonic G9 |
  | `PlayRaw_flash_ambient.RAF` | https://discuss.pixls.us/t/playing-with-different-light-colors/48178 | Fujifilm X-S10 |

  Twelve owner Nikon Z5 II portraits were also selected but use High Efficiency★ compression, which Scene2 cannot develop (they fail `raw_exposure_stage13_input` with `HighEfficencyStar is not supported`). They are a recorded limitation and architecture candidate 83, not part of the set.

## Reproduce

```bash
R=$PIC_STAGE16; mkdir -p "$R"/{logs,software,hardware,validation/{inputs,scene,logs,refs},native,canon-rt}
cargo test --locked --no-run          # PIC_TEST_BIN = the printed unittests executable
# Validation captures: the unchanged Stage 1.3 capture, one process per file.
for raw in "$R"/validation/inputs/*; do n=$(basename "$raw"); n=${n%.*}
  exiftool -b -JpgFromRaw "$raw" > "$R/validation/refs/$n-camera.jpg"   # or PreviewImage if empty
  PIC_RAW_BASELINE_INPUT="$raw" PIC_RAW_BASELINE_OUTPUT="$R/validation/scene" RAYON_NUM_THREADS=6 \
    xvfb-run -a -s "-screen 0 1920x1080x24" env -u WAYLAND_DISPLAY GDK_BACKEND=x11 GSK_RENDERER=cairo \
    "$PIC_TEST_BIN" raw_exposure_stage13_input --ignored --test-threads=1 --nocapture > "$R/validation/logs/$n.log" 2>&1
done
# Native 100% crops (fractions of the upright frame), test-only capture:
PIC_RAW_BASELINE_INPUT=.../DSC_6794.NEF PIC_RAW_BASELINE_OUTPUT="$R/native/6794-glare" PIC_RAW_NATIVE_CROP=0.31,0.24,0.45,0.34 \
  xvfb-run ... "$PIC_TEST_BIN" raw_combined_stage16_native_crop --ignored --test-threads=1 --nocapture
#   also 6794-crowd 0.30,0.42,0.42,0.55; z5dx-face 0.33,0.33,0.58,0.62; market-face 0.40,0.10,0.55,0.45;
#   flash-face 0.25,0.05,0.60,0.40; cat-iso18000 0.40,0.15,0.65,0.45; ricoh-clouds 0.15,0.05,0.40,0.30
python3 -I scripts/raw-fixtures/combined-stage16.py "$R" --mode training --stage11 "$PIC_STAGE11" --stage13 "$PIC_STAGE13" --stage15 "$PIC_STAGE15"
python3 -I scripts/raw-fixtures/combined-stage16.py "$R" --mode freeze      # before any validation render
cc -std=c17 -O2 -Wall -Wextra -Werror scripts/raw-fixtures/gamut-stage12-gl.c -lEGL -lGL -o "$R/combined-gl"
# For each variant V with exposure E (P2 P5 X1 B5: half; P8 X2: robust; P9 X3: unit; others: stock):
LIBGL_ALWAYS_SOFTWARE=true /usr/bin/time -v "$R/combined-gl" surfaceless "$R/out/V.comp" "$R/out/gpu-input-E.rgba32f" "$R/software/V" scene2 > "$R/logs/software-V.log" 2>&1
env -u LIBGL_ALWAYS_SOFTWARE /usr/bin/time -v "$R/combined-gl" /dev/dri/renderD128 "$R/out/V.comp" "$R/out/gpu-input-E.rgba32f" "$R/hardware/V" scene2 > "$R/logs/hardware-V.log" 2>&1
python3 -I scripts/raw-fixtures/combined-stage16.py "$R" --mode verify
python3 -I scripts/raw-fixtures/combined-stage16.py "$R" --mode validation --stage13 "$PIC_STAGE13"  # refuses if hashes changed
python3 -I scripts/raw-fixtures/combined-stage16.py "$R" --mode native
```

Canon WB probe (RawTherapee 5.13, `-p` partial profiles in `$R/canon-rt`): `plain.pp3` = `[Color Management] InputProfile=(camera)` rendered without `-d` to `neutral.tif`; `k4000.pp3` adds `[White Balance] Setting=Custom Temperature=4000 Green=1`, rendered to `k4000.tif`. Training mode reads both.

## Definitions

- Variants: P1–P9 are the owner's combinations; X1–X6 isolate one factor (exposure, soft ray, hard OKLab benchmark); B3–B7 replace only the white-blend weight with the fraction Scene2's own curve gives the same post-gamut luminance (the Stage 1.5 "restored stock white blend" control), tone and exposure held.
- Fixed bands: shadow ≤ p10, midtone p40–p60, highlight ≥ p95 of **stock** post-gamut luminance at stock gain, held for every variant. Highlight span = p95−p5 L* in that band; neighbour p95 = adjacent-pixel L* difference. Purple = OKLab a>0, b<0, chroma>0.02.
- Camera comparison: the camera JPEG is SIFT-registered onto the stock 1,800-px grid; band ΔL* and ΔE00 use registered pixels only. Monochrome references (Canon 6D) report lightness only. The skin proxy (OKLab hue 25–80°, chroma 0.03–0.15, L 0.45–0.92 on the stock render) is automatic and also catches wood, brick and fabric.
- Charts: the Stage 1.1/1.3 masks and nominal D50 values; per-patch regressions are ΔE00 changes from P1.
- Validation blind sheets shuffle P1–P9 as A–I with a fixed seed; the key is `blind-key.json` beside the outputs.
- CPU/GPU parity: 326,764 samples (65,633 synthetic + every 91st pixel of the eleven fixtures), per-sample gain in `w`. GPU timings are dispatch-to-finish only; no upload, readback, GTK or editor latency.
