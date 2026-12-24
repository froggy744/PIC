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

## State (2026-12-24)

- **v1.0.9 released 2026-12-24** (tag on `a906108f`), with AppImage, Flatpak, .deb, .rpm and Arch packages; the website points to it. `main` carries the test version `1.10.0-alpha`. The unpublished `v1.0.9-alpha` draft and its tag were deleted. v1.0.8 was released 2026-12-20 (tag on `61e52df2`).
- **GitHub issues (2026-12-22):** #309 to #316 are closed; #313 (slider colours) by decision, the sliders keep their thin strokes, no code change. Open: #240 (video and plugins, a request for later).
- **Released in v1.0.9:** all the work after v1.0.8. Write-ups in [`STATUS-completed.md`](STATUS-completed.md): `grep -n "after v1.0.8\|Edit Tools round"`. The Edit Tools commits say candidates 98 to 101, numbers other work already had: refer to that round by name.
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
| 107 | Edit session change: one module decides what follows an edit (controls, history, selection, preview); the sequence is written 9 times | Strong | merged 2026-12-24 (`88c9f1f1`..`dff84a8a`) | `src/edit/edit_change.rs`, `editor.rs`, `undo.rs`, `controls.rs`, `mixer_ui.rs`, `grading_ui.rs` |
| 108 | Canvas zoom: Fit, manual and 1:1 in one module that always tells the zoom slider; leaving 1:1 is written 7 times. Reset, Crop and rotate did not tell the slider (confirmed by a test, fixed); nor did Undo of a crop (fixed). The slider now reaches 200% on photos much larger than the canvas | Strong | merged 2026-12-24 (`88c9f1f1`..`dff84a8a`) | `src/edit/editor.rs`, `zoom.rs` |
| 109 | Layer canvas: one hit test, one selection handover and cancellable drags for Text, Overlays and Draw (not placement: 35). Left apart on purpose: Draw keeps its own drag state and pointer. A dragged text or image moved only its handles on the GPU canvas (confirmed by a test, fixed) | Strong | merged 2026-12-24 (`88c9f1f1`..`dff84a8a`) | `src/edit/overlays_ui.rs`, `text_ui.rs`, `draw_ui.rs`, `editor.rs` |
| 110 | Crop workspace: start, shape, apply, cancel and clear in one module (after 107 and 108). Crop Again did not return to Fit (fixed) | Worth exploring | merged 2026-12-24 (`88c9f1f1`..`dff84a8a`) | `src/edit/crop.rs`, `editor.rs` |
| 111 | Editor Escape: one ordered list of what it cancels. Escape during a Draw stroke asked to close the editor (confirmed by a test, fixed) | Worth exploring | merged 2026-12-24 (`88c9f1f1`..`dff84a8a`) | `src/window/key_dispatch.rs`, `src/edit/editor.rs`, `draw_ui.rs` |
| 112 | One module opens a library, at startup and on a switch: `LibraryCatalogue::read` (all that can fail, before the old library is touched), then `open`. Fixed, both confirmed by a display test: a library left in an album reopened on Recently Added after a switch (since `d824b754`); a switch that failed on reading the folders left the old library shown with the new one active | Strong | done 2026-12-24, on `main` | `src/window/library_opening.rs`, `build.rs` (startup, `switch_library_slot`), `src/db/libraries.rs`, `photos.rs` |
| 113 | One owner for when the gallery takes a new width (sidebar drag, hover, pin; Properties drag, slide). Confirmed by a display test and fixed 2026-12-24 without the refactor: Photo Wall laid itself out 7 to 15 times during overlapping slides and the header's Show sidebar slide, now once at the end (each panel has its own hold, `SlidingPanel`; Show sidebar takes one too) | Speculative | bug fixed 2026-12-24, on `main`; the refactor is not started | `src/grid/photo_wall.rs`, `src/window/build.rs`, `layout.rs`, `layout_settle.rs` |
| 114 | The Workspace session carries the whole editor visit (viewer photos, page, scroll, saved copy), not only the route; extends 21. No bug found (2026-12-24, by reading): the route is `Viewer` only when the viewer's photos were taken in the same open, so closing cannot fall through to the gallery. Tidying only | Speculative | investigated 2026-12-24; not started | `src/window/build.rs` (`edit_open_slot`), `workspace_session.rs`, `workspace_session_widgets.rs` |
| 115 | Date browser session: one way in, one way out. Bug confirmed by a display test and fixed 2026-12-24 without the refactor: after a library switch, All Photos opened in the date browser on the old library's month (`date_browser_resume` is now cleared by the switch) | Speculative | bug fixed 2026-12-24, on `main`; the refactor is not started | `src/window/build.rs`, `layout.rs`, `toolbar.rs`, `date_browser.rs` |
| 116 | Folder import intake: one excluded-folder check and dialog for local, network and card imports (`ImportSource::import`). Fixed: a card import into an excluded folder copied the files, then finished with 0 photos and no message; PIC now asks to restore the folder | Worth exploring | done 2026-12-24, on `main` | `src/window/local_import.rs`, `build.rs` |
| 117 | One owner for "the gallery is moving". Fixed, both confirmed by a test: a plain wheel scroll in All Photos never settled, so tiles went on keeping another photo's picture as a stand-in; the background workers read their own thread's copy of the flag and never waited for scrolling (skipped quality upgrades are now requested at the settle) | Strong | done 2026-12-24, on `main` | `src/grid/motion.rs`, `src/window/scroll_motion.rs`, `scroll_motion_widgets.rs`, `src/thumbnail_display.rs` |
| 118 | Retired the legacy Folder list (`PICASA_LEGACY_FOLDER_LIST=1`) and the orphan `grid/grid.rs`, about 3,700 lines. Every grouping uses the sectioned surface. Fixed, found by the ported display test: each window resize that changed the columns moved a grouped Grid up by up to a row | Strong | done 2026-12-24, on `main` | `src/grid/`, `src/window/build.rs`, `library.rs`, `layout.rs` |
| 119 | One **viewport restore** for every retry that puts a photo, heading or scroll position back once GTK has laid out the content: nine loops with their own limits and cancel rules became one. Newest request wins, and a scroll by the user now ends every one of them (before, only the viewer's return on the sectioned surface): a refresh of a large folder no longer pulls the view back from where the user scrolled meanwhile. `show_from_top` stays apart: it waits for photos and layout, not for a place | Strong | done 2026-12-24, on `main` | `src/grid/viewport_restore.rs` |
| 120 | One **surface layout** that Grid and the walls both answer: a photo's place, the photo at a height, what is in view, the neighbour above or below, a page further. Grid's arithmetic was written out in seven places. Confirmed and fixed: when a scan finds a photo's real size, Masonry now makes room for it as Photo Wall did. `refresh` still draws the two differently, and scrolling to a photo (`wall_scroll_to`) stays apart | Worth exploring | done 2026-12-24, on `main` | `src/grid/surface_layout.rs`, `photo_wall_layout.rs` |
| 121 | One **zoom settle**: how a thumbnail eases to its new size, for All Photos, grouped Grid and the walls. Same times, start sizes and easing as before, now with exact expected values in a table test. Turning zoom animations off during a zoom now ends it at full size on the grouped Grid instead of leaving thumbnails part-scaled | Worth exploring | done 2026-12-24, on `main` | `src/grid/zoom_settle.rs` |
| 122 | **Missing photos**: one module decides what becomes of photos a complete scan did not list, for local and network scans. Fixed, each with a test: a folder that cannot be read (or lists names without access) keeps its photos and no longer stops the refresh; a share that answers but lists no photos changes nothing and says so. A gone photo with edits, marks, tags or an album place is hidden with that work instead of deleted, and comes back with its file (owner, 2026-12-24). An imported folder that is gone from connected storage is kept until the user removes it | Strong | done 2026-12-24, on `main` ([review](architecture-review-2026-12-24-import-scan.html)) | `src/scanner/missing_photos.rs` |
| 123 | **Card copy** leaves the import dialog: a module without GTK owns duplicates, names, errors and the end result. Fixed, each with a test: importing a card again copied the second of two same-named photos each time (a duplicate is now found under any name in the import folder, not in its subfolders); one unreadable file ended the import and the photos copied before it were not added to the library. A copy appears whole or not at all and never replaces a file; a full disk stops the import and says so | Strong | done 2026-12-24, on `main` | `src/card_copy.rs`, `src/sd_import.rs` |
| 124 | One rule for what a scan takes in: the folder skip list was written three times (one copy unreachable, now deleted), RAW+JPEG pairing twice. No behaviour change. Open for the owner: a user's own folder named "cache" or "previews" is skipped without a message | Worth exploring | done 2026-12-24, on `main` | `src/scanner/intake.rs` |
| 125 | Photo metadata reading left the scanner: moved only, with its tests; five other modules use it | Worth exploring | done 2026-12-24, on `main` | `src/photo_metadata.rs` |
| 126 | A scan reports its own end: exactly one `Finished` or `Cancelled`, always last, also after an error or a crash in the scan; `spawn_tagged_scan` only adds the generation. Fixed with it: an excluded network folder was reported as 1 failed | Speculative | done 2026-12-24, on `main` | `src/scanner.rs`, `src/scanner/progressive.rs`, `src/window.rs` |
| 127 | Moved photos keep their row, and so their edits (inside 122): renamed or moved in one imported folder, between two in either refresh order, on a share, or with the imported folder itself once it is added again. A match needs equal size, modified time and file type, and only one candidate; the path, then the name, choose between several, and an unclear case is never guessed | Strong | done 2026-12-24, on `main` | `src/scanner/missing_photos.rs` |
| 128 | **Scan catalogue**: one module writes a scan to the database, for local folders and network shares. Fixed, with a stress test that failed before: a network scan ended with "database is locked" (SQLite 517) when something else saved between its read and its write; a scan now takes the write lock first and waits up to 30 s for it, on its own thread only. A local import no longer recounts the whole library every 32 photos: new photos are added up, and a full recount takes at most about a twentieth of the time (not measured on a large library) | Strong | done 2026-12-24, on `main` | `src/scanner/scan_catalogue.rs` |
| 129 | **Folder scope**: one exact rule for a path inside a folder, in Rust (`path_is_inside`) and SQL (`inside_sql`), with one table test for both. Fixed: `/p/my_photos` and `/p/my-photos/2020` (also `50%`, or names that differ only in capitals) both stay imported roots | Worth exploring | done 2026-12-24, on `main` | `src/db/folder_scope.rs` |
| 130 | "In Trash" and "removed from the library" are two states (`db::Hidden`, column `photos.hidden_by`; `trashed = 1` stays the one mark queries ask). A photo restored from the Trash is shown again with its edits, before or after a refresh; another file saved in its place is a photo of its own; a photo taken out with Remove from Library stays hidden (owner, 2026-12-24). Rows hidden by older versions have no reason and stay hidden while their file is there | Worth exploring | done 2026-12-24, on `main` | `src/db/settings.rs`, `src/scanner/missing_photos.rs` |
| 131 | **Library arrival**: one module brings a library in (create, open a chosen file, restore a backup) for Settings and the recovery window at startup; the rule was in five GTK callbacks. Fixed: one of PIC's own backups could be opened in place as the live library, and pruning later deleted it (opening one now restores a copy, and pruning leaves a backup that a library already lives in); any SQLite file got PIC's tables (a file that is no PIC library is refused, unchanged); the recovery window ended without a message when its choice failed or was cancelled (it asks again) | Strong | done 2026-12-24, on `main` | `src/db/library_arrival.rs`, `src/library_recovery.rs`, `src/settings/database.rs` |
| 132 | **Catalogue write**: `db::write`, the one way to begin a save of several steps (write lock first, then the reads), moved from the scanner into `db` and used by every save. Fixed, with a test that failed before: during a scan, saving a collage again, tagging several photos, deleting several albums and making Time blocks albums were refused with "database is locked". Adding or removing one tag is now one save too | Strong | done 2026-12-24, on `main` | `src/db/core.rs` |
| 133 | **Database snapshot**: one copy routine for manual backup, automatic backup and restore. Fixed: a backup made during a scan could start again after every save and not end (159 restarts in 8 s in a scratch database; one held read now fixes the moment it copies); a failed copy left its `.db.partial`, which blocked a retry under that name; a restored copy was not checked | Worth exploring | done 2026-12-24, on `main` | `src/db/database_snapshot.rs` |
| 134 | **Scan memory**: what a scan remembers about a folder (its storage, the newest photo) has a table of its own and goes with the folder's row, instead of settings keyed by folder id. Fixed, with a test that failed before: after Clear all, a new folder got an old folder's id and with it the record of another drive; with that drive not connected, adding the folder was refused ("is the drive mounted?"). Leftovers in existing libraries are dropped when the library opens | Worth exploring | done 2026-12-24, on `main` | `src/db/scan_memory.rs` |
| 135 | **Network import job**: `db/network_import.rs` is the only file that reads or writes the job's tables (the scan catalogue, the progressive scan and missing photos had 9 statements of their own) and the only one that names its states. Moved only, no behaviour change; the states got no Rust type, since nothing outside the file sees them now | Speculative | done 2026-12-24, on `main` | `src/db/network_import.rs` |
| 136 | **Viewer zoom**: Fit, a scale or 1:1 in one module for the wheel, keys, slider, 1:1 and resize, as 108 did for the editor. Fixed, with a display test that failed before: Shift or Ctrl with + and - did not move the slider, left the photo soft and went below Fit; Ctrl+0 left the 1:1 button on; stepping to another photo now puts the slider back to Fit. The viewer's own arrow and digit keys are gone, the window always took them first | Strong | done 2026-12-24, on `main` | `src/lightbox/zoom.rs` |
| 137 | **The pane shows its photo**: one `show` with one end instead of a 20-argument function with seven callers. Fixed, with display tests that failed before: a photo at Fit stayed soft when the window grew (Compare's own workaround is gone); an edit or refresh while a photo loaded could leave the arrow keys and the wheel dead | Strong | done 2026-12-24, on `main` | `src/lightbox/show.rs` |
| 138 | **Viewer textures**: one identity for a photo's pixels and one store for Fit, zoomed and 1:1 pictures, where five callers each compared path, time, size, turn and edit by hand | Strong | done 2026-12-24, on `main` | `src/lightbox/textures.rs` |
| 139 | **Viewer visit**: open, closing or handing over is one value instead of two flags and a counter, and one `stop_work` replaces three copies of the clean-up | Worth exploring | done 2026-12-24, on `main` | `src/lightbox/visit.rs` |
| 140 | **Viewer opening**: the opening animation moved out of the 600-line open function into its own module with a pure, tested path. Fixed, with a display test that failed before: stepping or refreshing during the animation left the photo invisible | Worth exploring | done 2026-12-24, on `main` | `src/lightbox/opening.rs` |

## Saved for later (owner, 2026-12-23)

Ideas and open checks after Find Similar Photos and Duplicates. None is started; each waits for the owner to ask.

- **Auto white balance (after v1.0.9):** an Auto button beside Pick in Tools > Colour > White balance. It measures the nearly grey parts of the photo (as `apply_auto_color` in `edit/render.rs` does) and moves the Warmth and Tint sliders, in one Undo step; with almost nothing grey it says so and changes nothing. Not a match of the R, G and B histograms: that removes real colour from sunsets, skin and grass. Test on real portraits first. Then decide whether Filters > Auto Colour should do the same; old edits that use it must stay as they are.
- **Stack versions:** show a photo's versions as one thumbnail in the gallery, opened on request.
- **Mark the best version:** choose one version as the one to show and keep.
- **PIC Trash on network shares (after v1.0.9):** NFS and SMB have no Trash (`Operation not supported`; checked 2026-12-23 on the owner's server, whose settings are fine), so Delete is greyed out there until Settings > Folders allows it, and then erases for good after a question (`delete_setting.rs`, `plan_delete` in `window/photo_actions.rs`). Idea: move them to a "PIC Trash" folder on the same share, so they can be put back. PIC never writes in photo folders, so the owner must agree first. Overlaps parked 89.
- **Find Similar in a large library:** 0.2-0.5 s per comparison, two or three per search, with 212,932 photos of which about 2,700 had thumbnails. The first search of a session with many more thumbnails is not measured.
- **Folder count after Delete:** in a made-up test library the sidebar's folder row still said 8 after 4 of 8 photos were trashed, while All Photos said 4. Seen once, not investigated.
- **Leaving a search:** clicking the sidebar row that is already selected does not end a search (any search, not only similar photos); Escape does.
- **My Presets:** sharing as files, strength of a whole preset. For imported Lightroom presets: the brightness part of colour grading, the parametric curve, deleting many at once.

## Open follow-ups (not release blockers)

- **Native package dependencies (2026-12-24):** `scripts/build-native-packages.sh` now adds `gsettings-desktop-schemas`, `libegl1` and `libgles2` (and their Fedora and Arch equivalents); the published v1.0.9 packages lack them. Mention it in the next release notes. Without the schemas, on Wayland, `gtk-xft-dpi` is -1, libadwaita's `sp` widths become 0 and restoring the compact sidebar divides 0 by 0 (`attempt to allocate AdwBin ... with width -2147482283`). With `libegl1` but no `libgles2`, PIC stops at startup (`Couldn't open libGLESv2.so.2`). Not tested: a full Ubuntu desktop.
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

## Making a release

Only when the owner asks for a release by name. The release stays a draft, invisible to the public, until every file is uploaded and tested. Used for v1.0.8 and v1.0.9. `X.Y.Z` is the version.

**Before you start:** at least 14 GB free on `/home` (the Flatpak export stops below 3% free), `nfpm` in `PATH`, rootless `podman`, and `gh` signed in.

1. **Notes.** `docs/releases/vX.Y.Z.md`: compare with `git log vPREVIOUS..HEAD` and add what users will notice; leave out bugs that no released version had. Look for the owner's screenshots in `examples/` (gitignored) first; crop them to the window, save as JPEG in `screenshots/vX.YZ/` and link them through `raw.githubusercontent.com/.../main/`.
2. **Release commit.** Version in `Cargo.toml` and `Cargo.lock`; "New in vX.Y.Z" in `README.md`; "Latest release notes" in `docs/README.md`; a `<release>` entry in `resources/io.github.froggy744.PIC.metainfo.xml` (check: `appstreamcli validate --no-net`); remove "coming in" and "draft" wording (`git grep -i "coming in vX"`). Message ends with `[skip ci]`.
3. **Test gate.** `cargo test --locked -- --test-threads=1` on that commit must pass: the GitHub build skips the tests.
4. **Tag and draft.** Push `main`, then `git tag vX.Y.Z` and push the tag. `gh release create vX.Y.Z --draft --verify-tag --title "PIC VX.YZ — Rediscover your photography." --notes-file docs/releases/vX.Y.Z.md`.
5. **AppImage, on GitHub** (about 11 to 15 minutes): `gh workflow run appimage-release.yml --ref vX.Y.Z -f release_tag=vX.Y.Z`. It attaches the AppImage and its `.zsync` to the draft. Never publish an AppImage built on Fedora: it needs a newer glibc.
6. **Flatpak, here, at the same time** (about 12 minutes): `./scripts/PIC-build-linux-one-script.sh local --flatpak-only </dev/null`. The bundle lands in `dist/`. If only the export fails on disk space, see "Flatpak export" below.
7. **Check the AppImage.** Wait until the workflow run itself is finished, `gh release download` it, then `scripts/check-appimage.sh --release --tag vX.Y.Z <AppImage>`.
8. **Native packages** from that AppImage: `./scripts/build-native-packages.sh --appimage <AppImage> --version X.Y.Z --dist dist/vX.Y.Z-packages`, then `./scripts/test-native-packages.sh --packages dist/vX.Y.Z-packages`. It must end with "All packages passed"; look at the screenshots in `reports/package-tests/`. Details: `docs/build/linux.md`, ".deb, .rpm and Arch packages".
9. **Upload** the Flatpak and the three packages with `gh release upload`. There must be 6 files; compare their sha256 with the local ones (`gh release view vX.Y.Z --json assets`, field `digest`).
10. **Publish:** `gh release edit vX.Y.Z --draft=false --prerelease=false --latest`. This starts a second AppImage build that would replace the tested file: cancel it at once (`gh run list --workflow appimage-release.yml --event release`, `gh run cancel <id>`), then compare the sha256 sums again.
11. **Website:** see "Per release" under Website above. Check that all download links answer 200.
12. **Afterwards:** update "State" in this file, commit and push with `[skip ci]`.

**Test versions:** PIC's update check and the AppImage managers read GitHub's latest release, so they never offer a pre-release or a draft.

**Flatpak export:** when the build finished but the export failed with `min-free-space-percent`, do not rebuild. Use a repo on a disk with space (`/tmp` is in memory):

```sh
B=.flatpak-builder/pic-build-work/build-dir
flatpak build-export --exclude='/lib/debug/*' --include=/lib/debug/app /tmp/pic-flatpak-repo $B
flatpak build-bundle /tmp/pic-flatpak-repo dist/PIC-X.Y.Z-<commit>-x86_64.flatpak io.github.froggy744.PIC
```

`<commit>` is the first 10 characters of the release commit, as in the AppImage's name.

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
| `photo_wall_view_toggle_keeps_selection_and_grid_scroll_context` | `photo_wall_tests.rs` | 2026-12-20, `a2e5bab6` | |
| `print_dialog_options_drive_the_extras_and_preview` | | `cded0632` | "Page Size row missing": the dialog has no row of that title |
| `full_window_can_resize_narrow_and_restore_sidebar` | `responsive_tests.rs` | 2026-12-22, `6bda4c73` | varies per run: the window stops at about 1060 or 1208 px when 960 is asked for, or at about 835 px for 600 |
| `windowed_sidebar_slides_for_pin_hover_peek_and_breakpoint` | `immersive_tests.rs` | 2026-12-22, `6bda4c73` | "narrow hides the drawer": the last part asks for a 960 px window; the slides before it pass |
| `editor_toolbar_has_tool_tabs_and_sidebar_keeps_crop_workspace` | `editor.rs` | 2026-12-24, `d539c617` | the filter tiles sit in four columns at the default width, three expected |
| `standard_index_controls_preserve_size_and_sort_after_refresh`, `metadata_panel_theme_layout_and_close_reopen` | | before Smart Albums | |

Other checks:

- `PIC_GUI_SUITE=browse-navigation scripts/test-gui.sh`: 5 of 16 checks fail (2026-12-10): Browse folder Home/End and Ctrl+Up/Down, Page Up/Down across folders, Photo Wall and Masonry folder Page Up/Down, Grid folder view switch (`saved=missing`). The owner checked this browsing by hand and it works; closed.
- `cargo fmt --all -- --check` reports differences in 17 older files (2026-12-22). Keep new code formatted; do not reformat those files in passing.
- Runtime noise, not bugs: transient `canvas=0x0` during collage init; obsolete lightbox decodes cancelled during fast scroll; RADV "not conformant" Vulkan warning on Fedora/AMD; build warnings from deprecated GTK APIs; `grep: libpcre2-8.so.0: no version information available` when the AppImage is started from a terminal.
