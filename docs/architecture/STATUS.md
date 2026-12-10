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

## State (2026-12-09)

Nothing is in progress. `main` is the only branch, local and on GitHub. Round nine (Activity and notifications, candidates 55-61) is **closed**: all seven merged on 2026-12-09 as the fast-forward of `feature/background-activity-system` to `155f59d2`; their write-ups are in the archive. Round ten is not started.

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

- **Sidebar section heights (#296), merged** 2026-12-10 as the fast-forward of `feature/sidebar-296-v2` to `5aa1ea37` (owner asked; branch deleted). Open: the owner's check of maximise/restore on the Wayland desktop. Albums and Shared keep the height the user dragged to, Folders takes the rest (two-row minimum), and the heights are saved per library. Only a divider drag end (or Albums Reveal All) saves; restore, resize and library switches only re-show them. Pure module `src/sidebar/section_heights.rs`; replaces the abandoned `feature/sidebar-296` (pointer hit-testing, deleted; tip `2453a19e`). Changed behaviour: a Folders branch expansion scrolls instead of moving the Shared divider.
- **Sidebar collapsed sections and keyboard divider moves (#296 follow-up), 2026-12-10, owner asked.** Library, Albums, Folders and Shared collapse states are saved per library (`sidebar-*-expanded`, `SessionChange::SectionsOpen`) and restored at startup and on library switch without being saved again; collapsing never touches the saved heights. A divider moved with the keyboard (`move-handle`, `accept-position`, `cancel-position`) is saved like a drag. Owner to check maximise/restore on the Wayland desktop.
- **Sidebar Up/Down fixed (2026-12-10, owner report).** With focus on a sidebar row, the window key dispatch turned plain arrows into a gallery browse (the "arrow outside the grid" rule), so the gallery moved and focus left the sidebar. `KeyContext::focus_in_sidebar` (filled with `sidebar::is_sidebar`) now passes plain arrows to the sidebar; Page Up/Down, Home/End and Ctrl+arrows still browse the gallery. Checked live: Down, Down, Up moves All Photos → Recent → Favourites → Recent.
- **Sidebar Tab / Shift+Tab (2026-12-10, owner approved).** Tab jumps between the sidebar and the grid (back to the destination being browsed, focus only); Shift+Tab steps through the shown sections (wrapping), each on its remembered row (`LAST_FOCUSED_ROW_KEY` per list), without loading. Hidden, collapsed and empty sections are skipped (unmapped lists/rows); with none left the grid keeps focus; Ctrl/Alt+Tab stay GTK's. Checked with real keystrokes in the running app (12/12). Merged 2026-12-10 with the Up/Down fix as the fast-forward of `fix/sidebar-arrow-keys` to `365a3fce` (owner asked).
- **Parked until after the release (owner, 2026-12-10):** splitting `src/sidebar.rs` (~5,000 lines). No refactoring before then.
Finished fixes and measurements are archived in [`STATUS-completed.md`](STATUS-completed.md) ("Release stability, #282 follow-ups").

- **RAW (#282), open limitations** (debug build, 24 MP Z 5 NEF unless noted):
  - *Edited RAW at first Fit* develops (~0.8-1.1 s; 728 ms for a D800) where an unedited one shows the camera JPEG (~20 ms).
  - *Print and capped RAW exports* take ~1.4 s: full-size develop ~900 ms, fit 458 ms on one core. Option, not done: `fast_image_resize` feature `rayon` (no new crates, 3 `Cargo.lock` lines; fit ~250 ms in a timing test). A half-size develop (3008 px) is below a 300 DPI full-bleed A4.
  - *Editor memory:* ~740 MiB RSS while open, up to ~1.1 GiB during slider drags, returned on close. Unexplained 4.5-9 MiB kept per editor session (possibly a GL context per filter tile).
  - *1:1 rotation of an edited RAW:* ~1.3-1.6 s per click; left as is (owner).
  - Deferred: 47 step 3, trait consolidation.
- **Settings 2.0 (48):** Settings reopen memory is flat. Not re-measured: memory over repeated library switches (part of the earlier 663 → 744 MB); needs the owner present, it switches real libraries. Undecided: whether Library Manager and Settings window preferences should be app-wide instead of per library.
- **Activity (55-61):** library switching during a running scan has no automated test of the scan timer (checked by hand by the owner 2026-12-09); SMB/NFS/offline folder actions are unit-tested only. The scan view still emits `ShowProgress`, `StatusVisible` and `HideProgressAfter`, which the Activity button ignores.

## Known check failures (pre-existing, do not chase)

- `scripts/check-presentation-owners.sh`: 11 hits on `main` @ `155f59d2`. `[session-state]` in `src/window/open_files.rs` (7, test setup), `[front-surface]` in `src/window/build.rs` (1), `[window-keys]` in `src/infobar.rs` (1), and two `[infobar-actions]` false positives in `src/window/operation_report.rs` (the report window's own Export button matches the InfoBar `export` pattern).
- `cargo fmt --all -- --check` reports diffs in files untouched by recent work (zoom slider, sidebar, scan view among them).
