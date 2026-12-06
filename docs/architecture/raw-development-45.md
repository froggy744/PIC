# Candidate 45 · RAW development engine (design, issue #282)

Status: **approved 2026-12-05 (Q1-Q4 as recommended); 45.0 done.** It replaces nothing until the owner approves. Builds on candidate 44 (RAW source module, closed). Prepares candidates 46 (developed-source cache across sizes) and 47 (8-bit adapter removed, float tone, LiveGPU RGBA16F).

## 1. What the code does today (verified 2026-12-05)

- **Nikon sensor develop** (`thumbnail/nef_scene.rs`, "V2", renderer mode 2, default):
  1. rawler decode, then `apply_scaling` (black/white normalisation; clamps negatives to 0, **no** upper clip);
  2. rawler PPG demosaic (always full size; *45.8: half size is a 2×2 linear-light average after the pixel stages, gate A8*), then the default crop;
  3. a post-demosaic highlight cap (`clip_saturated_highlights`, a neutral cap from 0.90 to 0.98);
  4. as-shot WB, then a dual-illuminant (A/D65) camera matrix to linear sRGB;
  5. automatic scene exposure (`scene_exposure_gain`), a luminance tone curve, chroma gain ×1.12 and a gamut scale;
  6. **u16 sRGB**, converted to **RGBA8** by the viewer;
  7. `apply_recipe`.

  Float precision ends inside `nef_scene`; the recipe never reaches sensor data.
- **Renderer modes 0 and 1** (the JPEG-matched and plain-rawler diagnostics: `develop_nef_sensor`, `match_nef_sensor_to_camera_jpeg`, `nef_camera_*`, `PIC_NEF_SCENE_RENDER`, `PIC_NEF_EVALUATION_SENSOR_ONLY`) are still in production code.
- **Non-Nikon RAW** is never sensor-developed when its preview reads:
  - local files show rawler's embedded preview (`extract_preview_pixels`) at every size;
  - remote files use rawler's default 8-bit develop.
- **Recipe tone** (`render::apply_tone_scaled`) is display-referred and 8-bit:
  - `exposure` multiplies sRGB-encoded values by 2^EV;
  - `temperature`/`tint` are fixed R/G/B gains;
  - the GLSL copy in `live_gpu.rs` shares `tone.rs` constants.
- **Recipe format:** `v=1|key=value|…`. Unknown keys are ignored and missing keys take defaults. There is no RAW processing version.
- **Caches:**
  - `ViewerNefSourceCacheEntry` (the final Nikon image, u16 or u8, keyed by path, mtime and size);
  - the editor's preview base and geometry caches (`edit/preview.rs`, RGBA8);
  - the lightbox texture caches (RGBA8);
  - the thumbnail cache (recipe string in the key).

## 2. Principles (owner's non-negotiables, applied)

1. One engine, two kinds of stage. **Sensor stages** (decode, normalise, highlight reconstruction, demosaic, crop) are CPU-only and cached. **Pixel stages** (profile, WB, exposure, recovery, look, output transform) are pure per-pixel functions of `(pixel, params)`, so 47 can run them on the GPU from the same constants, as `tone.rs` already does for tone.
2. Floating point from normalisation to the output transform. Values above 1.0 and negative (out-of-gamut) components survive until the look; nothing is quantised inside the engine.
3. **Exactly one 8-bit boundary**: `develop::adapter`. It is the only place engine output becomes `RgbaImage` for `apply_recipe`. Candidate 47 deletes it.
4. Old edits never change. Each recipe carries a RAW process version; a recipe without one renders as today, bit for bit (gate A1).
5. One path per job; superseded paths are deleted, not kept beside the engine (§7).
6. The RAW source module (44) keeps the decision "camera JPEG or sensor" and the fallback. The engine never reads a camera JPEG.

## 3. Module design

New feature area `src/develop.rs` + `src/develop/` (the `thumbnail`/`grid` layout style). `nef_scene.rs` is split into it and removed.

| File | Owns | Interface (sketch) |
|---|---|---|
| `develop.rs` | the engine's whole interface; nothing else is `pub` | `develop(&DevelopRequest) -> Result<DisplayImage>`; `develop_rgba8(&DevelopRequest) -> Result<RgbaImage>` (engine + adapter); `CameraImage` access for the editor (§6) |
| `develop/process.rs` | `RawProcess::{Legacy1, Scene2}`; `RawParams { exposure_ev, white_balance: AsShot \| Kelvin{k, tint}, highlight_recovery }`; parsing from `EditRecipe` | `RawProcess::of(&EditRecipe, is_edited)`, `RawParams::from_recipe` |
| `develop/image.rs` | `SceneImage` (f32 RGB, interleaved, `WorkingSpace::{CameraRgb, LinearRec2020, LinearSrgb}`, `Encoding::{Linear, Srgb}`), `DisplayImage` (f32, display-referred, sRGB-encoded) | constructors check length/size; no `u8`/`u16` fields |
| `develop/sensor.rs` | sensor stages: rawler decode → `apply_scaling` → highlight reconstruction → demosaic (rawler PPG / X-Trans; full size only since 45.8) → default crop; checks cancellation between stages | `develop_camera(&RawSource, DevelopSize, &Cancel) -> Result<CameraImage>` |
| `develop/highlights.rs` | raw-domain (CFA) highlight reconstruction, before demosaic | `reconstruct(cfa, clip_white, reference_wb, method)`; methods `NeutralCap` (Legacy1, post-demosaic, today's math) and `Opposed` (Scene2, CFA) |
| `develop/profile.rs` | `CameraProfile` from the file's matrices: dual-illuminant (A/D65) interpolation by as-shot white (lifted from `nef_scene`); DNG `ForwardMatrix`/`ColorMatrix1/2` slots; Bradford adaptation (rawler `adapt_bradford`) into the working space | `CameraProfile::from_raw(&RawImage) -> Result<Self>`, `camera_to_working(white) -> Mat3`, `wb_multipliers(Kelvin) -> [f32; 3]`, `id() -> ProfileId` |
| `develop/pixel.rs` | per-pixel stages and their constants: WB, profile matrix, exposure (2^EV, linear), highlight recovery, look, output transform | pure `fn(pixel, &PixelParams) -> pixel`; constants in one table for the GLSL generator (47) |
| `develop/look.rs` | base looks: `Legacy1` (today's `nef_scene` automatic exposure, luminance tone, chroma gain, gamut scale; byte-identical) and `Scene2` (scene → display: exposure anchor, shoulder that keeps headroom for recovery, gamut compression, no hard clip) | `Look::render(pixel, &LookParams)` |
| `develop/cache.rs` | the developed camera-RGB cache (§5) | `get_or_develop(key, f)`; byte budget, LRU |
| `develop/adapter.rs` | **the one 8-bit boundary** | `to_rgba8(&DisplayImage) -> RgbaImage`. `Legacy1` reproduces today's two quantisations (f32 → u16 sRGB → u8) inside this one function, so A1 holds |

**Callers after 45** (each calls only `develop.rs`):
- `thumbnail::viewer` replaces `develop_nef_scene_frame`, `develop_nef_half_for_export` and the non-Nikon full develop.
- `edit::render` (`decode_base_for_viewer_sourced`, `render_for_export_sourced`) gets the recipe's `RawProcess`/`RawParams` to the engine. For RAW, the "decode" step becomes `develop_rgba8` with the recipe's RAW stage. `apply_recipe` is unchanged and keeps its display-referred tone.
- `edit::preview` (editor) holds the cached `CameraImage` at preview size and re-runs only the pixel stages when a RAW slider moves (§6).

## 4. Processing order

| # | Stage | Domain | Legacy1 (old edits) | Scene2 (new) |
|---|---|---|---|---|
| 1 | decode | u16 CFA | rawler | rawler |
| 2 | normalise black/white | f32 CFA, 0..≥1 | rawler `apply_scaling` (negatives → 0) | same (the black clamp is the one known early clamp; documented, not changed in 45) |
| 3 | highlight reconstruction | f32 CFA | none here | `Opposed`: a photosite ≥ its channel white is rebuilt from unclipped neighbours of the other channels, with the **camera's D65 reference WB** (from the profile), not the user's WB, so a WB change never re-runs stages 1-5 |
| 4 | demosaic | f32 camera RGB | PPG full / superpixel half | full size only (45.8); X-Trans; Half = 2×2 average after stage 11 |
| 5 | default crop | camera RGB | rawler crop | same |
| *cache* | `CameraImage` | | | (§5) |
| 6 | white balance | camera RGB | as-shot | as-shot, or user Kelvin/tint through the profile |
| 6a | highlight cap | camera RGB | `NeutralCap` (today's 0.90-0.98 cap, after WB) | none (done in 3) |
| 7 | camera profile | → linear working space | A/D65 matrix to linear sRGB (today) | dual-illuminant matrix → **linear Rec.2020 D65** (Bradford) |
| 8 | exposure | scene-linear | automatic gain only | automatic anchor × 2^`raw_ev`; values > 1 kept |
| 9 | highlight recovery | scene-linear | none | user amount: how much headroom above 1.0 the look's shoulder compresses into range |
| 10 | look | → display-referred | `Legacy1` | `Scene2` (gamut compression Rec.2020 → sRGB, then shoulder) |
| 11 | output transform | display f32, sRGB-encoded | sRGB OETF → u16 (today) | sRGB OETF, f32 |
| 12 | **adapter** | RGBA8 | f32 → u16 → u8 (today's bytes) | f32 → u8, once, rounded |
| 13 | `apply_recipe` | RGBA8 | unchanged | unchanged (display tone, filters, overlays) |

The automatic exposure anchor is computed on the half-size image whatever the output size, so Fit-size editing, 1:1 and export get the same anchor. Today the anchor depends on the size being developed (a parity bug in Legacy1, kept for A1 and fixed in Scene2).

## 5. Caches: ownership, keys, invalidation, cancellation

- **`develop::cache` owns the developed `CameraImage`** (output of stage 5, camera RGB, f32).
  - Key: `(path, mtime, size)` + decoder version (rawler version + `PIC-PATCH.md` revision) + `RawProcess` + `DevelopSize` (Half/Full) + `ProfileId`.
  - Recipe values are **not** in the key: every slider applies after the cache.
  - Budget: 384 MiB, LRU. A full-size Z 5 frame is 6040×4032×12 B ≈ 292 MB, so at most **one full-size frame**; half-size frames (≈ 73 MB) may share the rest.
  - It replaces `ViewerNefSourceCacheEntry`'s sensor role. The camera-JPEG entry (Fit) stays in the viewer.
- **Invalidation:**
  - a file change changes the fingerprint;
  - a decoder or process change changes the key;
  - a recipe change needs no invalidation (stages 6-12 rerun).
  - Thumbnail and display caches already key on the recipe string, which now carries `rawproc`, so they invalidate too.
- **Cancellation:**
  - `DevelopRequest` carries the caller's `cancelled` closure;
  - `sensor.rs` checks it between stages 1-5, and `pixel.rs` per row band;
  - a cancelled develop returns `"cancelled at develop_<stage>"`, which 44 classifies as `Cancelled`; it never falls back and never inserts into the cache.
  - rawler's demosaic itself is not interruptible (one stage of latency, as today).
- **Memory rule:** never more than one full-size f32 frame per develop. Pixel stages write into the output buffer in place by row band; no second full f32 copy.

## 6. Recipes and rendering versions

- **New recipe keys** (written only when not default):
  - `rawproc=2`;
  - `rawev`;
  - `rawwb=k,tint` (absent = as shot);
  - `rawhl` (recovery).

  Existing keys keep their display-referred meaning for every photo.
- **`RawProcess::of(recipe, stored)`:**
  - a stored non-empty recipe without `rawproc` is `Legacy1`;
  - an empty recipe (unedited) or a new edit gets the **current default process**.
  - The first save of a new edit writes `rawproc`, so that photo is pinned from then on.
- **Legacy1 for non-Nikon RAW** = today's embedded preview, so previously edited Canon/Sony/… photos keep their pixels. Scene2 develops their sensor data.
- **Editor, Scene2 RAW:**
  - Exposure and Temperature/Tint write `rawev`/`rawwb`, so they act on scene-linear sensor data;
  - Highlights drives `rawhl`;
  - the other sliders keep their display meaning.
  - A RAW slider change reruns stages 6-12 on the cached preview-size `CameraImage`: no decode, no demosaic.
  - No new panel. Owner decision Q2.
- **"Use current RAW processing"** is an editor action on a Legacy1 RAW photo: it switches it to Scene2, and Undo reverts. It is the only way an old edit changes. Owner decision Q1.
- **Copy/paste of a recipe:**
  - `raw*` keys paste only onto RAW photos;
  - `rawproc` pastes with them;
  - a JPEG ignores them.

## 7. Removed (superseded)

*Done in 45.7 (2026-12-06), owner's choice:* only renderer modes 0/1 and their switches. The other items below stay, as Legacy1's pixels for stored edits (see STATUS).

`nef_scene.rs` (moved into `develop/`); renderer modes 0/1 and their code (`develop_nef_sensor`, `match_nef_sensor_to_camera_jpeg`, `nef_camera_color_matrix`, `nef_camera_render_pixel`) and switches `PIC_NEF_SCENE_RENDER` / `PIC_NEF_EVALUATION_SENSOR_ONLY` (renderer switches, not tracing; every `PICASA_TRACE` line stays); `develop_nef_half_for_export` (now `DevelopSize::Half`); the remote non-Nikon `RawDevelop::default()` 8-bit path; the sensor role of `ViewerNefSourceCacheEntry`. `thumbnail/raw_quality.rs` (diagnostic harness) is reviewed in stage 45.7 and kept only if a test still needs it. Owner decision Q3.

## 8. Candidate 47 integration (designed now, built later)

- `pixel.rs` stages are pure functions with a constant table, the `tone.rs` pattern. LiveGPU gets an `RGBA16F`/`RGBA32F` texture of the preview-size `CameraImage` and runs stages 6-11 in GLSL generated from the same constants. Parity test: CPU vs GPU on a synthetic camera image, max ΔE2000 ≤ 0.5.
- 47 then changes `apply_recipe` to take `DisplayImage` (f32), converts the tone kernel to float, and deletes `develop::adapter` together with the RGBA8 caches it feeds. Because the adapter is the only boundary, its callers are the complete list of places 47 changes.
- Optional, owner's JPEG note: a JPEG can enter as `DisplayImage` (decoded, sRGB-encoded f32), so JPEG editing can gain float precision in 47 behind the same parity gate.

## 9. Implementation stages

Each stage is one or more small commits with `[skip ci]`, independently reversible, and must pass its gate.

| Stage | Change | Gate |
|---|---|---|
| **45.0 Baselines** (no engine change) | Golden hashes of today's RGBA8 output: viewer native, editor base, export full and half, plus two sample recipes; for 3 full-frame Z 5 Lossless (one with blown highlights), 1 Z 5 DX crop, 1 Z 5 II HE★ (fallback) and public non-Nikon fixtures (embedded preview). Live-app trace timings: Fit open, Fit→1:1, editor open, slider frame, full-size export; peak RSS. Diagnostic darktable-cli/rawtherapee-cli neutral renders for ΔE (not ground truth). Results in STATUS. | recorded |
| **45.1 Engine skeleton + adapter** | `develop` module, `SceneImage`/`DisplayImage`, the adapter; `nef_scene` math moved unchanged as `Legacy1`; the viewer and export Nikon paths call the engine | A1 on every Nikon golden; guard test: no `u8`/`u16` conversion in `develop/` outside `adapter.rs` |
| **45.2 Camera profile** | `CameraProfile` (dual illuminant, Bradford, DNG slots, `ProfileId`); Legacy1 uses it | A1; unit tests on synthetic matrices (neutral → neutral, A/D65 endpoints) |
| **45.3 Sensor stages + cache + cancellation** | `sensor.rs`, `highlights.rs` (`Opposed`), `cache.rs` | synthetic CFA fixtures: unclipped photosites bit-unchanged, clipped patch neutral and continuous; A10, A11; A9 |
| **45.4 Scene2 pixel stages** | WB (Kelvin via profile), exposure, recovery, `Scene2` look, output transform | A4, A6, A7, A13; unit tests: +1 EV doubles linear values, values > 1 reach the look, neutral stays neutral under WB changes |
| **45.5 Recipe + editor** | `rawproc`/`raw*` keys, `RawProcess::of`, editor slider routing, "Use current RAW processing", paste rules | A1 for stored recipes; A5; round-trip tests |
| **45.6 Every rawler camera** | non-Nikon (local and remote), X-Trans, DNG through Scene2 at native/Edit/Export; Legacy1 keeps their preview | A12; A3 |
| **45.7 Default switch + removals** | Scene2 becomes the default for unedited and newly edited RAW; §7 removals | all gates; owner Q1/Q3 |
| **45.8 Validation** | real photos (Z 5 Lossless full frame and DX, Z 5 II HE★ fallback unchanged, ≥ 3 other brands), PIC-vs-PIC parity, performance, live-app check | A1-A13; STATUS updated; 45 closed only then |

## 10. Acceptance criteria

- **A1 Old edits:** every stored recipe without `rawproc` renders RGBA8 bit-identical to the 45.0 golden, on every surface (viewer native, editor base, export full/half), Nikon and non-Nikon.
- **A2 JPEG:** unchanged; JPEG paths never enter the engine; existing JPEG render tests pass unchanged.
- **A3 Browsing:** grid and unedited Fit p95 ≤ 5 % slower than the baseline. The trace shows no engine call at Fit.
- **A4 Precision:** f32 from stage 2 to stage 11. One quantisation (the adapter), enforced by the guard test. Values > 1.0 reach the look (unit test). The only early clamp is rawler's black clamp (documented).
- **A5 Slider latency:** a RAW slider change reruns stages 6-12 only (trace: no `develop_sensor` line). The editor edits at **native size** (45.0 finding; not "preview size" as first written). An interactive RAW-slider frame must cost no more than today's display-slider frame on the same machine: 45.0 baseline about 106 ms per job (85 ms tone) on a 24 MP Z 5, CPU, Xvfb, debug build. If the RAW stages exceed that, the drag renders a screen-size draft and the native frame follows on release. The 106 ms figure is an **interim regression baseline only**. The final targets stay as first stated and belong to candidate 47: a cached slider frame p95 < 16.7 ms on the GPU and < 33 ms on the CPU.
- **A6 Highlights:** on a blown-highlight Z 5 Lossless and a synthetic CFA fixture, clipped areas show no magenta/cyan (|a\*|, |b\*| < 3 in fully clipped regions), a continuous transition into unclipped neighbours, and unclipped photosites bit-unchanged by reconstruction.
- **A7 Colour:** as-shot neutral objects stay neutral (|a\*|, |b\*| < 2). ΔE2000 against darktable-cli/rawtherapee-cli is reported as a diagnostic, not a gate (no ColorChecker required).
- **A8 Parity (PIC against PIC):** half-size develop vs full-size downscaled: mean ΔE2000 < 1, p99 < 3. Editor preview vs export at the same size: mean ΔE2000 < 0.5.
- **A9 Memory:** peak RSS of a full-size develop ≤ baseline + one f32 frame (≈ 292 MB for a 24 MP Z 5); the cache budget is enforced (unit test).
- **A10 Cancellation:** a cancelled develop ends at the next stage boundary with `Cancelled`, never falls back, and caches nothing.
- **A11 Versioning:** changing the decoder version, process, size or profile misses the cache (unit test).
- **A12 Coverage:** at least Canon, Sony, Fujifilm (X-Trans) and one DNG develop at native size through Scene2. The public fixtures (raw.pixls.us, CC0) stay outside the repository.
- **A13 Banding:** a smooth synthetic gradient through Scene2 and the adapter gives monotonic 8-bit output with no step > 1 level in the mid-tones.

## 11. Out of scope for 45

HE/HE★ sensor decoding (separate investigation; 44's fallback stays); a developed-source cache across sizes and Fit-from-sensor for edited RAW (46); GPU pixel stages and removal of the adapter (47); lens corrections, noise reduction, ColorChecker profiling.

## 12. Owner decisions (recommended answers; 45.0-45.4 do not depend on them)

- **Q1 Default process.** Unedited RAW photos and new edits use Scene2 once 45.8 passes. Previously edited photos stay on Legacy1 until the owner uses "Use current RAW processing" in the editor. *Recommended.*
- **Q2 Sliders.** On Scene2 RAW photos, Exposure, Temperature/Tint and Highlights drive the RAW stage (scene-linear); no new panel. *Recommended.*
- **Q3 Removal.** Renderer modes 0/1 and their switches are deleted once Legacy1 runs through the engine bit-identically (45.1). *Recommended.*
- **Q4 Fixtures.** Download public CC0 RAW samples (raw.pixls.us: Canon CR2/CR3, Sony ARW, Fujifilm RAF, one DNG, one Panasonic or Olympus) into the scratchpad; never commit them. *Recommended.*
