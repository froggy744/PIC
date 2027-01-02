# App: startup, settings, themes, collage, print, screensaver, platform

Everything that is not the main browse, view and edit path.

See also: `docs/THEMES.md`, `docs/build/linux.md`, `docs/development/ui-sizing.md`.

## Tasks

| I want to change... | Read first | Then edit / rules / tests |
|---|---|---|
| Settings window | `src/settings.rs` (`SettingsWindow`), frame and search `src/settings/shell.rs` | `settings/database.rs`, `settings/menus.rs`; Library Manager `settings/library_manager.rs` (pure) + `settings/library_manager_widgets.rs` (GTK); stats `db/library_stats.rs`; metadata CSV `db/metadata_csv.rs`; registry marks `db/libraries.rs`; CSS `css/components/settings.css`; generic store `db/settings.rs` |
| Theme accent colour (Darkroom, `accent: user`) | `src/css/accent.rs`, `src/window/theme.rs` (`set_user_colour`), `src/settings/theme_designer.rs` | named colours above the theme; `docs/THEMES.md#accent-colour`; test `darkroom_takes_the_users_accent_and_other_themes_do_not` |
| Theme panel and background colour (Studio Colours, `surfaces: user`) | `src/css/surfaces.rs`, `src/window/theme.rs` (`set_user_colour`), `src/settings/theme_designer.rs` | named colours above the theme; `docs/THEMES.md#panel-and-background-colour`; test `studio_colours_takes_the_users_panel_and_background` |
| Themes (new/edit theme) | `docs/THEMES.md`, `src/css/theme_discovery.rs` | `themes/<id>/` folder (CSS); application logic in `window/theme.rs` |
| Collage | `src/collage/mod.rs` (exports) | `collage/editor.rs`, `collage/layout.rs`, `collage/model.rs`; CI `collage-sidebar-check.yml` |
| Screensaver | `src/screensaver/style.rs` (`Style::spec`, `Stage`), `src/screensaver.rs` | `screensaver/gpu.rs` + `gpu/{pile,flying,cinema,coverflow}.rs`; music: `screensaver/soundtrack.rs` (sound) + `rhythm.rs` (beats, pure); `screensaver/comb.rs` (Honeycomb) |
| Print | `src/window/print.rs` | renders via `edit::render` |
| App paths / storage | `src/app_paths.rs` | cache paths in `thumbnail/cache.rs` |

## How the files fit together

Startup, from `src/main.rs`:
1. `startup_trace::start()`; in debug builds `PIC_EXPORT_BENCH_ALBUM` runs `edit::export_benchmark::run` and exits before GTK init.
2. `adw::init()`, `register_bundled_icons()` (`resources/icons.gresource`), `register_scrapbook_fonts()` (Linux only, dlopen libfontconfig, OFL fonts from `themes/scrapbook/fonts`).
3. `db::initialize_library_manager()` (from `db/libraries.rs`, included into `db.rs`) picks the library.
4. `db::open(&library.path)` (from `db/core.rs`); existing libraries get `db::automatic_backup_if_due` on a background thread.
5. `window::build(application, connection)` (defined in `window/build.rs`, included into `window.rs`) builds the whole UI; `window.present()`.
6. DB open failure -> `library_recovery::present` (`src/library_recovery.rs`): `adw::AlertDialog` (choose/create library) parented to a tiny `adw::ApplicationWindow`; it asks again until a library opens or the user closes it.

## Files

| File | What it owns |
|---|---|
| `src/main.rs` | Entry point; adw app, icon/font registration, library open + recovery dialog. **With:** `db`, `window`, `startup_trace`, `css` |
| `src/app_paths.rs` | Storage locations (`~/.local/share/pic-rs` etc.) + legacy folder-name migration. **With:** used by `db`, thumbnail cache |
| `src/diagnostics.rs` | RSS MiB reader (`/proc/self/statm`). |
| `src/background_job.rs` | **Background job**: `run(work, done)`, work off the GTK thread with its result or failure (a panic included) handed back on it. No progress or Stop: that is `window/activity`. **With:** `settings`, `window/operation_report` |
| `src/closed_popover.rs` | **Closed popovers**: `connect_closed(closed_popover::free)` for a menu built each time it opens, so it leaves memory too. **With:** `sidebar/rows`, `albums/actions`, `window/albums`, `window/photo_actions`, `collage/editor` |
| `src/right_click_menu.rs` | **Right-click menu**: items, one look, the same keys (Up, Down, Home, End, Enter). Six of the seven menus are built here, and the photo menu's Add to Album and Apply Preset lists (`fill_scrolling`); the photo menu (an overlay) takes only its items and highlight from here, its keys through `window/key_dispatch`. Style in `css/components/right_click_menu.css`. **With:** `row_glide`, `sidebar`, `sidebar/rows`, `sidebar/folders`, `albums/actions`, `window/photo_actions` |
| `src/row_glide.rs` | Draws the **row highlight** behind a menu's items or round a sidebar list (`RowGlide::round`), follows the pointer, waits while the list scrolls. Rows must not paint a hover fill of their own. **With:** `row_highlight`, `sidebar`, `right_click_menu` |
| `src/row_highlight.rs` | **Row highlight** (pure): where the highlight is and how far it has faded in; table tests. **With:** `row_glide`, `spring` |
| `src/spring.rs` | A value following a moving target without jerks. **With:** `row_highlight`, `photostrip` |
| `src/update_check.rs` | **Update check** (#309): version order, files each package waits for (for this copy's own processor), once a day, remembered in `~/.local/share/pic-rs/updates.json`; `take_news` (#328): show Help's what-is-new pages once after an update (change `NEWS` with new pages); GitHub through `ureq`. `update_check/notice.rs`: the running app's one check, its listeners and the dot on Settings; About page rows in `settings/updates.rs`, the bell's dot, words and notice in `window/operation_progress.rs`. **With:** `settings`, `infobar`, `background_job` |
| `src/save_dialog.rs` | Shared Save picker for photo/collage export. **With:** `edit/export_batch`, `collage` |
| `src/startup_trace.rs` | `PIC_STARTUP_TRACE` markers. |
| `src/frame_watch.rs` | **Frame watch**: `watch(&widget, check)` runs a per-frame check that lasts as long as its widget and lets the screen rest: pauses after 2 s of quiet, wakes on input or anyone's frame, beats 4 times a second meanwhile. Motion a watch carries without input first (`WheelGlider::notch`) calls `wake()`. Pure `Rest` + one adapter. **Rule:** one plain endless `add_tick_callback` in the main window keeps every frame running and undoes it; plain ticks are for animations that end (and the editor and collage, while open). |
| `src/window/print.rs` | Print dialog + page layout (size presets, extras, oriented paper); `PrintPreparation` keeps each photo's raster or failure, reported in a dialog and in Activity. **With:** `edit::render` |
| `src/window/screenshot.rs` | Linux InfoBar screenshot action, timer, PNG publication and opening the capture in Draw. `screenshot/portal.rs` makes the interactive desktop request. `screenshot/tests.rs` covers watcher rescans and the GTK workflow with a private portal. **With:** `captured_photo.rs`, `portal.rs`, `window/build.rs`, `scripts/README-gui-tests.md` |
| `src/window/webcam.rs` | Take Webcam Photo… (#321): the window with the live picture, timer, mirror and choice of webcam. `webcam/camera.rs` finds the webcams and runs the GStreamer pipeline: V4L2 first, PipeWire otherwise, and in the Flatpak the camera portal. No webcam at hand: offer a `videotestsrc` with `pipewiresink mode=provide` in a private PipeWire (`wireplumber --profile policy`). **With:** `captured_photo.rs`, `portal.rs`, `clip::stream`, `css/components/webcam.css`, `scripts/bundle-video.sh` |
| `src/window/captured_photo.rs` | A photo PIC took itself (screenshot, webcam): complete file below Pictures under a free name, then into the library and the views. **With:** `scanner::index_saved_photo`, `edit::export_batch::publish_export` |
| `src/window/portal.rs` | One request to the desktop portal and its later answer. |
| `src/window/theme.rs` | Appearance theme engine: loads `themes/<id>/` CSS, corner style, applies to widgets. **With:** `css/theme_discovery.rs`, `settings` |
| `src/library_recovery.rs` | The recovery window when no library can be opened at startup. |
| `src/collage/actual_size.rs` | **Collage at 1:1** (InfoBar 1:1, Space): the editor's own canvas at the export window's size, so every control acts at once; at rest each photo gets the export's pixels (`render::tile_photo`). Drag or scroll to move. **With:** `collage/editor`, `collage/render`, `window/build.rs` (the 1:1 button) |
| `src/collage/photo_clip.rs` | The collage preview's photo clip, so tile edges match the export. The shapes and the smoothing of corners are in `tile_plan.rs` (`TileFrame`, `Rounded`, `OutlineInk`), used by the canvas and the export. |
| `src/window/theme_baseline_tests.rs` | Renders the real window in one theme to compare two revisions; run by `scripts/test-theme-baseline.sh`. |

## Whole directories

- **`src/collage/`** - `mod.rs` style: `model.rs` (899, `CollageDraft`/`CollageProject`, layout kinds), `editor.rs` (2122, `CollageEditor`), `arrangement.rs` (**Collage arrangement**: which photo sits in which slot; `place`, `swap`, `from_items` rebuilds a restored draft's tree from its rectangles; one gutter rule per layout, `Gaps`), `layout.rs` (full solve `apply` and the Spacing path `apply_spacing` over the arrangement; Fill mosaic search; seed pin `the_same_seed_gives_the_same_layout_in_every_layout_kind`), `smart_mosaic.rs` (Smart AI and Mosaic/Fit search, 40 seeded candidates in parallel with rayon), `commands.rs` (**Collage commands**: `CollageCommand` → `Effect`, `CollageHistory` Undo/Redo, `drop_target`; the editor's controls and tile gestures only send commands), `tile_plan.rs` (**Collage tile plan**, drawn by both the preview's `update_geometry` and the export), `render.rs` (collage export), `persistence.rs` (222).
- **`src/screensaver/`** - root `screensaver.rs` (3200, preferences, mosaic/pile orchestration); `mod comb; mod gpu; mod matrix; mod rhythm; mod soundtrack; mod style;`. `style.rs` (pure): `Style` and `Style::spec()` (one row per style: saved key, label, subtitle, `Stage`, default tiles, background, photo and Terminal-only flags) and `Stage` (`Wall`, `Prints`, `Flying`, `CoverFlow`, `Cinema`: Settings tile limit, player slots, decode size); table tests inline. Adding a style: the variant, its `CHOICES` entry, its spec row, and its drawing. `gpu.rs` (906, render pipeline) declares `gpu/{pile.rs (1503), flying.rs (1503), cinema.rs (489), coverflow.rs (200)}`; `matrix.rs` (252, Matrix rain easter egg). `comb.rs` (pure): **Honeycomb** covers the screen and runs off its edges; photos are cut in the decode worker with the gallery's border and roundness (`grid::cut_hexagon`), so the ordinary tiles can turn or fade them. **Flow from top right** turns the whole comb in a wave to the bottom left: `Comb::wave` says when each hexagon turns, `Player::start_wave` waits until all its photos are loaded (four local decoders), `Player::turn` is each one's progress. With music, `Pace::waves` lets only the music set their pace. `rhythm.rs` (pure): `Rhythm::hear` finds beats and liveliness, `Pace::fit` spreads the photos over the music, `Conductor::now` says on every frame whether the next photo is due; `Player::beat` takes the place of the clock. `soundtrack.rs`: the one place that knows sound, `symphonia` to decode and `libpulse-simple` opened at run time to play. With music, moving the mouse does not end the show and the display stays on.
- **`src/css/`** - `mod.rs` (196, `BASE` + per-component CSS constants, `resolve_runtime_dir`, `install_foundation`), `theme_discovery.rs` (879, scans `themes/<id>/`, parses theme metadata/CSS), `base.css`, `photo_wall.css`, `edit_mode.css`, `screensaver.css`, `square_corners.css`, platform css (`linux`/`macos`/`windows`), `components/` (partial CSS files: sidebar resize, corner style, metadata filter layout, quick filters, ...; `thumbnail_status.css` owns the gallery thumbnail marks: status bar, selection checkbox, amber warnings, compact sizes below 140 px, logic in `grid/tile.rs` `apply_status_marks` / `refresh_warning_badges` (one warning: unreachable drive `!`, else Missing, else Corrupt) / `sync_badge_scale`; the Missing badge comes from `request_missing_check`, a batched off-thread file check for shown tiles, cached 30 s on `PhotoObject::original_missing`).
- **`src/settings/`** - root `settings.rs` (2939, `SettingsWindow`, corner style, sidebar page, formats page); `tooltips.rs` (Show tooltips switch and hover behaviour); `mouse_over.rs` (Mouse over photos: Photo effect, Effect size, Drop shadow, Outline); `theme_designer.rs` ("Design your own" on the Themes page: colour choices, Reset, Use) with `theme_preview.rs` (its picture of PIC in those colours) and `one_line.rs` (two widgets on one line, or stacked where narrow); `shortcuts.rs` (Keyboard shortcuts page: the `SHORTCUTS` table, checked against `window/key_dispatch.rs`); `shell.rs` (Settings 2.0 frame: `PAGES` table, grouped sidebar, Settings search `search`/`index_pages`/`reveal`, `default_size`); `library_manager.rs` (pure Library Manager decisions: rows, status, scope, sort, `commands`, `switcher_entries`); `library_manager_widgets.rs` (GTK Library Manager: toolbar, `ColumnView` table, context menu, shortcuts, collapsible inspector); `database.rs` (Maintenance page and the library dialogs: create, add existing, restore, backup, remove others); `menus.rs` (149, feature toggles); `honeycomb.rs` (119, Honeycomb border-width preference, persisted as `honeycomb.border-width` setting).
- **`src/platform/`** - `mod.rs` + per-OS `linux.rs`/`macos.rs`/`windows.rs`: file reveal + native mount monitors.

## What a change here can break

| Change | At risk | Check first |
|---|---|---|
| Screensaver / `screensaver.rs` | GPU effects, photo picking, preferences and preview | `screensaver::` tests and `screensaver-check.yml` |
