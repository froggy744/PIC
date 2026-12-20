# Architecture review status

Open and parked work only. [`STATUS-completed.md`](STATUS-completed.md) is the historical record of every review decision: merged candidates with their stages and verification, and the full write-ups of parked and rejected candidates. When a candidate merges, record it there and remove it from this file.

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

## State (2026-12-16)

Nothing is in progress.

- **Owner issue #310 (2026-12-20): folder focus and sidebar**, on `v1.08`, not yet in main, checked by hand 2026-12-20. (1) Photo Wall, Masonry and Honeycomb put a folder chosen in the sidebar at the top of the photos, as Grid does (`wall_scroll_to`); they used to stop with only its heading at the bottom edge. (2) Sidebar rows are rebuilt one way, `sidebar::rebuild::replace_rows` (five paths before): the marked destination, keyboard focus, scroll positions and the scroll-location marker stay. (3) Row menus open from the keyboard (Menu, Shift+F10) and keep their own keys while open; albums are renamed from the sidebar (menu, F2, `win.rename-album`); screen readers are told which sections and branches are open. (4) Selected photos can be dragged from the gallery onto an album or the ALBUMS heading (`grid/photo_drag.rs`, `sidebar/photo_drop.rs`); tested on X11 and native Wayland (`scripts/test-wayland-drag.sh`), including a drop after the album list scrolled and a drag released before it began (GTK issue #8143). (5) An album (or other non-folder view) opens at its first photo instead of the previous view's scroll position (`Gallery::show_from_top`), and an album opened from the Albums page or search scrolls into view in the sidebar. Proposed, not started: one rule for where a gallery destination lands; one scroll rule for the folder tree.
- **Owner request #309 (2026-12-20): updates**, on `v1.08`, not yet in main. (1) The release AppImage carries **Update information** and a `.zsync`, checked by `check-appimage.sh --release --tag`; first real proof is the next GitHub release build. (2) **Update check** in PIC (`src/update_check.rs`, new dependency `ureq`), which tells but never installs. Not taken up: PIC replacing its own AppImage, and a hosted Flatpak repository.
- **Owner request #307 (2026-12-19): tone curves (RGB, R, G, B), histogram and navigator**, merged to the development branch `v1.08`, not yet in main. New modules `edit/tone_curve.rs`, `edit/photo_proxy.rs`, `edit/curve_ui.rs`, `navigator.rs`. GPU and CPU agree within 1 level for JPEG and RAW with a curve. Zoom in Edit: the slider and +/- keep the view's centre, +/- step by 15% from what is on screen (1:1 included). The viewer's slider already kept the last point under the pointer (`apply_viewport_zoom_anchor`; measured 2026-12-19). Owner confirmed drag and curve smoothness. Fixed after owner report (2026-12-19): with Auto Colour or Auto Contrast on, every drag frame was a full CPU render (1.9 s for 36 MP, debug build); a drag now draws on the GPU and the exact CPU frame follows on release (`live_gpu::gpu_draws_preview`). The shader now has every Tools and Auto setting, so no drag renders on the CPU. Smooth (exact) and Vignette (within 1 level) stay on the GPU after release too. Auto Brightness, Auto Enhance and Auto corrections below 100% Intensity show a GPU draft while dragging and the exact CPU frame on release; their estimates come from the CPU kernel's own code on a small GPU readback (`live_gpu::apply_auto_plans`), taken only when the photo, crop, filter or earlier corrections change. Known limit: with a filter on, a photo sitting on one of Auto Enhance's on/off thresholds can get a different exposure estimate in the draft than in the final frame (seen: 22 levels on a synthetic photo). Zoom flicker fixed after owner recording (2026-12-19): each zoom step drew one frame with the new size at the old scroll position, because GTK's layout places the photo before it changes the scroll range; a zoom now sets range and value before the layout (`zoom.rs`, `CanvasAxis::settle`; the first attempt in `868a5632` left the photo shifted). Ctrl+wheel works in every tab except Crop, and the plain wheel scrolls a zoomed photo in Draw: their handlers sat under the Draw layer.
- **Owner request (2026-12-16): scroll FPS.** Three scroll fixes merged into `main` (Honeycomb, Honeycomb zoomed out, All Photos zoomed out); write-up in [`STATUS-completed.md`](STATUS-completed.md), report in [`benchmarks/scroll-fps-walk-2026-12-16/`](benchmarks/scroll-fps-walk-2026-12-16/README.md).
- **Rounds fifteen and sixteen (2026-12-14/15):** 93-97 merged into `main`, archived.
- **Rounds ten to fourteen closed:** what merged is archived; everything still open is in Parked candidates (88-91 included).
- **Freeze (owner, 2026-12-13):** RAW engine and performance development is frozen except for confirmed bugs, image-quality defects, significant user-facing regressions and work the owner asks for.
- Write-ups of everything merged (rounds nine to sixteen, owner requests and fixes) are in [`STATUS-completed.md`](STATUS-completed.md), newest first.

**Current phase (owner, 2026-12-09): release stability.** Real-world testing, memory stability and measurable performance improvements. Investigate confirmed problems only; no speculative abstractions, unnecessary refactoring or UI redesign. Preserve all existing architecture decisions. Start a review round or a candidate only when the owner explicitly asks (rounds ten and eleven were asked for); every other candidate stays parked until the owner names it by number.

## Parked candidates

Each waits for an explicit request from the owner, by number. Write-ups, where there is one, are in [`STATUS-completed.md`](STATUS-completed.md) under the same number; for 63-66, 69-72, 79-83 and 88-92 the row is the record.

| # | Candidate | Strength | State | Branch | Owning modules |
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
| 63 | One named ladder for every CSS provider priority | Worth exploring | **parked** (owner, 2026-12-13), not started (overlaps parked 51) | | `src/css/mod.rs`, `src/window/theme.rs`, `src/library_home.rs`, `src/albums/view.rs` |
| 64 | Theme families: one shared stylesheet, a palette per theme (Christmas, template clones) | Worth exploring | **parked** (owner, 2026-12-13), not started | | `themes/christmas-*`, template-clone themes |
| 65 | One "theme applied" event for code that bakes theme colours | Worth exploring | **parked** (owner, 2026-12-13), not started | | `src/window/theme.rs`, `src/albums/coverflow.rs`, `src/library_home.rs`, `src/edit/draw_ui.rs`, `src/settings.rs` |
| 66 | A neutral base instead of iDark under every theme | Speculative | **parked** (owner, 2026-12-13), not started (owner: iDark stays the base for now) | | `themes/iDark`, `src/window/theme.rs` |
| 68 | LiveGPU frame plan: which passes run and which results are reused, decided without GL (clarity and effect luminance re-blur on every pan) | Strong | parked by the owner (2026-12-11) after a live benchmark (#302): clarity costs ~1.1 ms GPU per pan frame. Reopen conditions in the write-up; benchmark in [`benchmarks/candidate-68-editor-pan-clarity/`](benchmarks/candidate-68-editor-pan-clarity/README.md) | | `src/edit/live_gpu.rs` (render closure, `GlObjects`, pass helpers) |
| 69 | The LiveGPU canvas takes one "show this" request: setup order, renderer choice and fallback reason inside the canvas (reopens 7) | Strong | **parked** (owner, 2026-12-13), not started | | `src/edit/live_gpu.rs`, `src/edit/editor.rs`, `src/edit/overlays_ui.rs` |
| 70 | Header homes: where each header and its title buttons live per mode (#297) | Strong | **parked** (owner, 2026-12-13), not started | | `src/window/layout.rs` (`place_window_controls`), `src/window/immersive.rs`, `src/window/sidebar_presentation.rs` |
| 71 | Library Home page state: Home, Setup, Help from one reducer | Worth exploring | **parked** (owner, 2026-12-13), not started | | `src/library_home.rs` |
| 72 | Sidebar section open state in one value (Shared joins `SectionsOpen`) | Speculative | **parked** (owner, 2026-12-13), not started | | `src/sidebar.rs`, `src/window/layout.rs` |
| 80 | Collage export and Settings stats run through Activity's `Operation` (print done, 2026-12-19) | Worth exploring | **parked** (owner, 2026-12-13); accepted (owner, 2026-12-12); reuse Activity's `Operation`, incremental; review the overlap with parked 34 | | `src/collage/editor.rs`, `src/settings.rs`, `src/window/activity/` |
| 81 | InfoBar action catalogue with named ids instead of constructor positions | Worth exploring | **parked** (owner, 2026-12-13); deferred until there is a practical need (owner, 2026-12-12); when scheduled: stable action identities, existing toolbar preferences and appearance preserved | | `src/infobar.rs` |
| 82 | Album appearance preferences beside `albums/` instead of in Settings | Speculative | parked indefinitely (owner, 2026-12-12): insufficient architectural benefit | | `src/settings.rs`, `src/albums/` |
| 83 | RAW compatibility: Nikon High Efficiency★ NEF (Z5 II) develops under Scene2 instead of falling back to the camera JPEG | Worth exploring | **parked** (owner, 2026-12-13); not started; found by RAW Stage 1.6 (12 owner portraits unusable for validation); outside Stage 1.6 scope | | `third-party/rawler/src/decoders/nef*`, `src/thumbnail/raw_source.rs` |
| 88 | Album edits go through one command (each call site repeats DB, viewer close, gallery remove, albums edited) | Worth exploring | **parked** (round fourteen, 2026-12-13), not started | | `src/window/photo_actions.rs`, `src/window/albums.rs`, `src/library_home/scrapbook*` |
| 89 | Photo capabilities learn the read-only network original (a third photo kind; the menu checks only the clicked photo, so Delete is offered for a mixed local/network selection; since 2026-12-19 the photos that cannot be trashed are named and the rest go) | Worth exploring | **parked** (round fourteen, 2026-12-13), not started; keep it to the capability table (overlaps parked 81) | | `src/window/photo_capabilities.rs`, `src/window/photo_actions.rs` (`show_photo_context_menu`) |
| 90 | Zoom slider input through `zoom_slider`: one pure request function and reset-click rule instead of two copies of the front-surface dispatch in `build()` | Worth exploring | **parked** (round fourteen, 2026-12-13), not started | | `src/window/zoom_slider.rs`, `src/window/zoom_slider_widgets.rs`, `src/window/build.rs` (value-changed, centre-click reset) |
| 91 | Properties inspector content leaves `photo_actions.rs` (move only, ~1,150 lines, plus a pure EXIF formatter) | Speculative | **parked** (round fourteen, 2026-12-13), not started | | `src/window/photo_actions.rs` → `src/window/properties_content.rs` |
| 92 | Contact sheet (owner feature request): a photographer's contact sheet of the selected photos (or the current folder/album when nothing is selected) as a grid over several pages, with a caption under each photo (filename, date, rating, shutter/aperture/ISO/focal length), a page header (title defaulting to the folder or album name, date) and "Page 1 of N"; cells reuse the collage border and gap. Built on Print's page machinery (paper, orientation, multi-page preview, rendering through `apply_recipe`), not the collage engine (one free-form canvas). PDF through GTK's "Print to File", no new dependency | Worth exploring | **saved for later** (owner, 2026-12-14), not started. Open decisions: (1) entry point: a "Contact Sheet…" Info bar button beside Print (proposed), a layout inside the Print dialog, or another menu; (2) output: Print/PDF only, or also save pages as JPEG/PNG through the collage export encoder; (3) the caption fields. About half a day to a day | | new `src/contact_sheet/`, `src/window/print.rs` (page setup, preview), `src/collage/tile_plan.rs` + `render.rs` (border and gap), `src/infobar.rs` |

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
- **Scrolling (2026-12-16):** Masonry under fast flicks (36 notches/s) ~95 fps with ~25 % missed frames, twice Grid's CSS validation; re-parenting recycled tiles ruled out. Next step in the [scroll report](benchmarks/scroll-fps-walk-2026-12-16/README.md).
- **Source availability (96/97):** the two startup gaps 97 found are fixed by 96.1/96.2 (checked 2026-12-16 on `main` @ `ecbb28c5`, debug build, Xvfb, FUSE drive, unreachable NFS share): (a) a drive mounted during startup comes online without a later mount event (mount watch now installed at the start of `build()`; mounted before start, right after the first folder read, and after the window was presented: all online in 0.1-0.4 s), now a step of `scripts/appimage-host-check.sh` ("startup mount: root comes online", not yet run on an AppImage); (b) shares are offline (Unknown) from startup and the dead share's probe reports it unreachable ~4 s after launch (`opening_waits_for_local_roots_but_never_assumes_a_share_online`, host check "probe: dead share offline at startup"). Checked 2026-12-16 on the AppImage of `7d5ef10f` (Xvfb, X11, stalled SMB 127.0.0.1:44500, dead NFS 192.0.2.1): `appimage-host-check.sh` PASS on X11 and Wayland (startup mount 0.54/0.44 s); closing through "Close PIC?" while both share probes were in flight exits in 0.05 s, no leftover process; a library switch 1.7 s after start, with library 1's probes in flight, drops their late answers (NFS 5 s, SMB 20 s: no refresh) and library 2 shows its local root online, missing root and share offline. Observed, not a bug in a real library: after that switch PIC opened Library Home, whose Recently Added card never creates a missing thumbnail (it re-reads the cache, 28 misses in 25 s) where the grid does; the seeded test library had no thumbnails. Still not verified: live NFS/SMB recovery (no reachable share; Samba not installed, kernel NFS needs root). Per-file `cached_file_available` in thumbnail requests and the folder statistics dialog still run on the GTK thread.
- **Packaging (93-95):** compressed AppImage/Flatpak sizes after the icon and AppImage cuts, and an installed-tree comparison in isolated installs, not measured (needs a packaging run).
- **Settings 2.0 (48):** Settings reopen memory is flat. Undecided: whether Library Manager and Settings window preferences should be app-wide instead of per library.
- **Activity (55-61):** library switching during a running scan has no automated test of the scan timer (checked by hand by the owner 2026-12-09); SMB/NFS/offline folder actions are unit-tested only. The scan view still emits `ShowProgress`, `StatusVisible` and `HideProgressAfter`, which the Activity button ignores.
- **Albums (2026-12-13):** the album card menu has no Delete Album (Delete Albums… in the header covers it; the sidebar row menu has one).

## Marketing videos

When the owner asks for a marketing or promo video, read [`marketing/video/VIDEO-GUIDE.md`](../../marketing/video/VIDEO-GUIDE.md) first and keep its style (made so far: walkthrough, themes and immersive mode, 2026-12-18). Film only on the private Xvfb display with the `marketing/video/capture/` scripts, never on the owner's desktop. Finished MP4s and heavy assets go in `/home/peet/PIC-marketing/` (not in git). When the video is done, commit the project sources and any guide updates under `marketing/video/<name>/` and push them to `main` (`[skip ci]`), without asking again.

## Website (live; 2026-12-18)

Live at **https://froggy744.github.io/PIC/** (GitHub Pages, public repo `froggy744/froggy744.github.io`, deploy from branch `main` /root; GitHub's Pages job runs in that repo only, never in PIC). The root and `/pic` forward to `/PIC/`.
Layout **B "Playground"** chosen from a 3-variant prototype: headline "Rediscover your photography." (as in the v1.0.7 release), theme switcher cycling 33 theme screenshots, feature tabs, 3 videos, download buttons.
Local clone `/home/peet/pic-site/`: the page is `PIC/index.html` + `PIC/assets/` (~15 MB; videos are 1280px re-encodes of the `/home/peet/PIC-marketing/` MP4s). The local-only branch `prototype` keeps all 3 variants (A Cinema, B, C Download first).
Per release: bump the `RELEASE` object (tag + 5 file names) in the page script, commit, push. No `[skip ci]` in that repo: it would skip the Pages deploy.

## Export photo metadata to CSV (candidates 98 + 99, owner request 2026-12-19)

Implemented on `main` (2026-12-19). "Export metadata…" in both library menus (Settings › Libraries).
- **98 Metadata export:** `src/db/metadata_csv.rs`, read-only, any present and readable library, trash left out, 22 columns, unknown values blank (rating 0 is written). Catalogues from older versions leave missing columns blank.
- **99 CSV file:** `src/csv_file.rs`, also used by the Operation Report; its output is unchanged.
- **Limits:** GPS is yes/no only (no coordinates in the catalogue); a photo without an EXIF date shows its file date.
- **Same review, not started:** 101 one table for the Library Manager's commands. (100 is in Round seventeen.)

## Round seventeen (owner asked, 2026-12-19): 79, 100 and the print slice of 80 merged

Review at `main` @ `6980ffee`.
- **79, Scan job:** merged 2026-12-19 (`46856128`), archived. Open: a real NAS import paused by a local import is not verified (no reachable share; covered with a fake source).
- **80, print slice:** merged 2026-12-19 (`96f6e3b1`), archived. The rest of 80 stays parked.
- **100, Background job:** merged 2026-12-19 (`8f752848`), archived.
- **80, print slice:** `render_and_print` drops failed renders (`.ok()`, then `flatten()`); if all fail, only stderr says so.
- **100:** eleven worker loops in Settings and the Operation Report. All three in `operation_report.rs` keep polling while the window is open if their worker dies.

Small fixes, merged 2026-12-19 (`0d48859f`): `recount_library` moved into `photo_change_widgets.rs`, so `check-presentation-owners.sh` has no hit; `trash_photos` no longer stops at the first photo that cannot be moved (a network photo, say): the rest go and the dialog names the ones left. Test: `trashing_photos_updates_library_counts`.

## Known check failures (pre-existing, do not chase)

- Display tests `closing_the_viewer_clears_a_half_typed_search` and `closing_the_editor_returns_a_library_photo_to_the_viewer` (`immersive_tests.rs`) fail on `main` @ `f81293b0` (checked 2026-12-13): activating a grid tile does not open the viewer in the test window ("the viewer opened", lines 1407 and 1346). Not investigated.
- Runtime noise, not bugs: transient `canvas=0x0` during collage init; obsolete lightbox decodes cancelled during fast scroll; RADV "not conformant" Vulkan warning on Fedora/AMD; build warnings from deprecated GTK APIs.
- Display tests `standard_index_controls_preserve_size_and_sort_after_refresh` and `metadata_panel_theme_layout_and_close_reopen` fail on `main` since before Smart Albums.
- `PIC_GUI_SUITE=browse-navigation scripts/test-gui.sh`: 5 of 16 checks FAIL (run 2026-12-10): Browse folder Home/End and Ctrl+Up/Down, Page Up/Down across folders, Photo Wall and Masonry folder Page Up/Down, Grid folder view switch (`saved=missing`). The owner checked this browsing by hand on 2026-12-10 and it works; closed, do not chase.
- Display test `normal_window_shrinks_like_immersive_by_folding_header_tools` fails on `main` @ `340f7c09` (checked 2026-12-10): the window shrinks to 360 px but no header tool moves into the More menu (line 878).
- Display tests `context_menu_renders_and_applies_the_next_background_action` (`albums_view.rs`), `progressive_folder_append_keeps_existing_photo_rows`, `dietpi_uri_alias_scrolls_to_nested_photo_through_folder_relationships` (`grid.rs`) and `photo_wall_view_toggle_keeps_selection_and_grid_scroll_context` (`photo_wall_tests.rs`) fail on `v1.08` @ `a2e5bab6` (checked 2026-12-20).
- Display test `print_dialog_options_drive_the_extras_and_preview` fails on `main` @ `cded0632`: "Page Size row missing" (the dialog has no row of that title).
