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

- **Print/capped export of RAWs (2026-12-09):** Print renders a NEF bounded to 4000 px. Measured on the live app (debug, Z 5 24 MP `DSC_1240.NEF`, unedited): 1.71 s → 1.40 s after float frames are fitted with `fast_image_resize` (`export_batch::fit_max_edge_float`, values held to 0..=1 like the previous `image` resize; test `a_float_fit_matches_the_previous_float_resize`, < 0.5 levels). Remaining: full-size develop ~900 ms; the fit 458 ms single-threaded. Next option (not done): `fast_image_resize` feature `rayon` (no new crates, 3 `Cargo.lock` lines) took the fit to ~250 ms in a timing test. Half-size develop (3008 px) is below a 300 DPI full-bleed A4.
- **RAW (#282), known limitations, parked by the owner 2026-12-07:** Scene2 editor memory is higher (peak RSS 891 MiB vs 480 MiB, VRAM 514 MiB vs ~195 MiB; D800). *Measured 2026-12-09 on the live app, Z 5 24 MP edited NEF, debug:* the editor adds ~740 MiB RSS while open (peaks to ~1.1 GiB above the gallery during Exposure drags) and gives it back on close; no large per-session leak: automated Edit→Done, Edit→drag→close and viewer Edit→drag→Done loops (AT-SPI, 5-6 rounds each) grew 4.5-9 MiB per session. After real use RSS levels off at ~1.4 GiB in the gallery, in line with the bounded caches (display textures 256, viewer retain 320, thumbnail/honeycomb/folder/source caches ~350 MiB); `malloc_trim` returned only 67 MiB, so it is live memory, not allocator retention. VRAM stays at 540-990 MiB after the editor closes although its GL objects are deleted (trace): Mesa keeps the freed buffers and reuses them in the next session (no growth). Open: the 4.5-9 MiB per editor session (possibly a GL context per filter tile); an edited Scene2 RAW develops at Fit (728 ms debug for a D800) where an unedited one shows the camera JPEG. 47 step 3 and trait consolidation are deferred. *Fixed 2026-12-09 (owner go-ahead, uncommitted on `main`):* the duplicate develop of an edited NEF. `develop::cache` now runs one develop per key at a time; a second request for the same frame waits for it (`PIC_DECODE stage=develop_shared`), develops itself only if that one fails or is cancelled, and stops waiting when it is cancelled itself. Tests: `a_second_request_waits_for_the_develop_in_flight_instead_of_developing_again`, `a_waiter_develops_itself_when_the_develop_in_flight_fails`, `a_cancelled_waiter_stops_waiting_while_the_develop_goes_on`; A1 golden gate passes. Owner's live trace (Z 5 `DSC_1250.NEF`, editor open): one `develop_sensor`, two `develop_shared`. The same trace showed the background Scene2 thumbnail worker storing its frames while a viewer was open, pushing the viewer's frame out of the cache (the editor then developed it again); the worker now never keeps its frame (`get_or_develop_unkept`), and a viewer that shares a frame from it stores it (test `a_viewer_keeps_the_frame_it_shared_from_a_background_develop`). *Rotation (2026-12-09, owner):* rotating an edited Scene2 RAW at Fit re-ran the pixel stages (~500 ms per click, debug); the viewer now keeps its last two viewer-size results (`Scene2ViewerFrames` in `thumbnail/viewer.rs`, released with the develop cache), so rotations after the first take 14-45 ms (owner's live trace). Left as is (owner, 2026-12-09): rotating at 1:1 costs ~1.3-1.6 s per click (debug, 24 MP edited NEF): pixel stages ~250 ms, EXIF orientation of the float frame ~500 ms, library rotation ~280 ms, full-size tone ~490 ms. Replaced requests are already dropped as stale, so a burst costs about one rotation. Keeping the oriented full-size frame would save ~0.75 s for ~195-390 MB while at 1:1; not done.
- **Settings 2.0 (48):** memory over repeated Settings opens: settled 2026-12-09 on the live app (debug, real library): 20 AT-SPI open/close rounds kept RSS at 256 MiB open and closed; Settings is built once and reused (`PIC_SETTINGS ... open=warm`). The earlier 663 → 744 MB also included 10 Libraries visits (library switches), not repeated here; whether Library Manager and Settings window preferences should be app-wide instead of per library is undecided.
- **Activity (55-61):** library switching during a running scan has no automated test of the scan timer (checked by hand by the owner 2026-12-09); SMB/NFS/offline folder actions are unit-tested only. The scan view still emits `ShowProgress`, `StatusVisible` and `HideProgressAfter`, which the Activity button ignores.

## Known check failures (pre-existing, do not chase)

- `scripts/check-presentation-owners.sh`: 11 hits on `main` @ `155f59d2`. `[session-state]` in `src/window/open_files.rs` (7, test setup), `[front-surface]` in `src/window/build.rs` (1), `[window-keys]` in `src/infobar.rs` (1), and two `[infobar-actions]` false positives in `src/window/operation_report.rs` (the report window's own Export button matches the InfoBar `export` pattern).
- `cargo fmt --all -- --check` reports diffs in files untouched by recent work (zoom slider, sidebar, scan view among them).
