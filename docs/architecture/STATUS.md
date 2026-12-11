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

Nothing is in progress. `main` is the only branch, local and on GitHub.

- **Round eleven (owner asked):** candidate 67 (Library settings) merged and owner-checked live 2026-12-11. Candidate 68 measured and parked 2026-12-11 (clarity adds ~1.1 ms GPU per pan frame at 100%, no dropped frames; see Parked). Candidates 69-72 wait for an explicit request.
- **Round ten, appearance themes (owner asked):** Stage 0 and candidate 62 merged and owner-checked live (theme switching, picker order, Terminal's screensaver style). Candidates 63-66 wait for an explicit request.
- **Bug #301** (GPU editor canvas corrupts after fast theme switches with Draw open; predates 62, reproduced on a build before v1.0.6): fixed in `7c0447db`, owner-checked live 2026-12-11, issue closed. GTK 4.22 gives each `GLArea` snapshot a different pooled texture, so the canvas now renders on every redraw (`auto_render`); test `a_redraw_without_a_queued_render_still_renders_the_canvas`.
- **Startup Photo Wall columns** (found by the revived `scripts/library-switch-checks/run.sh`, fixed 2026-12-11): at startup the wall was first laid out at the full window width before the sidebar took its space, and the width-only resize path ("behaves like a resized picture") kept those columns. So a library showed 5 masonry columns at startup where a library switch showed 4, and a restart came back short of the saved scroll (347 → 187). `restore_saved_viewport` (startup and switch) now calls `Gallery::refit_wall_to_width` once the width has settled. It lays the wall out afresh and publishes the new height to the scroll range at once. Live window resizing is unchanged. Test `a_wall_first_laid_out_at_a_wider_width_refits_its_columns_once_settled` (red: 5 columns, then a stale scroll range); the library switch checks pass 5/5.
- **Round nine** (Activity and notifications, 55-61): closed, all merged 2026-12-09.
- Write-ups of everything merged are in [`STATUS-completed.md`](STATUS-completed.md) ("Round eleven", "Round ten", "Merged 2026-12-11", ...).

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
| 68 | LiveGPU frame plan: which passes run and which results are reused, decided without GL (clarity and effect luminance re-blur on every pan) | Strong | parked by the owner (2026-12-11) after a live benchmark: clarity adds ~1.1 ms GPU per pan frame at 100% (RX 9070 XT, 24 MP JPEG), nothing renders at Fit or idle. Reopen only if a weaker GPU shows noticeable pan problems, RAW costs materially more, Pencil Sketch or Dream Glow show significant redundant work, or a measurable regression appears. Issue #302. Benchmark: [`benchmarks/candidate-68-editor-pan-clarity/`](benchmarks/candidate-68-editor-pan-clarity/README.md) | | `src/edit/live_gpu.rs` (render closure, `GlObjects`, pass helpers) |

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
- `scripts/check-presentation-owners.sh`: 15 hits on `main` @ `83c30639`. `[session-state]` test setup in `src/window/open_files.rs` (7) and `src/window/theme_baseline_tests.rs` (4), `[front-surface]` in `src/window/build.rs` (1), `[window-keys]` in `src/infobar.rs` (1), and two `[infobar-actions]` false positives in `src/window/operation_report.rs` (the report window's own Export button matches the InfoBar `export` pattern).
- `PIC_GUI_SUITE=browse-navigation scripts/test-gui.sh`: 5 of 16 checks FAIL (run 2026-12-10): Browse folder Home/End and Ctrl+Up/Down, Page Up/Down across folders, Photo Wall and Masonry folder Page Up/Down, Grid folder view switch (`saved=missing`). The owner checked this browsing by hand on 2026-12-10 and it works; closed, do not chase.
- Display test `normal_window_shrinks_like_immersive_by_folding_header_tools` fails on `main` @ `340f7c09` (checked 2026-12-10): the window shrinks to 360 px but no header tool moves into the More menu (line 878).
- Display test `print_dialog_options_drive_the_extras_and_preview` fails on `main` @ `cded0632`: "Page Size row missing" (the dialog has no row of that title).
