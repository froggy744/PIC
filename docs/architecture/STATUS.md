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

## State (2026-12-10)

Nothing is in progress. The 2026-12-10 sidebar work (#296 section heights, collapsed sections, keyboard navigation) is merged; see the open follow-ups. `main` is the only branch, local and on GitHub. Round nine (Activity and notifications, candidates 55-61) is **closed**: all seven merged on 2026-12-09 as the fast-forward of `feature/background-activity-system` to `155f59d2`; their write-ups are in the archive. Round ten is not started.

**Current phase (owner, 2026-12-09): release stability.** Real-world testing, memory stability and measurable performance improvements. Investigate confirmed problems only; no speculative abstractions, unnecessary refactoring or UI redesign. Preserve all existing architecture decisions. Every architecture candidate below stays parked until the owner explicitly asks for it by number; do not start a new review round.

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
| 51 | CSS layers: shared providers above the themes set geometry only; themes own surfaces and colours | Speculative | small version (quick filters only) 2026-12-08, owner asked; full 51 parked | | `src/css/mod.rs`, `src/css/components/quick_filters.css`, `themes/*/theme.css`, `docs/THEMES.md` |
| 54 | Theme bar heights through one bar contract | Speculative | deferred (owner, 2026-12-08) | | `themes/*/theme.css` |

## Open follow-ups (not release blockers)

- **Sidebar (#296, keyboard, divider grip), merged 2026-12-10; closed:** the owner checked maximise/restore and the Tab flow on the Wayland desktop (2026-12-10). Write-ups in the archive ("Sidebar section heights and keyboard navigation").
- **Folder tree Left/Right (owner report, 2026-12-10), owner checked and merged into `main` (fast-forward of `fix/sidebar-folder-keys-focus`):** after a folder row was clicked or chosen, Left/Right browsed the photos instead of the tree. Two causes: the Grid layout's folder scroll (`Gallery::scroll_to_folder`: `focus_photo` in `scroll_to_index_smooth`, `ListScrollFlags::FOCUS` + `grab_focus` in the legacy view) took keyboard focus from the sidebar (Wall, Masonry and Honeycomb never did), and opening or closing a branch rebuilt the rows without refocusing the folder. Now the folder scroll leaves focus where it is and the keyboard handler refocuses the folder's new row. Tests: `folder_scroll_leaves_keyboard_focus_where_it_is`, `left_and_right_keep_focus_in_the_folder_tree` (both red before); live check on a GUI-harness library (click folder, Right, Right, Left, Left, Down) stays in the tree.
- **Sidebar module split (owner approved, 2026-12-10), merged into `main` by fast-forward of `refactor/sidebar-module-split`:** `src/sidebar.rs` (5,455 lines) split move-only into `sidebar.rs` (1,910: types, keys, `build`, refresh, public API re-exports), `sidebar/tests.rs`, `rows.rs`, `section_layout.rs`, `keyboard.rs`, `folders.rs`; one commit each. Checked: every item identical to `main` apart from `pub(super)`, whitespace and the tests' `include_str!` path; no build warnings; sidebar tests 54 passed; display tests `tab_jumps_to_the_grid_and_shift_tab_steps_through_sections` and `section_heights_survive_a_squeeze_and_only_a_drag_saves` passed (one per process); owner script 11 hits (the known list) and self-test ok, after adding `sidebar/keyboard.rs` to `WIDGET_KEY_MAPS` and `sidebar/tests.rs` to `photo-change`; rustfmt: same 72 files as `main` (the old `append_album_filter` hunk moved to `rows.rs`). Pure folder-tree module (candidate 3, deepening behind `folders.rs`): **rejected for now** (owner, 2026-12-10). Only ~40 lines of folder logic are GTK-free (`imported_root_for_folder`, `folder_ancestor_ids`, `folder_ids_with_children`) and are already plain functions; expansion, row rebuild and the layout-waiting reveal are widget and timing work that a pure module would not own or test, and past folder bugs were timing bugs covered by the display tests. Reopen only if a folder-tree bug turns up that a table test would have caught.
Finished fixes and measurements are archived in [`STATUS-completed.md`](STATUS-completed.md) ("Release stability, #282 follow-ups").

- **RAW (#282), open limitations** (debug build, 24 MP Z 5 NEF unless noted):
  - *Edited RAW at first Fit* develops (~0.8-1.1 s; 728 ms for a D800) where an unedited one shows the camera JPEG (~20 ms).
  - *Print and capped RAW exports* took ~1.4 s: full-size develop ~900 ms, fit 458 ms on one core. `fast_image_resize` feature `rayon` turned on (2026-12-10, uncommitted on `main`; no new crates, 3 `Cargo.lock` lines): the F32x4 Lanczos3 fit (24 MP → 3508 px, `use_alpha(false)`, release bench, 12 threads) 231 → 152 ms; RAW golden gate byte-identical, fit tests pass. The develop (~900 ms) is unchanged; a half-size develop (3008 px) is below a 300 DPI full-bleed A4. All fast_image_resize calls (thumbnails too) now split large resizes over the rayon pool. Live (owner, 120-photo selection incl. 41 portrait Z 5 NEFs, debug): fit 458 → ~190 ms. `apply_orientation` turned float RAW frames through RGBA8 and back (two full-size conversions, and the develop quantised before the recipe); float frames are now turned in float (test `a_float_frame_is_turned_upright_without_losing_precision`; golden gate unchanged): NEF Print render ~1.75 → ~1.55 s. Print now renders 3 photos at once (`spawn_print_renders`, `PRINT_RENDER_WORKERS`; pages keep the selection order through one slot per photo) and a RAW shows its cached gallery thumbnail on the preview until its full render lands (`thumbnail_display::cached_image`, cache only, never a develop; only full renders are printed). Tests `print_renders_run_side_by_side_and_deliver_every_photo_once`, `a_raw_preview_is_its_cached_gallery_thumbnail_and_never_a_develop`. Live (owner, 52 photos incl. 17 NEFs): ready in 18.1 s, ~35 s one at a time. Open: every page raster is still kept at 4000 px (1.9 GB RSS for 52 photos, 4.5 GB for 120); rendering at the chosen print size would allow half-size develops.
  - *Editor memory:* ~740 MiB RSS while open, up to ~1.1 GiB during slider drags, returned on close. Unexplained 4.5-9 MiB kept per editor session (possibly a GL context per filter tile).
  - *1:1 rotation of an edited RAW:* ~1.3-1.6 s per click; left as is (owner).
  - Deferred: 47 step 3, trait consolidation.
- **Settings 2.0 (48):** Settings reopen memory is flat. Library switch memory (owner's PIC, 2026-12-10): about 38 MiB kept per switch (Demo ↔ New ×10: 727 → 1,143 MiB, 1,109 after `malloc_trim`), likely the earlier 663 → 744 MB. Cause: each Home scrapbook photo tile's click handler held a strong copy of its own tile, so the strip that `ScrapbookDashboard::populate` replaces on every switch (with its previews and photo objects) was never freed. Fixed (merged into `main` by fast-forward of `fix/library-switch-leak`, owner checked 2026-12-10: 499 MiB after trim following the owner's switches, against 727 after 12 and 1,109 after 22 before): the handler uses the clicked button it is given. Test `scrapbook_refill_frees_the_replaced_photo_tiles` (red before). Xvfb loop (two harness libraries, InfoBar Libraries switcher): 8 MiB per switch before, flat after (227–231 MiB over switches 6–11). Found by skipping switch steps one at a time: `library_home.reload`, then the scrapbook refill; threads, open files and the Libraries list itself stayed flat. Undecided: whether Library Manager and Settings window preferences should be app-wide instead of per library.
- **Activity (55-61):** library switching during a running scan has no automated test of the scan timer (checked by hand by the owner 2026-12-09); SMB/NFS/offline folder actions are unit-tested only. The scan view still emits `ShowProgress`, `StatusVisible` and `HideProgressAfter`, which the Activity button ignores.

## Known check failures (pre-existing, do not chase)

- `scripts/check-presentation-owners.sh`: 11 hits on `main` @ `155f59d2`. `[session-state]` in `src/window/open_files.rs` (7, test setup), `[front-surface]` in `src/window/build.rs` (1), `[window-keys]` in `src/infobar.rs` (1), and two `[infobar-actions]` false positives in `src/window/operation_report.rs` (the report window's own Export button matches the InfoBar `export` pattern).
- `PIC_GUI_SUITE=browse-navigation scripts/test-gui.sh`: 5 of 16 checks FAIL (run 2026-12-10): Browse folder Home/End and Ctrl+Up/Down, Page Up/Down across folders, Photo Wall and Masonry folder Page Up/Down, Grid folder view switch (`saved=missing`). The owner checked this browsing by hand on 2026-12-10 and it works; closed, do not chase.
- `cargo fmt --all -- --check` reports diffs in files untouched by recent work (zoom slider, sidebar, scan view among them).
