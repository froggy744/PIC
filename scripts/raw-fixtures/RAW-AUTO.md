# RAW Auto diagnostic baseline (#282)

This ignored test measures source availability and captures the current CPU
render for comparison. It makes no change to a library or to production defaults.
Run from the repository root with a private UTF-8 file containing one absolute
NEF path per line, in sample order. Use a fresh output directory beneath an
existing private directory. Keep the paths, photos and reports out of Git.

```sh
export PIC_RAW_BASELINE_INPUT="$PWD/reports/raw-auto/stage1/inputs.txt"
export PIC_RAW_BASELINE_OUTPUT="$PWD/reports/raw-auto/stage1/render"
xvfb-run -a -s "-screen 0 1920x1080x24" env -u WAYLAND_DISPLAY GDK_BACKEND=x11 GSK_RENDERER=cairo cargo test --locked raw_auto_event_baseline -- --ignored --test-threads=1
```

- The one-based input line number identifies each capture. The headerless
  `sources.csv` records the ID and either `sensor` or `fallback`. Check its
  length against the manifest and require a passing test. Errors stop capture.
- For sensor input, PIC develops a half-size oriented Scene2 float frame and
  applies the default and Auto Enhance display recipes to the same pixels.
  Compare `N-scene2.png` and `N-auto.png`. This isolates the display correction.
- If Scene2 is unavailable, the test requires the actual Auto Enhance export
  to report camera JPEG fallback. Only `N-auto.png` is written. Do not count
  this as a Scene2 result. Missing sensor output is a coverage gap.
- Extract each embedded JPEG separately with ExifTool (`-b -JpgFromRaw`).
  Compare capture times, orientation and framing with the finished JPG.
  Record the compression, editor and any available processing metadata.
  Export software alone cannot identify the use of Lightroom Auto.
- Reserve a complete event before comparisons. Keep validation sheets and
  scores separate from development. Compare sRGB previews at a common size.
  Record display luma p05/p50/p95, p95−p05 contrast, channel clipping, channel
  differences and saturation. Treat these as screening measurements. Review
  faces, fabric and highlights visually before changing any rendering policy.

This protocol does not measure native-resolution detail, GPU parity, batch
performance or the percentage of photographs a photographer would accept.

## 2026-12-16 pilot on e7347984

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

## Stages 2–5 · RAW Auto

In the editor open Quick Fixes and choose **RAW Auto** on an unedited RAW.
The command sets ordinary sliders in one undo step. Adjust them before Done.
The button is disabled while analysis runs and after making edits. Reset or
undo to the original to enable it again. Auto Enhance remains a separate
control. New Auto Enhance edits can recover backlit shadows. Saved edits
without the new process marker keep their previous appearance.

For a selection, right-click and choose **RAW Auto**. Existing edits, JPEGs,
unsupported sensor data and unavailable originals are skipped. Check Activity
for progress and per-file outcomes. Stop leaves committed changes intact.
**Undo Last RAW Auto Batch** is available in the photo menu for the last
successful batch in this window, while using the same library. It skips
later edits. The undo list is in memory and is lost on closing the window.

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

## Stage 6 · Reproduce the comparison

Use a local CSV with columns `id,split,raw,finished` in capture order.
IDs start at 1. Supply absolute paths and keep paired exports outside Git.
Create the newline-delimited input from the raw column. Use a new output
path. The sample-specific 0.84 fraction excludes a printed event banner.
Use 1.0 for images without a banner. The scoring script uses the existing
diagnostic Python environment with NumPy and Pillow.

```sh
export PIC_RAW_BASELINE_INPUT="$PWD/reports/raw-auto/z5/protected.txt"
export PIC_RAW_BASELINE_OUTPUT="$PWD/reports/raw-auto/z5/new-capture"
export PIC_TEST_EDIT_REFERENCE="$(head -1 "$PIC_RAW_BASELINE_INPUT")"
cargo test --locked raw_auto -- --test-threads=1
xvfb-run -a -s "-screen 0 1920x1080x24" env -u WAYLAND_DISPLAY GDK_BACKEND=x11 GSK_RENDERER=cairo cargo test --locked raw_auto_editor_and_batch_agree -- --ignored --test-threads=1
xvfb-run -a -s "-screen 0 1920x1080x24" env -u WAYLAND_DISPLAY GDK_BACKEND=x11 GSK_RENDERER=cairo cargo test --locked raw_auto_native_export_matches_editor -- --ignored --test-threads=1
xvfb-run -a -s "-screen 0 1920x1080x24" env -u WAYLAND_DISPLAY GDK_BACKEND=x11 GSK_RENDERER=cairo cargo test --locked raw_display_stages_match_the_cpu_float_pipeline -- --ignored --test-threads=1
xvfb-run -a -s "-screen 0 1920x1080x24" env -u WAYLAND_DISPLAY GDK_BACKEND=x11 GSK_RENDERER=cairo cargo test --locked raw_auto_comparison -- --ignored --test-threads=1
python3 scripts/raw-fixtures/raw-auto.py reports/raw-auto/z5/protected.csv "$PIC_RAW_BASELINE_OUTPUT" reports/raw-auto/z5/new-scores.csv --height-fraction 0.84
```

The comparison develops each sensor frame once and renders four-pixel-wide
block averages, then applies the display stages through `apply_recipe`. It
writes the proposed Recipe plus Scene2, Auto Enhance, exposure-only, tone
without vibrance and full RAW Auto images. Score on 900 px long-edge previews.
This is separate from the native-size editor/export pixel test.

For each photo, compare absolute errors to the finished JPG. Give p05,
p50 and p95 display luma weights of 0.2, 0.4 and 0.2. Give mean HSV saturation
on a 0–255 scale weight 0.2. Lower scores mean closer global distributions.
Report near-clipping and channel differences separately. Neither the score
nor visual inspection of previews can determine acceptance by the photographer.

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

## Stages 6.1–6.3 · Follow-up checks on 40100b63

### Photographic refinement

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

### Batch reliability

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

### Live preview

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
