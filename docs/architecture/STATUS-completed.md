# Architecture review history (completed)

The history behind [`STATUS.md`](STATUS.md), which tracks open and parked work: review decisions of rounds one to seventeen, owner requests and fixes. It also holds the write-ups of parked and rejected candidates. Newest first down to round nine; older rounds follow in no strict order. Sections keep the wording of their day, so one may still say "not merged" for work merged later: the candidate tables have the final state.

Do not read this file whole. `grep -n '^##' docs/architecture/STATUS-completed.md` lists the sections; for a candidate, grep `· <topic>` or `| <number> |`.

### 92 · Contact sheet (parked, saved for later 2026-12-14; moved from STATUS.md 2026-12-20)

Contact sheet (owner feature request): a photographer's contact sheet of the selected photos (or the current folder/album when nothing is selected) as a grid over several pages, with a caption under each photo (filename, date, rating, shutter/aperture/ISO/focal length), a page header (title defaulting to the folder or album name, date) and "Page 1 of N"; cells reuse the collage border and gap. Built on Print's page machinery (paper, orientation, multi-page preview, rendering through `apply_recipe`), not the collage engine (one free-form canvas). PDF through GTK's "Print to File", no new dependency.

State: saved for later (owner, 2026-12-14), not started. Open decisions: (1) entry point: a "Contact Sheet…" Info bar button beside Print (proposed), a layout inside the Print dialog, or another menu; (2) output: Print/PDF only, or also save pages as JPEG/PNG through the collage export encoder; (3) the caption fields. About half a day to a day.

### RAW Auto shown in Tools (2026-12-23, owner request)

RAW Auto leaves the sliders at zero, so Tools gave no sign that it was on, while Reset adjustments removed it. LIGHT now starts with its strength (the same value as Auto strength in Filters) and a read-only line with what it chose (`controls.rs`, `ToolsRawAuto`); both show only while the edit has an area tone. The chosen values are not slider values: they act by area.

### 102-106 · Edit > Filters: styles, tiles, looks and stages (2026-12-23)

Review round of 2026-12-23, scoped by the owner to Edit > Filters; the owner asked for all five.

| # | Candidate | Owning module |
|---|---|---|
| 102 | One owner for what a style contains: every `EditRecipe` field is in one part, and a new one does not compile without | `src/edit/recipe_parts.rs` |
| 103 | One module draws every style tile. Removed: the CPU and OpenGL filter tile renderers, `decode_tile_base`, the float upload of `LiveGpuCanvas` | `src/edit/style_tiles.rs` |
| 104 | One table for the built-in filters, film grain included | `src/edit/filters.rs` |
| 105 | One value for the chosen look instead of three click handlers | `src/edit/look.rs` |
| 106 | Each slider names its stage; `before_mixer` and `display_stage` follow the table | `src/edit/adjustments.rs` |

- **Decided:** Paste Edits still takes RAW Auto's area tone to another RAW and presets still leave it out. The filter formulas stay written twice (Rust and GLSL): sharing them may shift pixels, so it is a step of its own.
- **Behaviour changes:** built-in filter tiles follow the edit, the rotation and Undo (they kept the edit from when the editor opened), start when the Filters tab is first shown instead of with the editor, and leave out layers; a failed tile is tried again. Original is no longer marked together with B&W or Sepia after Undo. Taking B&W or Sepia off by a second click puts Intensity back to 100 %, as it did for the other filters.
- **Checked:** every filter's names, settings and rendered pixels, and the recipes of both stage functions, identical before and after. GL against CPU: `gtk_gl_area_single_looks_match_cpu`, `gtk_gl_area_matches_cpu_reference_at_native_pixel_size`.

### On `main` after v1.0.8: similar photos, duplicates, presets, RAW noise (2026-12-23)

Owner requests, committed straight to `main`. What is still open is in `STATUS.md` under "Saved for later".

- **Find Similar Photos** (`47b0b9dc`, `1204f64b`; `src/similar.rs`): in the photo menu. Versions (same camera, capture second and file number) first, then look-alikes (a 512-bit fingerprint of the cached thumbnail; on real thumbnails 99.9 % of 1,246 version pairs matched, against about 1 in 28,000 unrelated pairs). Shown as a search that no filter narrows, in Grid with the whole photo, in two sections, with name, type, size, save date and location under each.
- **Duplicates** (`47b0b9dc`, `ac207d7b`; `src/duplicate_files.rs`): a Files choice. Files are read in full before they count as the same; a JPEG is compared without its embedded text, so one exported twice matches. Share files are compared with each other only. **Select Extra Copies** leaves the copy worked with (edited, favourite, rated, in an album), otherwise the oldest, and never selects one with its own edits or in an album the kept one is not in.
- **Heading above the grid** for both (`src/window/result_heading.rs`): looking, what was found, what could not be compared.
- **Fixed on the way:** a reused tile's tooltip named the photo it held before, or was missing; captions stayed hidden on tiles last used in a wall layout (also History's edit dates); selecting many photos at once scrolled the grid to the last one.
- **My Presets (2026-12-23; owner tried it: worked):** save, apply, rename, update and delete styles in Edit > Filters; Apply Preset in the photo menu.
- **Import Lightroom presets (2026-12-23, owner request):** Imported section in Edit > Filters (`edit/lightroom.rs`, `presets::import_lightroom`, column `edit_presets.imported`). 104 of the owner's 117 preset files came in; 10 had nothing PIC can use and 3 were no presets. Slider numbers are taken over one to one. On three Z 5 portraits, with exposure, white balance and contrast fitted, the mean colour difference to the owner's Lightroom exports was 3.2 to 4.2; as imported it was 19 to 25, because PIC develops these photos about 1 EV darker. Halving the mixer's hue changed nothing visible.
- **RAW Noise Reduction (2026-12-23; owner tried it: very good):** new Detail slider for Scene2 RAWs (`develop/denoise.rs`); 0.40 is the strength the owner tuned. A cleaned and a plain frame are kept together up to 640 MiB (`cache::PAIR_BYTES`); larger photos demosaic again when the slider moves.
- **Edited RAW thumbnails (2026-12-23, on `main`; owner tried it: works):** the photostrip, Home, album covers, Coverflow, collage placeholders and the screensaver put a Scene2 edit's RAW stage on the camera JPEG (blown out). They now ask `thumbnail::edited_source`, as the gallery does; `photostrip::thumbnails_landed` reloads the strips. Home keeps the stored thumbnail (at most 640 px) for these photos instead of a sharp preview.
- **Updates (#309):** closed by the owner (2026-12-22). The notice was seen in the AppImage and the `.rpm`; AppManager, Flatpak, `.deb` and Arch were not tried separately. Test packages of an unreleased version must not use the coming release's number: `1.0.8-alpha` was packaged as `1.0.8-1`, so the real 1.0.8 did not count as newer.

### On `main` after v1.0.8: sidebar switch, search field (2026-12-22)

Owner requests, `db25292d`..`d6fe936f`, straight to `main`.

- **Full and compact trade places** (`db25292d`): the photos' left edge was the sum of two widths with two owners. The rail switched at once while AdwOverlaySplitView animated the full sidebar, so the photos jumped and a grey gap showed. `SidebarRow` (`src/window/sidebar_row.rs`) now holds both: the rail takes its width from the same spring, started in the same call, and the two pages cross-fade in place. Turning around half-way continues from where the edge is; a hidden sidebar lets the rail slide in alone. The headers keep serving the full sidebar until the rail has arrived (`SidebarWidgets::header_scene`), so nothing moves up or down with window buttons on the left. Also: the header's sidebar button fades in, the compact PIC title is level (an iDark section-heading margin), and the rail says "Favourites".
- **Window buttons on the left** (`66ce41e1`): the rail's own PIC title faded in where the buttons belong and was swapped for them in one frame, with a jump of the search field. The title now stays away, `SidebarRow::hold_corner` paints the buttons and the switch beside them still at full strength, and the search field glides through the header change.
- **Compact titles** (`d6fe936f`): below 90 px they were switched off in one frame. `RailLabels` (`src/window/rail_labels.rs`) fades them while their line folds away (200 ms). The buttons have a minimum height, so each row's height is driven along, or the lower icons would go up and then down again.
- **Search field and the keyboard** (`8a3e6277`): a clicked sidebar button took the keyboard and left with its panel, and GTK focused the next field, Search. The buttons no longer take focus on click, and `release_leaving_focus` lets go before a page or button leaves.
- **Search rests in Edit and Collage** (`ab2fd393`): a query there filtered the hidden gallery, and from the Library it would switch pages under the open editor. One Escape now leaves the field even with suggestions shown.
- Tests: `the_rail_titles_fold_away_and_back_while_it_is_dragged`, `compact_and_full_sidebar_share_one_moving_edge` (both: set `PIC_SIDEBAR_FRAMES=<folder>` to save the frames), `the_editor_and_the_sidebar_leave_the_search_field_alone`, `the_search_field_rests_in_the_editor_and_escape_leaves_it`. Collage uses the same check as Edit but has no test of its own.

### On `main` after v1.0.8: photostrip slide and glide, navigator (2026-12-22)

Owner requests, committed straight to `main` (`502e4dcb`, `c4770545`).

- **Slide** (`502e4dcb`): the switch (Shift+T, the InfoBar button, Settings) slides the strip in and out with the sidebar's spring, in the viewer, Compare and Edit, and the photo makes room along with it. Opening a photo, full screen and Immersive Mode stay instant. Owner: `Photostrip::reveal` and `SlideLayout` in `src/photostrip.rs`; the viewer's margin in `src/window/viewer_photostrip.rs`.
- **Glide** (`502e4dcb`): the strip and the current photo's outline follow one spring that keeps its speed between steps (`Spring`, `Motion`; `FOLLOW` sets how fast). A fixed-length animation restarted at every step and jerked under quick stepping. The mouse wheel over the strip glides too; a touchpad follows the fingers.
- **Navigator popping up at Fit** (`502e4dcb`): at Fit the photo follows its canvas one frame late, so while the strip slid in it counted as zoomed and the navigator and the panning hand flashed. The viewer now shows neither at Fit (`Navigator::set_at_fit`). Edit's Fit cannot overflow.
- **Navigator's place** (`c4770545`): always at the bottom right. It used to step to the top right over the photo's corner and stay there, also for the next zoom. Now it fades over that corner and is solid under the pointer. Later the same day the owner had the fade removed: it is solid everywhere. Its tooltip, which covered the box to drag, is gone too.
- **Checked:** the owner tried the slide, the glide and the pop-up fix. The fade is covered by a unit test of its rule only. Display test `the_strip_follows_the_viewer_and_leaves_room_for_the_photo`.

### On `main` after v1.0.8: keyboard shortcuts (#316, 2026-12-22)

Owner request, committed straight to `main` (`27466042`).

- **Rule:** PIC's own shortcuts are Shift with one key, so plain letters stay with search and plain digits with ratings. No shortcut needs Ctrl+Shift. The full list is in the issue and in Settings.
- **New:** Shift+E/X/P/F/S (Edit, Export, Print, Favourite, Settings), Ctrl+Z and Ctrl+Y in the editor, and Ctrl+C / Ctrl+V to copy and paste a photo's edits in the gallery, the viewer and Compare. Immersive Mode, viewer zoom and Compare's swap, sync and side moved to Shift.
- **Search field:** Escape or a click elsewhere leaves it; it used to keep focus and take the rating digits as typing. Digits also rate in the editor.
- **Settings > Keyboard shortcuts** lists every key; a test compares its Shift letters with the ones the window answers.
- **Owners:** `src/window/key_dispatch.rs` (which command a key means), `src/window/shortcuts.rs` (carries it out), `src/settings/shortcuts.rs` (the page).

### On `main` after v1.0.8: photostrip, filter panel, Compare bar, loading dots (2026-12-21 to 22)

Owner requests (#312, #314, #315), `c37ffcdd`..`441c58b1`; branch `feature/photostrip` deleted.

- **Photostrip** (#312; `674198a3`, `44b9f4ad`, `25f0d949`, `782edb60`): a row of thumbnails under the open photo in the viewer, Compare and Edit, with one shared switch (Shift+T, the InfoBar's Photostrip button, Settings > Effects) and one height, 48-160 px, saved per library. It loads only what is on screen, from the thumbnail cache; a RAW is never developed for it. Hidden in full screen and Immersive Mode.
  - *Viewer:* Ctrl/Shift+click picks several photos, which are the gallery selection. A new sort or filter updates the open viewer's list.
  - *Compare:* a click replaces the unpinned side, or the active side while nothing is pinned.
  - *Edit:* a click saves a changed edit and opens the clicked photo on the same tab.
  - Owners: `src/photostrip.rs`, `src/window/viewer_photostrip.rs`, `src/window/edit_photostrip.rs`.
- **Filter panel** (`782edb60`, `2bf89b93`): its pin is kept on a library switch (#314). It opens in the viewer and follows the same pin (#315); unpinning it there keeps it away in the gallery too. Owner: `src/window/metadata_panel_presentation.rs`.
- **Compare bar** (`6501eadb`, `25f0d949`): position, names with pins, stars and heart, Swap, Sync, Original and Done in one bar. The Lock button is gone (the pins do it). Stars and heart leave the bar below 900 px.
- **Loading dots** (`c37ffcdd`, `21856bc2`): four moving dots in the theme's accent colour replace the loading circle; switch in Settings > Effects. Owner: `src/photo_loading.rs`.
- **Dragging in Customise toolbar** (`782edb60`): the window's file drop area refuses PIC's own drags, which ended a GTK warning about the next drag.

### Edit Tools round (on `main`, 2026-12-22)

Owner asked for the Tools tab to read Histogram, Light, Curve, Colour, Colour Mixer, Detail, Presence, Effects, with the missing controls. Fill Light stays in Light. Built on `main`, one part at a time, each pushed on the owner's word. The numbers below are the ones in the commit messages; they repeat numbers of other work (98-100 are also in this file, 101 is also a proposed Library Manager candidate in `STATUS.md`).

- **Order changed by the owner (2026-12-23):** Presence now comes before Detail; Colour reads Warmth, Tint, Vibrance, Saturation; Effects reads Vignette, Grain. Panel only: the order of processing and of saved text is unchanged.
- **Panel** (`ad7e1e7e`): sliders stack in a narrow panel, sections open and close, the curve shrinks.

- **98 · One list of adjustments** (`ca47247c`): `src/edit/adjustments.rs` describes each slider once; storage, neutral, Reset adjustments, the panel and the GPU upload follow it. Stored text of earlier edits is unchanged (test). Smooth is labelled Noise Reduction, key `smooth`.
- **101 · Histogram section with clipping** (`8bfe00a9`): `src/edit/histogram_ui.rs`, counted in `photo_proxy` on the 512 px copy, so tiny spots are not seen. Clipped pixels are not marked on the photo itself.
- **99 · Colour mixer** (`853931e7`, hint in `44434222`): `src/edit/colour_mixer.rs` (values, CPU kernel, GLSL) and `mixer_ui.rs`.
- **100 · Detail stages** (Colour Noise Reduction `44434222`, Texture `014a35ea`, then Dehaze): `src/edit/detail.rs` owns which stages run between Clarity and Sharpen and their order, for CPU and GPU. Clarity and Sharpen keep their own passes. The pass reuse of parked 68 is untouched.
- **Dehaze:** the first detail stage. It estimates haze from the darkest channel on a grid of 96 cells along the longer side, and one haze colour, half way to grey so that grey roads keep no orange tint. The GPU draws both in two small passes and reads nothing back. Strength and slider shape were tuned on three photo crops with haze added; at full strength thick haze is only partly removed, and a clear photo gets darker and more colourful.
- **Checks:** 311 `edit::` tests; GPU against CPU in `dehaze_matches_the_cpu`, `texture_matches_the_cpu`, `smooth_and_vignette_match_the_cpu` and `the_colour_mixer_matches_the_cpu`, on a software renderer. After a shader change the first run of these takes about two minutes.
- **CPU time, 24 megapixels, development build, one run each:** Dehaze 0.6 s (before its final tuning), Texture 1.6 s, Colour Noise Reduction 1.5 s.
- **Open:** dragging these sliders on a full-size photo is not timed on the graphics card.

### On `main` after v1.0.8: Original view, side by side, Compare zoom, RAW loading circle, offline fix (2026-12-21)

Owner requests, built on `feature/original-view`, merged into `main` by fast-forward (`f2528769`..`f6c26a08`, branch deleted), plus `b99527b8` on `main`.

- **Original view** (`f2528769`): an Original button in Edit (hold, or click to keep) and in Compare (original left, edit right). Hides light, colour, filter, effects, text, overlays and drawings; crop, straighten and rotation stay; a RAW is the plain Scene2 develop. View only. Owner: `src/edit/original_view.rs`.
- **Side by side in Edit** (`f2528769`, `db42dd58`): the pane has no zoom of its own; it draws where the canvas's photo lies, so Fit, zoom, 1:1 and pan cannot differ. Steps aside for Crop, turns Original off and disables its button. Owner: `src/edit/original_pane.rs`. The editor's zoom now keeps the photo's magnification when the canvas changes size.
- **Compare zoom** (`4f682693`): the pane that follows a zoom drifted to the middle, because its position was set before its scroll range had grown. `apply_manual_zoom_scale` now publishes the range first for every zoom. Test `ctrl_wheel_keeps_both_sides_on_the_same_place` (real Ctrl+wheel).
- **RAW loading circle** (`f6c26a08`): the viewer and Compare showed it for 1:1 loads only, under the opening animation. Now for any RAW load over 200 ms, larger, white on a dark disc (`spinner.photo-loading`), in Edit too. Later replaced by four moving dots with a Settings switch (`src/photo_loading.rs`).
- **Offline photos** (`b99527b8`): a photo known to be offline was marked Missing without a look at the file when its folder was reachable again. The two offline display tests that failed since candidate 50 pass (one needed its expectation updated).
- **Checked:** 1,545 regular tests before the loading circle, related modules after it; display tests on CPU and software OpenGL; the running app with a D850 NEF.

### Settled notes moved from STATUS.md (2026-12-21)

- **Albums (2026-12-13):** the album card menu has no Delete Album (Delete Albums… in the header covers it; the sidebar row menu has one).
- *1:1 rotation of an edited RAW:* ~1.3-1.6 s per click; left as is (owner).
- Scene2 stays the production RAW process; colour and tone experiments closed 2026-12-12 (owner).
- RAW (#282), deferred: trait consolidation (47 step 3 is in the parked table of `STATUS.md`).

### On `main` after v1.0.8: new RAW Auto (2026-12-21) and update notice at the bell (2026-12-20)

- **RAW Auto looks like the owner's Lightroom look** (owner request, 2026-12-21; the RAW freeze was lifted for this work only). Prototyped outside PIC in three rounds, then built on `feature/raw-auto-area-tone` and merged into `main` by fast-forward (`3791bece`, branch deleted). RAW Auto stores an area tone (recipe key `area`, written only when used) in place of global Fill, Shadows, Highlights and Whites; one **Auto strength** slider fades it. One area map per photo serves every output size; CPU and GPU compile the same formulas. Owner modules: `src/develop/area_tone.rs`, `src/develop/raw_auto.rs`. Lasting decisions: normal sliders stay at zero; no face detection and no new dependency; the pink-highlight fix uses real sensor clipping, not a brightness guess. Checks and limits: `scripts/raw-fixtures/RAW-AUTO.md`.
- **Update notice at the bell** (owner request after #309). "Update available" beside the Activity bell, a dot on the bell, and a closable card with **Get it** at the top of its popover. Closing it clears the dot on Settings too, until the next release. Code: `src/window/operation_progress.rs`, `src/update_check/notice.rs`, `src/css/components/activity_popover.css`. Display test `a_new_release_is_shown_in_the_popover_until_it_is_closed`. Not yet tried in the running app.

### Merged 2026-12-20 for 1.0.8: #310 folder focus and sidebar, #309 updates, #307 tone curves (main)

Built on the development branch `v1.08` and merged into `main` by fast-forward on 2026-12-20; branch deleted. Released in v1.0.8 on 2026-12-20; the GitHub-built AppImage passed `check-appimage.sh --release --tag v1.0.8`, update information included.

- **Owner issue #310 (2026-12-20): folder focus and sidebar**, merged into `main` 2026-12-20, checked by hand 2026-12-20. (1) Photo Wall, Masonry and Honeycomb put a folder chosen in the sidebar at the top of the photos, as Grid does (`wall_scroll_to`); they used to stop with only its heading at the bottom edge. (2) Sidebar rows are rebuilt one way, `sidebar::rebuild::replace_rows` (five paths before): the marked destination, keyboard focus, scroll positions and the scroll-location marker stay. (3) Row menus open from the keyboard (Menu, Shift+F10) and keep their own keys while open; albums are renamed from the sidebar (menu, F2, `win.rename-album`); screen readers are told which sections and branches are open. (4) Selected photos can be dragged from the gallery onto an album or the ALBUMS heading (`grid/photo_drag.rs`, `sidebar/photo_drop.rs`); tested on X11 and native Wayland (`scripts/test-wayland-drag.sh`), including a drop after the album list scrolled and a drag released before it began (GTK issue #8143). (5) An album (or other non-folder view) opens at its first photo instead of the previous view's scroll position (`Gallery::show_from_top`), and an album opened from the Albums page or search scrolls into view in the sidebar. Proposed, not started: one rule for where a gallery destination lands; one scroll rule for the folder tree.
- **Owner request #309 (2026-12-20): updates**, merged into `main` 2026-12-20. (1) The release AppImage carries **Update information** and a `.zsync`, checked by `check-appimage.sh --release --tag`. (2) **Update check** in PIC (`src/update_check.rs`, new dependency `ureq`), which tells but never installs. Not taken up: PIC replacing its own AppImage, and a hosted Flatpak repository. **Tested end to end 2026-12-20** with two locally built AppImages (`main` at `99554f56` plus `874e2782` and `a2e5bab6`, versions 1.0.7.2 and 1.0.7.3, addresses pointed at a temporary public repository), on Xvfb with an empty library: up to date, daily check (saved time set back a day) with the dot on ⋮ and Settings, **Check now**, **Get it**, and `appimageupdatetool` updating 1.0.7.2 to a byte-identical 1.0.7.3 (9.6 MB downloaded), which then ran and said up to date. Right after publishing, a check can still say up to date for up to about a minute (seen twice; probably GitHub's cache). The check sees public releases only, never drafts, pre-releases or private repositories. 1.0.7.1 and older have no check, so the first notice users see is for the release after 1.0.8. The owner saw the notice in the .rpm on 2026-12-20. Still untested: AppManager, and the notice in the Flatpak, .deb and Arch packages.
- **Owner request #307 (2026-12-19): tone curves (RGB, R, G, B), histogram and navigator**, merged into `main` 2026-12-20. New modules `edit/tone_curve.rs`, `edit/photo_proxy.rs`, `edit/curve_ui.rs`, `navigator.rs`. GPU and CPU agree within 1 level for JPEG and RAW with a curve. Zoom in Edit: the slider and +/- keep the view's centre, +/- step by 15% from what is on screen (1:1 included). The viewer's slider already kept the last point under the pointer (`apply_viewport_zoom_anchor`; measured 2026-12-19). Owner confirmed drag and curve smoothness. Fixed after owner report (2026-12-19): with Auto Colour or Auto Contrast on, every drag frame was a full CPU render (1.9 s for 36 MP, debug build); a drag now draws on the GPU and the exact CPU frame follows on release (`live_gpu::gpu_draws_preview`). The shader now has every Tools and Auto setting, so no drag renders on the CPU. Smooth (exact) and Vignette (within 1 level) stay on the GPU after release too. Auto Brightness, Auto Enhance and Auto corrections below 100% Intensity show a GPU draft while dragging and the exact CPU frame on release; their estimates come from the CPU kernel's own code on a small GPU readback (`live_gpu::apply_auto_plans`), taken only when the photo, crop, filter or earlier corrections change. Known limit: with a filter on, a photo sitting on one of Auto Enhance's on/off thresholds can get a different exposure estimate in the draft than in the final frame (seen: 22 levels on a synthetic photo). Zoom flicker fixed after owner recording (2026-12-19): each zoom step drew one frame with the new size at the old scroll position, because GTK's layout places the photo before it changes the scroll range; a zoom now sets range and value before the layout (`zoom.rs`, `CanvasAxis::settle`; the first attempt in `868a5632` left the photo shifted). Ctrl+wheel works in every tab except Crop, and the plain wheel scrolls a zoomed photo in Draw: their handlers sat under the Draw layer.

### Export photo metadata to CSV (candidates 98 + 99, owner request 2026-12-19, main)

Implemented on `main` (2026-12-19). "Export metadata…" in both library menus (Settings › Libraries).
- **98 Metadata export:** `src/db/metadata_csv.rs`, read-only, any present and readable library, trash left out, 22 columns, unknown values blank (rating 0 is written). Catalogues from older versions leave missing columns blank.
- **99 CSV file:** `src/csv_file.rs`, also used by the Operation Report; its output is unchanged.
- **Limits:** GPS is yes/no only (no coordinates in the catalogue); a photo without an EXIF date shows its file date.
- **Same review, not started:** 101 one table for the Library Manager's commands. (100 is in Round seventeen.)

### Round seventeen (2026-12-19): 79 Scan job, 80 print slice, 100 Background job (main)
- **79 · Scan job owns its transitions** (merged into `main` by fast-forward, `46856128`, on the owner's request). Reproduced first: a local import during a network import cancelled it without resume and dropped the queued network folders. Decisions (owner, 2026-12-19): a local or card import goes first and the network import continues after it; a second local import waits; a local import still replaces a refresh, and Activity says so; every import has its own Activity row; Clear Database ends the row ("Stopped · database cleared") and the spinner; Stop, library switching and scan speed unchanged.
  - Owner: `src/window/scan_job.rs` (`ScanJob`, private fields, so nothing else can reset part of a job). `build()`, the scan timer and `ScanView` call its transitions.
  - Also fixed by it: a refresh's folder list replaced a network import queued while the refresh was being prepared; a network folder added right after Stop was dropped.
  - Kept as it was: a network import added during a refresh waits for the refresh and runs in its job and Activity row.
  - Not verified: a real NAS import paused by a local import (no reachable share here; covered by `an_interrupted_import_continues_to_completion` with a fake source).

- **80, print slice** (owner asked, 2026-12-19; merged into `main` by fast-forward, `96f6e3b1`, on the owner's request): a photo that cannot be rendered, or whose worker died, is named in a dialog with its reason (Cancel, or Print the rest; only Close when none is left) and recorded in Activity (`OperationKind::Print`). Every print now has an Activity row for its preparation. Code: `PrintPreparation`, `present_print_failures` in `src/window/print.rs`. Tests: `every_photo_is_printed_or_named_as_failed`, `the_failure_message_names_the_photos`, display test `a_photo_that_cannot_be_printed_is_reported`. The rest of 80 (collage export, Settings stats) stays parked.

- **100, Background job** (owner asked, 2026-12-19; merged into `main` by fast-forward, `8f752848`): `background_job::run(work, done)` (`src/background_job.rs`) replaces ten thread, channel and timer loops in `settings.rs`, `settings/database.rs` and `window/operation_report.rs`. A worker that panics is a failure with a message, so the Operation Report cannot stay on "Exporting…". The availability count keeps its own loop (it reports progress) and now says "Could not update" when its worker dies. Copying a report that fails is printed to the terminal. Test: `a_worker_that_panics_is_a_failure`.

#### Round seventeen: review notes and small fixes (moved from STATUS.md, 2026-12-20)

Review at `main` @ `6980ffee`.
- **79, Scan job:** merged 2026-12-19 (`46856128`), archived. Open: a real NAS import paused by a local import is not verified (no reachable share; covered with a fake source).
- **80, print slice:** merged 2026-12-19 (`96f6e3b1`), archived. The rest of 80 stays parked.
- **100, Background job:** merged 2026-12-19 (`8f752848`), archived.
- **80, print slice, found (since fixed):** `render_and_print` drops failed renders (`.ok()`, then `flatten()`); if all fail, only stderr says so.
- **100, found (since fixed):** eleven worker loops in Settings and the Operation Report. All three in `operation_report.rs` keep polling while the window is open if their worker dies.

Small fixes, merged 2026-12-19 (`0d48859f`): `recount_library` moved into `photo_change_widgets.rs`, so `check-presentation-owners.sh` has no hit; `trash_photos` no longer stops at the first photo that cannot be moved (a network photo, say): the rest go and the dialog names the ones left. Test: `trashing_photos_updates_library_counts`.

### Follow-up records moved from STATUS.md (2026-12-20): 96/97 startup checks, Print sizes, RAW colour and tone

- **Source availability (96/97):** the two startup gaps 97 found are fixed by 96.1/96.2 (checked 2026-12-16 on `main` @ `ecbb28c5`, debug build, Xvfb, FUSE drive, unreachable NFS share): (a) a drive mounted during startup comes online without a later mount event (mount watch now installed at the start of `build()`; mounted before start, right after the first folder read, and after the window was presented: all online in 0.1-0.4 s), now a step of `scripts/appimage-host-check.sh` ("startup mount: root comes online", not yet run on an AppImage); (b) shares are offline (Unknown) from startup and the dead share's probe reports it unreachable ~4 s after launch (`opening_waits_for_local_roots_but_never_assumes_a_share_online`, host check "probe: dead share offline at startup"). Checked 2026-12-16 on the AppImage of `7d5ef10f` (Xvfb, X11, stalled SMB 127.0.0.1:44500, dead NFS 192.0.2.1): `appimage-host-check.sh` PASS on X11 and Wayland (startup mount 0.54/0.44 s); closing through "Close PIC?" while both share probes were in flight exits in 0.05 s, no leftover process; a library switch 1.7 s after start, with library 1's probes in flight, drops their late answers (NFS 5 s, SMB 20 s: no refresh) and library 2 shows its local root online, missing root and share offline. Observed, not a bug in a real library: after that switch PIC opened Library Home, whose Recently Added card never creates a missing thumbnail (it re-reads the cache, 28 misses in 25 s) where the grid does; the seeded test library had no thumbnails. Still not verified: live NFS/SMB recovery (no reachable share; Samba not installed, kernel NFS needs root). Per-file `cached_file_available` in thumbnail requests and the folder statistics dialog still run on the GTK thread.
- *Print* (merged on `main` as `a37821f3`, 2026-12-11): the options dialog shows the cached gallery thumbnails only and renders nothing; Print renders the files at the size each photo prints at (paper ÷ prints per page at 300 DPI, capped at 4000 px: A4 ~3,508 px, 4 per page ~1,754 px with the half-size RAW develop), with a progress window, then opens the system print dialog. Measured live (debug, 24 MP Z 5 NEF, 3 at once): ~2.1 s per NEF at 4 per page, peak ~1.5 GB while rendering. **Still slow for large batches** (53 NEFs ~37 s): the Scene2 "half" develop still demosaics the full sensor (`develop_sensor` ~970 ms). Open: a true half-size Scene2 develop (2×2 Bayer binning), or printing unedited RAWs from the camera JPEG (owner declined for now).
- Color and Tone Candidate 01: **closed 2026-12-12 (owner)**. Stages 1.1–1.6 complete; Stage 1.7 not required, Stage 1.8 not justified. Scene2 stays the production RAW process; no Scene3 candidate is approved. Write-ups: [1.1 baseline](raw-color-tone-stage11.md), [1.2 gamut](raw-gamut-stage12.md), [1.3 exposure](raw-exposure-stage13.md), [1.4 base tone](raw-tone-stage14.md), [1.5 camera profiles and highlight trace](raw-profile-stage15.md), [1.6 combined experiments](raw-combined-stage16.md). Reproduction scripts, fixture provenance and the test-only captures stay in `scripts/raw-fixtures/` and `src/develop/quality_*.rs`. No more tone-curve experiments for now.

### Owner request 2026-12-16: scroll FPS on the Walk library (main)

Measured with the scripted wheel bench (`PIC_SCROLL_BENCH`, `PIC_SCROLL_FRAME_TRACE`) on an isolated copy of the Walk library, then three fixes: `fd998c00` (Honeycomb separator cut into the hexagon mask, zoom 219/350 61-62 → 106-116 fps), `ed9c66ca` (pre-masked Honeycomb textures at every zoom, zoom 100 32 → ~101 fps), `d8a16876` (All Photos keeps stand-in thumbnails while the wheel scrolls, Grid zoom 100 79 → 115 fps). Old/new Xvfb screenshots match; owner checked the live app ("all fast"). Report, runner, real-world checks (fast flicks, 4TBP, cold cache, release) and 240 Hz notes: [`benchmarks/scroll-fps-walk-2026-12-16/`](benchmarks/scroll-fps-walk-2026-12-16/README.md).

### Round sixteen (2026-12-15): 95 AppImage bundle rules, 96 source availability, 97 AppImage host check (main)

All three merged into `main` (95: `8a90ee02`, `7d82f9d3`; 96: `56d29680`, `cc5af222`, `b76317f0`; 97: `9eeb4706`), with the libmount fix `e62b60d2`. Archived 2026-12-16; the row states below are as recorded before the merge.

Review: `mattpocock-skills:improve-codebase-architecture`, scoped by the owner to the three follow-ups of the libmount fix (`e62b60d2`: the Ubuntu-built AppImage's libmount 2.39 broke GLib's mount monitor on Fedora 44, so a drive mounted after start kept its folders' `!`). Report `/tmp/claude-1000/s/470729565514/scratchpad/architecture-review-2026-12-15.html` (scratch). Top recommendation: 96.

| # | Candidate | Strength | State | Branch | Owning modules |
|---|---|---|---|---|---|
| 95 | AppImage bundle rules in one module: one table (bundled: libselinux, libnfs, libsmbclient, dconf, SVG loader; host: libmount, libblkid) feeds the linuxdeploy exclusions, and one verifier (`scripts/check-appimage.sh`, AppImage or AppDir) runs the presence, `jpeg_*` export and GLIBC ≤ 2.39 checks for both the build script and `appimage-release.yml` (today local builds skip the workflow's checks). Includes auditing the other bundled host-coupled libraries (`libvulkan.so.1`, `libwayland-egl.so.1`, `libsystemd.so.0`; none known broken) | Strong | **done** on `refactor/appimage-bundle-rules` (8a90ee02, 7d82f9d3), not merged. Decided: the rules carry a `when` column (`always`, `linked`, `release`) so a local Fedora build keeps today's checks and the Ubuntu-only rules (SVG loader, GLIBC 2.39) stay release-only; the build checks the AppDir (fails early, as before) and the written AppImage (the final linuxdeploy pass can deploy again; a failing file is removed); the workflow's launcher grep and SVG smoke run stay as they were. Evidence: 4243424f release AppImage fails only on libmount/libblkid; a local build gives the same 3,176 files and byte-identical `usr/lib` as e62b60d2. Audit, no new host rows (no evidence of a fault): bundled Vulkan loader 1.3.275 (needed by GTK) enumerates the host RADV RX 7600 and llvmpipe; libwayland-egl (GTK) checked by 97's native Wayland run; libsystemd (Samba, AppStream) no fault seen. Tests: `scripts/tests/test_appimage_bundle_rules.py` (9) | `refactor/appimage-bundle-rules` | `scripts/PIC-build-linux-one-script.sh` (`build_appimage`), `.github/workflows/appimage-release.yml` |
| 96 | Source availability owns probing, caching and refresh: `db::folders` (40 call sites, GTK and scanner threads) probes roots through `cached_source_available` and writes the `FOLDER_AVAILABILITY` global; a cached local "offline" lasts until a mount event clears it, and the library switch reads the cache without a refresh. One module answers "which roots are reachable" (local roots checked each time, as `cached_file_available` already does; network roots from the last off-thread probe), with a scripted test adapter. First step on its own: stop caching local roots | Strong | **96.1 done** on `fix/local-root-availability` (56d29680), not merged: local roots are a plain `is_dir` each check (5-7 us per root in the real app, `PIC_STARTUP stage=folder_availability`), network roots unchanged. Tests: `source_availability_tests` (2; the local one fails on the old code). Real app (dev build, Xvfb, FUSE drive): cold start `!`, mount clears it in 0.43 s, unmount restores it in 0.41 s. 96.2 **done** on `refactor/source-availability` (cc5af222, b76317f0), not merged. Decided: `source::root_availability::RootAvailability` (`source::roots()`) owns probing, answers, refresh scheduling and the folder map; `RootProber` seam (filesystem adapter, scripted test adapter); Unknown never counts as reachable; one probe per root (refresh during a probe re-probes once after), at most 8 in flight, 4 s stall marks offline (one watchdog thread), late answers count, last answer kept during refresh, answers tagged by library; startup and library switch wait at most 150 ms, local roots only; mount watch installed before the first folder read; window side `AvailabilityUi` reads the folder view off the GTK thread on change (idle_add_once, no polling) and rebuilds sidebar/badges only on change or when forced (explicit refresh); folder watching reads `folder.available` (no GTK-thread is_dir); imports register their root at once. Tests: 13 scripted/real-filesystem module tests; full suite 1,481 passed; display tests: library switch, remove unavailable, 6 offline lightbox pass (2 fail on `main` too). Real app vs `main` (Xvfb, RX 7600, scripted FUSE drives, unreachable NFS 192.0.2.1, stalled SMB 127.0.0.1:44500): normal first paint 1,635-1,659 → 1,605-1,641 ms (catalog 0 → 8-10 ms); 20,051 folders 1,863 → 1,840 ms (catalog 39 → 51 ms), mount seen 0.40 → 0.34 s; startup mount/unmount 6 timings: `main` 1 wrong, branch 6 right; network: `main` never reported the shares offline and missed the mount, branch all offline 4.18 s after launch and mount seen in 0.29 s; rapid 31 changes: 20 → 11 window updates, both correct; hung drive at startup: `main` no first paint in 20 s (GTK blocked 759 s in a folder read), branch first paint 1.84 s, root offline; hung drive while running: `main` kept showing it online, branch offline, GTK worst 3 ms. Worst GTK lag ~1.2 s in every run on both is startup itself. Not verified: real-app shutdown (the scripted close did not get past the "Close Picasa?" dialog; probe threads are detached and nothing at exit joins them), live NFS/SMB recovery (no reachable share: scripted tests only), library switch during probes in the real app (scripted test only). Behaviour change: a share shows offline (`!`) from startup until its probe answers (was: assumed online until the first mount event). Remaining GTK-thread checks outside root availability: per-file `cached_file_available` in thumbnail requests and the folder statistics dialog | `fix/local-root-availability`, `refactor/source-availability` | `src/source.rs`, `src/db/photos.rs` (`folders`), `src/window/availability.rs`, `src/window/layout.rs` (mount triggers), `src/window/build.rs` (library switch) |
| 97 | Check a release AppImage on a real desktop host: a run mode of 95's verifier starts AppRun under a private Xvfb/HOME, fails on GLib/GIO warnings and checks that a FUSE mount (`fuse2fs`, no root) reaches the mount monitor; CI runs it on Ubuntu, the owner on the downloaded release (the Ubuntu runner cannot show host mismatches) | Worth exploring | **done** on `feature/appimage-host-check`, not merged. Decided: a separate script `scripts/appimage-host-check.sh` (not a mode of `check-appimage.sh`, which stays static and fast) that runs `check-appimage.sh` first; local only, not added to the release workflow (the Ubuntu runner cannot show host mismatches; owner runs it on Fedora); Wayland is headless `mutter --no-x11` in a private D-Bus session, never the desktop; GTK lag measured by `org.gtk.Actions.List` round trips (GTK thread); checks wait for `window_present_call` because PIC connects its mount watcher only then. Measured 2026-12-15 (RX 7600, Fedora 44): local AppImage 56d29680 PASS on X11 and Wayland: mount 0.33-0.54 s, unmount 0.32 s, remount 0.34 s, dead NFS probe 5.0 s without delaying local roots, GTK worst lag 117 ms (Xvfb) / 1 ms (Wayland), GskVulkanRenderer on a GdkWaylandToplevel on RADV, GL ES 3.2 through EGL on renderD128. Release 4243424f FAIL: bundle rules (libmount, libblkid), no mount or unmount seen, `Error creating IO channel for /proc/self/mountinfo`; its Wayland and EGL pass. Found, not fixed: (a) a drive mounted during startup before the window is built is seen only at the next mount event (the watcher is connected in `layout.rs`); (b) startup never probes network shares, so they count as online until the first availability refresh. Tests: `scripts/tests/test_appimage_host_check.py` (5) | `feature/appimage-host-check` |

### Round fifteen (2026-12-14): 93 runtime file selection, 94 icon bundle, unused-icon cleanup, AppImage size (main)

Merged into `main` as `d1e0be01` (93, 94, cleanup) and `4243424f` (AppImage size follow-up). Archived 2026-12-16; the row states below are as recorded before the commit. The pre-existing `test_deb_and_rpm_include_tracked_icons` failure was fixed on 2026-12-16 (`f9140658`: the test now covers `build-native-packages.sh`).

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

### Round fourteen (2026-12-13): 85 Album list, cleanup, 86 Viewer return, 87 Folder watch (main)
**85 and housekeeping** (`d824b754`, owner asked): (Album list as the only writer of album rows) and the housekeeping items done. `sidebar::refresh` no longer writes album rows (the Album list does, on `Edited`/`LibraryOpened`), so availability, folder removal and the library switch stop recounting albums with their own generation; the Albums home's Type, Layout, Sort and Size controls redraw the list the Album list last gave it instead of rereading `db::albums` (counts were losing the browse scope; display test `home_controls_redraw_the_list_they_were_given`). Housekeeping: unused album callbacks removed from `PhotoActionContext`, duplicate `folder_gridview_experiment_enabled` merged into `sectioned_folder_view_enabled`, dead `OverlayAnchor::label` removed, `cargo-fmt-check.txt` deleted, finished notes (`audit-themes.md`, LiveGPU recovery handoff, both NEF investigation notes, V1 documentation checklist) archived to `.deleteme/docs/`. Owner follow-up: the sidebar's Library heading shows the open library's name (WALK) at startup and after a switch, instead of the fixed LIBRARY (checked live on Walk over AT-SPI).
**87 · Folder watch** (fast-forward of `candidate/87-folder-watch`, `9cdf5dc2`, owner asked to merge 2026-12-13): the watch reconcile and debounce closures in `build()` (about 140 lines) became the pure `window::folder_watch::FolderWatch` (`reconcile` → `WatchPlan` of monitors to cancel and add and catch-up roots; another library drops everything; `changed`, `due`, `clear_pending`; `watch_targets` and `watch_scan_root` moved in from `window.rs`) and its GIO adapter `window::folder_watch_gio::FolderWatcher` (monitors, the observable probe, same `PIC_WATCH` and `WATCH ERROR` lines). The six callers keep `rebuild_folder_watches`. One change: `due` takes the longest-quiet root first (was HashMap order). Decisions taken by me in auto mode (move only, seams `reconcile` and `due`). Verified: 10 table tests (3 moved), `window::` 339 pass; live on Xvfb with a throwaway library, startup catch-up imported the watched folder and a copied JPEG gave event → dispatch → imported. Owner modules: `src/window/folder_watch.rs`, `src/window/folder_watch_gio.rs`.
**86 · Viewer return** (fast-forward of `candidate/86-viewer-return`, `3d603507`, owner-accepted 2026-12-13): Move only: the five flags and the close-prepare, close-ready and visibility closures in `build()`/`layout.rs` became the pure `window::viewer_return::ViewerReturn` (search return to the photo's folder, the prepared-close guard, the 25 ms restore and its cancel rules) and its adapter `window::viewer_return_widgets`. Unit tests 7/7; live gestures on Xvfb 3/3 (search result → viewer → Esc lands in its folder; #268 half-typed search cleared on Esc; plain close restores in place). Display tests `closing_the_viewer_clears_a_half_typed_search` and `closing_the_editor_returns_a_library_photo_to_the_viewer` fail at "the viewer opened" on `main` too (see Known check failures). Grilling decisions (owner, 2026-12-13): only the viewer → gallery return (Compare and editor returns that reopen the viewer stay as they are); move only, same trace lines; the Open in Folder reveal timer stays in `layout.rs` and reports `folder_reveal_finished`; `preserve_lightbox_during_search_return` replaced by `ViewerReturn::navigating_for_close`. Owner modules: `src/window/viewer_return.rs`, `src/window/viewer_return_widgets.rs`.
**Not chosen yet:** 87 folder watch reconciliation, 88 album edits through one command, 89 read-only network kind in Photo capabilities (first check Delete on a mixed local/network selection), 90 zoom slider input, 91 Properties content. Report: `architecture-review-20261213.html` (session scratchpad, not in the repo).

### Owner request 2026-12-13: Time blocks, Delete Albums, Export Album, album menu (main, `91dba839`)
**Time blocks** (owner asked; sporting events of thousands of photos): a Smart Album condition, offered only when making new albums (`rule_fields(true)`). `Field::TimeBlocks` is outside `Field::ALL`, so it is never a filter panel category; values are inclusive "HH:MM-HH:MM" blocks, listed by `filters::time_block_facets` (30 or 60 min, any date, with counts) and chosen with the comparison *every hour* / *every 30 minutes* plus **All times**. `db::plan_time_block_albums` makes one album per chosen block and day (rules: the other conditions + Capture date + Capture time range), named by `TimeBlockNames` (Time, ddmmyy - time, Name and time, Name, date and time); refuses Capture time alongside it, more than 200 albums, and names that would repeat across days; `create_time_block_albums` skips names that exist (one transaction). A single album is never saved with a Time blocks rule. Tests: `time_blocks_make_one_album_per_chosen_block_and_day`, display `rules_dialog_time_blocks_choose_all_times`.
**Delete Albums…** (Albums view header): `albums_view::present_delete_albums` (search, Select All Shown, one confirmation; Select All Shown uses the typed text, not row visibility, which lags the search delay), `db::delete_albums` (all or none, PIC's own albums refuse), `window/albums.rs` `albums_deleted` shared with the single delete. Tests: `delete_albums_removes_several_but_never_photos_or_pic_albums`, display `delete_albums_dialog_deletes_the_searched_albums_together`.
**Export Album…** (sidebar and album card menus): action `win.export-album` → `photo_list::album_export_photos` (formats and RAW+JPEG pairing, no browsing filters) → the normal Export dialog. Test `album_export_takes_the_whole_album_paired_but_not_browsing_filters`.
**Bug fixed:** Edit Rules… in the album card menu did nothing since Smart Albums phase 3 (`7bb517e0`): the card popover's `closed` handler unparents it before the button's `win.` action runs. Card menu items now `activate_action` before `popdown`. Display test `album_card_menu_edit_rules_and_export_reach_their_actions`.
**Album Names popup (follow-up):** the default combo popup cut the longer choices off. Each choice is now the example name itself, with the album's name (`TimeBlockNames::example`), and the popup uses an untruncated list (`untruncated_choices` in `albums/rules.rs`) with a check on the current one; checked in the real popup on Xvfb with "Walk for Them".
**Photo menu:** Add to Album, Set as Album Cover, Remove from Album and In Albums form one Album section; Create Collage has its own (`album_cover_action_is_only_offered_inside_an_album` checks the order).
Checked on a private Xvfb copy of the owner's Walk library with real right-clicks (card Edit Rules, Delete Albums of 4 albums with photos kept, Export Album "7 photos selected"). Full suite: 1430 passed, 1 failed (`network_raw_targeted_root_orientation_is_applied_once`, scanner; not touched by this change, not run on the previous `main`).

### Fixed 2026-12-12: Lightroom EXIF dates, presentation guard at 0 (main)
**Lightroom EXIF** (`d0ce6e13`, owner-checked live 2026-12-12 on the Walk library): Lightroom Classic exports can carry a stray next-IFD pointer after the Exif IFD, and the strict `kamadak-exif` reader rejected the whole block. The scanner then dated the photo by file time (stored RFC 3339 with a `T`) and lost the camera; exports lost date and camera, and the viewer and NEF orientation reads fell back to upright. Every production read now goes through `scanner::read_exif` (`continue_on_error`, keeps a partial result). One-time upgrade `partial-exif-v1` clears `iso` on rows with a file-time date, no camera and `iso = 0`, so the next folder refresh re-reads them once (1,747 of 1,827 photos in the owner's Walk library). Tests `exif_date_survives_a_stray_next_ifd_pointer`, `export_keeps_the_date_of_partly_readable_source_exif`, `file_time_dated_photos_are_reread_once`.
**Presentation guard** (`1ee92b06`): the 15 known hits were all false positives (test setup in `open_files.rs` and `theme_baseline_tests.rs`, the report window's own Export button, the InfoBar list's Ctrl+Up/Down on a focused check button, a read-only viewer check on editor return). They are now exact `ALLOW` lines or a session fixture file, with no pattern loosened; `scripts/check-presentation-owners.sh` reports 0 and `--self-test` passes.

### Fixed 2026-12-11: bug #301 and startup Photo Wall columns (main)
**Bug #301** (GPU editor canvas corrupts after fast theme switches with Draw open; predates 62, reproduced on a build before v1.0.6): fixed in `7c0447db`, owner-checked live 2026-12-11, issue closed. GTK 4.22 gives each `GLArea` snapshot a different pooled texture, so the canvas now renders on every redraw (`auto_render`); test `a_redraw_without_a_queued_render_still_renders_the_canvas`.
**Startup Photo Wall columns** (found by the revived `scripts/library-switch-checks/run.sh`, fixed in `04713c8d`): at startup the wall was first laid out at the full window width before the sidebar took its space, and the width-only resize path ("behaves like a resized picture") kept those columns. So a library showed 5 masonry columns at startup where a library switch showed 4, and a restart came back short of the saved scroll (347 → 187). `restore_saved_viewport` (startup and switch) now calls `Gallery::refit_wall_to_width` once the width has settled. It lays the wall out afresh and publishes the new height to the scroll range at once. Live window resizing is unchanged. Test `a_wall_first_laid_out_at_a_wider_width_refits_its_columns_once_settled` (red: 5 columns, then a stale scroll range); the library switch checks pass 5/5. Owner-checked live 2026-12-11 (library switch and restart).

### Round eleven: candidate 68, LiveGPU frame plan (parked 2026-12-11 after measurement, #302)
**Question:** the editor re-runs the Clarity luminance pass and its two blur passes (and the Pencil Sketch / Dream Glow effect blur) on every pan frame. Is a frame plan that reuses them worth the refactor?
**Measured** (live app, `PICASA_TRACE=1`, debug @ `d12c9cfe`, GNOME Wayland, AMD RX 9070 XT, real 4016×6016 JPEG, two runs per state; script and per-frame traces in [`benchmarks/candidate-68-editor-pan-clarity/`](benchmarks/candidate-68-editor-pan-clarity/README.md)): at 100%, clarity off 1.266 / 1.276 ms GPU per frame, queue→paint median 2.51 ms, p95 2.85 / 2.81 ms. Clarity 0.6: 2.381 / 2.357 ms GPU per frame, median 3.54 / 3.52 ms, p95 4.79 / 4.70 ms. So clarity adds ~1.1 ms GPU per pan frame. No observed dropped frames (one frame per view change, p95 under 5 ms against 16.7 ms). At Fit nothing pans and nothing renders; idle renders nothing. The recoverable cost is below 1.1 ms, because that figure includes the clarity apply in the main shader, which stays.
**Limitations:** one fast discrete GPU; JPEG only (RAW sources use RGBA16F/R16F, not measured); Pencil Sketch and Dream Glow not measured; pan driven through the canvas scrollbars over AT-SPI (same `set_view` render path), not a pointer drag.
**Decision (owner):** parked. The frame-plan refactor is not implemented and the LiveGPU pipeline is unchanged. Reopen only if a weaker GPU shows noticeable pan problems, RAW costs materially more, Pencil Sketch or Dream Glow show significant redundant processing, or a measurable regression appears.

### Round eleven: candidate 67, Library settings (merged 2026-12-11, main)
**Found:** the switch re-applied a library's settings in its own copy and drifted from startup three ways: (1) it never applied the library's High quality thumbnails, so B kept A's; (2) it skipped the date-sort gate, so a name sort with a saved month grouping grouped by month; (3) with no saved size it kept the previous library's size instead of the ~4-per-row default.
**Done:** `LibrarySettings::open` (clear rating and metadata filters, then read) and `read`; `apply_process_wide` and `apply_to_gallery` (none of the gallery setters persists). Startup and the switch both use them; the Honeycomb border moved from after the gallery's scroll wiring to the other thumbnail preferences (it only redraws in a Honeycomb layout, which is set later). `Gallery::adopt_default_zoom(fallback)` applies startup's default without saving and drops a debounced zoom still pending from the library before; a saved size keeps the existing `request_slider_zoom`. The thumbnail cache is shared and does not encode quality: a 320 px entry is rebuilt in place when the new library wants 640 px (`thumbnail_needs_quality_upgrade`), as at startup, so nothing is cleared on a switch.
**Verified:** 7 table tests (red against stubs, then green); display test `a_library_switch_applies_the_settings_startup_applies` (A → B → A → C, private `XDG_*`) was red on the old switch with all three bugs and is green, and checks that B never gains a preference it did not save; full unit suite 1397 passed; display tests `sidebar_album_counts_ignore_a_rating_saved_by_the_last_session` and `honeycomb_properties_preserves_visible_photo_through_repeated_toggles` pass; `cargo fmt` clean; owner guard 15 hits, none new. `scripts/library-switch-checks/run.sh` fails before any switch (see Known check failures).
**Possible follow-up (not in 67):** the Settings thumbnail handler (`build.rs`, the `THUMB SETTINGS` callback) still reads the same preferences itself.

### Round ten: appearance themes, Stage 0 and candidate 62 (merged 2026-12-11, main)

Owner-checked live 2026-12-11 (theme switching, picker order, Terminal screensaver style): no serious issues.

#### Stage 0: confirmed small defects

- Ignored test `affected_themes_color_the_edit_toolbar` unwrapped the removed Cyberpunk, OLED, Premium Studio and ww folders and panicked; now checks iDark, grey and lars (passes).
- `ThemeEngine::active_is_dark` rescanned and re-read every stylesheet on each call (also in the dark-notify handler); it now reads the activated flag. `theme_engine_with_no_themes_stays_inert` checks it survives the folder's removal (red with the old body).
- snowleopard (`theme-v2.css`) and GbandV2 (`Aqua-GarageBand-theme-v2.css`) loaded only through the single-stylesheet fallback; renamed to `theme.css`, content unchanged; snowleopard's stray `theme.css.bak` (an older copy, in git history) removed.
- `docs/THEMES.md`: shipped list (7 removed folders listed, 9 real ones missing) and the priority table (+16 and most +5/+8 providers missing) corrected.
- The dead ids PIC, PIC2, Cyberpunk and OLED in the +3 list: investigated, not removed. PIC/PIC2 were renamed to PIC-Default and Cyberpunk/OLED deleted on 2026-10-16 (`a88e792c`, `bfedc92d`), so users may keep custom folders with those names; they now live in `legacy_defaults` (62). A saved `PIC2` selection already falls back to `standard`; no alias was added.
- Not a defect: the review said aqua and apperture carry unreachable traffic-light CSS. They only mention it in comments.

#### 62 · Theme manifest (merged)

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

### Merged 2026-12-11: Print size, left title buttons, Terminal theme, theme colour seams, fmt (main)

- **Print at the chosen size** (`a37821f3`): the options dialog shows cached gallery thumbnails only; Print renders each photo at the size it prints at (300 DPI, capped at 4000 px). Open limits stay in STATUS.md (RAW #282, Print).
- **Left title buttons (#297)** (`d9fe69b6`): the 8 px gap before the right header's window controls is limited to `windowcontrols.end`, so left controls moved there while the sidebar is hidden no longer shift right (x 96 → 104 before, 96 after; Xvfb with `gtk-decoration-layout=close,minimize,maximize:`). Vertical alignment was checked and is centred.
- **Terminal theme, matrix green** (`e96590ed`): thumbnail marks (status bar, selection check, warnings, now green too), drag-select rectangle, header "PIC." dot, big PIC logo, Draw tool icons (symbolic outlines), welcome-page text (libadwaita `*_fg_color`), favourite and offline badges. Delete/danger buttons stay red.
- **Theme colour seams** (`e96590ed`, `1b985bb2`), each a named colour with the old value as default, so other themes are unchanged: `pic_thumb_*` (`src/css/components/thumbnail_status_colours.css` at -1, read by `thumbnail_status.css` at +16; candidate 51's pattern), `pic_rubberband_color` (`paint_rubberband`, `src/grid/selection.rs`), `pic_brand_dot_dark` (the +8 dark dot rule, default in base.css), `pic_brand_logo_fg`/`_dot` (`set_brand_logo`), `pic_draw_tool_icon` (`draw_tool_button`). `window::theme::on_theme_applied` listeners redraw the Draw icons and the logo after a switch. iDark (the base under every theme) uses relative colours (`inherit`, `alpha(currentColor, …)`) where it painted other themes' sidebar toggle icon, counts, headings, folder icons, edited badge and context-menu buttons white or grey; checked by Xvfb renders of iDark, PIC-Default, Picasa-3, scrapbook, Monochrome-Studio, snowleopard and Terminal. Test `draw_tool_icons_take_the_terminal_green_on_a_live_theme_switch` (red without the listener and without Terminal's colour).
- **`cargo fmt --all`** (`8d8fd338`): formatting only, 72 files, none with CRLF lines; `cargo fmt --all -- --check` is clean on `main`.

### Owner-checked 2026-12-10: folder keys, sidebar split, library switch leak, Print speed (main)

- **Sidebar (#296, keyboard, divider grip), merged 2026-12-10; closed:** the owner checked maximise/restore and the Tab flow on the Wayland desktop. Write-ups below ("Sidebar section heights and keyboard navigation").
- **Folder tree Left/Right (owner report, 2026-12-10), owner checked and merged into `main` (fast-forward of `fix/sidebar-folder-keys-focus`):** after a folder row was clicked or chosen, Left/Right browsed the photos instead of the tree. Two causes: the Grid layout's folder scroll (`Gallery::scroll_to_folder`: `focus_photo` in `scroll_to_index_smooth`, `ListScrollFlags::FOCUS` + `grab_focus` in the legacy view) took keyboard focus from the sidebar (Wall, Masonry and Honeycomb never did), and opening or closing a branch rebuilt the rows without refocusing the folder. Now the folder scroll leaves focus where it is and the keyboard handler refocuses the folder's new row. Tests: `folder_scroll_leaves_keyboard_focus_where_it_is`, `left_and_right_keep_focus_in_the_folder_tree` (both red before); live check on a GUI-harness library (click folder, Right, Right, Left, Left, Down) stays in the tree.
- **Sidebar module split (owner approved, 2026-12-10), merged into `main` by fast-forward of `refactor/sidebar-module-split`:** `src/sidebar.rs` (5,455 lines) split move-only into `sidebar.rs` (1,910: types, keys, `build`, refresh, public API re-exports), `sidebar/tests.rs`, `rows.rs`, `section_layout.rs`, `keyboard.rs`, `folders.rs`; one commit each. Checked: every item identical to `main` apart from `pub(super)`, whitespace and the tests' `include_str!` path; no build warnings; sidebar tests 54 passed; display tests `tab_jumps_to_the_grid_and_shift_tab_steps_through_sections` and `section_heights_survive_a_squeeze_and_only_a_drag_saves` passed (one per process); owner script 11 hits (the known list) and self-test ok, after adding `sidebar/keyboard.rs` to `WIDGET_KEY_MAPS` and `sidebar/tests.rs` to `photo-change`; rustfmt: same 72 files as `main` (the old `append_album_filter` hunk moved to `rows.rs`). Pure folder-tree module (candidate 3, deepening behind `folders.rs`): **rejected for now** (owner, 2026-12-10). Only ~40 lines of folder logic are GTK-free (`imported_root_for_folder`, `folder_ancestor_ids`, `folder_ids_with_children`) and are already plain functions; expansion, row rebuild and the layout-waiting reveal are widget and timing work that a pure module would not own or test, and past folder bugs were timing bugs covered by the display tests. Reopen only if a folder-tree bug turns up that a table test would have caught.
- **Library switch memory (48), owner checked 2026-12-10:** (owner's PIC, 2026-12-10): about 38 MiB kept per switch (Demo ↔ New ×10: 727 → 1,143 MiB, 1,109 after `malloc_trim`), likely the earlier 663 → 744 MB. Cause: each Home scrapbook photo tile's click handler held a strong copy of its own tile, so the strip that `ScrapbookDashboard::populate` replaces on every switch (with its previews and photo objects) was never freed. Fixed (merged into `main` by fast-forward of `fix/library-switch-leak`, owner checked 2026-12-10: 499 MiB after trim following the owner's switches, against 727 after 12 and 1,109 after 22 before): the handler uses the clicked button it is given. Test `scrapbook_refill_frees_the_replaced_photo_tiles` (red before). Xvfb loop (two harness libraries, InfoBar Libraries switcher): 8 MiB per switch before, flat after (227–231 MiB over switches 6–11). Found by skipping switch steps one at a time: `library_home.reload`, then the scrapbook refill; threads, open files and the Libraries list itself stayed flat.
- **Print and capped RAW exports, merged 2026-12-10** (`perf/print-raw-speed`, `7dc7ca8f`..`f5200004`, fast-forward by the owner). Before: ~1.4 s per unedited 24 MP NEF (develop ~900 ms, fit 458 ms on one core), one photo at a time. (1) `fast_image_resize` feature `rayon` (no new crates, 3 `Cargo.lock` lines; every fast_image_resize call, thumbnails too, now splits large resizes over the rayon pool): bench 231 → 152 ms, live fit 458 → ~190 ms; RAW golden gate byte-identical. (2) `apply_orientation` took float RAW frames through RGBA8 and back (two full-size conversions, ~460 ms, and the develop quantised before the recipe); float frames are turned in float (test `a_float_frame_is_turned_upright_without_losing_precision`; golden gate unchanged, its surfaces take the 8-bit path): NEF Print render ~1.75 → ~1.55 s live. (3) Print renders 3 photos at once (`spawn_print_renders`, `PRINT_RENDER_WORKERS`, one slot per photo keeps the selection order) and a RAW shows its cached gallery thumbnail on the preview until its full render lands (`thumbnail_display::cached_image`: cache only, never a develop; only full renders are printed). Tests `print_renders_run_side_by_side_and_deliver_every_photo_once`, `a_raw_preview_is_its_cached_gallery_thumbnail_and_never_a_develop`. Live (owner, 52 photos incl. 17 NEFs, debug): ready in 18.1 s against ~35 s one at a time. Print closing without a message when every selected photo is missing on disk: left as is (owner: a selection is never all missing).

### Sidebar section heights and keyboard navigation (main, 2026-12-10)

- **Sidebar section heights (#296), merged** 2026-12-10 as the fast-forward of `feature/sidebar-296-v2` to `5aa1ea37` (owner asked; branch deleted). Open: the owner's check of maximise/restore on the Wayland desktop. Albums and Shared keep the height the user dragged to, Folders takes the rest (two-row minimum), and the heights are saved per library. Only a divider drag end (or Albums Reveal All) saves; restore, resize and library switches only re-show them. Pure module `src/sidebar/section_heights.rs`; replaces the abandoned `feature/sidebar-296` (pointer hit-testing, deleted; tip `2453a19e`). Changed behaviour: a Folders branch expansion scrolls instead of moving the Shared divider.
- **Sidebar collapsed sections and keyboard divider moves (#296 follow-up), 2026-12-10, owner asked.** Library, Albums, Folders and Shared collapse states are saved per library (`sidebar-*-expanded`, `SessionChange::SectionsOpen`) and restored at startup and on library switch without being saved again; collapsing never touches the saved heights. A divider moved with the keyboard (`move-handle`, `accept-position`, `cancel-position`) is saved like a drag. Owner to check maximise/restore on the Wayland desktop.
- **Sidebar Up/Down fixed (2026-12-10, owner report).** With focus on a sidebar row, the window key dispatch turned plain arrows into a gallery browse (the "arrow outside the grid" rule), so the gallery moved and focus left the sidebar. `KeyContext::focus_in_sidebar` (filled with `sidebar::is_sidebar`) now passes plain arrows to the sidebar; Page Up/Down, Home/End and Ctrl+arrows still browse the gallery. Checked live: Down, Down, Up moves All Photos → Recent → Favourites → Recent.
- **Sidebar Tab / Shift+Tab (2026-12-10, owner approved).** Tab jumps between the sidebar and the grid (back to the destination being browsed, focus only); Shift+Tab steps through the shown sections (wrapping), each on its remembered row (`LAST_FOCUSED_ROW_KEY` per list), without loading. Hidden, collapsed and empty sections are skipped (unmapped lists/rows); with none left the grid keeps focus; Ctrl/Alt+Tab stay GTK's. Checked with real keystrokes in the running app (12/12). Merged 2026-12-10 with the Up/Down fix as the fast-forward of `fix/sidebar-arrow-keys` to `365a3fce` (owner asked).

### Round five, not carded: bookshelf default and Print size (main, 2026-12-09)

Both closed during the release stability phase. Bookshelf background default: no longer differs; reset, read and next all use `bookshelf_background_position(ids, None)` (`src/albums/bookshelf.rs`, darkwood), checked in code, no change needed. Print rendered full size then shrank (`f0e40d83`): `render_for_print` now passes its 4000 px bound to `render_for_export` (measured, debug: 24 MP JPEG 2.24 → 0.64 s and peak 480 → 390 MiB; 45 MP D850 NEF 4.5 → 2.6 s and 1.47 → 1.29 GiB; same output size, test `print_renders_like_export_at_the_page_bound`). The Print options dialog was then redesigned on owner request (`b70513f3`), which also fixed custom millimetre sizes being stored as points.

### Candidate 61: library-scoped activity state (feature/background-activity-system, 2026-12-09)

`ActivityManager` keeps each library's failures, recent results and report history in its own `LibraryActivity`, and running operations in one list (an operation keeps the library it began in; a running export shows in every library). Queries are a lookup instead of a `library ==` filter on every collection, failure resolution is scoped to its library, and Clear history drops one library's state. Fixed on the way: the 12-result cap of recent results was shared by all libraries, so results of another library (an export left running across a switch) could push this library's out. Decision: the old library's state is kept after a switch rather than dropped, because restore at reopen reads the database asynchronously and could miss a write still queued. Verification: `cargo check --locked`, new `each_library_keeps_its_own_recent_results_and_clearing_one_leaves_the_other`, activity tests 22/22, 4 popover display tests under Xvfb. No main merge.

### Candidate 60: report store (feature/background-activity-system, 2026-12-09)

`src/window/activity/report_store.rs` owns all SQL on `operation_reports`, `operation_report_files` and `activity_failures` (writes, retention, loading, the report window's header, pages, copy text and CSV rows) and the persistence worker. `ActivityManager` records through `ReportRecorder`: `SqliteRecorder` (worker) in the app, `MemoryRecorder` in tests. The global `REPORT_RESULTS` mailbox and the six `*_async` pass-throughs are gone; saved summaries come back through each recorder, for every library, and the Activity UI collects them on its own 50 ms timer while a report is saving instead of on the scan timer's tick (a report finished while no scan ran, or in a library no longer open, no longer waits for one). Outcome and kind literals in SQL use `FileOutcome`/`OperationKind` keys. Table DDL stays in `db.rs` with its migrations (decision: every catalog table is declared there). Verification: `cargo check --locked` (no warnings), 6 store tests (SQLite in memory and the real worker on a temporary library, including a simulated write failure), 4 manager tests on the memory recorder, `window::` 304/304, 5 report/popover display tests under Xvfb. No main merge.

### Library switch pauses network imports (feature/background-activity-system, 2026-12-09)

Owner choice after testing: leaving a library now stops its scan job as Stop does (`ScanJobState::stop_for_library_switch`) and pauses the running and queued SMB/NFS imports in that library, so they no longer start again by themselves on return. App close and library maintenance still interrupt, so those resume. Verification: new `switching_library_pauses_its_network_imports_instead_of_resuming_them`, `window::` 301/301, `network_import` 7/7. No main merge.

### Running exports stay in view across a library switch (feature/background-activity-system, 2026-12-09)

Owner choice after testing 57: a running export, which writes files to a folder rather than to a library, now shows (with its Stop) whichever library is open (`ActivityManager::shown_active`, `OperationKind::belongs_to_library`). Its failures, result and report still go to the library it began in. Scans, previews and other library work stay with their own library. Verification: `cargo check --locked` (no warnings), `window::` unit tests 300/300 including the new view test, popover display test under Xvfb. No main merge.

### Candidate 58: Activity view (feature/background-activity-system, 2026-12-09)

`src/window/activity/view.rs` decides what the Activity button and popover show, without GTK: `ActivityIndicator` (spinner, `9+` badge, tooltip) and `ActivityView` (rows in order, Mark all as read, footer buttons and which Clear each is, past-tense result titles). `OperationProgressUi::render_activity_popover` only draws that description. 6 new plain tests cover the rules that needed Xvfb before; the duplicate idle-indicator display test was removed. Visual check: popover screenshots (idle, active, completed, failed) from `9b348d5a` and this commit compared pixel-identical, except a few pixels in the completed time label; the screenshot test's active refresh now registers its Stop as the scan timer does (an operation without a stop action shows no Stop). `docs/development/notifications.md` describes the handle, the view and failure actions. Candidates 60 and 61 parked. Verification: `cargo check --locked` (no warnings), activity, failure-action and report unit tests 28/28, 7 display tests under Xvfb (one process each). No main merge.

### Candidate 59: failure actions (feature/background-activity-system, 2026-12-09)

`src/window/failure_actions.rs` decides and runs Locate, Open folder, Retry and Copy for every file row in both the Activity popover and the Operation Report window (`offer` is the one decision; `FailureActions` executes and draws the buttons). Retry is offered only for preview failures (queue the photo's preview again) and import/refresh failures (rescan its folder); export, card import, metadata, edit and mark failures no longer rescan a folder. Retry resolves the failure first and ignores rows of a library that is no longer open, in both views. Open folder uses `source::file`, so SMB/NFS folders open by URI in the popover too (it used a local path); an unopenable (offline) folder logs its error. The report window's failed rows now offer the same buttons as Activity (they had only Retry), and its never-reachable Retry in `append_row` is gone. Verification: `cargo check --locked`, 4 new failure-action tests, activity and report unit tests 12/12, and the popover-failure, report-window and cleared-notification display tests under Xvfb. No main merge.

### Candidate 57: one operation handle (feature/background-activity-system, 2026-12-09)

Every producer now starts work with `ActivityState::begin` (`src/window/activity/operation.rs`) and gets an `Operation` bound to one id, kind and library. Progress, file outcomes, failures and the summary go through it; `finish` consumes it, and a handle dropped unfinished records "interrupted before it finished", never success. Each operation has its own cancel token and Stop action, so Stop on one row never stops or un-stops another. `OperationProgressUi` lost its tracked-by-id, tracked-by-name, background-slot, thumbnail-slot, shared-cancel and no-op interfaces (`begin_tracked`, `finish`, `begin_background`, `cancel_flag`, `hide_after`, `connect_dismiss` and the rest); the scan timer owns the scan and preview operations. New typed kinds: `CardImport`, `EditBatch`, `PhotoMarks`. Fixed: a failed rating/favourite write now records a result (the old `finish` by an unstarted name did nothing); starting an operation no longer un-cancels another; metadata indexing can be stopped from its Activity row (the Stop button it listened to was never shown); a preparation that ends without starting a scan (no folders, stopped, unreadable folders) records its own result instead of rewriting an earlier report's summary; an all-failed export says "Export failed"; a refresh that preempts preview recovery finishes the recovery operation. Verification: `cargo check --locked` (no warnings), `window::` unit tests 290/290 including 4 new operation tests, and the 7 Activity display tests under Xvfb (one process each). No main merge.

### Activity release polish (feature/background-activity-system, 2026-12-09)

The persistence worker now checks SQLite results, writes file outcomes transactionally, and labels a report incomplete when its header, file results or completion cannot be saved; the Activity UI waits for the persistence result before showing a success summary. Clear in Show more now requires destructive-action confirmation, while recent Clear still only dismisses messages. Thumbnail Retry from a notification or report row targets that photo's priority thumbnail; scan-root Retry remains for import and refresh. Verification: `cargo check --locked`, activity tests 7/7, report Retry test 1/1, and the history confirmation and compact Clear display tests under Xvfb 1/1 each. No main merge.

### SMB thumbnail notification follow-up (feature/background-activity-system, 2026-12-09)

An observed `smbc_open: Invalid argument (errno=22)` affected four distinct SMB photos in the open library; the thumbnail job finished and the failure count stayed at four. Priority thumbnail generation now suppresses another read of a failed network cache key until the user retries or the source fingerprint changes. Retry uses the catalogued mtime and size so it targets the displayed thumbnail key. SMB read errors are classified as processing failures rather than missing local files. The SMB server's `EINVAL` cause remains undetermined; no running PIC process was restarted for this check. Local verification: `cargo check --locked` and the focused priority failure test passed. The repository-wide format check reports existing differences.

### Persistent Operation Reports (feature/background-activity-system, 2026-12-09)

The existing activity notification model now carries persistent operation IDs. Library databases hold report headers and per-file outcomes; the activity persistence worker batches writes and retains the most recent 200 reports while preserving reports with unresolved failures. Completed notification rows open a shared, paged GTK report window with search, status filter and file actions. Scanner, SD import, priority thumbnails, export, bulk edit and metadata-index paths feed outcomes from their processing results. Clearing notification messages dismisses their rows but leaves report details available from activity history. Local verification: activity persistence 6/6, scan view 30/30, scanner 16/16, metadata index 4/4, export outcome 1/1, and two GTK report tests under Xvfb. No main merge is included.

### Background activity deepening (feature/background-activity-system, 2026-12-09)

Candidates 55 and 56 are implemented on this branch and remain unmerged. `ActivityManager` now records operation transitions and queues their report/failure writes together; the GTK adapter keeps display and Stop state. File results use `FileOutcome` across scan, SD import, metadata indexing, export, bulk edits, persistence and report filters. Clear in the recent view dismisses notifications while retaining report access through Show more. Clear in Show more removes completed reports, their file rows, and failure history for the open library; active operations remain. Report row queries are shared by the window, Copy and CSV only where they have the same selection rules. Focused verification: activity 6/6, outcome 1/1, scan view 30/30, metadata index 4/4, export outcome 1/1, CSV 1/1, and three GTK report/history tests under Xvfb. `cargo check --locked` passed; the repository-wide format check still reports pre-existing differences outside this change.

The single source of truth for the deepening candidates from the architecture reviews. Open the reports in a browser; their status boxes are history, so update this file instead.

- Round one, candidates 1-8: [`architecture-review-2026-11-22.html`](architecture-review-2026-11-22.html), taken at `main` @ `5356ef20`.
- Round two, re-checks 5-8 and adds 9-12: [`architecture-review-2026-11-23.html`](architecture-review-2026-11-23.html), taken at `main` @ `07cabed4`. The report labels the new candidates N1-N4; they are 9-12 here.
- Round three, candidates 14-20: [`architecture-review-2026-11-26.html`](architecture-review-2026-11-26.html), taken at `feature/smart-albums` @ `13855231` (main + Smart Albums). All deferred, see "Round three" below.
- Round four, candidates 21-29: [`architecture-review-2026-11-26-round4.html`](architecture-review-2026-11-26-round4.html), taken at `main` @ `61873093`. 21, 23, 24 merged; 25-29 and 22 done as small fixes or closed; see "Round four" below.
- Render pipeline project (22 + 29 + 25 as one), candidates A-F: [`architecture-review-2026-11-27-render-pipeline.html`](architecture-review-2026-11-27-render-pipeline.html), taken at `main` @ `244645eb`, with export benchmarks. Branch `refactor/render-pipeline`; see "Render pipeline project" below.

- Round five, candidates 31-37: [`architecture-review-2026-11-28-round5.html`](architecture-review-2026-11-28-round5.html), taken at `main` @ `62310c17`. 31-33 merged; 34-36 parked; 37 small fix (the module parked). Round five concluded 2026-11-28. (suspected bugs read from code, not reproduced unless noted).
- Round six (Compare Mode only), candidates 39-43: [`architecture-review-2026-12-05-compare.html`](architecture-review-2026-12-05-compare.html), taken at `feature/compare-mode` @ `1ced47c4`. 39 in progress; 40 approved in principle as a separate change; 41-43 not to be done now (owner, 2026-12-05).
- Round seven (RAW editing, issue #282), candidates 44-47: [`architecture-review-2026-12-05-raw.html`](architecture-review-2026-12-05-raw.html), taken at `main` @ `30cc1576`. Historical audit of every RAW/GPU attempt, root causes, target pipeline. Review only, no code changed; waiting for the owner to pick a candidate. Second opinion: [`docs/deep-research-gpt-RAW.report.md`](../deep-research-gpt-RAW.report.md) (adopted corrections in "RAW editing review" below).
- Round eight (filters panel, Files choices, photo availability), candidates 49-51: [`architecture-review-2026-12-08-filters.html`](architecture-review-2026-12-08-filters.html), taken at `main` @ `7d8a953c` (after Files → Missing and the Christmas filter-panel fix). 49 merged 2026-12-08 (merge `c7c2b5b7`); the panel count fix merged (`16888ddf`); 50 merged (smaller `a8425f6a`, full `96e9d54e`); 51 waits. Round eight concluded 2026-12-08. See "Round eight" below.

Terms (Thumbnail presentation, Sidebar presentation, Properties presentation, ...) are defined in [`GLOSSARY.md`](../../GLOSSARY.md). Code paths are in [`AUDIT-INDEX.md`](../../AUDIT-INDEX.md).

**NEVER run or trigger GitHub Actions** (no `gh workflow run`, `gh run rerun`, `gh run watch`, `act` or manual dispatch). Pushes trigger workflows too: every pushed commit, merge commits included, carries `[skip ci]` in its message. Verify with local `cargo` checks and tests only.

## Round twelve (2026-12-11): Collage — merged 2026-12-11, fast-forward of `refactor/collage-architecture`, branch deleted; (owner asked: "optimize collage - smartCollage and more", then "all")

Review: `mattpocock-skills:improve-codebase-architecture` on `src/collage/` (report in the session, not in the repo). Order 73 → 74 → 76 → 75 → 77 (75 and 77 build on 73's arrangement). Owner's terms (grilling, 2026-12-11): one branch `refactor/collage-architecture`, no push or merge without approval; Smart AI speed-ups keep the same layout for the same seed (pinned by a seed test), no search changes that alter results; where preview and export differ, export is the reference (rotation difference shown to the owner before changing it); Custom W/H keeps the arrangement while typing and solves once 400 ms after the last change; a resumed collage opens at once and thumbnails fill in, a fresh Smart collage shows "Arranging…" while weights are computed off the GTK thread; no Collage undo (75 only makes it possible); old drafts and `collage_projects` rows keep loading, the new format is written, no row migration. Agent's choice: an old draft without an arrangement gets one rebuilt from its saved rectangles (guillotine cuts), a full solve only if that fails.

**73 done on the branch (owner check pending):** new `src/collage/arrangement.rs` (**Collage arrangement**) replaces the count-checked `cached_layout`. Grid, Mosaic/Fill, Mosaic/Fit and Smart AI all produce one; Spacing re-places it, a dragged swap exchanges two photos in it (rotation now stays with its photo), and `restore` (the plain-value half of `apply_draft`) rebuilds it from the saved rectangles. A draft that lost a photo has none, and Spacing then runs the layout's own full solve (Mosaic/Fit stays neutral about the hero photo). Smart AI's 40 candidates run in parallel (rayon, lowest index wins ties); the leaf/branch index lists are built once per candidate. Measured once in the dev profile on 12 threads, full solve: 12 photos 13.0 → 3.1 ms, 24 photos 35.9 → 5.6 ms, 60 photos 167.3 → 26.9 ms. Mosaic/Fill now keeps its split choices while Spacing changes, instead of re-searching on every tick. Tests: seed pin `the_same_seed_gives_the_same_layout_in_every_layout_kind` (unchanged output, FNV of the exact bits), and red → green `a_dragged_swap_survives_a_spacing_change_in_every_layout`, `a_restored_draft_keeps_its_arrangement_when_spacing_changes`, `spacing_without_an_arrangement_solves_the_layout_the_user_chose`; all 47 `collage::` tests pass.

**74 done on the branch:** new `src/collage/tile_plan.rs` (**Collage tile plan**: visible rect, fit, corner radius, outline width, quarter turns, `content_rect`, `border_band`, one `PIC_COLLAGE_TRACE` gate). The export (`render.rs`) and the preview (`update_geometry`, `draw_collage_border`) both draw it. Fixed differences: the preview outline now fills the export's band (edge to an inner rounded rect one stroke in) instead of a centred stroke with a different curve (red → green `the_preview_border_is_the_exported_border`, Cairo image surface against the export's pixels); the preview takes its stroke from the plan, not the canvas widget; with Fit and round corners the preview photo is sized to its fitted rect and rounded itself, as the export does. **Rotation (owner gave the agent the call, 2026-12-11):** Rotate turns the photo inside its own tile in both preview and export (re-fitted in Fit, re-cropped in Fill); nothing spills over neighbours; the turn survives a full solve and layouts use the turned shape (`CollageItem::shown_aspect`, test `photos_turned_in_their_tiles_count_with_their_turned_shape`). Kept: preview corner radius in 0.5 % CSS steps (under 1 px from the export on preview-sized tiles).

**76 done on the branch, scope cut by measurement:** visual weight costs ~0.6 ms per photo (30 real 320 px thumbnails in 18.7 ms, dev profile), so it stays synchronous and the "Arranging…" state was not built; `visual_interest_of(path)` takes plain values for later use. What was slow and is fixed: a resumed collage was solved by `CollageProject::new` and every photo read twice before `apply_draft` replaced both (now `CollageProject::from_draft`, no solve); every layout, canvas, Fit or Reset change tore down and rebuilt all tile widgets and reloaded each picture (now `refresh_preview` keeps the tiles when the photos and their order are unchanged and only moves them; `rebuild_preview` is for added, removed, reordered or edited photos); a tile with a cached sharp texture no longer loads the 320 px thumbnail first. A draft that lost a photo is solved afresh on open instead of showing a hole (red → green `a_draft_that_lost_a_photo_opens_without_a_hole`).

**75 done on the branch (owner widened it to "pro level", 2026-12-11, so Undo is in):** new pure `src/collage/commands.rs` (**Collage commands**): `CollageCommand` (layout, Fit, orientation, aspect, custom ratio and its settle, background, corners, spacing, outline, outline width, swap, rotate, remove, shuffle, reset) changes the project once and returns one `Effect` (none, background, geometry, tiles); `CollageHistory` is Undo/Redo over whole-project snapshots, a slider drag (one kind within 1 s) being one step, at most 100 steps; `drop_target` is the one drag hit-test. The GTK adapter sends every control and tile gesture as a command; one `after_change` re-syncs every control from the project with their handlers muted (`syncing`), so Reset is one solve, not a cascade, and Undo shows the restored settings. Custom W/H keeps the arrangement while typed and solves once 400 ms after the last change. Undo/Redo buttons in the header; Ctrl+Z, Ctrl+Shift+Z and Ctrl+Y over the collage through `key_dispatch` (`CollageUndo`/`CollageRedo`, slot filled in `build.rs`; a focused ratio field keeps its own). Undo snapshots follow photo edits made in the editor. The dragged tile now follows the pointer above the others and snaps back when dropped on no photo. Reset also clears tile rotations. Tests: 6 in `collage::commands`, `collage_undo_and_redo_keys`. Owner guard: 15 pre-existing reports, none from this branch.

**77 done on the branch, narrowed by the agent:** one JSON writer (`CollageDraft::to_json`, used by the settings-key draft and the saved collage alike; the editor's copy with a different fallback is gone), and restore validates every setting into its control's range (spacing, corner radius, round-corner flag, custom ratio; border width was the only one before; red → green `a_damaged_draft_restores_inside_the_controls_ranges`). Not done, on purpose: a shared `CollageSettings` struct (it would rewrite every `project.<setting>` access for no change a user sees), storing the arrangement in the draft (73's rebuild from rectangles already restores it, tested), and one `saved_photo_id` owner (the draft, the editor cell and `db::history`'s patch serve the save-then-close race the history code documents; they agree).

**Round twelve follow-ups on the branch (agent, owner's "pro level" brief):** the preview's sharp 1024 px decodes run on a 3-thread pool and skip jobs a newer preview made stale (before: one thread per tile, so 30 RAWs developed at once); collage export renders tiles on 3 plain threads (each develop still uses the global rayon pool; a rayon `install` pool was tried and was slower, 7.6 s) and composites in stacking order. Measured once each, warm file cache, dev profile, 16 photos (12 JPEG, 4 RAW) at 4000 px: 5.6 s → 4.0 s, peak RSS unchanged (~3.9 GB), output pixel-identical to the sequential export. Export dialog: the last format, quality and size come back (setting `collage-export-choice`, per library), a Print (6000 px) size, the progress window shows "Rendering photo n of N" with a bar (`render::export` counts finished photos), and the result offers Show in Folder (`platform::reveal_file`). Aspect ratio (owner request 2026-12-11): paper presets A5, A4, A3, US Letter, US Legal, US Tabloid (Portrait/Landscape turns them), listed from one table `AspectRatio::CHOICES`; a paper canvas exports at its sheet size at 300 DPI by default (A4 3508 px, A3 4961 px, Letter 3300 px, ...). Test `paper_sizes_have_their_sheet_shape_and_print_size`.

| # | Candidate | Strength | State | Branch | Owning modules |
|---|---|---|---|---|---|
| 73 | Collage composition: the arrangement (split tree) is the stored state for every layout; Spacing, swap and restore act on it (fixes swap reverted by Spacing, resumed arrangement replaced, Mosaic/Fit fallback weighting) | Strong | merged 2026-12-11 | `refactor/collage-architecture` | `src/collage/smart_mosaic.rs`, `src/collage/layout.rs`, `src/collage/model.rs` |
| 74 | Collage tile plan: one pure per-tile plan drawn by the GTK preview and the export | Strong | merged 2026-12-11 | `refactor/collage-architecture` | `src/collage/editor.rs`, `src/collage/render.rs`, `src/collage/model.rs` |
| 75 | Collage commands: one transition and one effect per user action (Reset one solve, Custom W/H debounce, one hit-test) | Worth exploring | merged 2026-12-11 | `refactor/collage-architecture` | `src/collage/editor.rs` |
| 76 | Collage photo source: aspect and visual weight as plain values, computed once off the GTK thread | Worth exploring | merged 2026-12-11 (scope cut after measuring) | `refactor/collage-architecture` | `src/collage/model.rs`, `src/collage/editor.rs` |
| 77 | One collage settings value; the draft is settings + arrangement, one serialiser, one `saved_photo_id` owner | Speculative | merged 2026-12-11 (narrowed) | `refactor/collage-architecture` | `src/collage/model.rs`, `src/collage/mod.rs`, `src/collage/editor.rs`, `src/db/history.rs` |

## Candidates 117 to 121 (2026-12-24): gallery grid and scrolling, on `main` as `ea25b48b`, `0b690ebb`, `f143341e`, `1e230ca6` and the zoom settle commit

- **117, gallery motion.** One owner for "the gallery is moving". Fixed: a wheel scroll in All Photos never settled, and background workers read their own thread's copy of the flag.
- **118, legacy Folder list retired.** About 3,700 lines, with `PICASA_LEGACY_FOLDER_LIST` and the orphan `grid/grid.rs`. Its width test, ported to the sectioned surface, found a real drift: each change of the column count took the row's first photo as the new anchor and scrolled up the folder. The anchor photo is now kept while it is in the row.
- **119, viewport restore.** `Requests` (newest wins), `Restore` (pure rules), `run` (GTK side). Nine loops moved: anchor after a reflow, after a layout switch on both surfaces, Honeycomb width, Properties slide, refresh in place, folder destination, All Photos zoom, viewer return on both surfaces. Changed on purpose: a scroll by the user ends all of them. A refresh takes a background ticket (`latest`), so it ends no viewer return. Not moved: `show_from_top`, `restore_view`, `restore_context_view`, `schedule_scroll_restore`; they do not retry for a place.
- **120, surface layout.** `SurfaceLayout::{Grid, Wall}` is borrowed from the surface's live state for one question, not a stored copy, so no question can be answered from an older column count. Fixed: Masonry kept the old shape of a photo whose size a scan found late.
- **121, zoom settle.** The time line only; the two Grid surfaces keep their own frame callback, because GtkGridView recycles tiles and must check which photo a tile shows.
- **Verified:** unit tests (1,615), and the gallery display tests one per process under Xvfb: 62 of 65 pass. The other three failed before too: `photo_wall_view_toggle_keeps_selection_and_grid_scroll_context` (known), and two that need a real library (`actual_library_honeycomb_cached_scroll_benchmark`, `live_network_wall_browsing_keeps_prefetch_bounded`). Scrolling speed was not measured.

## Candidates 1 to 61

| # | Candidate | Strength | State | Merged as | Owning modules |
|---|---|---|---|---|---|
| 1 | Deepen gallery thumbnail presentation | Strong | merged | commits `0df3b918`..`62dff881` on `main` (no merge commit; branch `refactor/thumbnail-presentation`) | `src/grid/presentation.rs` |
| 2 | Sidebar presentation state machine | Strong | merged | merge `03a2fcb3` (`refactor/sidebar-presentation`) | `src/window/sidebar_presentation.rs` (pure), `src/window/sidebar_widgets.rs` (GTK adapter) |
| 3 | Properties inspector as one owner | Strong | merged | merge `2da69bae` (`refactor/properties-presentation`) | `src/window/properties_presentation.rs` (pure), `src/window/properties_widgets.rs` (GTK adapter) |
| 4 | InfoBar decides what it shows | Strong | merged | merge `9756c44f` (`refactor/infobar-presentation`) | `src/infobar_presentation.rs` (pure), `src/infobar.rs` (GTK adapter) |
| 5 | One gallery scroll-motion module | Worth exploring | merged | merge `c169225e` (`refactor/gallery-scroll-motion`) | `src/window/scroll_motion.rs` (pure), `src/window/build.rs` (GTK adapter); wheel glide stays in `src/window/navigation.rs` |
| 6 | Zoom slider router | Worth exploring | merged | merge `9c9c64ff` (`refactor/zoom-slider-router`) | `src/window/zoom_slider.rs` (pure), `src/window/zoom_slider_widgets.rs` (GTK adapter, a front-change listener) |
| 7 | Editor preview plan | Worth exploring | closed 2026-11-24 (diagnostic only; see its section) | none | `src/edit/live_gpu.rs`, `src/edit/editor.rs` |
| 8 | Screensaver style descriptor | Speculative | merged | merge `dece41f2` (`refactor/screensaver-style-spec`) | `src/screensaver.rs`, `src/screensaver/gpu.rs` |
| 9 | Photo mark commands (favourite, rating) | Strong | merged | merge `9f056fe3` (`refactor/photo-mark-commands`) | `src/window/photo_marks.rs` (pure), `src/window/photo_mark_commands.rs` (GTK adapter) |
| 10 | Current photo (`selected_photo`) | Strong | merged | merge `49a93dd4` (`refactor/current-photo`) | `src/infobar_presentation.rs` (precedence, pure), `src/infobar.rs` (`InfoBar::current_photo`) |
| 11 | Window session state | Worth exploring | merged | merge `4f47d674` (`refactor/window-session-state`) | `src/window/session_state.rs` (pure: keys, defaults, clamps, load, record; `SessionStore` seam) |
| 12 | Front surface (widens 6) | Worth exploring | merged | merge `16e816e3` (`refactor/front-surface`) | `src/window/front_surface.rs` (pure precedence + `FrontSurface` reader) |
| 13 | Front-surface change event (follow-up to 12, before 6) | Worth exploring | merged | merge `888408e0` (`refactor/front-surface-events`) | `src/window/front_surface.rs` (state, diff, dispatcher), `src/window/front_mirrors.rs` (listeners) |
| 14 | Browse scope: one value for "what am I browsing" | Strong | merged | merge `16fa04e7` (`refactor/browse-scope`) | `src/db/browse_scope.rs` (pure: `BrowseScope`, `RatingFilter`, `BrowseSnapshot`), `src/window/library.rs` (sidebar mapping, Files check) |
| 15 | One photo-list pipeline (grid, startup, library switch, navigation) | Strong | merged | merge `456325ac` (`refactor/photo-list-pipeline`) | `src/window/photo_list.rs` (pipeline, plain values), `src/window/library.rs` and `build.rs` (GTK adapters) |
| 16 | Photo change: one notification, one fan-out | Strong | merged | merge `41d31b9c` (`refactor/photo-change`) | `src/window/photo_change.rs` (pure: `ChangeKind`, `ChangeView`, `FanOut`), `src/window/photo_change_widgets.rs` (GTK adapter `photo_changed`) |
| 17 | Album list: one owner of the albums as shown | Strong | merged | merge `2d7a5e27` (`refactor/album-list`) | `src/window/album_list.rs` (pure: changes, plan, current results), `src/window/album_list_widgets.rs` (GTK adapter `AlbumList`) |
| 18 | Collection navigation out of `build()` | Strong | merged | merge `ecc8e954` (`refactor/collection-navigation`) | `src/window/collection_navigation.rs` (pure), `src/window/collection_navigation_widgets.rs` (GTK adapter) |
| 19 | Scan events as a reducer | Worth exploring | merged | merge `db8d6588` (`refactor/scan-events`) | `src/window/scan_view.rs` (pure reducer), `src/window/scan_view_widgets.rs` (GTK adapter) |
| 20 | PhotoActionContext shrinks (follows 14, 16, 17) | Speculative | merged (test fixture only) | merge `f598440d` (`refactor/photo-action-context-fixture`) | `src/window.rs` (`#[cfg(test)] PhotoActionContext::for_tests`) |
| 21 | Workspace session: one owner for Editor and Collage open/close | Strong | merged | merge `1ec939c2` (`refactor/workspace-session`) | `src/window/workspace_session.rs` (pure), `src/window/workspace_session_widgets.rs` (GTK adapter `Workspace`) |
| 22 | Tone stage as one deep module (CPU kernel, GLSL kernel, neutrality) | Strong | small fix merged (`1005cbda`); deepening moved to the render pipeline project (C) | | |
| 23 | Window keyboard dispatch: one key → command table | Strong | merged | merge `9af46dec` (`refactor/key-dispatch`) | `src/window/key_dispatch.rs` (pure), `src/window/shortcuts.rs` (GTK adapter) |
| 24 | Metadata panel presentation: Immersive Mode as an input | Strong | merged | merge `e7cc16f1` (`refactor/metadata-panel-presentation`) | `src/window/metadata_panel_presentation.rs` (pure), `src/window/metadata_panel.rs` (GTK adapter, `sync_view`), `src/window/navigation_filter.rs` |
| 25 | Lightbox front request: one invalidation per reason | Worth exploring | closed, no change (`65b34d44`); moved to the render pipeline project (F) | | |
| 26 | Editor opening phase | Worth exploring | small fix merged (`65b34d44`) | | |
| 27 | Photo action targets for Export and Print | Worth exploring | fixed (`65b34d44`) | | |
| 28 | Creative look choice and layer selection in EditSession | Worth exploring | fixed (`65b34d44`) | | |
| 29 | Render from a cached preview (keep the chokepoint whole) | Speculative | closed, no change (`1005cbda`); moved to the render pipeline project (A) | | |
| 30 | Lightbox zoom shows the NEF sensor develop | Worth exploring | saved for later (2026-11-27), not started | | `src/thumbnail/viewer.rs` (`decode_local_raw_for_viewer`, `viewer_nef_source_cache_lookup`), `src/lightbox/render.rs` (`viewer_zoom_decode_target`) |
| 31 | Photo rotation re-projects the Recipe (round five) | Strong | merged | fast-forward of `fix/photo-rotation-recipe` (owner checked by hand 2026-11-28) | `src/edit/rotation.rs` (pure), `db::rotate_photo` |
| 32 | Continuous edit: one undo rule for slider drags | Strong | merged | fast-forward of `refactor/continuous-edit` (`57326d0e`; owner approved 2026-11-28) | `src/edit/continuous_edit.rs` (pure `ContinuousEdit` + adapter `bind_scale`), `model.rs` (`mutate_active`) |
| 33 | Outside photo capabilities (one table per photo kind) | Strong | merged | fast-forward of `refactor/outside-photo-capabilities` (`f8850999`; owner approved 2026-11-28) | `src/photo_capabilities.rs` (pure `PhotoKind::capabilities`), read by `src/infobar.rs` and `src/window/photo_actions.rs`; owner rule `outside-capabilities` |
| 34 | Export run returns a typed outcome | Strong | parked by the owner (2026-11-28; Friday's render pipeline export work covers most of it) | | `src/window/build.rs:4120-4560`, `src/edit/export_batch.rs` |
| 35 | Layer placement shared by Text and Overlays (after 32) | Worth exploring | parked by the owner (2026-11-28) | | `src/edit/overlays_ui.rs`, `text_ui.rs`, `model.rs` |
| 36 | RAW decode plan for the viewer (with 30) | Worth exploring | parked by the owner (2026-11-28) | | `src/thumbnail/viewer.rs`, `src/lightbox/render.rs` |
| 37 | Photo file operations return a Photo change | Worth exploring | small fix merged (fast-forward of `fix/remove-from-library-photo-change`, `e03f5c50`); the operations module parked | | `src/window/photo_actions.rs`, `src/window/availability.rs` |
| 38 | Compare Mode (two-pane culling view); Stage 1 extracts `ViewerPane` from `Lightbox` | Strong | merged into `main` (branch `feature/compare-mode`, deleted) | | `src/lightbox/pane.rs` (`ViewerPane`), `src/thumbnail/viewer.rs` (per-pane retention), `src/lightbox.rs` (per-pane foreground), `src/window/compare_session.rs`, `src/window/compare_widgets.rs` |
| 39 | Compare layout: the session decides sides, roles, pins and the last pair | Strong | merged into `main` with 38 | | `src/window/compare_session.rs` (`CompareLayout`, `Side`), `src/window/compare_widgets.rs` (`render`) |
| 40 | Compare view sync: one rule for whose zoom and pan win | Strong | merged into `main` with 38 | | `src/window/compare_session.rs`, `src/window/compare_widgets.rs` |
| 41 | Opening Compare as one request | Worth exploring | not now (owner, 2026-12-05) | | `src/window/build.rs` (`open_compare`), `src/window/compare_widgets.rs` |
| 42 | Compare takes the Photo change | Speculative | not now (owner, 2026-12-05) | | `src/window/photo_change_widgets.rs`, `src/window/compare_widgets.rs` |
| 43 | Compare panes on `ViewerPane` | Speculative | not now (owner, 2026-12-05); goes against the Stage 3-6 "embedded Lightbox" decision | | `src/lightbox/impl.rs`, `src/lightbox/pane.rs` |
| 44 | RAW source module: one camera-JPEG-or-sensor decision per purpose, typed outcome (sensor, embedded preview, unsupported compression, unsupported camera mode, malformed, decoder failure, cancelled), one fallback (takes in 30, 36, render pipeline D) | Strong | merged 2026-12-07 (fast-forward of `feature/raw-pipeline-282`, recorded in `600cb077`) | | `src/thumbnail/viewer.rs` (`decode_local_raw_for_viewer`, remote copy, `viewer_requests_native_pixels`, `decode_raw_source_for_export_sized`), `src/lightbox/offline.rs`, `src/thumbnail/cache.rs` |
| 45 | Scene-linear high-bit develop for every rawler camera: f32 image type with an explicit colour space, camera-profile abstraction, raw-domain highlight handling before demosaic, recipe RAW stage (EV, WB); one 8-bit compatibility adapter into `apply_recipe` | Strong | merged 2026-12-07 with 44 (fast-forward of `feature/raw-pipeline-282`) | | `src/thumbnail/nef_scene.rs`, `src/thumbnail/viewer.rs`, `src/edit/model.rs`, `src/edit/auto_develop.rs` |
| 46 | Edited RAW looks the same at every size (developed-source cache) | Worth exploring | merged 2026-12-07 with 44 | | `src/thumbnail/viewer.rs`, `src/thumbnail/cache.rs`, `src/lightbox/render.rs`, `src/edit/preview.rs`, `src/collage/render.rs` |
| 47 | Remove the 8-bit compatibility adapter: float tone in `apply_recipe`, RGBA16F in LiveGPU | Worth exploring | steps 1–2 merged 2026-12-07 with 44; step 3 parked by the owner | | `src/edit/render.rs`, `src/edit/tone.rs`, `src/edit/live_gpu.rs` |
| 48 | Settings 2.0 and the Library Manager (issue #284) | Strong | merged | merge `4ea0e0c3` (`feature/settings-revamp-284`)
| 49 | One table for the Files choices (Online, Offline, Missing, Corrupt): own type, one row per choice, typed panel → toolbar call | Strong | merged | merge `c7c2b5b7` (`refactor/files-choice-table`)
| 50 | Photo availability: one decision (offline > missing > corrupt) and one probe shared by the tile badge, the Files checks and the lightbox | Worth exploring | merged | smaller `a8425f6a`; full merge `96e9d54e` (`refactor/photo-availability`, deleted) | `src/grid/tile.rs`, `src/photo_object.rs`, `src/source.rs`, `src/window/photo_list.rs`, `src/lightbox/offline.rs`, `src/lightbox/impl.rs` |
| 51 | CSS layers: shared providers above the themes set geometry only; themes own surfaces and colours | Speculative | small version (quick filters only) 2026-12-08, owner asked; full 51 parked | | `src/css/mod.rs`, `src/css/components/quick_filters.css`, `themes/*/theme.css`, `docs/THEMES.md` |
| 52 | Toolbar actions: one module builds every header-tools and InfoBar button (native image-button, one class, accessible name, centred); one CSS contract (geometry above the themes, `pic_toolbar_*` colours below them); 4 px gap | Strong | merged | `3b4e216e` on `main`
| 53 | Toolbar action icons: Adwaita baseline, no duplicate glyphs, optical outliers and ambiguous meanings fixed | Worth exploring | merged | `0d538d44` on `main`
| 54 | Theme bar heights through one bar contract | Speculative | deferred (owner, 2026-12-08) | | `themes/*/theme.css` |
| 55 | Background activity: one operation recording seam for transitions and persistence | Strong | merged 2026-12-09 | fast-forward of `feature/background-activity-system` to `155f59d2` (branch deleted)
| 56 | File outcomes: one typed vocabulary for persistence, counts and report filters | Worth exploring | merged 2026-12-09 | fast-forward of `feature/background-activity-system` to `155f59d2` (branch deleted)
| 57 | One operation handle for every producer: unique id, library ownership, own cancellation, exactly-once completion | Strong | merged 2026-12-09 | fast-forward of `feature/background-activity-system` to `155f59d2` (branch deleted)
| 58 | Activity view: popover rules (sections, footer, Clear meaning, badge, titles) decided without GTK | Strong | merged 2026-12-09 | fast-forward of `feature/background-activity-system` to `155f59d2` (branch deleted)
| 59 | Failure actions: one place decides Locate, Open folder, Copy and Retry for Activity and Operation Reports | Worth exploring | merged 2026-12-09 | fast-forward of `feature/background-activity-system` to `155f59d2` (branch deleted)
| 60 | Report store: one owner for the report schema, SQL and persistence worker | Worth exploring | merged 2026-12-09 | fast-forward of `feature/background-activity-system` to `155f59d2` (branch deleted)
| 61 | Library-scoped activity state | Speculative | merged 2026-12-09 | fast-forward of `feature/background-activity-system` to `155f59d2` (branch deleted)

## Write-ups of rounds one to nine, and of 78 and 84

### Round nine (2026-12-08): toolbar buttons

Owner's scope: a read-only audit of the top and bottom toolbar buttons (GTK/libadwaita use, constructors, icons, CSS, theme overrides, measured allocations, icon weight), then one shared toolbar standard. Report: `architecture-review-2026-12-08-toolbar.html` (scratch). Owner approved A (52), then B (53) in a separate commit; C (54) deferred.

Audit facts (measured under Xvfb, 8 themes, `main` @ `6bf09c66`): every header-tools and InfoBar button was already 34×34 with a 16 px glyph in every theme (Rating 54 wide); the gap was 2 px in the header and 6 px in the InfoBar; the Immersive button carried the header class outside `.pic-header-tools`, so it stretched with the header (34×36 in iDark/Terminal, 34×38 in lars); the +12 contract set every surface colour, so the themes' `.photo-action-button` surfaces were dead; it also used two hover colours (header 0.09 `@theme_fg_color`, InfoBar 0.14 `@headerbar_fg_color`).

#### 52 · Toolbar actions (stage A)

Owner decisions: 4 px gap in both bars; native 34×34 buttons and 16 px symbolic icons; Rating keeps its wider box; shared native constructors and one styling contract; flat by default, theme appearance allowed without touching geometry; no blind reactivation of old theme CSS (before/after screenshots first); theme-owned bar heights; native window controls untouched.

Decisions (made by the agent):

1. **Module `src/toolbar_action.rs`** (`crate::toolbar_action`): `icon`, `toggle`, `menu` (name + tooltip), `row()` (a horizontal box with `SPACING` = 4, centred), `adopt(widget, name)` for buttons with a custom child or built elsewhere. Every action: native `image-button` where GTK gives one, `flat` (a MenuButton gets `has-frame = false` instead), class `pic-toolbar-action`, `valign`/`halign` centre, no `hexpand`, and a short accessible name (the tooltip stays the description; names do not change when tooltips do).
2. **Geometry kept, not re-derived.** The box stays 32 px content + 1 px border (34) with zero padding: native Adwaita padding (5 px) would widen the Rating and 1:1 buttons, an unrelated layout change. `set_size_request(34,34)` and the two extra requests are gone; CSS alone sizes every action, as it already did in the header.
3. **One contract, two files.** `toolbar_actions.css` (renamed from `toolbar_action_consistency.css`, +12) sets geometry and states and no colours; `toolbar_action_colours.css` (−1) defines `pic_toolbar_bg`, `_border`, `_hover_bg`, `_active_bg`, `_checked_bg`, `_checked_border`, `_focus` (pattern of candidate 51). One hover for both bars: `alpha(currentColor, 0.10)` (`currentColor` inside a named colour resolves at the button; checked under Xvfb). The Properties-shown state uses the checked colours (was 0.25/0.40).
4. **Classes.** `pic-header-action` is gone; `.pic-header-tools` stays as the header row's name (Corner Style selectors). InfoBar actions keep `photo-action-button` as a theme hook for the More-menu rows.
5. **Migrated:** every InfoBar action, the selection Clear button, the header tools (Focus mode, date browser, Sort, Filters, Rating filter, layout toggle), the header overflow, the Immersive button. The header fold's per-tool width uses `SPACING` instead of a literal 2.
6. **Theme CSS not reactivated.** The colour defaults reproduce today's flat look; no theme was given new `pic_toolbar_*` values in this stage, and dead theme rules were left in place. The dead `metadata-header-toggle` geometry and colour rules in `metadata_filter_layout.css` were removed (the contract has owned that button since October).

Verification (2026-12-08, stage A): `cargo check --locked` (no new warnings); `infobar::` unit tests; owner guard (same 8 hits as `main`). New display test `toolbar_actions_share_one_geometry` (`window/responsive_tests.rs`; every mapped header and InfoBar toolbar action 34 tall and 34 wide except Rating, 16 px glyph, 4 px to its neighbour, one vertical centre per bar, focusable; Focus mode toggle shows `:checked`; the Rating filter menu opens), run per theme by `scripts/test-toolbar-actions.sh`: all 30 themes pass (lars first failed on a test bug: its header padding is asymmetric, so the check compares actions with each other, not with the bar's border box). HiDPI: `GDK_SCALE=2` on PIC-Default and iDark passes (the script doubles the Xvfb screen; on a 1920×1080 screen at scale 2 the header correctly folds to 4 tools). Before/after screenshots of all 30 themes (`main` with the same test vs the branch): same look, tighter gaps, nothing reactivated. The test registers the bundled icons as `main` does; without that the screenshots showed GTK's missing-icon placeholder for the custom icons (test-only). Pre-existing on `main`, same failure on both: `normal_window_shrinks_like_immersive_by_folding_header_tools` ("normal mode trapped at 1175 for 900") and `infobar::responsive_tests::compact_toolbar_keeps_actions_usable_and_restores_wide_layout` (`infobar_responsive_tests.rs:139`); not investigated.


#### 53 · Toolbar icons (stage B)

The shared registry in `src/toolbar_action.rs` names the symbolic glyphs used by the header and InfoBar. One layout cycle supplies the next layout, its icon and its tooltip. Grid, Photo Wall, Masonry and Honeycomb use matching 16 px silhouettes with distinct tile patterns. Collage uses layered photos, Compare uses two side-by-side frames, and Edit uses adjustment sliders. Filters uses a funnel. Files Missing uses a photo frame with an × from the existing Files choice table. Libraries and Export retain their glyphs. All new assets use the existing GTK symbolic GResource path and Stage A's flat geometry and colour contract.

Verification (2026-12-08, stage B): `cargo check --locked`, 25 targeted unit tests, the Photo Wall toggle and scroll-anchor display test, and `scripts/test-toolbar-actions.sh` across all 30 themes. The toolbar test covers symbolic icon lookup, the four layout states, Files Missing and the Stage A geometry. Inspected rendered toolbar crops for PIC Default, Terminal and Latte. Two themes passed on rerun after the screenshot helper learned to redraw when GTK supplies an empty frame. The presentation owner guard reports the same eight existing hits. Historical theme appearance restoration and the known responsive failures remain deferred.

Stage B visual polish: widened the Collage and Compare silhouettes within their 16 px canvases and shared the Compare glyph between the InfoBar and Compare Mode. Promote, Compare, Sync, Pin and Done now use the toolbar contract. Labelled actions keep their natural widths, the Pin remains 34 by 34, and the centre group uses a 4 px gap. Compare and Sync use the shared checked tint with the theme accent foreground. The Sync chain uses filled outlines for reliable symbolic recolouring. Verified with toolbar and Compare header checks across all 30 themes, rendered crops of PIC Default, Latte and Terminal, the Compare display regression, 47 targeted unit tests and `cargo check --locked`.

InfoBar More polish: the same controls and saved photo-action order now serve the bar and the drawer. More uses flat, aligned action rows and a wider zoom slider. The visibility controls stay above a scrollable action list, so hiding buttons cannot make the popover demand the height of every action. The chooser keeps the existing visibility settings and order controls. Verified with all 30 themes, rendered crops of PIC Default, Latte and Terminal, reorder and visibility regressions, and a 420 px window on an 800 by 480 display. The PIC Default regression reopened More with Properties open and photo actions hidden.

InfoBar More follow-up: a flat overflow action list ends with Customise toolbar. A separate libadwaita dialog owns visibility, drag and keyboard reordering, the temporary More-only mode and restoring defaults. It retains the saved visibility and order settings. Rating and Add to Album close More before opening their existing picker on the toolbar anchor. Verified normal, narrow and maximised rendered menus and dialogs, a 420 px InfoBar on an 800 by 480 display, and reloading and restoring saved visibility and order. Representative theme checks passed for Latte, PIC Dark and Christmas Cranberry. The More viewport now holds its horizontal position during resize so GTK focus scrolling cannot clip the icons or the start of a label. Verified by resizing with More open in the same three themes. More uses a compact 96 px zoom slider. Customisation rows show the action glyphs beside their visibility checkboxes, with drag handles and Ctrl+Up or Ctrl+Down for reordering.

### Round eight (2026-12-08): filters panel, concluded

Owner's scope: the metadata filter panel, the Files choices and the photo availability behind them, and how theme CSS reaches the panel. Report: [`architecture-review-2026-12-08-filters.html`](architecture-review-2026-12-08-filters.html). Concluded 2026-12-08: 49 merged (`c7c2b5b7`), the panel count fix merged (`16888ddf`), 50 merged as a smaller version (`a8425f6a`; the single offline/missing/corrupt precedence and the viewer's `original_available` write are parked), 51 waits for a second theme family to hit the same wall. All round-eight branches deleted.

#### 49 · Files choice table (merged 2026-12-08, merge `c7c2b5b7` of `refactor/files-choice-table` @ `1152b51b`; branch deleted)

Owning module: `db::FilesChoice` (`src/db/files_choice.rs`). Follow-ups: the panel count bug of item 6 is fixed (`16888ddf`); candidate 50 done as a smaller version (`a8425f6a`), the rest parked.

Decisions (made by the agent, per the owner's standing rule; behaviour of Online, Offline, Missing, Corrupt, ratings and Smart Albums unchanged):

1. **One toolbar value, not two scope fields.** The toolbar has one radio group and one saved setting, so a star rating and a Files choice are mutually exclusive. The scope keeps one `rating: RatingFilter` whose Files arm is `RatingFilter::Files(FilesChoice)`. Two separate scope fields (the report's wording) would need an "at most one is set" invariant the type gives for free. `RatingFilter::sql` names `Files(_) => "1"` explicitly, so SQL still never filters by one. Renaming `RatingFilter` (it now means "toolbar choice") was left out: about 100 mechanical edits for no behaviour.
2. **The table is a new module, `src/db/files_choice.rs`** (`db::FilesChoice`), next to `browse_scope.rs`. `row()` is one exhaustive `match`, so a new choice cannot compile without its row. A row holds: `key`, `toolbar_label`, `name` (the panel label and the Smart Album "left out" name; they were equal for every choice), `tooltip`, `icon`, `follows_availability`. The check is `FilesChoice::keeps(&Photo)` (exhaustive `match`; db already depends on `crate::source`).
3. **Two orders kept, both in the module.** The panel lists Online, Offline, Missing, Corrupt photos (`ALL`); the toolbar lists Corrupt, Offline, Missing, Online (`TOOLBAR_ORDER`, not a reversal). The table test checks `TOOLBAR_ORDER` is a reordering of `ALL`. Unifying the two orders is a visible change for the owner to decide, not part of 49.
4. **Typed panel → toolbar call.** `MetadataPanel::new` takes `Rc<dyn Fn(RatingFilter)>`, not `Fn(&str)`. The toolbar builds its checks from `rating_menu()` (`window/library.rs`: Clear, the stars, then `TOOLBAR_ORDER`) and the panel's choice finds its check by value. The Rating facet row reads `RatingFilter::from_key(value)` ("0" is Unrated, as before).
5. **Sites now reading the table:** toolbar menu, labels and icon (`toolbar.rs`, `RatingFilter::icon`), the panel's Files menu, active state and chip (`metadata_panel.rs`), `apply_files_check` (`photo_list.rs`), `AlbumRules::capture` (`filters.rs`), the availability refresh (`build.rs`, `follows_availability`). `is_files_choice` is gone (`files_choice()` returns the typed choice). `RULE_RATINGS` and the Smart Album error text are unchanged.
6. **Out of scope:** the panel's photo count ignored Files choices (`count_matching`; fixed separately 2026-12-08, see the bullet below). Candidate 50 would put each row's check behind the availability module.

Tests: `db::files_choice::tests::every_files_choice_has_one_row_with_its_key_labels_icon_and_refresh` (the table), `window::photo_action_tests::toolbar_rating_menu_offers_every_choice_once_in_menu_order` (it caught the toolbar order during the work), and the updated `db::browse_scope` tests. Existing `photo_list` Missing/Offline/Online/Corrupt tests and the Smart Album capture tests pass unchanged. Verified 2026-12-08: `cargo check --locked`, targeted tests, the owner guard (same 8 hits as `main`), and one Files → Missing click in a private Xvfb run (2 Missing photos shown, setting `missing`, Files active, toolbar icon `image-missing-symbolic`).


- **49 · Files choice table (recommended first).** Adding Missing (`7d8a953c`) touched about nine sites, and at least six of them drop a forgotten entry silently. Among them: `from_key` `_ => All`, `is_files_choice`, the toolbar's string lookup (`choices.find(key)`, the bug behind an earlier silent Files → Missing), `apply_files_check` `_ => {}`, `AlbumRules::capture` `_ => None`, and the `matches!` at `build.rs:528`. The panel → toolbar call is `Fn(&str)`. Deepening: a Files choice type separate from star ratings, with one table (key, labels, tooltip, icon, check, availability refresh, Smart Album notice name) that both menus are built from. Table test over every choice.
- **50 · Photo availability.** The badge (`tile.rs` `refresh_warning_badges`), the Files checks (`photo_list.rs`) and the lightbox decide separately. The lightbox writes a per-file answer into `original_available` (meaning "source reachable"): `lightbox/impl.rs:2648-2652`, `lightbox/offline.rs:313`. Suspected bug, read from the code and not reproduced: after a missing photo is opened in the viewer, its gallery badge changes from Missing to "!" and stays (`virtualization.rs` `apply_folder_availability` only touches changed folders). The badge probe's hang protection (lanes, 2 s watchdog, stalled folders) is tile-only, so the Missing filter's checks have none. Deepening: one availability module (facts → state, one precedence) and the probe split out of the tiles.
  - **Reproduction attempt (2026-12-08, private Xvfb, `main` @ `16888ddf`): not reproduced.** Opening a Missing photo (folder online) shows the viewer's "!" and "Original unavailable — no cached preview", and the viewer does write `original_available(false)` onto the gallery's own object (`photo_actions.rs` opens the lightbox with `gallery.photo_objects()`). Back in the gallery the badge stays Missing, also after a zoom change rebinds the tiles: the model replace that follows reconciles every object to folder state (`virtualization.rs` `refresh_folder_availability`). So the flag is overloaded, but the user-visible bug is masked. The other two reasons for 50 stand: three deciders, and the Missing filter's file checks have no share-hang protection.
  - **Smaller version (owner, 2026-12-08), merged to `main` 2026-12-08 (merge `a8425f6a` of `refactor/photo-availability` @ `f62b9303`; branch deleted).** Decisions: (1) the viewer keeps writing `original_available`: it reads that flag as "the original is readable" in six places (zoom render, prefetch, corrupt path, reconnect retry), so changing what it writes would change viewer behaviour for a bug that is masked; left for the full 50. (2) New module `source::original_probe` (`OriginalProbe`): a bounded check any thread can call (per-calling-thread helper thread, 2 s stall, stalled folders skipped 60 s, at most 4 stuck checks; a set-aside helper frees its slot when it ends). (3) `FilesChoice::keeps(Missing)` asks it; no answer means not Missing (as the badge shows no Missing badge while unchecked). (4) The badge probe in `grid/tile.rs` keeps its lanes, batch, watchdog and stuck cap, and shares only the stalled-folder memory (`folder_stalled`/`mark_stalled`), so a share that hung for either is skipped by both. (5) Recheck on return (owner asked, 2026-12-08): when the window becomes active, the tiles on screen drop their 30 s "recently checked" mark and ask again (`Gallery::recheck_visible_originals`, `SquareTile::recheck_original`, hooked on `is-active` in `window/build.rs`); event driven, no idle polling. Trace `PIC_MISSING_TRACE`. Owner test on the real library (FB-All, NTFS drive and an NFS share): delete → Missing on return, restore → badge cleared on return, no stalls. One precedence for offline/missing/corrupt across badge, filter and viewer stays open (the full 50).
  - **Full 50 (owner: "do 50", 2026-12-08), merged 2026-12-08 (merge `96e9d54e` of `refactor/photo-availability`; branch deleted).** Decisions (made by the agent): (1) Pure module `source::availability::Availability` (`decide(source_reachable, original_missing, corrupt)`: offline > missing > corrupt > present; `original_readable()` = present or corrupt); `PhotoObject::availability()`/`original_readable()` feed it the object's facts. (2) The tile badge (`refresh_warning_badges`) and `FilesChoice::keeps` (Missing, Corrupt) ask it. Behaviour change: Files → Corrupt now leaves out a photo whose folder is offline, as the badge already did. (3) The viewer no longer writes Offline for an unreadable file in a reachable folder: `lightbox::record_unreadable_original` sets `original_missing` there and `original_available(false)` only when the folder is offline; Retry clears missing when the file is back. `original_missing` became a GObject property so the viewer's reconnect tracker hears both facts (it tracks `original_readable`). (4) The viewer's five render reads use `original_readable()`; the two `build.rs` reads that trigger a folder rescan stay on `original_available` (folder state). (5) The viewer shows a Missing badge (amber like the tile, `.viewer-text-warning`; a button opening the same Retry/Remove dialog as "!") and "Original file missing" notices for a Missing photo; "!" stays for an offline source (owner's manual test asked for it). (6) The probe stays as merged in the smaller version (tiles keep their lanes and watchdog, sharing stalled folders); no further split. Tests: `source::availability::tests` (precedence table, readability); `db::files_choice` and `source::original_probe` tests pass; display tests not run (owner: CPU only, minimal testing). Owner manual test (NTFS drive, renamed file): badge stays Missing after the viewer, viewer shows Missing, Files → Missing lists it. Same merge: Files → Missing reads one folder listing per folder (`OriginalProbe::batch`, `FilesChoice::retain`; 8,794 photos ~1 s → 45 ms, `d462af27`) and the filter panel's Files list allows one choice at a time.
  Tests: `source::original_probe::tests` (fake slow check: answers, hung check gives no answer and skips its folder, stuck cap until release, folder marked elsewhere is skipped) and `db::files_choice::tests::missing_asks_the_shared_original_probe_and_skips_a_stalled_folder`; existing photo-list Files tests pass. Xvfb check: badges ("!", Corrupt, two Missing) unchanged and Files → Missing shows "2 photos".
- **51 · CSS layer contract.** `quick_filters.css` (+15) sets backgrounds and `@theme_fg_color`/`@accent_color` above the themes (+3), so themes cannot style the panel; `7d8a953c` added `.metadata-filter-body` as an escape hatch for the Christmas themes. Not now: touches 30 themes for one panel's friction.
  - **Small version (owner, 2026-12-08).** `quick_filters.css` (+15) keeps its geometry and resets but sets no colours: it reads named colours (`pic_filter_surface`, `_hover_bg`, `_active_fg`, `_focus`, `_separator`, `_dim_fg`) whose defaults live in `quick_filter_colours.css` at `APPLICATION - 1`, below every theme (themes sit at +1 or +3), because GTK takes a named colour from the highest-priority provider defining it. Defaults equal the old values, so no theme changes look; any theme can now `@define-color pic_filter_*`. The Christmas `.metadata-filter-body` escape hatch stays (not migrated). Documented in `docs/THEMES.md` "Quick filter colours". Full 51 (the same rule for every provider above +3, a guard script) parked.
- **Related small bug (separate), fixed 2026-12-08 (merge `16888ddf` of `fix/panel-files-count` @ `3cb4a2be`; branch deleted):** the panel's photo count (`count_matching`) ignored Files choices: "10 photos" while Missing showed 2. Under a Files choice it now loads the scope's photos and counts those `FilesChoice::keeps` (on the panel's worker thread). Test `db::filters::tests::count_applies_the_files_choice_like_the_grid`; Xvfb check: Files → Missing shows "2 photos".

### 1 · Thumbnail presentation
None recorded.

### 2 · Sidebar presentation
- `src/window/layout.rs`: the `compact_dock.connect_visible_notify` guard still hides the compact dock directly while Immersive Mode is active. It predates `SidebarWidgets`, and is the one known exception allowed in `scripts/check-presentation-owners.sh` (`dock.set_visible(false);`). Moving it into the adapter removes that allowlist entry.
- `SidebarCells` (`src/window/sidebar_widgets.rs`) still shares mirror cells with "readers not yet moved onto the adapter".

### 3 · Properties presentation
None recorded. `src/window/immersive.rs` still sets the Properties split's pin and collapse while immersive. That is layout, not visibility, so it is outside what `PropertiesWidgets` owns. Still true after 24 (2026-11-27), which left it out of scope.

### 4 · InfoBar decides what it shows
**Decisions (2026-11-23, by the owner):**
1. **Notify is in scope.** The InfoBar watches `notify` on the photo it shows (rating, favourite, metadata fields; it already watches `thumbnail-available`). This lets the manual refresh calls go, as a later stage after the mode choice has moved.
   **Revised 2026-11-23 (stage 4), by the owner:** no notify handler. Checking showed it could replace only 5 of the 10 refresh calls:
   - `PhotoObject::set_from_photo` (scanner updates) writes fields without emitting notifications.
   - Editor save works on a new object (`PhotoObject::from_photo`).
   - Rename and context-menu favourite change the context-menu object, which may not be the shown one.

   Instead, `InfoBar::photo_updated` stays the one explicit way to report a change, and it rewrites only what changed. Don't re-propose notify without first making `set_from_photo` notify, which is a performance question on large libraries.
2. **`selected_photo` is left alone.** The `Rc<RefCell<Option<PhotoObject>>>` in `window/build.rs`, kept in step by hand, is not changed. Record it here as follow-up work when the candidate merges.
3. **Branch `refactor/infobar-presentation`** from `main`, merged with a merge commit like candidates 2 and 3.

**The problem** (verified at `8a5bddeb`). The InfoBar shows one of three states: empty, one photo's metadata, or the multi-selection strip. Callers choose the state themselves through three methods that must be called in the right order:
- `set_selected_photos(count, photos)`: 0 also clears the photo; 1 only switches to the metadata page and leaves the old photo showing; 2 or more shows the strip. Collage is checked inside.
- `show_photo_metadata()`
- `set_photo(Option<&PhotoObject>)`

Six places each choose the state, with different rules:

| Place | What it does |
|---|---|
| `window/build.rs`, the `grid::Gallery::new` focus callback | Guards on lightbox and date-browser overview; on `None`, calls `show_photo_metadata` first. |
| `window/build.rs`, `connect_selection_preview_changed` | Same guard, then `set_selected_photos`. |
| `window/build.rs`, `lightbox.root.connect_visible_notify` (the second one) | Re-reads the gallery selection when the lightbox hides. |
| `window/build.rs`, `sync_date_browser_photo_info` | Its own `match count`. |
| `window/build.rs`, the date-browser overview callback | `show_photo_metadata` then `set_photo(None)`. |
| `window/layout.rs`, `main_stack.connect_visible_child_notify` | Re-reads the selection on the Photos page; no lightbox guard. |

About 12 refresh calls of `set_photo(Some(&photo))` follow a change to the photo:
- `window/build.rs`: editor `saved`, favourite, rating buttons, rotate, rating shortcut, two scanner `PhotosUpdated`/`PhotosIndexed` paths.
- `window/photo_actions.rs`: bulk recipe finish, favourite, rename.

`set_photo(None)` resets stay in: window build, library switch, and trash in `photo_actions.rs`.

**Planned stages:**
1. A pure model with no GTK and table tests.
2. The InfoBar applies it through events (surface, selection, focus, lightbox photo), writing only what changed. The old `set_selected_photos`, `show_photo_metadata`, `set_photo` and `set_collage_active` stay as thin wrappers over the same write helpers, so callers are unchanged.
3. Move the six callers, the refresh calls and the InfoBar's own tests onto the events, then delete the old wrappers and the temporary `dead_code` allowances.
4. `photo_updated` rewrites only what changed: filename, metrics, rating and favourite are compared through `PhotoSummary`, and the preview is redrawn only when its thumbnail, rotation, edit recipe or object changes (see decision 1).
5. Docs: GLOSSARY term, an InfoBar entry in AUDIT-INDEX (it has none yet), this file, and an owner rule in `scripts/check-presentation-owners.sh`.

**Follow-up after merge:**
- `selected_photo` in `window/build.rs` is still kept in step by hand beside the InfoBar events (decision 2). Resolved by candidate 10: the InfoBar owns the current photo.
- The gallery focus callback in `window/build.rs` keeps its own lightbox/overview guard, because it also guards the Properties panel and `selected_photo`. The InfoBar no longer needs it.
- `infobar::responsive_tests::compact_toolbar_keeps_actions_usable_and_restores_wide_layout` failed at "Rotate should leave the action menu open" (found 2026-11-23, before candidate 4). Fixed 2026-11-23: Rotate never closed the menu; under Xvfb GTK's autohide closed a menu opened right after a resize, with or without the click. The test now makes sure the menu is open before checking Rotate.

**Tests to keep green** (Xvfb 1920×1080, Wayland unset):
- `multiselection_centers_existing_actions_and_restores_toolbar`
- `rating_indicator_updates_when_lightbox_photo_changes`
- `selected_preview_appears_when_grid_thumbnail_finishes`
- `selection_count_and_clear_stay_outside_the_thumbnail_scroller`

Add one display test that rates a photo with no explicit refresh.

### 9 · Photo mark commands (merged 2026-11-23)
Recommended over 7 because it is the only open candidate with behaviour users can hit today. Verified at `1e627b0a` (`build.rs` unchanged since):
- Favourite toggle: the InfoBar uses `ids.len() > 1 || !photo.favorite()` (`build.rs:4173`); the context menu uses `!favorite_photo.favorite()` (`photo_actions.rs:578`).
- Rating: the button toggles back to 0 on the same rating (`build.rs:4229`); the digit key does not (`:5512`).
- The InfoBar favourite re-runs `refresh_grid` under active filters (`:4192`); the context menu doesn't, and doesn't refresh Properties.
- Sidebar counts: the favourite paths use `refresh_library_counts`; both rating paths use `update_library_counts`.
- The target rule `lightbox visible ? [photo] : gallery.selected_photo_ids(Some(id))` is written 3 times (`:4168, :4224, :5507`). Export (`:5258`) and Print (`:5331`) use the selection without the lightbox guard; not confirmed whether that is intended.

**First step:** decide with the owner which toggle and refresh rules are correct, then a pure module that returns the target set, the new values and a refresh plan, with table tests; one GTK adapter applies the plan.

#### Investigation (2026-11-23, at `ef47462a`, no code changed)
Five entry points write marks. There is no favourite keyboard shortcut, no rating item in the photo menu, no mark control inside the lightbox itself (it uses the InfoBar and photo menu), and no undo for marks (only edit recipes have history).

| | InfoBar heart (`build.rs:4164`) | Photo menu favourite (`photo_actions.rs:572`) | InfoBar stars 1-5 (`build.rs:4219`) | Digit keys 0-5 (`build.rs:5500`) | Sidebar folder favourite (`layout.rs:568`) |
|---|---|---|---|---|---|
| Anchor | `selected_photo` | the right-clicked object | `selected_photo` | `selected_photo` | the folder |
| Targets | lightbox shown ? `[anchor]` : `gallery.selected_photo_ids(Some(anchor))` | `gallery.selected_photo_ids(Some(clicked))`, **no lightbox guard** | as heart | as heart | folder subtree, non-trashed |
| New value | `ids.len() > 1 \|\| !anchor.favorite()` (multi always adds) | `!clicked.favorite()` (multi follows the clicked photo) | single and same rating → 0, else N | always N (0 clears; 6-9 swallowed) | explicit add/remove |
| Write | per-id `db::set_favorite`, no transaction, ignores `trashed` | same | `set_rating_for_photos`, one transaction, `trashed = 0` | same | one statement |
| On failure | `eprintln`, return; earlier ids already written, UI not updated | error dialog, return; same partial write | `eprintln`, nothing written | `eprintln` | error dialog |
| Objects | anchor + `gallery.update_favorites` | clicked + `update_favorites`; swaps `selected_photo` to the clicked object when ids match | anchor + `update_ratings` | same | none |
| InfoBar | `photo_updated` (not on the removal branch) | `photo_updated` only if clicked = `selected_photo` | `photo_updated` | `photo_updated` | none |
| Properties | `show_photo(Lightbox, …)` even from the gallery | none | `show_photo(Lightbox, …)` | `show_photo(Lightbox, …)` | none |
| Leaves view | Favourites + unfavourite → `remove_photos` + `lightbox.remove_photo(anchor)`; any metadata filter → `refresh_grid` | Favourites → `remove_photos` + `lightbox.remove_photo` per id; metadata filters ignored | rating filter, Ratings/Rating(n) sidebar or rating sort → `refresh_grid`; metadata `Rating` filter ignored; lightbox untouched | same | always `refresh_grid` |
| Sidebar counts | `refresh_library_counts` (rebuilds rows) | same | `update_library_counts` (labels only) | same | `availability_refresh` |

**Inconsistencies and what they cost:**
1. Multi-selection favourite: the heart can only add (no way to unfavourite a selection from the InfoBar); the menu follows the clicked photo, so the same selection gives opposite results from the two controls.
2. Photo menu in the lightbox targets the gallery selection, so it can change photos that are not on screen while the heart in the same view changes one (to confirm with a display test: depends on whether the gallery selection still contains the shown photo).
3. Stars toggle back to 0 on the same rating, digits don't; stars toggle only for a single photo. Reasonable as two intents, but undocumented.
4. Favourite failures half-apply: earlier ids are in the database, UI shows the old state, and the InfoBar path tells nobody. Favourite can also mark trashed photos; rating can't.
5. Membership: metadata filters (`db::filters::Filters`, which include `Favorite` and `Rating` fields) trigger a rebuild only on the heart path; a metadata `Rating` filter never does, so a re-rated photo stays visible. Ratings never update the lightbox collection; Favourites removal does.
6. Properties: the docked gallery panel is never refreshed after a mark (all paths pass `PropertiesSurface::Lightbox`); the menu path refreshes neither panel.
7. Collage selection mode: `Gallery::selected_photo_ids` returns the collage ids with no fallback, so an empty collage selection writes nothing while the anchor object (and InfoBar) shows the new value. The InfoBar keeps photo actions enabled in Collage (`photo_actions_enabled`). Not reproduced yet.
8. Two sidebar refreshers for the same count change; `refresh_library_counts` rebuilds rows for no structural reason (row visibility does not depend on the counts).
9. The target rule is written 3 times in `build.rs` and a 4th, different way in the menu.

**Proposed module boundary (Photo mark commands).** Pure module `src/window/photo_marks.rs` (`include!`d like its neighbours, or a `mod` if the owner prefers), no GTK, no state of its own:
```rust
pub(super) enum MarkIntent { ToggleFavorite, ToggleRating(u8 /*1..=5*/), SetRating(u8 /*0..=5*/) }
pub(super) enum Front { Gallery, Lightbox }
pub(super) struct MarkRequest<'a> {
    intent: MarkIntent,
    front: Front,
    anchor: PhotoMarks,                 // id, favorite, rating as read from the anchor object
    selection: &'a [PhotoMarks],        // gallery selection with fallback, read by the adapter
    view: ViewMembership,               // favourites view, rating filter/sidebar/sort, metadata Favorite/Rating fields
}
pub(super) struct MarkPlan { ids: Vec<i64>, change: MarkChange /* Favorite(bool) | Rating(i32) */, membership: Membership /* Keep | Remove(ids) | Rebuild */ }
pub(super) fn plan(request: MarkRequest) -> Option<MarkPlan>;   // None: nothing to do (empty target)
```
One GTK adapter, `PhotoMarkCommands` (window-level `Rc`, cloned into the five handlers): `run(&self, intent, anchor: &PhotoObject) -> Result<()>` reads the live front/selection/view, calls `plan`, writes once (new `db::set_favorite_for_photos`, one transaction, `trashed = 0`), then on success only: updates gallery objects and the anchor, `InfoBar::photo_updated`, the Properties panel on screen, `sidebar::update_library_counts`, and applies `membership` (gallery and lightbox together). On error nothing in the UI changes and one error path reports it. Entry points shrink to `commands.run(MarkIntent::…, &photo)`. The folder favourite keeps its own target (a folder) but can reuse the adapter's post-change step. No cached marks: values are always read from the `PhotoObject`s and the database.

**Decisions needed before implementation:**
1. ~~Multi-selection favourite rule.~~ **Decided 2026-11-23 by the owner:** if every target is already a favourite, remove them all; otherwise add them all. The heart and the photo menu both use this rule. A single photo simply toggles.
2. ~~Stars vs digits.~~ **Decided 2026-11-23 by the owner:** keep two intents. Stars toggle (same rating → 0); digit keys always set (0 clears). For a multi-selection, the stars clear to 0 when every target already has that rating, otherwise set it (same rule as decision 1).
3. ~~Photo menu in the lightbox.~~ **Decided 2026-11-23 by the owner:** in the lightbox every mark control, the photo menu included, changes only the photo on screen.
4. ~~Leaving the view.~~ **Decided 2026-11-23 by the owner:** one membership rule for Favourites, rating filters/sidebar/sort and metadata `Favorite`/`Rating` filters. A photo that no longer matches leaves the gallery, and the lightbox drops it and moves to the next photo (today's Favourites behaviour, now for every view rule).
5. ~~Failure.~~ **Decided 2026-11-23 by the owner:** one transaction for favourites too, so nothing half-applies, and a self-dismissing message on every entry point, no dialog. Reuse `OperationProgress::finish` (`window/operation_progress.rs:408`, hides after `FINISH_HIDE_AFTER`), which bulk edit failures already use; no new widget.
6. ~~Collage selection mode.~~ **Decided 2026-11-23 by the owner:** marks apply to the photos ticked for the collage; with none ticked, `plan` returns nothing and no object or InfoBar changes (fixes the UI-only change).
7. ~~Scope.~~ **Decided 2026-11-23 by the owner:** the sidebar folder favourite stays out except for reusing the adapter's post-change refresh; undo for marks stays out.

All seven decisions are settled. Started 2026-11-23 on branch `refactor/photo-mark-commands`.

**Stages:**
1. Pure `plan` in `src/window/photo_marks.rs` with table tests (targets per front, favourite rule, star/digit rule, membership). Done: `d7e3d0ae`. Membership is precise: the Online/Offline/Corrupt toolbar filters and unrelated metadata filters no longer force a rebuild (today any non-All rating filter, and any metadata filter on the heart path, does).
2. `db::set_favorite_for_photos`: one transaction, skips trashed photos. Done: `5c8be17f`; test `favourites_for_photos_skip_trashed_and_write_all_or_nothing` forces a failure on the last photo with a trigger.
3. GTK adapter `src/window/photo_mark_commands.rs` (`run`, `preview`, `reload_shown_photo`) over `PhotoActionContext`, which gained `rating_filter`. The heart, stars, digit keys and photo menu call `run`; the menu's label comes from `preview`; the folder favourite calls `reload_shown_photo`. Gallery gained `selected_photos`, `collage_selection_mode` and `contains_photo`. A failed write shows a notice through `OperationProgressUi::finish` unless an operation is running (then it is only logged). Display test `marks_change_a_whole_selection_or_nothing`. Done: `1a8a7771`.
4. Docs: GLOSSARY term **Photo marks**, AUDIT-INDEX rows and a Quick-Edit row, this file, and owner rule `photo-marks` in `scripts/check-presentation-owners.sh` (library and gallery mark writes only in `photo_mark_commands.rs`; the four `library.rs` rating-filter test fixtures are allowed). Done: `2a07053c`.

**Follow-up after merge:**
- Not covered by a test, checked by hand by the owner on 2026-11-23 and working: the lightbox moving on when a rating change takes the shown photo out of a rating or metadata view, and the gallery Properties panel refreshing.
- A failed write while an export or scan owns the progress bar is only logged (`eprintln`), so the running job's bar is not ended.
- Other photo-menu actions (album, remove, export) still target the gallery selection inside the lightbox; decision 3 covered marks only.
- `selected_photo` (candidate 10) is still kept in step by hand; the adapter reads it as the shown photo. Resolved by candidate 10: the adapter reads `InfoBar::current_photo`.

Changes users would notice: the heart can unfavourite a selection; the lightbox photo menu changes one photo; a re-rated photo disappears under a metadata `Rating` filter; a photo menu favourite under a metadata filter rebuilds the grid; the gallery Properties panel updates; failed writes show an error and leave nothing half-written; clicking a selection's shared star rating clears it; the lightbox moves on when a rating change takes the shown photo out of a rating view; in Collage, marks follow the ticked photos.

**Test strategy and scope:** table tests for `plan` (intent × single/multi × mixed values × front × each view rule, roughly 25 rows); a `db` test for `set_favorite_for_photos` (transaction, trashed skipped). Display tests (Xvfb): keep `album_cover_action_is_only_offered_inside_an_album` (it covers the menu favourite toggle) and `rating_indicator_updates_when_lightbox_photo_changes`; add one adapter test that rates and favourites a two-photo selection and checks objects, InfoBar and the Favourites removal. Scope estimate: pure module ~250 lines with tests, adapter ~200, net removal of ~180 lines from `build.rs` and ~50 from `photo_actions.rs`; 4 stages (pure plan, db batch write, adapter and move the 5 entry points, docs and owner rule). Pairs with 10 (`selected_photo`) and 12 (front surface) but does not need them: the adapter reads the front with the existing `lightbox.root.is_visible()` check in one place.

### 10 · Current photo (merged 2026-11-23)
Done by an agent while the owner was away ("start candidate 10 and continue without my input"). The decisions below were taken by the agent, choosing the option closest to today's behaviour. **The owner accepted them on 2026-11-23** after the manual checks under Verification. Branch `refactor/current-photo`.

#### Investigation (at `51923e06`)
`selected_photo: Rc<RefCell<Option<PhotoObject>>>` (built in `window/build.rs`, shared through `PhotoActionContext`) had 10 writers and 14 readers. Every writer sat beside an InfoBar event that already decided the same thing in `InfoBarPresentation` (the shown photo, with a tested precedence):

| Writer | Paired InfoBar event | Same result? |
|---|---|---|
| lightbox photo changed | `show_lightbox_photo` | yes |
| gallery focus (guarded on lightbox/overview) | `show_gallery_focus` (same guard inside) | yes |
| date browser hand-back: first photo of any selection | `show_date_browser_selection`: only a single photo became shown | **no** for 2+ photos |
| date overview shown: `None` | `set_date_overview_shown(true)` | yes |
| editor saved, rename | `photo_updated` | yes |
| bulk recipe (same object, re-stored) | `photo_updated` at finish | yes |
| trash, library switch: `None` | `clear_photo` | yes |
| photo-menu Export: the right-clicked photo, **without** telling the InfoBar | none | **no**: actions then targeted a photo the InfoBar did not show |

Not written at all: closing the lightbox over an empty selection, and returning to the Photos page with an empty selection. In both, the InfoBar clears its photo but `selected_photo` kept the old one, so it **went stale** (confirmed; the restore after close re-focuses the lightbox photo only when the return succeeds). Stale consequences: Space reopened a photo no longer selected; the scanner's `PhotosUpdated`/`PhotosIndexed` paths could call `photo_updated` on the stale object and put it back on the InfoBar; collection navigation picked the stale photo's folder.

#### Decisions (by the agent, accepted by the owner 2026-11-23)
1. **One owner: the InfoBar.** The current photo *is* the photo the InfoBar shows. `InfoBar::current_photo()` returns the written object whose id matches `InfoBarTarget::photo`; the `selected_photo` cell and its 10 writes are deleted. No new module: the precedence already lived, table-tested, in `InfoBarPresentation` (deletion test: the cell only duplicated it). Alternative not taken: a separate `CurrentPhoto` model fed the same events. It would be a second copy of the same precedence.
2. **Date browser multi-selection:** its first selected photo becomes current (what the actions used before). `InfoBarEvent::DateBrowserSelection` now sets the photo for any non-empty selection, not only for one. Visible effect: the strip's actions are enabled after picking several photos in the date browser (before, they could be disabled while the actions silently anchored on the first photo).
3. **Stale cases clear.** Closing the lightbox or returning to Photos over an empty selection leaves no current photo (InfoBar behaviour wins).
4. **Photo-menu and Scrapbook-inspector Export** pass their photo explicitly (`PhotoActionContext::export` is now `Fn(&PhotoObject)`), so they no longer change the current photo.
5. **Owner rule** `current-photo` in `scripts/check-presentation-owners.sh`: no `selected_photo*`/`selected_for*` cell, `.replace(` or `.borrow_mut(` outside `src/infobar.rs`.

#### Verification
- Pure: `infobar::presentation` table tests, two new rows in `selection_changes` (written red first).
- Display (Xvfb 1920×1080, each test in its own process since every test calls `gtk::init`): new `infobar::layout_tests::current_photo_follows_the_shown_photo`; still green: all 7 `infobar::layout_tests` (including the 4 candidate 4 keeps), `photo_mark_commands::tests::marks_change_a_whole_selection_or_nothing`, `photo_actions_tests::{copy_and_paste_edits_menu_persists_the_recipe_for_export, add_to_album_popover_scrolls_when_the_album_list_is_long, album_cover_action_is_only_offered_inside_an_album}`.
- `cargo check`, `cargo check --tests`, owner script and `--self-test` ok. `cargo fmt --check` adds no new diffs (the tree already has 214).
- Checked by hand by the owner on 2026-11-23, all working: Space after closing the viewer over an empty selection, a date browser multi-selection favourite, photo-menu Export leaving the InfoBar's photo as the rating target, and everyday marks, rotate, edit and the Properties toggle.

#### Follow-up
- 12 (front surface) is the natural next step; it would also remove the gallery focus callback's own lightbox/overview guard (candidate 4 follow-up).

#### Original brief (chosen by the owner 2026-11-23)
Chosen over 12 because candidate 9's controls act on `selected_photo`, so a stale value changes the wrong photo; it is also candidate 4's open follow-up (decision 2). Start the same way as 9: investigation and design only, then the owner's decisions one at a time, then a branch.

**First step:** trace every writer and reader of `selected_photo` (9 writers at the time), confirm whether it goes stale when the lightbox closes, and propose one owner with a precedence rule. 12 (front surface) is the natural follow-on.

### 12 · Front surface (merged 2026-11-23)
Branch `refactor/front-surface`.

#### Investigation (at `6678d9e3`, no code changed)
"Which surface is in front" is read from four pieces of state at about 50 sites:
- the `main_stack` page (`photos`, `library`, `albums`, `collage`, `edit`, `folders-overview`);
- `lightbox.root.is_visible()`. The viewer only shows over `photos`/`library`: leaving those pages closes it (`build.rs:3780`), and `open_edit` closes it synchronously before switching to `edit` (`build.rs:3987`);
- `date_browser_active` plus `browser.is_overview_visible()`, and a second copy of the overview flag, the `date_browser_overview_visible` cell (`build.rs:210`);
- the edit page's Space slot, which can outlive the page (`build.rs:4126`), so it re-checks the page.

Two kinds of site:
- **Routing** (~35): the zoom slider value, wheel step, centre-click reset, 1:1, rotate (`build.rs:4177-4686`); digit, Ctrl+A/D and browse keys (`:5292-5389`); the Escape/Space/arrow chain (`shortcuts.rs`); collection navigation reopening the viewer ×10 (`:1279-1780`); the gallery focus guard (`:622`); the mark target (`photo_mark_commands.rs:60`); sidebar crossfade, search and the Edit/Collage buttons (`layout.rs`); the overview checks in `toolbar.rs`.
- **Change handlers** (~17): 6 `lightbox.root.connect_visible_notify`, 7+ `main_stack.connect_visible_child_notify` (`build.rs`, `layout.rs`, `immersive.rs`), and 4 `info.set_date_overview_shown`.

Disagreements:
1. The precedence is written two ways: the zoom slider and reset check lightbox → editor → date overview → gallery; 1:1 checks editor → lightbox. This is harmless only because the viewer never shows over the editor.
2. The zoom slider and reset trust `date_browser_active` without the page; the Escape/back handler also checks `photos`. The date browser exits on any sidebar change (`layout.rs:152`), so it stays active only under Edit or Collage, which win by page.
3. The zoom range has 3 writers (lightbox visible-notify, `open_edit`, the `layout.rs` page notify). That is candidate 6's problem.
4. The InfoBar (`InfoBarPresentation::covered`, `InfoBarPage`), Properties (`set_lightbox_shown`) and the metadata panel (`set_lightbox_open`) each keep their own copy, fed by change handlers.

#### Decisions (2026-11-23, by the owner)
1. **Query now, events later.** A pure `front()` with one precedence and a `FrontSurface::current()` that reads the live widgets; no cached state. The ~17 change handlers and the viewer internals (`src/lightbox/`) stay untouched. A `connect_changed` comes later, when candidate 6 needs it.
2. **Page first.** Editor, Collage, Albums and Folders overview win by page. The viewer counts only over Photos or Library. Then the date overview, then Gallery (Photos) or Library home. `Front` values: `Lightbox`, `Editor`, `Collage`, `DateOverview`, `Gallery`, `LibraryHome`, `Albums`, `FoldersOverview`. The date browser's day view is `Gallery`, as every caller treats it today.
3. **Overview from the widget.** `FrontSurface` reads `date_browser_active` and `browser.is_overview_visible()`; the `date_browser_overview_visible` cell and its writes are deleted.
4. **Every routing check in `src/window`** moves onto `FrontSurface::current()`, and owner rule `front-surface` in `scripts/check-presentation-owners.sh` forbids new ones. The change handlers' own `root.is_visible()` parameter is allowed until the events stage.
5. **No behaviour change.** Keyboard, zoom, navigation, focus and editing behave as today; the precedence differs only in states that can't occur.
6. **Verification:** table tests for the full precedence, unreachable combinations included, written red first; `cargo check`; owner script and `--self-test`; one run each of `PIC_GUI_SUITE=viewer` and `editing` (`scripts/test-gui.sh`); then 1-2 checks by hand. Failures are reported, not worked around in unrelated code. No merge before the owner approves the results.

Settled by the agent, accepted with the plan: one file `src/window/front_surface.rs` (`mod` in `window.rs` like `photo_marks`), since the adapter only reads widgets; the edit Space slot stays and its guard becomes `current() == Editor`; merged with a merge commit like 2, 3, 4, 9 and 10.

**Stages:**
1. Pure `front()` with table tests. Done: `0154ada9`.
2. `FrontSurface` and the `build.rs` routing sites; delete the overview cell. Done: `f07b0b74`.
3. `shortcuts.rs`, `layout.rs`, `toolbar.rs`, `photo_mark_commands.rs`; owner rule. Done: `c983d95d`.
4. Docs: GLOSSARY term **Front surface**, AUDIT-INDEX rows, this file.

**Found while implementing (for the owner to accept):**
- Two sites ask a different question than `current()`, answered by the same reader (no cached state, pure part table-tested):
  - `gallery_covered()`: the gallery focus guard. Collage can open over the date overview (the InfoBar Collage button doesn't check the date browser), and the guard must keep blocking gallery focus there; `current()` would say `Collage` and let it through.
  - `date_browser()`: the sort controls in `toolbar.rs` follow the date browser's level even while the viewer covers its overview; `current()` would say `Lightbox`.
- Left as they were: the page change handlers and viewer visible-notify handlers (decision 1); `opened_from_library` in `open_edit` (page identity: it must say Library even with the viewer open over it); the page name passed to `set_page_allowed`, `set_navigation_view` and the page-switch trace; the viewer's own `root.is_visible()` before `grab_focus`; `toolbar.rs`'s `is_photo_view` check.
- The owner rule does not match `matches!` over page names (the `ALLOW` table separates fields with `|`).
- `PhotoActionContext` gained `front: Weak<FrontSurface>`, like its `lightbox`.
- A transient difference that no routing site reaches: during a page change's notify dispatch the viewer can still be visible for a moment on a page other than Photos/Library (the handler that closes it is one of several); `current()` already reports the new page. No routing check runs inside those handlers.

**Verification (2026-11-23):**
- Pure: `front_surface::tests` (3 tests: every page × viewer × date browser, unreachable combinations included; `gallery_covered`; stack names), each written red first.
- `cargo check`, `cargo check --tests`: no new warnings (`db::set_favorite` unused predates this branch).
- `scripts/check-presentation-owners.sh` and `--self-test` ok, with 7 new `front-surface` cases.
- Display (Xvfb 1920×1080, one process each): `marks_change_a_whole_selection_or_nothing`, `copy_and_paste_edits_menu_persists_the_recipe_for_export`, `add_to_album_popover_scrolls_when_the_album_list_is_long`, `album_cover_action_is_only_offered_inside_an_album`, `photo_context_menu_uses_visible_lightbox_overlay_not_covered_gallery`: all pass.
- GUI harness: the first runs (`20261123T154312Z-294975`, `20261123T154651Z-296879`) stopped before their own checks on stale fixed click points in `gui_test.py`, failing on `main` too since `7f5a72ec`. Fixed separately on `fix/gui-harness-folder-navigation` (merge `467b3ee1`: controls driven by accessible name through AT-SPI, two pixel checks made layout-independent; on `main`: library 7/7, viewer 19/19, editing 39/39) and merged into this branch (`07c5a43a`). On this branch: `viewer` COMPLETE 19/19 (run `20261123T161240Z-326056`), `editing` COMPLETE 39/39 (run `20261123T161546Z-330946`).
- Interaction checks (2026-11-23), scripted with `cargo run` on a private Xvfb against a copy of a harness library, judged from `PICASA_TRACE` route lines, the zoom slider's range and value, and screenshots; the same script on this branch and on `main`, 16/16 on both: the gallery slider resizes thumbnails (`lightbox_visible=false edit_visible=false`); the viewer opens on Space, its slider zooms, Space selects 1:1 (slider at 100%), the 1:1 button returns to Fit, Escape closes it (all `lightbox_visible=true`); the editor's slider and Space route to the editor (`edit_visible=true`) and Escape leaves it; the date overview opens, the slider resizes its tiles, Sort flips the direction (icon) without opening the menu, Escape leaves the overview; no panic or GTK critical. The script could not read the saved sort direction back reliably (unchanged by the press on both branches); the live result was used.
- Earlier checks rerun after merging `main`: `front_surface` tests, `cargo check` (the 3 dead-code warnings are in untouched files), `cargo check --tests`, owner script and `--self-test`, the 5 display tests: all pass.
- Approved by the owner and merged 2026-11-23 (`16e816e3`).

**Follow-up after merge:**
- Events stage (decision 1): a `FrontSurface::connect_changed` to replace the ~17 viewer, page and date-overview change handlers and the private copies in the InfoBar (`covered`, `InfoBarPage`), Properties (`set_lightbox_shown`) and the metadata panel (`set_lightbox_open`). Candidate 6 (zoom slider router) is its first consumer: the zoom range still has 3 writers.
- The owner rule does not catch `matches!` over page names (see above).
- `scripts/gui_test.py` still clicks fixed points in the `browse-navigation` suite (`click_at(118, 524)` for the folder row) and elsewhere outside the library, viewer and editing paths.

### 6 · Zoom slider router (merged 2026-11-23)
Branch `refactor/zoom-slider-router`. Started on the owner's standing instruction to continue autonomously; decisions by the agent, closest to today's behaviour.

#### Investigation (at `20c05eba`, no code changed)
The InfoBar's shared zoom slider (`info.grid_zoom`) has three modes, written by hand:
- **Thumbnails**: 0..7, steps 1/1, no decimals, tooltip "Thumbnail size (Ctrl + wheel)".
- **Photo** (viewer): 0..100, steps 0.25/5, tooltip "Photo zoom — left: Fit, middle: 100%, right: 200%".
- **Edit** (editor): 0..100, same steps, tooltip "Edit zoom — …".

Range writers (4): the viewer visible-notify (`build.rs:4542`, both directions), `open_edit` (`:4101`, before it switches to the edit page), the editor's return to Photos (`:4038`), and the `layout.rs:2466` page handler (Photos/Library, the Collage → Edit → Photos workaround).
Value writers besides those: startup (`:585`), the gallery zoom completion (`:708`, guarded only against the viewer, so it can write a thumbnail value into the editor's slider), the viewer zoom sync (`:4531`), the editor zoom sync (`:4093`), and the library switch (`:7069`, unguarded).
The conversions `lightbox_slider_from_scale` / `lightbox_scale_from_slider` are nested in `build()`; `grid_zoom_slider_value` / `grid_zoom_width_from_slider` are in `window.rs`. None has a test. The wheel step (20 / 10 / 1) is written inline. `slider_last_value` only feeds the `PIC_ZOOM_UI` trace.

#### Decisions (2026-11-23, by the agent)
1. **One owner of what the slider shows** (mode, range, steps, rounding, tooltip, displayed value): pure `zoom_slider.rs` (modes, specs, conversions, wheel step) and a GTK adapter `zoom_slider_widgets.rs` that is a `FrontSurface::connect_changed` listener (candidate 13). Input routing (value changed, centre reset) stays in `build.rs` and uses the pure conversions.
2. **Mode from the front:** `Lightbox` → Photo, `Editor` → Edit, anything else → Thumbnails. The 4 range writers go. Collage now gets the thumbnail range at once instead of keeping the editor's until Photos (the slider is disabled there, so nothing visible changes).
3. **Value writes go through the adapter and apply only in their mode:** a thumbnail width only in Thumbnails, viewer and editor zoom only in Photo/Edit. This fixes the late gallery-zoom completion writing into the editor's slider, and guards the library switch.
4. **Conversions move unchanged** into the pure module, with worked-example table tests (literal values).
5. **Owner rule `zoom-slider`:** range, steps, rounding, tooltip and value writes of `grid_zoom` only in the adapter; the startup default (`:585`) and the InfoBar's construction stay allowed.
6. **Verification:** table tests written red first; a display test of the adapter with a real stack, viewer and slider; the InfoBar and display tests; GUI `viewer` and `editing`; the scripted interaction checks on this branch and on `main`. Merge and push on success.

**Stages:**
1. Pure `zoom_slider.rs` (modes, specs, wheel step, conversions moved unchanged) with worked-example table tests, written red first. Done: `2a387641`.
2. `ZoomSliderWidgets` as a front-change listener; the 4 range writers removed; value writers routed through it; nested and `window.rs` conversions removed. Display test `the_slider_follows_the_front_and_ignores_other_surfaces_zoom` (written after the adapter, not red first). Done: `9caabee6`.
3. Owner rule `zoom-slider`. Done: `1fe543f4`.
4. Docs: GLOSSARY **Zoom slider**, AUDIT-INDEX rows, this file. Done: `93d63303`.

**Changes a user could notice (all latent cases):** a gallery zoom that finishes after the editor opens no longer moves the editor's slider; a library switch no longer re-requests the same thumbnail size through the slider; in Collage the (disabled) slider holds the thumbnail range instead of the editor's.

**Verification (2026-11-23):**
- Unit: 68 pass (`zoom_slider` 5 table tests, `front_surface`, InfoBar, Properties, metadata panel, sidebar).
- Display (Xvfb, one process each): the adapter test, `front_surface_reports_viewer_page_and_date_browser_changes`, the 7 `infobar::layout_tests`, 2 metadata panel tests and the 4 photo-action/marks tests: all pass. (The 2 metadata panel tests that fail on `main` too are unchanged, see 13.)
- `cargo check` / `--tests`: no new warnings. Owner script and `--self-test` ok (3 new cases).
- GUI harness: `viewer` COMPLETE 19/19 (`20261123T172013Z-410514`), `editing` COMPLETE 39/39 (`20261123T172317Z-415265`).
- Scripted interaction checks with `cargo run` (slider range, tooltip and value per mode; viewer and editor zoom, Space, 1:1, Escape; date overview slider and sort): 16/16 on this branch and on `main`.

Merged 2026-11-23 (`9c9c64ff`) on the owner's standing instruction to merge on success.

**Follow-up after merge:**
- Slider input (value changed, centre reset) still lives in `build.rs`, matching on the front; it could move into the adapter if it grows.
- The InfoBar's construction tooltip ("…; click the middle to reset") is replaced by the mode tooltip after the first mode change, as before.

### 13 · Front-surface change event (merged 2026-11-23)
Branch `refactor/front-surface-events`. Follow-up to 12 (its decision 1); candidate 6 (zoom slider router) is to be the event's first behaviour consumer.

#### Investigation (at `38e89e45`, no code changed)
17 handlers react to the front changing, in connection order:
- **Viewer shown/hidden** (`lightbox.root.connect_visible_notify`): `build.rs:223` Properties `set_lightbox_shown`; `:746` on hide refresh the InfoBar selection, then `info.set_lightbox_shown`; `:3744` `PIC_LIGHTBOX_LAYOUT` trace; `:4289` close-return (on show freeze the folder scroll animation; on hide 1:1 off, Properties shows the returned photo, restore the selection on a timer; order-sensitive); `:4542` zoom range swap; `:5429` `metadata_panel.set_lightbox_open` (plus `close_started` at `:5439`, before the fade).
- **Page changed** (`main_stack.connect_visible_child_notify`): `:3308` Edit/Collage cancel a sidebar fade; `:3699` Properties `set_page_allowed`; `:3781` leaving Photos/Library closes the viewer, and the Library redirect switches the page again inside the notify (re-entrant); `:3895` collage/editor teardown and History/filter refresh; `layout.rs:2447` `info.set_page` + selection refresh + zoom range to 0..7; `:5448` metadata panel `set_navigation_view` (plus a tick callback for filter changes); `immersive.rs:675` ends Immersive off gallery pages.
- **Date overview on/off**: 4 hand calls of `info.set_date_overview_shown` (`build.rs:2689, 2722, 2748, 2767`), its only listener.

Private copies: InfoBar (`InfoBarPresentation` lightbox/overview/collage), Properties (lightbox shown, page allowed), metadata panel (lightbox open, navigation view). The zoom range has 4 writers (`:4542`, `open_edit` `:4101`, the editor's return `:4038`, `layout.rs:2466`).

Hazards: re-entrancy (a page change closes the viewer and may switch the page again, nested); order dependence (`:4289` turns 1:1 off after the viewer is hidden; the InfoBar refresh precedes `set_lightbox_shown`); two closing moments (`close_started` vs hidden); the date overview has no notification of its own (the overview widget becomes visible only after `on_overview` returns).

#### Decisions (2026-11-23; 1-2 by the owner, 3-8 by the agent at the owner's request, closest to today's behaviour)
1. **Scope: the event plus the state mirrors.** Move only the handlers that mirror state: InfoBar (viewer, overview, page with its selection refresh), Properties (viewer, page allowed), metadata panel (viewer open, navigation view). Behaviour handlers (close-return, close-on-page-change, teardown, fade cancel, Immersive, trace) and the zoom range stay; the zoom range moves in candidate 6.
2. **Delivery: synchronous, nested, first.** `FrontSurface` connects to the viewer and stack notifies before any other handler and calls listeners at once, in registration order.
3. **Payload:** `FrontChange { before, after }` of `FrontState { page, lightbox_shown, date_browser }`; emitted when any of the three changes (not only `Front`), decided by a pure diff. Listeners derive `front()` / `gallery_covered()` from it.
4. **Re-entrancy:** a change made during a dispatch is delivered at once (nested); the outer dispatch then stops, because the remaining listeners already received the newer state. No listener is left on a stale state. The dispatcher is plain Rust and table-tested. The last delivered state is kept only to compute `before`; `current()` still reads the widgets.
5. **Date overview:** `FrontSurface` watches the overview widget's visibility and is told where `date_browser_active` changes; the 4 hand calls go.
6. **The mirrors keep their own inputs** (they are the inputs of their table-tested models); this refactor replaces their 8 hand-wired feeds with one. Removing the copies is later work.
7. **Ownership:** the listeners live in `src/window/front_mirrors.rs`; owner rule `front-mirrors` keeps those setters there (the metadata panel's `close_started` call stays allowed: it is a closing moment, not a front change).
8. **Verification:** table tests for the diff and dispatcher (written red first); a display test of `FrontSurface` with a real stack, viewer and date browser, including a nested change; the existing InfoBar and display tests; GUI `viewer` and `editing`; the scripted interaction checks on this branch and on `main`.

**Stages:**
1. `FrontState`, `change`, `FrontEvents` with table tests (diff, order, nested delivery). Done: `2163334b`.
2. `FrontSurface` emits changes; date browser hook; `FrontMirrors` replaces the 8 feeds; display test. Done: `2cb02e47`.
3. Owner rule `front-mirrors` (it also caught candidate 12's allowance for the removed initial metadata call, now dropped). Done: `9f7144c6`.
4. Docs: GLOSSARY **Front change**, AUDIT-INDEX rows, this file. Done: `06aa0aaf`.

**Found while implementing:**
- GTK queues a page change made inside a page notification (the Library redirect) until the notification ends, so listeners see Photos, then Library, as two changes; only a change of another widget (the viewer closed during a page change) arrives nested. Both are covered by the display test; no listener is left on an older state either way.
- The InfoBar now hears the date overview only when it turns on or off. Before, each year/month step inside the overview re-sent "overview shown", which also cleared a photo the scanner had put on the InfoBar meanwhile. The overview already clears it on entry.
- `Page::stack_name` (the reverse of `from_stack_name`) has a round-trip test written after the function.

**Verification (2026-11-23):**
- Unit: `front_surface` (6 table tests), InfoBar, Properties, metadata panel and sidebar unit tests: 63 pass.
- Display (Xvfb 1920×1080, one process each): `front_surface_reports_viewer_page_and_date_browser_changes`, the 7 `infobar::layout_tests`, `opening_flash_choices_loads_indexed_values`, `metadata_panel_navigation_auto_closes_and_allows_manual_reopen`, and the 5 photo-action/marks tests: all pass. `metadata_filters_actual_window_folder_album_and_layouts` (times out at `metadata_panel.rs:1873`) and `metadata_panel_theme_layout_and_close_reopen` (`panel.button.parent()` at `:1800`) fail identically on `main` at `38e89e45`: pre-existing, not investigated.
- `cargo check` / `--tests`: no new warnings. Owner script and `--self-test` ok.
- GUI harness: `viewer` COMPLETE 19/19 (`20261123T170514Z-385101`), `editing` COMPLETE 39/39 (`20261123T170817Z-389860`).
- Scripted interaction checks (gallery/viewer/editor zoom, Space, 1:1, Escape, date overview, sort) with `cargo run`: 16/16 on this branch and on `main`.

Merged 2026-11-23 (`888408e0`) on the owner's standing instruction to merge on success.

**Follow-up after merge:**
- Candidate 6 (zoom slider router) is next: the zoom range (4 writers) becomes a `connect_changed` listener.
- The remaining behaviour handlers (close-return, close-on-page-change, teardown, fade cancel, Immersive, trace) still connect to GTK directly; move them only with a reason.
- The mirrors still keep their own copies of the inputs (decision 6).

### 11 · Window session state (merged 2026-11-23)
Branch `refactor/window-session-state`.

#### Investigation (at `0006dbb4`, no code changed)
Session keys (`src/window.rs:60-70`, plus `compact-sidebar-width-v2` local to `layout.rs:1153`) and where they are read and written:
- **Startup load** (`build.rs:69-120`): window size (default 1440×900, clamped 640..7680 × 480..4320), maximized, last view, view anchor photo, activated photo, gallery scroll and albums scroll (default 0, floored at 0).
- **Last view:** written on every destination change (`layout.rs:162`) and on close (`build.rs:6998`). Decoded by `sidebar_filter_from_setting` (`window.rs:333`): with no saved view or an invalid one, it falls back to Recently Added. The library switch (`build.rs:6827`) instead lands on Library when nothing is saved; its comment says this is deliberate ("A new library has no browsing destination yet").
- **Activated photo:** written by the viewer's photo-changed handler (`build.rs:236`), reloaded on switch (`:6899`).
- **Viewport** (scroll, anchor photo, albums scroll): written only on close (`build.rs:7003-7027`), read only at startup (`:5384-5398`). **The library switch neither saves the outgoing library's viewport nor restores the incoming one's;** after switching away and back, the next startup restores the scroll from the last close of that library.
- **Window size and maximized:** written on close only (`:7029-7046`).
- **Sidebar fraction:** default `0.22`, clamped `0.10..0.70`, read in two places with the same default and clamp (`layout.rs:1252`, `sidebar_widgets.rs:396`; the review's "only `layout.rs` clamps" is out of date); written on drag end (`layout.rs:2068`) and on close when the mode is normal (`build.rs:7048-7058`).
- **Collapsed (drawer) width** (`layout.rs:1263`, written `:2058`), **compact rail width** (`layout.rs:1157`, written `:1232`, `:2045`) and **Properties fraction** (`build.rs:3319`, default 0.25 clamped 0.10..0.55; written `:3434`) follow the same read-clamp / write-on-drag-end pattern.
- Each site formats and parses its own value; write errors are printed at the drag-end sites and ignored on close. None of the defaults or clamps is tested; only the view encoding is (`window.rs:373`).

#### Decisions (2026-11-23, by the agent on the owner's standing instruction; closest to today's behaviour)
1. **Scope:** the 11 keys above. Sort, grouping, rating filter, thumbnail size and sidebar mode are preferences with owners of their own and stay out.
2. **Module:** `src/window/session_state.rs`, pure. It owns the keys, the defaults and clamps, the view encoding (`sidebar_filter_setting` / `sidebar_filter_from_setting` move in with their tests), `SessionState::load`, and the writes. Callers pass plain values; no GTK in the module.
3. **Seam:** a `SessionStore` trait (get / set / delete). Two adapters: `rusqlite::Connection` (the app) and an in-memory map (the table tests). The app keeps its one connection; the module never opens one.
4. **Default view stays different per entry**, deliberately: `Entry::Startup` falls back to Recently Added, `Entry::LibrarySwitch` lands on Library when nothing is saved (an invalid saved value still falls back to Recently Added in both, as today). The rule is now one tested function instead of two call sites.
5. **Leaving a library saves the same snapshot as closing:** view, viewport (scroll and anchor, or albums scroll), window size/maximized, and the sidebar fraction when the mode is normal. The switch saves it to the outgoing connection before opening the new one. This is the one behaviour change.
6. **Restoring the incoming library's viewport after a switch is not in scope.** Today the switched-to gallery starts at the top; restoring needs to wait for the stream build as startup does. Recorded as follow-up.
7. **Clamps stay where they are applied today:** on load, not on save.
8. **Owner rule `session-state`:** the session keys may be named only in `session_state.rs` and the window test fixtures that seed a library.

**Stages:**
1. `session_state.rs` with 14 table tests, written red first. Done: `c6644b04`.
2. Startup, library switch, close, sidebar/drawer/compact widths and the Properties fraction routed through it; one `leave_snapshot` closure in `build.rs` serves close and switch. Done: `629c34c5`.
3. Owner rule `session-state` (its self-test proves a key read, a key literal and a re-declared key outside the module are caught). Done: `9289e1de`.
4. Docs: GLOSSARY **Window session**, AUDIT-INDEX rows, this file. Done: `703322bd`.

**Found while implementing:**
- A non-finite stored length or fraction ("NaN", "inf") now counts as not saved instead of reaching GTK; before, `clamp` passed NaN through.
- Close now prints a write failure (it used to ignore it), like the drag-end sites.
- `numeric_setting` and the view-encoding functions in `window.rs` had no other callers and went with the move.

**Verification (2026-11-23):**
- Unit: `window::session_state` 14 pass; all `window::` unit tests 148 pass.
- Display (Xvfb 1920×1080, one process each): the 30 window tests that build a window from a seeded session (`responsive_window_tests`, `immersive_window_tests`, `photo_action_tests`, `startup_gallery_tests`, `photo_layout`, onboarding reopen): all pass.
- `cargo check` / `--tests`: no new warnings (only the 3 known dead-code ones). Owner script and `--self-test` ok.
- GUI harness: `viewer` 19/19, `editing` 39/39.
- Scripted interaction checks: 16/16 on this branch and on `main`. They stop the app by killing it, so they never reach Exit; **nothing automated covers the close or library-switch save end to end** (the snapshot itself is table-tested).

Merged 2026-11-23 (`4f47d674`) by the owner (the agent's merge was refused by the auto-mode permission check).

**Follow-up after merge:** done 2026-11-24 on `fix/library-switch-viewport`, see "11 follow-up" below.

#### 11 follow-up · Library switch viewport (2026-11-24)
- **Switching back restores the viewport** (decision 6's follow-up): after a switch, `when_gallery_built` waits for the incoming gallery, then `restore_saved_viewport` applies startup's rule (albums scroll; else the last opened photo; else the anchor photo and scroll). Any navigation before then wins (`REFRESH_GENERATION`). Startup uses the same two functions (`window/startup.rs`).
- **Found by the new check, also on `main`:**
  - A restart came back about 200 px off in All Photos: the restore ran after the build but before the split gave the sidebar its width, and the grid then reflowed from 4 to 3 columns. The restore now also waits until the gallery surface keeps one width for 100 ms; on screen it lands about a third of a second later, in the right place.
  - In Folders, focusing the anchor tile scrolled it fully into view when the saved viewport cut it off (up to a tile away). The saved scroll is applied again after focus (`Gallery::restore_view`).
- **Scripted check** `scripts/library-switch-checks/run.sh` (reuses the front-surface driver, which gained a prepare hook, a restart on the same library and a window size): two libraries (A, and B with A's first 8 photos so a switch really rebuilds the gallery), scroll A, switch to B in Settings > Libraries, back to A, one wheel click, Exit through the confirmation, restart, Exit again. The saved scroll is read from A's database: 320 on leaving, 480 (320 restored + 160) after Exit, 480 after the restart.
  - On `main`: All Photos switch-back FAIL (268), restart FAIL (+204 px); Folders switch-back FAIL (333 for 480).
  - On the branch: 5/5 in All Photos and 5/5 in Folders (`PIC_CHECK_VIEW=folder:1`).
- Verification: unit suite 996 passed, 0 failed; startup display tests pass; owner script and `--self-test` ok; GUI harness `viewer` 19/19. GUI harness `editing` 27 PASS, **2 FAIL** (Editor Undo/Redo sequences, Editor Reset; 29 checks, against 39/39 on 2026-11-23). This branch changes no editor code; the run against `main` for comparison was interrupted (BLOCKED), so whether the failures are older is **still open**: run `PIC_GUI_SUITE=editing scripts/test-gui.sh` on `main`.
- The owner checked the switch and restart by hand and merged ("all work").

### 5 · Gallery scroll motion (merged 2026-11-24)
Branch `refactor/gallery-scroll-motion`.

#### What "feels off" turned out to be (2026-11-24, no code changed)
The owner felt the wheel glide had changed since it went in (`88eb5d38`). It has not:
- `src/window/navigation.rs` and `src/grid/navigation.rs` are identical between `88eb5d38` and `a4ccba2e`; both galleries install the glide at the same places.
- The only new per-frame work since is the header fold tick (`toolbar.rs:656`, from `9d1a29eb`).
- Both builds were driven in Xvfb on a copy of the FB-All library (6 single clicks, then a 12-click burst; `PIC_WHEEL_GLIDE_TRACE` + `PIC_SCROLL_FRAME_TRACE`). Folders and All Photos produced the same glide durations (224 ms single, 224 to 360 ms in a burst), the same per-click step curve and the same frame pacing within noise.
- The owner's own trace on the real 75 Hz desktop (210 clicks, 866 glide frames): median 13.34 ms, 12 frames over 20 ms. The owner concluded it was their eyes. Nothing from it feeds this candidate.

#### Investigation (at `a4ccba2e`)
- Wheel glide: already one engine (`WheelGlide`, tested) for both galleries. Out of scope.
- Scrub, sampling, settle and the per-frame thumbnail pump are written twice inline in `build.rs` (All Photos `:1979-2209`, Folders `:2211-2468`), with different numbers and slightly different rules:

| Rule | All Photos | Folders |
|---|---|---|
| A move starts a scrub when it is at least | 1.75 pages, and at least 900 px | 1.60 pages |
| Scrub target sampling | in the value-changed handler, at most every 40 ms | in the frame pump, at most every 50 ms (`FolderScrollbarScrub`) |
| Settle | 90 ms after the last move, only while scrubbing | 110 ms after every move |
| Pump frames after a move | 12 | 12 |
| Visible tiles queued per pump frame | 128 | 96 |
| Warm-ahead | every 3rd pump frame, 6 quiet pump frames after a scrub move | every 3rd pump frame, never while scrubbing |
| Warm-ahead tiles | 32 | 24 |
| Scrub target tiles | 192 | 192 |

- `src/smooth_scroll.rs` (274 lines) has no callers. Its `PIC_SMOOTH_SCROLL*` variables are tuning knobs of that dead module and are not in `docs/development/TRACING.md`.
- Only `FolderScrollbarScrub` (`window.rs:559`) has a test.

#### Decisions (2026-11-24, owner)
1. **Move, don't retune.** Each gallery keeps its own numbers and rules from the table above; nothing the owner sees or feels changes. With both specs side by side in one file, the owner compares scrollbar drags by hand and decides later whether to match them.
2. **Module:** `src/window/scroll_motion.rs`, pure. A `ScrollMotionSpec` per gallery (`ALL_PHOTOS`, `FOLDERS`) holds every number in the table; a `ScrollMotion` owns the scrub state, the sample coalescing, the settle ticket, the pump countdown and the warm-ahead cadence. `FolderScrollbarScrub` and its test fold into it.
3. **Seam:** the `ScrollMotion` interface (`moved`, `take_sample`, `settle`, `frame`), tested with table tests on plain values. The GTK work (queues, refreshes, timers, the Folder whole-pixel snap, the settle prefetch loop) stays in `build.rs` as the adapter.
4. **One rule change, invisible:** both galleries start a scrub at "at least" the threshold (Folders used "more than"). They differ only when a move is exactly 1.60 pages to the pixel.
5. **Delete `src/smooth_scroll.rs`.**

#### Stages
1. Pure `scroll_motion.rs`, test-first (9 table tests: scrub start per spec, scrub lasts until settle, newest settle ticket only, settle per gallery, 12-frame pump, warm-ahead cadence, warm-ahead during a scrub, sampling on moves / in the pump). Done: `9a5aeb9c`.
2. Both galleries' value-changed handlers, pump ticks and settle timers ask `ScrollMotion`; `FolderScrollbarScrub` folded in. Done: `e91bc8be`.
3. `src/smooth_scroll.rs` removed. Done: `bb8c85e9`.
4. Owner rule `scroll-motion` (no hand-kept scrub cells, pump constants or scrub sampler outside the module) with 3 self-test cases. Done: `acff6213`.
5. Docs: `AUDIT-INDEX.md` (module row, scroll pipeline, Quick-Edit rows), `GLOSSARY.md` (Scrub, Settle, Gallery scroll motion). Done: `e4ebb222`.

#### Verification (2026-11-24, at `e4ebb222`)
- `cargo check --locked`: only the 3 known dead-code warnings.
- Unit suite once: 996 passed, 0 failed (220 ignored).
- Display (Xvfb 1920×1080, one process each): `grid_wheel_glides_whole_pixels_to_an_exact_stop`, `grid_scrub_settle_preserves_loaded_thumbnail_after_ram_eviction`, `photo_wall_view_toggle_keeps_selection_and_grid_scroll_context`, `sectioned_folder_visibility_uses_scroll_viewport_not_content_height`: all pass.
- Owner script ok, `--self-test` ok.
- GUI harness `viewer` (debug binary via `PIC_GUI_APP`): 19 PASS, 0 FAIL.
- Real app, `main` (`a4ccba2e`) against the branch, Xvfb, a copy of the FB-All library (9,283 photos), Folders and All Photos: 6 wheel clicks, a 12-click burst, then a scrollbar drag down and back. The same glide (durations, 960/1920 px), the same scrub (13 or 22-23 multi-page jumps, the same final position), frame pacing within noise, and every thumbnail loaded after the settle in both builds.
- `scripts/front-surface-checks/run.sh`: 16/16 passed. The first runs aborted before any check: its AT-SPI bus launcher did not bring the bus up, and the clients' D-Bus activation fallback was denied. Fixed by starting the launcher with `ATSPI_DBUS_IMPLEMENTATION=dbus-daemon`, as `scripts/test-gui.sh` does.

**For the owner:** drag the scrollbar in Folders and in All Photos. If one feels better, matching the other is a change to `ALL_PHOTOS` or `FOLDERS` in `src/window/scroll_motion.rs`.

### 8 · Screensaver style descriptor (merged 2026-11-24)
Branch `refactor/screensaver-style-spec`. Chosen by the owner after 5 and the 11 follow-up.

#### Investigation (at `146b36e6`)
12 styles (`enum Style`, `screensaver.rs:58`). Each style's *facts* are spread over separate matches:
- in `impl Style`: `default_tiles`, `from_saved`, `key`, `label`, `subtitle`, `single_photo`, `matrix`, `uses_photos`, `available`;
- `default_background_colour` (`:397`), the Settings tile limit (`:1198`), the decode size per style family (`:1510`), the player's slot count (`:1687`);
- which renderer `gpu::Stage::new` builds (`gpu.rs:528-549`: cinema, Cover Flow, flying, pile, or the tile wall).

The rest of the ~200 `Style::` uses are per-style *drawing* (the Settings preview icons, `gpu/pile.rs`, `gpu/cinema.rs`) and stay where they are. Most facts depend on a style's family, not the style:

| Stage | Styles | Tile limit | Player slots | Decode size |
|---|---|---|---|---|
| Wall | Mosaic, Changing Grid (and Surprise Me in Settings) | 10,000 | the tile count | 1536 px down to 48 px by tile count |
| Prints | Picture Pile, Floating Prints, Photo Drift | 64 | the tile count | 1920×1280 down to 640×430 |
| Flying | Flying Photos | 32 | the tile count | 1920×1280, or 1440×960 above 6 |
| Cover Flow | Cover Flow | 10,000 | none | 2560×1600 |
| Cinema | Ken Burns, Fullscreen Fade, Matrix Rain, Matrix Ken Burns | 10,000 | none | 2560×1600 |

43 tests in `screensaver.rs` (plus 58 under `screensaver/`).

#### Decisions (2026-11-24, by the agent on the owner's standing instruction; closest to today's behaviour)
1. **Move, don't change.** Every number and rule above stays; nothing on screen changes.
2. **Module:** `src/screensaver/style.rs`, pure. `Style` moves there with `Style::spec() -> StyleSpec` (key, label, subtitle, stage, default tiles, background, photos, Terminal-only) as the one place a style's facts live, and `Stage` with `tile_limit`, `slots` and `decode_size`. The existing `Style` methods stay as thin readers of the spec, so callers do not change shape.
3. **Seam:** `Style::spec` and the `Stage` functions, tested with table tests over all 12 styles.
4. **Surprise Me** has the Wall stage: it is resolved to a real style before the player starts (`screensaver.rs:1376`) and behaves like Wall in Settings. Its player slot count would change from none to the tile count, but no player ever receives it unresolved.
5. **Per-style drawing stays** in the preview, `gpu/pile.rs` and `gpu/cinema.rs`. Adding a style is then: the variant, its `CHOICES` entry, its spec, and its drawing.
6. **No owner rule.** The rules guard widget writers; here the risk is a new `match` restating a style fact, which no text pattern tells apart from per-style drawing. The spec's table tests and AUDIT-INDEX's "adding a style" line carry it instead.

#### Stages
1. Pure `screensaver/style.rs` (`StyleSpec`, `Stage`), 4 table tests written red first. Done: `97fa06ed`.
2. `Style` moved there; its methods, the background colour, the Settings tile limit, the decode size, the player's slots and `gpu::Stage`'s renderer choice read the spec. Done: `91dca8f9`.
3. Docs: AUDIT-INDEX (`src/screensaver/` entry, Quick-Edit row), GLOSSARY (Screensaver style spec, Screensaver stage). Done: `ace360fa`.

#### Verification (2026-11-24)
- `cargo check`: only the 3 known warnings; rustfmt clean on the touched files.
- Unit suite: 1000 passed, 0 failed (96 under `screensaver`, 4 new).
- Display (Xvfb, one process each): 8 of the 9 screensaver display tests pass. `screensaver_coverflow_renders_in_a_live_gtk_window` fails on `main` too (empty screenshot; it needs real OpenGL, which this Xvfb lacks, with Cairo or GL renderer).
- GUI harness `screensaver`: its report ends at the editing prerequisites (27 PASS, 2 FAIL: the pre-existing editor checks below), so it reached no screensaver step.
- The owner checked Cover Flow and the other styles by hand: working.
- **Pre-existing, found on 2026-11-24:** GUI harness `editing` failed "Editor Undo/Redo sequences" and "Editor Reset" on `954a99db` too (27/29). The owner confirmed undo, redo and Reset work by hand; the cause was the harness clicking moved buttons, fixed on `fix/gui-harness-editor-checks` (see Next). Undo history is per editing session by design; it does not survive closing the photo.

### 16 · Photo change: one notification, one fan-out (merged 2026-11-26)
Merged into `main` 2026-11-26 (merge `41d31b9c`), approved by the owner; branch deleted. Open: the follow-up below (folder favourite Smart Album recount). Next in order: 18.

Started 2026-11-26 at `main` @ `f94fa7e5` on `refactor/photo-change`. Design decisions taken by the agent on the owner's standing instruction (closest to today's behaviour, drift fixed).

#### Before (at `f94fa7e5`)
Eight change sites, each refreshing its own subset (read from the code):

| Site | Gallery tiles | Viewer objects | InfoBar | Properties (front) | Library counts | Album counts | View membership |
|---|---|---|---|---|---|---|---|
| Marks (`photo_mark_commands::run`) | yes | shown photo only | yes | yes | yes | yes | `photo_marks::plan` |
| Editor saved (`build.rs` `saved`) | yes | no (viewer is closed while editing) | yes | no | no | yes | open Smart Album with an Edited rule |
| Bulk edit (`finish_bulk_recipe`) | yes | yes | if shown | no | no | yes | any metadata filter, History, or Reset |
| Rotate (`rotate_current_photo`) | yes | `refresh_current` | yes | yes | no | yes | open Smart Album with an Edited rule |
| Trash (`trash_photos`) | rebuild | closes | cleared | not cleared | yes | yes | rebuild |
| Rename (`show_rename_dialog`) | the clicked object only | no | yes | **no** (file name, path stale) | no | no | **never** (search and Name sort ignored) |
| Tags (Properties chips) | n/a | n/a | n/a | that panel's tag rows only | no | yes | open Smart Album with a Tags rule; **a metadata Tags filter ignored** |
| Scan updates (`PhotosUpdated`, in-place `PhotosIndexed`) | yes | **no** (viewer keeps old facts) | yes | **no** | scanner's own | at IndexingFinished | scan's own gate |

#### Decisions (2026-11-26, agent)
- F1: pure `photo_change.rs`: `ChangeKind` (Marks(Membership), Recipes, Rotated, Renamed, Tagged, Trashed, Indexed, Removed) and a `ChangeView` (front, whether the shown photo changed, sidebar destination, sort, search, metadata filters, open Smart Album rules) go in; a `FanOut` comes out: what the shown photo's surfaces do (keep / refresh the front surface / clear), library counts, album counts, view membership (`photo_marks::Membership`). Table tests.
- F2: GTK adapter `photo_change_widgets.rs`, one function `photo_changed(context, PhotoChange)`; `PhotoChange` carries the new values each site already has (mark plan, recipes, rotated/renamed photo, tagged id, trashed ids, scan records, removed ids). It always writes the values to the gallery's objects and tiles and to the viewer's own objects, then applies the `FanOut`. Callers keep their database writes and their error handling; the fan-out runs only after a write succeeded.
- F3: shown photo: Trashed clears the InfoBar and Properties (the viewer closes, as today); every other kind refreshes the InfoBar and the front surface's Properties when the shown photo is among the changed ids; Removed (scan) keeps them (gallery and viewer move their own selection).
- F4: library counts: Marks and Trashed. Scan kinds keep the scanner's batched counts.
- F5: album counts: every kind except Indexed (the scan recounts once at IndexingFinished, as today).
- F6: membership: Marks pass `photo_marks::plan`'s answer through; Trashed rebuilds; Removed removes; Indexed keeps (the scan's own gate decides what reaches the gallery). Recipes, Rotated, Renamed, Tagged rebuild when a field they change is narrowed: a metadata filter with a selection on it, or the open Smart Album's rules naming it (Recipes, Rotated → Edited; Renamed → FileType; Tagged → Tags), plus Recipes in History, plus Renamed under a search (it matches paths) or the Name sort.
- F7: drift dropped: bulk edit rebuilt under *any* metadata filter and always after Reset; now only by F6 (a recipe changes only Edited; History is kept). A bulk edit reports each slice as `Recipes { more_coming: true }` (values and the shown photo, so tiles still change as it runs; no recount, no rebuild), then its end once with no photos (recount and rebuild once).
- F8: out of scope: the scan's append queue and counts batching, collage tile refresh after the editor, the editor's own state, `photo_marks::plan`. The folder favourite (`layout.rs`) keeps its own grid rebuild; its shown-photo re-read (`reload_shown_photo`) now goes through the adapter as `Indexed`. Follow-up: it never recounts Smart Albums (a Favourite rule goes stale until the next recount).

#### Stages
1. Pure `photo_change.rs` with table tests (4, seen red against a stub first). Done: `de2b0515`.
2. Adapter `photo_change_widgets.rs`; marks, editor save, bulk edit, rotate, trash, rename, tags, scan updates and removals moved onto it; `smart_albums_changed`, `show_changed_photo`, `update_counts`, `Gallery::update_edit_recipe` and bulk's `refresh_grid_when_done` deleted. Display tests `a_scan_update_reaches_the_viewer_and_its_properties` and `untagging_under_a_tag_filter_drops_the_photo`, seen red with the adapter put back to the old sites' behaviour. Done: `71b2acd7`. The owner approved adding `photo_change_widgets.rs` as an owner of the `photo-marks` rule (it writes the gallery's marks).
3. Owner rule `photo-change` (`photo_updated` and `update_library_counts` only in the adapter, the InfoBar, the sidebar and the InfoBar responsive tests; allowed: the scan's batched counts in `build.rs` and four test fixtures; two self-test cases), `photo-marks` gains the adapter as owner; GLOSSARY (**Photo change**), AUDIT-INDEX. Done in the commit after `71b2acd7`.

#### Verification so far (2026-11-26)
- `cargo check --locked` and `--tests`: no warnings.
- Unit: `window::photo` (49 passed, includes `photo_change` 4).
- Display (Xvfb, one process each): the two new tests; existing `copy_and_paste_edits_menu_persists_the_recipe_for_export`, `rotating_in_the_viewer_refreshes_the_viewer_properties`, `trashing_photos_updates_library_counts`, `albums_home_keeps_browsing_filters_after_edits_and_recounts`, `marks_change_a_whole_selection_or_nothing`, `marks_recount_smart_albums_once_per_burst`: all pass.
- `scripts/check-presentation-owners.sh`: only the four known `open_files.rs` hits; `--self-test` ok.
- Not covered by tests: the rename dialog, the editor's `saved` callback and the scan event handler in `build()` (their adapter paths are tested).

### 17 · Album list (merged 2026-11-26)
Merged into `main` 2026-11-26 (merge `2d7a5e27`), approved by the owner. Open: the follow-ups below and the pre-existing album view test failure. Next in order: 16.

Started 2026-11-26 at `main` @ `43b42762`. Decisions E1-E8 approved by the owner.

#### Before (at `43b42762`)
- Albums home: 8 writers (album edits through `refresh_album_ui`, the Smart Album recount, a filter change in Albums, opening Albums, `album_theme_changed`, the Settings theme callback, the startup populate, the library switch), reached through `albums_home_refresh_slot` (6 clones) or `albums_view::refresh` directly; only the recount and the filter change guard stale results.
- Sidebar album rows: 6 writers; startup (`sidebar::build`) and the library switch gave it the filtered `browse_albums` list.
- Add to Album: the photo menu and Properties build their list fresh; the InfoBar button's popover was built once and rebuilt only by `refresh_album_ui`.

#### Bugs found (each reproduced by a test seen red first)
1. Startup's sidebar album counts were narrowed by a toolbar rating left saved by the last session (the list was queried before the session reset). `sidebar_album_counts_ignore_a_rating_saved_by_the_last_session`: count `1` for `2`. The library switch passed the same filtered list (code reading).
2. After a library switch the InfoBar's Add to Album still listed the old library's manual albums (album ids are per library). `add_to_album_lists_the_open_librarys_manual_albums`: `["Old library album", …]`.
3. The library switch's Albums home was counted before the switch reset the rating (code reading; same fix as 1).
4. A recount still running when an album was edited applied its older lists after the edit. `an_older_recount_never_overwrites_a_newer_album_edit`: two home applications for one.

#### Decisions (approved 2026-11-26)
- E1: pure `album_list.rs` + GTK adapter `AlbumList` (`album_list_widgets.rs`); `PhotoActionContext.albums` replaces `refresh_albums_home`; the home and the sidebar are attached later.
- E2: change → surfaces: Edited, Appearance, LibraryOpened: sidebar rows + home (if shown), now; PhotosChanged: both, batched worker, skipped without Smart Albums; BrowseChanged: home (if shown), worker; Shown: home, now.
- E3: album edits refresh the album rows only, not the folder tree and counts; folder removal keeps its full sidebar refresh (unfiltered albums) and tells `AlbumList`.
- E4: the InfoBar Add to Album list is built each time it opens (`set_create_popup_func`); manual albums only.
- E5: a hidden home is not refreshed; opening it reloads it.
- E6: one Appearance rule (the Settings theme callback also refreshes the album rows).
- E7: bugs 1, 3, 4 (and 2, through E4) fixed here.
- E8: collection navigation's album order, membership semantics, `manual_albums` and the album views' internals unchanged.

Owner safeguards: a library switch invalidates batched recounts and running results; results counted under older browsing filters are dropped; Albums home layout, sort, Type filter, cover size and position kept; guards kept (ask before changing one).

#### Stages
1. Pure `album_list.rs`: `AlbumChange`, `plan`, `AlbumListState` (per-surface generations, library epoch, batching) with table tests. Done: `b76ad42f` (dead-code warnings until stage 2).
2. `AlbumList` adapter; every writer moves onto it; the library switch hands over with `LibraryOpened` after its rating reset (bug 3); the InfoBar Add to Album is built on open (E4, bug 2, moved here from stage 3 so no commit leaves that menu stale); slot, field, thread-locals, `refresh_album_ui`, `recount_smart_albums` deleted. Bugs 4 and 2 tests red first. Done: `eada23c5`.
3. Startup and library switch give the sidebar whole albums (bug 1, test red first). Done: `8d633499`.
4. Owner rule `album-list` (`albums_view::refresh`, `sidebar::refresh_album_rows` only in `album_list_widgets.rs`; two self-test cases; no existing rule changed), docs.

#### Verification (2026-11-26)
- `cargo check --locked` and `--tests`: no warnings.
- Unit (one filtered run): `window::album_list` (4, new), `window::photo_list`, `window::photo_action_tests`, `window::photo_marks`, `db::tests`, `db::browse_scope`: 96 passed.
- Display (Xvfb, one process each): new `an_older_recount_never_overwrites_a_newer_album_edit`, `add_to_album_lists_the_open_librarys_manual_albums`, `sidebar_album_counts_ignore_a_rating_saved_by_the_last_session`; existing `albums_home_keeps_browsing_filters_after_edits_and_recounts` (now: a home result counted under older filters is dropped after they change), `marks_recount_smart_albums_once_per_burst`, `trashing_photos_updates_library_counts`, `rotating_in_the_viewer_refreshes_the_viewer_properties`, `toolbar_rating_filter_shows_it_is_off_in_ratings`, `save_as_smart_album_copies_the_active_filters`, `a_gallery_shown_now_drops_an_older_refresh`, `smart_albums_share_the_overview_and_its_type_filter`, `album_layout_control_shows_coverflow_and_persists_it`: all pass.
- **Pre-existing, found 2026-11-26:** `albums_view::tests::album_view_modes_preserve_albums_and_click_navigation` fails on `main` @ `43b42762` too (bookshelf photo-count colour, `albums_view.rs:2236`). **Resolved 2026-11-26: the test was stale, the app was right.** Four expectations predated the 2026-10-25 album redesigns: the bookshelf labels are cream `#fff8e7` on the shelf art (`1cc11bec`, shared `albums.css`), not brown `#3a210f`; the bookshelf picks frames with `bookshelf_frame_index` and its own cover theme (`4860770b`), not `selected_frame_index(…, 0)`; the bookshelf frames covers whatever the covers setting (`album_frame_paths_for_layout`, `1cc11bec`); the redesigned scene fills the viewport (`113251c9`), so the scroll check needs albums that overflow (40, asserted). Each found by measuring in the test (actual colour, the card's stored frame opening, the scroll range). Test-only change; the test passes, `albums_view` unit tests 47 passed.
- `scripts/check-presentation-owners.sh`: only the four known `open_files.rs` hits; `--self-test` ok.
- Not covered: the library switch's album handover itself (it lives in `build()` and needs a second registered library; its pieces are tested: `another_library_drops_running_results_and_waiting_batches`, the Add to Album list after a connection change). Not run: full suite, GUI harness, by-hand check.

#### Follow-ups
- 20: `PhotoActionContext` lost `refresh_albums_home`; `sidebar`, `create_album`, `import_folder`, `delete_album`, `on_unavailable` remain for folder removal's full sidebar refresh.

### 15 · One photo-list pipeline (merged 2026-11-26)
Merged into `main` 2026-11-26 (merge `456325ac`, branch deleted), approved by the owner. Open: the follow-ups below; collection navigation's test gap is recorded under 18. Next in order: 17.

Started 2026-11-26 at `main` @ `0653bd77`, on top of 14's `BrowseScope`. Decisions D1-D6 approved by the owner.

#### The four entry points before (at `0653bd77`)
| Step | Grid refresh | Startup | Library switch | Collection navigation |
|---|---|---|---|---|
| Query | `collection_photos` | `collection_photos` | own `match`, rating forced to All | 12 hand-written copies, search kept per candidate |
| Formats | yes | yes | yes | yes |
| RAW+JPEG pairing filter | yes | no | no | no |
| Gallery pairing mode / pair folders | set (before the worker) | not set | not set | not set |
| Recently Added limit | without a search | yes | yes | some branches, even while searching |
| Files check | yes | yes | yes | yes |
| Order | Folder stream / History kept / sort | same | same | always `sort_photos`; folder pages are one folder |
| Thread, stale results | worker, generation | GTK, startup generation | GTK, `gallery.replace` without a generation bump | GTK, `gallery.replace` without a generation bump |

Intentional and kept: startup and the switch are synchronous; the switch forces the rating to All and clears the search; navigation keeps its own page shapes (single-folder flat pages) and its search scope (candidate's destination plus the search). Omissions: pairing outside the grid refresh (added only there by `9fc96934`); no generation bump before the switch and navigation replace the gallery (suspected stale-result bug, not reproduced). Also: navigation's `Folder(current_folder_id)` arm is dead (an early return), left for 18.

#### Decisions (approved 2026-11-26)
- D1: startup, the library switch and navigation apply RAW+JPEG pairing and set the gallery's pairing state.
- D2: the switch and navigation invalidate outstanding refresh generations before they switch libraries or replace the gallery; a stale worker cannot update photos or pairing state (the grid refresh now sets pairing state with its result, only while current).
- D3: navigation keeps its single-folder flat pages (the Folder stream for them is 18's decision).
- D4: navigation keeps each candidate's destination plus the search.
- D5: the Recently Added limit applies only without a search, everywhere.
- D6: owner rule: the pipeline steps are called only from `photo_list.rs`; tests stay allowed.

Owner requirements: keep navigation fast (its "next non-empty page" checks skip ordering, `photo_list_has_photos`); Smart Album membership and the five round-three fixes kept; GTK stays outside the pipeline.

#### Stages
1. `photo_list.rs`: `PhotoListRequest`, `PhotoList`, `photo_list`, `photo_list_has_photos`; `collection_photos`, `limit_recently_added`, `apply_files_check` moved in. Table tests. Done: `74e2941c` (builds with dead-code warnings until stage 2).
2. Grid refresh and startup use it (`startup_photos` removed); the grid refresh applies pairing state with its result, only while current; startup gives the new gallery its pairing state. Done: `412912bf`.
3. Library switch uses it, invalidates refreshes before swapping the connection and shows its list through `show_photo_list_now` (invalidates again). Red-first test `a_gallery_shown_now_drops_an_older_refresh` (the older refresh replaced the newer list: `[1, 2, 3]` for `[9]`). Done: `26395d9c`.
4. Collection navigation's 12 lists are `photo_list` requests on each candidate page; the "next non-empty album" checks use `photo_list_has_photos` (no ordering). Done: `e48a2955`.
5. Owner rule `photo-list` (`photo_list.rs`, `image_format.rs`; self-test cases for pairing and the Files check by hand), docs.

#### Verification (2026-11-26)
- `cargo check --locked` and `--tests`: no warnings.
- Unit (one filtered run): `window::photo_list` (6, new), `window::photo_action_tests`, `window::photo_marks`, `db::browse_scope`, `db::tests`, `db::filters`: 104 passed. Includes the round-three unit tests (`sidebar_rating_destinations_are_independent_of_toolbar_and_favourites`, `startup_restores_history_in_history_order` now through the pipeline, `scan_appends_new_photos_only_to_an_unfiltered_view`) and the Smart Album rule tests.
- Display (Xvfb, one process each): `a_gallery_shown_now_drops_an_older_refresh`, `toolbar_rating_filter_shows_it_is_off_in_ratings`, `trashing_photos_updates_library_counts`, `rotating_in_the_viewer_refreshes_the_viewer_properties`, `albums_home_keeps_browsing_filters_after_edits_and_recounts`, `rating_filter_refresh_invalidates_previous_folder_membership`, `raw_jpeg_header_stays_in_place_after_search_reveal`, `rapid_folder_navigation_keeps_superseded_destination_hidden`, `folder_navigation_hides_unrestored_destination_paint`: all pass.
- `scripts/check-presentation-owners.sh`: only the four known `open_files.rs` hits; `--self-test` ok.
- Not covered by a test: collection navigation itself (it lives in `build()`; candidate 18 makes it testable). Its request shape is covered by `navigation_pages_are_one_folder_sorted_flat_with_favourites_kept`. Not run: full suite, GUI harness, by-hand check.

#### Follow-ups
- 18: collection navigation out of `build()` (its dead `Folder(current_folder_id)` arm; whether its folder pages should be the Folder stream).
- 19: the scan's progressive appends still decide "does this photo join" outside the pipeline (`admits` from 14's follow-ups).

### 14 · Browse scope (merged 2026-11-26)
Merged into `main` 2026-11-26 (merge `16fa04e7`, branch deleted). The owner approved the revised decisions 4, 6 and 7 and checked the rating picker, facet counts, Smart Albums, library switching and search by hand: working. Follow-ups below stay open. Next in order: 15.

Started 2026-11-26 at `main` @ `8bd8cd7c`. The owner approved the nine decisions below and asked for the agent to decide open questions itself.

#### Decisions
1. The value holds the destination, the search, the toolbar rating and the saved metadata filters. The sort stays out (it orders, it does not select); photo marks keep taking it.
2. It lives in `src/db/browse_scope.rs` with its own `Destination`; the window maps `SidebarFilter` onto it in one tested function (`browse_destination` in `library.rs`). Rules there: a search is library-wide; the Folder stream, Recently Added, Library and All browse all photos; Ratings and Rating(n) carry their own rating.
3. It replaces the facet `filters::Scope`; `facets` and `count_matching` take a `BrowseScope`.
4. **Revised while implementing.** Planned: the rating cell is the truth, the settings row a write-only mirror. The Albums home, album covers (`albums/card.rs`, `coverflow.rs`) and the search suggestions only hold a connection, and wiring the cell into them belongs to 17 and 20. So `BrowseScope::load` is the single reader of the session rating row (`RATING_SETTING`); the toolbar still writes row and cell together, and the cell still serves photo marks and the offline watch.
5. `RatingFilter` moved into db as the typed rating. One rating rule: `effective_rating` (the destination's for Ratings / Rating(n), else the toolbar's), applied once, in SQL. Only Corrupt, Online and Offline are checked on loaded photos (`apply_files_check`), at the pipeline step the old rating pass used.
6. **Revised.** No `admits(photo)`: no caller needs it yet and the metadata fields are not on `db::Photo`. The Files check stays outside db (`apply_files_check`). Candidate 15 can add `admits` when its reducer needs it.
7. **Revised.** Two questions, not two versions of one: `is_narrowed()` (metadata filters or an applied toolbar rating) answers "may a photo of the destination be missing?" (scan appends, the chosen album cover, the scan's final Folder refresh, which now also rebuilds under a toolbar rating). "Could an edit or a scan's metadata update move a shown photo?" stays metadata-only (in-place scan updates, the History/editor teardown refresh `build.rs`, `photo_actions.rs` after a batch edit): those changes never touch the rating, and refreshing the grid on every editor close under a rating filter would be visible churn.
8. Scope: the value, the mapping, the predicate, `is_narrowed`, every db reader taking `&BrowseScope` (`Filters::for_browsing` deleted), facets, album counts, the card cover, the stale checks, collection navigation's reads (it stays in `build()` until 18). `collection_photos` takes the scope; formats, RAW+JPEG, the Recently Added limit and sorting are unchanged (15).
9. Branch `refactor/browse-scope`, one commit per stage; push allowed, merge only on approval.

Owner safeguards (2026-11-26): scan batching kept (one scope per indexed batch); workers get immutable scope snapshots and drop stale results (`BrowseSnapshot`: library path plus scope; the grid refresh keeps its generation counter); Smart Album rules keep their own saved rating string (`AlbumRules::predicate`, `rating_filter`), every saved spelling (`0`, `unrated`, `stars`, `1`-`5`) still matches and the JSON is not rewritten; the five round-three fixes kept; sorting, RAW+JPEG and the pipeline untouched.

#### Stages
1. `BrowseScope`, `Destination`, `RatingFilter`, `BrowseSnapshot` with table tests. Done: `2375d8d8`.
2. Every browsing query takes the scope; callers build it through the mapping. Done: `e6d38ca1`.
3. Docs: this section, GLOSSARY (Browse scope), AUDIT-INDEX. Done: `f415fc5a`.

#### Behaviour now aligned (was drift)
- Facet counts and the photo count use the grid's search (path, date, album name; before: path only) and its destination (History, Ratings and Rating(n) narrow the counts too).
- A library switch lists the new library's photos without a stale saved toolbar rating (the setting is reset right after; before, the list could be filtered by it while the picker showed Clear).
- Searching from Ratings / Rating(n) is library-wide under the toolbar rating, as the search rule says; before it also kept only rated photos.
- Save as Smart Album from a sidebar rating destination saves the rating shown there.

#### Verification (2026-11-26)
- `cargo check --locked` and `--tests`: no warnings. Stage 1 checked alone (`db::browse_scope` 7/7 on the old tree).
- Unit suite: 1072 passed, 0 failed. New: `db::browse_scope` (effective rating, narrowed, Files choices, rating keys, SQL membership per destination/search/rating, metadata parameters, stale snapshots), `browse_scope_maps_every_sidebar_destination`, `saved_smart_album_rating_spellings_still_match`, a saved `"0"` rule in `smart_album_rules_on_marks_rebuild_the_album`. Tests were written with the module, not seen red first.
- Round-three fixes: `sidebar_rating_destinations_are_independent_of_toolbar_and_favourites`, `startup_restores_history_in_history_order`, `scan_appends_new_photos_only_to_an_unfiltered_view` (unit), and in Xvfb `toolbar_rating_filter_shows_it_is_off_in_ratings`, `trashing_photos_updates_library_counts`, `rotating_in_the_viewer_refreshes_the_viewer_properties`, `albums_home_keeps_browsing_filters_after_edits_and_recounts`: pass.
- Xvfb also: `save_as_smart_album_copies_the_active_filters`, `rating_filter_refresh_invalidates_previous_folder_membership`, `metadata_panel_navigation_auto_closes_and_allows_manual_reopen`: pass.
- `scripts/check-presentation-owners.sh`: only the four known `open_files.rs` hits.
- Not run: GUI harness. The owner's by-hand check replaced the planned smoke check.
- Saved for later: `scripts/browse-scope-checks/run.sh` (rating picker, metadata panel count, Ratings under Unrated, Smart Albums saved as `0` and `unrated`, search, library switch with a stale rating; private Xvfb, copy of a GUI-harness library). Not run yet: its AT-SPI selectors may need adjusting on the first run.

#### Follow-ups
- The rating is still held twice (session row for queries, cell for photo marks and the offline watch); one owner when 17/20 give the views a scope.
- `admits(photo)` for 15's reducer.

### 18 · Collection navigation out of `build()` (merged 2026-11-26)
Merged into `main` 2026-11-26 (merge `ecc8e954`), approved by the owner; branch deleted. Checked by hand by the owner 2026-11-26. Library-switch test added 2026-11-26: `viewer_up_and_down_drop_a_move_planned_in_the_previous_library` (display; seen red with the database check removed from the worker-result guard). Nothing open.

Started 2026-11-26 at `main` @ `5a39d0a7` on `refactor/collection-navigation`. Decisions N1-N8 approved by the owner 2026-11-26 with the additions below; the agent's own choices are marked (agent).

#### Before (at `5a39d0a7`, `build.rs:1254-1820`)
- One ~340-line closure behind Up/Down in the viewer (`lightbox/impl.rs:1246`, `shortcuts.rs:125`); `collection_navigation_slot` written, never read.
- Hard-coded order All → Favourites → Recent → albums → folders; the sidebar shows All → Recent → Favourites → Ratings → History, albums, folders. Ratings, Rating(n) and failed boundaries fell back to the folder next to the current photo's folder, in database order, sometimes favourites-only or Recent-limited while the sidebar said plain Folder.
- Folder pages were single-folder flat lists, and in Folder mode Up/Down was a no-op (the Folder arm dead): folders were a dead end.
- "Show this page" copied 9 times; none saved the last view, synced the rating button's scope or the date-browser button. Backward landing was the last photo at some boundaries, the first at others. Every candidate page was listed in full on the GTK thread to test emptiness.

#### Decisions
- N1: pure `collection_navigation.rs` (the sequence of stops, the next eligible stop, folder rows, landing) with table tests; GTK adapter `CollectionNavigation` (`collection_navigation_widgets.rs`); the `build()` closure, the dead slot and the dead Folder arm deleted.
- N2: the visible sidebar order: library rows as shown (hidden rows skipped; Rating(n) only while Ratings is expanded), then albums as the sidebar lists them (manual and Smart Albums), then the visible folder rows. A collapsed section heading does not remove its rows. (agent) Library home, Albums home and History are not stops (History opens photos in the editor, not the viewer).
- N3: the current photo's neighbouring-folder fallback and its mislabelled filtered folder pages are gone.
- N4: folders are the continuous Folder stream. Landing on a folder shows the stream with the viewer on that folder's first photo (last going back); in Folder mode Up/Down moves to the previous/next visible folder row that has photos, inside the stream the viewer already holds; past the last folder the sequence wraps on. (agent) A photo in a folder whose row is not shown (a collapsed tree, Imported-only mode) belongs to its nearest shown ancestor row.
- N5: forward lands on the first eligible photo, backward on the last, including within folders.
- N6: a stop is eligible when the shared photo-list pipeline lists a photo for it under its own browse scope (`PhotoListRequest::for_view`: toolbar rating except on rating pages, metadata filters, Smart Album rules, format visibility, RAW+JPEG pairing, the Recent limit, the Files check); folder rows from the one stream list. Only the target's list is built.
- N7: navigation does the sidebar click's destination bookkeeping through one shared step (`enter_destination`, extracted from `layout.rs` unchanged: date-browser resume/exit, filter, date-browser button, rating scope sync, section layout, last view saved, sidebar selection), keeps the viewer open, and selects the landing photo; the sidebar click itself is unchanged.
- N8: triggers unchanged (Up/Down in the viewer only).
- Owner additions: wrap at both ends of the eligible sequence; with only one eligible collection nothing happens; the current viewer image stays until the target is ready; stale results are dropped (a newer press, a destination or search change, the viewer closing, a library switch); presses during a navigation are queued and run one after another.
- Search (owner, 2026-11-26): while a search is active Up/Down does nothing (every page shows the same global search results).

#### Stages
1. Pure `collection_navigation.rs`, table tests first (5, seen red against a stub). Done in the stage 1 commit.
2. `CollectionNavigation` adapter on a worker with stale-result guards; `enter_destination` extracted; the `build()` closure deleted (library rows and albums). `sidebar::navigation_destinations` replaces `visible_folder_ids`; `Gallery::select_last_photo` and `SectionedFolderView::scroll_to_index` lost their last caller and are deleted. Display tests `viewer_up_and_down_walk_the_sidebar_collections`, `viewer_up_and_down_drop_stale_and_needless_moves` (the stale test seen red with the destination check removed). Folder rows are not stops until stage 3 (dead-code warnings for the folder helpers until then). Done in the stage 2 commit.
3. Folder rows: the continuous stream, landing within folders, navigation inside Folder mode. The worker lists the stream once when the walk first reaches a folder row (or uses the viewer's photos in Folder mode, with the shown photo's row as the current one); inside the stream only the viewer moves. Display test `viewer_up_and_down_move_through_the_folder_stream`. Done in the stage 3 commit.
4. Owner rule `collection-navigation` (`set_collection_navigation_handler` only in the adapter, which installs itself with `install`; one self-test case). Done in the stage 4 commit. GLOSSARY and AUDIT-INDEX entries added. The by-hand check and the library-switch test were done later (see the top of this section).

#### Verification (2026-11-26)
- `cargo check --locked` and `--tests`: no warnings.
- Unit: `window::collection_navigation` 5 passed (red against a stub first).
- Display (Xvfb, one process each): `viewer_up_and_down_walk_the_sidebar_collections`, `viewer_up_and_down_drop_stale_and_needless_moves` (red with the destination check removed), `viewer_up_and_down_move_through_the_folder_stream`: pass.
- `scripts/check-presentation-owners.sh`: only the four known `open_files.rs` hits; `--self-test` ok.

**Test coverage gap (recorded 2026-11-26, after 15).** Collection navigation (the `collection_navigation` closure in `build()`, `src/window/build.rs`, wired to the viewer through `Lightbox::set_collection_navigation_handler`) has no test of its own: no unit or display test drives it, and the GUI harness has no step for it. 15 moved its lists onto the shared pipeline; what is tested is only the request shape its pages use (`navigation_pages_are_one_folder_sorted_flat_with_favourites_kept` in `window::photo_list`) and the stale-result guard it calls (`a_gallery_shown_now_drops_an_older_refresh`). Untested behaviour:
- which page comes next in each direction (folders in visible sidebar order, albums in order, the Recently Added ↔ albums ↔ folders boundaries, library views moving by the current photo's folder);
- skipping empty candidates (`photo_list_has_photos`), including under a toolbar rating, metadata filters, a search and RAW+JPEG pairing;
- favourites within a folder page, the Recently Added limit on folder pages;
- what it updates: the sidebar filter and selection, section layout, grouping, gallery, `select_last_photo`, and reopening the viewer on the new page.

Also seen in 15: the `Folder(current_folder_id)` arm is dead (the closure returns early for Folder), and whether its folder pages should be the Folder stream instead of single-folder flat pages is 18's decision (15 decision D3). Moving it out of `build()` into a pure "next page" decision plus a GTK adapter is what makes those testable; write the table tests first.

### 19 · Scan events as a reducer (merged 2026-11-26)
Merged into `main` 2026-11-26 (merge `db8d6588`), approved by the owner; branch deleted. Open: the two suspected bugs below (need approval), and an import seen by hand running to "✓ Previews complete".

Started 2026-11-26 at `main` @ `b8e3dda8` on `refactor/scan-events`. Decisions Q1-Q5 approved by the owner 2026-11-26; the agent's refinements are marked (agent).

#### Before (at `b8e3dda8`, `build.rs:5697-6417`)
- One ~720-line 50 ms `timeout_add_local` closure in `build()`, no tests: refresh-prepare events, then the `ScanEvent` match (~430 lines), then the sidebar-count throttle (50 photos or 250 ms), gallery appends (192 per tick) and thumbnail refreshes (128 per tick).
- Decided inline: generation reset and isolation, the events let through after Stop, which new photo joins the view (no search, no metadata filter, no toolbar rating, enabled format, view All or the photo's own folder), in-place rereads, the `IndexingFinished` / `Finished` rebuild rules (grid refresh, Folder-stream rebuild, next queued folder, Maintenance no-op), and the completion messages per job kind.

#### Decisions (approved 2026-11-26)
- Q1: a reducer. `ScanView` (`scan_view.rs`, pure) holds the per-generation state (counters, network flag, failure shown, the pending append queue, pending sidebar counts and their throttle, the dirty-thumbnail queue); it returns `ScanEffect` lists the adapter applies in order. Refresh-prepare events stay outside (job startup, not showing a scan). (agent) The reducer takes the job as `&mut ScanJobState`, a plain value, and makes the `Finished` / `Cancelled` job changes itself, instead of returning job effects: the totals it reports are read back in the same step, and effects would repeat the job arithmetic in the adapter.
- Q2: behaviour-preserving. Suspected drift gets its own test seen red, its own commit, and the owner's approval before behaviour changes (see "Suspected bugs" below).
- Q3: the reducer sees the view as plain values, never SQLite or GTK. (agent) Through a small `ScanViewFacts` trait (sidebar filter, search active, browse scope, format enabled, folder exists, recovery deferred) that the adapter answers lazily, so the same queries run at the same moments as today (the browse scope once per indexed batch, the format per new photo) and an idle tick does no extra work. The test fake is the second adapter.
- (agent, found while wiring) Admission is its own step, `ScanView::admit`, before `on_event`: onboarding holds the scan job and must see each event before the reducer changes the job (Finished, Cancelled) and outside its `RefCell` borrow, as before.
- Q4: `src/window/scan_view.rs` (pure) and `src/window/scan_view_widgets.rs` (GTK adapter); `build()` only wires the timer.
- Q5: `PIC_WATCH` / `PICASA_TRACE` / `SCAN FAILED` / `SCAN COMPLETE` lines keep their exact text and are printed by the adapter; the reducer returns the numbers.
- Owner constraints: timer interval, per-tick event and time caps, batch sizes, throttles, cancellation, generation isolation and trace output unchanged; uses the existing `BrowseScope`, `PhotoChange` and album-count refresh.

#### Bugs found after the reducer (fixed; merged 2026-11-26, merge `50238693` of `fix/scan-admission-pairing`, approved by the owner)
Both predate candidate 19 (the same rules were inline in `build()`); each fix has its own commit and tests seen red first.
- **Folder view admission** (recorded as "subfolder admission"; the recorded cause was incomplete). A Folder view is not one folder: `browse_destination` maps `Folder(_)` to `AllPhotos`, and the gallery shows the whole library as the Folder stream, one section per folder (`photo_list` test: `Folder(2)` lists every photo). The live rule admitted a new photo only when `photo.folder_id` was the open folder, so its photos landed at the end of the stream as a second section, while subfolders and every other folder waited for the final rebuild, or after Stop for the next refresh. Fix (owner's option a, `bc59678c`): only All Photos takes live appends. In a Folder view (no search) new photos mark the view stale (`ScanView::view_stale`); an import's end of indexing rebuilds the stream in place (`RebuildFolderStream`: selected folder and scroll kept; before, a full `refresh_grid` jumped to the folder) and only when photos are missing; a stopped job rebuilds once if any are; a finished job rebuilds if still stale; any rebuild clears it. Refresh jobs keep their end rules. Tests: `which_new_photo_joins_the_view` (own folder row), `the_format_is_asked_only_for_new_photos_that_may_join`, `a_folder_view_shows_new_photos_at_the_rebuild_not_live`, `a_folder_view_is_not_rebuilt_when_no_photo_is_new`, `all_photos_keeps_its_live_appends_and_its_refresh`, `stop_in_a_folder_view_rebuilds_the_stream_only_when_photos_are_missing`, `a_multi_folder_refresh_in_a_folder_view_rebuilds_once_at_the_end` (a guard; passed before the fix).
- **RAW+JPEG pairing** (confirmed). Pairs are collapsed only when a full list is built (`photo_list` → `image_format::retain_raw_jpeg_pair_mode`); the gallery's pair mode only labels the header toggle. Live appends skipped pairing, so under Prefer RAW / Prefer JPEG both halves of a new pair showed until the final rebuild, and for good after Stop. Fix (`811b18f2`): a new RAW or JPEG photo whose twin is already catalogued (`image_format::has_raw_jpeg_twin`: same folder and stem, the other kind, not trashed, format shown) is not appended. A withheld preferred half marks the view stale, so the end of indexing, the job's end or Stop rebuilds once and shows the preferred half whatever the arrival order; a withheld non-preferred half needs nothing. The non-preferred half may show alone while the scan runs (approved). Both mode does no twin lookup; the pair mode is read once per batch that may append. The lookup reads only `dir/stem.*` through the `path` UNIQUE index (`+folder_id` keeps the planner off `idx_photos_folder`; the test checks the plan). Catalogue counts are unchanged: they never apply pairing or format visibility, in or out of scans. Tests: `a_new_pair_never_shows_both_halves_and_stop_shows_the_preferred_one` (Prefer RAW and Prefer JPEG, both orders, Stop right after the second half, normal completion reconciled once), `both_halves_in_one_batch_wait_for_the_rebuild`, `unpaired_files_and_both_mode_append_as_before` (standalone RAW and JPEG, same name in another folder, PNG, Both mode with no lookup), `a_raw_jpeg_twin_is_the_other_kind_with_the_same_stem_in_the_same_folder` (database: both orders, standalone, other folder, Trash, longer stem, PNG, hidden RAW format, query plan).
- Verification (2026-11-26, at `811b18f2`): `cargo check --locked` and `--tests` without warnings; `window::scan_view` 28 passed; with `window::photo_list`, `image_format`, browse scope and `scan_appends_new_photos_only_to_an_unfiltered_view`, 46 passed; owner script: only the four known `open_files.rs` hits, `--self-test` ok; GUI harness `import` suite on a release build of the branch, 11/11 PASS (real GUI folder import, duplicate import, restart), its application log without panic, GTK critical or borrow error. Cancellation and generation isolation: covered by the reducer tests (Stop after each half, Stop in Folder views, older generations, end-of-tick invalidation). Not yet seen live: a Folder view and Prefer RAW / Prefer JPEG during a real scan (the harness covers neither).
- Case-differing stems (`db4bccdd`): the full list pairs stems ignoring ASCII case, so the live lookup now does too: each letter-case spelling of the stem is its own `path`-index range (every spelling up to six letters, else as written, lower and upper case). No schema change, no folder or table scan. Tests: `twin_lookups_try_each_letter_case_spelling_of_short_stems` and the case rows of the database test (both orders), seen red first.
- Real scans (2026-11-26): all 14 scenarios passed. `cargo run` on a private Xvfb display and D-Bus, a throwaway library (15 generated photos, its registry pointed at the copy), real Nikon RAW+JPEG files from `/mnt/steam/Wickus/DCIM/104NCZ_5` copied to a scratch folder, driven through the real folder chooser, Library refresh and Stop (AT-SPI, xdotool); evidence from `PIC_WATCH` / `PICASA_TRACE` lines (live appends, `gallery_replace` counts, viewport restores versus jumps to the folder) and the catalogue. Reports under `reports/scan-fix-checks/` (gitignored).
  - Both mode, All Photos import (5 pairs, 3 standalone): 13 live appends, one rebuild showing all 28.
  - Folder view, import to the end: 0 live appends, one in-place stream rebuild of all 28, viewport restored, no jump to the folder, no duplicate section.
  - Folder view, Stop during indexing of 106 files (95 catalogued): 0 live appends, one in-place rebuild of all 110 catalogued, no jump, no duplicate section.
  - Prefer RAW and Prefer JPEG, each with RAW first and JPEG first (first halves imported, second halves and 3 standalone files added by Library refresh), to the end: each time 5 first halves live, then only the 3 standalone files live (no second half of a pair), final rebuild 23 of 28 catalogued, the preferred halves.
  - The same four with Stop during the refresh (50 extra standalone JPEGs keep it busy): a rebuild on Stop exactly when the withheld second half was the preferred one (Prefer RAW / JPEG first, Prefer JPEG / RAW first), none otherwise; every time the gallery held the catalogue minus one half of each pair (23 of 28, or 73 of 78).
  - No panic, GTK critical or borrow error in any run.
- Seen while testing, later found to be the test's own doing (backlog item 3, closed): `solo/` and `other/` were not under the imported root, because the chooser completed the typed path to `…/shoot`.
- Found while scripting (not changed): the GUI-harness library copies used by `scripts/front-surface-checks/drv.py` keep an absolute database path in `libraries.json`, so a "fresh" copy opens the original harness library under `reports/gui-tests/`.
- All Photos after Stop keeps live appends at the end, unsorted, until the next refresh: a separate, pre-existing issue, unchanged here.
- Remaining risks: a stem of more than six letters spelled in some other mixed case is not found live (the full list pairs it), so both halves may show until the rebuild. With search active, a Folder view is a search result list and is not marked stale (unchanged).
- **Fixed** (approved by the owner 2026-11-26, found by hand on this branch, also on `main`): after Stop, folders an import had found stayed flat top-level rows counted 0 (no folder tree), because only a finished job ran the availability pass that rebuilds the tree and recounts the rows. A stopped job now does the same as a finished one: the availability pass, or for a folder refresh the row redraw. Test: `a_stopped_job_rebuilds_the_folder_rows_like_a_finished_one` (seen red first).

#### Stages
1. Pure `scan_view.rs`, table and event-sequence tests first: 19 tests, all seen red against a stub (`e39e6d45`).
2. `scan_view_widgets.rs` adapter; the tick body (~745 lines) leaves `build()`, which now only fills `ScanTimerParts` and calls `install`. The append gate stays `scan_may_append_new_photos` (`library.rs`), reused. The owner script's Library-counts allowance moved from `build.rs` to the adapter (`7367e87d`). No new owner rule: the status widgets are also written by the Refresh button and job startup, so the adapter is not their only writer.
3. Docs: GLOSSARY **Scan view**, AUDIT-INDEX rows.

#### Verification (2026-11-26)
- `cargo check --locked` and `--tests`: no warnings.
- Unit: `window::scan_view` 19 passed (generation isolation, Stop gate, append admission table, format asked lazily, append batches with updates and removals of queued photos, search and generation drops, sidebar-count throttle, progress throttle and thumbnail batches, network progress, Maintenance, end-of-indexing and end-of-job rebuild tables, completion messages, cancellation, removed folders, sidebar folder rows, visible-thumbnail status); `scan_appends_new_photos_only_to_an_unfiltered_view` passes.
- `scripts/check-presentation-owners.sh`: only the four known `open_files.rs` hits; `--self-test` ok.
- Not run: no display test drives a real scan through the window, and the GUI harness `import` suite needs a release build (not authorised).
- By hand (owner, 2026-11-26, `cargo run` with `PIC_WATCH_TRACE=1`): import into All Photos appends live; library refresh and Folder refresh run; Stop ends each; after the stop fix the sidebar shows the imported folder tree with real counts. No panic, GTK critical or borrow error in the logs. Not yet seen by hand: an import running to "✓ Previews complete".

### 20 · PhotoActionContext: one test fixture (merged 2026-11-26)
Merged into `main` 2026-11-26 (merge `f598440d`), approved by the owner; branch deleted.

Started 2026-11-26 at `main` @ `b54bc829` on `refactor/photo-action-context-fixture`.

#### Before
- `PhotoActionContext` (`src/window.rs`): 24 fields, all used. Built once in `build()` and 11 times in tests (9 inline literals and two private helpers, `context` in `photo_change_widgets.rs` and `album_context` in `photo_mark_commands.rs`), each spelling out all 24 fields, about 30 lines each.
- Every callback in those test contexts was already a no-op stub; no test checked a callback through the context.

#### Decisions (owner, 2026-11-26)
- Test fixture only: `#[cfg(test)] PhotoActionContext::for_tests(&connection)` (All Photos, no search, date taken newest first, toolbar rating All, nothing attached, its own album list, no-op callbacks). Each test overrides only the fields it checks with struct update syntax (`..PhotoActionContext::for_tests(&connection)`). The two private helpers are removed.
- `PhotoActionContext` stays a parameter object with all 24 fields: grouping them (`PhotoMenuCallbacks`, a browse handle) only relocates complexity (deletion test). No production code, call site or behaviour changes.

#### Verification (2026-11-26)
- `cargo check --locked` and `--tests`: no warnings. `src/window.rs` gains only the `#[cfg(test)]` block.
- Display tests that use the fixture (Xvfb, one process each), all pass: `add_to_album_lists_the_open_librarys_manual_albums`, `add_to_album_popover_scrolls_when_the_album_list_is_long`, `album_cover_action_is_only_offered_inside_an_album`, `albums_home_keeps_browsing_filters_after_edits_and_recounts`, `an_older_recount_never_overwrites_a_newer_album_edit`, `a_scan_update_reaches_the_viewer_and_its_properties`, `copy_and_paste_edits_menu_persists_the_recipe_for_export`, `marks_change_a_whole_selection_or_nothing`, `marks_recount_smart_albums_once_per_burst`, `properties_add_to_album_uses_the_shared_album_list`, `rotating_in_the_viewer_refreshes_the_viewer_properties`, `trashing_photos_updates_library_counts`, `untagging_under_a_tag_filter_drops_the_photo`.
- Tests: 97 lines added, 332 removed.

### Round three (2026-11-26): deferred, not rejected
The owner deferred all seven candidates: the bugs the review found are fixed one at a time instead of starting another refactoring cycle. The candidates stay valid; revisit them in this order when a refactor is wanted: 14 → 15 → 17 → 16 → 18, then 19 and 20.

Bugs found by the review (read from the code; fix individually):
- **Fixed** (candidate 17, on `feature/smart-albums`): after an album edit or a Smart Album recount, the Albums home got unfiltered counts. `refresh_album_ui` and `recount_smart_albums` (`src/window/albums.rs`) now feed it `browse_albums`, and a recount started under older browsing filters is dropped. Test: `albums_home_keeps_browsing_filters_after_edits_and_recounts`.
- **Fixed** (14/15), handoff bug 4, `d3d2252a` on `fix/round-three-bugs`: a restored History session showed all photos; startup's list had no History arm. Startup's list moved into `startup_photos` (`library.rs`), which queries through `collection_photos` (the grid refresh's per-destination query) and keeps History in its own order. Not candidate 15: the library switch still has its own list. Test: `startup_restores_history_in_history_order`.
- **Fixed** (14), handoff bug 1, `18923e3e` on `fix/round-three-bugs`: sidebar Ratings with the toolbar rating on Unrated was empty: SQL kept `rating=0`, then `apply_collection_rating_filter` kept 1-5. The rating destinations now query without the toolbar rating (`collection_photos`, `toolbar_rating_applies` in `library.rs`); the toolbar rating button is insensitive there with a tooltip saying why, and the metadata row's scope drops the rating so its counts match the grid. Tests: `sidebar_rating_destinations_are_independent_of_toolbar_and_favourites` (extended), `toolbar_rating_filter_shows_it_is_off_in_ratings` (display).
- **Fixed** (14/19), handoff bug 5, `ab33310c` on `fix/round-three-bugs`: the scan append path added new photos to a rating-filtered view; its "narrowed?" check ignored the rating. Appending new photos now also needs `scan_may_append_new_photos` (`library.rs`: metadata filters empty and toolbar rating `""`/`all`); in-place updates of shown photos keep the old metadata-only gate, because a Folder refresh with no new photos has no final rebuild. Test: `scan_appends_new_photos_only_to_an_unfiltered_view` (the decision; the scan handler in `build()` that calls it is not under test).
- **Fixed** (16), handoff bug 3, `5d83b50c` on `fix/round-three-bugs`: rotating in the viewer refreshed the gallery Properties surface. Rotation moved from `build()` into `rotate_current_photo` (`photo_actions.rs`), which shows the change through `photo_mark_commands::show_changed_photo`, the same front-based surface choice photo marks use (viewer panel while the viewer is in front). Test: `rotating_in_the_viewer_refreshes_the_viewer_properties` (display).
- **Fixed** (16), handoff bug 2, `24297e1b` on `fix/round-three-bugs`: trash did not update the Library counts. The trash work moved from the dialog response into `trash_photos` (`photo_actions.rs`), which refreshes through `photo_mark_commands::update_counts` (Smart Album + Library counts), also after a part-way failure. Test: `trashing_photos_updates_library_counts` (display; a private `XDG_DATA_HOME` Trash under `target/`).

### Backlog (recorded 2026-11-26, after the scan fixes; all four closed 2026-11-26)
Found while fixing and validating 19's two bugs (`fix/scan-admission-pairing`, see 19). Each is its own item: investigate, test first, and get approval before changing behaviour.
1. **RAW+JPEG pairing for long mixed-case stems.** Fixed and merged into `main` 2026-11-26 (fast-forward to `af28191f`, branch `fix/backlog-pairing-case-check-isolation`) (owner: "fix all", 2026-11-26). The live twin lookup tried every letter-case spelling of a stem of up to six letters, otherwise only as written, lower and upper case, so a longer stem in another mixed case (`Summer_Party_01.NEF` / `summer_PARTY_01.jpg`) showed both halves until the end-of-scan rebuild. Fix: one index `idx_photos_path_nocase ON photos(path COLLATE NOCASE)` (`db::SCHEMA`, created on open with `IF NOT EXISTS`; no table change), and `has_raw_jpeg_twin` reads one case-insensitive range `dir/stem.` to `dir/stem/`; SQLite's NOCASE folds exactly the ASCII letters the full list lower-cases, so the live rule and the full list now match. The multi-spelling code and its test are gone. Tests: the long mixed-case rows (both orders) seen red first; the query-plan check now asserts `idx_photos_path_nocase`; `image_format`, `window::scan_view`, `window::photo_list` 39 passed, `db::` 101 passed. Cost: the index is built once per library on the first open (one pass over `photos.path`).
2. **All Photos sorting after Stop.** Fixed on `fix/all-photos-order-after-stop` (approved 2026-11-26). Cause (pre-existing, kept by 19): live appends land at the end of All Photos whatever the sort; the end of indexing or of the job rebuilds in order, but Stop rebuilt only when photos were missing (`view_stale`), never when they were out of order. Fix (`scan_view.rs`): a live append marks the view stale, so Stop rebuilds All Photos once (nothing more if the end of indexing already rebuilt). Found with it: a rebuild left the not-yet-appended queue in place, so if the rebuild landed before the queue drained those photos showed twice; any rebuild now drops the queue (it lists them). Visible effect: on a small import whose end of indexing arrives in the same tick as its only batch, the photos appear through the rebuild instead of being appended first. Tests (seen red first): `stop_after_live_appends_rebuilds_all_photos_in_order`, `a_rebuild_drops_appends_still_queued`; three tests that asserted "no rebuild on Stop after live appends" (`all_photos_keeps_its_live_appends_and_its_refresh`, `unpaired_files_and_both_mode_append_as_before`, the pairing table) now expect one. Real scan: an All Photos import of 106 files with Stop (96 live appends, then one rebuild listing all 121 catalogued; Stop landed just after indexing, so no second rebuild); a 13-file import (one rebuild listing all 28, none twice). Stop during indexing in All Photos is covered by the reducer tests only.
3. ~~**Library refresh does not discover new subfolders.**~~ **Closed 2026-11-26: not a bug.** A Library refresh rescans each imported root (`db::imported_root_paths`) with the full tree walk (`scanner::scan_with_control` → `collect_files_filtered`), which catalogues new subfolders at any depth. The miss seen during the validation was the test's: GTK's location entry completed the typed import path to the folder's only subfolder, so the imported root was `…/shoot` and `solo/` and `other/` were outside it (`folders.imported_root` confirmed it). Guard test added: `a_refresh_catalogues_photos_in_new_subfolders` (a new subfolder of the root and a new nested folder; passes on unchanged code). The validation results are unaffected: that completion only happened where the test folder had a single subfolder, and each check's expected counts matched what was catalogued.
4. **GUI check library isolation.** Fixed and merged into `main` 2026-11-26 (fast-forward to `af28191f`, branch `fix/backlog-pairing-case-check-isolation`) (owner: "fix all", 2026-11-26). `drv.start` copied a harness run's `xdg/` tree, but the copied `config/pic-rs/libraries.json` kept the original database's absolute path, so a "fresh" copy opened and wrote the harness library under `reports/gui-tests/` (seen: that library grew from 15 to 30 photos during the scan-fix validation). Fix: `drv.point_registry_at_copy` rewrites every library path under the original run's `xdg/` to the same file in the copy, right after copying and before a check's own `prepare` (the browse-scope and library-switch checks still write their own registry). Verified with a real launch through `drv.start()` without `prepare`: the running PIC held only the copy's `library.db` (and its `-wal`/`-shm`) open.

### Round four (2026-11-26): what the review found (21 to 29)
Review at `main` @ `61873093`, read only (nothing built or run); report [`architecture-review-2026-11-26-round4.html`](architecture-review-2026-11-26-round4.html). Rounds one to three are all merged or closed. The bugs below are **suspected from reading the code**, not reproduced; confirm each with a test seen red first.

Context: `layout.rs`, `toolbar.rs`, `immersive.rs` and `shortcuts.rs` are `include!`d into the body of `build()` (`build.rs:229, 4669, 4884, 4952`), so `build()` is really about 9,000 lines in one scope (59 `*_slot` cells, about 121 `Rc<Cell/RefCell>` cells). Converting the `include!`s into modules on its own is rejected: code moves, nothing deepens.

- **24 · Metadata panel presentation** (recommended first: smallest, same shape as 3). `root` visibility has four writers: `sync_view` (`metadata_panel.rs:688-733`), the Immersive toggle with its own `metadata_was_visible` snapshot (`immersive.rs:538-616`), an Immersive `connect_visible_notify` guard that forces it hidden (`:665-672`), and `set_lightbox_open`. `build.rs:4913` installs a `main_stack.add_tick_callback` that always returns `Continue`, only to poll page and filter for `set_navigation_view`. Immersive Mode also sets the Properties split's pin and collapse by hand (`immersive.rs:559-567, 593-594`). Deepening: a pure `panel_shown(workspace, toggled, lightbox_open, immersive)` plus `MetadataPanel::set_immersive` (like `PropertiesWidgets::set_immersive`), with the filter pushed instead of polled; add an owner rule. Suspected bug: panel open in All Photos → enter Immersive → Albums home → leave Immersive: the panel shows with its toggle off (the snapshot restores `set_visible(true)`, `immersive.rs:608`). Suspected cost: the tick keeps the frame clock running for the whole session; measure idle wakeups with `PICASA_TRACE` on the live app.
- **21 · Workspace session.** `collage_add_mode`/`collage_editing` (`build.rs:303, 307`) have 9 writers across two files; `edit_space_slot`/`edit_escape_slot` are cleared in 6 places. The return route on closing the editor is decided twice: the editor's close (`build.rs:3419-3446`, 4 routes: outside photo → viewer, collage, Library, photos + `restore_view`) and the InfoBar Edit toggle (`layout.rs:2431-2450`, 2 routes, no viewer, no `restore_view`); the back label is a third copy (`build.rs:3499-3503`). The collage draft save and teardown is written 3 times (`build.rs:3271-3289`, `layout.rs:2329-2349`, `~2470`). Deepening: pure `WorkspaceSession` (origin; `close() -> ReturnRoute`, `leave_page() -> Teardown`), GTK adapter does the switches. Suspected bug: Edit toggle while editing an outside-library photo goes to the gallery instead of the viewer and drops a Save Copy result.
- **22 · Tone stage.** Tone maths is written in Rust (`render.rs:370-470, 588, 904`) and GLSL (`live_gpu.rs:1802-1886`); clarity, grain, Auto Contrast and the special filters likewise. About 30 constants match today, by hand only. The tone field list is listed 7 times (`model.rs:1106` `<0.0001`, `render.rs:292` `== 0.0`, `GpuTone::is_neutral`, `set_recipe`, `gpu_base_recipe`, `gpu_tone_supported`, `cpu_fallback_reason`). The 8 GL parity tests are `#[ignore]`, and `editor-quality.yml` runs only on pull requests or pushes to `feature/editor-tone-clarity-grain`, so they never run under the push-to-main workflow (owner decision needed: how should they run, without starting workflows?). Suspected 1-LSB risk: GPU Auto Colour `neutral` uses `dot()` (`live_gpu.rs:1813`), the histogram copy uses `luma()`; GPU grain scales by `min(uPhysicalScale,1)`, the CPU doesn't. Deepening: a `tone` module with `ToneParams`, `is_neutral`, `tone_pixel`, and the GLSL constant prelude generated from the same Rust `const`s.
- **23 · Keyboard dispatch.** Two capture-phase key controllers (`shortcuts.rs:1-157`, `build.rs:4717-4867`) with different "typing" rules and modifier masks; viewer arrows check no modifiers (Alt+Left changes photo); Escape is a 7-branch chain. Deepening: pure `key_command(key, mods, KeyContext) -> KeyCommand`.
- **25 · Lightbox front request.** The invalidation ritual (generation, decode cancel, zoom lease, prefetch, retained decode, native texture) is hand-written at 8 sites in `lightbox/impl.rs` (`:288, 1021, 1846, 2420, 2530, 2574, 2623, 2797`) with different subsets. Deepening: `invalidate(Reason) -> Invalidation` beside `ViewerRequestLease`.
- **26 · Editor opening phase.** `preview_ready`/`first_frame_shown`/`placeholder_active` (`editor.rs:739-744`) exposed raw and combined differently at `build.rs:3383` and `:3551`. Deepening: pure `OpeningPhase` with `ready_for(Handoff)`.
- **27 · Export/Print targets.** Target choice written 3 times with different outside-library rules (`build.rs:4548-4653`, `photo_actions.rs:950-958`); `ExportJob::from_record(path, rotation, …)` 4 times. Suspected: Export does nothing when the anchor is not in the gallery model.
- **28 · Look choice and layer selection.** Exclusive look rule written 4 times (`controls.rs:74-89`, `editor.rs:2081, 2138, 2196`); overlay/text/drawing selection lives outside `EditSession`, undo and Reset don't revalidate it.
- **29 · Render from a cached preview.** RAW aspect fix → rotation → `apply_recipe` repeated in 6 callers; the lightbox worker and `render_for_export` repeat `apply_recipe`'s stage order inline. Copies agree today.

### 48 · Settings 2.0 and the Library Manager (merged, `4ea0e0c3`, issue #284)

The owner approved the audit and the five-stage plan on 2026-12-07 and asked for decisions to be made without a grilling round. The mockup (`errors/settings-284/mockup.png`) was not on disk when the work started; the UI follows the owner's written requirements (three panels, compact toolbar, sortable table, collapsible inspector) until it is.

Audit (at `main` @ `f54b5584`): `SettingsWindow` (`src/settings.rs`) is an 860×620 `adw::Window` with a `GtkStackSidebar` over ten pages, all built on first open and reused; `reset()` drops them after a library switch. The Libraries page (`src/settings/database.rs`) is one scrolled column: details of the open library, four action buttons, a "Known libraries" list with Open buttons, thumbnail cache, overlays and Clear actions. The registry (`db/libraries.rs`, `libraries.json`) has no marks; "Clean Old DBs" was the only way to unregister. The Stats page counts availability on the GTK thread in 100 ms pages.

Decisions:
1. **Modules.** Pure decisions in `settings::library_manager` (rows, status, search, scopes, sort, the commands the selection allows, the switcher order); catalogue facts in `db::library_stats` (read-only SQL counts, file-signature cache, one worker); registry writes in `db::libraries` (`mark_library`, `remove_library_from_registry`); GTK in `settings/library_manager_widgets.rs`.
2. **Open vs selected.** The *open* library is the one PIC browses (status "Open", accent pill, bold name); the *selected* row is what the toolbar and inspector act on. Remove Library and Archive are refused for the open row; Open is refused for it, for offline, missing and unreadable rows.
3. **Remove Library, never Delete.** Removing only drops the registry entry; the database and the photos stay on disk and Open Existing adds it back (`removing_a_library_keeps_its_file_and_refuses_the_open_one`).
4. **Status.** One `stat` per library on the worker: file there = Available (or Open); folder missing = Offline (unmounted drive or share); folder there, file gone = Missing; file there but SQL fails = Unreadable.
5. **Stats without load spikes.** One worker thread opens one database at a time, read-only, never migrating; the selected row is probed first. Results are cached in `~/.cache/pic-rs/library-stats.json` by the database and WAL size and mtime (an empty WAL, left by any reader, counts as none), so an unchanged library is never reopened. No folder walks: file types come from `photo_metadata.file_type`, else the stored path's extension.
6. **Marks.** `favorite` and `archived` are optional registry fields written only when set, so an unmarked registry stays byte-equal and older PIC versions read the file (they drop the marks when they save it). Favourites are listed first in the toolbar switcher; archived libraries leave the switcher and the default table view (the Archived view lists them).
7. **Settings preserved.** Every existing page, control and callback is kept; the page builders are reused inside the new shell.

Stages:
1. Library logic (registry marks, status, stats, cache, loader, pure table decisions; switcher order). Tests: `db::library_tests`, `db::library_stats::tests`, `settings::library_manager::tests`.
2. Settings shell: larger resizable window, permanent sidebar with icons and groups.
3. Library Manager page: toolbar, table, context menu, shortcuts, inspector.
4. Restyle the other pages; theme CSS through the existing theme variables.
5. Verification: `cargo check`, targeted tests, Xvfb screenshots at 1366×768, 1920×1080 and 2560×1440 in light, dark and custom themes.

Progress (2026-12-07):
- Stage 1 committed `25585452`. Stages 2–3 plus Settings search committed `7a9cd8c0`; theme and size fixes in the verification commit.
- 8. **Settings search** (owner request mid-stage): a search button at the top left of the sidebar (Ctrl+F when the Library Manager does not hold focus). The index is built on the first search from every page's labels plus page titles and fixed Libraries keywords (the live table and Stats are data, not settings). Query words match from a word's start ("raw" finds RAW, not Draw); page names rank first. Choosing a result (or Enter for the first) opens the page, scrolls to the row and highlights it for 1.8 s. Pure part: `shell::search`, tests in `settings::shell::tests`.
- 9. **Table colours** use `card_bg_color` / `card_fg_color`, not the view pair: Christmas Cranberry keeps `view_bg_color` for its cream photo surface with light text, which made the table unreadable.
- 10. **Narrow windows**: at ≤ 1060 sp the toolbar shows icons and the Description column hides (the inspector shows it), so Status stays visible at 1366×768; at ≤ 860 sp the inspector floats.
- 11. **Context menu** is built once with the page. A popover built at right-click time on X11 never grew to show its last section ("Remove Library…"). Favourite and Archived are check items bound to stateful actions.
- Checked in the real app (private Xvfb, seeded copy of real libraries plus an offline and a missing entry): select, sort, search, scope filter, right-click menu, favourite, archive, Remove Library (database file kept, registry entry gone), double-click Open (switches library), Rename, Delete key, Ctrl+F, F2 (xdotool's `key F2` adds Alt on that keymap; a plain F2 triggers Rename), Settings search; PIC-Default, PIC-Dark, Terminal, Christmas Cranberry; 1366×768, 1920×1080, 2560×1440.
- Tests: `settings::shell` (6), `settings::library_manager`, `db::library_stats` (20 together) pass; `interface_clear_saved_views_invokes_only_the_reset_callback` passes. Pre-existing, not caused here: `album_appearance_controls_persist_and_notify` expects theme buttons on the Interface page (they live on Themes; the branch does not touch `interface_page`); `scripts/check-presentation-owners.sh` reports 8 hits in `window/open_files.rs` and `window/build.rs`, files this branch does not change.
- 12. **Stats > Update off the UI thread** (owner request): one worker, `count_library_availability`, counts reachable originals a page at a time, reports progress over a channel and saves the totals; Settings polls only while it runs, and the post-import refresh uses the same worker. Before, Update checked 256 files per 100 ms on the GTK thread, which could stall on network or removable storage. Tests: `availability_count_reports_each_page_and_saves_the_totals`, `availability_count_reports_a_missing_library_as_failed`.
- Mockup: `errors/settings-284/mockup.png` was still not on disk at the end, so no side-by-side comparison was possible.
- 13. **Declutter pass** (owner brief, 2026-12-07: structure approved, Library Manager too busy; progressive disclosure, no redesign). Inspector: icon, name and status; the description edited in place (pencil; Rename/F2 edits the name in place, Enter or leaving saves, Escape cancels, the library is captured when editing begins); Photos, Folders and Albums as plain numbers; photo storage, date range and last backup; one segmented file-type bar (`segment_spans`, `share_text`) with a legend; Favourites, Edited, In Trash, database size and path, the shared thumbnail cache and Library Maintenance in a collapsed **Advanced Properties** expander. The inspector's Open, Back Up, Remove, Show in Files and Copy Path buttons are gone (they are in the toolbar, overflow and row menus). Inspector width 300–340 px. Toolbar: New Library (drop-down: Add Existing, Restore), Open, Rename, overflow (Favourite, Archived · Back Up, Show in Files, Copy Path · Show Database Files, Maintenance · Remove, Remove Others); scope filter, search and inspector toggle stay. Table: Available and Checking are plain dim text, pills only for Open, Offline, Missing and Unreadable; empty stars show on row hover, selection or keyboard focus; column headings at 82 % text strength (Adwaita dims the header's inner box). Screenshots (before/after, light and dark, 1500×900 and 1100×700) in `reports/settings-284-declutter/`.
- 14. **Visual design pass** (owner, 2026-12-07: the declutter read as flat and generic). Three directions were mocked up for approval (A Catalogue / Finder, B Workspace / Linear, C Focus / list and detail); the owner approved **B with A's strongest parts**. Page heading and subtitle; an aggregate strip (Libraries, Photos, Folders, Need Attention, from the pure `library_manager::totals`); the labelled accent **New Library** split button; All / Favourites / Archived tabs with counts (a radio group of toggle buttons, replacing the drop-down); compact sortable table (34 px rows) with alternate shading set per cell from the item position (a recycled row widget does not keep its parity); selection is an accent tint plus a 3 px accent bar, distinct from the **open** library (bold name, accent dot and "Open"); status is dim text when all is well and a dot plus colour for Open, Offline, Missing and Unreadable (no pills); Description is optional (**Description Column** check in the overflow menu, session only) and steps aside at ≤ 1060 sp; the inspector is a centred Get Info header with thin rules between sections, Advanced Properties collapsed. The footer shows only messages. Checked in Xvfb: PIC Default, Neutral Grey (dark), Christmas Cranberry; 7 and 31 libraries; 1500×900 and 1100×720. Screenshots in `reports/settings-284-design-b/`.
- 15. **Release polish** (2026-12-07). Persisted in the open library's settings table: Description Column, table sort (`library-manager-sort`, e.g. "photos descending"), inspector visibility, Settings window size (`settings-window-width/height`, saved on hide and unrealize, never below 760×520). Saved values record only user choices: the ≤1060 sp breakpoint hides Description and the ≤860 sp breakpoint closes the inspector (split pinned) on top of them, and both come back on widening. **Bug fixed:** the row context menu was parented to a GtkStack, whose dispose spins forever on a non-page child; it now hangs off a plain box. A status-label handler held the footer strongly (cycle); now weak. Display test `view_preferences_persist_and_responsive_hiding_never_overwrites_them` covers persistence, responsive hiding and that the page's manager is freed. Inline-edit Escape is a local ShortcutController (the owner guard's window-keys rule); the size keys were renamed off the window session-key pattern; guard back to main's 8 hits. `PIC_SETTINGS_TRACE` added. Measured (debug build, Xvfb, cairo): cold open 66 ms build, 108 ms to present, 157 ms first frame; warm 6 ms present, 53–62 ms first frame; stats probes all on `pic-library-stats`, 0.7–31 ms per read, cache hits ~0 ms. Pre-existing on `main` (600cb077) too: `album_appearance_controls_persist_and_notify` fails at the same assertion; guard 8 hits. Screenshots: `reports/settings-284-release/`.
- 16. **Minor follow-ups (open, not release blockers):**
  - **Memory stability.** RSS went 663 → 744 MB over 6 Settings opens and 10 Libraries visits (debug build, Xvfb). Not yet shown to plateau; part may be image caches warming. Next: a longer open/close loop to see whether it levels off, and whether closed Settings pages release their memory in the real app as they do in the display test.
  - **Application-wide UI preference persistence.** Library Manager and Settings window preferences live in the open library's settings table, so they change when the library changes. Decided (owner, 2026-12-22): they stay separate per library, like the main window's own size and layout.
- 17. **Layout redesign** (2026-12-07). The open library is a compact Current Library card (name, description, one line of facts, Properties, ⋯ menu); the other libraries are a sortable list below it with a filter drop-down (All Libraries, Favourites, Archived) instead of tabs, a labelled Open Library button, a list ⋯ menu and a ⋯ per row (the right-click menu). Status reads a muted "Available" for working libraries; dots and colour mark only Missing, Offline and Unreadable. The metrics strip and the permanent inspector are gone: the inspector's content is the on-demand Library Properties dialog (Alt+Return, Properties, Rename). The inspector visibility preference no longer applies; Description column and sort still persist. One type scale (title, heading, body, caption, caption heading). Checked at 760×520, 1080p and 2560×1440; screenshots in `reports/settings-284-redesign/`.
- 18. **Typography system** (2026-12-07). One rule in `settings.css` (+8, above every theme layer): `.settings-window` and all descendants, dialogs and popovers included, use the inherited family at 14px weight 400; `.settings-page-title` (and alert headings) 20px/600; `.settings-section-title`, the header bar title and table headers 600 in the primary colour. Root cause of the earlier drift: Settings used libadwaita's generic `heading`/`caption`/`title-N` classes, which carry their own sizes and weights and which themes restyle app-wide (gold headings in Cranberry), plus compounding em sizes and per-component font rules. Those classes and every local font-size/weight/opacity rule are gone; secondary text is `dim-label` only (archived rows, working statuses); accent stays on interactive states and primary actions. Labels in sentence case (view names such as Home and All Photos keep their capitals); spacing snapped to 4/8/12/16/24. Escape closes Settings.

### 45 · RAW development engine (merged 2026-12-07)
Owner's brief: close 44's manual checks, then define the permanent RAW development architecture before any code: module ownership and interfaces; scene-linear float working image; camera profiles and colour spaces; sensor and highlight-reconstruction order; WB, exposure and highlight recovery; cache ownership, invalidation and cancellation; recipe compatibility and rendering versions; 47's CPU/GPU integration. Reuse proven parts, delete superseded ones, one controlled 8-bit boundary, no early clipping or quantisation, supported sensor formats only (HE/HE★ separate), baselines before the engine changes.

Proposal: [`raw-development-45.md`](raw-development-45.md). In short:
- New `develop` module. Sensor stages (decode, normalise, raw-domain highlight reconstruction, demosaic, crop; CPU, cached as f32 camera RGB) and pure per-pixel stages (profile, WB, exposure, recovery, look, output transform; GPU-ready for 47).
- `develop::adapter` is the only 8-bit boundary.
- Recipe key `rawproc`: a stored recipe without it renders as today, bit for bit (`Legacy1`, which keeps the embedded preview for non-Nikon RAW). `Scene2` is the new develop in linear Rec.2020, with user WB in Kelvin and scene-linear exposure.
- Renderer modes 0/1 and `nef_scene.rs` are removed.
- Stages 45.0 (baselines) to 45.8 (validation); acceptance criteria A1-A13.
- Owner questions Q1-Q4, each with a recommended answer; 45.0-45.4 do not depend on them.

Facts found for it (2026-12-05):
- rawler's `apply_scaling` clamps negatives to 0 and does not clip above 1.0.
- `nef_scene`'s automatic exposure depends on the size being developed (a preview/export parity issue, fixed only in Scene2).
- Non-Nikon RAW is never sensor-developed when its embedded preview reads.
- Recipe exposure/WB act on 8-bit sRGB values.
- On disk: about 40 full-frame Z 5 Lossless NEFs (6040×4032) and 13 Z 5 II HE★; no non-Nikon RAW and no D800, so public fixtures are needed (Q4).

**Approved (owner, 2026-12-05):** candidate 45 and Q1-Q4 as recommended. Extra requirements:
- Legacy1 kept for old edits; migration to Scene2 is explicit and undoable.
- Camera profiles extensible beyond dual-illuminant matrices.
- Verify the camera-space WB and colour transform order.
- Sensor highlight reconstruction kept separate from scene-linear highlight adjustment.
- RAW adjustments never applied twice by the existing editor.
- Explicit memory budgets: full-resolution float buffers, intermediates, Compare, caching, prefetch.
- No demosaic on a slider move.
- Bayer and X-Trans both supported; no Bayer assumption.
- Licensed public fixtures with recorded sources.
- UI, fast embedded-JPEG browsing and JPEG editing preserved.
- Adapter removed in 47.
- No experimental renderers, duplicate pipelines or permanent workarounds.
- Stop at a failed gate.
- 45.0 kept practical: 1-2 files per maker or sensor type, parallel downloads with timeouts, fixtures stored persistently outside the repo.

**45.0 Baselines (2026-12-05).**
- *Fixtures* (`~/.local/share/pic-raw-fixtures/`, outside the repository; `SOURCES.md` there lists URL, CC0 licence and sha256; `fetch.py` downloads in parallel with connect and total timeouts and reuses verified files). Source: raw.pixls.us, CC0 1.0. Files: Canon EOS 6D CR2, Canon EOS RP CR3, Sony ILCE-7M3 ARW (14-bit compressed), Fujifilm X-T3 RAF (X-Trans), Ricoh GR III DNG, Panasonic DC-G9 RW2. All six downloaded and verified; none skipped.
- *Golden gate A1* (`src/edit/raw_golden_tests.rs`, ignored; `PIC_RAW_GOLDEN=<dir>`, `PIC_RAW_GOLDEN_RECORD=1` records). For each input it hashes (blake3, with size and provenance) viewer Fit, native/editor base, and export at full size and 1600 px, each without a recipe and with a sample recipe: 6 surfaces.
  - Inputs: Z 5 Lossless full frame DSC_1255 (ISO 1100) and DSC_1284 (most clipped highlights in the set, 0.34 %); Z 5 DX crop; Z 5 II HE★ DSC_0034; and five of the fixtures (Canon CR2 and CR3, Sony, Fujifilm, Ricoh DNG).
  - 54 hashes, 13 s. A second run matched exactly.
- *What today's outputs show:*
  - non-Nikon RAWs render their embedded preview on every surface, including export: Canon 6D at 160×120, Sony A7 III at 1616×1080, Fujifilm X-T3 at 4416×2944, Canon RP and Ricoh at full size;
  - Z 5 HE★ exports are the camera JPEG (44);
  - Nikon Lossless full-size exports are 4016×6016 from the sensor.

  Legacy1 must keep all of this byte for byte. The owner's library has only Nikon RAWs, so only Nikon edits are affected in practice.
- *Live app* (`cargo run` debug, Xvfb/cairo, DSC_1255 full frame, one run):
  - Fit: camera JPEG 20 ms; RSS 216 MB.
  - 1:1: `nef_scene_v2` 644 ms (unpack 147 ms, PPG demosaic 265 ms); peak RSS 792 MB.
  - Editor: base 4016×6016 (native) from the source cache; peak RSS 1022 MB.
  - Exposure drag, CPU fallback because "auto_needs_native_view": tone about 85 ms and job about 106 ms per frame at 24 MP.

  These are the reference numbers for A3/A5/A9. A5 is restated in the design (the editor works at native size).
- *Not done in 45.0 (deliberately):* darktable-cli/rawtherapee-cli reference renders (diagnostic only; run in 45.4 against Scene2); repeated benchmarks.

**45.1 Engine skeleton and adapter (2026-12-05).** Zero pixel change, done by structure only.
- New module `develop` (`src/develop.rs` + `develop/`). `thumbnail/nef_scene.rs` moved (git rename) to `develop/legacy.rs` as **Legacy1**, its arithmetic untouched: `render_pixel`/`encode_srgb` now return the encoded f32, and the tone runs in place on the linear buffer (no second full float frame).
- `develop/adapter.rs` is the only quantisation (`to_u16` = the former `(v*65535).round().clamp()`, then the image crate's 16→8-bit conversion that the viewer and export did before). `develop/frame.rs` holds `DisplayImage`.
- Interface: `develop_rgba8(raw, DevelopSize::{Full, Half})`, `half_size_long_edge`. `viewer.rs` calls it for the 1:1/Edit/Export develop and the half-size export, so the viewer's NEF cache now holds RGBA8 (97 MB instead of 145 MB for 24 MP).
- *Why it is byte-safe:* the viewer converted the Rgb16 output with `to_rgba8` at full size before any resize, and the half-size export with `into_rgba8`.
- *Also done:* the fixture manifest, `fetch.py` and gate A1's inputs and hashes moved into the repository (`scripts/raw-fixtures/`, keyed by file name; hash values copied unchanged; no photo committed) so both development computers can run the gate. `nef-quality-harness.yml` path filter and test name follow the move (edited only, not run).
- *Checks:*
  - gate A1: all 54 outputs byte-identical;
  - the 11 moved Legacy1 tests (incl. the real-file crop test on DSC_1255) and `only_the_adapter_quantises` pass;
  - `cargo check --locked` and `--tests`: no new warnings;
  - the uncached half-size export takes the same time (489/554 ms vs 497/532 ms).
- *Housekeeping:* running `rustfmt` on `develop.rs` reformatted the moved file too; that was reverted, so its diff is only the type change (39+/43-).

**45.2 Camera profile (2026-12-05).**
- New `develop/profile.rs`. `CameraProfile` holds *every* calibration the file carries (illuminant + XYZ→camera matrix + a DNG forward-matrix slot, empty until rawler exposes ForwardMatrix), so profiles are not tied to two illuminants or to Nikon. `ProfileId` (blake3 of the sorted calibrations) is for 45.3's cache key.
- Legacy1's matrix code moved there verbatim (`matrix_from_flat`, `illuminant_a_fraction`, `sensor_to_scene_matrix`, multiply/invert). The as-shot A/D65 blend is now `legacy1_xyz_to_camera`, returned to Legacy1 instead of written into the decoded file's D65 slot. The engine therefore takes `&RawImage`, not `&mut`.
- *Colour order checked:*
  - Legacy1 (unchanged) applies WB in camera space, then a matrix normalised to a D65 neutral (dcraw-style; the A/D65 blend is its only illuminant handling).
  - Scene2 (`scene2_camera_to_working`, used from 45.4): WB in camera space first (the camera neutral becomes 1,1,1); the scene white is found by iterating white ↔ calibration interpolated in mireds between the bracketing illuminants (any number of calibrations; nearest one outside the range); then Bradford adaptation from that white to D65; then linear Rec.2020. Matrices are computed in f64 and applied in f32.
- *Tests (unit, synthetic matrices):*
  - `a_camera_neutral_becomes_working_white_under_any_calibrated_light`: lights A, 4000 K, D50, D65, 7500 K, with two and three calibrations; white within 2e-4.
  - `white_balance_happens_in_camera_space_before_the_matrix`: three colours round-trip camera → Rec.2020 within 2e-4, and balancing after the matrix gives a measurably different result.
  - `profile_id_follows_the_calibration_data`.
  - `neutral_comes_from_the_decoders_white_balance`.
  - The moved `calibration_weights_reach_measured_illuminant_endpoints`.
- *Checks:*
  - gate A1: 54/54 byte-identical;
  - Legacy1 tests and the real-file crop test pass;
  - the guard test now also covers `profile.rs`; it caught an illuminant-code `as u16`, replaced by `u16::from`, so the guard stays strict;
  - `cargo check --locked` and `--tests`: no warnings.
- The Scene2 items are marked allowed-unused until their 45.3/45.4 callers exist.

**45.3 Sensor stages, cache, cancellation (2026-12-05).**
- `develop/sensor.rs`: `develop_camera` normalises (rawler `apply_scaling`, white = 1.0), reconstructs clipped photosites, demosaics and crops, giving demosaiced camera RGB (not white-balanced, values may exceed 1.0) plus the as-shot neutral and the `CameraProfile`.
  - Layouts are checked, not assumed (*45.8: half size moved to the pixel stages, see there*): RGB Bayer (PPG; 2×2 superpixel at half size) and X-Trans (rawler's X-Trans demosaic; half size averages 2×2). Anything else is an error, never rawler's `todo!()` panic.
  - It takes the decoded RAW by value, so the photosites are not copied.
- `develop/highlights.rs`: sensor highlight reconstruction in the CFA domain, separate from the user's Highlights slider (45.4, scene-linear).
  - A clipped photosite (≥ 0.98 of white) is estimated from the unclipped other colours in a 5×5 window, times each colour's ratio measured along the clip border.
  - Comparisons use the profile's *reference D65* white balance, so a user WB change never reruns it.
  - Unclipped photosites are bit-unchanged; a rebuilt one is never darker; a fully clipped area becomes neutral with headroom above 1.0. Any CFA layout works through `color_at`.
  - It runs on the active area only. The first version also "rebuilt" 218,624 Panasonic margin photosites; it now rebuilds none there (Canon 6D: 18 fewer).
- `develop/cache.rs`: the developed-frame cache.
  - Key: path, mtime, file length, decoder version (`rawler-0.8.0+pic1`), sensor-stage version, `DevelopSize`, and `Option<ProfileId>` (`None` = the file's own calibration, already covered by the fingerprint; `Some` is for a future chosen profile, a refinement of the design's "+ ProfileId").
  - 384 MiB LRU byte budget; a frame larger than the budget is returned but not kept; failed or cancelled develops are never inserted.
  - Entry point: `develop::camera_image(path, size, cancelled)`.
- Callers: none yet in the app (Legacy1 still renders); the pixel stages (45.4) use this.
- *Tests:*
  - synthetic Bayer + X-Trans: unclipped unchanged; neutral fully clipped area; red/green continues within 2% where a plain clip is ≥ 3× worse; margins untouched;
  - cache: budget/LRU; every key component misses (A11); failed/cancelled not cached (A10);
  - real files (ignored, `PIC_RAW_FIXTURES`): all 8 fixtures develop at full and half size (Nikon, Canon CR2/CR3, Sony, Fujifilm X-Trans, DNG, Panasonic);
  - cancellation at each of the first four stage checks ends as `Cancelled`, never falling back (A10);
  - a second request is the same `Arc` without running the sensor stages (no demosaic on reuse).
- *Measurements (debug build, test process):*
  - Z 5 full develop 540 ms, half 385 ms; X-T3 full 680 ms (half 690 ms, as it demosaics at full size first);
  - peak RSS of a full Z 5 develop 690 MB, within A9's limit of 792 + 292 MB.
  - Reconstructed photosites: DSC_1255 76, DSC_1284 91, Canon 6D 34,983, Sony 119,523, Canon RP 4,758.
- *Checks:* gate A1 54/54 byte-identical; 43 targeted tests pass; `cargo check --locked` and `--tests` give no warnings.

**45.8 Validation, owner's checklist (2026-12-06): validated with open risks; waiting for the owner before 46/47.** Debug build throughout (owner: use `cargo run`, no release build); software GL, so LiveGPU ran its CPU fallback and texture memory counts as process RSS.
- *Develop cache bound:* one process-wide LRU (`develop/cache.rs`), not per image or per viewer. Budget 384 MiB, **except the newest frame is always kept** (fixed here: a D800 frame, 418 MiB, or a 45 MP frame, 523 MiB, was never kept, so every slider settle on those photos re-ran the sensor stages and drags had no draft; the owner has 347 such photos). Half and Full share one frame per photo. Worst case resident: one 45 MP frame, 523 MiB. Tests: `a_36_and_45_megapixel_frame_is_kept_for_edits_and_drafts` (red first, CC0 D800/D850 fixtures added to `fixtures.json`), cache unit test updated to the new rule.
- *Live memory (RSS, 8 fixtures incl. D800/D850):* idle grid 278 MiB; Fit 314; 1:1 24 MP 859; rapid next/previous 855–866 (navigation returns to Fit, camera JPEG); rapid 1:1 toggling peak 1519, settled 1133; Compare (D800 + D850) Fit 1038, one pane 1:1 1453 (peak 1932), both panes 1:1 1779 (peak 2416); Compare closed 1743. `malloc_trim` returned only 118 MiB, so retention is live objects: the develop cache's newest frame (523 MiB) plus the lightbox's native RGBA frames for both panes (311 MiB) and smaller caches. Eviction frees memory (RSS plateaued while frames were replaced). Nothing is released when the viewer closes; that is the existing convention of every viewer cache (the Legacy1 NEF cache keeps ≤ 192 MiB), but Scene2's retained maximum is larger.
- *Existing RAW edits unchanged:* A1 byte-identical after every 45.8 change; live, an old edit (Exposure +0.30, Legacy1) opens unchanged.
- *Migration reversible:* live, "Use current RAW processing" → Undo matches the original frame pixel for pixel (max channel difference 0), Redo matches the migrated frame pixel for pixel; the button hides when migrated and returns on Undo; only the migration itself developed (1.03 s), Undo/Redo were base-cache hits. Test `use_current_raw_processing_is_offered_once_and_undoable` now covers Redo and the stored string.
- *No sensor reprocessing while adjusting:* live 24 MP drag: drafts 17–18 ms, frames 40–43 ms end to end, no `develop_sensor`; now also true for 36–45 MP (cache fix above).
- *Draft → release jump:* test `the_drag_draft_matches_the_released_frame` (+0.7 EV, +0.3 warmth), over 16×16 px regions: mean / p99 ΔE00 DSC_1284 0.76 / 2.25, D800 0.15 / 1.62, Sony 0.56 / 2.56, Fuji 0.08 / 0.93 (limits 1 / 3). Per draft block the tail is larger (Sony p99 5.6, DSC_1284 4.1): shadow noise and clipped edges, the draft's lower resolution sharpening on release. A tone-after-sampling draft was tried and rejected (worse: mean up to 3.2, and 4× slower).
- *JPEG editing regression, found and fixed:* since 45.7 a JPEG's recipe carries Scene2, so `scene2_settings()` was `Some` for JPEGs and the preview caches keyed on Exposure/Warmth/Tint/Highlights: every such change re-decoded the JPEG. `scene2_settings(is_raw)`, `EditSession::{for_photo, raw_stage}`; test `only_a_raw_photo_has_a_raw_stage`. Live 24 MP JPEG drag: base cache hit every frame, 70–79 ms jobs, no RAW stage.
- *Gallery and viewer:* GUI harness (editing suite, debug binary) 23 PASS / 1 FAIL: gallery load, folders, filters, import, scrolling, drag selection, lightbox open, next photo, zoom, 1:1, panning, Escape all PASS. The FAIL is the harness's fixed Exposure click (window 570,199) landing below the Exposure track (~30 px); the only layout change on this branch is the RAW row, hidden on JPEGs. Whether it fails on `main` too is not established: the A/B build of `main` in a worktree was blocked by the permission policy.
- *Small exports (debug), DSC_1255 at 1600 px, decode stage:* Scene2 cold 848 ms (sensor 447 + supersampled pixels 232), warm 279–293 ms; Legacy1 half 473 ms. A cold Scene2 small export costs ~1.8× Legacy1, the price of the A8 fix (pixel stages at full resolution). Release numbers not measured.
- *Open risks:* (1) retained memory after closing the viewer (up to ~523 MiB develop frame plus viewer textures); option: release the develop frame when the viewer and editor close, at the cost of a re-develop on reopening; (2) batch export of many RAWs ~1.8× slower per photo in debug; options: compact half-float frames (6 B/px, halves memory, candidate for 47) or a cheaper supersampling; (3) release-build timings unmeasured; (4) harness Exposure case unexplained until an A/B against `main`.

**Candidate 47 (started 2026-12-06; owner: do 47 before 46; priority = RAW editor speed, owner tests as soon as the GPU path works).** Order: Step 1 GPU RAW stages → Step 2 float pipeline + delete `develop::adapter` → editor callback cleanup (weak captures, own ticket) → batch export (deferred).
- *Step 1 complete; stable checkpoint after owner hardware test:* RAW stages are per pixel (`pixel::PixelParams::render_pixel` = 3×3 matrix then `look::render`), so they move to one GLSL pass. Seam: `live_gpu.rs` render, the `source` upload branch (~line 917). For a RAW source, `objects.texture` becomes an RGBA16F render target filled by the RAW pass (then `GenerateMipmap`) instead of an RGBA8 upload; every later stage is unchanged.
  - `develop`: expose the cached full-size `CameraImage` for the GPU (`Arc`, kept while the editor is open) and `scene2 uniforms(frame, settings)` = folded matrix (`PixelParams::new`: WB, profile, anchor × exposure) + recovery. Generate the look GLSL from `look.rs` constants (one source of truth).
  - `LiveGpuCanvas`: `GpuState.raw` = camera frame (upload once per photo as RGB16F from f32, data revision) + uniforms (bump `source_revision`/`stats_revision` on change, no re-upload). Orientation: EXIF (`thumbnail::exif_orientation`) ∘ library rotation as a texcoord transform in the RAW pass; `state.source` carries the oriented dimensions. `has_source_for` serves any RAW settings when a RAW frame is attached; `set_recipe` updates uniforms and keeps `display_stage()` for the rest (`RawStageKey`, ~line 411/1257/1474).
  - Editor (`editor.rs` ~1522 `gpu_base_requested`, ~1675 `set_source`/`set_raw_stage`, ~1853 `has_source_for`): Scene2 RAW + GPU → attach the camera frame once (background develop), RAW slider changes update uniforms only (no worker job, no draft). CPU worker stays as the fallback (GPU failure, software GL auto-decision).
  - Gates: CPU `render_pixel` vs GPU readback parity on synthetic camera values (ΔE00 mean < 0.5, p99 < 1.5; GPU is unquantised); A1 untouched (Legacy1 and JPEG paths unchanged); slider frame p95 < 16.7 ms on the owner's RX 9070 XT (owner's live test); memory flat (VRAM: 45 MP RGB16F ≈ 272 MB + RGBA16F target ≈ 363 MB, freed on unrealize).
  - Local verification: the Scene2 pass on Mesa llvmpipe matched CPU on an EXIF-rotated synthetic frame (two slider settings, mean ΔE00 0.043 / 0.026, p99 0.583 / 0.620). One camera upload across both frames. Unrealize deleted the camera and target textures, FBO and shader program. The A1 golden baseline, software-GL fallback selection, CPU RAW preview/export check and locked all-targets compile passed. The owner tested RAW editing on the RX 9070 XT and reported snappy, responsive interaction. No hardware frame-time percentile was measured.
- *Step 2 complete locally:* Scene2 develops to sRGB-encoded `Rgba32FImage`; the float frame stays float through CPU geometry, filters, manual tone, overlays, export and viewer rendering, then converts once at the output boundary. LiveGPU uses RGBA16F for RAW-developed and float-source frames, retaining byte-quantised behavior for legacy JPEG and Legacy1 sources. The 8-bit `develop::adapter` module was removed; Legacy1 retains its historical 16→8-bit output.
  - Verification: `cargo check --locked --all-targets`; sub-byte float gradient through filter, exposure, smoothing and sharpening; Mesa GL RAW/CPU parity; existing RAW A1 golden baseline. All passed. Existing edits remain in the shared recipe path. Step 3 and Stage 46 remain unstarted.
- *Review corrections (2026-12-06, after a two-axis review of 64c4a1b1/e6435c06):*
  - `preview.rs` CRLF restored, formatting-only hunks reverted (rustfmt output of every touched file identical before and after).
  - `copy_preview_image` (parallel base copy, ~50 ms per 24 MP editor open) restored for byte and float frames.
  - One look source: `look.rs` writes the Scene2 look once inside `shared_with_glsl!` (a Rust subset that reads as GLSL); `raw_fragment_shader` translates the same text. CPU output bit-identical to the earlier look (2M random pixels plus NaN/inf cases); `scene2.frag` keeps only orientation and the fetch.
  - Stage range: the CPU float path kept out-of-range values between stages, while the byte path (by type) and the GPU (`stageRgb`) clamp every stage. A sharpening overshoot then survived into grain or vignette: up to 101 levels from the byte path on CPU export. Float stage outputs are now held to 0..=1 (NaN → 0); fractions are kept.
  - Parity tests: the RAW pass is also read back as float (Mesa: p99 ΔE00 0.06/0.08, max 0.28 levels). `raw_display_stages_match_the_cpu_float_pipeline` covers GPU-supported display stages after the RAW pass (max 1 level); without the stage clamp its sharpen + grain case fails (21 levels).
  - Memory (one measurement, debug, DSC_1255 4016×6016, CPU editor base): float frame 368 MiB vs 92 MiB as RGBA8 (+276 MiB per copy). RSS 745 MiB with the base, 376 MiB after dropping it (the cached camera develop remains); peak 928 MiB during the develop. The CPU editor holds up to 2–3 such frames at once (cache entry, working copy, geometry cache), i.e. ~0.7–1.1 GiB instead of ~0.2–0.3 GiB. The GPU slider path renders from the camera frame and builds no float base. Open: whether the CPU fallback and the 1:1 viewer should keep a compact (RGBA16F or 8-bit) retained copy.
  - Not changed: `apply_auto_color` rounds through f32 instead of f64 for byte images (rare ±1 level on JPEG; no JPEG byte-identity test exists); `ToneSample`/`RenderChannel` consolidation deferred.
- *Steps 1–2 accepted (2026-12-06):* the owner's hardware usability test passed. Step 3, trait consolidation and further CPU float-memory work are deferred by the owner.

**RAW cycle closed for development (2026-12-06, owner):** Candidate 46 and 47 Steps 1–2 are the final scope of this RAW development cycle; the owner runs real-world acceptance tests, then merges `feature/raw-pipeline-282` into `main` (fast-forward, no conflicts at `30cc1576`). Every other candidate and optimisation stays parked unless that testing finds a specific problem.

**Merged to `main` (2026-12-07, owner approval):** fast-forward of `feature/raw-pipeline-282` (version 1.0.6-b); the branch is kept. All remaining candidates stay parked; nothing below is being fixed now.
- *Hardware comparison (RX 7600 XT, radeonsi, debug build, one D800 NEF 4288×2848, same stored edit, private headless display):* `main`, branch Legacy1 and branch Scene2 all ran LiveGPU (`software=false`, no CPU fallback). Exposure and Highlights drags were identical in all three: input to paint 2–3 ms, GPU submit < 1 ms, no worker preview during the drag and no work after release. Edit click to first editor frame: main 744 ms, Legacy1 825 ms, Scene2 478 ms (the viewer had already developed the frame). The user-visible gain is image quality (scene-linear exposure and highlight recovery on sensor data), not slider speed: main's sliders were already GPU uniforms.
- *Known limitations (open, parked):*
  - *Duplicate RAW development:* opening an edited Scene2 NEF in the viewer ran `develop_sensor` twice concurrently for the same frame (335 ms and 343 ms, debug), roughly doubling CPU work at that moment.
  - *Higher memory:* Scene2 editor peak RSS 891 MiB vs 480 MiB on main (Legacy1 581 MiB); PIC's VRAM in the editor 514 MiB vs ~195 MiB (float camera texture + RGBA16F target).
  - *Slower edited-RAW Fit opening:* an edited Scene2 RAW develops at Fit (728 ms debug for the D800) where Legacy1 and main show the camera JPEG (17 ms). Unedited RAWs keep the camera-JPEG Fit.

**Release stability, #282 follow-ups (2026-12-09, owner go-ahead each; all on `main`, pushed):**
- *Duplicate develop fixed (`279767c6`):* `develop::cache` runs one develop per key at a time; a second request for the same frame waits for it (`PIC_DECODE stage=develop_shared`), develops itself only if that one fails or is cancelled, and stops waiting when cancelled itself. Tests: `a_second_request_waits_for_the_develop_in_flight_instead_of_developing_again`, `a_waiter_develops_itself_when_the_develop_in_flight_fails`, `a_cancelled_waiter_stops_waiting_while_the_develop_goes_on`. Owner's live trace (Z 5 `DSC_1250.NEF`, editor open): one `develop_sensor`, two `develop_shared`.
- *Viewer frame kept (`279767c6`):* the background Scene2 thumbnail worker stored its frames while a viewer was open and pushed the viewer's frame out (the editor then developed again). The worker never keeps its frame (`get_or_develop_unkept`); a viewer that shares a frame from it stores it (`a_viewer_keeps_the_frame_it_shared_from_a_background_develop`). Live: editor open = 3 × `develop_cache_hit`.
- *Fit rotation (`df779f09`):* rotating an edited Scene2 RAW at Fit re-ran the pixel stages (~500 ms per click, debug). The viewer keeps its last two viewer-size results (`Scene2ViewerFrames`, `thumbnail/viewer.rs`, released with the develop cache): 14-45 ms after the first rotation (live). 1:1 rotation left as is (owner): ~1.3-1.6 s per click (pixel stages ~250 ms, EXIF orientation of the float frame ~500 ms, library rotation ~280 ms, full-size tone ~490 ms); stale requests are already dropped; keeping the oriented full-size frame would save ~0.75 s for ~195-390 MB.
- *Print fit (`6d58dc23`):* float frames are fitted with `fast_image_resize` (`export_batch::fit_max_edge_float`, held to 0..=1 like the previous `image` resize; `a_float_fit_matches_the_previous_float_resize`, < 0.5 levels). Live, unedited 24 MP NEF: Print render 1.71 → 1.40 s (fit 776 → 458 ms).
- *Editor memory measured (live app, Z 5 24 MP edited NEF, debug, AT-SPI loops of 5-6 rounds):* the editor adds ~740 MiB RSS while open (up to ~1.1 GiB above the gallery during Exposure drags) and returns it on close; Edit→Done, Edit→drag→close and viewer Edit→drag→Done grew 4.5-9 MiB per session. RSS levels off at ~1.4 GiB in the gallery after real use, within the bounded caches (display textures 256, viewer retain 320, thumbnail/honeycomb/folder/source ~350 MiB); `malloc_trim` returned 67 MiB, so it is live memory. VRAM stays at 540-990 MiB after the editor closes although its GL objects are deleted: Mesa reuses the freed buffers in the next session (no growth). A change that freed the GL objects at editor close was reverted: unrealize already does it.
- *Settings reopen memory (48):* 20 open/close rounds kept RSS at 256 MiB; Settings is built once and reused (`PIC_SETTINGS ... open=warm`).

**Candidate 46 implemented (2026-12-06; owner live check pending):** edited-RAW thumbnails from the sensor develop, built on candidate 47's float pipeline.
- *Store:* `src/thumbnail/scene2.rs`, same cache directory and shards as plain thumbnails; lossless `<key>.png` (a q98 JPEG alone put p99 ΔE00 past 3 on a detailed photo). Key: path + mtime + size + the four RAW-stage settings (bits) + thumbnail size + `develop::scene2_thumbnail_version()` (decoder, sensor-stage and new `PIXEL_STAGES_VERSION`).
- *Pixels:* `develop::scene2_thumbnail_float`: the editor's frame and pixel stages on block means at ≥ 8× the thumbnail size, then EXIF orientation and the normal resize. Gallery decode (`thumbnail_display::load_scene2_thumbnail`) applies library rotation and `display_stage()` only, as the editor does on a Scene2 base.
- *Fill:* right after Done the editor's frame is still cached, so the display worker stores the entry itself (DSC_1255: 151 ms debug, no develop) and the tile is correct at once. Otherwise the tile shows today's camera-JPEG approximation and one background thread (`pic-scene2-thumbnails`, newest first, max 32 queued, waits for plain thumbnails and scrolling) develops it, keeps no frame (no viewer/editor open), and refreshes the tile through the priority completions. Failures are not retried in the session. Remote (`://`) RAWs keep the approximation.
- Follow-up: Scene2-edited remote RAWs now use the same stored-thumbnail path, including the bounded background worker. The camera preview remains the stand-in until that entry is ready.
- *Fit (changed from the design, which assumed Fit already developed):* `decode_scene2_for_viewer_float(.., edited, ..)`: an edited Scene2 RAW develops at Fit even when its camera JPEG would cover it (Nikon full-size previews), so gallery, Fit and editor agree. Unedited RAWs keep the camera-JPEG Fit and thumbnail. Cost: the first Fit of an edited RAW develops (debug ~1.4 s for 24 MP).
- *Cleanup:* `valid_cache_paths` adds the current Scene2 entry (both sizes) for each Scene2-edited photo; entries for earlier settings are removed; `.png` entries are cleaned like `.jpg`.
- *Verification:* `an_edited_raw_matches_across_gallery_fit_and_editor` (DSC_1255, RAW + display edits, against the editor frame scaled): gallery tile mean ΔE00 0.61, p99 2.56; Fit 0.26 / 1.18. Unit: `the_stored_thumbnail_key_follows_file_settings_and_size`, `only_local_scene2_edits_of_raw_photos_get_a_stored_thumbnail`, `only_the_current_scene2_thumbnail_is_preserved`. A1 golden baseline passed; thumbnail and display unit tests (118) passed. Not live-tested in the app.

**Candidate 46 design (decided 2026-12-06, owner delegated the choices):** edited-RAW thumbnails from the sensor develop.
- *Scope:* Scene2-edited RAWs only. Legacy1 edits and unedited RAWs keep today's thumbnails (A1; camera JPEG Fit workflow untouched).
- *Store:* extra entries in the existing disk thumbnail cache (`src/thumbnail/cache.rs`, same directory, maintenance and size cap). Key: path + mtime + size + hash of the RAW-stage settings + decoder and sensor-stage versions. Display stages (non-RAW sliders) still apply on top at thumbnail size, so those sliders never develop.
- *Fill:* the editor's Done writes the entry from the frame it holds (no extra develop). Otherwise a low-priority background job develops once, after visible plain thumbnails, cancelled on scroll like today's queue. The grid shows today's approximate thumbnail until then.
- *Fit:* unchanged (the viewer already develops Scene2 and keeps the frame while open).
- *Old entries:* a changed key misses; existing cache maintenance removes stale files. No new cleanup code.
- *Gates:* A1 byte-identical; unedited browsing within 5 % with no develop; stored thumbnail vs the editor frame downscaled: mean ΔE00 < 1, p99 < 3; memory flat (the job keeps no full frame); one targeted test per behaviour.

**45.8 closed (2026-12-06): candidate 45 complete.** Commits `6d201419` (lifecycle), `6cb83466` (editor leak), `b2318f72` (harness).
- *Memory lifecycle:* `crate::full_resolution` counts open uses (each visible viewer pane, the editor). Developed RAW frames and Legacy1 NEF sources are kept only while one is open and released 2 s after the last closes (a new use cancels it). A closing pane drops its native and zoomed textures and keeps fit-sized ones. Tests: `frames_are_kept_only_while_a_viewer_or_editor_is_open_and_released_after`, `closing_the_viewer_releases_its_full_resolution_buffers`.
- *Editor leak, root cause:* the GPU canvas connected an after-paint handler to the window's frame clock and never disconnected it. Its state (`on_frame_presented`) reached the editor's closures, the preview worker and every frame: +300 MiB per open/edit/close. It is now disconnected on unrealize (test `a_removed_canvas_frees_its_state_while_the_window_stays_open`, red without the fix). The editor owns its preview worker and releases its preview texture and GPU source on drop.
- *Live memory (debug, software GL, 24–45 MP RAWs):* 16 open/edit/close cycles: round 1 295 → 1057 MiB (bounded caches filling), round 2 +2–15 MiB per cycle (was +300). No full-size buffer remains after close.
- *Release benchmarks (2026-12-06, `--release`, CPU stages, Ryzen host; GPU AMD RX 9070 XT):* D850 45 MP (8256×5504): cold develop 1189 ms; RAW-slider render full 352 ms, half 474 ms; drag draft (step 4) 31 ms median, 33 ms max; 1600 px export with nothing open 1459 ms (cold every time, by design), with the editor open 501 ms; full-size export warm 381 ms; RSS editor open 845 MiB, 321 MiB after close, peak 1370 MiB. Camera JPEG 24 MP: 1600 px export 160 ms, full size 134 ms, no growth. The 24 MP NEF line did not print in that run; not re-run.
- *Hardware GL:* headless mutter + Xwayland gives GTK the RX 9070 XT (radeonsi), but mutter's Xwayland ignores synthetic XTEST input, so the GUI could not be driven there. The editor's GPU and live-navigation timings on hardware are left to the owner's real-world tests. Every GUI number above uses software GL (llvmpipe) and is labelled so.
- *Technical debt:* the editor's signal-handler closures form `Rc` cycles (handlers capturing widgets and shared closures such as `queue_preview`) and outlive the editor. After the fixes they hold only kilobytes, no pixels. The full fix is weak captures (`glib::clone!(@weak …)`) across `src/edit/editor.rs` and the panels. A forced `run_dispose` of the tree was tried and rejected (use-after-dispose criticals).
- *Deferred to 47:* batch-export optimisation; half-float pipeline for investigation only (it must pass colour, precision, highlight and shadow gates).
- *Harness:* editing suite Exposure steps locate the slider through AT-SPI (sliders now have accessible names). Remaining failures (native mouse wheel, Undo/Redo sequences, saved-edit reopen) also fail on `main`.

**45.8 A8 work (2026-12-06): gate A8 fixed and passing.**
- *A8 decision (owner, 2026-12-06): "Demosaic, then halve" for Bayer, as X-Trans.* Applied, it was not enough, and measuring showed why:
  1. Bayer demosaic + 2×2 average brought DSC_1284 from mean 7.93 to 0.56 against an exact 2×2 reference. The rest of the first table's gap was the test's Triangle resampler: it differs from an exact 2×2 average of the same frame by up to 2.3 ΔE00 on its own. The gate now compares against Full averaged 2×2 in linear light, the exact 2× downscale.
  2. A p99 tail stayed (DSC_1284 3.29, Sony 3.04). DSC_1284's tail was all deep shadow (L\* < 20, Half 0.86 L\* darker); Sony's was 75 % highlights (Half 2.1 L\* brighter). Cause: the pixel stages are nonlinear (shadow tone, highlight roll-off), and Half averaged *before* them. That is inherent to any sensor-level half develop.
  3. Root fix, within the decision: Scene2 Half no longer exists at the sensor stage. `sensor::develop_camera` always develops full size; Half is `pixel::render_rgba8_half`, which renders the four full-size pixels of each block and averages them in linear light. Half and Full share one cached frame (the editor's and 1:1's), so a half-size export after editing never demosaics again. `SENSOR_STAGES_VERSION` 1 → 2.
  - *Result (gate A8, `half_size_develop_matches_full_size_a8`):* mean / p99 ΔE00 — DSC_1255 0.22 / 1.17, DSC_1284 0.18 / 1.06, Z 5 DX 0.22 / 1.10, Canon 6D 0.08 / 0.40, Sony 0.19 / 1.01, Fujifilm 0.16 / 1.03, Ricoh 0.22 / 1.07 (the residual is the reference's 8-bit rounding).
  - *Cost (debug build, Z 5 24 MP):* Half's pixel stages 48 → 242–306 ms (four pixels per output pixel); its sensor stages are the full develop (436 ms, previously a 513 ms full demosaic + halve). Memory: one cached full frame (24 MP f32 RGB ≈ 290 MB, within the 384 MiB develop budget) instead of a 72 MB half frame; the transient peak is unchanged (the full demosaic already ran). Legacy1's half export (A1) is untouched.
- *First measurement (before the fix), for the record:*
- *A8 (half-size develop against full size, PIC against PIC):* fails for Bayer sensors. Measured with CIEDE2000 (checked against Sharma et al. 2005 pairs), every 3rd pixel; limit mean < 1, p99 < 3:

  | Photo | at half size: mean / p99 | 1.5× below half (Export's rule): mean / p99 | at 1/8: mean | mean ΔL\* / Δa\* / Δb\* |
  |---|---|---|---|---|
  | DSC_1255 (Z 5) | 3.64 / 12.8 | 1.40 / 5.9 | 0.43 | 0.06 / 0.00 / 0.09 |
  | DSC_1284 (Z 5) | 7.93 / 22.9 | 3.15 / 10.8 | 0.83 | 0.32 / 0.11 / 0.38 |
  | Z 5 DX | 1.91 / 10.2 | 0.85 / 5.2 | 0.29 | 0.01 / −0.01 / 0.03 |
  | Canon 6D | 0.89 / 5.5 | 0.65 / 4.7 | 0.36 | 0.00 / −0.04 / 0.06 |
  | Sony A7 III | 7.54 / 25.7 | 3.92 / 15.0 | 1.25 | −0.01 / −0.02 / 0.45 |
  | Fujifilm X-T3 (X-Trans) | **0.17 / 1.08** | 0.17 / 1.09 | 0.07 | 0.00 |
  | Ricoh GR III DNG | 5.43 / 23.8 | 2.57 / 11.9 | 0.65 | 0.05 / 0.09 / 0.20 |

  Tone and colour match (mean offsets ≤ 0.45, small at 1/8). The difference is detail. Bayer Half is a superpixel develop (each 2×2 block one pixel, red and blue from different photosites): half-pixel colour misregistration and aliasing against a demosaiced, downscaled frame, worst on detailed scenes. X-Trans Half (full demosaic, then 2×2 average) passes. Legacy1's half export (gate A1) is not affected.
- *Passed:* HE★ (Z 5 II, `DSC_0034`) under Scene2, unedited and edited, falls back to the camera JPEG with its notice, byte-identical to the same edit under Legacy1, and the 1:1 viewer declines Scene2. Z 5 DX at native through Scene2: 3936×2624, the same frame as Legacy1. Test `scene2_validates_on_real_photos`.
- *A3 fix:* after the switch every unedited RAW has Scene2 settings, so each lightbox Fit first asked whether the camera JPEG covers the request, and that read the whole embedded JPEG (0.88 ms, about 4.4 % of the 20 ms Fit baseline). `nef_embedded_preview_dimensions` reads only the stream's first 128 KiB: 0.32 ms (about 1.6 %).
- *Live app (private Xvfb, private D-Bus, temporary HOME, `PICASA_TRACE=1`, debug build, software GL so LiveGPU fell back to CPU), DSC_1255 unedited:* Fit shows the camera JPEG (22 ms decode). 1:1 develops Scene2 Full (sensor 432 ms, pixels 174 ms, 917 ms total). The editor opens from the cache (`develop_cache_hit`, no sensor develop); filter tiles render Half from the same frame (452 ms). Exposure drag: drafts at step 4 in 17–18 ms, frames 40–43 ms end to end, **no `develop_sensor` during the drag (A5)**. Release: Full from the cache, 394 ms; the draft's brightness matched the settled frame (screen mean 157.5 vs 157.2). Undo returns to the unedited frame exactly (112.7 vs 112.7), from the preview cache. Not driven: the "Use current RAW processing" button on a Legacy1 edit (unit test `use_current_raw_processing_is_offered_once_and_undoable`; owner check below).
- *Not done yet:* A9 re-measure (the cached full frame above), A3/A5 live-app timings, the live-app check (button, drag, release, Undo), PIC-vs-PIC editor preview vs export (byte-identical by test since 45.5c).

**45.7 Default switch + removals (2026-12-06).**
- *Owner decisions (2026-12-06):*
  1. Switch now: `RawProcess::FOR_NEW_EDITS = Scene2`. Unedited RAW photos and new edits develop through Scene2 at 1:1, Edit and Export; thumbnails and Fit keep the camera JPEG (candidate 46). Stored edits stay Legacy1 until "Use current RAW processing".
  2. Gate A1's "neutral" rows use the explicit Legacy1 recipe `v=1` instead of the empty recipe, which now means Scene2. They were checked byte-identical with `v=1` **before** the switch; nothing was re-recorded.
  3. Removals: only renderer modes 0/1 and their switches. Kept, because they are Legacy1's pixels for stored edits: the remote non-Nikon `RawDevelop::default()` path, `develop_nef_half_for_export`, the NEF sensor cache, and `thumbnail/raw_quality.rs` (the owner did not choose its review).
- *Removed (`thumbnail/viewer.rs`, about 270 lines):* `nef_camera_color_matrix`, `nef_camera_render_pixel`, `match_nef_sensor_to_camera_jpeg`, `develop_nef_sensor`, `develop_nef_sensor_frame`, `resolve_nef_renderer_mode` / `viewer_nef_renderer_mode` and their test, the NEF cache's `renderer_mode` field, and the env switches `PIC_NEF_SCENE_RENDER` / `PIC_NEF_EVALUATION_SENSOR_ONLY` (renderer switches, not tracing). `PICASA_TRACE` and every remaining trace line stay; the trace lines inside the deleted modes (`nef_sensor_demosaic`, `nef_camera_render_match`) went with them. `docs/development/nef-raw-quality-evaluation.md` is marked superseded.
- *Found by the full suite after the switch, fixed at the root:* a stored JPEG recipe has no `rawproc`, so it decoded as a pinned Legacy1 edit and could never be "unedited" again (reset would leave it edited). `EditRecipe::decode_for_photo(value, is_raw)`: a non-RAW photo always takes `FOR_NEW_EDITS`. The editor loads with it, and `paste_all` already did the same. A JPEG edit may now carry an inert `rawproc=2` (a JPEG never enters the engine, A2). A fully reset Legacy1 RAW stays pinned (non-empty), so an old edit never silently changes process.
- *Tests:* `an_unedited_raw_develops_through_scene2_as_shot` (red before the switch); `a_reset_jpeg_is_unedited_whatever_its_stored_recipe_said` (red first); `pasting_never_changes_a_photos_raw_process` updated to the rule above.
- *Checks:* A1 byte-identical (with `v=1`); 6 RAW fixture tests pass; full unit suite 1255 passed, 0 failed, 279 ignored. It ran twice in this stage: once after the switch, which found the JPEG issue, and once after the fix. `cargo check --locked --tests` clean.

**45.6 Every rawler camera (2026-12-06).**
- *Viewer:* `thumbnail::decode_scene2_for_viewer(reference, settings, w, h, cancelled)` is Legacy1's Nikon size rule, generalised to every brand. It returns `None` (camera JPEG plus full recipe, as today) while the embedded camera JPEG covers the request; a bounded remote request always keeps the camera JPEG. Otherwise it gives the sensor developed with the RAW stage: half size when that covers the request, fitted to it. The lightbox worker uses it for Scene2 recipes and renders with `display_stage()`. This also closes a 45.5b gap: lightbox 1:1 of a Scene2 photo showed the Legacy1 sensor frame with display-referred exposure.
  - *Consequence, recorded:* a Scene2 photo whose camera JPEG is too small for Fit (Canon 6D: 160×120) is developed at Fit; a Nikon Z 5 (full-size camera JPEG) never is. Until 45.7 only Scene2-edited photos are affected.
- *Remote:* the engine takes a `://` reference. `develop::raw_source` reads it whole through `source::read`. `DevelopKey` fingerprints it without reading: `network_shares::stat` for SMB/NFS, GIO `standard::size`/`time::modified` otherwise. `scene2_half_size_long_edge` refuses remote files (their headers would cost a whole read), so remote develops are full size. `decode_scene2` and drafts no longer exclude remote files. *Not tested:* no SMB/NFS share is reachable here; the remote path is checked by compile and review only.
- *Gate A12:* `every_camera_develops_at_native_size_through_scene2`: Canon 6D CR2 5472×3648, Canon RP CR3 6240×4160, Sony A7 III ARW 6000×4000, Fujifilm X-T3 RAF (X-Trans) 6240×4160, Ricoh GR III DNG 6000×4000, Panasonic G9 RW2 5184×3888, each at native size with the RAW stage, and 1:1 equal to the editor base byte for byte. `the_viewer_develops_scene2_only_where_the_camera_jpeg_falls_short`: Z 5 at 1920×1080 keeps the camera JPEG (no engine call at Fit, A3); Canon 6D develops and fills the Fit.
- Legacy1 (every stored edit, and unedited photos until 45.7) is untouched: A1 byte-identical. The remote non-Nikon `RawDevelop::default()` path stays Legacy1's until 45.7 decides the removals.
- *Checks:* A1 + 4 Scene2 fixture tests pass; `lightbox::` 31, `thumbnail::` 106, `develop::` 50 pass; `cargo check --locked --tests` clean. A3 timing is measured in 45.8.

**45.5 closed (2026-12-06): step d and the record.**
- *Step d:* `EditRecipe::offers_current_raw_processing(is_raw)` (a RAW photo, a process older than `CURRENT`, an edited recipe) and `EditSession::use_current_raw_processing()` (one `mutate`, so one Undo step; slider values stay and take Scene2's meaning). The editor's "Use current RAW processing" button sits above LIGHT. Its row shows from the history refresh, which runs after every edit, Undo and Redo. A click switches the process, syncs the controls and queues the preview, so the RAW stage develops. Test `use_current_raw_processing_is_offered_once_and_undoable` (seen red).
- *Deviation from design §6 (recorded as agreed):* there are no `rawev`/`rawwb`/`rawhl` keys. Under Scene2, the existing `exposure`, `temp`, `tint` and negative `highlights` *are* the RAW settings, relative to as shot (owner decision 1); `display_stage()` removes them for `apply_recipe`. `rawproc=2` is the only new key.
- *Gates for 45.5:* A1 byte-identical after every step. A5 at the worker seam: a RAW-slider drag frame runs no `develop_sensor` (trace) and its base costs about 43 ms (debug). Round trip and paste rules: model tests. The live-app check (button, drag, release, Undo) is part of 45.8.

**45.5 step c, editor (2026-12-06).** RAW sliders on a Scene2 photo act on the sensor data in the editor; a drag never demosaics.
- *Preview worker* (`edit/preview.rs`): `PreviewJob` carries `raw` (the full recipe's `scene2_settings()`, since `gpu_base_recipe` zeroes the very sliders that drive it) and `draft_step`. The base and geometry caches are keyed by `raw`. The base comes from `render::decode_edit_base_raw`, and the display stages get `display_stage()` when the RAW stage is in the base. Results say `raw_stage_applied` and `draft`.
- *Drag draft* (owner decision 2), as built: `develop::scene2_draft_rgba8` runs the pixel stages once per step×step block (block mean) of the **already cached full frame**. It returns `None` instead of developing, so a drag never runs `develop_sensor` (A5). `thumbnail::decode_scene2_draft` orients the small draft, then replicates each pixel over its block, so the frame keeps native dimensions and the editor's layout and zoom never jump. Step 2 at 1:1, 4 at Fit. A native base for the same settings beats a draft; drafts are never cached.
- *Release:* settling a slider re-queues the preview when the recipe is Scene2 (`controls.rs`), and the native frame follows.
- *LiveGPU:* `SourceKey.raw: RawStageKey { built_for, applied, draft }`; `serves(wanted)` is the reuse rule. A RAW-staged texture serves only the same settings; a draft serves nothing; a camera-JPEG fallback (HE★) serves any settings; Legacy1→Scene2 needs a develop. `set_raw_stage(applied, draft)` follows `set_source`; `set_recipe` applies `display_stage()` itself when the texture is RAW-staged.
- *Timing (debug, DSC_1255, test process):* the draft job is 123 ms, of which 80 ms is CPU tone (contrast 0.2; the GPU path does tone on the GPU), pixel stages 18 ms. A first version replicated blocks at full size before orienting and took 296 ms; orienting the small draft first fixed it. The native frame on release is 430 ms (pixels 183, orientation about 170, tone 78). A5's interim target (≤ 106 ms per interactive frame) is met on the GPU path; on CPU fallback the draft is level with the 45.0 display-slider frame (106 ms, tone 85).
- *Tests:* `a_draft_renders_one_pixel_per_block` (seen red on dimensions), `a_raw_slider_needs_a_new_texture_and_a_draft_serves_nothing` (LiveGPU reuse rule), ignored fixture tests `a_draft_uses_the_developed_frame_and_never_develops` (`None` before a develop; mean within 2 levels of the full render, measured 1.1, from block means through the nonlinear look) and `a_raw_slider_rebuilds_the_preview_base_and_never_applies_twice` (draft keeps native size; the released native frame is byte-identical to the export; trace: the draft frame has no `develop_sensor` line).
- *Checks:* A1 byte-identical; `develop::` 50, `edit::editor` 52, `edit::live_gpu` 12, `edit::model` 52, `edit::render` 44, `collage::render` 7 pass; `cargo check --locked --tests` clean.
- *Not yet checked:* the live app. No GUI control can make a photo Scene2 until step d, so the editor drag is verified at the worker and LiveGPU seams only; the live-app check belongs to 45.8.

**45.5 step b, render routing (2026-12-06).** A Scene2 recipe now reaches the engine; Legacy1 recipes take today's path unchanged.
- `develop` interface: `Scene2Settings { exposure, temperature, tint, recovery }` (the recipe's slider values, relative to as shot), `scene2_rgba8(path, size, &settings, cancelled)`, `scene2_half_size_long_edge` (half the cropped picture, any layout), and the error type `UnsupportedLayout` (not an RGB Bayer/X-Trans CFA).
- `pixel.rs`: `WhiteBalance::RelativeToAsShot { temperature, tint }`. Temperature moves the white by 100 mired per unit (+ = warmer picture), Tint by 25 per unit (+ = magenta). The as-shot K/tint come from `white_of_neutral` + `kelvin_tint`; centre returns the as-shot neutral exactly.
- `EditRecipe::scene2_settings()` (`None` under Legacy1) takes the values `display_stage()` removes; recovery = max(−highlights, 0).
- `thumbnail::decode_scene2` (viewer.rs) orients the develop. It returns `None` for remote files (45.6), `UnsupportedLayout`, or a failure that falls back to the camera JPEG (HE★); the caller then uses today's path with the *full* recipe and 44's provenance. Malformed and cancelled stay errors.
- `render::decode_edit_base(reference, rotation, recipe, w, h) -> EditBase { image, provenance, raw_stage_applied }` plus `display_recipe(recipe)`: the one place that decides which recipe the display stages get. Half develop when half the long edge covers the bounds; otherwise full, fitted to the bounds.
- Routed: `render_for_export_sourced` (Scene2 → `decode_scene2` at `scene2_export_size`, Legacy1's 1.5× half rule, then `display_stage()`); `render_for_viewer` (editor stand-in, `export_batch` preview, collage editor); collage export (`collage/render.rs`); CPU and GPU filter tiles. The editor preview base (`preview.rs`) is step c. Thumbnails and Fit stay camera JPEG + full recipe (approximate until 46). `decode_base_for_viewer` and `decode_for_viewer` are now test-only.
- *Tests (each seen red first):* `white_balance_sliders_move_away_from_as_shot` (synthetic; caught a tint sign error); `a_non_raw_edit_base_never_takes_the_raw_stage`; ignored fixture tests `a_scene2_export_develops_the_raw_settings_once` (+1 EV gives about 2× the mid-tone light, not about 4.6×; + temperature is warmer; Scene2 differs from Legacy1) and `a_scene2_edit_base_is_the_export_before_the_display_stages` (native editor base = full export, byte for byte).
- *Checks:* gate A1 byte-identical; `develop::` 49, `edit::model` 52, `collage::render` 7 pass; `cargo check --locked` clean.

**45.5 owner decisions (2026-12-05, all as recommended).**
1. *RAW sliders, relative to as shot:*
   - Exposure ±2 = ±2 EV of scene light;
   - Temperature ±1 = ±100 mired around the as-shot white;
   - Tint ±1 = ±25 (Duv × 1000);
   - Highlights below 0 = RAW recovery 0…1; above 0 keeps today's display-referred brightening.
   - Centre = as shot.
2. *Dragging a RAW slider* renders the RAW stages at screen size; the native frame follows on release (A5 fallback).
3. *"Use current RAW processing"* is a button in the editor's adjustments area, shown only on a Legacy1-edited RAW photo. Undo reverts it.

**45.4 Scene2 pixel stages (2026-12-05).**
- `develop/pixel.rs` runs on the cached `CameraImage`; nothing in it demosaics.
  - `RawParams`: EV; white balance `AsShot` or `Kelvin { kelvin, tint }` (tint = Duv × 1000, + = magenta); recovery 0..1.
  - `PixelParams` folds WB (camera space, `÷ neutral`), the profile (→ linear Rec.2020 → linear sRGB) and exposure (anchor × 2^EV) into one 3×3 matrix.
  - `render_rgba8` renders by 32-row band straight into the adapter's RGBA8, so no full-size f32 output frame exists; it checks cancellation per band (`cancelled at develop_pixels`).
- `develop/look.rs` (Scene2 only; Legacy1's look stays in `legacy.rs`, byte-identical): Legacy1's chroma 1.12; gamut compression with the published parametric distance curve (threshold 0.8, limit 1.6, so Rec.2020 primaries land inside sRGB); luminance shoulder whose knee recovery lowers (0.62 → 0.31); Legacy1's S curve; roll to white above 0.82; sRGB encode. Pure per pixel, constants in one place for 47.
- `profile.rs`: Kelvin/tint ↔ chromaticity (Kim et al. Planckian cubic + Duv), `neutral_for_white`, `white_of_neutral`, `scene2_camera_to_linear_srgb`.
- `adapter.rs`: `scene2_rgba8`, the one f32 → u8 rounding for Scene2.
- *Decisions within the approved design (recorded here):*
  1. Highlight reconstruction balances with the file's **as-shot** white, not the D65 reference (commit `568459bb`). Under tungsten the D65 reference leaves blown areas blue after the as-shot WB. The as-shot white is equally fixed per file, so a user WB change still never reruns stages 1-5.
  2. The automatic exposure anchor (Legacy1's percentile targets) is computed from a 96-column block-mean grid stored with the cached frame, under the as-shot white. That makes it the same at every develop size, as the design requires, and it doesn't move while Temperature is dragged.
- *Gates:*
  - A4: the guard test covers `look.rs`/`pixel.rs`; values above 1.0 reach the look (`scene_values_above_one_still_reach_the_look`).
  - A13: an 8192-step gradient through the pixel stages and adapter is monotonic, with no mid-tone step above 1 level.
  - A7 (synthetic): greys stay neutral (spread < 2e-4) at 2700-8500 K, as shot and in Kelvin; a warmer setting renders them warm.
  - A6 (real files, half size, as shot): fully clipped areas p95 max(|a*|,|b*|) is 0.33 (DSC_1255), 1.50 (DSC_1284), 0.00 (Canon 6D, 7,347 px; Canon RP, 217 px); limit 3.
  - Also: +1 EV exactly doubles the matrix; recovery widens the 2-4× highlight gap more than 4× while mid-tones stay identical; cancellation classifies as `Cancelled`.
- *A7 diagnostic, darktable-cli 5 defaults* (not a gate; 96-px blurred thumbnails; Scene2 minus darktable):

  | Photo | mean ΔE2000 | ΔL* | Δa* | Δb* |
  |---|---|---|---|---|
  | DSC_1255 | 2.7 | −1.8 | +0.0 | −0.7 |
  | DSC_1284 | 4.6 | −4.9 | −0.3 | +0.6 |
  | Canon 6D | 5.2 | +4.7 | +0.8 | −2.7 |
  | Canon RP | 4.8 | −4.3 | +0.2 | −0.6 |
  | Sony A7 III | 3.0 | +3.0 | −0.3 | +0.4 |
  | Fujifilm X-T3 | 3.3 | +1.1 | +0.0 | +2.1 |
  | Ricoh GR III | 6.9 | +8.0 | +0.8 | −2.5 |
  | Panasonic G9 | 7.0 | +7.9 | −0.0 | +0.2 |

  The difference is mostly lightness (different default tone/exposure); the colour cast is small. The Canon 6D fixture is lit pink; darktable renders it pink too.
- *Visual check:* all 8 fixtures (Bayer, X-Trans, DNG) render plausibly at half size.
- *Timing (debug build):* pixel stages 40-54 ms per 6-7 MP half-size frame. Scaled to the editor's native 24 MP that is about 180 ms, above A5's interim 106 ms. 45.5 therefore needs the design's fallback: render a screen-size draft during a drag, and the native frame on release.
- *Checks:* gate A1 54/54 byte-identical; 54 targeted tests pass; `cargo check --locked` and `--tests` give no warnings.

### 44 · RAW source module (merged 2026-12-07, issue #282)
Owner, 2026-12-05: approved 44 → 45 → 46 → 47 with independent validation gates. Non-negotiable: 47 is part of the final architecture (the 8-bit adapter is temporary); JPEG editing, embedded-JPEG browsing speed and existing RAW recipes preserved, no silent change to edited photos; one rendering architecture with CPU and GPU backends; scene-linear float without premature clipping or quantisation; no mandatory proprietary decoder, HE/HE★ must not block the rest; public RAW fixtures where needed, no ColorChecker required; all work under #282 (reference old issues, do not reopen); baselines, acceptance, decisions and limitations recorded here; verify with real Z 5, Z 5 II and other brands; RAW editing not called complete until high precision, consistency, GPU/CPU parity and export quality are validated. Small reversible commits on this branch; no merge without approval. Owner, 2026-12-05: "if jpg editing can benefit from this it's a plus and can be added or supersede the editing code" → the float renderer of 45/47 is meant to become the renderer for JPEG too, behind a parity gate (existing JPEG edits within ±1/255 or the change is versioned, never silent).

Grilling (owner: "employ skill to answer your own questions", 2026-12-05; answered from the code and the owner's brief):
- D1 Module: `src/thumbnail/raw_source.rs`, `mod raw_source;` beside `nef_scene` (pure: no GTK, no I/O in the decisions). Glossary term **RAW source**.
- D2 Failure types: `RawFailure::{UnsupportedCompression, UnsupportedCameraMode, Malformed, DecoderFailure, Cancelled}`, classified once from rawler's error. Camera recognition and compression support are separate.
- D3 Fallback rule: only *unsupported* (compression or camera mode) falls back to the largest embedded camera JPEG. Malformed and decoder failures stay errors (a truncated file must not hide behind its JPEG).
- D4 No pixel change for any file that decodes today. The sensor-or-preview choice stays the current size rule in 44, but lives in one pure function used by the local and remote adapters; explicit purposes (Browse / Detail / Edit / Export) arrive with 46, where the policy changes.
- D5 rawler: the vendored decoder returns `RawlerError::Unsupported` (not `DecoderFailed`) for NEF HE/HE★, recorded in `third-party/rawler/PIC-PATCH.md`; thumbnails' decode-issue log then no longer calls HE files corrupt.
- D6 Notice: a fallback is reported with the image (typed outcome), and the lightbox shows an OSD notice ("RAW sensor data not supported (…): showing the camera JPEG") instead of the corrupt badge. Editor and export notices follow in a second step; until then export uses the fallback and logs it (batch summary waits for candidate 34, parked).
- D7 Out of 44: diagnostic NEF modes 0/1 and the develop itself (45); explicit purposes and the developed-source cache (46).
- Seams under test: `RawFailure::classify` (rawler error → failure kind), `falls_back_to_camera_jpeg` (failure → fallback or error), `camera_jpeg_notice` (the words shown), and one ignored real-file test (`PIC_TEST_RAW` = a Z 5 II HE★ NEF decodes at native size from its camera JPEG). The size rule (`viewer_requests_native_pixels`) was already one pure function shared by the local and remote adapters, so it is not a new seam in 44.

*Step 1 (2026-12-05): unsupported RAW falls back to the camera JPEG, with a notice.*
- Baseline before the change (Z 5 II `DSC_0034.NEF`, HE★, 14-bit, copied to the scratchpad): Fit decoded (embedded JPEG, 30 ms); native size failed ("NEF compression … is not supported", `DecoderFailed`), so 1:1, Edit, Export and Print failed and the lightbox showed the corrupt badge; `thumbnail::dimensions` failed too. A Z 5 Lossless DX-crop NEF: Fit 1620×1080 in 32 ms, native 3936×2624 sensor develop in 388 ms.
- Changes: `raw_source.rs` (pure); vendored rawler reports HE/HE★ as `Unsupported` (`PIC-PATCH.md`); `develop_nef_or_camera_jpeg` used by the local and remote NEF adapters; the NEF source cache keeps the fallback reason, so a cache hit still reports it; the half-size export skips to the full path on unsupported; `dimensions` returns the camera JPEG size for an unsupported NEF; `decode_for_viewer_with_raw_notice` (lightbox) returns the notice and `OfflinePresentation::raw_fallback` shows it instead of the corrupt badge. `decode_for_viewer_retaining` and every other caller keep their signature.
- After: HE★ native = 6048×4032 camera JPEG (4032×6048 after EXIF orientation) in 310 ms, original byte-identical; `real_raw_export_fidelity_and_privacy` passes on the HE★ file (it failed before) and on the Z 5 Lossless file. Supported NEFs take the unchanged `Ok` path, so their pixels do not change.
- Checks: `cargo check --locked` and `--tests` clean; `raw_source::tests` 3 + 1 ignored pass; `embedded_nef_fit_never_reuses_sensor_cache_frame` passes; owner guard: the 8 known hits only.
- Limitations left for later steps: the editor and export do not show the notice yet (export logs it under `PICASA_TRACE`); the lightbox display texture cache does not carry the notice on a cache hit; a 12-bit Z 5 II NEF is classified (`UnsupportedCameraMode`) but not tested on a real file (none on disk); no live-app check yet of the notice (manual check handed to the owner).

*Step 2 (2026-12-05): source provenance travels with the pixels; every surface says the same thing.*
- Owner's brief: provenance and the typed reason travel with the decoded image through caches, rendering and export; no RAW detection or warning logic per UI component; lightbox notice persistent incl. cache hits; editor unobtrusive; export results name the fallback; audit Print and Collage; notices clear on supported photos; malformed and cancelled never fall back; supported RAW rendering and browsing speed preserved; minimal UI (no modal, no permanent banner).
- D8 One value, `thumbnail::SourceProvenance` (`Decoded` | `CameraJpegFallback(RawFailure)`), produced only by the RAW source module; its `notice(NoticeSurface::{Viewer, Editor})` and `export_summary(n)` hold every word shown. UI code only displays them.
- D9 The notice describes the pixels on screen. RAW thumbnails and Fit come from the camera JPEG by design for every NEF, so they are `Decoded` and say nothing; the notice appears where sensor pixels were wanted (1:1, a zoom at or past the JPEG size, Edit, Export).
- D10 Lightbox: the provenance is attached to the GTK texture made from a decode result (`viewer_result_texture`, `tag_texture_provenance`), so the display cache, the native 1:1 texture, zoom renders and restore-Fit keep it with no extra plumbing; one `notify::paintable` handler per pane (`ViewerPane::new`) calls `OfflinePresentation::show_provenance`. Offline, missing and corrupt messages outrank it (explicit `offline_message` state, not widget visibility); `online()` at navigation start keeps a provenance notice until the next texture replaces it.
- D11 Editor: the preview worker's base and geometry caches keep the provenance; the existing dim bottom-left status label (problems only) shows "Editing the camera JPEG — RAW sensor data not supported (…)"; any other frame hides it.
- D12 Export: `render_job` returns `RenderedExport { image, provenance }`; render callbacks may return either that or a plain image (`Into<RenderedExport>`), so test renders are unchanged; `export_job_to*` return the provenance; `BatchExportOutcome::camera_jpeg_fallbacks` lists the source paths and the summary gets one extra line ("1 RAW photo exported from its camera JPEG (RAW sensor data not supported)").
- Audit (Print, Collage and the rest): Print (`window/print.rs`) renders each photo through `render_for_export` at full size. Before step 1 an HE★ photo failed and was skipped silently (`filter_map(.ok())`); it now prints from the 6048×4032 camera JPEG, with no notice in the print dialog. Collage (`collage/render.rs`, `collage/editor.rs`) decodes at cell size, so every NEF uses the camera JPEG as at Fit; a cell at or past the JPEG size falls back like the viewer; no notice for composed cells. Wallpaper (`photo_actions.rs`) is the same as Print. Quick Save and Copy use `render_job`; the editor already shows the notice while editing. The screensaver decodes at screen size, so it uses the Fit path.
- Checks: `cargo check --locked` and `--tests` clean. Unit: `raw_source` 5 tests and `batch_export_reports_camera_jpeg_fallbacks`; with the existing `export_batch::` and editor-preview tests, 28 passed. Real files (ignored):
  - `unsupported_nef_codec_decodes_native_size_from_the_camera_jpeg` (Z 5 II HE★) checks:
    - native size is a fallback;
    - Fit is `Decoded`;
    - a 1600 px export through the half-size path is a fallback;
    - the editor base is a fallback;
    - a cancelled decode is an error classified `Cancelled`.
  - `malformed_raw_never_hides_behind_its_camera_jpeg` (Z 5 Lossless, plus a copy truncated to 90 % whose camera JPEG still decodes): the supported file is `Decoded`, and the truncated copy is an error that does not fall back.
  - Display, one process each: `raw_fallback_notice_follows_the_texture_on_screen` (shown, kept at navigation start, cleared by a supported texture, shown again on a cached texture, outranked by an offline message), `offline_lightbox_shows_cached_thumbnail_instead_of_blank` and `offline_preview_handles_disconnect_during_open_but_not_corrupt_originals` pass. Owner guard: the 8 known hits.
- Test note: under Xvfb, GTK reports the lightbox's overlay notice label as hidden whatever it is set to (the older offline tests read only its text), so the display test reads the presentation's own state. Whether the label actually shows is left to the manual check.
- Live-app check (2026-12-05, `cargo run` on a private Xvfb display with a temporary HOME; Z 5 II HE★, Z 5 Lossless and a JPEG opened from the command line): at Fit, no notice; at 1:1, the camera JPEG with the notice and no corrupt badge; Right to the supported NEF clears it; Left back is at Fit (no notice); 1:1 again comes from the cache (no new fallback decode in the trace) and shows the notice again; Edit shows "Editing the camera JPEG — …" as the dim bottom-left line. The export summary line is covered by `batch_export_reports_camera_jpeg_fallbacks` only. **Candidate 44 closed.**
- Remaining limitations (do not block 45):
  - the editor line is the existing dim status label: readable on dark areas, faint over a white backdrop;
  - no real 12-bit Z 5 II NEF (classification unit-tested only);
  - the network-share NEF fallback is wired but not run against a share.
- Supported RAW and browsing: the supported decode path and the thumbnail/Fit path are unchanged. New per-frame cost is one GObject data lookup when the lightbox paintable changes. Not re-benchmarked.

### RAW editing review (round seven, issue #282, recorded 2026-12-05)
Owner's brief (#282): reopen every GPU/RAW attempt, filter out what was used and tested, design one sustainable RAW pipeline; audit and architecture first, no code until approved. Report: [`architecture-review-2026-12-05-raw.html`](architecture-review-2026-12-05-raw.html).

**Nikon Z 5 II "cannot decode" (verified 2026-12-05).** All 43 Z 5 II NEFs on disk use NEF compression *High Efficiency★* (exiftool). rawler defines the body (`third-party/rawler/data/cameras/nikon/z5_mk2.toml`, `NIKON Z5_2`, 14bit only) but rejects HE/HE★ (`third-party/rawler/src/decoders/nef.rs:205`). No open decoder reads it: darktable-cli fails ("Out of bounds access in ByteStream"), rawtherapee-cli writes garbage. The files carry a 6048×4032 `JpgFromRaw`. PIC's bug (read from code, not reproduced): 1:1, Edit, Export and Print call `develop_nef_sensor_frame(...)?` (`src/thumbnail/viewer.rs:1110`) with no fallback to the camera JPEG, and the lightbox shows a "corrupt" badge (`src/lightbox/offline.rs:274`). A 12-bit Z 5 II NEF fails the same way ("Unknown camera"). Workaround: Lossless compressed RAW in camera (Adobe DNG Converter is *not* a confirmed workaround, see the second opinion). Fix belongs in 44.

**Attempts (history, details in the report).** 1 embedded-preview RAW (Sep-Oct; kept for grid and Fit). 2 LiveGPU editor (Oct 18-19; RGBA8, tone duplicated in GLSL, partial auto stays on CPU). 3 camera-JPEG detail path (Oct 20; rejected: "still only the embedded JPEG"). 4 sensor develop fitted to the JPEG (Oct 21; colour casts; still mode 0). 5 pic-strata (outside the repo; rejected, colour came from the JPEG). 6 diagnostic harness (`raw_quality.rs`, mode 1). 7 `nef_scene` V2 (default since `fd505c56`; colour never independently accepted). 8 render pipeline project (merged; 16-bit hand-off, non-Nikon develop, cancellation not done). 9 parked: RAW editor performance (`13ed88b8`), 30, 36.

**Root causes.** (a) The goal switched between "match Nikon's JPEG" and "real RAW develop", each judged by the other's standard. (b) No RAW source module: an implicit size test, copied for local and remote, errors lose their type, no fallback. (c) The develop is 8-bit before the recipe and has its own auto exposure; WB/exposure edits cannot reach sensor data. (d) The look depends on size (Fit = camera JPEG, 1:1/Edit/Export = `nef_scene`). (e) Only Nikon is developed; other RAW edits/exports at embedded-preview size. (f) Diagnostic modes 0/1 in production code; `docs/guides/nef-edit-export.md` and the `nef_scene.rs` header contradict the default. (g) Tone in CPU and GLSL, parity held by "force CPU" exceptions and ignored display tests.

**Constraints kept.** Embedded JPEG for the grid and unedited Fit (owner, 2026-11-27); `apply_recipe` stays the single chokepoint; rawler stays (LGPL, vendored, `PIC-PATCH.md`); ideas only from darktable/RawTherapee/LibRaw, no code copied; candidate E (GPU export) stays closed.

**Before any code.** Baselines: Z 5 Lossless, Z 5 II HE★, D800, one non-Nikon RAW; live-app `PICASA_TRACE` timings (Fit, Fit→1:1, editor open, slider frame), `bench_lightbox_large_images`, the export benchmark; ΔE against darktable-cli/rawtherapee-cli neutral renders (Lossless files only).

**Second opinion (2026-12-05, [`docs/deep-research-gpt-RAW.report.md`](../deep-research-gpt-RAW.report.md)).** Adopted:
- High-bit is foundation, not last: 45 now produces an f32 scene-linear image with an explicit colour space; nothing new may end at RGBA8. 47 only removes the one 8-bit compatibility adapter and moves LiveGPU to RGBA16F.
- Processing order: decode → black/white normalisation → raw defects and highlight reconstruction (before demosaic) → demosaic → camera profile / chromatic adaptation → scene-linear exposure and user WB → base look → output transform; 8-bit only at display/JPEG output.
- Camera-profile abstraction (DNG-style dual illuminant / forward matrices), not a generalised Nikon matrix.
- 44's outcome distinguishes unsupported compression, unsupported camera mode, malformed, decoder failure and cancelled. Camera recognition and compression support are separate capabilities (rawler knows `NIKON Z5_2` but not HE★).
- darktable/RawTherapee renders are diagnostics, not ground truth. Acceptance: decoder samples, colour targets (ColorChecker ΔE2000, if the owner has one), clipped-highlight fixtures, PIC-against-PIC preview/export parity, gradient banding, unsupported-vs-corrupt classification.
- Cache keys include decoder/backend version, RAW-processing version and camera profile; slider changes never re-demosaic; preview and export run the same stage graph at different resolutions.
- Performance gates relative to a recorded baseline: unedited grid/Fit p95 ≤ 5 % slower; cached slider frame p95 < 16.7 ms GPU / < 33 ms CPU; bounded peak memory (24 MP f32 RGB ≈ 294 MB, so tile or half-size, never several full f32 frames).

Not verified (one web search each, 2026-12-05): the report's "LibRaw 202611 snapshot decodes Nikon HE/HE★ for Z6 III, Z8, Z9, Zf (not Z5 II)" (libraw.org still lists 0.22.3, "Z6-III (no HE/HE* support)"; FastRawViewer 2.0.9 decodes HE/HE★ for Z8, Z9, Zf, Z6_3); and "Adobe lists Z5 II HE as unsupported" (found only a platform restriction for Windows ARM / Android). Local LibRaw is 0.22.3. HE★ backend options to evaluate before choosing (research, legal review, not code): newer LibRaw, Nikon NEF/NRW Image SDK (does it expose CFA data? redistribution?), intoPIX TicoRAW SDK (commercial). Until then: typed unsupported + full-size embedded JPEG.

**Open questions for the owner.** Which candidate first (recommended 44, then 45); whether to reopen the old GPU/RAW GitHub issues (not done); whether a ColorChecker (or similar target) and Z 5 II Lossless/HE/HE★ test shots are available; whether proprietary HE★ SDKs are acceptable at all.

### Compare Sync between photos of different sizes (fixed 2026-12-05, branch `feature/compare-mode`)
Owner report: "sync: not working". Reproduced on the live app (Xvfb, GUI-harness library, `PIC_SCROLL_TRACE`): with Sync on, Ctrl+wheel on landscape.jpg (1200×700) left portrait.jpg (600×900) at Fit, while 1:1 did sync and two 960×640 photos synced. Cause: a synced manual zoom copied the **native** scale (0.58 of the landscape's pixels), which is below the portrait's Fit (0.89), so it showed Fit; above Fit the two photos were magnified by different amounts. Not a candidate 40 regression (the old adapter copied the native scale too). Fix: `Zoom::Scale` is now a multiple of the pane's own Fit, like the normalised centre; `Zoom::from_native` / `Zoom::native` convert at the adapter (`current_view`, `apply_zoom`). 1:1 stays true 1:1 in both panes. Test `a_synced_zoom_means_the_same_magnification_in_photos_of_different_sizes` (red first); Compare unit tests 35, the Compare display test and the `zoom_slider` tests pass; the live check now shows the portrait following the landscape's zoom.

### Compare double-click with Sync (owner, 2026-12-05, branch `feature/compare-mode`)
Owner: "sync = both pane zoom, no sync current behaviour"; only the Sync toggle counts. With Sync on (browsing pairs) a double-click on a photo zooms it between Fit and 100% at the pointer and the other photo follows through its own zoom report; Compare stays side by side. With Sync off a double-click still shows that photo alone (unchanged). **Follow-up (owner, same day):** a live trace of the owner's session showed every double-click reaching Compare; the "works now and then" was a pin: pinned, the double-click went to the one-photo view while Sync looked pressed but was greyed out. Owner's choice: the Sync button decides, pinned or not, and stays clickable while pinned (`CompareLayout::sync_enabled` removed). A pin still syncs Ctrl+wheel, keys and 1:1 as before. Trace lines added: `PIC_COMPARE_TRACE press` (click count, side, on the photo, `double_click_zooms`) and `double_click ... one_photo_alone`.

**Esc / mouse Back step back one layer (owner, 2026-12-05).** Esc, Backspace and mouse Back in Compare now send `KeyCommand::CompareBack` (Shift+C and Done still close at once). `CompareSession::back()` decides: zoomed panes (1:1, slider, Ctrl+wheel; both when synced) go back to Fit and Compare stays; then one photo alone goes back to the pair; then Compare closes. A view still waiting for a load is dropped with the zoom. Tests: `escape_steps_back_from_a_zoom_then_one_photo_then_closes` (session), `key_dispatch` table, and the Compare display test. Live check: Esc and mouse Back from synced 1:1 return to the Fit pair, a second press closes. Trace: `PIC_COMPARE_TRACE back Fit(..)|Pair(..)|Close`. Pinned zoom sync for Ctrl+wheel, keys and 1:1 is unchanged. Decision: `CompareSession::double_click_zooms` (test `a_double_click_zooms_only_with_the_sync_toggle_on`, red first); the display test asserts both zooms with Sync on and the one-photo view with Sync off and pinned (red first). Live trace (`PIC_SCROLL_TRACE`, Xvfb): Sync on, double-click → both panes 1:1 (`double_click side=0 zoom=1:1 sync=on`), again → both Fit; Sync off → "Photo 1 of 2" alone.

### Compare Mode UI refinement (2026-12-05, branch `feature/compare-mode`)
Owner's brief: a targeted visual pass on the existing chrome, no layout, sync or render change. Done: the active pane's full accent outline is gone; its header gets a light accent tint and a 2 px accent underline (theme named colours only). File names keep their place but are smaller, normal weight and muted, middle-ellipsised, with the full name as a tooltip. Promote, Compare, Sync and Done are flat (`.flat`) buttons; the first three carry `adw::ButtonContent` icons (`object-flip-horizontal-symbolic`, `view-dual-symbolic`, and a new Lucide link icon `compare-sync-symbolic` in `resources/custom-icons/` and `icons/`, since Adwaita's `insert-link-symbolic` is not a link) and tooltips that say what each does. A pressed toggle is tinted with the accent. Promote is insensitive while browsing pairs (it did nothing there); Sync stays insensitive while a reference is locked; nothing is hidden, so the bar never shifts. Labels kept as the owner's mockup (Promote, Compare, Sync). The pin is unchanged.

*Checks:* `cargo check` clean; Compare unit tests 34 pass; display test `compare_opens_steps_promotes_and_returns_to_the_gallery` passes; owner script: the same 8 pre-existing hits. Before/after screenshots (default theme and PIC-Dark, paired and pinned) from the live app on a private Xvfb display with the GUI-harness library: `reports/compare-ui-shots/before-after.png` (gitignored). Seen but pre-existing, not touched: a stray mark after the position text ("Candidate 1 of 1") in the before shots too.

### 40 · Compare view sync (merged with 38)
Owner: approved in principle as a change separate from 39; test seams agreed 2026-12-05: `view_reported` and the `pane_ready` ticket (pure session), no new display test.

**Decisions (agent, closest to today's behaviour):**
- The session holds each pane's load (`Open.loading`, the generation it started at): `load_started`, `is_loading` (only while that generation is current, so a step, a pixel change or a role swap makes it stale with no adapter bookkeeping), `pane_ready` (the waiting view once, `None` for Fit or a stale load) and `take_over` (the slider, 1:1 or the user's zoom wins over the waiting view). The adapter's per-side `loading` tickets are gone, and with them the three hand-written "clear the waiting view" copies and the pin swap's ticket clearing.
- `view_reported(pane, view, ViewReport::{Zoomed, Panned}) -> Option<Vec<ViewCommand>>`: `None` for a loading pane's Fit layout or pan and for a pan of an inactive pane; otherwise the view is the pane's and `view_changed` returns the followers' commands: `ZoomAtPointer { pane, zoom }` after a zoom, else `Apply { pane, view, ticket }`. The slider calls `view_changed` directly (it never reports back).
- The queued re-centre after a zoom now asks `CompareSession::is_current(ticket)` instead of comparing the viewer's photo id, so a pixel change also cancels it (the reload re-applies the view when ready).
- The echo guard (`syncing`, set while the adapter moves a pane) stays in the adapter: it is GTK re-entrancy, not a sync rule. A ready report for a pane that was not loading no longer reports the active pane's zoom again (it was a repeat of the same values).

*Checks (2026-12-05):* each new session test was seen red first, apart from the ones noted: `a_ready_pane_takes_the_view_waiting_for_it_once`; `a_waiting_view_never_lands_on_a_pane_that_moved_on` (red on `take_over`; its step and swap cases passed at once through the per-pane generation); `only_the_users_own_zoom_and_pan_count`; `a_synced_pane_follows_a_zoom_at_the_pointer_and_a_pan_by_its_view` (green at once: `view_changed` was written in the previous slice for its return type). `cargo check --locked` and `--tests` (only the pre-existing `bounds` warning); Compare unit tests 34 pass; display test `compare_opens_steps_promotes_and_returns_to_the_gallery` (Xvfb, cairo) passes, now driving the load through `load_started`. Owner script: the same 8 pre-existing hits. No manual GUI check yet (sync at 1:1 between photos of different sizes is still the untested case from 38).

### 39 · Compare layout (merged with 38)
Committed as `c41aff24` (not pushed). Owner's brief (2026-12-05): `CompareSession` owns the logical sides, roles, pin states, active pane, solo/paired state and the last-pair restore, and returns one `CompareLayout`; `CompareWidgets` draws it and keeps the GTK presentation (CSS, hover, styling). No visible change. RAW decoding, caching, prefetch, rendering and `ViewerPane` untouched.

**Decisions (agent, closest to today's behaviour):**
- `Side` (Left, Right) is a session concept. `Open.flipped` (the reference is on the right) replaces the adapter's `flipped`; `swap_roles` flips it, since the photos stay on their sides. `CompareSession::pane_at(Side)` and `side_of(Pane)` are the one mapping (unflipped while closed).
- "Pairs start on the left" is one rule, `Open::pair_on_the_left`, used by the paired step and by removal; going back from one pane shown alone keeps today's slightly different condition (any reload, inline in `toggle_solo`). It was copied three times in the adapter.
- The last pair moved into the session: `close` records the (left, right) photos, `library_switched` forgets them, `open` (and so `open_on_view`) resumes them when the anchor is one of them. A removal that closes Compare records nothing, as before.
- `CompareLayout { sides: [SideLayout; 2], active, position, pinned, sync_enabled }`, `SideLayout { pane, photo, role, pinned, visible }`. Role and position are plain text ("Reference", "Photos 1 and 2 of 5"), so they are unit-tested; the file-name/marks title stays in the adapter (it needs the `PhotoObject`).
- `candidate_position` is test-only now. The adapter keeps its per-side load tickets, sync flags and wheel state (candidate 40's ground).

*Checks (2026-12-05):* `cargo check --locked` and `--tests` (only the pre-existing `infobar.rs` `bounds` warning). `compare_session` 25 pass, 6 new, written first and red (did not compile): `a_layout_starts_paired_with_the_reference_on_the_left`, `pinning_the_right_side_swaps_roles_without_moving_photos`, `pairs_start_on_the_left_again_after_a_pin_on_the_right`, `removing_a_shown_photo_after_a_pin_on_the_right_repairs_on_the_left`, `one_pane_alone_hides_the_other_and_counts_its_photo`, `reopening_on_a_photo_of_the_last_pair_shows_it_on_the_same_sides`. `compare_widgets` unit test passes; display test `compare_opens_steps_promotes_and_returns_to_the_gallery` (Xvfb, cairo) passes. `scripts/check-presentation-owners.sh`: the same 8 pre-existing hits. Both files rustfmt-clean. No manual GUI check yet.

### 38 · Compare Mode (merged, started 2026-12-04)
Proposal: [`compare-mode-proposal.md`](compare-mode-proposal.md). The owner approved it in principle on 2026-12-04 and authorised Stage 0 and Stage 1 only. Stage 1 is a behaviour-neutral refactor with no visible change.

**Decisions (owner, 2026-12-04):**
- Compare uses only the selected photos. Promoting a candidate swaps it with the reference.
- V1 has no entry from the open viewer and no editor access from Compare.
- Two panes only, with sync zoom and pan on by default. Compare is a transient session that is never restored on restart.
- Both panes share one 320 MiB budget for retained full-size pixels.
- Compare reuses the existing photo commands (marks, photo change) and the single render chokepoint.
- Tab keeps normal GTK keyboard accessibility. Compare does not take it for switching panes.
- Generations: each pane has its own load generation, and the Compare session has its own id. Changing the candidate must not invalidate the reference pane's rendering.

**Decided during Stage 1 (agent, recorded here):**
- `ViewerPane` (`src/lightbox/pane.rs`, `include!`d like the other lightbox parts) is one photo surface: the picture, its viewport, the RAW spinner, the offline/corrupt badges and notice, zoom/1:1/pan state, the native texture, the zoom-render debounce and lease, its own load generation and decode lease, and a handle to the display texture cache. `ViewerPane::new(host, photos, index, cache)` adds its widgets to the host overlay in the old order and installs the pan drag, the pointer tracker, the grab cursor and the viewport centring anchors. The `Lightbox` owns one pane and keeps the chrome: backdrop, navigation list, keys, wheel, close fade, opening transition, handoff, context menu and resize tick.
- The decode and render functions stay free functions that take the pane's parts as arguments (no second render path). Only the functions that touch process-wide viewer state take the pane's id (`ViewerPaneId`): `show_photo`, `ensure_zoom_texture` and `start_zoom_texture`.
- Foreground decode: `VIEWER_FOREGROUND_GENERATION` (one atomic) became a per-pane registry (`viewer_foreground_set` / `viewer_foreground_finish` / `viewer_foreground_pending`). Prefetch waits while **any** pane has a foreground decode outstanding. With one pane this is the old rule exactly.
- Retained pixels (`VIEWER_RETAIN`): one front entry and one slot per pane. Ownership is still the request id, and ids are never reused, so a request can only publish or take for its own pane. The 320 MiB limit applies to the total across panes. A publish that would exceed it is skipped; another pane's pixels are never evicted. `release_viewer_full_decode(pane)` drops only that pane's pixels. With one pane every path behaves as before.
- Not counted in the retention budget (unchanged, listed for Compare's memory plan): transient decode buffers on the worker (up to 3 at once, the decode gate), each pane's display-sized GPU textures and its `native_texture` (1:1), and the display texture cache (32 entries / 256 MiB per cache; one cache today, shared by handle).

**Stage 1 checks (2026-12-04):** `cargo check --locked` and `--tests` (no new warnings); `lightbox` unit tests (32 pass), `thumbnail::tests` (12 pass), the retention tests and the new `panes_keep_their_own_pixels_within_one_shared_budget` and `prefetch_waits_while_any_pane_has_a_foreground_decode` (the second written test-first, red then green); display test `lightbox_one_to_one_recipe_refresh_preserves_panned_viewport` (Xvfb) passes; `scripts/check-presentation-owners.sh` shows the same 8 hits as `main` (7 in `window/open_files.rs`, 1 in `window/build.rs:3345`), none in touched files. No benchmark run.

**Stage 1 review (owner's conditions, 2026-12-04).** Owner: Stage 1 conditionally approved; no merge to `main` until all of Compare Mode is done; work continues on `feature/compare-mode`.
- *Foreground registry cleanup.* Every `viewer_foreground_set(pane, generation)` in `show_photo` is followed by a claim and a `spawn_local` future that always calls `viewer_foreground_finish(pane, generation)`, on the stale path (cancelled lease, newer generation, changed file, viewer closed) and before the success/error match (decode failure). The future always resolves: every worker path sends a result (cancelled at the gate, cancelled before decode, cancelled during decode or render, thread spawn failure, success). Cache hit, offline and corrupt photos set the pane to 0. An entry therefore lives only while its decode runs, which is the old atomic's rule. A non-cancellable stage (e.g. a RAW develop) can hold it until that decode ends, the same as on `main`. A dropped pane cannot leave an entry behind for good, because its in-flight future still finishes; Compare's adapter (Stage 4) will still call `release_viewer_full_decode(pane)` when it leaves.
- *Before/after check* (Xvfb, cairo, test binaries of `main` `e31f36cf` and the branch, alternating, 3 runs each; 6780×3290 RGB PNG and 8 local Nikon NEFs copied to the scratchpad; `bench_lightbox_large_images` scenarios). Medians, main → branch: cold Fit open 346 → 346 ms; Fit → 1:1 26 → 26 ms (retention `publish` then `take_native` on both); rapid NEF navigation 2810 → 2809 ms total, present median 17 → 17 ms (max 41 / 39); peak RSS 211/311/235 MB on both. Close during an active decode: 2 discarded results, 0 drop threads, RSS after close 116-117 MB on both. The rapid scenario waits for `viewer_foreground_pending()` to clear after the last photo, and it did on every run. No regression.

**Stage 2 (2026-12-04, branch `feature/compare-mode`): pure `CompareSession`** (`src/window/compare_session.rs`, no GTK, no caller yet; `#[cfg_attr(not(test), allow(dead_code))]` until the Stage 4 adapter). Decided by the agent:
- Opening: the reference is the gallery anchor when it is selected, else the first selected photo. The candidates are the rest in gallery order, starting with the one after the reference (or the last one before it). Duplicates are ignored. Fewer than two distinct photos, or Compare already open, refuses.
- Navigation stops at the ends, like the viewer. Promote swaps the reference with the current candidate in place. Views and the active pane stay with the panes. The active pane starts on the reference.
- Views: zoom (`Fit` / `OneToOne` / native `Scale`) plus the image point at the viewport centre, normalised 0..1, so sync means the same place in photos of different sizes. Sync is on by default. Turning it off keeps each pane's view; turning it on gives both panes the active pane's view. A candidate change keeps the view (culling inspects the same spot).
- Staleness: every open gets a new `CompareSessionId`, and each pane has a generation that moves only when that pane's photo or its pixels change (navigation, promote, `photo_changed`, removal). View changes never move it. `PaneTicket` plus `is_current` drop stale results; nothing from a closed or earlier session is ever current.
- Removal: a removed candidate gives way to the next one (or the previous one at the end); a removed reference is replaced by the current candidate. With fewer than two photos left Compare closes, and the removed photos and anchor are dropped from the return selection. A library switch ends Compare without restoring anything. Escape returns the selection, anchor and scroll value.
- Checks: 13 table/unit tests pass (`cargo test --locked compare_session`), `cargo check` has no new warnings. Tests were written with the module, not red-first.

**Stages 3-6 (2026-12-04, branch `feature/compare-mode`).** The owner asked for the rest of the feature to be finished without stopping between stages, with the agent making the open decisions. They are recorded here for review.

*Decided by the agent:*
- **Compare is a cover over the gallery, not a `main_stack` page** (the proposal said `Page::Compare`). Its root is an overlay on `gallery_surface` under the viewer and the viewer's Properties panel. `FrontSurface::attach_compare` makes its visibility a fourth front input (`compare_shown`), and `front()` puts `Front::Compare` over Photos and Library below the viewer. Why: a page change fires the History/filter `refresh_grid` on return to "photos" (`build.rs` page handler), leaves Immersive Mode and ends workspace sessions. With a cover the gallery stays as it was, so Escape usually has nothing to restore. `GalleryReturn` is still applied when a rebuild or removal changed the selection.
- **Each pane is an embedded `Lightbox`** holding exactly one photo, not a bare `ViewerPane`. Decode, recipes, RAW policy, Fit/1:1/zoom/pan, resize and retention are the viewer's own paths, with no second path. `Lightbox` gained `set_embedded_close_handler` (close requests go to Compare; a click beside the photo no longer closes), `set_photo_ready_handler` (once per open, after the first decode or failure), `viewport_center` / `set_viewport_center` / `set_pan_handler` (normalised 0..1, `normalised_center` tested), `is_one_to_one` and `use_backdrop_of`. Neighbour prefetch does nothing for one photo; candidate stepping has no prefetch in V1.
- **Sync** propagates only from the active pane. A click or a zoom (Ctrl+wheel, keys, 1:1) in a pane makes it active. While a pane loads, its own zoom and pan reports are ignored until it is ready, then it takes the session's view; a user zoom during the load wins.
- **Mirrors**: the viewer and Compare are one "photo view" to `FrontMirrors` (`FrontState::photo_view_shown`, `FrontChange::photo_view_changed`). The InfoBar shows the active pane's photo (`show_lightbox_photo`), Properties use the viewer's panel (`PropertiesSurface::Lightbox`), the metadata panel steps aside. The slider is in Photo mode for `Front::Compare` and drives the active pane; the 1:1 button and Space act on it.
- **Keys** (`compare_keys`): C (plain, gallery only) opens; Escape, Backspace and mouse Back close; Left/Right step the candidate; Up/Down and modified arrows are consumed; P promote, L sync, A switch pane; Space 1:1; digits rate the active photo; Tab stays GTK focus.
- **Pin and wheel browsing** (owner request, 2026-12-04, after Stage 6): each side has a pin (`view-pin-symbolic`, top right of its header). The pinned side holds the reference; pinning the other side calls `CompareSession::swap_roles`, which makes that photo the reference where it stands. Nothing reloads; views and the active pane follow their photos; both tickets go stale. The adapter maps panes to sides with `flipped`. A pinned side cannot be unpinned. Plain wheel or touchpad scroll over the unpinned side steps the candidate: one notch, or about 60 px of touchpad travel, a step; down or right is next. Ctrl+wheel still zooms. Tests: `swapping_roles_pins_the_candidate_without_reloading` (red first) and the extended display test.
- **Pairs and one-photo Compare** (owner request, 2026-12-04): Compare opens unpinned. A step (wheel over either side, Left/Right) moves both panes to the next pair; an odd end shows the last two (`CompareSession::step_pair`; `pin`, `unpin`, `is_paired`, `pair_position`; the session keeps every browsed photo in gallery order and rebuilds the candidates from it). Pinning keeps that side; unpinning goes back to pairs, from the photos shown. Promote means nothing while unpinned. With one photo selected, `CompareSession::open_on_view` browses the whole gallery view (`Gallery::photo_objects`) and Escape returns the one-photo selection. Compare is now a regular InfoBar photo action (entry 13, `COMPARE_ACTION`, placed after Collage; saved orders and visibility migrate like Draw), and it is still in the selection strip. It is disabled over the viewer, Compare itself, the date overview and Collage (`InfoBarPresentation::compare_enabled`). Tests: `unpinned_steps_move_pairs_and_a_pin_keeps_one_photo`, `one_photo_browses_the_whole_view_and_returns_its_selection`, `compare_defaults_beside_collage_and_migrates_into_saved_preferences`, `compare_needs_a_gallery_photo` (each red first), and the extended display test. Not run: the ignored InfoBar responsive display test, whose width table may shift by one button.
- **From the viewer, and closing again** (owner request, 2026-12-04): C or the InfoBar button over the viewer opens Compare on the viewer's photo, browsing `Lightbox::photos()` (`CompareWidgets::open_from_viewer`); the viewer closes underneath. `GalleryReturn::viewer` (`CompareSession::return_to_viewer`) makes the restore hook reopen the viewer on the anchor from `Gallery::photo_objects()`, so a viewer opened from another source (date browser, opened files) comes back on the gallery's list, or not at all when the anchor is not in it. C and the button close Compare while it is open; the button is enabled over the viewer and Compare (`compare_enabled`). After unpinning, the next pair continues from the browsed photo (`resume_from`), not from the pinned one. Tests: `compare_from_the_viewer_returns_to_the_viewer`, the extended `unpinned_steps_move_pairs_and_a_pin_keeps_one_photo`, `compare_keys`, `compare_needs_a_gallery_photo` (each red first).
- **Owner test fixes** (2026-12-04): Escape from a Compare opened in the viewer reopens the viewer on the photo last selected (active) in Compare, and the gallery selects it (`CompareSession::close`). A wheel step within 120 ms of the last (`WHEEL_PAUSE_MS`, event time) is swallowed: the trace showed one flick sending two notches 8 ms apart, so a pair (161_Sunflower) was replaced before it drew. Tests: `compare_from_the_viewer_returns_to_the_viewer` and the display test's flick case (red first).
- **Viewer return, owner retest** (2026-12-04): the trace showed a Compare opened from the viewer closing to the gallery: the return looked the photo up in `Gallery::photo_objects()` and gave up when it was not found. Compare now keeps the list it browsed and reopens the viewer on it through a `reopen_viewer` hook (`CompareWidgets::leave`; `PIC_COMPARE_TRACE close` line). The side the wheel scrolls becomes the active (current) photo, so the viewer comes back on the photo being browsed, not the pinned one. Test: the display test's viewer case (red first).
- **Close returns where Compare started** (owner decision, 2026-12-04, replacing a briefer "always the viewer"): closing Compare (Esc, C, the button, double-click) returns on the current (active) photo to the viewer when Compare opened there, else to the gallery; a gallery selection of several is kept, a one-photo selection moves to the current photo (`CompareSession::close`, `from_viewer`). Removal down to one photo and `end()` still return without the viewer. `PIC_COMPARE_TRACE open from_viewer=` logs each open. Tests: `escape_returns_the_gallery_selection_and_scroll` (red first) and the display test.
- **Shift+C and same sides on reopen** (owner request, 2026-12-04): the shortcut is Shift+C in the gallery, the viewer and Compare; plain C clashed with typing a search (`compare_keys`). Reopening Compare on a photo of the last pair shown puts that pair back on the same sides, with that photo current (`CompareWidgets::last_pair`, `resume_pair`; `CompareSession::show_pair`). Tests: `compare_keys` and the display test's reopen case (red first).
- **Viewer Esc back to Compare once** (owner decision, 2026-12-04): after Compare hands over to the viewer (a Compare opened from the viewer closes), the viewer's next close request reopens Compare on its photo (same pair via `resume_pair`), and that Compare returns to the grid, so Esc alone always gets out. New `Lightbox::intercept_next_close` (one-shot; dropped by `close` and by the next `open`); `CompareWidgets::back_to_compare_once`. Test: the display test's viewer case (red first).
- **Owner retest fixes** (2026-12-04, replacing parts of the three entries above):
  - *Esc always ends in the grid.* `CompareSession::close` never returns to the viewer, even for a Compare opened there; the grid selects the current (active) photo. The viewer-return code (`reopen_viewer` hook, `back_to_compare_once`, `Lightbox::intercept_next_close`, `GalleryReturn::viewer`, the adapter's `order`) is removed; `return_to_viewer` is now `opened_from_viewer`. Test: `compare_from_the_viewer_returns_to_the_grid` (red first) and the display test's viewer case.
  - *The return centres the current tile.* Compare's `restore` hook (`build.rs`) uses the new `Gallery::return_to_photo_centered` (`grid/selection.rs`), the viewer's return path without its "a tile already on screen stays where it is" rule, and no longer focuses the gallery container first (GTK then picked the first tile). Checked by hand only.
  - *Double-click zooms, never closes.* A primary double-click on a pane's photo is Compare's (capture gesture): that pane becomes active and goes Fit to 1:1, or back to Fit. An embedded `Lightbox` ignores double-clicks (`impl.rs`), since claiming the click in Compare's gesture did not always stop it reaching the pane (trace: zoom to Fit, then close).
  - *Sync follows the pin, plus a toggle.* Pinned: zoom and pan always sync (pinning gives both panes the active pane's view). Unpinned: each pane zooms alone unless the Sync toggle (button, L; off on every open; greyed out while pinned) is on. A new pair opens at Fit. `CompareSession::set_sync_unpinned`; `set_sync` is gone. Test: `views_sync_only_while_a_side_is_pinned` (red first) and the display test (double-click pinned, unpinned, with Sync).
- **One photo alone and the Compare toggle** (owner request, 2026-12-04, replacing *Double-click zooms* above): a double-click on a pane shows that photo alone, filling Compare, and decodes it again at the new size (`refresh_once_resized`). There the wheel and Left/Right step one photo at a time (`CompareSession::step_solo`; pinned, the locked photo is skipped). A second double-click returns side by side on the pair holding that photo (`toggle_solo`; a hidden pane that changed reloads then). The Compare toggle beside Promote pins the active side, or unpins. A synced pane zooms at the same screen spot: the source pane's zoom pointer is copied before the zoom (`Lightbox::zoom_pointer` / `set_zoom_pointer`), and a zoom made during a load is no longer dropped. Tests: `a_solo_pane_steps_one_photo_at_a_time_and_returns_to_its_pair` (red first) and the display test.
- **Bug pass** (2026-12-04, each red first unless noted): the slider's centre click over Compare sets the active pane to 100% instead of resetting the hidden gallery's thumbnail size, and the slider's photo-zoom source follows the front surface (checked by compile and the `zoom_slider` tests only); photo changes reach every photo Compare browses, not only the two shown (`photo_objects`; display test); removing a shown photo while browsing pairs re-pairs in place in gallery order, and a multi-photo removal that closes Compare drops the rest from the return (`removing_a_shown_photo_while_pairing_repairs_in_place`); every `end()` (library or gallery switch) forgets the last pair (display test); `apply_view`'s queued re-centre skips a pane that has moved on to another photo (no reliable test seam: frame-clock ordering).
- **Entry points**: C and a Compare button (icon `view-dual-symbolic`, bundled) in the InfoBar's multi-selection strip. No photo-menu item in V1. Collage selection mode refuses.
- **Marks**: `MarkFront::Compare` targets only the anchor (the active photo).
- **Photo changes** (`photo_change_widgets`): Compare's photo objects get the new values (even after a gallery rebuild). Recipes and rotation reload the pane that shows the photo; trash and scanner removal drop it (close below two); marks, renames, tags and rescans rewrite the pane headers.
- **Leaving**: a sidebar destination change, a page change away from Photos/Library and a library switch end Compare without restoring; Escape, Done and double-click restore. File drops are refused over Compare (`accepts_drop`).
- **Theme**: `css/components/compare.css` (+8, named colours only: `@window_bg_color`, `@accent_bg_color`). The active pane has an accent outline, drawn above its children. Panes copy the main viewer's backdrop class on open.
- **Guard**: new owner rule `compare-session` (`CompareSession::` and `compare*.root().set_visible/is_visible` only in `compare_widgets.rs` / `compare_session.rs`), with 3 self-test cases.

*Checks (2026-12-04):* `cargo check --locked` (no warnings) and `--tests` (only the pre-existing `infobar.rs` `bounds` warning). Focused unit tests pass: `compare_session`, `compare_widgets`, `front_surface`, `key_dispatch` (incl. `compare_keys`, written red first), `zoom_slider`, `photo_marks` (Compare row red first), `photo_change`, `open_files`, `normalised_center`, `front_mirrors`, `infobar_presentation` (54), `lightbox` (33) and `retention` (3). One display test (Xvfb, cairo): `compare_opens_steps_promotes_and_returns_to_the_gallery` passes. `scripts/check-presentation-owners.sh`: the same 8 pre-existing hits; `--self-test` ok. `cargo fmt --check` is not clean on `main` either; the new production lines are rustfmt-formatted. **Not done:** the per-theme screenshot pass (`PIC_TEST_THEME`), the display tests for each gallery layout and for InfoBar/Properties following the active pane, and a manual check on real photos (sync at 1:1 between photos of different sizes, RAW). No benchmark run.

**Still single-viewer after Stage 1 (for Stage 2+):** neighbour prefetch (`PREFETCH_SOURCE`/`PREFETCH_CANCEL` thread-locals in `lightbox/render.rs`), resize tracking (`last_width`/`last_height` and the resize tick on the Lightbox root), the opening transition and close fade, the window's front surface, keys and zoom slider wiring (only the Lightbox), and `crate::window::dismiss_active_photo_context_menu` in the visibility handler.

### Pre-existing owner guard hits (recorded 2026-12-04, not part of Compare Mode)
`scripts/check-presentation-owners.sh` reports 8 hits on `main` (`e31f36cf`), identical before and after candidate 38. AGENTS.md lists only the 4 `session-state` hits in `window/open_files.rs`. Not fixed here (owner, 2026-12-04):
- `src/window/build.rs:3345` `[front-surface]` `&& lightbox.root.is_visible()`.
- `src/window/open_files.rs:395, 439, 441, 442, 617, 619, 620` `[session-state]`: session keys named in test setup outside `session_state.rs`.

### Render pipeline project (started 2026-11-27, branch `refactor/render-pipeline`)
Owner, 2026-11-27: 22, 25 and 29 are one project, "a proper CPU/GPU edit/export fix", including the lightbox for RAW. Report: [`architecture-review-2026-11-27-render-pipeline.html`](architecture-review-2026-11-27-render-pipeline.html). Nothing changed in code yet.

**Baseline (export benchmark, debug profile, scratch copies of the library under the scratchpad; real libraries untouched, sources fingerprinted unchanged, outputs byte-identical across worker counts).** Recipe: crop, 1.5° straighten, exposure, contrast, highlights/shadows, whites/blacks, temperature, saturation, vibrance, sharpen, clarity, grain, vignette; JPEG q92, max edge 3840, 12 cores.
- 11 × 12 MP JPEG: 816 ms/photo at 1 worker (decode 70, geometry 102, tone 287, encode 345); 435 ms/photo at 6 workers; 3000 ≈ 22 min.
- 8 × 36 MP Nikon D800 NEF (Work library): 3468 ms/photo at 1 worker (decode 1746 of which sensor develop 1262, geometry 316, tone 842, fit 227, encode 294); 1999 ms/photo at 6 workers, 5.4 GB peak; 3000 ≈ 100 min.
- Findings: JPEG export encodes with the `image` crate's encoder after a single-threaded `flatten_jpeg_alpha` (`edit/render.rs:1270-1312`), not TurboJPEG; geometry and tone run at full source size before `fit_max_edge`; tone already uses rayon and saturates the CPU at 4-6 workers; non-Nikon RAW exports use the embedded preview (`thumbnail/viewer.rs:1035`); the NEF develop is 16-bit but quantised to RGBA8 before the recipe; sharpen's σ is 1.1 output pixels, so the viewer at Fit and a full-size export differ; "neutral" is decided with 5 different epsilons.
- Owner, 2026-11-27: the embedded RAW preview for thumbnails and the viewer at Fit is deliberate (a sensor develop is too slow for the UI); keep it.
- **Fixed (uncommitted), NEF blown highlights turned magenta.** Owner's export of `DSC_8024.NEF` (Nikon Z 5, noir + all autos) showed the blown area outside the door as flat grey with white halos. Exporting the parts separately showed the sensor develop itself causes it (no recipe needed): `nef_scene::develop_scene_linear` multiplied saturated photosites by the red/blue WB gains, so a clipped (1,1,1) became (2.1,1,1.6), magenta; noir then mapped magenta to grey. New `clip_saturated_highlights` (`thumbnail/nef_scene.rs`) caps each balanced channel at the lowest balanced white level where the brightest sensor channel is above 0.90 (full at 0.98, smoothstep), so clipped areas are white and unclipped colours keep their headroom. Affects every NEF sensor develop: export, viewer 1:1, editor. Unit test `sensor_clipped_highlights_stay_neutral_after_white_balance`, red before ([2.1, 1.0, 1.6]), green after; re-export of DSC_8024 checked by eye (`errors/DSC_8024_edit_fixed.jpg`).

**Candidates (report labels):** A one render pipeline module (was 29), B scale-aware render (resize before tone for capped exports; effect radii in source units), C tone module (was 22), D developed source (preview vs sensor by purpose), E GPU render adapter outside the editor (speculative), F lightbox invalidation (was 25).

**Plan, one commit per stage:**
1. Baseline: done (above).
2. Export JPEG encode through TurboJPEG with the same EXIF and sRGB ICC; parallel alpha flatten. Check: PSNR against the old encoder, export metadata tests, benchmark. **Done (uncommitted)**: `save_jpeg_with_metadata` (`edit/render.rs`) encodes with TurboJPEG at 4:4:4 (the old `image` encoder wrote 4:4:4, measured; its docs say 4:2:2; a 4:2:2 trial dropped to 38-40 dB) and splices EXIF (APP1) and ICC (APP2 chunks) after JFIF in the old order (`insert_jpeg_metadata`); `flatten_jpeg_alpha` runs in parallel with the same formula. 12 MP JPEG album: encode median 342 → 59 ms; batch 8979 → 5611 ms at 1 worker, 4785 → 4095 ms at 6 workers (tone saturates the CPU there); 3000 photos ≈ 22 → 19 min. New files vs old: 45.0-45.6 dB PSNR, 1.5% larger, same segment order. `edit::export_batch`, `export_metadata`, `render` tests: 68 pass (EXIF dimensions/orientation/ICC, alpha matte).
3. A. Pixels byte-identical to the baseline outputs. **Done (uncommitted).** Decisions: `edit::render::render_decoded(image, rotation, recipe, &mut dyn RenderObserver) -> Option<RgbaImage>` owns the stage order (library rotation, geometry, tone, overlays); `RenderObserver` has `cancelled()` and `stage_done(stage, elapsed, image)`, both defaulted, `NoObserver` for plain callers; `apply_recipe`, `render_thumbnail`, `render_for_viewer`, `render_for_export` (observer `ExportTrace`, same `PIC_EXPORT stage=` names, `decode_rotate` still decode + rotation) and the lightbox worker (observer `ViewerRenderTrace`, same `stage=` lines, one "cancelled during render" error instead of five) all go through it. Deleted: the lightbox's `rotate_image`, collage's `DynamicImage` rotation (and its extra copy), the grid tile's inline rotation and its RAW aspect fix (`raw_display_dimensions`); the tile now calls `thumbnail_display::crop_raw_cached_preview` (its test moved there as `raw_crop_removes_letterbox_bars_on_either_sensor_axis`). Kept for C: the callers' `is_default()` gates. Kept for D: the RAW crop in `thumbnail_display`. Verified: 12 exports (11 JPEG album, DSC_8024 NEF with overlay, text and drawing) pixel-identical to the stage-2 outputs (ImageMagick AE 0); files differ only in the sRGB ICC header's creation time, which `lcms2::Profile::new_srgb()` stamps on every export (pre-existing). 121 unit tests in the touched modules pass; display tests (Xvfb, one process each) pass: `lightbox_one_to_one_recipe_refresh_preserves_panned_viewport`, `zoom_uses_scale_matched_edited_pixels_without_entering_one_to_one`, `one_to_one_waits_for_native_pixels`, `source_thumbnail_remains_until_jpeg_and_png_decode_handoffs_finish`, `changed_source_does_not_reuse_native_texture`, `offline_preview_uses_selected_thumbnail_cache_and_applies_rotation`.
4. B. User-visible: owner approves before/after screenshots and the PSNR against today's export. **Part 1 done (uncommitted), awaiting the owner's look check.** Decisions: the export fits to its size after geometry, not before it (a first try shrank before geometry: 1 px off in height on DSC_8024, a second resample for the last 2 px, Laplacian sharpness -20% from straightening at output size; rejected). `render_decoded_fitted(image, rotation, recipe, max_edge, observer)` shrinks right after geometry with the same `fit_max_edge`, so export dimensions are unchanged, then tone and overlays run at output size; `render_decoded` is it with 0. Only when `renders_the_same_when_shrunk(recipe)`: no sharpen, smooth or grain and not Disposable Film, Digicam Flash, Old Photo or Newspaper (sized in output pixels); those still render at full size, byte-for-byte as before (test `export_fits_after_geometry_only_when_the_recipe_allows_it`). `ExportJob.max_edge` (set by `export_job_to_inner`, 0 elsewhere) carries the size to `render_job`; `render_for_export` takes `max_edge`; Wallpaper and Print pass 0. New trace stage `PIC_EXPORT stage=prefit`. Measured (debug, 1 worker, tone-only recipe = the benchmark recipe without sharpen and grain): 8 D800 NEFs tone 3486 → 1153 ms, batch 21.3 → 19.2 s (decode is 13 s of it); DSC_8024 (autos, noir, overlay, text, drawing) 2.89 → 1.99 s; 12 MP JPEGs unchanged (their output is already under 3840). Same dimensions everywhere; PSNR against the old export 40.4-43.5 dB (NEFs), 38.8 dB (DSC_8024); sharpness unchanged (Laplacian std 0.0148 → 0.0149 on the worst NEF). Before/after files for the owner: `errors/stage-b/` (gitignored). **Part 2, export done (uncommitted), owner approved "yes all" 2026-11-27.** `RenderSize { source_long_edge, max_edge }` and `render_sized` replace `render_decoded_fitted`; the pipeline computes the scale (output pixels per source pixel) and `apply_tone_scaled` sizes the effects in source pixels: sharpen σ = 1.1 × scale (unsharp masking is linear, so this is the same boost at every photo frequency), smooth's window radius ⌊2 × scale⌋ with distances divided by scale, grain × scale (shrinking averages the noise), Newspaper blends its dots towards the 4×4 cell average as one output pixel covers up to two source pixels. Scale 1 runs the old code exactly. `renders_the_same_when_shrunk` is gone: every capped export now fits after geometry. Calibration on a 12 MP JPEG (ignored test `scaled_effects_match_a_full_size_render_shrunk`, PSNR against full size then shrink; old = effects in output pixels, as the viewer still renders today): sharpen 28-32 → 40-45 dB, smooth 35-40 → 47-56, grain 28-29 → 32-44, Old Photo 34 → 38-48, Newspaper 11 → 27-38. **Viewer and grid thumbnails: done.** `ViewerRequestKey.source_long_edge` (the photo's catalog long edge) feeds `render_sized` in the lightbox worker; `thumbnail_display` and the grid tile's RAW thumbnail pass theirs too, so sharpen, smooth, grain and Newspaper look the same at Fit, in thumbnails and in the export. Other callers (screensaver, collage, texture cache, editor CPU preview) still render at scale 1. Checked: `cargo check --all-targets`, 52 unit tests, display test `lightbox_one_to_one_recipe_refresh_preserves_panned_viewport`.
5. C. The 6 GL parity tests under Xvfb pass; CPU outputs identical except listed near-zero epsilon cases. **Done.** New `edit::tone` module (was candidate 22): `NEUTRAL_EPSILON` (0.0001; stored recipes have four decimals, so no stored value changes meaning), `is_neutral(recipe)` (tone only) used by `apply_tone_scaled`'s early return and by `EditRecipe::is_default` (which adds geometry and layers); `gpu_unsupported_reason(recipe) -> Option<&str>` replaces the body of `gpu_tone_supported` and `cpu_fallback_reason`, whose labels were wrong (it said "clarity" for recipes the shader draws); the fill/shadows/highlights gains, masks and weights, the contrast strength and the Auto Colour/Auto Contrast limits are Rust consts, and `with_glsl_constants` declares them in the main fragment shader after its `#version`/`#extension` lines, so the GLSL reads `TONE_*` names instead of copies. Auto Colour's limits stay f64 so the CPU result is bit-exact. Not moved: `GpuTone::is_neutral` (it tests the GPU's uniform values, a different type) and the other shader constants (filters, clarity, grain). Checked: 236 `edit::` unit tests, the 6 GL parity tests (Xvfb, Mesa software GL, one process each).
6. D. Measured on the Work NEFs: half-size develop for capped exports, 16-bit hand-off, other brands. **Done (half-size develop); the rest decided below.** `render_for_export` passes the export size and the recipe's output fraction (estimated from the catalog aspect, straighten and crop) to `thumbnail::decode_raw_source_for_export_sized`. A local Nikon NEF (scene renderer, mode 2) whose half-size develop still covers the export with 1.5× oversampling is developed by `nef_scene::develop_half`: rawler's superpixel demosaic (each 2×2 Bayer block one pixel, no interpolation) over the active area, the default crop at half scale as rawler does for superpixel images, then the same white balance, highlight clip, matrix and tone. Measured on 8 D800 NEFs (debug, 1 worker, tone-only recipe): at 2048 px 17.4 → 8.0 s, same dimensions, edge contrast -5.6%, 38.8 dB from the full develop; at 3000 px (1.2× oversampling, now excluded) 18.0 → 8.7 s but -5-10% edge contrast and 1 px shorter. `PIC_NEF_HALF_EXPORT=0` turns it off; `PIC_EXPORT_BENCH_MAX_EDGE` sets the benchmark size (both in `TRACING.md`). Decided, not done: other brands keep the embedded preview for export (the owner's library is Nikon; a rawler develop for them is a separate quality project); the 16-bit hand-off to tone (needs a 16-bit pipeline through `render_decoded`, large; the 8-bit quantisation is after the develop's own tone curve, so its banding risk is in strong exposure/shadow pushes only); cancellation inside the develop and moving the RAW thumbnail crop (thumbnails only, no gain for this project).
7. E, only if tone still dominates on a release build. **Closed 2026-11-27, not needed.** After B, tone no longer dominates: NEF exports are dominated by the sensor develop (13 of 19 s for 8 D800 NEFs at 3840 px; D halves it for small exports), and on 12 MP JPEGs tone is about 40% in the debug build (PIC's own code at opt-level 1, so less in release). A GPU export would need a widget-free GL context with readback on one thread against 6 CPU export workers. Reopen only with a release-build benchmark showing tone as the largest stage.
8. F, folded into D or E. **Closed 2026-11-27, no change:** D added no viewer work (export only) and E is closed, so nothing new needs invalidating; 25's finding stands (every gap between the 8 sites is guarded).

**Parity follow-up (branch `fix/render-parity`, 2026-11-27).** The renderers that decode the original now also size sharpen, smooth, grain and Newspaper in source pixels: the editor's CPU preview (`preview.rs`; the cached geometry remembers its base's long edge), collage export and the screensaver's original decode. They read the original's long edge with the new `thumbnail::source_long_edge` (file header of a local non-RAW file; `None` for RAW and remote files, which keep scale 1). Not changed, on purpose: the texture cache, the screensaver's cached preview and `photo_texture` render from thumbnail files only; reading the original there could block on a network share, and they have no catalog size. Checked: `cargo check --all-targets`, 145 unit tests (`edit::preview`, `edit::render`, `collage::render`, `screensaver`).

**Reproducible exports (branch `fix/export-icc-date`, 2026-11-27).** `export_srgb_profile` (`edit/render.rs`) writes a fixed creation date (2026-01-01) into the embedded sRGB profile's header instead of lcms2's current time, so the same export is byte-identical every time; lcms2 leaves the profile ID zero, so nothing else covers the date. Test `export_profile_has_a_fixed_date_and_stays_a_valid_srgb_profile`.

**Stale display test fixed (same branch, 2026-11-27).** `editor_toolbar_has_tool_tabs_and_sidebar_keeps_crop_workspace` (failing since before round four) had three stale expectations, no product bug: it compared the filter tile's content height (80) with its border-box size request (84; the `.filter-tile-preview` CSS border is 2 px), it expected five tabs without Draw, and it looked for the crop presets in the toolbar after they moved to the sidebar's Crop page. It now measures the border box, lists Draw and searches the sidebar. Passes (Xvfb).

**Project result (branch `refactor/render-pipeline`, not merged):** NEF highlight fix `39d0c9bc` (merged earlier), TurboJPEG encode `fb1ecc89`, A one render pipeline `dff0f506`, B fit after geometry `3b19ccf1` and source-pixel effects `9c3fae23`/`23a58355`, C tone module `a2d237f6`, D half-size NEF develop `a63134b0`.

Open owner decisions: a release-build benchmark (AGENTS.md: no `--release` unless asked); whether `editor-quality.yml`'s path filter should cover `src/lightbox/**` and `src/thumbnail/**`.

### Round four small fixes (merged 2026-11-27, merge `65b34d44` of `fix/round-four-small`)
Owner's plan: 27/28/26/25 as small bug fixes, not deepening refactors; 29 and 22 deferred to a GPU/editor export-speed project.

- **Pre-existing failing tests, triaged.** Both were stale tests, not product bugs. `offline_preview_uses_selected_thumbnail_cache_and_applies_rotation`: `e874db3b` removed the separate quality cache but kept its 160×120 expectations; now expects 60×80, the "no cached preview" state for a corrupt cache, and rewrites the cache before the crop step. `metadata_filters_actual_window_folder_album_and_layouts`: the explorer columns show only in ALL mode (every opening starts with individual filters, since `0c2b9055`); the test now presses ALL, waits, and turns it off again. Both pass.
- **27 · Export/Print targets: fixed.** Export of a library photo absent from the gallery's list did nothing (filtered out by the gallery objects); InfoBar Print of an outside-library photo printed nothing (looked up by id in the DB). One target rule now: `anchored_export_jobs` and `anchored_print_requests` (`photo_actions.rs`), used by the InfoBar Export and Print and by the context-menu Print. Tests `export_targets_the_selection_or_the_anchor_even_outside_the_gallery_list` and `print_targets_an_outside_photo_from_its_object`, red on the old logic, green after.
- **28 · Look choice and layer selection: fixed.** The four copies of the exclusive look rule agree; left as is. Bug: the Draw tab's index-based selection survived Undo/Redo/Reset, so a later stroke at that index showed as selected and a colour click recoloured it. `build_draw_panel` returns `forget_selection`, called from the editor's `sync_controls` (Undo, Redo, Reset, Reset adjustments). Overlay and text selections were already revalidated there (their panel syncs clamp). Display test `history_jump_drops_the_drawing_selection`, red without the call, green after.
- **26 · Editor opening phase: small gap fixed.** The two readiness checks differ on purpose (the viewer fade waits for a presented frame on the mapped page; the page crossfade cannot). Gap: "Preview worker stopped" on the current request left the stand-in up (layers hidden) and set no readiness flag; it now ends like a failed preview. Owner approved without a red test (hard to provoke); verified by `cargo check` and reading only.
- **25 · Lightbox front request: closed, no change** (owner, 2026-11-27). Every gap between the 8 sites is guarded, e.g. `remove_photo` skips the zoom-lease cancel but sets zoom 0, and the zoom render checks path, rotation and recipe itself.

**Verification (2026-11-27):** `cargo check --locked --all-targets` clean; `edit::` 232 and `window::` 238 unit tests pass. Display tests (Xvfb, one process each) 18/19 pass: all 11 `lightbox::offline_tests`, the draw test, `film_filter_labels_fit_compact_tiles`, both metadata panel tests, the onboarding tour, `closing_the_editor_returns_a_library_photo_to_the_viewer`, `edit_toggle_returns_an_outside_photo_to_the_viewer`. `editor_toolbar_has_tool_tabs_and_sidebar_keeps_crop_workspace` fails at `tile_picture.height() >= tile_min_height`, identically on `HEAD` `69402a2e` (pre-existing, not investigated).

**22 and 29 as small fixes (merged 2026-11-27, branch `fix/round-four-22`; owner: small fixes first, the export-speed project stays separate).**
- **22 · Tone stage.** GPU Auto Colour's neutral used `dot()` in the tone shader but the explicit `luma()` sum in the histogram pass (the CPU's order); the tone shader now uses `luma()` too (`live_gpu.rs`, `tonePixel`). Not seen red: `gtk_gl_area_matches_cpu_reference_at_native_pixel_size` (with its Auto Colour neutrals frame) passed before and after on Mesa software GL, since `dot` and the sum differ only when fused rounding lands on a half step, which depends on the driver. GPU grain's `min(uPhysicalScale, 1)` is deliberate (commented: source-scale grain must not become coarse screen noise at Fit); at 1:1 and in export the two agree, so left as is. Not done (owner decision, no workflow change): the GL parity tests still run only in `editor-quality.yml` on its own triggers.
- **29 · Render from a cached preview: closed, no change.** The review found the copies agree; small-fix scope only.

**Verification (2026-11-27):** `cargo check` clean; the 6 GL parity/renderer tests (Xvfb, `GSK_RENDERER=gl LIBGL_ALWAYS_SOFTWARE=1`, one process each) pass: native pixel size, geometry/crop/straighten, layer alpha and stacking, filter thumbnail cover, Fit minification, auto renderer validation.

### Issues #268 and #269 (merged 2026-11-27, branch `fix/issues-268-269`)
- **#269 · InfoBar hides unknown metadata.** `PhotoSummary::of` (`infobar_presentation.rs`) wrote "Unknown camera", "Unknown date", "Unknown" (dimensions) and "0 B"; an unknown fact is now an empty string, which the InfoBar already hides. The Properties panel still shows "Unknown" (out of the issue's scope). Unit test `photo_summary_handles_missing_metadata` updated; confirmed by the owner by hand.
- **#268 · A half-typed search survives the return to the grid.** Two gaps. (1) Closing the viewer after typing over it kept the query: the viewer's close preparation (`build.rs`) now calls `clear_search_after_result`, as picking a suggested photo does, so the grid returns on the viewed photo's folder. Display test `closing_the_viewer_clears_a_half_typed_search` (`immersive_tests.rs`), red before, green after. (2) After a click on a result tile focus left the search field, so Escape did nothing: new `KeyCommand::ClearSearch` (`key_dispatch.rs`, context `search_active`) after the viewer's Escape and before Immersive Mode, only when no text field has focus; `shortcuts.rs` emits the entry's `stop-search`. Table cases in `escape_closes_one_layer_at_a_time`. Clicking a tile and scrolling keeps the results (by design). `search_entry_slot` moved above the shortcuts include in `build.rs`.

**Verification (2026-11-27):** `cargo check` clean; `infobar::presentation` 6/6 and `key_dispatch` 5/5 unit tests pass; the display test above passes (Xvfb). Owner script: the 4 known `open_files.rs` hits plus `build.rs:3333` `[front-surface]`, both identical on `main` before this change. The Escape-after-tile-click path has no window test.

### 32-37 · Round five: suspected bugs as recorded 2026-11-28
Suspected bugs, read from code; reproduce each red first. Before/after diagrams are in the round-five report.
- **32:** "a drag is one undo step" is hand-written five times. Only `controls.rs` has the `EventControllerLegacy` release fallback, so Text/Overlays may leave `dragging` stuck and edits skip Undo (suspected). Draw width/opacity call `mutate` every tick (confirmed in code): one drag can push the rest of the history off the 100-step limit. `EditSession::mutate_active` runs with no open action.
- **33:** `InfoBar::current_photo` filters out photos from outside the library (confirmed in code), so InfoBar Export (`build.rs:4574`) and Print (`:4609`) can't reach their outside-photo branch, contrary to the v1.0.5 notes and candidate 27.
- **34 (parked by the owner 2026-11-28):** single-photo export rewrites the batch loop in `build.rs`; cancellation is found by `contains("cancelled")` (`build.rs:4409`), so a failure mentioning "cancelled" reads as "Export stopped" (suspected).
- **35-37:** see the report. 37 suspects "Remove from Library" (`availability.rs:216`) bypasses `PhotoChange::Trashed`.
- Not carded: typed settings (bookshelf background default differs, `settings.rs:1630` vs `:1678`); Print renders full size, then shrinks (`print.rs:388`).

### 37 · Remove from Library reports a Photo change (round five, 2026-11-28)
Owner: proceed only if the suspected stale-gallery or rollback problem reproduces; otherwise conclude round five.

- **Bug reproduced red.** "Remove from Library" in the unavailable-original dialog (`availability.rs`) wrote `db::set_trashed` and skipped the Photo change, so the photo stayed in the gallery (and the viewer and InfoBar) until the next rebuild; the availability refresh rebuilds the gallery only when a folder's availability changes. Display test `remove_from_library_takes_an_unavailable_photo_out_of_the_gallery` (`open_files.rs`; imported folder renamed away = unmounted drive): red (library `trashed = 1`, gallery still 2 tiles), green after.
- **Fix (owner decisions):** small fix only. The dialog takes the `PhotoActionContext` and, after `set_trashed`, says `photo_changed(PhotoChange::Trashed(&[id]))`, as Trash does. The "Photo file operations" module (rename, trash, remove returning a result) stays parked: the rename rollback suspicion was not reproduced (not tried). Owner rule `photo-trash`: `set_trashed` only in `photo_actions.rs`, `availability.rs` and `db`.
- **Verification:** `cargo check --locked --all-targets` clean; the display test above; owner script `--self-test` ok, check shows only the known hits. Not checked by hand.

**Round five concluded (2026-11-28):** 31-33 merged, 34-36 parked by the owner, 37 a small fix.

### 33 · Outside photo capabilities (round five, merged 2026-11-28)
Branch `refactor/outside-photo-capabilities` from `main` @ `2121f525`, fast-forwarded into `main` on the owner's "push merge". Next in order: 37 (34-36 parked by the owner).

**Decisions (2026-11-28, by the owner):**
1. One pure table: `PhotoKind { Library, Outside }` and `PhotoKind::capabilities() -> PhotoCapabilities` (marks, albums, rotate, edit, recipe, collage, export, print, file operations, Open in Folder) in `src/photo_capabilities.rs`, read by the context menu's hide list and the InfoBar's enabled state. The editor's Save Copy, the workspace session's routes and the other "is it outside" checks are behaviour, not permissions, and stay.
2. An outside photo may Edit (Save Copy), Draw, Export and Print; everything that writes the catalogue is off (Rotate too: `db::rotate_photo` needs a row).
3. `InfoBar::current_photo` stays library-only (its callers write the catalogue); `editable_photo` is renamed `shown_photo` (any kind) and Edit, Draw, Export and Print take it.
4. Tests: table tests + display test, red first.
5. Owner rule `outside-capabilities`: `is_outside_library()` only in `photo_capabilities.rs`, `photo_object.rs`, `open_files.rs` (makes outside photos), with 3 behaviour lines in ALLOW (`editor.rs` ×2, `build.rs` session record).

**Bug confirmed and fixed.** InfoBar Export and Print were disabled for an outside photo, and `current_photo` returned `None` for it, so candidate 27's outside branch was unreachable from the InfoBar. Display test `infobar_exports_and_prints_an_outside_photo` (`open_files.rs`): red on `main` ("Export must be on"), green after (Export opens the Export Photo dialog, Print is on, Rotate off). Print is not on the default InfoBar; its click (print dialog) is not run under Xvfb.

**Verification (2026-11-28):** `cargo check --locked --all-targets` clean; unit tests `photo_capabilities` 3, `infobar::` 12, `window::photo_actions` 4 pass. Display tests (Xvfb, one process each): all 16 `infobar::layout_tests`/`responsive_tests`/`open_files::window_tests` and all 9 `window::photo_actions_tests` pass. Owner script: `--self-test` ok (2 new cases); the check shows only the known `open_files.rs` session-state hits and `build.rs:3333` `[front-surface]`. Not checked by hand.

### 32 · Continuous edit (round five, merged 2026-11-28)
Branch `refactor/continuous-edit` from `main` @ `35c752bd`, fast-forwarded into `main` on the owner's "done push merge". Next in order: 33.

**Decisions (2026-11-28, by the owner):**
1. **Scope.** The editor's sliders: Adjust (`controls.rs`), Text size and opacity, Overlay opacity, and Draw width and opacity (they had one Undo step per tick). Text typing too (decision 4). Out of scope: the Text/Overlay X/Y offset spins (candidate 35; they can use `ContinuousEdit::type_change` + `settle` as a pause rule) and the canvas drags (`GestureDrag`, whose `drag-end` also runs when GTK cancels).
2. **Shape.** Pure `ContinuousEdit` (`press`, `change`, `type_change`, `settle -> Option<bool>`) against an `EditSession`, plus one GTK adapter `bind_scale(scale, session, ScaleHooks { syncing, enabled, snap, changed, settled, trace }, apply)` in the new `edit/continuous_edit.rs`. The adapter installs the press gesture, the capture-phase physical-release fallback (`EventControllerLegacy`, before only in `controls.rs`), a `cancel` handler and `value-changed`. Every panel's own `dragging` cell is gone.
3. **`mutate_active` with no open action opens one**, so a change after Undo, Redo or a lost release still reaches Undo (before: written to the recipe past the history). `end_action` now says whether it added a step.
4. **Typing** uses the same module; the 700 ms pause timer stays in `text_ui.rs` and calls `settle`.
5. **The Adjust detent** stays in `controls.rs` and is passed in as `snap` (applied only while held, as before).
6. **Tests** below; no merge before the owner's review.
7. **A cancelled or lost release keeps the value reached** and closes it as one step (no snap back).
8. `PICASA_TRACE` `PIC_EDIT slider_action_begin/end changed=` unchanged, still from the Adjust sliders only (`trace: true`).

**Bugs.** (a) Draw width/opacity: one Undo step per tick, so a single drag could push the earlier history off the 100-step limit (confirmed in code; table test `a_long_drag_keeps_the_earlier_history`). (b) `mutate_active` with no open action skipped Undo: unit test `continuous_change_with_no_open_action_still_reaches_undo` (`edit::model`), red before the fix, green after. (c) Text/Overlay sliders without the release fallback: a cancelled `GestureClick` left `dragging` set, so later keyboard steps joined the stale action, or after an Undo skipped Undo altogether (b). Display test `a_scale_drag_cancelled_by_gtk_is_one_undo_step` drives the adapter's real gesture (`pressed`, values, `cancel`, then a keyboard step); it was not run against the old panels (GTK4 cannot synthesise the pointer drag that cancels the click), so (c) is fixed by construction, not seen red.

**Verification (2026-11-28):** `cargo check --locked --all-targets` clean; `edit::` unit tests 249 pass (7 new in `edit::continuous_edit`, 1 new in `edit::model`; the old `scale_action_changed` test went with the helper). Display tests (Xvfb, one process each): `a_scale_drag_cancelled_by_gtk_is_one_undo_step`, `history_jump_drops_the_drawing_selection`, `film_filter_labels_fit_compact_tiles` and `editor_toolbar_has_tool_tabs_and_sidebar_keeps_crop_workspace` pass (the last was listed as failing on `main` under the render pipeline project; it passes here, not investigated). GUI harness `editing` not run (it stops at the pre-existing "Exposure change to render" timeout before its slider drag checks). Not checked by hand yet.

**Open (follow-up):** an owner rule (`continuous-edit`) so that no panel calls `begin_action`/`mutate_active` for a slider again; the canvas drags in `draw_ui.rs`/`overlays_ui.rs` still call them directly.

### 31 · Photo rotation re-projects the Recipe (round five, merged 2026-11-28)
Round five report (candidates 31-37) was a scratchpad HTML; only 31 is started. Owner: correctness only, no merge or 32 before review.

- **Bug, reproduced red:** the Rotate button (grid, viewer, editor; all via `rotate_current_photo`) wrote only the library rotation. The renderer rotates first, so a cropped photo turned showed another region (40×24 test image: 12×20 output, wrong pixels) and drawings moved; the editor re-projected drawings only, as an undoable step, so Undo or Back left them turned against the photo. Test `edit::rotation::tests::a_quarter_turn_turns_the_edited_photo_as_it_was`.
- **Frame rules:** crop (straightened frame) and drawings (cropped frame) are content and turn with the photo; straighten commutes with a quarter turn and is unchanged; text and overlays sit on the output frame (anchor + point) and stay upright where they are; text size (fraction of height) and overlay width (fraction of width) are not rescaled, as before.
- **Decisions:** one pure `rotate_recipe`; `db::rotate_photo` saves rotation and recipe in one transaction (replaces `set_rotation`); rotation stays instant and not undoable; the editor calls `EditSession::reframe`, which turns current, Undo, Redo and an open drag without adding a step, so Undo, Redo, Back and Done all stay in the saved frame. Stored recipes keep their format; empty stays empty.
- **Tests:** 5 in `edit::rotation` (render parity both directions, 4×90° identity, Undo/Redo, saved together, old recipes), display test `rotating_in_the_viewer_refreshes_the_viewer_properties` now checks the saved crop turned; `edit::model` 48 pass.
- **Risks:** text/overlay pixel size changes on landscape↔portrait (unchanged behaviour); rotating while the editor's crop tool is open is not re-checked; render parity allows 12/255 anti-aliasing difference on strokes.

### 30 · Lightbox zoom shows the NEF sensor develop (saved for later, 2026-11-27)
Owner: "save for later candidate". Nothing changed in code.

- **Today (Nikon NEF):** grid and lightbox Fit show the embedded camera JPEG; wheel/slider zoom (up to `LIGHTBOX_MAX_ZOOM_FACTOR` = 2× Fit) shows the same JPEG decoded larger; lightbox 1:1, the editor and export show PIC's sensor develop (`develop_nef_sensor_frame`, scene renderer). `decode_local_raw_for_viewer` develops the sensor only when the request equals the full source size (`viewer_requests_native_pixels`), and `viewer_nef_source_cache_lookup` never serves a cached sensor frame to a smaller request, on purpose.
- **Problems:** (1) the look (colour, contrast, sharpening) jumps between zoom and 1:1; (2) an edited NEF's recipe, set in the editor on the sensor develop, is drawn in the lightbox on the camera JPEG, so Fit/zoom can differ from the editor and export.
- **Not affected:** other RAW brands use the embedded preview everywhere (editor and export too); a sensor develop for them is a separate project (render pipeline D).
- **Proposal:** keep Fit on the embedded JPEG (owner decision 2026-11-27, render pipeline project). Zoom above Fit uses the sensor develop, keeping the camera JPEG on screen until it is ready; zoom and 1:1 then share one cached frame (a D800 frame, 108-145 MB, fits the 192 MiB `VIEWER_NEF_SOURCE_CACHE_BYTES`). Cost about 0.65 s per photo in release (parked RAW editor investigation). Size: small to medium; check with a display test "zoom then 1:1 keeps the same pixels".
- **Owner decisions before starting:** (a) edited NEFs on the sensor develop at Fit too (fixes problem 2 fully, but goes against the Fit decision for edited photos); (b) `nef_scene::develop_half` (about 4× cheaper, 5-6% less edge contrast) for zoom levels it covers with 1.5× oversampling.

### 21 · Workspace session
**Decisions (2026-11-27, by the owner):**
1. **One way back.** Back, Done and the InfoBar Edit toggle (and Draw, which closes through it) all call the open editor's one close, which takes the route from `WorkspaceSession::close_editor`: an outside photo → the viewer (on a Save Copy result when there is one), a collage tile → the collage (tile refreshed), the Library index → Library, else the gallery with `restore_view`. Before, the toggle had only Collage or Photos.
2. **Pure `WorkspaceSession`** (`window/workspace_session.rs`) replaces the `collage_add_mode` and `collage_editing` cells: `collage: Option<CollagePhase { Open, AddingPhotos }>`, `editor: Option<EditOrigin { OutsideViewer, Collage, Library, Photos }>` and a one-shot collage edit request; `open_editor`, `close_editor -> ReturnRoute`, `back_label`, `leave_page(page) -> Teardown { end_editor, drop_collage }`, and the collage moves. Table tests inline.
3. **One collage teardown.** `Workspace::drop_collage` (save the draft, clear the grid selection, detach) serves the collage's Close and the page teardown; Close also leaves collage selection mode. Collage re-entry only saves the draft (`Workspace::save_collage_draft`).
4. **Edit key slots** are set in `Workspace::editor_ready` and cleared in one place (`clear_edit_keys`, from `open_editor` and `end_editor_session`). Space keeps its "editor in front" check for the fade-in.
5. **Out of scope:** the editor's opening (placeholder, viewer fade, `edit_open_serial`, the preview wait; candidate 26) and the Draw tab logic. Owner rule `workspace-session`.
6. **Decided by the agent:** leaving a collage-owned editor for a page other than the collage now also ends the collage (its draft is saved). Before, the collage editor stayed attached until the next page change.
7. **Branch from `main`, not after 24.** The merge of 24 into `main` was refused by the auto-mode permission check (2026-11-27); 21 does not depend on it. Merging both touches the table rows of this file.

**Follow-up fix (2026-11-27, owner report): editor return to the viewer.** Merged 2026-11-27 (merge `582e1b01`, branch `fix/editor-return-to-viewer`, commit `aef77ddc`). A library photo edited from the viewer returned to the gallery on close (only outside photos had the viewer route). New origin `EditOrigin::Viewer` (`open_editor(outside, from_viewer, from_library)`; precedence outside → collage → viewer → Library → Photos), closing with `ReturnRoute::Viewer`. The editor's open (`build.rs`) records the viewer's photos and the page under it when the viewer shows the edited photo; the close shows that page, restores the gallery view (Photos) and reopens the viewer on the photo. A Save Copy of a library photo is not added to the viewer's list (the library scan picks it up). From the grid the editor still returns to the grid. Verified: `cargo check --all-targets` clean; checked by hand by the owner with `cargo run`. After the merge (test builds first failed to link on a stale incremental cache; the owner cleared `target/debug/incremental/pic_rs-*`): `workspace_session` unit tests 6/6 pass, and the new display test `closing_the_editor_returns_a_library_photo_to_the_viewer` (`immersive_tests.rs`, Xvfb) passes. It was not seen red on the old code.

**Bug confirmed and fixed.** Outside photo → editor → InfoBar Edit: the gallery showed instead of the viewer. Test `edit_toggle_returns_an_outside_photo_to_the_viewer` (`open_files.rs`), red on the old code at its final assertion, green after. (Save Copy itself closes through Back's route, so it never lost its result; the lost result was only on the toggle path, which had no viewer route at all.)

**Verification (2026-11-27, at `c70dc7ac`):** `cargo check --all-targets` clean; `workspace_session` unit tests pass. Display tests (Xvfb, one process each): 34/34 pass, among them both `open_files` window tests, the 11 `immersive_window_tests`, the responsive window tests, collection navigation, the collage sizing test, the onboarding tour (browse, albums, edit, collage) and `album_view_modes_preserve_albums_and_click_navigation`. Owner script: `--self-test` ok (5 new `workspace-session` cases); the check shows only the 4 known `open_files.rs` session-state hits. GUI harness `viewer` COMPLETE 19/19. GUI harness `editing`: 24 checks pass, then the pre-existing "Exposure change to render" timeout (same on `main`, see 24). `scripts/front-surface-checks/run.sh`: 16/16.

### 23 · Keyboard dispatch
**Decisions (2026-11-27, by the agent on the owner's instruction to work autonomously):**
1. **One pure table.** `key_command(key, mods, KeyContext) -> KeyCommand` in `window/key_dispatch.rs`; `KeyContext` is the front surface, typing (`No`, `Text`, `EmptySearch`), editor open, context menu open, Immersive, search suggestions shown, focus in the grid. Fallible commands (`DateBrowserBack`, `GalleryBrowse`) pass the key on when nothing happened, as the old chain fell through.
2. **One controller, same place.** `shortcuts.rs` is the window's only key controller and stays where it was installed (before the search field's controllers), so their order is unchanged. The gallery's side (browse, Ctrl+A/D, ratings) reaches it through `GalleryKeys`, filled in `build.rs` once the gallery exists; the second controller there is gone.
3. **Modifier rule.** A key held with Ctrl, Alt, Super or Meta is a different shortcut; Shift alone is not (I and i). Viewer arrows with such a modifier are **consumed** (the viewer's own controller would otherwise still move); Space and Backspace with one **pass on** (Ctrl+Space reaches the grid's own selection toggle). Escape and F11 take any modifiers; the gallery's Ctrl keys are unchanged.
4. **Everything else keeps its old behaviour**, case by case in the table tests: the Escape order (editor, context menu, viewer, Immersive, date browser), typing keeps every key but Escape, F11 and Space in an empty search, search suggestions own Up/Down over the viewer, plain arrows inside the grid stay with the grid, digits 0-5 rate (gallery, date overview, viewer) and 6-9 are swallowed.
5. **Context menu:** Escape dismisses it only while it is visible (`photo_context_menu_is_open`); before, a hidden menu still registered would also eat one Escape.
6. **Owner rule `window-keys`:** no other `EventControllerKey::new()` outside `shortcuts.rs` and the widgets with their own key maps (`WIDGET_KEY_MAPS`; the search field's two controllers in `layout.rs` are in ALLOW).
7. **Found, not changed:** the viewer's own `0` and `1` key branches (`lightbox/impl.rs`) never run, because the window takes digits as ratings first. Left as is (ratings in the viewer are the established behaviour); remove or remap them deliberately if wanted.

**Bug confirmed and fixed.** Alt+Left, Alt+Right, Ctrl+Right and Super+Left in the viewer changed the photo. Test `viewer_arrows_with_a_modifier_keep_the_photo` (`immersive_tests.rs`; it emits `key-pressed` on the window's capture controllers in order, then the viewer's), red on the old code at Alt+Left, green after.

**Verification at merge (2026-11-27, at `002e0d7b`):** `cargo check --all-targets` clean; `key_dispatch` table tests pass; the bug test passes; owner script `--self-test` ok, the check shows only the 4 known `open_files.rs` hits. Merged on the owner's request while the display tests, GUI harness (`viewer`, `editing`, `library`) and front-surface checks were still running; their results are recorded below when they finish.

**Verification after merge (2026-11-27, on `main` @ `0b7b0ea3`):** display tests (Xvfb, one process each) 63 of 65 pass, among them the 12 `immersive_window_tests`, the responsive window tests, both `open_files` window tests, collection navigation, the onboarding tour and the lightbox display tests. The two failures are not 23's: `lightbox::offline_tests::offline_preview_uses_selected_thumbnail_cache_and_applies_rotation` fails identically at `offline_tests.rs:153` on `55a00f00` (before 23; pre-existing, not investigated), and `lightbox::bench_tests::bench_lightbox_large_images` is a benchmark caught by the `^lightbox::` filter by mistake (it stopped after 0.04 s, most likely for lack of its real-photo input; not investigated). GUI harness: `viewer` 19/19, `library` 7/7, `editing` 24 then the pre-existing Exposure timeout. `scripts/front-surface-checks/run.sh`: 16/16 (Space, Escape, 1:1 and the zoom slider through the real window).

Rejected this round: `include!` → modules alone; toolbar.rs; Immersive chrome geometry; navigation crossfade; search session cells (overlap with browse scope); export spine, EditSession undo core, editor close/save, collage editor, viewer retention (already deep). 7 stays closed (still no user-visible effect).

### 24 · Metadata panel presentation
**Decisions (2026-11-27, by the owner; questions after the first round answered by the agent on the owner's instruction):**
1. **Two pure functions, not a state machine.** `panel_shown(PanelInputs { page, toggled, pinned, lightbox_open, immersive })`, `toggle_shown(page)` and `closes_on_entry(page, filter, pinned)` in `window/metadata_panel_presentation.rs`. The Filters toggle button already holds the user's intent, so a state machine would only keep a second copy. `MetadataPanel::sync_view` is the one writer of `root` visibility; the `workspace_visible` cell went (it is derived from the page).
2. **Immersive Mode is an input.** `MetadataPanel::set_immersive(bool)`; the `metadata_was_visible` snapshot and the `connect_visible_notify` guard in `immersive.rs` are deleted. Leaving Immersive Mode re-derives from the current toggle, pin and page. A Filters click during Immersive Mode shows nothing (as before) and the panel opens on leaving.
3. **Filter pushed, not polled.** `Rc<Cell<SidebarFilter>>` became `Rc<NavigationFilter>` (`get`, `set`, `connect_changed`; listeners run only on a real change). Front mirrors subscribes; the `main_stack` tick callback in `build.rs` (which returned `Continue` every frame for the whole session) is deleted. Decided by the agent: the update is coalesced into one `HIGH_IDLE` callback per burst, not run synchronously, because a navigation sets the filter and switches the page in either order; the tick saw both, and so does the idle, which still runs before layout and paint (priority 100 < resize 110 < redraw 120). A synchronous call could see a half-done navigation (e.g. the old page with the new destination) and close a panel the user had reopened.
4. **Out of scope, recorded as follow-ups:** Immersive Mode still sets the Properties split's pin and collapse by hand (`immersive.rs`, see 3); the panel's own 300 ms timer that polls the browse scope and the database path (`metadata_panel.rs`, `MetadataPanel::new`) stays (browse scope, 14).
5. **No formal idle-wakeup measurement**: deleting a per-frame callback that did nothing on most frames needs none. Optional check on the live app: `PICASA_TRACE=1 cargo run`, leave the window idle, compare CPU in `top` on `main` and this branch.
6. **Owner rule `metadata-panel`**: only `metadata_panel.rs` writes or watches the panel root's visibility (`metadata_root*` / `metadata_panel*.root` `.set_visible` / `.connect_visible_notify`). The `build.rs` tick's ALLOW entry is removed.

**Bug confirmed and fixed.** Panel open in All Photos → Immersive Mode → Albums home (toggle closes) → leave Immersive Mode: the panel showed with its toggle off. Test `leaving_immersive_shows_the_metadata_panel_only_when_toggled` (`immersive_tests.rs`), seen red on the old code at the final assertion, green after.

**Verification (2026-11-27, at `7f86b0d4`):** `cargo check --all-targets` clean; unit tests `metadata_panel_presentation`, `navigation_filter`, `front_surface`, `front_mirrors` pass. Display tests (Xvfb, one process each): 32 of 34 pass, among them all 11 `immersive_window_tests`, the responsive window tests, collection navigation and `metadata_panel_navigation_auto_closes_and_allows_manual_reopen`. The two failures fail on `main` too: `metadata_panel_theme_layout_and_close_reopen` (known), and `metadata_filters_actual_window_folder_album_and_layouts` (times out at its first `wait_until`, `metadata_panel.rs:~2200`, identically on `main` @ `77a45417`; newly noted, not investigated). Owner script: `--self-test` ok; the check shows only the 4 known `open_files.rs` session-state hits. GUI harness `viewer` COMPLETE. GUI harness `editing`: 24 checks pass, then "Timed out waiting for Exposure change to render", twice on the branch and identically on `main` @ `77a45417` (pre-existing, not investigated). `scripts/front-surface-checks/run.sh`: 16/16 on the branch and 16/16 on `main`.


### Merged 2026-11-24 to 26 beside the candidates

Smart Albums (merge `89b7b79f`); the round-three bugs (merge `4db4685f`); album links, #266 and #267 (merge `e2c4b980`); a browser-style handle for the gallery scrollbar (merge `92693c80`); GUI harness fixes (`467b3ee1`, and `fix/gui-harness-editor-checks`, which presses the editor and screensaver buttons by their AT-SPI label).

### 7 · Editor preview plan (closed 2026-11-24)
**Closed by the owner's choice (2026-11-24)**, who took 11's follow-up and 8 instead. Nothing on screen depends on it: the wrong reason only mislabels the `PIC_EDIT_RENDERER renderer=cpu_fallback` trace. Reopen if that trace misleads a diagnosis, or if the renderer choice (`editor.rs:1270`) and its hand-built copy (`:1529`, `has_source_for`) drift; the facts below still hold at `dece41f2`.

**Lower priority (2026-11-23):** its disagreement is diagnostic only (a mislabelled trace); 9 goes first.

Re-checked 2026-11-23 (round two): the wrong reason only mislabels the trace; it never changes the renderer.
- `cpu_fallback_reason` (`src/edit/editor.rs:166`) is used only in the `PIC_EDIT_RENDERER renderer=cpu_fallback` trace (`:1415`, gated on `PICASA_TRACE`), plus a test at `:3018` that locks in the wrong `"clarity"` reason.
- It names clarity, grain, filter and B&W/sepia, which the GPU allows, and never names the real reasons: partial `filter_amount`, crop or straighten with auto, a view that is not 1:1, rotation, or `gpu_failed`. The trace fires inside `if let Some(gpu_canvas)`, so a `gpu_failed` fallback is reported as a recipe reason.
- The renderer choice is `gpu_tone_supported_for_view` (`live_gpu.rs:1600-1632`), called at `editor.rs:1270` (renderer, `decode_rotation`, base recipe via `gpu_base_recipe` at `:1278`) and rebuilt by hand at `:1529` (`has_source_for`). Those two copies can drift.
- `gpu_tone_supported` alone decides the filter tiles (`editor.rs:889`), deliberately without the view and rotation check.

The planning module is still the design: renderer, base recipe, rotation and reason together, with pure recipe-table tests. CI: `editor-quality.yml`.

### 84 · Foreground responsiveness during background processing (complete, merged 2026-12-13)
Owner: record as a separate parked candidate after candidate 78; do not change worker limits, thread priorities, scheduling or cache budgets as part of 78. Nothing changed in code.

- **Observation:** with candidate 78 in place, the editor no longer develops its evicted frame again during Print. The frame lookup per slider tick fell from a worst 1.93–2.04 s to 0.1 ms. But the editor's CPU drag draft (`scene2_draft_float`, step 4, 24 MP Z 5 `DSC_1255`) slows down while Print renders three other RAWs (DSC_1284, α7 III, D850; Scene2, half size) on its three workers.

  | Draft per tick | Median | Worst |
  | --- | ---: | ---: |
  | Idle | 19.9–21.2 ms | – |
  | During the print | 48–50 ms | 0.59–0.90 s |
  | During the print, before 78 (for comparison) | 31–33 ms | 137–140 ms |

  Before 78, the 2 s redevelop blocked the editor, so fewer ticks landed in the busy phase. These numbers are not a regression of 78.
- **Hypothesis, not established:** the draft and the print's sensor develops and pixel stages share the global Rayon pool and the CPU, so draft work queues behind print work. Not tested: per-pool timing, thread priority or GPU-path (`gpu_raw`) preview timing.
- **Peak memory**, debug test binary, VmHWM: 2.69 GB for Print's three workers at 1,754 px. 4.76 GB for a six-worker Scene2 export at 2,048 px (D850, D800, 6D, RP, α7 III, Z 5). Half size still develops and holds the full frame (gate A8).
- **Measured headless:** a temporary test calling the editor's per-tick functions; not the running app.
- **Before starting:** reproduce in the live app with `PICASA_TRACE` (editor drag while Print or Export runs). Separate CPU contention from memory pressure. Decide with the owner whether responsiveness or throughput wins.

### 78 · One RAW pixel request: cache ownership (complete, 2026-12-12)
Merged on `feature/raw-color-tone-baseline` as `357e89dd`. The owner's live smoke test passed on 2026-12-12: an editor slider stays responsive while Print prepares other RAWs. Size, orientation and fallback consolidation stays deferred (with 36). The remaining editor draft latency during background work is parked as 84.

#### Findings (investigation, 2026-12-12)

Measured with temporary ignored tests that call the production functions (`render_for_export`, `develop::camera_image`, `FullResolutionUse`). The tests ran in a debug test binary and were removed afterwards. The RAW files were the 24 MP Z 5 NEF `DSC_1255` (viewed) and DSC_1284, the α7 III and the D850 (printed). The print bound was 1,754 px, on three workers like Print.

**Demonstrated problems**

1. **Foreground eviction, reproduced.** With a viewer or editor open, Print or Export of other RAWs keeps every frame it develops: `get_or_develop` keeps whenever `full_resolution::active()`. The 384 MiB budget holds one 24 MP frame (290 MB), so the viewed photo's frame is pushed out.

   | | Viewer open | Viewer closed (control) |
   | --- | --- | --- |
   | Viewed frame again before print | 0.0 ms (cache hit) | 607 ms (not kept) |
   | Viewed frame again after print | **609 ms** (develops again) | 622 ms |
   | RSS after print | **783 MB** (the D850 frame, 523 MB, kept past the budget as "newest") | 249 MB |

   In the viewer, Print sends the whole selection with the shown photo as anchor, so it reaches this path directly. So does a batch export started from the grid while a photo is then opened. From the code, not measured live: after eviction the editor's next GPU preview develops again (`preview.rs` calls `camera_image`). Drag drafts get no frame (`scene2_draft_float` returns `None`) and fall back to a full develop.
2. **Legacy1 export keeps a frame with nothing open.** A full-size Legacy1 NEF export inserts its sensor frame into `VIEWER_NEF_SOURCE_CACHE` without checking `active()`. On the D800 that is 145 MB, kept until a viewer next opens and closes. The second export hit it (165 ms against 1,318 ms).
3. **Memory, observation only.** Peak RSS was 2.69 GB for three print workers and 4.76 GB for a six-worker Scene2 export at 2,048 px (D850, D800, 6D, RP, α7 III, Z 5). Half size still develops and holds the full frame (gate A8): the size rule changes only the pixel-stage cost. Not a reported problem; no change proposed.

**Duplicated decisions** (none caused a demonstrated bug)

- **Size.** Three Scene2 copies of the Half or Full rule, each re-reading the RAW headers: `decode_edit_base_raw` and `develop_scene2_for_viewer_float` (identical: half covers the target), and `scene2_export_size` (1.5× margin, the Legacy1 `develop_nef_half_for_export` rule).
- **Fallback.** `decode_scene2_float` returns `None`, and each caller falls back its own way: editor and viewer to the Legacy1 viewer decode, export to `decode_raw_source_for_export_sized`.
- **Orientation.** Applied in `decode_scene2_float`, `decode_scene2_draft_float` and the editor's GPU path. All three read `exif_orientation`, so they are consistent.
- **Retention.** Four rules: the develop cache (global `active()`), the thumbnail worker (`get_or_develop_unkept`), `Scene2ViewerFrames` (`active()`) and the Legacy1 NEF cache (always). The caller's intent is never asked.

**Overlap with 30 and 36.** Both concern which decode the Legacy1 lightbox uses at zoom levels, plus 36's decode plan for the viewer. Candidate 46 already made edited Scene2 photos develop at Fit, which removes 30's problem 2 for Scene2. 30's problem 1, the look jumping between zoom and 1:1 on unedited NEFs, is a product decision that 78 does not need. 36's decode plan is the viewer-only half of 78's size and fallback rule. Neither is needed to fix problems 1 and 2.

**Proposed smallest change** (approved by the owner 2026-12-12 and implemented, see the result below):

- **Retention as a request intent.** Give `decode_scene2_float` (and the Legacy1 native NEF decode) the caller's retention: foreground (viewer, editor) or background (export, print, quick save, thumbnails).
- **Background keeps nothing.** A background request still shares a cached or in-flight frame, so printing the viewed photo stays a hit. It never inserts a frame. That is the existing `get_or_develop_unkept` path, already unit-tested.
- **Scope.** About five call sites, no change to pixels, sizes or quality policies.
- **Tests.** A red/green test on `get_or_develop_in`: a background develop with a foreground use open leaves the foreground frame in place. Then one ignored real-photo test repeating the measurement above.
- **Later, optional.** Consolidate size and fallback into one `RawPixelRequest` together with 36, only if a later change needs it.

**Result (2026-12-12).** `develop::DevelopIntent { Foreground, Background }` goes with every RAW develop:

- **Scene2 develop cache.** `get_or_develop` keeps a frame only for a foreground request while a viewer or the editor is open. A background request shares a kept or in-flight frame without reordering the kept frames. A foreground request that joins a background develop keeps the frame.
- **Legacy1 NEF source cache.** A background request reuses a kept frame without promoting it and never inserts one.
- **Who passes what.** `render_for_export_sourced` passes Background, so export, print, quick save and copy all do; so does the thumbnail worker, as before. The viewer, the editor, Compare and collage pass Foreground.
- **Unchanged.** Pixels, sizes, orientation, fallbacks, the budget and release on close.

Tests:

- **Real-photo tests** (ignored, one per process), each red on the old code: `printing_other_raws_keeps_the_viewed_frame`, `a_grid_export_running_when_a_viewer_opens_keeps_only_the_viewed_frame` and `a_legacy1_export_keeps_no_nef_frame`.
- **Unit tests:** `a_background_request_neither_keeps_its_frame_nor_reorders_the_kept_ones`, plus both arrival orders on one in-flight develop: `a_viewer_keeps_the_frame_it_shared_from_a_background_develop` (now also asserts one develop) and `a_background_request_shares_the_viewers_develop_in_flight`.

| Measured (debug test binary) | Before | After |
| --- | --- | --- |
| Viewed Z 5 frame after printing three other RAWs | developed again, 608–639 ms | cache hit, 0.0 ms |
| RSS after that print | 764–783 MB (D850 frame kept) | 518 MB (no printed frame kept; the rest is allocator retention) |
| Kept after a grid export while a viewer opened | the last exported frame (X-T3) | the viewed frame only |
| Legacy1 D800 full-size export, nothing open | 145 MB frame kept, RSS 408 MB | nothing kept, RSS 255 MB |
| Editor frame lookup during a 3-worker print (per slider tick) | worst 1.93–2.04 s (the evicted frame develops again) | worst 0.1 ms |
| Editor CPU drag draft during that print | p50 31–33 ms, worst 137–140 ms (while the 2 s develop blocked the editor) | p50 48–50 ms, worst 0.59–0.90 s |

The draft worst case after the fix is CPU contention with the print workers on the shared Rayon pool. That contention was there before, hidden behind the 2 s stall. Worker limits are unchanged, as the owner asked. The editor ticks were measured headless, in a temporary test that called the editor's own per-tick functions. The fix was not checked in the running app: driving Export's folder chooser or Print's system dialog on the owner's desktop was not practical.

Regression checks, one process each, `--test-threads=1`, Xvfb, all pass:

- **Gates:** the Legacy1 golden gate, `scene2_validates_on_real_photos`, and the other 11 `raw_golden_tests`.
- **Develop:** the 6 `develop` real-photo tests, the Legacy1 owned-crop test and both `raw_source` fallback tests (the Z5 II HE★ camera-JPEG fallback included).
- **Unit modules:** develop, thumbnail, edit::render, lightbox, export_batch, full_resolution.

Not run: `issue_290_dng_develops_without_decoder_panic` and `remote_scene2_thumbnail_develops`, which need a specific DNG and a remote RAW URI.

#### Live investigation (2026-12-12, priority 2; awaiting owner approval of the proposal)
How it was measured:

- **App and data.** Debug build (`cargo run`) on the owner's desktop: Wayland, Radeon RX 9070 XT, 12 cores. A private library of 11 RAW fixtures plus 50 Z 5 NEFs, driven through AT-SPI ([driver](benchmarks/candidate-84-foreground-responsiveness/README.md)).
- **Foreground probes.** The editor's Exposure slider on a 24 MP Z 5 Scene2 RAW, 150 steps at 30 Hz, repeated until the load ends. The slider latency is set→paint, timed against the `PIC_EDIT_GPU frame_present_after_paint` line. Plus a GTK main-loop ping every 20 ms.
- **Background load.** Export of 61 RAWs at original size on 6 workers.

| | Idle | Export | Export, workers at nice 10 (experiment) |
| --- | --- | --- | --- |
| Slider set→paint p50 / p95 / p99 / max | 17.6 / 23.2 / 24.0 / 35 ms | 18.3 / 102 / 168 / 235 ms | 16.4 / 89 / 169 / 321 ms |
| Editor `queue_to_after_paint` p95 / p99 | 22.8 / 23.6 ms | 55.9 / 137 ms | 56.3 / 118 ms |
| Main-loop ping p95 / p99 / max | 6.2 / 6.9 / 20 ms | 44.6 / 125 / 221 ms | 40.4 / 116 / 299 ms |
| Main thread run / **run-queue wait** during sweeps | 1,835 / **2 ms** | 5,063 / **5,490 ms** (9,150 involuntary switches) | 6,648 / 3,150 ms |
| Runnable threads, system (12 cores) | 2.2 | 16.1 | 15.7 |
| GPU busy mean / max (system) | 16 / 40% | 13 / 31% | 15 / 35% |
| Editor open (Edit → first display) | 1.1 s | 5.3 s (1.8–4.8 s in other runs) | 4.1 s |
| Process CPU | 56% | 882% of 1,200% | 861% |
| Peak / settled RSS | 0.87 / 0.65 GB | 4.8 / 1.1 GB | 4.8 / 1.2 GB |
| Export throughput, 61 RAWs | – | 45.1 s (43.8 s with nothing open) | 45.7 s |

- **Bottleneck: CPU oversubscription.** About 16 threads want to run on 12 cores: 6 export workers, each fanning out over the shared global Rayon pool. The GTK main thread spends as long waiting for a core as running. GPU load stays low. Mesa's driver thread (`pic-rs:cs`) waits too: 296 ms against 69 ms run. Lowering the worker priority to nice 10, which needs no code change, barely helps: p99 is unchanged and the wait halves. Priority alone is not enough while every core is busy.
- **Not the CPU drag draft.** A Scene2 slider in the editor uses the GPU path (uniforms only). The headless CPU draft numbers recorded first apply only to the CPU preview path.
- **Editor open** slows 2–5× under export: its sensor develop shares the saturated global Rayon pool. Even idle, opening blocks the main loop for one 0.4–0.7 s stall.
- **Viewer navigation** under export: cache hits are unaffected (p95 38 ms). Decodes take 0.65–1.0 s, the same as idle (5 samples). Main-loop p99 is 12.8 ms.
- **Export alone** (no foreground): main-loop p99 12 ms, max 76 ms. The stalls need a foreground workload competing for cores.
- **Not measured** (owner token budget): print preparation, thumbnail generation, library scan and import, concurrent background operations. Release-build numbers were not measured either.

**Proposed solution (awaiting approval):** foreground work always keeps cores free, and background work gives way adaptively.

1. **Background compute pool.** Export, print and thumbnail develops get their own Rayon pool, so they no longer fan out over the global pool shared with the editor, viewer and Mesa. Its size adapts:
   - all cores but one while nothing is in front;
   - about cores − 3 while a viewer or the editor is open (`full_resolution::active` already says when);
   - its threads also run at low priority (nice 10, or `SCHED_IDLE`) as a second guard.
2. **Throughput cost to verify.** Expected at most about 25% slower background work while the editor is open, and none otherwise. To be measured.
3. **Unchanged:** worker counts per operation, cache budgets, Scene2 pixels and cache ownership.
4. **Verification:** repeat these runs in debug and release, including print, thumbnails, scan and a concurrent load. Target: slider p99 < 50 ms and main-loop p99 < 30 ms during background work.

#### Implementation, first pass (2026-12-12, branch `feature/candidate-84-foreground-responsiveness`)
- **What changed.** `src/background_compute.rs` adds two Rayon pools, built once and kept:
  - wide = logical threads − 1;
  - narrow = half the logical threads, used while `full_resolution::active()`.
  - Their threads run at nice 10.
  - Nested calls run in place.
  - The benchmark override is `PIC_BACKGROUND_THREADS=wide,narrow`.
- **Where it applies.** Inside `render_for_export_sourced` (export, print, quick save, copy) and the thumbnail worker's Scene2 develop and draft.
- **Unchanged.** Worker counts, caches, cache ownership and pixels.
- **Live results.** Debug build, export of 61 RAWs while sweeping the editor's slider. Each figure is a single run; throughput is relative to export alone (43.8–45.1 s).

| Narrow budget (12 threads) | Slider p50 / p95 / p99 / max | Main-loop p99 / max | Main thread run-queue wait | Editor open | Export 61 RAWs |
| --- | --- | --- | --- | --- | --- |
| None (before) | 18.3 / 102 / 168 / 235 ms | 125 / 221 ms | 5,490 ms | 5.3 s | 45.1 s |
| 9 | 13.1 / 49 / 116 / 205 ms | 70 / 146 ms | 2,294 ms | 2.7 s | 53.0 s |
| **6 (chosen)** | 11.3 / 34 / 83 / 175 ms | 43 / 156 ms | 665 ms | 1.6 s | 58.5 s (−23% throughput, +30% elapsed time) |
| 3 | 10.1 / 22 / 49 / 234 ms | 23 / 229 ms | 451 ms | 2.8 s | 83.8 s (−46% throughput, +86% elapsed time) |

- **Nothing open.** Export took 48.4 s (43.8 s before). Main-loop p99 was 6.3 ms.
- **Peak RSS** was 5.2–5.5 GB against 4.2–4.9 GB before. Settled RSS was also higher. This is a possible memory regression, not yet explained; per-thread malloc arenas of the new pool threads are one suspect.
- **Targets.**
  - With budget 6, the slider p99 of 83 ms misses the 50 ms target and the main-loop p99 of 43 ms misses the 30 ms target.
  - Budget 3 meets both but costs 46% throughput.
  - At every budget, about 150–230 ms worst cases remain while the main thread barely waits for a core. That remaining bottleneck is not CPU contention and is not yet identified.
- **Foreground joining a background develop.** The foreground waiter waits on a nice-10 leader. Unprivileged processes cannot raise a thread's priority back (RLIMIT_NICE 0), and no foreground thread is busy while it waits. So the leader only shares cores with other background work, as it did before.
- **Not yet done:** release-build runs; print preparation, thumbnail, scan and import, and concurrent loads; the memory check.

#### Verification round (2026-12-12, release builds of main `d00df17d` and `b51d4067`; drivers `batch1-3.py` beside the README)
Release builds, private library (61 RAWs), the export-chooser hook re-applied in both builds and removed afterwards. Export rows: 3 runs each; other rows: 1 run.

| Load (editor open, Exposure sweeps) | Slider p99 main / 84 | Main-loop p99 main / 84 | Editor open main / 84 | Background time main / 84 |
| --- | --- | --- | --- | --- |
| Idle | 24 / 24 ms | 7 / 7 ms | 1.05 / 1.07–1.10 s | – |
| Export 61 RAWs | 217–261 / 91–97 ms | 179–190 / 62–67 ms | 2.8–3.8 / 1.4–2.2 s | 40.5 / 53 s (−24% throughput, +31% elapsed time) |
| Export, nothing open | – | 13 / 7–8 ms | – | 38.2–38.8 / 42.8–44.5 s (**−12% throughput**, +13% elapsed time) |
| Print preparation | 184 / 98 ms | 175 / 63 ms | 2.5 / 1.6 s | – |
| Thumbnail generation | 24 / 24 ms | 7 / 7 ms | 1.0 / 1.0 s | – |
| Scan and import of about 1,230 NEFs | 22 / 22 ms | 7 / 7 ms | 1.1 / 1.1 s | 178 / 173 s (nothing open) |
| Export and scan together | 69 / 55 ms | 19 / 21 ms | 3.3 / 2.9 s | – |

- **The budget does not adapt during a running job.** Each export job stays on the pool it started on. After the editor opened, the wide pool kept a mean of 8 running threads (max 11) next to the narrow pool's 2–6, and about 16 threads were runnable on 12 cores. After the editor closed, narrow-pool jobs kept running there.
- **The adapting unit is the job,** not the moment.
- **Joining an in-flight develop is not slowed.** Opening the viewer on a RAW the export was developing took 0.71 s on 84 and 1.58 s on main; idle it takes 0.44 s.
- **Cause of the remaining pauses: memory-map lock contention, not CPU.**
  - In stalls ≥ 80 ms during sweeps (26 stalls, 84 build), a 5 ms sampler of the main thread's system call found:

    | Main thread was in | Samples |
    | --- | --- |
    | `munmap` | 408 |
    | `mmap` | 112 |
    | Running | 36 |
    | `futex` | 2 |
    | GPU `ioctl` | 1 |

  - The main thread frees or maps large blocks, and it waits on the process-wide memory-map lock while the background threads fault in and free their own large image buffers.
  - Thread priority cannot help with this.
  - On main the same stalls are longer and also CPU-bound (run-queue wait about 16%).
- **Cause of the memory regression and the creep: glibc retaining freed memory.**

  | Settled RSS after each of 3 exports | After export 1 | After export 2 | After export 3 | Peak |
  | --- | --- | --- | --- | --- |
  | main | 740 MB | 840 MB | 888 MB | 4.73 GB |
  | 84 | 867 MB | 981 MB | 1,052 MB | 5.10 GB |
  | 84 with `MALLOC_MMAP_THRESHOLD_=4194304` (export time unchanged) | 280 MB | 298 MB | 293 MB | 4.74 GB |

  - With `MALLOC_ARENA_MAX=2`: 391 MB settled, 4.27 GB peak.
  - The extra pool threads add arenas. The dynamic mmap threshold lets large image buffers stay in those arenas after they are freed.
- **RAW gates pass on `b51d4067`:**
  - `raw_renders_match_the_recorded_baseline`
  - `scene2_validates_on_real_photos`
  - `every_camera_develops_at_native_size_through_scene2`
  - `an_edited_raw_matches_across_gallery_fit_and_editor`
  - `a_scene2_export_develops_the_raw_settings_once`
- **Not measured:**
  - a wide budget of 12 threads, for the 12% throughput loss with nothing open;
  - the fixed mmap threshold's effect on slider latency.
- **Proposed next steps (awaiting review):**
  1. A fixed malloc mmap threshold, set once at startup (`mallopt`). Measure memory and latency.
  2. Find and stop the main thread's large `mmap`/`munmap` per slider frame (reuse the buffer). Measure the pauses again.
  3. Make running jobs follow the budget by splitting their parallel stages into budget-checked chunks, instead of a second pool. Or use a single pool whose surplus threads park while a foreground view is open.
  4. Test a wide budget of all logical threads for the no-foreground loss.

#### Final verification and closure (2026-12-13; release builds of main `d00df17d` and 84 at `0fbf08c8` and `6d83ca20`; driver `final.py`)
- **Design retained: one adaptive pool.** `08143fe7` replaced the two pools with a single Rayon pool:
  - one thread per logical CPU, at nice 10;
  - while a full-resolution view is open, `background_compute::foreground_changed` parks half of the threads;
  - closing the view frees them.
- **Parking cannot block nested work** (`0fbf08c8`). A parked thread waits at most 50 ms, then re-queues itself while the same view stays open. So a pool thread that picks up a parker while it waits inside a `join` gets back to its own job within one slice, and cancellation is not held up. Test: `nested_work_finishes_while_a_view_is_open`.
- **Memory** (`6d83ca20`): `mallopt(M_MMAP_THRESHOLD, 4 MiB)` at startup, glibc only, the same as `MALLOC_MMAP_THRESHOLD_=4194304`.
  - The fixed threshold also turns off glibc's dynamic threshold, so image buffers above 4 MiB are always mmapped and are returned when freed.
  - It is a no-op elsewhere (musl). The AppImage and Flatpak runtimes use glibc.
- **Measurements:** private library, 61 RAWs. Export rows are 3 runs each; other rows are 1 run.

| Metric | main | 84 (pool + threshold) | Target |
| --- | --- | --- | --- |
| Slider p99 during export (editor open) | 189–206 ms | 82–123 ms | < 50 ms: missed (GTK, below) |
| Main-loop p99 during export sweeps | 141–162 ms | 54–69 ms | < 30 ms: missed |
| Editor open during export | 3.7–4.7 s (idle 1.05 s) | 1.1–1.5 s | close to idle: met |
| Export, nothing open | 36.1–36.3 s | 40.3–41.5 s: −11% throughput (runs −10 to −13%), +13% elapsed time (runs +11 to +15%) | within 5%: **missed** |
| Export while editing | 37.8–38.7 s | 48.1–50.8 s: −23% throughput (runs −20 to −26%), +30% elapsed time (runs +24 to +34%), against main while editing; −27% throughput (+37% elapsed) against main with nothing open | ≤ 25% reduction: met on the mean against main while editing, missed by the slowest run and against main with nothing open |
| Print preparation: slider / main-loop p99 | 169 / 171 ms | 64 / 46 ms | – |
| Peak RSS, export with editor | 4.5–5.0 GB | 4.4–4.8 GB (pool without threshold: 4.9–5.4 GB) | no regression: met |
| Settled RSS, 3 exports in a row | 726 → 896 → 936 MB | 286 → 293 → 288 MB | stable: met |
| Settled RSS after one export (nothing open / editor) | 737–759 MB / 1.12–1.17 GB | 272–292 MB / 0.62–0.66 GB | – |
| Opening a viewer on a RAW the export is developing | 1.58 s (earlier round) | 0.74 s | – |
| RAW golden and compatibility gates | – | 8/8 pass | pass: met |

- **Pool without the threshold.** Latency is the same within noise (slider p99 93–111 ms; export 40.0–41.1 s and 46.9–49.8 s). So the threshold changes memory, not speed.
- **The budget adapts during a running job.** Over four editor open/close cycles during one export:
  - background CPU was 6.6–7.3 cores while the editor was open and 8.1–9.0 cores while it was closed;
  - the old two-pool build kept about 16 threads runnable on 12 cores.
- **Remaining pauses are GTK's.** A malloc/mmap tracer (`shim/shim.c`) showed the main thread's `mmap`/`munmap` in slider stalls come from GTK's Vulkan renderer. It maps and unmaps about 2 MB buffers per frame (about 950 each in one sweep) and waits on the process-wide memory-map lock while export threads map their image buffers. PIC does not own those buffers, so they are left alone.
- **GL renderer, for comparison only.** One run with `GSK_RENDERER=gl`: slider p99 84 ms, main-loop p99 41 ms, export 47.9 s. That is slightly better than Vulkan's 82–123 / 54–69 ms. The default renderer is unchanged.
- **Throughput and elapsed time.** Throughput reduction = 1 − main time / 84 time; elapsed-time increase = 84 time / main time − 1. Means of the 3 runs: nothing open 36.23 → 40.87 s (−11.4% throughput, +12.8% elapsed); while editing 38.20 → 49.70 s (−23.1% throughput, +30.1% elapsed).
- **Suspected cause of the 11% throughput loss with nothing open** (from the code, not measured). `background_compute::run` wraps the whole of `render_for_export_sourced`, so each job's serial file read and RAW decode also occupy one of the 12 pool threads while the 6 export threads wait. On main those serial parts ran on the export threads next to the 12 global-pool threads (up to about 18 threads with work), so a thread blocked on disk or a serial decode left another to fill its core. The pool averaged 9.7 runnable threads of 12 before the editor first opened. Nice 10 is not the cause: nothing competes with it when nothing is open. A later fix would budget only the parallel stages; not done, by decision.
- **Missed targets, accepted by the owner at merge (2026-12-13):**
  - slider p99 during export under 50 ms (82–123 ms) and main-loop p99 under 30 ms (54–69 ms): GTK's renderer pauses, below;
  - export throughput with nothing open within 5% (−11%): suspected cause above;
  - throughput while editing at most 25% lower: met on the mean (−23%) only against main while editing; the slowest run was −26%.
- **Peak memory with nothing open** was 4.02–4.34 GB against main's 3.85–4.30 GB (+3% on the mean, within run-to-run noise).
- **Verified:**
  - export, print, transitions and in-flight RAW sharing in the release runs;
  - RAW gates on `0fbf08c8`: `raw_renders_match_the_recorded_baseline`, `scene2_validates_on_real_photos`, `every_camera_develops_at_native_size_through_scene2`, `an_edited_raw_matches_across_gallery_fit_and_editor`, `a_scene2_export_develops_the_raw_settings_once`, `printing_other_raws_keeps_the_viewed_frame`, `a_grid_export_running_when_a_viewer_opens_keeps_only_the_viewed_frame`, `a_legacy1_export_keeps_no_nef_frame`. The threshold commit touches only `main()`, which tests do not run;
  - the earlier round's thumbnail, scan and export-plus-scan results;
  - `background_compute` unit tests, 4/4.
- **Retained:** `b51d4067` (wiring), `08143fe7` (single pool), `0fbf08c8` (bounded parking), `6d83ca20` (memory threshold). Nothing else to remove; the temporary export-chooser hook was never committed.
- **Outcome: complete, merged into `main` on 2026-12-13** with all four commits, on the owner's decision after a final code review. It accepts the 11% throughput loss with nothing open, in exchange for halving slider p99 (−47%) and main-loop p99 (−60%), opening the editor 3.1× faster during export and print, and settling at about a third of main's memory. The `mallopt` commit (`6d83ca20`) is independent of the pool and could be reverted alone.
- **Freeze (owner, 2026-12-13):** RAW engine and performance development is frozen except for confirmed bugs, image-quality defects and significant user-facing regressions. No further performance investigations, benchmarks or optimisation experiments.
