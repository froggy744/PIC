# Candidate 45 progress / handoff (issue #282)

Last updated 2026-12-05. Read with [`raw-development-45.md`](raw-development-45.md) (design, gates A1-A13) and the "45 · RAW development engine" section of [`STATUS.md`](STATUS.md).

## Where things stand

- Branch `feature/raw-pipeline-282`, pushed to `origin/feature/raw-pipeline-282` on 2026-12-05 (owner's request) up to `f6be0693`; later commits (45.1 onward) are local until the next push. Every commit has `[skip ci]`. No PR, no merge.
- Owner's `Cargo.toml`/`Cargo.lock` version bump (`1.0.6-b`): uncommitted, separate, do not commit with this work.
- Candidate 44: closed (live check passed, `cf9e9ca1`).
- Candidate 45: approved with Q1-Q4 as recommended, plus the owner's extra requirements (listed in STATUS).

| Stage | State |
|---|---|
| 45.0 Baselines | **done** (`73327dbc`) |
| 45.1 Engine skeleton + adapter | **done** (see STATUS; A1 byte-identical) |
| 45.2 Camera profile | **done** (A1 byte-identical; WB/colour order tests) |
| 45.3 Sensor stages, cache, cancellation | **done** (A1 byte-identical; A9-A11) |
| 45.4 Scene2 pixel stages | **done** (A4, A6, A7, A13; A1 byte-identical) |
| 45.5 Recipe + editor | **done** (steps a-d; see STATUS "45.5 closed") |
| 45.6 Every rawler camera | **done** (see STATUS) |
| 45.7 Default switch + removals | **done** (owner decisions in STATUS) |
| 45.8 Validation | **in progress: gate A8 fails for Bayer half size; waiting for the owner** (STATUS) |

## How to resume

1. `git status --short --branch`: expect only `Cargo.toml`/`Cargo.lock` modified.
2. Fixtures: `scripts/raw-fixtures/fetch.py` (committed, with `fixtures.json`: sources, CC0 licence, sha256) downloads the public files into `~/.local/share/pic-raw-fixtures` (or `$PIC_RAW_FIXTURES`). The four private Nikon photos (owner's own) are copied by hand into its `private/`; `fetch.py` verifies them. Works the same on both development computers; no photo is committed. See `scripts/raw-fixtures/README.md`.
3. Run gate A1. It must pass before and after every engine change.
   ```
   PIC_RAW_FIXTURES=$HOME/.local/share/pic-raw-fixtures cargo test --locked -- --ignored --test-threads=1 raw_renders_match_the_recorded_baseline
   ```
   It takes about 13 s and covers 9 inputs × 6 surfaces. Inputs and hashes are committed in `scripts/raw-fixtures/` (`golden-inputs.txt`, `golden.tsv`), keyed by file name. They were recorded at `73327dbc`; on 2026-12-05 the path column was rewritten to file names with every hash copied unchanged, and the gate still passes. **Never re-record to make a failure pass.**

## 45.5 resume plan (saved 2026-12-05)

Owner decisions are in STATUS ("45.5 owner decisions"): sliders relative to as shot; draft during drag; a button in the editor.

**Step a (done, committed):** recipe model.
- `develop::RawProcess { Legacy1, Scene2 }`; `FOR_NEW_EDITS = Legacy1` until 45.7; `CURRENT = Scene2`.
- `EditRecipe.raw_process` and the `rawproc=2` key. A stored recipe without the key is Legacy1.
- Deviation from design §6 (record it in STATUS when 45.5 closes): no `rawev`/`rawwb`/`rawhl` keys. Under Scene2, the existing `exposure`, `temp`, `tint` and negative `highlights` *are* the RAW settings, relative to as shot. `EditRecipe::display_stage()` zeroes them for `apply_recipe`, so they never apply twice.
- `model::paste_all(destination, clipboard, is_raw)` keeps the target's process; a JPEG never gets one. `photo_actions.rs` Paste All now loads each photo for this. Tests are in `model.rs`.

**Step b (done 2026-12-06; details in STATUS): render routing.**
- `develop` public API:
  - `Scene2Settings { exposure, temperature, tint, recovery }`, built from the recipe with recovery = max(−highlights, 0);
  - `scene2_rgba8(path, size, &settings, cancelled)`;
  - a Scene2 half-size long-edge helper (any layout: crop dimensions / 2).
- Pixel stage: add `WhiteBalance::RelativeToAsShot { mired, tint }`. Setting mired = as-shot mired − 100 × temperature (+ = warmer); tint = as-shot tint + 25 × tint (+ = magenta, as in display `render.rs:635`). As-shot K/tint come from `profile.white_of_neutral` + `kelvin_tint`. Centre = `AsShot`.
- `thumbnail/viewer.rs`: `decode_scene2(reference, settings, size, cancelled) -> Result<Option<RgbaImage>>`, oriented with `apply_orientation(exif_orientation)`.
  - `None` for remote (`://`, 45.6) or a failure where `RawFailure::falls_back_to_camera_jpeg` (HE★). The caller then uses today's path with the *full* display recipe and 44's provenance.
  - `Err` for malformed or cancelled.
- `render.rs`:
  - `render_for_export_sourced`: RAW + Scene2 → `decode_scene2` (Half when half long edge × fraction ≥ 1.5 × max_edge, as `develop_nef_half_for_export`); if `Some`, render with `recipe.display_stage()`.
  - A new editor base function returns the image, the provenance, and whether the RAW stage was applied, so callers know which recipe goes to the display stages.
- Surfaces that render edited RAW at native size: `render_for_viewer` (editor stand-in `editor.rs:3452`, collage, `export_batch` preview); `controls.rs:103` filter tiles; `editor.rs:1300`; `live_gpu.rs:5484/5764`; `preview.rs:238`. Thumbnails and Fit stay camera JPEG + full recipe (approximate until candidate 46).
- Gate: A1, plus a test that a Scene2 export differs from Legacy1 and is identical with exposure 0 vs a display-stage-stripped recipe.

**Step c (done 2026-12-06; details in STATUS): editor.**
- The preview base is keyed by the RAW settings too.
- A RAW slider change re-renders the base from the cached `CameraImage`, then LiveGPU applies `display_stage()`.
- While dragging, use the Half develop (≈ 45 ms debug); native on release. A5: no `develop_sensor` trace line during a drag.

**Step d (done 2026-12-06): "Use current RAW processing" button.**
- In the adjustments area, only for a RAW photo with `raw_process == Legacy1` and a non-empty recipe.
- Sets `CURRENT` through `EditSession::mutate` (undoable).

Then: STATUS, AUDIT-INDEX, commit; 45.6.

## Diagnostics

- Scene2 renders for a visual check: `PIC_DEVELOP_SAVE=dir PIC_RAW_FIXTURES=... cargo test --locked -- --ignored --test-threads=1 --nocapture scene2_develops_every_fixture`.
- darktable-cli and rawtherapee-cli are installed on this machine. Run darktable-cli one file at a time with a private `--configdir` and `--library :memory:`: parallel runs sharing a config folder fail silently.

## 45.1 plan (done, kept for reference)

Facts that make it byte-safe:
- The viewer converts `nef_scene`'s Rgb16 to RGBA8 with `to_rgba8` at full size *before* any resize (`viewer.rs`, the `_ =>` arm near "rgba_conversion source=full").
- The half-size export does `into_rgba8` too.

So the engine may return RGBA8 straight from the adapter.

Steps:
- New `src/develop.rs` + `src/develop/` (declare `mod develop;` in `main.rs`):
  - `develop/image.rs`: `SceneImage` (f32 RGB, `WorkingSpace`) and `DisplayImage` (f32, sRGB-encoded, before quantisation).
  - `develop/legacy.rs`: `nef_scene.rs` moved **unchanged in math**. `render_pixel` returns the encoded f32 (the value before `* 65535`) instead of u16; non-finite or y ≤ 0 → 0.0. Transform in place (consume the linear buffer) so there is no extra full f32 copy. Move its unit tests too.
  - `develop/adapter.rs`: the only quantisation. Legacy1: `(v*65535).round().clamp(0,65535) as u16` → `DynamicImage::ImageRgb16` → `into_rgba8()`, the exact former bytes.
  - `develop.rs` interface: `DevelopSize::{Full, Half}`, `half_size_long_edge`, `develop_rgba8(&mut rawler::RawImage, DevelopSize) -> Result<RgbaImage>`. Keep the `PIC_DECODE stage=nef_scene_render` / `nef_dual_illuminant_calibration` trace lines (never remove trace output).
  - Guard test: no `as u8`/`as u16`/`Rgb16`/`Rgba8`/`to_rgba8`/`into_rgba8` in `src/develop/` outside `adapter.rs`.
- `viewer.rs`:
  - `develop_nef_scene_frame` → `crate::develop::develop_rgba8(.., Full).map(DynamicImage::ImageRgba8)`;
  - `develop_nef_half_for_export` → `Half`;
  - `nef_scene::half_size_long_edge` → `develop::half_size_long_edge`.
- Delete `src/thumbnail/nef_scene.rs` and `mod nef_scene;` in `thumbnail.rs`. Update `AUDIT-INDEX.md` and `GLOSSARY.md` ("RAW development engine", "Legacy1", "adapter").
- Gate: A1 passes unchanged, `nef_scene` unit tests pass in their new home, the guard test passes, `cargo check --locked --tests` is clean. Then STATUS and commit.

Notes recorded for 45.2:
- Legacy1 applies WB in camera space, then a D65-normalised matrix (dcraw-style).
- The A/D65 blend is written into the decoded RAW's D65 matrix slot. `CameraProfile` replaces that with an extensible profile type (dual illuminant, DNG forward matrices, room for other sources).

## Baseline numbers (45.0, for A3/A5/A9)

Live app, debug build, Xvfb, Z 5 DSC_1255:
- Fit camera JPEG: 20 ms; RSS 216 MB.
- 1:1 `nef_scene_v2`: 644 ms (unpack 147, demosaic 265); peak RSS 792 MB.
- Editor: native 4016×6016 base; peak RSS 1022 MB.
- Exposure drag on the CPU: tone 85 ms, job 106 ms per frame. This is an interim regression baseline; 47's targets (p95 < 16.7 ms GPU, < 33 ms CPU) stay.

Non-Nikon RAWs show only their embedded preview everywhere (Canon 6D 160×120, Sony A7 III 1616×1080); 45.6 fixes this through Scene2.

## Live-app driver (optional, for manual checks)

`/tmp/claude-1000/s/121255032845/scratchpad/live/` (`drive.sh`, `steps*.py`) may be gone after a reboot. It runs `cargo run` on a private Xvfb with a temporary HOME, private D-Bus and AT-SPI; it skips the welcome dialog through AT-SPI and uses `xdotool` clicks (1:1 at 1281,915; Edit at 1121,915; Tools tab at 439,124; Exposure knob at 493,219 at 1600×1000). Pin `RUSTUP_HOME`/`CARGO_HOME` to the real home. `xdotool key --window` is ignored by GTK; use plain `xdotool key`.
