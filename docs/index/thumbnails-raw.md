# Thumbnails, decoding, RAW development

From a file to pixels: thumbnail cache, format decoders, and the RAW engine. RAW work is frozen except for confirmed bugs (`docs/architecture/STATUS.md`).

See also: how tiles request thumbnails in [gallery](gallery.md#gallery-thumbnail--scroll-pipeline); `docs/architecture/raw-development-45.md`.

## Tasks

| I want to change... | Read first | Then edit / rules / tests |
|---|---|---|
| Thumbnails / decode | `src/thumbnail.rs`, `src/thumbnail/viewer.rs` | format decoders in `thumbnail/*.rs`; display workers `thumbnail_display.rs`; CI `nef-quality-harness.yml` for NEF paths |

## How the files fit together

`src/thumbnail.rs` holds the quality settings, priority queue and workers. It `include!`s `cache`, `maintenance`, `recovery`, `viewer`, `nef`, `dng`, `decoders`, `batch` and `scene2`, and declares `color`, `raw_quality` and `raw_source`.

`src/develop.rs`: **RAW development engine** (candidate 45, #282; `docs/architecture/raw-development-45.md`). Interface: `RawProcess`, `DevelopSize::{Full, Half}`, `half_size_long_edge`, `develop_rgba8` (Legacy1); Scene2: `Scene2Settings`, `scene2_float`, `scene2_half_size_long_edge`, `UnsupportedLayout`. Callers: `thumbnail/viewer.rs` (`develop_nef_scene_frame`, `develop_nef_half_for_export`, `decode_scene2`, `decode_scene2_for_viewer` (lightbox size rule), `decode_scene2_draft`, `scene2_export_size`). Remote `://` references are developed too (`develop::raw_source`, `cache::fingerprint`). Scene2 routing: `render::decode_edit_base` → `EditBase { image, provenance, raw_stage_applied }` + `display_recipe` (editor stand-in, filter tiles, collage, `render_for_viewer`), and `render_for_export_sourced`. Gate A1 `edit/raw_golden_tests.rs` with `scripts/raw-fixtures/`.

## Files

| File | What it owns |
|---|---|
| `src/image_format.rs` | Format registry (JPEG/HEIC/RAW/SVG...), per-format enable settings, RAW+JPEG pair mode. **With:** `scanner`, `thumbnail`, `db` settings |
| `src/photo_texture.rs` | Edited-thumbnail paintable helper (`edited_thumbnail`, path+rotation+recipe+photo size keyed; the size sets the strength of Sharpen, Noise and Grain). **With:** `edit::render`, `thumbnail` |
| `src/thumbnail_display.rs` | Display-worker pool: decodes thumbnails on background threads, hands paintables to GTK (`DisplayRequest`/`DisplayCompletion`). **With:** `thumbnail`, `grid` |
| `src/thumbnail_trace.rs` | `PICASA_TRACE` thumbnail markers. |
| `src/window/raw_auto.rs` | RAW Auto selection job, progress, Stop and guarded undo for the last batch. **With:** `photo_actions`, `develop::raw_auto`, `db/history.rs`, `photo_changed` |
| `src/thumbnail/viewer.rs` | Decode entry points per format (JPEG/HEIC/RAW/SVG dispatch). `decode_for_viewer_retaining`: retained full-size decode (`VIEWER_RETAIN`), one slot per `ViewerPaneId`, ≤ 320 MiB across all panes (a publish over budget is skipped, never evicts another pane), owned by the pane's request in front, taken by its 1:1 decode; `release_viewer_full_decode(pane)`; opaque RGBA resize skips alpha premultiply. Tests `retention_*`, `native_decode_takes_retained_pixels_without_changing_them`, `panes_keep_their_own_pixels_within_one_shared_budget`. |
| `src/thumbnail/quick_preview.rs` | **Quick preview** of an unedited network JPEG: the largest picture of the photo's shape inside its first 68 KB. Served by the generation workers before any thumbnail; memory only. |
| `src/thumbnail/color.rs` | Embedded ICC validation + RGB->sRGB conversion (liblcms). |
| `src/thumbnail/transparency.rs` | **Checkerboard behind transparent pictures** in thumbnails (`without_alpha`, called by the generic and SVG decoders; opaque pictures keep their pixels). Old black thumbnails: SVGs have their own cache version, other formats are renewed when opened (`renew_transparent_thumbnail` in `viewer.rs`). The viewer itself shows transparency as it is. |
| `src/thumbnail/nef.rs` | NEF embedded/uncompressed thumbnail extraction. `nef_thumbnail_jpeg`: the smallest camera JPEG that fills a thumbnail and shows the same picture in the same colours. Network NEFs too (`remote_nef_thumbnail`, one 256 KB read). Real files: `raw_thumbnails_match_the_largest_camera_jpeg` (ignored, in `batch.rs`). |
| `src/thumbnail/raw_quality.rs` | RAW decode quality options. |
| `src/thumbnail/raw_source.rs` | **RAW source** (candidate 44, issue #282): `RawFailure` (unsupported compression, unsupported camera mode, malformed, decoder failure, cancelled) classified from rawler errors; `falls_back_to_camera_jpeg` (only unsupported, only with a camera JPEG); **`SourceProvenance`** (`Decoded` / `CameraJpegFallback`) with `notice(NoticeSurface)` and `export_summary`, the only wording. Produced by `develop_nef_or_camera_jpeg` (viewer.rs, local and remote NEF); carried by `decode_for_viewer_sourced` / `_with_provenance`, the NEF source cache, `decode_raw_source_for_export_sized`, `render::decode_base_for_viewer_sourced` / `render_for_export_sourced`, the editor preview caches, `export_batch::RenderedExport` / `BatchExportOutcome::camera_jpeg_fallbacks`, and lightbox textures (`tag_texture_provenance`, `OfflinePresentation::show_provenance`). Tests: table tests; ignored real-file `unsupported_nef_codec_decodes_native_size_from_the_camera_jpeg` (`PIC_TEST_RAW`), `malformed_raw_never_hides_behind_its_camera_jpeg` (`PIC_TEST_RAW_SUPPORTED`); display `raw_fallback_notice_follows_the_texture_on_screen`; `batch_export_reports_camera_jpeg_fallbacks`. |
| `src/thumbnail/cache.rs` | Disk cache paths, sharding, generation guard. |
| `src/thumbnail/maintenance.rs` | Cache stats/cleanup vs DB. |
| `src/thumbnail/decoders.rs` | TurboJPEG target-size decoders + generic decode. |
| `src/thumbnail/dng.rs` | DNG embedded preview extraction. |
| `src/thumbnail/texture.rs` | **Orphan file** (decoded-texture LRU, `PIC_THUMB_TEXTURE_CACHE_MB`) - tracked but referenced by nothing; not compiled. |
| `src/thumbnail/batch.rs` | Bulk cancellable thumbnail creation. `batch_passes`: NEFs and other RAWs with a camera JPEG (`thumbnail_from_camera_jpeg`) four at a time, DNG and rarer local RAWs last and one at a time; visible tiles go first, and one worker goes on while the gallery scrolls. |
| `src/thumbnail/recovery.rs` | Missing-cached-preview recovery: at startup local photos only (`recovery_items_cancellable`); **Make all thumbnails** (Settings > Maintenance) also takes network photos and replaces too small thumbnails (`all_missing_items`, `replace_many_cancellable`). Run by `spawn_thumbnail_recovery` in `src/window/availability.rs`. A run that did not reach its end is remembered in the library (`make-all-thumbnails-unfinished`), and Activity offers **Continue** (`ActivityState::offers_continue`). |
| `src/develop/raw_auto.rs` | **RAW Auto** (#282) checks the tonal range, stores the area tone chosen by `AreaTone::suggest` in a Recipe and skips unsupported sources. Editor and selection share the worker. Diagnostic tests and scoring protocol in `scripts/raw-fixtures/RAW-AUTO.md`. |
| `src/develop/area_tone.rs` | **Area tone** (RAW Auto): `AreaTone` (stored values, `suggest`), `AreaMap` (one small map per frame, `CameraImage::area_map`), `shade` for CPU and the same functions as GLSL (`glsl`, through `look::shared_with_glsl!`). GPU: `scene2.frag` `area_*` uniforms, uploaded in `edit/live_gpu.rs` `render_raw`. |
| `src/develop/denoise.rs` | **RAW Noise Reduction**: `denoise` cleans the demosaiced camera frame (square root, brightness and two colour differences, wavelet bands shrunk by the measured noise). Called by `CameraImage::cleaned` (the slider) and `clean_colour` (every Scene2 frame without a setting: colour noise only, `AUTOMATIC_COLOUR`); the cache key carries the amount (`DevelopKey::with_noise`), and the slider starts from `DevelopKey::uncleaned`. |
| `src/develop/legacy.rs` | **Legacy1**: the pre-45 Nikon scene renderer (formerly `thumbnail/nef_scene.rs`): dual-illuminant as-shot calibration, PPG/superpixel demosaic, post-WB highlight cap, automatic exposure, luminance tone, chroma gain; returns float `DisplayImage`. Must stay byte-identical (A1). |
| `src/develop/profile.rs` | **Camera profiles**: `CameraProfile` holds every calibration of the file (illuminant, XYZ→camera, DNG forward-matrix slot), `ProfileId` for cache keys; Legacy1's exact matrix (`legacy1_xyz_to_camera`, `sensor_to_scene_matrix`); Scene2's `scene2_camera_to_working` (WB in camera space first, mired interpolation, Bradford to D65, linear Rec.2020); `neutral_from_wb`. |
| `src/develop/sensor.rs` | **Scene2 sensor stages**: `develop_camera(RawImage, cancelled) -> CameraImage`, always full size (normalise → highlight reconstruction → demosaic → crop; Bayer PPG, X-Trans demosaic; other layouts are an error); cancellation between stages (`cancelled at develop_<stage>`). `prepare_upload` / `take_upload`: the frame as half floats for the graphics card, converted off the GTK thread. |
| `src/develop/highlights.rs` | **Sensor highlight reconstruction** in the CFA domain (active area only, reference D65 WB, colour ratio from the clip border, any CFA layout). Not the user's Highlights slider. |
| `src/develop/cache.rs` | **Developed-frame cache**: `DevelopKey` (file path/mtime/length, decoder version, sensor-stage version, size, optional profile), 384 MiB LRU byte budget, failed/cancelled develops never cached; `get_or_develop`. |
| `src/develop/pixel.rs` | **Scene2 pixel stages**: `RawParams` (EV, `WhiteBalance::{AsShot, Kelvin}`, recovery), `PixelParams` (WB + profile + exposure folded into one camera→linear-sRGB matrix; automatic anchor from the frame summary under the as-shot white), `render_float` by row band, cancellable; `render_float_half` (Half: each 2×2 block rendered, then averaged in linear light, gate A8); `render_float_draft` (drag draft). |
| `src/develop/look.rs` | **Scene2 look**: chroma, gamut compression (Rec.2020 → sRGB), luminance shoulder with recovery knee, S curve, roll to white, sRGB encode; pure per pixel (GPU-ready constants). Legacy1's look stays in `legacy.rs`. |
| `src/develop/frame.rs` | `DisplayImage` (f32 sRGB-encoded, before quantisation). |
| `src/thumbnail/scene2.rs` | Stored thumbnails of RAW photos edited under Scene2 (candidate 46), when a stored one is stale, and what stands in until it is there (`EditedSource`). One thread makes each (`Making`). The end of a stand-in: a stored develop is reported through `take_priority_completions`, anything else through `take_stand_in_news`; the scan timer tells the gallery, photostrip and Info bar. |
| `src/thumbnail/recolour.rs` | **Fit of an edited RAW**: the camera JPEG in the colours of the small stored develop (`recolour_camera_jpeg` in `scene2.rs`), so scrolling never waits for a develop. Right after an edit `fresh_colours` stands in for the stored develop. |
| `src/full_resolution.rs` | **Full-resolution use**: panes and the editor hold a `FullResolutionUse`; the big RAW buffers are freed when the last one closes. |
| `src/background_compute.rs` | **Background compute**: the one Rayon pool for export, print and Scene2 thumbnails, so they leave cores for the window. |
| `src/develop/quality_baseline.rs` | Test-only RAW look measurements. |
| `src/develop/quality_profile.rs` | Test-only RAW calibration trace. |

## What a change here can break

| Change | At risk | Check first |
|---|---|---|
| Thumbnail / `thumbnail/*.rs` | Grid, lightbox, RAW/NEF/DNG display, cache eviction, edited previews | Decoder/cache-focused tests; `nef-quality-harness.yml` for NEF/RAW paths |
