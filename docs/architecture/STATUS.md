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

## State (2026-12-13)

Nothing is in progress.

- **Round fourteen, cleanup (owner asked 2026-12-13), on branch `cleanup/album-list` (pushed, not merged):** candidate **85** (Album list as the only writer of album rows) and the housekeeping items done. `sidebar::refresh` no longer writes album rows (the Album list does, on `Edited`/`LibraryOpened`), so availability, folder removal and the library switch stop recounting albums with their own generation; the Albums home's Type, Layout, Sort and Size controls redraw the list the Album list last gave it instead of rereading `db::albums` (counts were losing the browse scope; display test `home_controls_redraw_the_list_they_were_given`). Housekeeping: unused album callbacks removed from `PhotoActionContext`, duplicate `folder_gridview_experiment_enabled` merged into `sectioned_folder_view_enabled`, dead `OverlayAnchor::label` removed, `cargo-fmt-check.txt` deleted, finished notes (`audit-themes.md`, LiveGPU recovery handoff, both NEF investigation notes, V1 documentation checklist) archived to `.deleteme/docs/`. Owner follow-up: the sidebar's Library heading shows the open library's name (WALK) at startup and after a switch, instead of the fixed LIBRARY (checked live on Walk over AT-SPI). Candidate 86 (viewer return) started 2026-12-13, see its row. Other round-fourteen candidates (87 folder watches, 88 album edits, 89 read-only network kind in Photo capabilities, 90 zoom slider input, 91 Properties content) wait for an explicit request; 89 first needs a check of Delete on a mixed local/network selection.

- **Owner request 2026-12-13:** Time blocks Smart Albums, Delete Albums…, Export Album…, the photo menu's Album section and the album card Edit Rules fix, merged into `main` as `91dba839`; write-up in [`STATUS-completed.md`](STATUS-completed.md) ("Owner request 2026-12-13"). Other branches deleted, local and remote.
- **Round thirteen closed 2026-12-13:** 78 (RAW cache ownership) and 84 (foreground responsiveness) complete and merged into `main`, with the RAW colour and tone investigation (Scene2 kept). Every other open candidate (63-66, 69-72, 79-83) is parked until the owner asks for it. Write-ups in [`STATUS-completed.md`](STATUS-completed.md) under 78 and 84.
- **Freeze (owner, 2026-12-13):** RAW engine and performance development is frozen except for confirmed bugs, image-quality defects and significant user-facing regressions.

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
| 63 | One named ladder for every CSS provider priority | Worth exploring | **parked** (owner, 2026-12-13), not started (overlaps parked 51) | | `src/css/mod.rs`, `src/window/theme.rs`, `src/library_home.rs`, `src/albums/view.rs` |
| 64 | Theme families: one shared stylesheet, a palette per theme (Christmas, template clones) | Worth exploring | **parked** (owner, 2026-12-13), not started | | `themes/christmas-*`, template-clone themes |
| 65 | One "theme applied" event for code that bakes theme colours | Worth exploring | **parked** (owner, 2026-12-13), not started | | `src/window/theme.rs`, `src/albums/coverflow.rs`, `src/library_home.rs`, `src/edit/draw_ui.rs`, `src/settings.rs` |
| 66 | A neutral base instead of iDark under every theme | Speculative | **parked** (owner, 2026-12-13), not started (owner: iDark stays the base for now) | | `themes/iDark`, `src/window/theme.rs` |

## Round eleven (2026-12-11): recently changed code

Review: `mattpocock-skills:improve-codebase-architecture` on the files changed most in the last month (report in the session, not in the repo). Owner's terms for 67: startup and the library switch only; the Settings thumbnail handler, the theme engine (corner style) and `SessionState` stay outside; startup's behaviour wins where the switch drifted; each drift gets a red/green test; feature branch, no push or merge without approval.

| # | Candidate | Strength | State | Branch | Owning modules |
|---|---|---|---|---|---|
| 67 | Library settings: apply a library's saved settings once, at startup and on a switch | Strong | merged 2026-12-11 (fast-forward of `refactor/library-settings` to `d480c058`, branch deleted) | | `src/window/library_settings.rs`, `src/window/build.rs` (startup, switch), `src/grid/virtualization.rs` (`adopt_default_zoom`) |
| 69 | The LiveGPU canvas takes one "show this" request: setup order, renderer choice and fallback reason inside the canvas (reopens 7) | Strong | **parked** (owner, 2026-12-13), not started | | `src/edit/live_gpu.rs`, `src/edit/editor.rs`, `src/edit/overlays_ui.rs` |
| 70 | Header homes: where each header and its title buttons live per mode (#297) | Strong | **parked** (owner, 2026-12-13), not started | | `src/window/layout.rs` (`place_window_controls`), `src/window/immersive.rs`, `src/window/sidebar_presentation.rs` |
| 71 | Library Home page state: Home, Setup, Help from one reducer | Worth exploring | **parked** (owner, 2026-12-13), not started | | `src/library_home.rs` |
| 72 | Sidebar section open state in one value (Shared joins `SectionsOpen`) | Speculative | **parked** (owner, 2026-12-13), not started | | `src/sidebar.rs`, `src/window/layout.rs` |

## Round thirteen (2026-12-12): recently changed code

**Execution order (owner, 2026-12-12; round closed 2026-12-13): performance, reliability, RAW compatibility, user experience.**

**Round closed (owner, 2026-12-13).** 78 and 84 are complete and merged into `main`. Everything still open is parked until the owner asks for it: 83, 79, 80, 81 and 82 here, and 69 to 72 above. Development returns to core PIC.

**Freeze (owner, 2026-12-13):** RAW engine and performance development is frozen except for confirmed bugs, image-quality defects and significant user-facing regressions. No further performance investigations, benchmarks, architectural changes or optimisation experiments.

Review: `mattpocock-skills:improve-codebase-architecture` on the files changed most since 2026-11-28 (report in the session, not in the repo). Read-only: the owner accepted the round on 2026-12-12 with the decisions below and asked that none be implemented now (RAW Stage 1.6 in progress). Candidate 83 came from Stage 1.6, not from the review.

| # | Candidate | Strength | State | Branch | Owning modules |
|---|---|---|---|---|---|
| 78 | One RAW pixel request for every surface: size rule, fallback, orientation and cache keeping from the caller's target and intent (batch print/export currently keeps frames whenever a viewer is open and can evict it) | Strong | **complete, merged** (owner, 2026-12-12): cache ownership fix `357e89dd`; the owner's live smoke test (editor slider while Print prepares other RAWs) passed. Write-up in [`STATUS-completed.md`](STATUS-completed.md) under 78. Size, orientation and fallback consolidation stays deferred (see the findings below, with 36); the remaining editor preview latency is parked as 84 | | `src/develop.rs`, `src/develop/cache.rs`, `src/thumbnail/viewer.rs`, `src/edit/render.rs`, `src/window/print.rs` |
| 79 | Scan job owns its transitions (Stop, maintenance cancel and recovery each reset a different subset of `ScanJobState` by hand) | Strong | **parked** (owner, 2026-12-13); accepted (owner, 2026-12-12); reproduce a real scan lifecycle failure before any production change; tests must exercise the same transition methods production calls | | `src/window.rs` (`ScanJobState`), `src/window/build.rs` |
| 80 | Print, collage export and Settings stats run through Activity's `Operation` (print drops failed renders silently) | Worth exploring | **parked** (owner, 2026-12-13); accepted (owner, 2026-12-12); silent print failures first, reuse Activity's `Operation`, incremental; review the overlap with parked 34 | | `src/window/print.rs`, `src/collage/editor.rs`, `src/settings.rs`, `src/window/activity/` |
| 81 | InfoBar action catalogue with named ids instead of constructor positions | Worth exploring | **parked** (owner, 2026-12-13); deferred until there is a practical need (owner, 2026-12-12); when scheduled: stable action identities, existing toolbar preferences and appearance preserved | | `src/infobar.rs` |
| 82 | Album appearance preferences beside `albums/` instead of in Settings | Speculative | parked indefinitely (owner, 2026-12-12): insufficient architectural benefit | | `src/settings.rs`, `src/albums/` |
| 83 | RAW compatibility: Nikon High Efficiency★ NEF (Z5 II) develops under Scene2 instead of falling back to the camera JPEG | Worth exploring | **parked** (owner, 2026-12-13); not started; found by RAW Stage 1.6 (12 owner portraits unusable for validation); outside Stage 1.6 scope | | `third-party/rawler/src/decoders/nef*`, `src/thumbnail/raw_source.rs` |
| 84 | Foreground responsiveness during background processing: editor drag previews slow down while Print or Export renders RAWs | Worth exploring | **complete, merged 2026-12-13**: one low-priority background pool that parks half its threads while a full-resolution view is open, plus a fixed glibc mmap threshold. Release, 61 RAWs: slider p99 during export 189–206 → 82–123 ms, main-loop p99 141–162 → 54–69 ms, editor open 3.7–4.7 → 1.1–1.5 s, settled RSS after 3 exports 936 → 288 MB. Missed targets, accepted: slider < 50 ms and main-loop < 30 ms (GTK renderer pauses); export with nothing open −11% throughput (+13% elapsed time; suspected: serial decode now holds pool threads). While editing −23% throughput (+30% elapsed). Write-up in [`STATUS-completed.md`](STATUS-completed.md) under 84 | | `src/window/print.rs`, `src/edit/export_batch.rs`, `src/edit/preview.rs`, `src/develop/` |
| 86 | Viewer return: one reducer decides where the gallery lands when the viewer closes | Strong | **in progress** (owner, 2026-12-13), branch `candidate/86-viewer-return`, not merged. Move only: the five flags and the close-prepare, close-ready and visibility closures in `build()`/`layout.rs` became the pure `window::viewer_return::ViewerReturn` (search return to the photo's folder, the prepared-close guard, the 25 ms restore and its cancel rules) and its adapter `window::viewer_return_widgets`. Unit tests 7/7; live gestures on Xvfb 3/3 (search result → viewer → Esc lands in its folder; #268 half-typed search cleared on Esc; plain close restores in place). Display tests `closing_the_viewer_clears_a_half_typed_search` and `closing_the_editor_returns_a_library_photo_to_the_viewer` fail at "the viewer opened" on `main` too (see Known check failures) | | `src/window/viewer_return.rs`, `src/window/viewer_return_widgets.rs`, `src/window/build.rs`, `src/window/layout.rs` |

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

- **Albums (2026-12-13):** the album card menu has no Delete Album (Delete Albums… in the header covers it; the sidebar row menu has one). Unit test `network_raw_targeted_root_orientation_is_applied_once` failed in the 2026-12-13 full run ("root EXIF is outside the initial header"); scanner code was not changed, not yet run on an older `main`.

## Known check failures (pre-existing, do not chase)

- Display tests `closing_the_viewer_clears_a_half_typed_search` and `closing_the_editor_returns_a_library_photo_to_the_viewer` (`immersive_tests.rs`) fail on `main` @ `f81293b0` (checked 2026-12-13): activating a grid tile does not open the viewer in the test window ("the viewer opened", lines 1407 and 1346). Not investigated.
- Runtime noise, not bugs: transient `canvas=0x0` during collage init; obsolete lightbox decodes cancelled during fast scroll; RADV "not conformant" Vulkan warning on Fedora/AMD; build warnings from deprecated GTK APIs.
- Display tests `standard_index_controls_preserve_size_and_sort_after_refresh` and `metadata_panel_theme_layout_and_close_reopen` fail on `main` since before Smart Albums.
- `PIC_GUI_SUITE=browse-navigation scripts/test-gui.sh`: 5 of 16 checks FAIL (run 2026-12-10): Browse folder Home/End and Ctrl+Up/Down, Page Up/Down across folders, Photo Wall and Masonry folder Page Up/Down, Grid folder view switch (`saved=missing`). The owner checked this browsing by hand on 2026-12-10 and it works; closed, do not chase.
- Display test `normal_window_shrinks_like_immersive_by_folding_header_tools` fails on `main` @ `340f7c09` (checked 2026-12-10): the window shrinks to 360 px but no header tool moves into the More menu (line 878).
- Display test `print_dialog_options_drive_the_extras_and_preview` fails on `main` @ `cded0632`: "Page Size row missing" (the dialog has no row of that title).
