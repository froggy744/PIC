# PIC Codebase Index

Find the row, open the file in **Start here**, and read the area's **Map** for its neighbours, rules and tests. Do not read the maps one after another: `grep -rn "<word>" AUDIT-INDEX.md docs/index` finds a feature, file or symbol in all of them.

Source code and `AGENTS.md` override this index. Domain terms are in `GLOSSARY.md`, the plans and open bugs in `docs/architecture/STATUS.md`.

## Areas

| Map | Covers | Root files |
|---|---|---|
| [window](docs/index/window.md) | main window, header, InfoBar, keys, Properties, Immersive, photo menu, marks, Activity | `src/window.rs`, `src/window/build.rs` |
| [sidebar-home-albums](docs/index/sidebar-home-albums.md) | sidebar, Library Home, Hero, scrapbook, albums, Cover Flow | `src/sidebar.rs`, `src/library_home.rs`, `src/albums_view.rs` |
| [gallery](docs/index/gallery.md) | Grid, Photo Wall, Masonry, Honeycomb, scrolling, selection, date browser | `src/grid.rs` |
| [viewer](docs/index/viewer.md) | lightbox, Compare, photostrip | `src/lightbox.rs` |
| [editor](docs/index/editor.md) | recipes, tools, filters, presets, rendering, GPU preview, export | `src/edit/editor.rs`, `src/edit/render.rs` |
| [thumbnails-raw](docs/index/thumbnails-raw.md) | thumbnail cache, decoders, RAW development, RAW Auto | `src/thumbnail.rs`, `src/develop.rs` |
| [library](docs/index/library.md) | database, scanning, imports, network shares, photo lists, filters, search | `src/db.rs`, `src/scanner.rs` |
| [app](docs/index/app.md) | startup, Settings, themes, collage, print, screensaver, platform, updates | `src/main.rs`, `src/settings.rs` |
| [checks](docs/index/checks.md) | which test to run, measuring scrolling, CI filters, traps | |

## Quick find

`src/` is left out of the paths.

| I want to change... | Start here | Map |
|---|---|---|
| Activity button, progress, operation reports | `window/activity/operation.rs`, `window/operation_progress.rs` | window |
| Albums page, bookshelf, Cover Flow | `albums/view.rs`, `albums_view.rs` | sidebar-home-albums |
| Album rows and counts, when they refresh | `window/album_list.rs` | sidebar-home-albums |
| Backup, restore, opening another library | `db/library_arrival.rs`, `window/library_opening.rs` | library |
| Missing and damaged photo lists, tidying records of moved photos | `window/missing_photos.rs`, `scanner/leftover_records.rs`, `window/damaged_photos.rs` | window |
| Card / SD import | `card_copy.rs` (rules), `sd_import.rs` (dialog) | library |
| Collage | `collage/commands.rs`, `collage/editor.rs`, `collage/layout.rs` | app |
| Collages page (saved collages) | `collages_view/mod.rs`, `db/collages.rs`, `collage/previews.rs` | library |
| Colour mixer, grading, tone curve, white balance | `edit/colour_mixer.rs`, `edit/colour_grading.rs`, `edit/tone_curve.rs`, `edit/white_balance.rs` | editor |
| Compare | `window/compare_session.rs` (rules), `window/compare_widgets.rs` | viewer |
| Context menu on a photo | `window/photo_actions.rs` (`show_photo_context_menu`) | window |
| Crop, straighten, perspective | `edit/crop.rs`, `edit/perspective.rs` | editor |
| Database table, column, migration | `db.rs` (SCHEMA), `db/core.rs` | library |
| Database save of several steps | `db/core.rs` (`write`) | library |
| Date browser | `window/date_browser.rs` | gallery |
| Delete, Trash | `window/photo_actions.rs` (`plan_delete`), `delete_setting.rs` | window |
| Draw, Text, Overlays | `edit/draw_ui.rs`, `edit/text_ui.rs`, `edit/overlays_ui.rs`, `edit/layer_hit.rs` | editor |
| Duplicates, Find Similar | `duplicate_files.rs`, `similar.rs` | library |
| Edit effect or slider | `edit/adjustments.rs`, `edit/render.rs`, `edit/live_gpu.rs` | editor |
| Edit: what follows a change, Undo | `edit/edit_change.rs`, `edit/continuous_edit.rs` | editor |
| Edit zoom, 1:1, Fit | `edit/zoom.rs` | editor |
| Escape and every shortcut | `window/key_dispatch.rs`; list shown to users: `settings/shortcuts.rs` | window |
| Export | `edit/export_batch.rs`; dialog: `window/build.rs` (`show_photo_export_dialog`) | editor |
| Favourites and ratings | `window/photo_marks.rs` | window |
| Filters (looks) and presets in Edit | `edit/filters.rs`, `edit/presets.rs` | editor |
| Folder import, excluded folders | `window/local_import.rs` | library |
| Folder watching | `window/folder_watch.rs` | library |
| Gallery place kept or restored after a change | `grid/viewport_restore.rs`, `grid/surface_layout.rs` | gallery |
| Folder view kept while other photos are shown | `grid/folder_stream.rs`, `window/photo_change.rs` | gallery |
| Gallery scrolling | `window/scroll_motion.rs`; scrollbar drag: `grid/calm_drag.rs`, its label: `window/scroll_label.rs`; wheel: `window/navigation.rs` (`WheelGlide`) | gallery |
| Gallery thumbnails: blank, blurred, slow | `grid/presentation.rs`, `thumbnail_display.rs` | gallery |
| Honeycomb, Masonry, Photo Wall | `grid/photo_wall.rs`, `grid/photo_wall_layout.rs`, `grid/honeycomb.rs` | gallery |
| Immersive Mode | `window/immersive.rs` | window |
| InfoBar | `infobar_presentation.rs` (what it shows), `infobar.rs` | window |
| Library Home, Library Hero, its honeycomb | `library_home.rs`, `library_home/hero.rs`, `library_home/comb.rs`, `library_home/arrange.rs`, `library_home/look.rs` | sidebar-home-albums |
| Metadata filters panel, search | `db/filters.rs`, `window/metadata_panel.rs`, `window/search.rs` | library |
| Missing, offline or moved photos | `scanner/missing_photos.rs`, `source/availability.rs`, `source/root_availability.rs` | library |
| Network shares (SMB, NFS) | `network_shares.rs`, `db/network_import.rs` | library |
| Photo changed: refresh every surface | `window/photo_change.rs` | window |
| Library cleared, folder removed, formats changed | `window/library_change.rs` | window |
| Leaving a library with work open | `window/workspace_session_widgets.rs` (`leave_library`) | window |
| Search text: typed, waiting, ended | `window/search_session.rs` | window |
| Photo under the pointer: rise, zoom, shadow, outline | `photo_hover.rs`, `photo_zoom.rs`, `settings/mouse_over.rs`, `css/photo_wall.css`, `grid/tile.rs` (`raise`, `zoom`) | gallery |
| Photostrip | `photostrip.rs`, `window/viewer_photostrip.rs`, `window/edit_photostrip.rs` | viewer |
| Print | `window/print.rs` | app |
| Properties | `window/properties_presentation.rs`; content: `window/photo_actions.rs` | window |
| RAW development, RAW Auto | `develop.rs`, `develop/raw_auto.rs` | thumbnails-raw |
| Rendering of an edited photo, everywhere | `edit/render.rs` (`render_decoded`) | editor |
| Scanning | `scanner.rs`, `scanner/intake.rs`, `scanner/file_work.rs`, `scanner/scan_catalogue.rs`, `scanner/preview_maker.rs`; on screen: `window/scan_view.rs` | library |
| Screensaver | `screensaver/style.rs`; its music `screensaver/soundtrack.rs`, `rhythm.rs`; Honeycomb `comb.rs` | app |
| Selection, arrow keys in the gallery | `grid/selection.rs` | gallery |
| Settings window, Library Manager | `settings.rs`, `settings/shell.rs`, `settings/library_manager.rs` | app |
| Gliding highlight (sidebar rows, right-click menus) | `row_glide.rs`, `row_highlight.rs` | app |
| Right-click menu look and keys | `right_click_menu.rs` | app |
| Sidebar rows, folders | `sidebar.rs`, `sidebar/folders.rs` | sidebar-home-albums |
| Sidebar shown, pinned, compact | `window/sidebar_presentation.rs` | sidebar-home-albums |
| Smart Albums | `db/albums.rs` (`album_membership`), `albums/rules.rs` | sidebar-home-albums |
| Sort and grouping | `window/photo_sort.rs`, `grid/grouping.rs` | library |
| Startup | `main.rs`, `window/startup.rs` | app |
| Per-frame check, idle CPU | `frame_watch.rs` | app |
| Themes, colours, CSS | `css/theme_discovery.rs`, `window/theme.rs`, `docs/THEMES.md` | app |
| Toolbar buttons | `toolbar_action.rs`, `window/toolbar.rs` | window |
| Updates check | `update_check.rs` | app |
| Videos (clips): switches, details, still, player | `clip.rs`, `clip/player.rs`, `clip/stream.rs` | viewer |
| Webcam photos, screenshots, desktop portal | `window/webcam.rs`, `window/screenshot.rs`, `window/captured_photo.rs` | app |
| Viewer: open, show, zoom, close | `lightbox/opening.rs`, `lightbox/show.rs`, `lightbox/zoom.rs`, `lightbox/visit.rs` | viewer |
| Where the gallery lands after the viewer | `window/viewer_return.rs` | window |
| Which photo an action targets | `infobar.rs` (`current_photo`) | window |
| Which photos a view lists | `window/photo_list.rs`, `db/browse_scope.rs` | library |
| Which surface is in front | `window/front_surface.rs` | window |
| Window size and view remembered | `window/session_state.rs` | window |
| Zoom slider | `window/zoom_slider.rs` | window |

## How data flows

1. **Library:** `scanner` writes `db`; `window/photo_list.rs` reads it for a destination (`sidebar::SidebarFilter`); `grid` and `lightbox` show it as `PhotoObject`s.
2. **Pictures:** `thumbnail` decodes, `thumbnail_display` delivers to grid tiles. The viewer decodes through `source.rs` and `thumbnail/viewer.rs`.
3. **Edits:** an `EditRecipe` is applied by `edit::render::render_decoded` for thumbnails, viewer, export, print, collage and filter tiles. The editor's live preview is separate: `edit/live_gpu.rs`.
4. **Window:** `window/build.rs` connects them all. A pure module decides, its `_widgets.rs` adapter is the only writer of the widgets.

### Gallery thumbnail & scroll pipeline

Moved to [the gallery map](docs/index/gallery.md#gallery-thumbnail--scroll-pipeline). Read its invariants before changing gallery scrolling or thumbnail loading.

## Keeping the index current

In the same change as the code: a new, renamed or deleted `src/` file gets its row in the area map; a new feature also gets a row in Quick find. One row per file, no line counts, one or two sentences on what it owns; history belongs in `STATUS-completed.md`.
