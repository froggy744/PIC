# Architecture review status

Open and parked work only. [`STATUS-completed.md`](STATUS-completed.md) is the historical record of every review decision for rounds 1-9 (candidates 1-61): merged candidates with their stages and verification, and also the full write-ups of parked and rejected candidates. When a candidate merges, record it there and remove it from this file.

Terms (Thumbnail presentation, Sidebar presentation, Properties presentation, ...) are defined in [`GLOSSARY.md`](../../GLOSSARY.md). Code paths are in [`AUDIT-INDEX.md`](../../AUDIT-INDEX.md).

**NEVER run or trigger GitHub Actions** (no `gh workflow run`, `gh run rerun`, `gh run watch`, `act` or manual dispatch). Pushes trigger workflows too: every pushed commit, merge commits included, carries `[skip ci]` in its message. Verify with local `cargo` checks and tests only.

## Starting a candidate

Load these skills (plugin `mattpocock-skills`) with the Skill tool before designing or changing code:

1. `mattpocock-skills:codebase-design`: the vocabulary (module, interface, depth, seam, adapter, leverage, locality) and the deletion test. Use its terms in code comments, commits and this file.
2. `mattpocock-skills:grilling`: walk the candidate's decision tree with the owner (constraints, the shape of the deepened module, what sits behind the seam, which tests survive) before writing code. Record the decisions under the candidate's section here, as candidate 4 did.
3. `mattpocock-skills:domain-modeling`: keep [`GLOSSARY.md`](../../GLOSSARY.md) current. Add a term for the deepened module when it names a new concept. If the owner rejects a candidate for a lasting reason, offer an ADR.
4. `mattpocock-skills:tdd`: build the pure module test-first (table tests), then the GTK adapter.

For a new review round, run `mattpocock-skills:improve-codebase-architecture` and record its candidates here.

## When a candidate moves

- **Started:** set the state to `in progress` and give the branch name.
- **Merged:** set the state to `merged` and give the merge commit (or the commit range if it went straight to `main`), the owning modules, and any follow-up work that is still open.
- **Owner rule added:** a merged candidate whose adapter must be the only writer of some widgets gets a rule in `scripts/check-presentation-owners.sh` in the same change.

## State (2026-12-12)

Nothing is in progress. `main` is the only branch, local and on GitHub.

- **Round twelve, Collage (owner asked):** candidates 73-77 and the follow-ups merged 2026-12-11 (fast-forward of `refactor/collage-architecture`, branch deleted); write-up in [`STATUS-completed.md`](STATUS-completed.md) ("Round twelve").
- **Fixed 2026-12-12:** Lightroom exports dated by file time (EXIF read strictly; owner-checked live) and the presentation guard at 0 hits; write-up in [`STATUS-completed.md`](STATUS-completed.md) ("Fixed 2026-12-12").
- **Round eleven (owner asked):** candidate 67 (Library settings) merged and owner-checked live 2026-12-11. Candidate 68 measured and parked 2026-12-11 (clarity adds ~1.1 ms GPU per pan frame at 100%, no dropped frames; see Parked). Candidates 69-72 wait for an explicit request.
- **Round ten, appearance themes (owner asked):** Stage 0 and candidate 62 merged and owner-checked live (theme switching, picker order, Terminal's screensaver style). Candidates 63-66 wait for an explicit request.
- **Fixed and owner-checked 2026-12-11:** bug #301 (GPU editor canvas after fast theme switches) and the startup Photo Wall columns (restart came back short of the saved scroll); write-ups in [`STATUS-completed.md`](STATUS-completed.md) ("Fixed 2026-12-11").
- **Round nine** (Activity and notifications, 55-61): closed, all merged 2026-12-09.
- Write-ups of everything merged are in [`STATUS-completed.md`](STATUS-completed.md) ("Fixed 2026-12-12", "Fixed 2026-12-11", "Round eleven", "Round ten", "Merged 2026-12-11", ...).

**Current phase (owner, 2026-12-09): release stability.** Real-world testing, memory stability and measurable performance improvements. Investigate confirmed problems only; no speculative abstractions, unnecessary refactoring or UI redesign. Preserve all existing architecture decisions. Start a review round or a candidate only when the owner explicitly asks (rounds ten and eleven were asked for); every other candidate stays parked until the owner names it by number.

## Round ten (2026-12-11): appearance themes

Review: `mattpocock-skills:improve-codebase-architecture` on themes (report in the session, not in the repo). Owner's terms for the work: Stage 0 and candidate 62 only; keep the look of all 30 themes, user-installed themes and saved preferences; no CSS priority redesign; iDark stays the base; 51 and 54 stay closed; no speculative abstractions; feature branch, no merge without approval.

| # | Candidate | Strength | State | Branch | Owning modules |
|---|---|---|---|---|---|
| 62 | Theme manifest: theme behaviour from the header, pure activation plan | Strong | merged 2026-12-11 (fast-forward of `feature/theme-manifest`) | | `src/css/theme_discovery.rs`, `src/window/theme.rs`, `src/settings.rs` (picker), `themes/*/theme.css` headers |
| 63 | One named ladder for every CSS provider priority | Worth exploring | not started (overlaps parked 51) | | `src/css/mod.rs`, `src/window/theme.rs`, `src/library_home.rs`, `src/albums/view.rs` |
| 64 | Theme families: one shared stylesheet, a palette per theme (Christmas, template clones) | Worth exploring | not started | | `themes/christmas-*`, template-clone themes |
| 65 | One "theme applied" event for code that bakes theme colours | Worth exploring | not started | | `src/window/theme.rs`, `src/albums/coverflow.rs`, `src/library_home.rs`, `src/edit/draw_ui.rs`, `src/settings.rs` |
| 66 | A neutral base instead of iDark under every theme | Speculative | not started (owner: iDark stays the base for now) | | `themes/iDark`, `src/window/theme.rs` |

## Round eleven (2026-12-11): recently changed code

Review: `mattpocock-skills:improve-codebase-architecture` on the files changed most in the last month (report in the session, not in the repo). Owner's terms for 67: startup and the library switch only; the Settings thumbnail handler, the theme engine (corner style) and `SessionState` stay outside; startup's behaviour wins where the switch drifted; each drift gets a red/green test; feature branch, no push or merge without approval.

| # | Candidate | Strength | State | Branch | Owning modules |
|---|---|---|---|---|---|
| 67 | Library settings: apply a library's saved settings once, at startup and on a switch | Strong | merged 2026-12-11 (fast-forward of `refactor/library-settings` to `d480c058`, branch deleted) | | `src/window/library_settings.rs`, `src/window/build.rs` (startup, switch), `src/grid/virtualization.rs` (`adopt_default_zoom`) |
| 69 | The LiveGPU canvas takes one "show this" request: setup order, renderer choice and fallback reason inside the canvas (reopens 7) | Strong | not started | | `src/edit/live_gpu.rs`, `src/edit/editor.rs`, `src/edit/overlays_ui.rs` |
| 70 | Header homes: where each header and its title buttons live per mode (#297) | Strong | not started | | `src/window/layout.rs` (`place_window_controls`), `src/window/immersive.rs`, `src/window/sidebar_presentation.rs` |
| 71 | Library Home page state: Home, Setup, Help from one reducer | Worth exploring | not started | | `src/library_home.rs` |
| 72 | Sidebar section open state in one value (Shared joins `SectionsOpen`) | Speculative | not started | | `src/sidebar.rs`, `src/window/layout.rs` |

## Round thirteen (2026-12-12): recently changed code

Review: `mattpocock-skills:improve-codebase-architecture` on the files changed most since 2026-11-28 (report in the session, not in the repo). Read-only: the owner accepted the round on 2026-12-12 with the decisions below and asked that none be implemented now (RAW Stage 1.6 in progress). Candidate 83 came from Stage 1.6, not from the review.

| # | Candidate | Strength | State | Branch | Owning modules |
|---|---|---|---|---|---|
| 78 | One RAW pixel request for every surface: size rule, fallback, orientation and cache keeping from the caller's target and intent (batch print/export currently keeps frames whenever a viewer is open and can evict it) | Strong | cache ownership fix `357e89dd` approved by the owner 2026-12-12, subject to a live application smoke test (pending); complete once it passes. Size, orientation and fallback consolidation stays deferred (see the findings below, with 36); the remaining editor preview latency is parked as 84 | | `src/develop.rs`, `src/develop/cache.rs`, `src/thumbnail/viewer.rs`, `src/edit/render.rs`, `src/window/print.rs` |
| 79 | Scan job owns its transitions (Stop, maintenance cancel and recovery each reset a different subset of `ScanJobState` by hand) | Strong | accepted (owner, 2026-12-12); reproduce a real scan lifecycle failure before any production change; tests must exercise the same transition methods production calls | | `src/window.rs` (`ScanJobState`), `src/window/build.rs` |
| 80 | Print, collage export and Settings stats run through Activity's `Operation` (print drops failed renders silently) | Worth exploring | accepted (owner, 2026-12-12); silent print failures first, reuse Activity's `Operation`, incremental; review the overlap with parked 34 | | `src/window/print.rs`, `src/collage/editor.rs`, `src/settings.rs`, `src/window/activity/` |
| 81 | InfoBar action catalogue with named ids instead of constructor positions | Worth exploring | approved for future scheduling (owner, 2026-12-12): stable action identities, existing toolbar preferences and appearance preserved | | `src/infobar.rs` |
| 82 | Album appearance preferences beside `albums/` instead of in Settings | Speculative | parked indefinitely (owner, 2026-12-12): insufficient architectural benefit | | `src/settings.rs`, `src/albums/` |
| 83 | RAW compatibility: Nikon High Efficiency★ NEF (Z5 II) develops under Scene2 instead of falling back to the camera JPEG | Worth exploring | not started; found by RAW Stage 1.6 (12 owner portraits unusable for validation); outside Stage 1.6 scope | | `third-party/rawler/src/decoders/nef*`, `src/thumbnail/raw_source.rs` |

### Candidate 78 findings (investigation only, 2026-12-12)

Measured with temporary ignored tests that call the production functions (`render_for_export`, `develop::camera_image`, `FullResolutionUse`). The tests ran in a debug test binary and were removed afterwards. The RAW files were the 24 MP Z 5 NEF `DSC_1255` (viewed) and DSC_1284, the α7 III and the D850 (printed). The print bound was 1,754 px, on three workers like Print.

**Demonstrated problems**

1. **Foreground eviction, reproduced.** With a viewer or editor open, Print or Export of other RAWs keeps every frame it develops: `get_or_develop` keeps whenever `full_resolution::active()`. The 384 MiB budget holds one 24 MP frame (290 MB), so the viewed photo's frame is pushed out.

   | | Viewer open | Viewer closed (control) |
   | --- | --- | --- |
   | Viewed frame again before print | 0.0 ms (cache hit) | 607 ms (not kept) |
   | Viewed frame again after print | **609 ms** (develops again) | 622 ms |
   | RSS after print | **783 MB** (the D850 frame, 523 MB, kept past the budget as "newest") | 249 MB |

   In the viewer, Print sends the whole selection with the shown photo as anchor, so it reaches this path directly. So does a batch export started from the grid while a photo is then opened. From the code, not measured live: after eviction the editor's next GPU preview develops again (`preview.rs` calls `camera_image`). Drag drafts get no frame (`scene2_draft_float` returns `None`) and fall back to a full develop.
2. **Legacy1 export keeps a frame with nothing open.** A full-size Legacy1 NEF export inserts its sensor frame into `VIEWER_NEF_SOURCE_CACHE` without checking `active()`. On the D800 that is 145 MB, kept until a viewer next opens and closes. The second export hit it (165 ms against 1,318 ms).
3. **Memory, observation only.** Peak RSS was 2.69 GB for three print workers and 4.76 GB for a six-worker Scene2 export at 2,048 px (D850, D800, 6D, RP, α7 III, Z 5). Half size still develops and holds the full frame (gate A8): the size rule changes only the pixel-stage cost. Not a reported problem; no change proposed.

**Duplicated decisions** (none caused a demonstrated bug)

- **Size.** Three Scene2 copies of the Half or Full rule, each re-reading the RAW headers: `decode_edit_base_raw` and `develop_scene2_for_viewer_float` (identical: half covers the target), and `scene2_export_size` (1.5× margin, the Legacy1 `develop_nef_half_for_export` rule).
- **Fallback.** `decode_scene2_float` returns `None`, and each caller falls back its own way: editor and viewer to the Legacy1 viewer decode, export to `decode_raw_source_for_export_sized`.
- **Orientation.** Applied in `decode_scene2_float`, `decode_scene2_draft_float` and the editor's GPU path. All three read `exif_orientation`, so they are consistent.
- **Retention.** Four rules: the develop cache (global `active()`), the thumbnail worker (`get_or_develop_unkept`), `Scene2ViewerFrames` (`active()`) and the Legacy1 NEF cache (always). The caller's intent is never asked.

**Overlap with 30 and 36.** Both concern which decode the Legacy1 lightbox uses at zoom levels, plus 36's decode plan for the viewer. Candidate 46 already made edited Scene2 photos develop at Fit, which removes 30's problem 2 for Scene2. 30's problem 1, the look jumping between zoom and 1:1 on unedited NEFs, is a product decision that 78 does not need. 36's decode plan is the viewer-only half of 78's size and fallback rule. Neither is needed to fix problems 1 and 2.

**Proposed smallest change** (approved by the owner 2026-12-12 and implemented, see the result below):

- **Retention as a request intent.** Give `decode_scene2_float` (and the Legacy1 native NEF decode) the caller's retention: foreground (viewer, editor) or background (export, print, quick save, thumbnails).
- **Background keeps nothing.** A background request still shares a cached or in-flight frame, so printing the viewed photo stays a hit. It never inserts a frame. That is the existing `get_or_develop_unkept` path, already unit-tested.
- **Scope.** About five call sites, no change to pixels, sizes or quality policies.
- **Tests.** A red/green test on `get_or_develop_in`: a background develop with a foreground use open leaves the foreground frame in place. Then one ignored real-photo test repeating the measurement above.
- **Later, optional.** Consolidate size and fallback into one `RawPixelRequest` together with 36, only if a later change needs it.

**Result (2026-12-12).** `develop::DevelopIntent { Foreground, Background }` goes with every RAW develop:

- **Scene2 develop cache.** `get_or_develop` keeps a frame only for a foreground request while a viewer or the editor is open. A background request shares a kept or in-flight frame without reordering the kept frames. A foreground request that joins a background develop keeps the frame.
- **Legacy1 NEF source cache.** A background request reuses a kept frame without promoting it and never inserts one.
- **Who passes what.** `render_for_export_sourced` passes Background, so export, print, quick save and copy all do; so does the thumbnail worker, as before. The viewer, the editor, Compare and collage pass Foreground.
- **Unchanged.** Pixels, sizes, orientation, fallbacks, the budget and release on close.

Tests:

- **Real-photo tests** (ignored, one per process), each red on the old code: `printing_other_raws_keeps_the_viewed_frame`, `a_grid_export_running_when_a_viewer_opens_keeps_only_the_viewed_frame` and `a_legacy1_export_keeps_no_nef_frame`.
- **Unit tests:** `a_background_request_neither_keeps_its_frame_nor_reorders_the_kept_ones`, plus both arrival orders on one in-flight develop: `a_viewer_keeps_the_frame_it_shared_from_a_background_develop` (now also asserts one develop) and `a_background_request_shares_the_viewers_develop_in_flight`.

| Measured (debug test binary) | Before | After |
| --- | --- | --- |
| Viewed Z 5 frame after printing three other RAWs | developed again, 608–639 ms | cache hit, 0.0 ms |
| RSS after that print | 764–783 MB (D850 frame kept) | 518 MB (no printed frame kept; the rest is allocator retention) |
| Kept after a grid export while a viewer opened | the last exported frame (X-T3) | the viewed frame only |
| Legacy1 D800 full-size export, nothing open | 145 MB frame kept, RSS 408 MB | nothing kept, RSS 255 MB |
| Editor frame lookup during a 3-worker print (per slider tick) | worst 1.93–2.04 s (the evicted frame develops again) | worst 0.1 ms |
| Editor CPU drag draft during that print | p50 31–33 ms, worst 137–140 ms (while the 2 s develop blocked the editor) | p50 48–50 ms, worst 0.59–0.90 s |

The draft worst case after the fix is CPU contention with the print workers on the shared Rayon pool. That contention was there before, hidden behind the 2 s stall. Worker limits are unchanged, as the owner asked. The editor ticks were measured headless, in a temporary test that called the editor's own per-tick functions. The fix was not checked in the running app: driving Export's folder chooser or Print's system dialog on the owner's desktop was not practical.

Regression checks, one process each, `--test-threads=1`, Xvfb, all pass:

- **Gates:** the Legacy1 golden gate, `scene2_validates_on_real_photos`, and the other 11 `raw_golden_tests`.
- **Develop:** the 6 `develop` real-photo tests, the Legacy1 owned-crop test and both `raw_source` fallback tests (the Z5 II HE★ camera-JPEG fallback included).
- **Unit modules:** develop, thumbnail, edit::render, lightbox, export_batch, full_resolution.

Not run: `issue_290_dng_develops_without_decoder_panic` and `remote_scene2_thumbnail_develops`, which need a specific DNG and a remote RAW URI.

## Parked candidates

Each waits for an explicit request from the owner. Their write-ups are in [`STATUS-completed.md`](STATUS-completed.md) under the same number.

| # | Candidate | Strength | State | Merged as | Owning modules |
|---|---|---|---|---|---|
| 30 | Lightbox zoom shows the NEF sensor develop | Worth exploring | saved for later (2026-11-27), not started | | `src/thumbnail/viewer.rs` (`decode_local_raw_for_viewer`, `viewer_nef_source_cache_lookup`), `src/lightbox/render.rs` (`viewer_zoom_decode_target`) |
| 34 | Export run returns a typed outcome | Strong | parked by the owner (2026-11-28; Friday's render pipeline export work covers most of it) | | `src/window/build.rs:4120-4560`, `src/edit/export_batch.rs` |
| 35 | Layer placement shared by Text and Overlays (after 32) | Worth exploring | parked by the owner (2026-11-28) | | `src/edit/overlays_ui.rs`, `text_ui.rs`, `model.rs` |
| 36 | RAW decode plan for the viewer (with 30) | Worth exploring | parked by the owner (2026-11-28) | | `src/thumbnail/viewer.rs`, `src/lightbox/render.rs` |
| 37 | Photo file operations return a Photo change | Worth exploring | small fix merged (fast-forward of `fix/remove-from-library-photo-change`, `e03f5c50`); the operations module parked | | `src/window/photo_actions.rs`, `src/window/availability.rs` |
| 41 | Opening Compare as one request | Worth exploring | not now (owner, 2026-12-05) | | `src/window/build.rs` (`open_compare`), `src/window/compare_widgets.rs` |
| 42 | Compare takes the Photo change | Speculative | not now (owner, 2026-12-05) | | `src/window/photo_change_widgets.rs`, `src/window/compare_widgets.rs` |
| 43 | Compare panes on `ViewerPane` | Speculative | not now (owner, 2026-12-05); goes against the Stage 3-6 "embedded Lightbox" decision | | `src/lightbox/impl.rs`, `src/lightbox/pane.rs` |
| 47 | Remove the 8-bit compatibility adapter: float tone in `apply_recipe`, RGBA16F in LiveGPU | Worth exploring | steps 1–2 merged 2026-12-07 with 44; step 3 parked by the owner | | `src/edit/render.rs`, `src/edit/tone.rs`, `src/edit/live_gpu.rs` |
| 51 | CSS layers: shared providers above the themes set geometry only; themes own surfaces and colours | Speculative | small version: quick filters 2026-12-08 and thumbnail marks 2026-12-11 (named colours below the themes), owner asked; full 51 parked | | `src/css/mod.rs`, `src/css/components/quick_filters.css`, `src/css/components/thumbnail_status_colours.css`, `themes/*/theme.css`, `docs/THEMES.md` |
| 54 | Theme bar heights through one bar contract | Speculative | deferred (owner, 2026-12-08) | | `themes/*/theme.css` |
| 68 | LiveGPU frame plan: which passes run and which results are reused, decided without GL (clarity and effect luminance re-blur on every pan) | Strong | parked by the owner (2026-12-11) after a live benchmark (#302): clarity costs ~1.1 ms GPU per pan frame. Reopen conditions in the write-up; benchmark in [`benchmarks/candidate-68-editor-pan-clarity/`](benchmarks/candidate-68-editor-pan-clarity/README.md) | | `src/edit/live_gpu.rs` (render closure, `GlObjects`, pass helpers) |
| 84 | Foreground responsiveness during background processing: editor drag previews slow down while Print or Export renders RAWs | Worth exploring | parked (owner, 2026-12-12); found after candidate 78; cause not established (CPU contention on the shared Rayon pool is a hypothesis) | | `src/window/print.rs`, `src/edit/export_batch.rs`, `src/edit/preview.rs`, `src/develop/` |

## Open follow-ups (not release blockers)

Finished fixes and measurements are archived in [`STATUS-completed.md`](STATUS-completed.md) ("Owner-checked 2026-12-10" and "Release stability, #282 follow-ups").

- **RAW (#282), open limitations** (debug build, 24 MP Z 5 NEF unless noted):
  - *Edited RAW at first Fit* develops (~0.8-1.1 s; 728 ms for a D800) where an unedited one shows the camera JPEG (~20 ms).
  - *Print* (merged on `main` as `a37821f3`, 2026-12-11): the options dialog shows the cached gallery thumbnails only and renders nothing; Print renders the files at the size each photo prints at (paper ÷ prints per page at 300 DPI, capped at 4000 px: A4 ~3,508 px, 4 per page ~1,754 px with the half-size RAW develop), with a progress window, then opens the system print dialog. Measured live (debug, 24 MP Z 5 NEF, 3 at once): ~2.1 s per NEF at 4 per page, peak ~1.5 GB while rendering. **Still slow for large batches** (53 NEFs ~37 s): the Scene2 "half" develop still demosaics the full sensor (`develop_sensor` ~970 ms). Open: a true half-size Scene2 develop (2×2 Bayer binning), or printing unedited RAWs from the camera JPEG (owner declined for now).
  - *Editor memory:* ~740 MiB RSS while open, up to ~1.1 GiB during slider drags, returned on close. Unexplained 4.5-9 MiB kept per editor session (possibly a GL context per filter tile).
  - *1:1 rotation of an edited RAW:* ~1.3-1.6 s per click; left as is (owner).
  - Deferred: 47 step 3, trait consolidation.
  - Color and Tone Candidate 01: **closed 2026-12-12 (owner)**. Stages 1.1–1.6 complete; Stage 1.7 not required, Stage 1.8 not justified. Scene2 stays the production RAW process; no Scene3 candidate is approved. Write-ups: [1.1 baseline](raw-color-tone-stage11.md), [1.2 gamut](raw-gamut-stage12.md), [1.3 exposure](raw-exposure-stage13.md), [1.4 base tone](raw-tone-stage14.md), [1.5 camera profiles and highlight trace](raw-profile-stage15.md), [1.6 combined experiments](raw-combined-stage16.md). Reproduction scripts, fixture provenance and the test-only captures stay in `scripts/raw-fixtures/` and `src/develop/quality_*.rs`. No more tone-curve experiments for now.
  - *Parked photographic investigations* (owner, 2026-12-12; start only on request):
    - **Automatic exposure placement:** the 2.70× anchor cap (hit by 12 of 13 Stage 1.6 validation files), the p50/p85 luminance targets and composition sensitivity. Scene2's midtone error against camera JPEGs changes sign by scene, so a global tone change cannot fix it.
    - **Highlight treatment:** natural whites, colour and highlight separation without revealing sensor-clipping artifacts (the Nikon clipped-blue residual that Scene2's white blend hides; Stage 1.5/1.6).
    - Related open question, not tone: the Canon EOS 6D fixture's frame-wide magenta comes from its as-shot WB levels (Stage 1.6).
- **Settings 2.0 (48):** Settings reopen memory is flat. Undecided: whether Library Manager and Settings window preferences should be app-wide instead of per library.
- **Activity (55-61):** library switching during a running scan has no automated test of the scan timer (checked by hand by the owner 2026-12-09); SMB/NFS/offline folder actions are unit-tested only. The scan view still emits `ShowProgress`, `StatusVisible` and `HideProgressAfter`, which the Activity button ignores.

## Known check failures (pre-existing, do not chase)

- Runtime noise, not bugs: transient `canvas=0x0` during collage init; obsolete lightbox decodes cancelled during fast scroll; RADV "not conformant" Vulkan warning on Fedora/AMD; build warnings from deprecated GTK APIs.
- Display tests `standard_index_controls_preserve_size_and_sort_after_refresh` and `metadata_panel_theme_layout_and_close_reopen` fail on `main` since before Smart Albums.
- `PIC_GUI_SUITE=browse-navigation scripts/test-gui.sh`: 5 of 16 checks FAIL (run 2026-12-10): Browse folder Home/End and Ctrl+Up/Down, Page Up/Down across folders, Photo Wall and Masonry folder Page Up/Down, Grid folder view switch (`saved=missing`). The owner checked this browsing by hand on 2026-12-10 and it works; closed, do not chase.
- Display test `normal_window_shrinks_like_immersive_by_folding_header_tools` fails on `main` @ `340f7c09` (checked 2026-12-10): the window shrinks to 360 px but no header tool moves into the More menu (line 878).
- Display test `print_dialog_options_drive_the_extras_and_preview` fails on `main` @ `cded0632`: "Page Size row missing" (the dialog has no row of that title).
