# RAW Auto (#282, area tone since 2026-12-21)

## What it does now

In the editor, Quick Fixes → **RAW Auto** on an unedited RAW. It stores one
**area tone** in the recipe and leaves every slider at zero, as one undo step.
**Auto strength** (0–100 %, shown only with such an edit) fades all of it.
For a selection, right-click → **RAW Auto**: edited photos, JPEGs, unsupported
sensor data and missing originals are skipped; Activity shows progress and
Stop; **Undo Last RAW Auto Batch** restores photos not changed since (kept in
memory until the window closes). Auto Enhance is a separate control.

Target: the owner's Lightroom look, which is not the Lightroom Auto button but
the Adaptive Color profile with the same fixed sliders on every photo.

- **Recipe:** `|area=1,strength,exposure,shadows,highlights,black,detail`,
  written only when used. The leading 1 is the version; another version is
  ignored. PIC 1.0.8 and older ignore the key and drop it when they save.
- **Edits from the first RAW Auto** (v1.0.7.1 to v1.0.8) are ordinary slider
  values and keep their look.
- **Area map** (`AreaMap`, 752 cells on the long edge, one per developed
  frame): log2 brightness smoothed by an edge-keeping guided filter, and where
  the sensor's green clipped. Every output size samples the same map. It uses
  the as-shot white and automatic anchor, so no slider rebuilds it.
- **Choice** (`AreaTone::suggest`): exposure from the median area, Shadows
  from the 8th percentile, Highlights from the 96th, black point from the
  darkest 0.5 %. High ISO (640 to 8000) lowers the lift and removes the detail
  gain. A frame without tonal range is skipped, as before.
- **Render** (`shade_area`, before the Scene2 look): clipped pink highlights
  to neutral, lift and pull by area, look, black point, vibrance that spares
  warm colours, then colour in OKLCh: vivid warm hues get the camera's hue
  back (the look bends orange towards red) and a small table shifts hue,
  chroma and lightness. Skin tones are changed least.
- **CPU and GPU** compile the same functions (`look::shared_with_glsl!`).

Code: `src/develop/area_tone.rs`, `raw_auto.rs`, `scene2.frag`; upload in
`src/edit/live_gpu.rs` (`render_raw`).

### Checks, 2026-12-21

| Check | Result |
|---|---|
| Recorded RAW baseline | unchanged |
| Against the prototype, 21 Walk photos | mean 0.0–0.3 of 255 levels, p99 1 level |
| GPU against CPU (synthetic frame) | max 1 level, all cases |
| Editor against export | identical on one Z 5 NEF |
| Batch: Stop, skip, guarded undo, same as editor | passed on two Z 5 NEFs |
| Colour error to Lightroom, 8 fresh photos (prototype) | 0.97; first RAW Auto 1.44 |
| Full-size CPU render, 24 MP, debug build | about 1–2 s; without area tone 0.3–0.8 s |
| Choosing the values, once developed | about 0.05–0.3 s |

Not measured: a 50-photo batch before and after, drag smoothness on the
owner's screen, true night photos. Known: some indoor faces come out slightly
too bright; lifting very dark photos shows noise. Later, if asked: richer
skin, brighter greens.

## Reproduce the comparison

Use a local CSV with columns `id,split,raw,finished` in capture order. IDs
start at 1. Supply absolute paths; keep photos, paths and reports out of Git.
Make the newline-delimited input from the raw column and use a new output
path. `--height-fraction` leaves out a printed banner (0.84 for one event).

```sh
export PIC_RAW_BASELINE_INPUT="$PWD/reports/raw-auto/inputs.txt"
export PIC_RAW_BASELINE_OUTPUT="$PWD/reports/raw-auto/new-capture"
export PIC_TEST_EDIT_REFERENCE="$(head -1 "$PIC_RAW_BASELINE_INPUT")"
cargo test --locked develop:: -- --test-threads=1
for t in raw_auto_editor_and_batch_agree raw_auto_native_export_matches_editor \
  raw_display_stages_match_the_cpu_float_pipeline raw_auto_comparison; do
  xvfb-run -a -s "-screen 0 1920x1080x24" env -u WAYLAND_DISPLAY GDK_BACKEND=x11 GSK_RENDERER=cairo cargo test --locked $t -- --ignored --test-threads=1
done
python3 scripts/raw-fixtures/raw-auto.py reports/raw-auto/pairs.csv "$PIC_RAW_BASELINE_OUTPUT" reports/raw-auto/new-scores.csv
```

`raw_auto_comparison` writes, per photo, the recipe and the pictures `scene2`
(unedited), `auto` (Auto Enhance) and `candidate` (RAW Auto) from 4×4 block
means, and prints the timings. The score compares global brightness and
saturation at 900 px. It cannot see area tone or hue: on unseen photos the
prototype scored 13.3 against 12.0 for the first RAW Auto, with visibly better
skies. Judge by the pictures.

## History: the first RAW Auto (2026-12-16 to 2026-12-21, replaced)

It set the ordinary global sliders. Kept as the record of its validation.

### 2026-12-16 pilot on e7347984

Captured with the ignored test `raw_auto_event_baseline` (same input and output
variables). It writes `sources.csv` (`sensor` or `fallback` per photo) and the
Scene2 and Auto Enhance pictures. A photo without sensor support exports its
camera JPEG: a coverage gap, not a Scene2 result.

Forty local pairs across three events matched by capture timestamp and image
features. All JPGs identify Lightroom Classic 16.0. The editing sequence is
unknown. Ten pairs from a separate event were reserved before measurement.
Only source coverage is reported for those ten.

| Development group | Sensor / total | Input Δ median luma | Auto Δ median luma | Auto Δ p05 | Auto Δ p95 | Auto Δ saturation (pp) |
|---|---:|---:|---:|---:|---:|---:|
| A · Z5 II HE★ | 0/10 | +14.2 | +14.0 | −7.4 | +17.9 | +0.7 |
| B · Z5 lossless | 10/10 | −40.6 | −33.6 | +0.1 | +37.3 | −8.2 |
| B · Z5 II HE★ | 0/10 | +57.0 | +56.9 | −4.1 | +60.8 | −9.1 |
| Reserved event · Z5 II HE★ | 0/10 | — | — | — | — | — |

Each delta is the median of paired differences (PIC or camera minus finished
JPG). Input means Scene2 where available, embedded camera JPEG otherwise.
Use 900 px long-edge Lanczos previews, excluding the bottom 16% of every
event B version to remove the printed banner. Luma is 0.2126 R + 0.7152 G +
0.0722 B on encoded 0–255 RGB. Saturation is mean HSV saturation. Channel
clipping in the local CSV counts any channel ≥254 after resizing. This
cannot diagnose sensor clipping. Camera models and compression are confounded.

- Group A's ten JPGs record the same Lightroom settings including Exposure 0,
  Highlights −50, Shadows +50, Whites −50, Blacks −25, Texture +20 and
  Vibrance +30. This is evidence of a consistent treatment. It does not
  establish which Auto command or preset was used.
- On the ten sensor frames, Auto moved median luma closer in seven. Dark
  shadows approached the references while the bright tail stayed high.
  The median paired excess in near-clipped pixels was 14.7 percentage
  points after Auto. Test midtone lift with highlight protection against
  exposure alone. Avoid inferring a universal EV offset from these files.
- All 30 HE★ files used the embedded JPEG, including the reserved set.
  Prioritize the separate decoder investigation (candidate 83) before
  judging Z5 II RAW quality. Acquire another supported event for validation
  if the codec remains unavailable. No slider tuning or parity claim follows
  from this diagnostic.

### How it worked

- Stage 2 measures an evenly spaced grid of up to 128 × 96 camera samples
  under the as-shot profile and the existing exposure anchor. It estimates
  residual exposure in EV from rendered midtones. High chroma limits gain.
- Stage 3 measures the exposed result, applies scene highlight recovery
  and sets display whites, blacks, contrast, fill and shadows. Fill and
  shadows have overlapping masks. Counteracting some fill in the shadows
  lets the midtones rise while retaining depth.
- Stage 4 uses mean saturation after recovery to limit Vibrance. Leave
  white balance as shot. A consistent neutral reference could not be
  established for these events. No face, skin or subject recognition.
- Stage 5 serializes the proposed slider values at normal Recipe precision.
  No new rendering mode or schema. The worker reuses an available camera
  frame or develops it once per request. The selection command processes
  one file at a time. Measuring fewer pixels does not avoid full sensor
  decode. Recheck file identity after analysis and guard database writes
  against concurrent edits, rescans, renamed and trashed files.

### Validation design · 2026-12-16

Use only supported inputs in this experiment. The first 70 NEFs were all Nikon Z5
lossless, landscape orientation, ISO 100–200 (60 at ISO 100), from one outdoor
event. All paired JPGs were sRGB Lightroom Classic 16.0 exports with matching
camera and capture timestamp. Manual adjustments, presets and Lightroom Auto
cannot be distinguished reliably from those exports.

Start with 30 development images, five high-contrast examples and 15 other
frames. The first candidate beat both baselines on all 15 held-out scores,
but the midtones on all 15 were darker than the references. These 15 are now
diagnostic data. For the second revision counterbalance a limited Fill Light
increase with the narrower Shadows control and freeze the recipe algorithm
before testing 20 more pairs spaced away from the original 50. Only those
20 counted as fresh validation at that point. Sample spacing and small-image similarity checks
reduce burst duplication. They cannot test generalisation to another event.

The second revision scored closer than either baseline on 18/20 new pairs.
On frame 52 it pushed 20.8% of pixels near a channel limit, compared with
2.2% for Auto Enhance. The third revision checks the rendered sample grid
through the normal display path. If at least 8% of samples have a channel
at or above 254 and another below 204, it tries halving or dropping positive
exposure, fill, shadows and vibrance together. Accept a gentler version only
when the affected fraction falls by more than one percentage point. Neutral
whites do not count towards this decision.

The final comparison covers the previous 20 pairs as a regression check
and another 15 held back for validation. These correspond to IDs 51–70 and
71–85 in the local master list. The reproduction CSV renumbers that subset
1–35 for the capture tool. No private image or path belongs in the repository.

### Final results

| Group | Pairs | Scene2 median error | Auto Enhance | RAW Auto | Closer than Auto Enhance |
|---|---:|---:|---:|---:|---:|
| Fresh validation | 15 | 26.59 | 26.46 | 7.35 | 14/15 |
| Regression set | 20 | 26.74 | 27.19 | 8.83 | 19/20 |

On the 15 fresh pairs, median absolute midtone error dropped from 35.81
to 4.00 levels against Auto Enhance. Highlight error fell from 33.70 to
6.50. Shadow error rose from 6.68 to 7.78. Frame 72 favoured Auto Enhance.
On frame 52 the near-clipped fraction fell from 20.8% to 8.7%, still above
the reference's 4.7%. The threshold is a warning metric for display pixels,
not a measurement of irreversible sensor clipping.

The native CPU editor and export matched pixel-for-pixel on one supported
NEF. The synthetic OpenGL comparison passed under Xvfb with Mesa warnings.
GTK tested a two-photo batch, duplicate IDs, pre-existing edits, a JPEG,
Stop, guarded undo and matching editor/selection recipes. These scores
predate the Stage 6.1 refinements. Scene2 defaults, automatic import and
Nikon HE★ compatibility remain unchanged.

### Stages 6.1–6.3 · Follow-up checks on 40100b63

#### Photographic refinement

Compared 13 D300S and D800 NEFs with e4e6a5e5 at quarter resolution.
The set included backlight, flash, indoor groups and ISO 3200 portraits.
On the white-jacket portrait the 99.9th percentile of display luminance
rose from 213 to 242 out of 255. On an indoor group the median rose from
51 to 59. Restoring whites unconditionally increased colour clipping in
sunsets. The final version allows up to 0.1 percentage point more clipping
on the metering grid. The three backlit examples retained their previous
sampled clipping rates. A native CPU editor and export comparison matched
pixel for pixel on the ISO 3200 portrait.

On six Z5 development pairs, RAW Auto scored closer to the finished JPEG
than Scene2 and Auto Enhance on all six. These examples informed development.
Photographer acceptance and equivalence to Lightroom Auto remain open.

#### Batch reliability

A temporary GTK test used a fresh SQLite catalogue under Xvfb. The 50 local
Z5 files took 34.3 seconds including Stop and catalogue reopen. The 50 D800
and D300S files over NFS took 50.1 seconds. The different sources and cameras
prevent attributing the timing difference to storage alone.

Stop took 265 ms after five commits. Reopening in the same process and
resubmitting all 100 preserved those five and completed the other 95.
Undo restored 94 and preserved one newer edit. A second reopen confirmed
the result. Source file sizes and modification times were unchanged.
Peak process RSS was 1,167 MiB. The longest main-loop iteration was 22.3 ms
with a 16 ms timer. The test omitted a populated gallery and crash recovery.

#### Live preview

PIC reported hardware OpenGL 4.6 through Mesa 26.2.8 Zink over RADV on a
Radeon RX 9070 XT under Xvfb. A temporary probe used one full camera frame
per model. After applying RAW Auto, it raised exposure by 0.25 EV and
returned to the proposed value. GL timer queries excluded readback.

| Camera | Two slider draws (ms) | Highest sampled resident VRAM (MiB) | Mean absolute RGB difference (8-bit levels) |
|---|---:|---:|---:|
| Z5 | 2.99 / 2.09 | 1,019 | 0.038 |
| D800 | 1.98 / 2.19 | 2,030 | 0.095 |
| D300S | 0.90 / 0.90 | 1,270 | 0.055 |

Each 960 × 640 centre crop at 1:1 differed from the CPU float pipeline by
at most one level per channel. The last 1,270 MiB remained resident
immediately after closing the test window. Long-session memory stability,
native desktop frame rate and full-frame parity remain unverified.
RAW Auto analysis itself runs on the CPU.
