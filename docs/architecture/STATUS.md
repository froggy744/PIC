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

## State (2026-12-14)

Nothing is in progress.

- **Round fifteen (2026-12-14):** 93, 94 and the unused-icon cleanup are done, uncommitted on `main` (owner asked: "cleanup unused icons to save space"). See the round's section.
- **Round fourteen (2026-12-13):** 85 (Album list as the only writer of album rows, with housekeeping), 86 (Viewer return) and 87 (Folder watch) merged into `main`. 88-91 wait for an explicit request; see the table below.
- **Rounds ten to thirteen closed (2026-12-13):** what merged is archived; everything still open is in Parked candidates.
- **Freeze (owner, 2026-12-13):** RAW engine and performance development is frozen except for confirmed bugs, image-quality defects and significant user-facing regressions.
- Write-ups of everything merged (rounds nine to fourteen, owner requests and fixes) are in [`STATUS-completed.md`](STATUS-completed.md), newest first.

**Current phase (owner, 2026-12-09): release stability.** Real-world testing, memory stability and measurable performance improvements. Investigate confirmed problems only; no speculative abstractions, unnecessary refactoring or UI redesign. Preserve all existing architecture decisions. Start a review round or a candidate only when the owner explicitly asks (rounds ten and eleven were asked for); every other candidate stays parked until the owner names it by number.

## Round fourteen (2026-12-13): recently changed code

Review: `mattpocock-skills:improve-codebase-architecture` (report in the session, not in the repo). 85, 86 and 87 merged; the rest wait for an explicit request.

| # | Candidate | Strength | State | Branch | Owning modules |
|---|---|---|---|---|---|
| 88 | Album edits go through one command (each call site repeats DB, viewer close, gallery remove, albums edited) | Worth exploring | not started | | `src/window/photo_actions.rs`, `src/window/albums.rs`, `src/library_home/scrapbook*` |
| 89 | Photo capabilities learn the read-only network original (a third photo kind; the menu checks only the clicked photo, so Delete on a mixed local/network selection is unverified) | Worth exploring | not started; first check Delete on a mixed selection; keep it to the capability table (overlaps parked 81) | | `src/window/photo_capabilities.rs`, `src/window/photo_actions.rs` (`show_photo_context_menu`) |
| 90 | Zoom slider input through `zoom_slider`: one pure request function and reset-click rule instead of two copies of the front-surface dispatch in `build()` | Worth exploring | not started | | `src/window/zoom_slider.rs`, `src/window/zoom_slider_widgets.rs`, `src/window/build.rs` (value-changed, centre-click reset) |
| 91 | Properties inspector content leaves `photo_actions.rs` (move only, ~1,150 lines, plus a pure EXIF formatter) | Speculative | not started | | `src/window/photo_actions.rs` → `src/window/properties_content.rs` |

## Round fifteen (2026-12-14): icon packaging

Review: `mattpocock-skills:improve-codebase-architecture`, source only (no builds, package comparisons or visual checks); report `/tmp/architecture-review-20261214-191320.html` (scratch), text copy `cleanup-icons.md` (owner's file, untracked). The review deferred pruning embedded icons until dynamic lookups and GTK fallbacks were audited; the owner then asked for the cleanup (2026-12-14), so the audit and the pruning were done with 93 and 94.

Decisions (owner asked to continue without stopping; taken by the agent, per the standing rule):
1. **Seam for 93:** `scripts/install-runtime-files.sh SOURCE DEST` (**Runtime file selection**); two adapters call it: `copy_runtime_resources` (AppImage) and one Flatpak build command. It installs `images/`, `themes/`, `screenshots/wiz-*.jpg` and fails on a missing folder or screenshot, as before. Nothing reads `share/pic-rs/resources` at run time (metainfo is written from the source tree by `write_metainfo_file`).
2. **What "used" means (audit):** every `*-symbolic` name written in `src/` or `themes/` (tests and comments included, so the keep set errs on keeping), plus the Draw tool's `-dark`/`-light` full-colour variants built at run time by `draw_ui.rs`. Only `draw_ui.rs` builds icon names dynamically; no theme CSS names an icon; no non-symbolic name is set as an icon. GTK and libadwaita ship their own internal icons, and on Linux the system (Flatpak runtime) or bundled (AppImage) Adwaita theme still provides every Adwaita name.
3. **Inventory for 94:** `resources/icon-names.txt` lists the 81 Adwaita names; the generator imports only those, fails on a listed name the theme lacks (except the `sidebar-hide`/`view-sidebar` stand-ins), and serves `custom-icons/` from their source (no copies in `icons/`; a custom icon wins). Every entry has an alias: `*-symbolic` at `icons/scalable/actions/`, others at `icons/`. Two custom files renamed to their served names (`pic-emblem-photos-symbolic.svg`, `pic-smart-album-symbolic.svg`).
4. **Deleted:** 642 unused Adwaita SVGs from `resources/icons/` (incl. the duplicate `compare-sync-symbolic` and the five `collage-*` copies) and 4 unused custom collage icons (`collage-corner-round/sharp`, `collage-mosaic`, `collage-smart-mosaic`). `collage-grid-symbolic` stays (a decoder test reads it).
5. **Regenerated from a snapshot of the old SVGs**, not the host's newer Adwaita, so every kept icon keeps its bytes.

Result: bundle 765 → 125 entries; `resources/icons/` 1,232,442 → 119,777 bytes; prebuilt `icons.gresource` 475,941 → 55,023 bytes (the embedded copy in the binary shrinks the same way). AppImage and Flatpak no longer install `resources/` (~1.7 MB before, uncompressed). Compressed package sizes not measured (no packaging run).

Verification (2026-12-14): `scripts/tests/test_runtime_files.py` (new, 3), `test_icon_names.py` (new, 3: every used name bundled, every bundled name used, the bundle serves the list and custom icons from their sources), `test_package_icons.py` generator tests (rewritten, 2), `test_source_copy.py`, Flatpak script tests; `cargo check --locked`; all 125 served paths and contents identical to a fresh compile of the old manifest (the checked-in old `icons.gresource` lacked the 6 triangle/hexagon Draw entries; the new one has them); display tests `bundled_album_icon_is_available_as_symbolic` and `toolbar_actions_share_one_geometry` (PIC-Default) pass under Xvfb. Not done: a packaging run, installed-tree comparison and visual check in an isolated AppImage/Flatpak. Pre-existing: `test_deb_and_rpm_include_tracked_icons` fails (`scripts/build-deb.sh`/`build-rpm.sh` no longer exist). Fixed (owner asked): Library Home's Favourites card asked for `emblem-favorite-symbolic`, which Adwaita does not ship (no icon on Adwaita); it now uses `emote-love-symbolic`, the sidebar's Favorites icon. The icon check went red on it once the exception was removed, green after.

**AppImage size follow-up (owner asked, 2026-12-14, "all 3").** The d1e0be01 AppImage unpacked to 203 MB (79 MB packed): libraries 125 MB (ICU 37, Samba 17, GTK 12), binary 33 MB, icon themes 28 MB, `share/pic-rs` 18 MB. Three cuts, the rest left as is:
1. **Host hicolor icons:** the AppImage copied the build host's whole `/usr/share/icons/hicolor` (Firefox, darktable, Anaconda... ~6 MB). Now only `index.theme`, merged beside PIC's own icon.
2. **Adwaita cursors (~12 MB):** left out. libXcursor and libwayland-cursor search `~/.icons`, `~/.local/share/icons` and `/usr/share/icons`, not `XDG_DATA_DIRS`, so the AppDir copy was not on their path; Adwaita's `index.theme` and `icon-theme.cache` do not reference `cursors/`.
3. **Tour images (~5 MB, AppImage and Flatpak):** `images/onboarding/` and `screenshots/` were installed (twice) but the binary embeds them (`include_bytes!` in `src/library_home/setup.rs`); only `images/theme/` is read at run time.
Both in `scripts/PIC-build-linux-one-script.sh` (`bundle_icon_themes`, new) and `scripts/install-runtime-files.sh`. Tests: `test_runtime_files.py` (installs `themes` and `images/theme` only; refuses a missing `images/theme`; icon themes without cursors and host app icons, PIC's icon kept). On this host the icon themes go 28 MB → 10.4 MB. Not measured: the packed AppImage size (needs a packaging run). `build.rs` still stages `screenshots/` next to dev builds (dev only, unchanged).

| # | Candidate | Strength | State | Branch | Owning modules |
|---|---|---|---|---|---|
| 93 | Runtime file selection shared by AppImage and Flatpak: both copy the whole `resources/` (723 loose icon SVGs, ~1.2 MB, plus `icons.gresource.xml` and `icons.gresource`) although `build.rs` compiles the bundle into the binary and `main.rs` registers the embedded bytes. One selection installs `images/`, `themes/` and the onboarding screenshots; loose icon sources, the XML and the standalone bundle leave PIC's data directory. AppStream metadata, desktop icons, schemas and system icon themes stay installed separately. Tests: `test_source_copy.py` keeps build inputs; one fixture compares both installed trees; symbolic and custom icons checked in an isolated install of each format; compressed sizes before/after (unmeasured) | Strong | done, uncommitted on `main` | | `scripts/install-runtime-files.sh` (new), `scripts/PIC-build-linux-one-script.sh` (`copy_runtime_resources` ~L1003, its AppImage call ~L1257, Flatpak `build-commands` ~L1586), `scripts/tests/test_source_copy.py` |
| 94 | Reproducible icon bundle regeneration: the manifest lists 765 names, the checked-in `icons.gresource` 759 (triangle and hexagon Draw icons, dark/light/symbolic, missing; PIC compiles from the XML, so no runtime failure is shown). The generator copies custom SVGs into `icons/` while the checked-in XML points 43 paths at `custom-icons/`. Deepen `build-icon-bundle.sh` in place: resolve imported and custom artwork once, keep GTK aliases and custom originals, keep the checked-in bundle while `appimage-release.yml` requires it. Tests: generator run in a temporary fixture (custom precedence, symbolic lookup paths), paths and contents compared with a fresh compile, regeneration leaves the inventory stable | Worth exploring | done with the unused-icon cleanup, uncommitted on `main` | | `scripts/build-icon-bundle.sh`, `resources/icon-names.txt` (new), `resources/icons.gresource.xml`, `resources/icons.gresource`, `scripts/tests/test_package_icons.py` |

## Round sixteen (2026-12-15): availability and AppImage packaging

Review: `mattpocock-skills:improve-codebase-architecture`, scoped by the owner to the three follow-ups of the libmount fix (`e62b60d2`: the Ubuntu-built AppImage's libmount 2.39 broke GLib's mount monitor on Fedora 44, so a drive mounted after start kept its folders' `!`). Report `/tmp/claude-1000/s/470729565514/scratchpad/architecture-review-2026-12-15.html` (scratch). Top recommendation: 96.

| # | Candidate | Strength | State | Branch | Owning modules |
|---|---|---|---|---|---|
| 95 | AppImage bundle rules in one module: one table (bundled: libselinux, libnfs, libsmbclient, dconf, SVG loader; host: libmount, libblkid) feeds the linuxdeploy exclusions, and one verifier (`scripts/check-appimage.sh`, AppImage or AppDir) runs the presence, `jpeg_*` export and GLIBC ≤ 2.39 checks for both the build script and `appimage-release.yml` (today local builds skip the workflow's checks). Includes auditing the other bundled host-coupled libraries (`libvulkan.so.1`, `libwayland-egl.so.1`, `libsystemd.so.0`; none known broken) | Strong | not started | | `scripts/PIC-build-linux-one-script.sh` (`build_appimage`), `.github/workflows/appimage-release.yml` |
| 96 | Source availability owns probing, caching and refresh: `db::folders` (40 call sites, GTK and scanner threads) probes roots through `cached_source_available` and writes the `FOLDER_AVAILABILITY` global; a cached local "offline" lasts until a mount event clears it, and the library switch reads the cache without a refresh. One module answers "which roots are reachable" (local roots checked each time, as `cached_file_available` already does; network roots from the last off-thread probe), with a scripted test adapter. First step on its own: stop caching local roots | Strong | not started | | `src/source.rs`, `src/db/photos.rs` (`folders`), `src/window/availability.rs`, `src/window/layout.rs` (mount triggers), `src/window/build.rs` (library switch) |
| 97 | Check a release AppImage on a real desktop host: a run mode of 95's verifier starts AppRun under a private Xvfb/HOME, fails on GLib/GIO warnings and checks that a FUSE mount (`fuse2fs`, no root) reaches the mount monitor; CI runs it on Ubuntu, the owner on the downloaded release (the Ubuntu runner cannot show host mismatches) | Worth exploring | not started; depends on 95 | | `.github/workflows/appimage-release.yml`, `scripts/check-appimage.sh` (from 95), `scripts/README-gui-tests.md` |

## Parked candidates

Each waits for an explicit request from the owner, by number. Write-ups, where there is one, are in [`STATUS-completed.md`](STATUS-completed.md) under the same number; for 63-66, 69-72, 79-83 and 92 the row is the record.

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
| 79 | Scan job owns its transitions (Stop, maintenance cancel and recovery each reset a different subset of `ScanJobState` by hand) | Strong | **parked** (owner, 2026-12-13); accepted (owner, 2026-12-12); reproduce a real scan lifecycle failure before any production change; tests must exercise the same transition methods production calls | | `src/window.rs` (`ScanJobState`), `src/window/build.rs` |
| 80 | Print, collage export and Settings stats run through Activity's `Operation` (print drops failed renders silently) | Worth exploring | **parked** (owner, 2026-12-13); accepted (owner, 2026-12-12); silent print failures first, reuse Activity's `Operation`, incremental; review the overlap with parked 34 | | `src/window/print.rs`, `src/collage/editor.rs`, `src/settings.rs`, `src/window/activity/` |
| 81 | InfoBar action catalogue with named ids instead of constructor positions | Worth exploring | **parked** (owner, 2026-12-13); deferred until there is a practical need (owner, 2026-12-12); when scheduled: stable action identities, existing toolbar preferences and appearance preserved | | `src/infobar.rs` |
| 82 | Album appearance preferences beside `albums/` instead of in Settings | Speculative | parked indefinitely (owner, 2026-12-12): insufficient architectural benefit | | `src/settings.rs`, `src/albums/` |
| 83 | RAW compatibility: Nikon High Efficiency★ NEF (Z5 II) develops under Scene2 instead of falling back to the camera JPEG | Worth exploring | **parked** (owner, 2026-12-13); not started; found by RAW Stage 1.6 (12 owner portraits unusable for validation); outside Stage 1.6 scope | | `third-party/rawler/src/decoders/nef*`, `src/thumbnail/raw_source.rs` |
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
