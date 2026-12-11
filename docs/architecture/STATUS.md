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

## State (2026-12-11)

Round twelve (Collage, 73-77) is in progress on `refactor/collage-architecture` (local only). `main` is the only branch on GitHub.

- **Round eleven (owner asked):** candidate 67 (Library settings) merged and owner-checked live 2026-12-11. Candidate 68 measured and parked 2026-12-11 (clarity adds ~1.1 ms GPU per pan frame at 100%, no dropped frames; see Parked). Candidates 69-72 wait for an explicit request.
- **Round ten, appearance themes (owner asked):** Stage 0 and candidate 62 merged and owner-checked live (theme switching, picker order, Terminal's screensaver style). Candidates 63-66 wait for an explicit request.
- **Fixed and owner-checked 2026-12-11:** bug #301 (GPU editor canvas after fast theme switches) and the startup Photo Wall columns (restart came back short of the saved scroll); write-ups in [`STATUS-completed.md`](STATUS-completed.md) ("Fixed 2026-12-11").
- **Round nine** (Activity and notifications, 55-61): closed, all merged 2026-12-09.
- Write-ups of everything merged are in [`STATUS-completed.md`](STATUS-completed.md) ("Fixed 2026-12-11", "Round eleven", "Round ten", "Merged 2026-12-11", ...).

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

## Round twelve (2026-12-11): Collage (owner asked: "optimize collage - smartCollage and more", then "all")

Review: `mattpocock-skills:improve-codebase-architecture` on `src/collage/` (report in the session, not in the repo). Order 73 → 74 → 76 → 75 → 77 (75 and 77 build on 73's arrangement). Owner's terms (grilling, 2026-12-11): one branch `refactor/collage-architecture`, no push or merge without approval; Smart AI speed-ups keep the same layout for the same seed (pinned by a seed test), no search changes that alter results; where preview and export differ, export is the reference (rotation difference shown to the owner before changing it); Custom W/H keeps the arrangement while typing and solves once 400 ms after the last change; a resumed collage opens at once and thumbnails fill in, a fresh Smart collage shows "Arranging…" while weights are computed off the GTK thread; no Collage undo (75 only makes it possible); old drafts and `collage_projects` rows keep loading, the new format is written, no row migration. Agent's choice: an old draft without an arrangement gets one rebuilt from its saved rectangles (guillotine cuts), a full solve only if that fails.

**73 done on the branch (owner check pending):** new `src/collage/arrangement.rs` (**Collage arrangement**) replaces the count-checked `cached_layout`. Grid, Mosaic/Fill, Mosaic/Fit and Smart AI all produce one; Spacing re-places it, a dragged swap exchanges two photos in it (rotation now stays with its photo), and `restore` (the plain-value half of `apply_draft`) rebuilds it from the saved rectangles. A draft that lost a photo has none, and Spacing then runs the layout's own full solve (Mosaic/Fit stays neutral about the hero photo). Smart AI's 40 candidates run in parallel (rayon, lowest index wins ties); the leaf/branch index lists are built once per candidate. Measured once in the dev profile on 12 threads, full solve: 12 photos 13.0 → 3.1 ms, 24 photos 35.9 → 5.6 ms, 60 photos 167.3 → 26.9 ms. Mosaic/Fill now keeps its split choices while Spacing changes, instead of re-searching on every tick. Tests: seed pin `the_same_seed_gives_the_same_layout_in_every_layout_kind` (unchanged output, FNV of the exact bits), and red → green `a_dragged_swap_survives_a_spacing_change_in_every_layout`, `a_restored_draft_keeps_its_arrangement_when_spacing_changes`, `spacing_without_an_arrangement_solves_the_layout_the_user_chose`; all 47 `collage::` tests pass.

**74 done on the branch:** new `src/collage/tile_plan.rs` (**Collage tile plan**: visible rect, fit, corner radius, outline width, quarter turns, `content_rect`, `border_band`, one `PIC_COLLAGE_TRACE` gate). The export (`render.rs`) and the preview (`update_geometry`, `draw_collage_border`) both draw it. Fixed differences: the preview outline now fills the export's band (edge to an inner rounded rect one stroke in) instead of a centred stroke with a different curve (red → green `the_preview_border_is_the_exported_border`, Cairo image surface against the export's pixels); the preview takes its stroke from the plan, not the canvas widget; with Fit and round corners the preview photo is sized to its fitted rect and rounded itself, as the export does. **Rotation (owner gave the agent the call, 2026-12-11):** Rotate turns the photo inside its own tile in both preview and export (re-fitted in Fit, re-cropped in Fill); nothing spills over neighbours; the turn survives a full solve and layouts use the turned shape (`CollageItem::shown_aspect`, test `photos_turned_in_their_tiles_count_with_their_turned_shape`). Kept: preview corner radius in 0.5 % CSS steps (under 1 px from the export on preview-sized tiles).

**76 done on the branch, scope cut by measurement:** visual weight costs ~0.6 ms per photo (30 real 320 px thumbnails in 18.7 ms, dev profile), so it stays synchronous and the "Arranging…" state was not built; `visual_interest_of(path)` takes plain values for later use. What was slow and is fixed: a resumed collage was solved by `CollageProject::new` and every photo read twice before `apply_draft` replaced both (now `CollageProject::from_draft`, no solve); every layout, canvas, Fit or Reset change tore down and rebuilt all tile widgets and reloaded each picture (now `refresh_preview` keeps the tiles when the photos and their order are unchanged and only moves them; `rebuild_preview` is for added, removed, reordered or edited photos); a tile with a cached sharp texture no longer loads the 320 px thumbnail first. A draft that lost a photo is solved afresh on open instead of showing a hole (red → green `a_draft_that_lost_a_photo_opens_without_a_hole`).

**75 done on the branch (owner widened it to "pro level", 2026-12-11, so Undo is in):** new pure `src/collage/commands.rs` (**Collage commands**): `CollageCommand` (layout, Fit, orientation, aspect, custom ratio and its settle, background, corners, spacing, outline, outline width, swap, rotate, remove, shuffle, reset) changes the project once and returns one `Effect` (none, background, geometry, tiles); `CollageHistory` is Undo/Redo over whole-project snapshots, a slider drag (one kind within 1 s) being one step, at most 100 steps; `drop_target` is the one drag hit-test. The GTK adapter sends every control and tile gesture as a command; one `after_change` re-syncs every control from the project with their handlers muted (`syncing`), so Reset is one solve, not a cascade, and Undo shows the restored settings. Custom W/H keeps the arrangement while typed and solves once 400 ms after the last change. Undo/Redo buttons in the header; Ctrl+Z, Ctrl+Shift+Z and Ctrl+Y over the collage through `key_dispatch` (`CollageUndo`/`CollageRedo`, slot filled in `build.rs`; a focused ratio field keeps its own). Undo snapshots follow photo edits made in the editor. The dragged tile now follows the pointer above the others and snaps back when dropped on no photo. Reset also clears tile rotations. Tests: 6 in `collage::commands`, `collage_undo_and_redo_keys`. Owner guard: 15 pre-existing reports, none from this branch.

**77 done on the branch, narrowed by the agent:** one JSON writer (`CollageDraft::to_json`, used by the settings-key draft and the saved collage alike; the editor's copy with a different fallback is gone), and restore validates every setting into its control's range (spacing, corner radius, round-corner flag, custom ratio; border width was the only one before; red → green `a_damaged_draft_restores_inside_the_controls_ranges`). Not done, on purpose: a shared `CollageSettings` struct (it would rewrite every `project.<setting>` access for no change a user sees), storing the arrangement in the draft (73's rebuild from rectangles already restores it, tested), and one `saved_photo_id` owner (the draft, the editor cell and `db::history`'s patch serve the save-then-close race the history code documents; they agree).

**Round twelve follow-ups on the branch (agent, owner's "pro level" brief):** the preview's sharp 1024 px decodes run on a 3-thread pool and skip jobs a newer preview made stale (before: one thread per tile, so 30 RAWs developed at once); collage export renders tiles on 3 plain threads (each develop still uses the global rayon pool; a rayon `install` pool was tried and was slower, 7.6 s) and composites in stacking order. Measured once each, warm file cache, dev profile, 16 photos (12 JPEG, 4 RAW) at 4000 px: 5.6 s → 4.0 s, peak RSS unchanged (~3.9 GB), output pixel-identical to the sequential export. Export dialog: the last format, quality and size come back (setting `collage-export-choice`, per library), a Print (6000 px) size, the progress window shows "Rendering photo n of N" with a bar (`render::export` counts finished photos), and the result offers Show in Folder (`platform::reveal_file`). Aspect ratio (owner request 2026-12-11): paper presets A5, A4, A3, US Letter, US Legal, US Tabloid (Portrait/Landscape turns them), listed from one table `AspectRatio::CHOICES`; a paper canvas exports at its sheet size at 300 DPI by default (A4 3508 px, A3 4961 px, Letter 3300 px, ...). Test `paper_sizes_have_their_sheet_shape_and_print_size`.

| # | Candidate | Strength | State | Branch | Owning modules |
|---|---|---|---|---|---|
| 73 | Collage composition: the arrangement (split tree) is the stored state for every layout; Spacing, swap and restore act on it (fixes swap reverted by Spacing, resumed arrangement replaced, Mosaic/Fit fallback weighting) | Strong | done on the branch, owner check pending | `refactor/collage-architecture` | `src/collage/smart_mosaic.rs`, `src/collage/layout.rs`, `src/collage/model.rs` |
| 74 | Collage tile plan: one pure per-tile plan drawn by the GTK preview and the export | Strong | done on the branch, owner check pending | `refactor/collage-architecture` | `src/collage/editor.rs`, `src/collage/render.rs`, `src/collage/model.rs` |
| 75 | Collage commands: one transition and one effect per user action (Reset one solve, Custom W/H debounce, one hit-test) | Worth exploring | done on the branch, owner check pending | `refactor/collage-architecture` | `src/collage/editor.rs` |
| 76 | Collage photo source: aspect and visual weight as plain values, computed once off the GTK thread | Worth exploring | done on the branch (scope cut after measuring, see below) | `refactor/collage-architecture` | `src/collage/model.rs`, `src/collage/editor.rs` |
| 77 | One collage settings value; the draft is settings + arrangement, one serialiser, one `saved_photo_id` owner | Speculative | done on the branch, narrowed (see below) | `refactor/collage-architecture` | `src/collage/model.rs`, `src/collage/mod.rs`, `src/collage/editor.rs`, `src/db/history.rs` |

## Round eleven (2026-12-11): recently changed code

Review: `mattpocock-skills:improve-codebase-architecture` on the files changed most in the last month (report in the session, not in the repo). Owner's terms for 67: startup and the library switch only; the Settings thumbnail handler, the theme engine (corner style) and `SessionState` stay outside; startup's behaviour wins where the switch drifted; each drift gets a red/green test; feature branch, no push or merge without approval.

| # | Candidate | Strength | State | Branch | Owning modules |
|---|---|---|---|---|---|
| 67 | Library settings: apply a library's saved settings once, at startup and on a switch | Strong | merged 2026-12-11 (fast-forward of `refactor/library-settings` to `d480c058`, branch deleted) | | `src/window/library_settings.rs`, `src/window/build.rs` (startup, switch), `src/grid/virtualization.rs` (`adopt_default_zoom`) |
| 69 | The LiveGPU canvas takes one "show this" request: setup order, renderer choice and fallback reason inside the canvas (reopens 7) | Strong | not started | | `src/edit/live_gpu.rs`, `src/edit/editor.rs`, `src/edit/overlays_ui.rs` |
| 70 | Header homes: where each header and its title buttons live per mode (#297) | Strong | not started | | `src/window/layout.rs` (`place_window_controls`), `src/window/immersive.rs`, `src/window/sidebar_presentation.rs` |
| 71 | Library Home page state: Home, Setup, Help from one reducer | Worth exploring | not started | | `src/library_home.rs` |
| 72 | Sidebar section open state in one value (Shared joins `SectionsOpen`) | Speculative | not started | | `src/sidebar.rs`, `src/window/layout.rs` |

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
- **Settings 2.0 (48):** Settings reopen memory is flat. Undecided: whether Library Manager and Settings window preferences should be app-wide instead of per library.
- **Activity (55-61):** library switching during a running scan has no automated test of the scan timer (checked by hand by the owner 2026-12-09); SMB/NFS/offline folder actions are unit-tested only. The scan view still emits `ShowProgress`, `StatusVisible` and `HideProgressAfter`, which the Activity button ignores.

## Known check failures (pre-existing, do not chase)

- Runtime noise, not bugs: transient `canvas=0x0` during collage init; obsolete lightbox decodes cancelled during fast scroll; RADV "not conformant" Vulkan warning on Fedora/AMD; build warnings from deprecated GTK APIs.
- Display tests `standard_index_controls_preserve_size_and_sort_after_refresh` and `metadata_panel_theme_layout_and_close_reopen` fail on `main` since before Smart Albums.
- `scripts/check-presentation-owners.sh`: 15 hits on `main` @ `04713c8d` (checked 2026-12-11). `[session-state]` test setup in `src/window/open_files.rs` (7) and `src/window/theme_baseline_tests.rs` (4), `[front-surface]` in `src/window/build.rs` (1), `[window-keys]` in `src/infobar.rs` (1), and two `[infobar-actions]` false positives in `src/window/operation_report.rs` (the report window's own Export button matches the InfoBar `export` pattern).
- `PIC_GUI_SUITE=browse-navigation scripts/test-gui.sh`: 5 of 16 checks FAIL (run 2026-12-10): Browse folder Home/End and Ctrl+Up/Down, Page Up/Down across folders, Photo Wall and Masonry folder Page Up/Down, Grid folder view switch (`saved=missing`). The owner checked this browsing by hand on 2026-12-10 and it works; closed, do not chase.
- Display test `normal_window_shrinks_like_immersive_by_folding_header_tools` fails on `main` @ `340f7c09` (checked 2026-12-10): the window shrinks to 360 px but no header tool moves into the More menu (line 878).
- Display test `print_dialog_options_drive_the_extras_and_preview` fails on `main` @ `cded0632`: "Page Size row missing" (the dialog has no row of that title).
