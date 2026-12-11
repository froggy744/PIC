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

**In progress: round ten, appearance themes (owner asked, 2026-12-11).** Stage 0 and candidate 62 are done on `feature/theme-manifest` and wait for the owner's review; not merged. Candidates 63-66 wait for an explicit request. See "Round ten" below.

Before round ten nothing was in progress. Merged on 2026-12-11 (archived in [`STATUS-completed.md`](STATUS-completed.md), "Merged 2026-12-11"): Print at the chosen size, left title buttons (#297), the Terminal theme's green marks, theme colour seams and `cargo fmt`. `main` is the only branch, local and on GitHub. Round nine (Activity and notifications, candidates 55-61) is **closed**: all seven merged on 2026-12-09 as the fast-forward of `feature/background-activity-system` to `155f59d2`; their write-ups are in the archive. Round ten is not started.

**Current phase (owner, 2026-12-09): release stability.** Real-world testing, memory stability and measurable performance improvements. Investigate confirmed problems only; no speculative abstractions, unnecessary refactoring or UI redesign. Preserve all existing architecture decisions. Every architecture candidate below stays parked until the owner explicitly asks for it by number; do not start a new review round.

## Round ten (2026-12-11): appearance themes

Review: `mattpocock-skills:improve-codebase-architecture` on themes (report in the session, not in the repo). Owner's terms for the work: Stage 0 and candidate 62 only; keep the look of all 30 themes, user-installed themes and saved preferences; no CSS priority redesign; iDark stays the base; 51 and 54 stay closed; no speculative abstractions; feature branch, no merge without approval.

| # | Candidate | Strength | State | Branch | Owning modules |
|---|---|---|---|---|---|
| 62 | Theme manifest: theme behaviour from the header, pure activation plan | Strong | done, waiting for owner review | `feature/theme-manifest` | `src/css/theme_discovery.rs`, `src/window/theme.rs`, `src/settings.rs` (picker), `themes/*/theme.css` headers |
| 63 | One named ladder for every CSS provider priority | Worth exploring | not started (overlaps parked 51) | | `src/css/mod.rs`, `src/window/theme.rs`, `src/library_home.rs`, `src/albums/view.rs` |
| 64 | Theme families: one shared stylesheet, a palette per theme (Christmas, template clones) | Worth exploring | not started | | `themes/christmas-*`, template-clone themes |
| 65 | One "theme applied" event for code that bakes theme colours | Worth exploring | not started | | `src/window/theme.rs`, `src/albums/coverflow.rs`, `src/library_home.rs`, `src/edit/draw_ui.rs`, `src/settings.rs` |
| 66 | A neutral base instead of iDark under every theme | Speculative | not started (owner: iDark stays the base for now) | | `themes/iDark`, `src/window/theme.rs` |

### Stage 0: confirmed small defects

- Ignored test `affected_themes_color_the_edit_toolbar` unwrapped the removed Cyberpunk, OLED, Premium Studio and ww folders and panicked; now checks iDark, grey and lars (passes).
- `ThemeEngine::active_is_dark` rescanned and re-read every stylesheet on each call (also in the dark-notify handler); it now reads the activated flag. `theme_engine_with_no_themes_stays_inert` checks it survives the folder's removal (red with the old body).
- snowleopard (`theme-v2.css`) and GbandV2 (`Aqua-GarageBand-theme-v2.css`) loaded only through the single-stylesheet fallback; renamed to `theme.css`, content unchanged; snowleopard's stray `theme.css.bak` (an older copy, in git history) removed.
- `docs/THEMES.md`: shipped list (7 removed folders listed, 9 real ones missing) and the priority table (+16 and most +5/+8 providers missing) corrected.
- The dead ids PIC, PIC2, Cyberpunk and OLED in the +3 list: investigated, not removed. PIC/PIC2 were renamed to PIC-Default and Cyberpunk/OLED deleted on 2026-10-16 (`a88e792c`, `bfedc92d`), so users may keep custom folders with those names; they now live in `legacy_defaults` (62). A saved `PIC2` selection already falls back to `standard`; no alias was added.
- Not a defect: the review said aqua and apperture carry unreachable traffic-light CSS. They only mention it in comments.

### 62 · Theme manifest (done on `feature/theme-manifest`)

- **Manifest.** `ThemeManifest` (`css/theme_discovery.rs`) on every `DiscoveredTheme` (with the stylesheet `path`): dark, colour scheme, base, window controls, corner style, plus the new header keys `layer` (`overlay` +1, `above-editor` +3, `above-library` +7: the old offsets), `features` (`scrapbook`, `own-screensaver-style`) and `picker-group`/`picker-order`. Every shipped header states them.
- **Legacy compatibility.** A header without those keys gets `legacy_defaults(id)`: exactly the old id lists (scrapbook +7; PIC, PIC2, PIC-Default, PIC-Dark, Terminal, Monochrome-Studio, windows old, Cyberpunk, OLED, iDark +3; Terminal's own screensaver style; Main and Christmas picker sections). Stated keys win; unknown values warn and fall back.
- **Plan.** `activation_plan(theme, base_id)` (`window/theme.rs`) decides overlay priority (none for the selected base unless its layer is not `overlay`: iDark +3, as before), chrome (dark / light / follow desktop), icon, corner style, window controls and features. `ThemeEngine::activate` carries it out; `active_features()` serves the screensaver.
- **Callers moved off folder ids:** overlay priority and the iDark copy, Scrapbook decorations (`SCRAPBOOK_ACTIVE`), the Settings > Themes sections and order, the screensaver's Terminal style (`open(.., own_style)`; the saved key stays `screensaver-terminal-style`).
- **Asset loading.** Every theme loads from its stylesheet path (string fallback if the file is gone), replacing `loads_theme_assets_from_folder`. Behaviour difference: a custom theme with relative `url(...)` now resolves it against its folder.
- **Left as they are (not activation):** `register_scrapbook_fonts` (`main.rs`, registers the scrapbook fonts at startup for every theme), `draw_ui.rs` reading the `pic_draw_tool_icon` colour (a CSS colour seam, theme-owned), `DEFAULT_THEME_ID` and `standard` sorted first in discovery.
- **Headless tests:** `every_shipped_theme_activates_as_before_theme_manifests` (all 30 against a frozen copy of the old decision code; fails when Terminal's `features` is changed), `custom_themes_with_missing_or_legacy_metadata_plan_safely` (no header, legacy names, stated overrides, junk values, base themes, a non-`theme.css` stylesheet), `shipped_themes_state_their_manifest` (keys stated, equal to the legacy table, picker sections). 41 headless theme tests pass.
- **Rendered verification.** New display test `window::theme_baseline_tests::theme_appearance_baseline`, run per theme by `scripts/test-theme-baseline.sh`, compared by `scripts/compare-theme-baseline.py`. It renders Library home, Albums, the grid, the viewer, the editor and Settings and records the activation state (colour scheme, dark, corner class, window-control side and header, Scrapbook decorations) and the picker order, in three configurations per theme: `startup` (light desktop, Balanced, controls right), `dark` (`ADW_DEBUG_COLOR_SCHEME=prefer-dark`, Square, controls left), `switch` (started in `standard`, or PIC-Dark for standard, and switched in Settings > Themes; Rounded). Private HOME/XDG per run; cursor blink, animations, overlay scrollbars and hover are switched off so frames repeat (four themes ×3 configurations twice: pixel-identical).
  - **Old vs new, 8 representative themes** (owner's choice: standard, PIC-Default, iDark, scrapbook, Terminal, christmas-frost, aqua, nord; three configurations each; old code from a worktree at `0f64698e` with its own `CARGO_TARGET_DIR` and a copied binary): 160 of 184 files identical. Every other one is interaction state, not appearance, and occurs in both directions: the search box focused or not at capture time, a Home card's focus/hover highlight, the follow-desktop `dark` flag read before the switch, and, for aqua, nord and scrapbook, Settings/picker files that list the two custom test folders present in that old run. Theme colours, surfaces and layout match in every view.
  - **Custom and legacy themes** (an `OLED` folder with PIC-Dark's stylesheet and no new keys; a header-less theme in `style.css`; scrapbook, Terminal, PIC-Default, iDark, christmas-frost and standard with the new keys removed, i.e. the legacy path): 182 of 184 identical; the two others are Terminal's search box focus.
  - The other 22 themes: new-code renders exist (all 90 configurations passed), not compared against isolated old code (an earlier comparison used a shared binary and is not counted).
  - To redo cheaply: `scripts/test-theme-baseline.sh` now copies its binary; run the old side from a worktree with its own `CARGO_TARGET_DIR`, three jobs at most.
  - Intermittent: about one run in 50 with three jobs (far more with six) exits 1 without a panic or test result, on old and new code alike; the script retries once. Not investigated.
- **Display tests run:** `affected_themes_color_the_edit_toolbar`, `theme_engine_with_no_themes_stays_inert`, `windows_old_edit_toolbar_uses_readable_beveled_controls` pass. `theme_engine_survives_rapid_switching_rescans_and_deletions` fails on `main` too (same assertion: its first `select` is of the already-active theme, which saves nothing); not investigated.
- **Not covered:** Wayland, HiDPI, traffic-light window controls (no shipped theme uses them), the real desktop's dark preference (Xvfb uses libadwaita's debug variable), the screensaver dialog itself (its flag is covered by the plan test).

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
- `scripts/check-presentation-owners.sh`: 11 hits on `main` @ `155f59d2`. `[session-state]` in `src/window/open_files.rs` (7, test setup), `[front-surface]` in `src/window/build.rs` (1), `[window-keys]` in `src/infobar.rs` (1), and two `[infobar-actions]` false positives in `src/window/operation_report.rs` (the report window's own Export button matches the InfoBar `export` pattern).
- `PIC_GUI_SUITE=browse-navigation scripts/test-gui.sh`: 5 of 16 checks FAIL (run 2026-12-10): Browse folder Home/End and Ctrl+Up/Down, Page Up/Down across folders, Photo Wall and Masonry folder Page Up/Down, Grid folder view switch (`saved=missing`). The owner checked this browsing by hand on 2026-12-10 and it works; closed, do not chase.
- Display test `normal_window_shrinks_like_immersive_by_folding_header_tools` fails on `main` @ `340f7c09` (checked 2026-12-10): the window shrinks to 360 px but no header tool moves into the More menu (line 878).
- Display test `print_dialog_options_drive_the_extras_and_preview` fails on `main` @ `cded0632`: "Page Size row missing" (the dialog has no row of that title).
