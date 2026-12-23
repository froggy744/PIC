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

## State (2026-12-22)

- **v1.0.8 released 2026-12-20** (tag on `61e52df2`). `main` carries the development version 1.0.8.1 (`1.0.8+1` in Cargo), so test packages install over 1.0.8 and 1.0.9 installs over them.
- **v1.0.9: prepared, not released.** Draft notes [`v1.0.9.md`](../releases/v1.0.9.md) and `screenshots/v1.09/` are on `main` (`be8b9fc1`). The owner plans the release for the week of 2026-12-28: no version change, tag, packages or GitHub release before the owner asks. The notes cover `main` up to Dehaze (2026-12-22). Add anything merged later to them, and the "New in v1.0.9" line to the README, first.
- **GitHub issues (2026-12-22):** #309 to #316 are closed; #313 (slider colours) by decision, the sliders keep their thin strokes, no code change. Open: #240 (video and plugins, a request for later).
- **On `main` for the release after v1.0.8** (write-ups in [`STATUS-completed.md`](STATUS-completed.md) under "On `main` after v1.0.8"):
  - Update notice at the bell (2026-12-20).
  - New RAW Auto with **Auto strength** (`3791bece`; owner tried it: good).
  - Original view and side by side in Edit, Compare zoom fix, offline photo fix (`f2528769`..`b99527b8`).
  - Loading dots and the calmer Compare bar (`c37ffcdd`..`6501eadb`).
  - Photostrip in the viewer, Compare and Edit, with the filter panel fixes (#312, #314, #315; `674198a3`..`441c58b1`); it slides and glides since `502e4dcb` (owner tried it).
  - Keyboard shortcuts (#316; `27466042`).
  - Navigator stays at the bottom right (`c4770545`), always solid, with no tooltip over it.
  - Full and compact sidebar trade places in one smooth movement (`db25292d`; owner tried it: smooth).
  - Search field: sidebar buttons no longer hand it the keyboard (`8a3e6277`; owner: fixed), it rests in Edit and Collage, and one Escape leaves it (`ab2fd393`).
  - Window buttons on the left stand still during the sidebar switch (`66ce41e1`), and the compact titles fold away when dragged narrow (`d6fe936f`).
  - Edit Tools round: new sections, Histogram with clipping, Colour Mixer, Colour Noise Reduction, Texture and Dehaze (`ad7e1e7e`, `ca47247c` onwards; in the v1.0.9 notes; write-up in `STATUS-completed.md`). Its commits say candidates 98 to 101, numbers other work already had: refer to it by name.
  - **Find Similar Photos** in the photo menu (`similar.rs`) and the **Duplicates** filter (`duplicate_files.rs`), 2026-12-23; in the v1.0.9 notes.
- **Phase (owner, 2026-12-09): release stability.** Confirmed problems only; keep all architecture decisions; no speculative abstractions, unneeded refactoring or UI redesign. Start a review round or a candidate only when the owner asks for it by number.
- **Freeze (owner, 2026-12-13):** RAW engine and performance work, except confirmed bugs, image-quality defects, significant user-facing regressions and what the owner asks for. Lifted once for the new RAW Auto; back in force since its merge.

## Parked candidates

None is started unless its row says so; each waits for the owner to ask for it by number. Write-ups, where there is one, are in [`STATUS-completed.md`](STATUS-completed.md) under the same number; for 63-66, 69-72, 79-83 and 88-91 the row is the record.

| # | Candidate | Strength | State | Owning modules |
|---|---|---|---|---|
| 30 | Lightbox zoom shows the NEF sensor develop | Worth exploring | saved for later (2026-11-27) | `src/thumbnail/viewer.rs` (`decode_local_raw_for_viewer`, `viewer_nef_source_cache_lookup`), `src/lightbox/render.rs` (`viewer_zoom_decode_target`) |
| 34 | Export run returns a typed outcome | Strong | parked 2026-11-28 (Friday's render pipeline export work covers most of it) | `src/window/build.rs` (single-photo export), `src/edit/export_batch.rs` |
| 35 | Layer placement shared by Text and Overlays (after 32) | Worth exploring | parked 2026-11-28 | `src/edit/overlays_ui.rs`, `text_ui.rs`, `model.rs` |
| 36 | RAW decode plan for the viewer (with 30) | Worth exploring | parked 2026-11-28 | `src/thumbnail/viewer.rs`, `src/lightbox/render.rs` |
| 37 | Photo file operations return a Photo change | Worth exploring | small fix merged (fast-forward of `fix/remove-from-library-photo-change`, `e03f5c50`); the operations module parked | `src/window/photo_actions.rs`, `src/window/availability.rs` |
| 41 | Opening Compare as one request | Worth exploring | not now, 2026-12-05 | `src/window/build.rs` (`open_compare`), `src/window/compare_widgets.rs` |
| 42 | Compare takes the Photo change | Speculative | not now, 2026-12-05 | `src/window/photo_change_widgets.rs`, `src/window/compare_widgets.rs` |
| 43 | Compare panes on `ViewerPane` | Speculative | not now, 2026-12-05; goes against the Stage 3-6 "embedded Lightbox" decision | `src/lightbox/impl.rs`, `src/lightbox/pane.rs` |
| 47 | Remove the 8-bit compatibility adapter: float tone in `apply_recipe`, RGBA16F in LiveGPU | Worth exploring | steps 1–2 merged 2026-12-07 with 44; step 3 parked by the owner | `src/edit/render.rs`, `src/edit/tone.rs`, `src/edit/live_gpu.rs` |
| 51 | CSS layers: shared providers above the themes set geometry only; themes own surfaces and colours | Speculative | small version: quick filters 2026-12-08 and thumbnail marks 2026-12-11 (named colours below the themes), owner asked; full 51 parked | `src/css/mod.rs`, `src/css/components/quick_filters.css`, `src/css/components/thumbnail_status_colours.css`, `themes/*/theme.css`, `docs/THEMES.md` |
| 54 | Theme bar heights through one bar contract | Speculative | deferred (owner, 2026-12-08) | `themes/*/theme.css` |
| 63 | One named ladder for every CSS provider priority | Worth exploring | parked 2026-12-13 (overlaps parked 51) | `src/css/mod.rs`, `src/window/theme.rs`, `src/library_home.rs`, `src/albums/view.rs` |
| 64 | Theme families: one shared stylesheet, a palette per theme (Christmas, template clones) | Worth exploring | parked 2026-12-13 | `themes/christmas-*`, template-clone themes |
| 65 | One "theme applied" event for code that bakes theme colours | Worth exploring | parked 2026-12-13 | `src/window/theme.rs`, `src/albums/coverflow.rs`, `src/library_home.rs`, `src/edit/draw_ui.rs`, `src/settings.rs` |
| 66 | A neutral base instead of iDark under every theme | Speculative | parked 2026-12-13 (owner: iDark stays the base for now) | `themes/iDark`, `src/window/theme.rs` |
| 68 | LiveGPU frame plan: which passes run and which results are reused, decided without GL (clarity and effect luminance re-blur on every pan) | Strong | parked by the owner (2026-12-11) after a live benchmark (#302): clarity costs ~1.1 ms GPU per pan frame. Reopen conditions in the write-up; benchmark in [`benchmarks/candidate-68-editor-pan-clarity/`](benchmarks/candidate-68-editor-pan-clarity/README.md) | `src/edit/live_gpu.rs` (render closure, `GlObjects`, pass helpers) |
| 69 | The LiveGPU canvas takes one "show this" request: setup order, renderer choice and fallback reason inside the canvas (reopens 7) | Strong | parked 2026-12-13 | `src/edit/live_gpu.rs`, `src/edit/editor.rs`, `src/edit/overlays_ui.rs` |
| 70 | Header homes: where each header and its title buttons live per mode (#297) | Strong | parked 2026-12-13 | `src/window/layout.rs` (`place_window_controls`), `src/window/immersive.rs`, `src/window/sidebar_presentation.rs` |
| 71 | Library Home page state: Home, Setup, Help from one reducer | Worth exploring | parked 2026-12-13 | `src/library_home.rs` |
| 72 | Sidebar section open state in one value (Shared joins `SectionsOpen`) | Speculative | parked 2026-12-13 | `src/sidebar.rs`, `src/window/layout.rs` |
| 80 | Collage export and Settings stats run through Activity's `Operation` (print done, 2026-12-19) | Worth exploring | parked 2026-12-13; accepted (owner, 2026-12-12); reuse Activity's `Operation`, incremental; review the overlap with parked 34 | `src/collage/editor.rs`, `src/settings.rs`, `src/window/activity/` |
| 81 | InfoBar action catalogue with named ids instead of constructor positions | Worth exploring | parked 2026-12-13; deferred until there is a practical need (owner, 2026-12-12); when scheduled: stable action identities, existing toolbar preferences and appearance preserved | `src/infobar.rs` |
| 82 | Album appearance preferences beside `albums/` instead of in Settings | Speculative | parked indefinitely (owner, 2026-12-12): insufficient architectural benefit | `src/settings.rs`, `src/albums/` |
| 83 | RAW compatibility: Nikon High Efficiency★ NEF (Z5 II) develops under Scene2 instead of falling back to the camera JPEG | Worth exploring | parked 2026-12-13; found by RAW Stage 1.6 (12 owner portraits unusable for validation); outside Stage 1.6 scope | `third-party/rawler/src/decoders/nef*`, `src/thumbnail/raw_source.rs` |
| 88 | Album edits go through one command (each call site repeats DB, viewer close, gallery remove, albums edited) | Worth exploring | parked 2026-12-13 | `src/window/photo_actions.rs`, `src/window/albums.rs`, `src/library_home/scrapbook*` |
| 89 | Photo capabilities learn the read-only network original (a third photo kind; the menu checks only the clicked photo, so Delete is offered for a mixed local/network selection; since 2026-12-19 the photos that cannot be trashed are named and the rest go) | Worth exploring | parked 2026-12-13; keep it to the capability table (overlaps parked 81) | `src/photo_capabilities.rs`, `src/window/photo_actions.rs` (`show_photo_context_menu`) |
| 90 | Zoom slider input through `zoom_slider`: one pure request function and reset-click rule instead of two copies of the front-surface dispatch in `build()` | Worth exploring | parked 2026-12-13 | `src/window/zoom_slider.rs`, `src/window/zoom_slider_widgets.rs`, `src/window/build.rs` (value-changed, centre-click reset) |
| 91 | Properties inspector content leaves `photo_actions.rs` (move only, ~1,150 lines, plus a pure EXIF formatter) | Speculative | parked 2026-12-13 | `src/window/photo_actions.rs` → `src/window/properties_content.rs` |
| 92 | Contact sheet (owner feature request): captioned grid of photos over several pages, built on Print | Worth exploring | saved for later 2026-12-14; three open decisions in the write-up | new `src/contact_sheet/`, `src/window/print.rs` (page setup, preview), `src/collage/tile_plan.rs` + `render.rs` (border and gap), `src/infobar.rs` |

## Open follow-ups (not release blockers)

- **My Presets (2026-12-23; owner tried it: worked):** save, apply, rename, update and delete styles in Edit > Filters; Apply Preset in the photo menu. Not included: sharing as files, Lightroom presets, strength of a whole preset.
- **RAW Noise Reduction (2026-12-23; owner tried it: very good):** new Detail slider for Scene2 RAWs (`develop/denoise.rs`); 0.40 is the strength the owner tuned. A cleaned and a plain frame are kept together up to 640 MiB (`cache::PAIR_BYTES`); larger photos demosaic again when the slider moves.
- **Edited RAW thumbnails (2026-12-23, on `main`; owner tried it: works):** the photostrip, Home, album covers, Coverflow, collage placeholders and the screensaver put a Scene2 edit's RAW stage on the camera JPEG (blown out). They now ask `thumbnail::edited_source`, as the gallery does; `photostrip::thumbnails_landed` reloads the strips. Home keeps the stored thumbnail (at most 640 px) for these photos instead of a sharp preview.
- **Updates (#309):** closed by the owner (2026-12-22). The notice was seen in the AppImage and the `.rpm`; AppManager, Flatpak, `.deb` and Arch were not tried separately. Test packages of an unreleased version must not use the coming release's number: `1.0.8-alpha` was packaged as `1.0.8-1`, so the real 1.0.8 did not count as newer.
- **Original view and side by side (2026-12-21):** a click on Original while a large RAW is still loading does nothing.
- **RAW Auto:** only fix reported problems. Drag smoothness, a 50-photo batch and night photos checked by the owner (2026-12-22): good. Known: some indoor faces slightly too bright, noise in lifted very dark photos. Later, on request: richer skin, brighter greens. Details in [`RAW-AUTO.md`](../../scripts/raw-fixtures/RAW-AUTO.md).
- **RAW (#282), open limitations** (debug build, 24 MP Z 5 NEF unless noted):
  - *Edited RAW at first Fit* develops (~0.8-1.1 s; 728 ms for a D800) where an unedited one shows the camera JPEG (~20 ms).
  - *Print* is still slow for large batches (53 NEFs ~37 s): the Scene2 "half" develop still demosaics the full sensor (`develop_sensor` ~970 ms). Open: a true half-size Scene2 develop (2×2 Bayer binning), or printing unedited RAWs from the camera JPEG (owner declined for now).
  - *Editor memory:* ~740 MiB RSS while open, up to ~1.1 GiB during slider drags, returned on close. Unexplained 4.5-9 MiB kept per editor session (possibly a GL context per filter tile).
  - *Parked photographic investigations* (owner, 2026-12-12; start only on request):
    - **Automatic exposure placement:** the 2.70× anchor cap (hit by 12 of 13 Stage 1.6 validation files), the p50/p85 luminance targets and composition sensitivity. Scene2's midtone error against camera JPEGs changes sign by scene, so a global tone change cannot fix it.
    - **Highlight treatment:** natural whites, colour and highlight separation without revealing sensor-clipping artifacts (the Nikon clipped-blue residual that Scene2's white blend hides; Stage 1.5/1.6).
    - Related open question, not tone: the Canon EOS 6D fixture's frame-wide magenta comes from its as-shot WB levels (Stage 1.6).
- **Scrolling (2026-12-16):** Masonry under fast flicks (36 notches/s) ~95 fps with ~25 % missed frames, twice Grid's CSS validation; re-parenting recycled tiles ruled out. Next step in the [scroll report](benchmarks/scroll-fps-walk-2026-12-16/README.md).
- **Source availability (96/97):** live recovery of a share checked by the owner (2026-12-22): photos come back. Per-file `cached_file_available` in thumbnail requests and the folder statistics dialog still run on the GTK thread.
- **Proposed, not started:** 101, one table for the Library Manager's commands; one rule for where a gallery destination lands, and one scroll rule for the folder tree (both from #310).
- **Packaging (93-95):** compressed AppImage/Flatpak sizes after the icon and AppImage cuts, and an installed-tree comparison in isolated installs, not measured (needs a packaging run).
- **Activity (55-61):** library switching during a running scan has no automated test of the scan timer (checked by hand by the owner 2026-12-09); SMB/NFS/offline folder actions are unit-tested only. The scan view still emits `ShowProgress`, `StatusVisible` and `HideProgressAfter`, which the Activity button ignores.

## Marketing videos

When the owner asks for a marketing or promo video, read [`marketing/video/VIDEO-GUIDE.md`](../../marketing/video/VIDEO-GUIDE.md) first and keep its style (made so far: walkthrough, themes and immersive mode, 2026-12-18). Film only on the private Xvfb display with the `marketing/video/capture/` scripts, never on the owner's desktop. Finished MP4s and heavy assets go in `/home/peet/PIC-marketing/` (not in git). When the video is done, commit the project sources and any guide updates under `marketing/video/<name>/` and push them to `main` (`[skip ci]`), without asking again.

## Website (live; 2026-12-18)

Live at **https://froggy744.github.io/PIC/** (GitHub Pages, public repo `froggy744/froggy744.github.io`, deploy from branch `main` /root; GitHub's Pages job runs in that repo only, never in PIC). The root and `/pic` forward to `/PIC/`.
Layout **B "Playground"** chosen from a 3-variant prototype: headline "Rediscover your photography." (as in the v1.0.7 release), theme switcher cycling 33 theme screenshots, feature tabs, 3 videos, download buttons.
Local clone `/home/peet/pic-site/`: the page is `PIC/index.html` + `PIC/assets/` (~15 MB; videos are 1280px re-encodes of the `/home/peet/PIC-marketing/` MP4s). The local-only branch `prototype` keeps all 3 variants (A Cinema, B, C Download first).
Per release: bump the `RELEASE` object (tag + 5 file names) in the page script, commit, push. No `[skip ci]` in that repo: it would skip the Pages deploy.

## Known check failures (pre-existing, do not chase)

Display tests that fail on `main`:

| Test | Where | Last checked | Failure |
|---|---|---|---|
| `metadata_panel_navigation_auto_closes_and_allows_manual_reopen` | `metadata_panel.rs` | 2026-12-22, `25f0d949` | expects the filter panel on the Library home, which hides it since `05d8a16d` |
| `compact_toolbar_keeps_actions_usable_and_restores_wide_layout` | `infobar_responsive_tests.rs` | 2026-12-22, `25f0d949` + photostrip button (not in the bar this test builds) | which buttons sit in the bar at one width differs from the expected count |
| `leaving_immersive_shows_the_metadata_panel_only_when_toggled` | `immersive_tests.rs` | 2026-12-22, `25f0d949` | the Filters toggle does not open the panel in the test window |
| `outside_photo_opens_in_the_viewer_and_saves_an_edited_copy` | `open_files.rs` | 2026-12-22, `441c58b1` | "the viewer did not open" |
| `normal_window_shrinks_like_immersive_by_folding_header_tools` | | 2026-12-10, `340f7c09` | the window shrinks to 360 px but no header tool moves into the More menu |
| `context_menu_renders_and_applies_the_next_background_action` | `albums_view.rs` | 2026-12-20, `a2e5bab6` | |
| `progressive_folder_append_keeps_existing_photo_rows`, `dietpi_uri_alias_scrolls_to_nested_photo_through_folder_relationships` | `grid.rs` | 2026-12-20, `a2e5bab6` | |
| `photo_wall_view_toggle_keeps_selection_and_grid_scroll_context` | `photo_wall_tests.rs` | 2026-12-20, `a2e5bab6` | |
| `print_dialog_options_drive_the_extras_and_preview` | | `cded0632` | "Page Size row missing": the dialog has no row of that title |
| `full_window_can_resize_narrow_and_restore_sidebar` | `responsive_tests.rs` | 2026-12-22, `6bda4c73` | varies per run: the window stops at about 1060 or 1208 px when 960 is asked for, or at about 835 px for 600 |
| `windowed_sidebar_slides_for_pin_hover_peek_and_breakpoint` | `immersive_tests.rs` | 2026-12-22, `6bda4c73` | "narrow hides the drawer": the last part asks for a 960 px window; the slides before it pass |
| `standard_index_controls_preserve_size_and_sort_after_refresh`, `metadata_panel_theme_layout_and_close_reopen` | | before Smart Albums | |

Other checks:

- `PIC_GUI_SUITE=browse-navigation scripts/test-gui.sh`: 5 of 16 checks fail (2026-12-10): Browse folder Home/End and Ctrl+Up/Down, Page Up/Down across folders, Photo Wall and Masonry folder Page Up/Down, Grid folder view switch (`saved=missing`). The owner checked this browsing by hand and it works; closed.
- `cargo fmt --all -- --check` reports differences in 17 older files (2026-12-22). Keep new code formatted; do not reformat those files in passing.
- Runtime noise, not bugs: transient `canvas=0x0` during collage init; obsolete lightbox decodes cancelled during fast scroll; RADV "not conformant" Vulkan warning on Fedora/AMD; build warnings from deprecated GTK APIs; `grep: libpcre2-8.so.0: no version information available` when the AppImage is started from a terminal.
