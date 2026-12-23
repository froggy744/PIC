# PIC Codebase Audit Index

**Purpose:** navigation map for PIC maintainers and coding agents: find a feature, understand its dependencies, then identify focused validation before editing.

| Audit metadata | Value |
|---|---|
| Verified commit | `3f57bf31adad7c2f4587b28c87fe9dbb949f63c1` (branch `main`) |
| Verification date | 2026-11-14 |
| Working tree at verification | Not clean: 26 modified + 6 new untracked source files (Honeycomb: `grid/honeycomb*.rs`, `settings/honeycomb.rs`; Immersive: `window/immersive*.rs`). This index was verified against the working tree, which includes that in-progress work. |
| Partial update | 2026-11-22 at commit `f1b4f479`: gallery thumbnail loading, scrolling and their diagnostics were re-verified and rewritten ([Gallery thumbnail & scroll pipeline](#gallery-thumbnail--scroll-pipeline), Quick-Edit rows, Sections 7-8). The rest still reflects 2026-11-14. |
| Authority | Source code and `AGENTS.md` override this index |

**Start here:** use the [Quick-Edit Guide](#6-quick-edit-guide-task---files) for entry points, the [Feature impact and validation matrix](#9-feature-impact-and-validation-matrix) for regression risks, and the [Agent navigation protocol](#10-agent-navigation-protocol) before modifications. Search for symbols in the actual checkout; line counts are exact at the verification date but drift.

`AGENTS.md` defines repository rules, permissions, testing expectations, and Git workflow. This document maps implementation, not policy.

---

## 1. Repo layout (root)

| Path | What it is |
|---|---|
| `src/` | All Rust source (single crate `pic-rs`, ~151k lines). All tests inline (`#[cfg(test)]`); 1,136 `#[test]` fns (216 `#[ignore]`d) at verification. No `tests/` dir for Rust. |
| `Cargo.toml` / `Cargo.lock` | Single binary crate, edition 2021. |
| `build.rs` | Requires `libsmbclient-dev` + `libnfs-dev`; compiles `native/*.c`; stages `themes/` + `images/` into `target/<profile>`. |
| `.cargo/config.toml` | Forces clang + mold linker. |
| `native/private_smb.c`, `native/private_nfs.c` | C shims for userspace SMB/NFS, statically linked (symbols hidden). |
| `resources/` | **Icon bundle** sources: `icon-names.txt` (Adwaita names PIC uses), `icons/` (imported by `scripts/build-icon-bundle.sh`), `custom-icons/` (PIC's own artwork), `icons.gresource.xml` (compiled into the binary by `build.rs`), prebuilt `icons.gresource`; check `scripts/tests/test_icon_names.py`. Flatpak/AppStream metainfo. Not installed by packages: `scripts/install-runtime-files.sh` (**Runtime file selection**) installs `themes/` and `images/theme/` only (the tour images in `images/onboarding/` are `include_bytes!`). |
| `themes/<id>/` | Runtime-discovered themes, 33 folders (see `docs/THEMES.md`). |
| `images/` | Bundled art (onboarding, bookshelf row template, album covers). |
| `scripts/` | GUI test harness (`test-gui.sh`, `test-gui-native.sh`, `test-gui-wayland.sh`), packaging (`PIC-build-linux-one-script.sh`; **AppImage bundle rules** `appimage-bundle-rules` + `check-appimage.sh [--release]`, tests `scripts/tests/test_appimage_bundle_rules.py`; **AppImage host check** `appimage-host-check.sh FILE.AppImage`, tests `test_appimage_host_check.py`; `build-native-packages.sh` repackages an AppImage as deb/rpm/Arch, `test-native-packages.sh` tests them in containers, see `docs/build/linux.md`), native/share/theme tests. |
| `tests/compact_sidebar_x11_drag.py` | Standalone X11 XTest smoke test for the sidebar divider (small GTK repro, not the app). |
| `.github/workflows/` | 9 path-scoped workflows (see Section 7). |
| `docs/` | Feature docs (`THEMES.md`, `GALLERY_V2.md`, `metadata-filters.md`, `experimental-live-gpu.md`, `guides/`, `development/`, ...). |
| `errors/`, `examples/`, `screenshots/`, `logo/`, `icon/`, `reports/` | Artifacts/samples, not code. |
| `.deleteme/` | Archived maintainer notes, plans and finished investigations (excluded from packages). |

## 2. Startup flow

`src/main.rs` (263 lines) is the only entrypoint:
1. `startup_trace::start()`; in debug builds `PIC_EXPORT_BENCH_ALBUM` runs `edit::export_benchmark::run` and exits before GTK init.
2. `adw::init()`, `register_bundled_icons()` (`resources/icons.gresource`), `register_scrapbook_fonts()` (Linux only, dlopen libfontconfig, OFL fonts from `themes/scrapbook/fonts`).
3. `db::initialize_library_manager()` (from `db/libraries.rs`, included into `db.rs`) picks the library.
4. `db::open(&library.path)` (from `db/core.rs`); existing libraries get `db::automatic_backup_if_due` on a background thread.
5. `window::build(application, connection)` (defined in `window/build.rs`, included into `window.rs`) builds the whole UI; `window.present()`.
6. DB open failure -> `adw::AlertDialog` recovery window (choose/create library) parented to a tiny hidden `adw::ApplicationWindow`.

## 3. Map: top-level `src/*.rs`

| File | Lines | What it does | Links to |
|---|---|---|---|
| `main.rs` | 263 | Entry point; adw app, icon/font registration, library open + recovery dialog. | `db`, `window`, `startup_trace`, `css` |
| `sidebar.rs` | 1910 | **The sidebar.** `SidebarFilter` enum, `SidebarVisibility`, the `picasa-sidebar-*` data keys, `sidebar::build()`, refresh/count functions, library and album rows, visibility, pin/hover. Re-exports the public functions of its submodules, so every `sidebar::…` path is unchanged. Split move-only into the files below (2026-12-10). | `db` (Folder/Album/SidebarCounts); called by `window/build.rs`; `sidebar-*-visible` keys via `db/settings.rs` |
| `sidebar/section_heights.rs` | 332 | **Sidebar section heights** (#296, pure): the Albums and Shared heights the user chose (`SectionHeights`), the divider positions that show them (`positions`), and what a drag end, keyboard move or Reveal All saves (`dragged`, `chosen`); `SectionsOpen` (which sections are expanded). Folders takes the rest; GTK's paned clamping does the squeeze. GTK adapter in `sidebar/section_layout.rs`. Table tests. | saved by `window/session_state.rs` (`sidebar-albums-height`, `sidebar-shared-height`, `sidebar-*-expanded`), wired in `window/layout.rs` and the library switch in `window/build.rs` |
| `sidebar/section_layout.rs` | 392 | **Section heights GTK adapter** (#296): `SectionHeightsSlot` on the sidebar, `set_section_heights`, `connect_section_heights_changed`, `set_sections_open`, `connect_sections_open_changed`, `apply_section_heights` (coalesced by `schedule_section_heights`), `install_divider_recorder` (saves on drag end), `animate_sidebar_pane_position`. Decisions in `section_heights.rs`. | `sidebar.rs` (`build`), `window/layout.rs`, `window/build.rs` |
| `sidebar/keyboard.rs` | 317 | **Sidebar keyboard navigation**: Up/Down between rows and Left/Right on folder branches (`handle_keyboard_navigation`, installed in `build`), Tab to the grid and Shift+Tab through sections, Tab from the grid back (`set_keyboard_grid_target`, own key controller: listed in `WIDGET_KEY_MAPS` of `scripts/check-presentation-owners.sh`), `is_sidebar`, the focused row's menu and rename keys (Menu, Shift+F10, F2), `focus_in_row_menu` (an open row menu keeps its keys; also read by `window/shortcuts.rs`). | `set_keyboard_grid_target` from `window/layout.rs`, `is_sidebar` from `window/shortcuts.rs` |
| `sidebar/photo_drop.rs` | 200 | **Photos dropped on the sidebar**: `connect_photo_drop` (album rows add, Smart Albums refuse, the ALBUMS heading makes a new album), row highlight, scrolling a long album list during a drag. Carried out by `photos_dropped` in `window/albums.rs`. | `grid/photo_drag.rs`, `window/layout.rs` |
| `sidebar/rebuild.rs` | 85 | **Sidebar row rebuild**: `replace_rows`, the one way sidebar rows are cleared and filled; keeps the marked destination, keyboard focus (or the nearest shown parent folder), scroll positions and the scroll-location marker. | `sidebar.rs` (the `refresh*` functions), `sidebar/folders.rs` |
| `sidebar/folders.rs` | 1152 | **Sidebar folder tree**: folder and network-share rows (`populate_folders`, `append_folder_row`, `refresh_network_shares`), branch expand/collapse and the deferred reveal (`schedule_folder_layout`, `rebuild_folder_list_from_rows`), the folder context menu, `append_folder`, `scroll_to_folder`, the folder scroll location (`set_scroll_location`). | `sidebar.rs`, `sidebar/keyboard.rs`; `append_folder` from `window/scan_view_widgets.rs`, `scroll_to_folder` from `window/build.rs`, `layout.rs`, `photo_actions.rs`, `set_scroll_location` from `window/layout.rs` |
| `sidebar/rows.rs` | 341 | **Sidebar rows and headings**: icon slot, count column, `append_filter`, `append_album_filter`, `collapsible_heading`, mode-toggle presentation, `sidebar_action_button` (also used by `window/photo_actions.rs`), section Reveal All menu, `attach_row_menu` (every row menu: right click and keyboard), `set_expanded_state` (screen readers), `format_count`. | `sidebar.rs`, `sidebar/folders.rs` |
| `sidebar/tests.rs` | 1399 | The 15 `sidebar::tests` (14 need a display; run each by name in its own process under Xvfb). | — |
| `albums_view.rs` | 2930 | Album-browse views (incl. Cover Flow album wall); re-exports `albums/` helpers. | `albums/`, `coverflow.rs`, `db` |
| `app_paths.rs` | 561 | Storage locations (`~/.local/share/pic-rs` etc.) + legacy folder-name migration. | used by `db`, thumbnail cache |
| `coverflow.rs` | 862 | OpenGL perspective Cover Flow (dlopen GL); shared by albums and screensaver. | `albums/`, `screensaver/` |
| `diagnostics.rs` | 13 | RSS MiB reader (`/proc/self/statm`). | |
| `image_format.rs` | 347 | Format registry (JPEG/HEIC/RAW/SVG...), per-format enable settings, RAW+JPEG pair mode. | `scanner`, `thumbnail`, `db` settings |
| `infobar.rs` | 1997 | `InfoBar` struct: bottom info/toolbar (photo metadata, ratings, photo actions row, multi-selection strip; its actions drop their text labels for icons with tooltips when the labelled strip cannot stay centred, `fit_selection_strip_labels`, display tests `multiselection_strip_*`). The GTK adapter for **InfoBar presentation**: callers report events (`show_gallery_focus`, `show_gallery_selection`, `show_date_browser_selection`, `set_lightbox_shown`, `show_lightbox_photo`, `set_date_overview_shown`, `set_page`, `photo_updated`, `clear_photo`); `apply` writes only what changed (`WrittenPhoto`: metadata via `PhotoSummary`, preview only when its inputs change). Owns the **current photo**: `current_photo()` is what every photo action anchors on (there is no `selected_photo` cell). | `window/build.rs`, `window/layout.rs`, `window/albums.rs`, `window/photo_actions.rs`, `window/properties_widgets.rs` (Properties button) |
| `infobar_presentation.rs` | 671 | `infobar::presentation` (`#[path]` child of `infobar.rs`): pure model, no GTK. `InfoBarPresentation::handle(InfoBarEvent)` -> `target()` (`InfoBarTarget`: metadata or selection strip, shown photo, collage, enable rules). `PhotoSummary::of(PhotoFacts)` formats the metadata row. Table tests inline. | `infobar` |
| `infobar_responsive_tests.rs` | 506 | Responsive tests for the InfoBar. | `infobar` |
| `library_home.rs` | 1131 | `LibraryHome` dashboard (Home cards: recent, favorites, albums, scrapbook entry). Library Hero: `CinematicHome::show_hero` picks the hero, then Home upgrades cached stand-ins; hero options menu (`install_hero_menu`, `HeroCommand`, `connect_hero_command`, carried out in `window/build.rs`). See `docs/library-hero.md`. | `db/library_home.rs`, `library_home/hero.rs`, `library_home/scrapbook.rs`, `sidebar::SidebarFilter` |
| `library_home_tests.rs` | 654 | Home dashboard tests. | `library_home` |
| `metadata_index.rs` | 213 | Cancellable metadata-only backfill (off GTK thread). | `db`, `scanner` |
| `nav_transition_trace.rs` | 27 | PIC_NAV trace helper for navigation transitions. | |
| `network_picker.rs` | 378 | Direct-share import picker UI (Linux-only, `#[cfg(target_os = "linux")]`). | `network_shares` |
| `network_shares.rs` | 517 | Userspace SMB+NFS facade (`visit_scan`, `Entry`); no kernel/GIO mounts. (Linux-only.) | `smb_transport`, `private_smb`, `private_nfs` |
| `photo_object.rs` | 399 | `PhotoObject` (glib subclass; NOT Send/Sync) - the runtime photo row used by grid/lightbox. | `db::Photo`; used by `grid`, `lightbox`, `collage` |
| `photo_loading.rs` | 160 | **Photo loading dots**: the four dots over a loading photo (`build`, `set_active`) and their Settings > Effects switch (`saved`, `save`, `apply`). Look and motion: `.photo-loading` in `css/base.css`. | `lightbox`, `edit/editor.rs`, `edit/original_pane.rs`, `settings`, `window/library_settings.rs` |
| `photostrip.rs` | 1053 | **Photostrip**: the thumbnail row under the open photo. One drawn widget (`Track`, only the thumbnails on screen), pure `StripLayout`, cached thumbnails a few at a time off the GTK thread (never a RAW develop), badges, the saved switch (`saved`, `save`, `apply`, `toggle`) and thumbnail height (`saved_size`, `save_size`, `apply_size`; dragged by the top edge, `grip`). Corners are read from a hidden `.thumbnail` (`corner_radius`). Interface: `Photostrip::new(click, menu, resized)`, `show(photos, current)`, `show_position(current, beside)`, `show_picked(ids)` and `fit_height()`. Tests: `photostrip_tests.rs`. Look: `css/components/photostrip.css`. | `thumbnail_display`, `window/viewer_photostrip.rs` |
| `photo_texture.rs` | 103 | Edited-thumbnail paintable helper (`edited_thumbnail`, path+rotation+recipe keyed). | `edit::render`, `thumbnail` |
| `private_nfs.rs` | 576 | Rust side of the userspace NFS client (dlopen libnfs). (Linux-only.) | `native/private_nfs.c`, `network_shares` |
| `private_smb.rs` | 309 | Rust side of the userspace SMB client (dlopen libsmbclient). (Linux-only.) | `native/private_smb.c`, `smb_transport` |
| `background_job.rs` | 76 | **Background job**: `run(work, done)`, work off the GTK thread with its result or failure (a panic included) handed back on it. No progress or Stop: that is `window/activity`. | `settings`, `window/operation_report` |
| `update_check.rs` | 438 | **Update check** (#309): version order, files each package waits for, once a day, remembered in `~/.local/share/pic-rs/updates.json`; GitHub through `ureq`. `update_check/notice.rs`: the running app's one check, its listeners and the dot on Settings; About page rows in `settings/updates.rs`, the bell's dot, words and notice in `window/operation_progress.rs`. | `settings`, `infobar`, `background_job` |
| `csv_file.rs` | 104 | **CSV file**: `save(destination, header, fill)`, the one CSV writer (quoting, temporary file, rename). | `db/metadata_csv`, `window/operation_report` |
| `save_dialog.rs` | 92 | Shared Save picker for photo/collage export. | `edit/export_batch`, `collage` |
| `sd_import.rs` | 1199 | Camera/SD-card import (mount detect, preview, blake3 dedupe, copy). | `scanner`, `db` |
| `smb_transport.rs` | 1639 | Runtime-dlopened libsmbclient transport (SMB URI parsing, browsing, download). (Linux-only.) | `network_shares`, `private_smb` |
| `source.rs` | 875 | Viewer read lanes: `ViewerReadContext`/read gate, viewer source cache, folder/file availability cache. | `lightbox`, `thumbnail` |
| `source/availability.rs` | 76 | **Photo availability** (candidate 50): `Availability::decide(source_reachable, original_missing, corrupt)`, the one offline > missing > corrupt order used by the tile badge, `FilesChoice::keeps` and the viewer (`PhotoObject::availability`/`original_readable`). Table test. |
| `source/root_availability.rs` | ~700 | **Root availability** (candidate 96.2): `RootAvailability` (`source::roots()`), the one owner of imported-root reachability: `open_library` (local roots answered within a short wait, shares in the background), `set_roots`/`add_root`, `refresh` (deduplicated per root, last answer kept), `state`/`reachable` (never probe), `publish_folders`/`folder_reachable`, a listener on change, a stall watchdog (4 s) and at most 8 probes in flight; `RootProber` seam with `FileSystemProber` and a scripted test adapter. The window side (`AvailabilityUi`, `install_mount_watch`, `refresh_availability_now`) is in `window/availability.rs`; `db::folders` only reads it. | `db/photos.rs`, `window/availability.rs`, `window/build.rs` |
| `similar.rs` | ~390 | **Similar photos**: `find(connection, id)` ranks a photo's versions (metadata and file number) and look-alikes (512-bit gradient fingerprint of cached thumbnails, remembered for the session; `LOOK_ALIKE` threshold); `query` / `queried_photo` are its search text. Read by `BrowseScope::predicate` (members) and `photo_list` (order, sections for `GroupMode::Similar`, details, RAW+JPEG shown separately); `window/result_heading.rs` says the result, and missing thumbnails, above the grid; opened by the photo menu through `PhotoActionContext::find_similar` (`window/build.rs`). Trace: `PIC_SIMILAR` under `PICASA_TRACE`. |
| `duplicate_files.rs` | ~400 | **Duplicate files**: `retain(photos)` keeps photos whose picture is in another file too (same size or same shot, then a sample, then the whole file; JPEGs through `picture_hash`, without embedded text; links to one file skipped) and returns the sets and how many could not be checked; `rank` puts the copy to keep first, `extras` lists what Select Extra Copies selects (never a copy with its own edits or album, never the last one there). Run by `FilesChoice::Duplicates`; `window/result_heading.rs` says the result above the grid. |
| `source/original_probe.rs` | 233 | **Original probe** (candidate 50, smaller version): `OriginalProbe::shared().check(path, folder_id) -> Option<bool>`, a bounded "original still there?" check any thread can call (per-thread helper, 2 s stall, stalled folders skipped 60 s, at most 4 stuck checks), plus `folder_stalled`/`mark_stalled`. Used by Files → Missing (`FilesChoice::keeps`); the badge probe in `grid/tile.rs` shares its stalled folders. Fake-check tests. | `db/files_choice.rs`, `grid/tile.rs` |
| `startup_trace.rs` | 31 | `PIC_STARTUP_TRACE` markers. | |
| `thumbnail_display.rs` | 776 | Display-worker pool: decodes thumbnails on background threads, hands paintables to GTK (`DisplayRequest`/`DisplayCompletion`). | `thumbnail`, `grid` |
| `thumbnail_trace.rs` | 39 | `PICASA_TRACE` thumbnail markers. | |
| `toolbar_action.rs` | 75 | **Toolbar actions** (candidate 52): the one way to build header-tools and InfoBar buttons (`icon`, `toggle`, `menu`, `row`, `adopt`; class `pic-toolbar-action`, `SPACING` 4 px, accessible name). Geometry in `css/components/toolbar_actions.css` (+12), colours `pic_toolbar_*` in `toolbar_action_colours.css` (−1). Display test `toolbar_actions_share_one_geometry` (`window/responsive_tests.rs`, per theme via `scripts/test-toolbar-actions.sh`). | `infobar.rs`, `window/toolbar.rs`, `window/immersive.rs`, `window/metadata_panel.rs`, `window/build.rs` |
| `scroll_trace.rs` | 25 | Scroll tracing helpers. | |
| `window.rs` | 898 | Window module root: filter<->gallery wiring, sort/group/last-view settings, `PhotoActionContext`, filter persistence; `include!`s `operation_progress`, `build`, `startup`, `search`, `availability`, `albums`, `photo_actions`, `library`, `print`; declares `metadata_panel`, `date_browser`, `local_import`, `photo_layout`, `layout_settle`, `theme`, and the responsive/immersive test modules. | everything |

## 4. Map: module directories

### `src/window/` - main window assembly (the hub)

| File | Lines | What it does | Links to |
|---|---|---|---|
| `build.rs` | 7470 | `window::build()` - assembles the entire main window: sidebar+gallery split, header, InfoBar, export dialogs, scan/import wiring, lightbox hookup. **Biggest file in the app.** `include!`s `dialogs`, `navigation`, `shortcuts` (in-fn), `layout`, `toolbar`, `immersive`. | everything |
| `layout.rs` | 3087 | Gallery/window layout management: split positions, panel sizing, responsive rules, immersive slide/normal widths. Included from a `window::build` fn (returns the layout widget tuple). | `window/build.rs`, `grid` |
| `raw_auto.rs` | 196 | RAW Auto selection job, progress, Stop and guarded undo for the last batch. | `photo_actions`, `develop::raw_auto`, `db/history.rs`, `photo_changed` |
| `photo_actions.rs` | 3019 | Photo context menus, bulk edit-recipe ops, trash actions. The menu's favourite item calls `photo_mark_commands`. `trash_photos` (Trash, then one **photo change** for the photos trashed, also after a part-way failure) and `rotate_current_photo` (saves the rotation, then one photo change; the InfoBar Rotate button calls it). Bulk edits, rename and Properties tags also report through `photo_changed`. | `infobar`, `db`, `edit`, `window/albums.rs`, `window/photo_mark_commands.rs` |
| `front_surface.rs` | 633 | **Front surface**: pure `front(Page, lightbox_shown, compare_shown, DateBrowser) -> Front` (one page-first precedence; Compare is a cover input like the viewer, attached with `attach_compare`), `gallery_covered`, `FrontState`/`change` and the `FrontEvents` dispatcher, all table-tested; `FrontSurface` reads the stack page, the viewer and the date browser live (`current`, `gallery_covered`, `date_browser`) and caches nothing; `connect_changed` delivers **front changes** (display test `front_surface_reports_viewer_page_and_date_browser_changes`), `date_browser_changed` is called where the date browser is activated or left. Every window routing check asks it. | `window/build.rs`, `window/shortcuts.rs`, `window/layout.rs`, `window/toolbar.rs`, `window/photo_mark_commands.rs` (via `PhotoActionContext::front`) |
| `compare_session.rs` | 2435 | **Compare session** (candidate 38): pure, no GTK. Reference + candidates from the gallery selection, the **Compare layout** (candidate 39: `layout() -> CompareLayout`, `Side`, `pane_at`/`side_of`, "pairs start on the left", the last pair restored on reopen), view sync (candidate 40: `load_started`/`is_loading`/`pane_ready`/`take_over`, `view_reported -> Option<Vec<ViewCommand>>`, `view_changed`), active pane, sync, per-pane views (zoom + normalised centre), per-pane generations and `PaneTicket` staleness, removal, pairs (`pin`/`unpin`/`step_pair`), `swap_roles`, `open_on_view` (one photo, whole view) and the `GalleryReturn`. 16 table tests. | `window/compare_widgets.rs` |
| `compare_widgets.rs` | 2094 | **Compare Mode adapter** (candidate 38), the only owner of the `CompareSession` and the only writer of Compare's cover: two embedded `Lightbox` panes (`set_embedded_close_handler`, `set_photo_ready_handler`, `viewport_center`/`set_viewport_center`/`set_pan_handler`), bar (position, Promote, Sync, Done), a pin per side (opens unpinned: wheel/keys step both sides in pairs; a pin keeps one side and the other browses; one photo selected browses the whole view; opens from the viewer and returns to it; Shift+C and the button toggle; reopening on a photo of the last pair restores its sides; `render` draws the session's `CompareLayout`), flat icon+label bar controls (Promote insensitive while paired), a subtle accent highlight on the active pane's header, muted file-name titles with full-name tooltips (`css/components/compare.css`, Lucide `compare-sync-symbolic`). `open`, `run_key`, `set_one_to_one`/`request_slider_zoom`/`current_zoom` for the InfoBar, `photo_objects`/`pixels_changed`/`marks_changed`/`photos_removed` for `photo_change_widgets`, `CompareHooks` out (active photo, zoom, 1:1, gallery restore). A cover over the gallery (`FrontSurface::attach_compare`), not a stack page. Owner rule `compare-session`. Display test `compare_opens_steps_promotes_and_returns_to_the_gallery`. | `lightbox`, `window/front_surface.rs`, `window/build.rs` |
| `viewer_photostrip.rs` | 986 | Ties the **photostrip** to the viewer and to Compare (`build_for_compare`, a second strip in Compare's own layout; clicks to `CompareWidgets::show_photo_at`): click to `Lightbox::go_to`, Ctrl/Shift click to **`Picks`** (the picked photos are the gallery selection; `InfoBar::viewer_picking` shows them and lets marks act on them), updates from the photo and photos changed handlers, a new sort or filter (`follow_gallery` to `Lightbox::replace_photos`), when it shows (not in full screen or Immersive Mode) and the viewer's bottom margin that keeps the photo clear of it. The InfoBar's Photostrip button is `StripButton`. Display tests `the_strip_follows_the_viewer_and_leaves_room_for_the_photo` and `ctrl_and_shift_clicks_pick_photos_and_the_edge_drags` (real pointer). | `photostrip`, `lightbox`, `window/build.rs`, `window/immersive.rs` |
| `edit_photostrip.rs` | 125 | The editor's **photostrip** (`EditPhotostrip`): the photos Edit was opened from, beside the page the editors come and go on. A click runs the save and the move wired in `window/build.rs` (`edit_moving`, `edit_visit`): `EditEditor::save_changes_handle` (writes only a changed edit; false keeps the photo open), then a new editor with `restore_view` (tab, panel width). Display tests `the_edit_strip_saves_and_keeps_the_tab_from_*` (`immersive_tests.rs`). | `window/build.rs`, `edit/editor.rs`, `photostrip` |
| `front_mirrors.rs` | 126 | **Front mirrors**: the one `FrontSurface::connect_changed` listener that feeds the InfoBar (viewer, date overview, page with its selection refresh), Properties (viewer, page allowed) and the metadata panel (viewer open, navigation view; destination changes through `NavigationFilter::connect_changed`, coalesced into one high-priority idle). Owner rule `front-mirrors`. | `window/front_surface.rs`, `infobar`, `window/properties_widgets.rs`, `window/metadata_panel.rs` |
| `zoom_slider.rs` | 227 | **Zoom slider** decision, pure: `mode_for(Front)` (viewer: Photo, editor: Edit, else Thumbnails), `spec(mode)` (range, steps, rounding, tooltip), `wheel_step`, and the conversions `thumbnail_value`/`thumbnail_width` and `photo_value`/`photo_scale` (Fit 0, 100% 50, max 100). Table tests inline. | `window/zoom_slider_widgets.rs`, `window/build.rs` (slider input) |
| `zoom_slider_widgets.rs` | 191 | **Zoom slider** GTK adapter, the only writer of `info.grid_zoom`'s range, steps, tooltip and shown value: a `FrontSurface::connect_changed` listener that switches mode and shows the surface's zoom; `show_thumbnail_width` / `show_photo_zoom` / `show_edit_zoom` apply only in their mode. Owner rule `zoom-slider`. Display test `the_slider_follows_the_front_and_ignores_other_surfaces_zoom`. | `window/front_surface.rs`, `infobar` |
| `session_state.rs` | 828 | **Window session**, pure: the session keys, their defaults and clamps, the view encoding, `SessionState::load` and `record(SessionChange)` (one change, or the `LeaveSnapshot` saved on close and before a library switch). `SessionStore` is the seam (SQLite `Connection` in the app, an in-memory map in its table tests). Owner rule `session-state`. | `window/build.rs` (startup, switch, close), `window/layout.rs` and `window/sidebar_widgets.rs` (split widths) |
| `library_settings.rs` | 496 | **Library settings** (candidate 67): `LibrarySettings::open` clears the session-only filters (rating, metadata) and reads sort, gated date grouping, tooltip visibility and `ThumbnailPreferences`; `read` only reads. `apply_process_wide` (High quality thumbnails) and `apply_to_gallery` (no setter persists) are the GTK side. Table tests on an in-memory settings table; ignored display test `a_library_switch_applies_the_settings_startup_applies` drives the real switch A → B → A → C under private `XDG_*`. The size with none saved goes through `Gallery::adopt_default_zoom` (`grid/virtualization.rs`). | `window/build.rs` (startup and the library switch) |
| `scroll_motion.rs` | 447 | **Gallery scroll motion**, pure: `ScrollMotion` decides whether a move starts a scrub, when a scrub samples its target, when scrolling has settled (`SettleTicket`) and what each pump frame does (`PumpFrame`). `ALL_PHOTOS` and `FOLDERS` hold each gallery's numbers side by side. Table tests inline. Owner rule `scroll-motion`. | `window/build.rs` (the two galleries' value-changed handlers, pump ticks and settle timers) |
| `album_list.rs` | 226 | **Album list** decision (candidate 17, pure): `AlbumChange` (Edited, PhotosChanged, BrowseChanged, Appearance, Shown, LibraryOpened), `plan` (sidebar rows / home, now / worker / batched), `AlbumListState` (per-surface generations, library epoch, batching). Table tests. | none |
| `album_list_widgets.rs` | 221 | **Album list** GTK adapter `AlbumList`: the only writer of the sidebar album rows (`db::albums`, whole albums) and the Albums home (`browse_albums` under `albums_home_scope`); `changed(change)`, `sidebar_albums`, `attach_sidebar`, `attach_home`; worker recounts, stale results dropped. Owner rule `album-list`. `PhotoActionContext.albums`. | `window/album_list.rs`, `sidebar`, `albums_view`, `db` |
| `collection_navigation.rs` | 245 | **Collection navigation** decision (candidate 18, pure): `next_stop` (sidebar order, skip empty, wrap, land first/last), `FolderRows` (photo folder → shown row), `landing`. Table tests. | `sidebar::SidebarFilter` |
| `collection_navigation_widgets.rs` | 635 | **Collection navigation** GTK adapter `CollectionNavigation`: worker plan through the photo-list pipeline, stale drops (destination, search, viewer, library), queued presses, `enter_destination` bookkeeping, viewer opens on the gallery's objects. Owner rule `collection-navigation`. Display tests `viewer_up_and_down_*`. | `window/photo_list.rs`, `window/layout.rs` (`enter_destination`), `lightbox` |
| `scan_job.rs` | 718 | **Scan job** (candidate 79, pure apart from `stop_for_cleared_database`): `ScanJob` with private fields; `queue_import`, `begin_refresh` / `refresh_ready`, `retry`, `begin_maintenance`, `start_next`, `finished` / `cancelled`, `stop`, `leave_library`; also `ScanJobKind` and `PhotoScanRequestReason`. | `scanner::ScanControl`, `window/activity` |
| `scan_view.rs` | 2011 | **Scan view** reducer (candidate 19, pure): `ScanView::admit` (generation, reset, Stop gate), `on_event` (append admission, in-place rereads, rebuild rules, job bookkeeping on Finished/Cancelled, messages) returning `ScanEffect`s, `begin_tick` / `end_tick` (batches 192 photos, 128 tiles; sidebar counts at 50 photos or 250 ms). Sees the window through `ScanViewFacts`. Table and event-sequence tests. | `scanner::ScanEvent`, `window/scan_job.rs`, `db::BrowseScope` |
| `scan_view_widgets.rs` | 487 | **Scan view** GTK adapter: the 50 ms scan timer (`install(ScanTimerParts)`), refresh-prepare events, at most 64 events / 8 ms per tick, effects through `photo_changed`, `refresh_smart_album_counts`, `refresh_grid`; prints `PIC_WATCH` / `PIC_SCAN_UI` / `SCAN FAILED` / `SCAN COMPLETE` lines. | `window/scan_view.rs`, `window/library.rs`, `sidebar` |
| `folder_watch.rs` | 459 | **Folder watch** (candidate 87, pure): `watch_targets` (the watched folders and their catalogued subfolders, each mapped to its imported root via `watch_scan_root`), `FolderWatch::reconcile` (`WatchPlan`: monitors to cancel and add, catch-up roots; another library drops everything), `changed`, `due` (750 ms quiet, never while a scan runs, longest-quiet root first), `clear_pending`. Table tests. | `db::Folder` |
| `folder_watch_gio.rs` | 147 | **Folder watch** GIO adapter `FolderWatcher`: owns the `gio::FileMonitor`s, the observable probe (no direct network sources; `is_dir` locally, cached availability for URIs), `rebuild`, `take_due`, `clear_pending`; prints `PIC_WATCH rebuild` / `event` / `dispatch` and `WATCH ERROR`. | `window/build.rs` (`rebuild_folder_watches`, the 250 ms watch poll, maintenance cancel) |
| `photo_list.rs` | 336 | **Photo list** (candidate 15): `PhotoListRequest` (filter, `BrowseScope`, sort, `favorites_only`), `photo_list` (query, formats, RAW+JPEG pairing, Recently Added limit, Files check, then Folder stream / History order / sort; returns photos plus pairing mode and pair folders), `photo_list_has_photos` (no ordering). Owns `collection_photos`, `limit_recently_added`, `apply_files_check`. No GTK; used by the grid refresh, startup, library switch and collection navigation. Owner rule `photo-list`. | `db`, `image_format`, `window/library.rs` (sorting) |
| `photo_change.rs` | 328 | **Photo change** decision (candidate 16, pure): `ChangeKind` (Marks, Recipes { more_coming }, Rotated, Renamed, Tagged, Trashed, Indexed, Removed) + `ChangeView` -> `FanOut` (shown photo keep / refresh front surface / clear, Library counts, album counts, `Membership`). Table tests. | `window/photo_marks.rs` (`Membership`) |
| `photo_change_widgets.rs` | 504 | **Photo change** GTK adapter `photo_changed(context, PhotoChange)`: gives the new values to the gallery's objects and tiles, the viewer's own objects, the shown and menu photo; then the fan-out. Only writer of `InfoBar::photo_updated` and the Library counts after a change (owner rule `photo-change`) and of the gallery's marks with `photo_mark_commands` (`photo-marks`). Trace: `UI TRACE photo_change` under `PICASA_TRACE`. Display tests `a_scan_update_reaches_the_viewer_and_its_properties`, `untagging_under_a_tag_filter_drops_the_photo`. | called from `window/photo_mark_commands.rs`, `window/photo_actions.rs`, `window/build.rs` (editor saved), `window/scan_view_widgets.rs` (scan events) |
| `photo_marks.rs` | 581 | **Photo mark plan**: pure (no GTK). `plan(MarkRequest) -> Option<MarkPlan>`: which photos a `MarkIntent` changes per `MarkFront` (gallery selection with anchor fallback, lightbox photo only, collage ticks), the new value (favourite: remove only when all are; stars clear a shared rating; digits set) and the `Membership` effect (keep, remove from Favourites, rebuild for rating views and metadata Favourite/Rating filters). Table tests inline. | `window/photo_mark_commands.rs` |
| `photo_mark_commands.rs` | 643 | **Photo mark commands**: the GTK adapter and only writer of favourites and ratings (`run`, `preview` for the menu label, `reload_shown_photo` after a folder favourite). Writes once (`db::set_favorite_for_photos` / `set_rating_for_photos`), then reports one **photo change** (`photo_changed`), which refreshes every surface; a failed write changes nothing and shows an `OperationProgressUi` notice. Trace: `UI TRACE photo_mark` under `PICASA_TRACE`. | called from `window/build.rs` (heart, stars, digit keys), `window/photo_actions.rs` (menu), `window/layout.rs` (folder favourite) |
| `metadata_panel.rs` | 2313 | Right-side metadata/facet explorer panel; queries run off-thread. GTK adapter of the **metadata panel presentation**: `sync_view` is the one writer of the panel's visibility; inputs `set_lightbox_open` (only a pinned panel stays in the viewer; `height_over_viewer` moves the viewer down, test `the_filter_panel_opens_in_the_viewer_and_filters_it`), `set_compare_open`, `library_opened` (carries the pin), `set_navigation_view` (both from Front mirrors), `set_immersive` (Immersive Mode). Owner rule `metadata-panel`. | `db/filters.rs`, `window/metadata_panel_presentation.rs` |
| `metadata_panel_presentation.rs` | 193 | **Metadata panel presentation**: pure (`panel_shown`, `toggle_shown`, `closes_on_entry`). Table tests inline; window test `leaving_immersive_shows_the_metadata_panel_only_when_toggled` (`immersive_tests.rs`). | `window/metadata_panel.rs` |
| `navigation_filter.rs` | 89 | **Navigation filter**: the sidebar destination (`SidebarFilter`) with `connect_changed`; replaces `Rc<Cell<SidebarFilter>>`. Front mirrors subscribes to follow destination changes on the Photos page. | `window/front_mirrors.rs` |
| `library.rs` | 1697 | Folder navigation, grid refresh, viewport anchoring per `SidebarFilter`. `browse_destination` / `browse_scope` map a sidebar destination and search onto the **browse scope** (`albums_home_scope` for the Albums home); the grid refresh runs the **photo list** pipeline on a worker and applies it while current (`apply_photo_list_pairing`); `show_photo_list_now` shows a GTK-thread list (library switch, collection navigation) after invalidating running refreshes; `toolbar_rating_applies` decides where the toolbar rating counts (not on Ratings / Rating(n)); `scan_may_append_new_photos` gates the scan's progressive appends. | `sidebar`, `grid`, `db` |
| `print.rs` | 2344 | Print dialog + page layout (size presets, extras, oriented paper); `PrintPreparation` keeps each photo's raster or failure, reported in a dialog and in Activity. | `edit::render` |
| `navigation.rs` | 972 | Navigation helpers: wheel glide, sidebar crossfade, destination planning, search focus. | `sidebar`, `grid` |
| `immersive.rs` | 816 | Immersive (chrome-hidden) mode; **`include!`d inside `build.rs`** after the live widgets exist. Presentation-only: chrome edges are `gtk::Revealer` overlays over the gallery, so revealing never reflows Honeycomb/Photo Wall cells. State cells (`immersive_active`, `immersive_sidebar_shown`, toggle/reveal slots) live in `build.rs`. | `window/build.rs` |
| `screenshot.rs` | 221 | Linux InfoBar screenshot action, timer, PNG publication and opening the capture in Draw. `screenshot/portal.rs` handles the interactive desktop request. `screenshot/tests.rs` covers watcher rescans and the GTK workflow with a private portal. | `scanner::index_saved_photo`, `edit::export_batch::publish_export`, `window/build.rs`, `scripts/README-gui-tests.md` |
| `local_import.rs` | 74 | Folder imports: registers a local or card folder and queues it on the scan job (`queue_local_import`); saves stopped network imports as paused (`pause_network_imports`). | `db`, `window/scan_job.rs`, `window/build.rs` |
| `operation_progress.rs` | 501 | `OperationProgressUi` - status row (scan/export/import progress). | `window/build.rs` |
| `availability.rs` | ~460 | The window side of root availability: `install_mount_watch` (from the start of window build), `AvailabilityUi` (folder view read off the GTK thread, applied only on change unless forced), `refresh_availability_now`, `open_library_roots`; unavailable-photo dialog, thumbnail recovery. | `source.rs`, `thumbnail`, `db` |
| `albums.rs` | 483 | Album UI actions from the window (create/delete, cover); after an edit `albums_edited` tells the **album list** (`AlbumChange::Edited`), photo changes `refresh_smart_album_counts` (`PhotosChanged`), folder removal `refresh_sidebar_after_folder_change`. The one Add to Album list (`show_album_popover`, `build_album_popover`; the InfoBar's is built each time it opens, `configure_infobar_album_menu`) for the InfoBar, photo menu and Properties **+ Album**, manual albums only; the one New Album dialog (`show_create_album_dialog`, Album or Smart Album) for the sidebar and Add to Album; `OPEN_ALBUM_ACTION` (`win.open-album`) opens an album as its sidebar row does. | `db/albums.rs`, `infobar` |
| `date_browser.rs` | 406 | Year/month date browser strip. `back()` (Escape, Backspace, mouse Back) and `forward()` (mouse Forward; history filled by Back, cleared by any other navigation); mouse buttons reach it through `key_dispatch::mouse_command` (slots `date_browser_back_slot` / `date_browser_forward_slot` in `window/build.rs`). Display tests `browser_navigates_year_month_and_unknown_without_losing_indices`, `forward_history_ends_with_any_other_navigation`. | `grid`, `db` |
| `photo_layout.rs` | 339 | Per-section layout persistence (view layouts saved by filter; includes Honeycomb). | `sidebar::SidebarFilter` |
| `search.rs` | 387 | Search entry wiring + folder/photo suggestion popovers. | `db/filters.rs` |
| `theme.rs` | 834 | Appearance theme engine: loads `themes/<id>/` CSS, corner style, applies to widgets. | `css/theme_discovery.rs`, `settings` |
| `toolbar.rs` | 644 | Header toolbar contents (returned tuple from `window::build`). The rating filter button is insensitive on the sidebar rating destinations (`rating_filter_scope_slot`, synced on navigation and library switch). | `window/build.rs` |
| `dialogs.rs` | 110 | Folder statistics dialog, close confirmation. | `db` |
| `layout_settle.rs` | 135 | Coalesces burst width changes (e.g. animated sidebar) into one layout update. | `window/layout.rs` |
| `sidebar_presentation.rs` | 1063 | **Sidebar presentation module**: pure state machine (no GTK/db/clock). `SidebarPresentation::handle(SidebarEvent)` -> `scene()` (`SidebarScene`: visibility, placement split/immersive overlay, page, collapsed/show, pin/hover, widths). Breakpoint and leave timers are `SidebarTimer`s with generations. Transition tests inline. | `window/sidebar_widgets.rs` |
| `rail_labels.rs` | 216 | The titles under the compact rail's icons (`RailLabels::set_shown`): they fade and fold away together when the rail gets too narrow for them. Test `the_rail_titles_fold_away_and_back_while_it_is_dragged` (`immersive_tests.rs`). | `window/layout.rs` |
| `sidebar_row.rs` | 454 | **Sidebar row**: the widget that holds the compact rail and the split view and gives the panel one moving edge (`show_rail`, `set_rail_shown`, `RailMotion`); the pages cross-fade in place, and window buttons on the left stand still (`hold_corner`). Driven only by `SidebarWidgets`. |
| `sidebar_widgets.rs` | 573 | `SidebarWidgets`: the one GTK adapter. `dispatch(event)` applies the scene (writes only what changed, queues re-entrant events), persists `compact-sidebar-enabled`, runs timers, moves the sidebar shell between the split and the immersive overlay. Trace: `PIC_SIDEBAR_TRACE=1`. | built in `window/layout.rs`; used by `layout.rs`, `immersive.rs`, `build.rs` |
| `workspace_session.rs` | 444 | **Workspace session**: pure (`WorkspaceSession`, `CollagePhase`, `EditOrigin`, `ReturnRoute`, `Teardown`). Table tests inline; window test `edit_toggle_returns_an_outside_photo_to_the_viewer` (`open_files.rs`). | `window/workspace_session_widgets.rs` |
| `workspace_session_widgets.rs` | 207 | **Workspace** GTK adapter: collage open/add/close, the collage draft and teardown, the editor's open, close route, key handlers and detach, `page_shown` from the page-change teardown. Owner rule `workspace-session`. | `window/build.rs`, `window/layout.rs`, `collage`, `edit` |
| `properties_presentation.rs` | 609 | **Properties presentation module**: pure state machine (no GTK). Per panel (`PropertiesSurface::Gallery` docked split, `Lightbox` viewer overlay): open, stale, placeholder, scroll restore generation. `handle(PropertiesEvent)` -> panels to rebuild; `target()` -> split shown, viewer panel visible, InfoBar button active/enabled. Photos-page gate closes the gallery panel; closing the viewer closes only its panel; Immersive Mode suspends both (hidden, not closed, rebuilds deferred to resume). Tests inline. | `window/properties_widgets.rs` |
| `properties_widgets.rs` | 380 | `PropertiesWidgets`: the one GTK adapter and the only writer of inspector visibility and the InfoBar Properties button. Rebuilds panels with the content builders in `photo_actions.rs` (`properties_photo_content`, `properties_placeholder`) and restores their scroll. Trace: `PIC_INSPECTOR_TRACE=1`. | built in `window/build.rs` (`properties`), also `PhotoActionContext::properties`; used by `build.rs`, `immersive.rs`, `photo_actions.rs` |
| `startup.rs` | 113 | `populate_startup_gallery` - progressive startup gallery fill. | `grid` |
| `shortcuts.rs` | 145 | The window's one keyboard shortcut controller (capture phase, included inside `build.rs`): gathers a `KeyContext`, asks `key_dispatch::key_command` and carries the command out; the gallery's keys come through `GalleryKeys` (filled in `build.rs` once the gallery exists). Owner rule `window-keys`. | `window/build.rs`, `window/key_dispatch.rs` |
| `key_dispatch.rs` | 804 | **Key dispatch**: pure `key_command(key, mods, KeyContext) -> KeyCommand` (Escape layers: editor, context menu, viewer or Compare, active search, Immersive, date browser; typing, gallery browse/selection/rating keys, modifier rules). `mouse_command`: mouse Back is Escape app-wide, Forward is the date browser's (issue #275; `shortcuts.rs` runs keys and mouse buttons through one dispatcher). PIC's own commands are Shift with one letter (#316; plain letters pass, for search typing): Shift+I Immersive, Shift+S Settings, Shift+E/X/P/F press the InfoBar's Edit, Export, Print and Favourite buttons; Ctrl+Z / Ctrl+Y undo and redo in the collage and the editor. Compare rows: Shift+C opens it from the gallery or the viewer and closes it; in Compare Left/Right candidate, Up/Down consumed, Shift+W promote, Shift+L sync, Shift+A switch pane, Space 1:1, digits rate the active photo (`compare_keys`). Table tests inline; window test `viewer_arrows_with_a_modifier_keep_the_photo` (`immersive_tests.rs`). | `window/shortcuts.rs` |
| `immersive_tests.rs` | 557 | Immersive-mode tests (declared in `window.rs` as `immersive_window_tests` via `#[path]`). | `immersive.rs` |
| `responsive_tests.rs` | 686 | Responsive split tests (declared in `window.rs` as `responsive_window_tests` via `#[path]`). | |

### `src/grid/` - gallery (root `grid.rs` + `include!` composition)

`src/grid.rs` (1050) is the module root: tile size defaults, `ZOOM_LEVELS` ladder (perceptual zoom steps), `PICASA_LEGACY_FOLDER_LIST` switches, first-visible-thumb trace. It **`include!`s** `grid/tile.rs`, `grid/grouping.rs`, `grid/sectioned_folder.rs`, `grid/photo_wall.rs`, `grid/virtualization.rs`, `grid/presentation.rs`, `grid/view.rs`, `grid/navigation.rs`, `grid/selection.rs` (all become items of the flat `grid` module) and `mod`-declares `honeycomb`, `honeycomb_raster`, `honeycomb_surface`, `masonry_layout`, `metadata_index`, `photo_wall_layout`, plus test modules.

| File | Lines | What it does |
|---|---|---|
| `view.rs` | 1532 | `Gallery` struct - the main gallery widget (zoom anchors, layout transitions). |
| `virtualization.rs` | 2735 | Folder stream virtualization: chunked loading, row model, scroll extent, model-derived scrub targets (`queue_*_scroll_target_cached_tiles_async`). |
| `presentation.rs` | 1071 | **Gallery thumbnail presentation module.** Interface: `present_frame()` (per frame), `queue_visible_cached_tiles_async` / `apply_visible_cached_paintables` / `prefetch_cached_tiles` keyed by `GalleryScroller`, `thumbnail_prefetch_allowance`. Behind it: the visible-tiles seam (`visible_presentation_tiles`, one adapter per surface), folder placement helpers, decoded-thumbnail RAM cache `ThumbnailPaintableCache`, presentation targets, completion delivery. Pure, unit-tested: `prefetch_order`, `presentation_target_for_tile`, cache LRU. |
| `sectioned_folder.rs` | 3170 | `SectionedFolderView`: PIC's own virtualizer on a `gtk::Fixed` (not a GTK list widget). Used for Folder grouping in Grid layout and for every wall layout (Photo Wall, Masonry, Honeycomb). Re-places tiles on every scroll change (`refresh`), keeps a tile pool, records each tile's placed position (`SectionedFolderTile.position`), owns zoom reflow snapshots. |
| `selection.rs` | 2561 | Multi-selection, keyboard navigation across folders, selection positions, `visible_root()`. |
| `tile.rs` | 2283 | `SquareTile` photo tile widget (bind paths, `apply_presentation_paintable`, `presentation_settled`), scrub/zoom behaviors, Honeycomb mask application. |
| `photo_drag.rs` | 195 | **Dragging photos out of the gallery**: `PhotoDrag` (the photo ids, PIC only), `install_photo_drag` on both gallery surfaces. A plain press on an already selected photo is held: a move drags the selection, a release is the click; every other press stays the selection box. Pointer test `photo_drag_tests.rs`. | `sidebar/photo_drop.rs` |
| `photo_wall.rs` | 1020 | `PhotoLayout` enum (**Wall/Masonry/Honeycomb**) state, anchor restore, sidebar-transition freeze. |
| `photo_wall_tests.rs` | 3953 | `PhotoLayout` tests (incl. Honeycomb). |
| `photo_wall_layout.rs` | 1419 | Masonry/photo-wall/Honeycomb geometry (integer column widths, anchors). |
| `honeycomb_raster.rs` | 1225 | Honeycomb hex-mask rasterization workers + budgeted cache (4 workers, 64 MB cache / 96 MB pending). |
| `honeycomb.rs` | 124 | Pointy-top hexagon math: fitted bounds, vertices, point-in-hex. |
| `honeycomb_surface.rs` | 68 | `PicHoneycombClip` widget: width-constrained clip around the native `GtkFixed` photo surface. |
| `grouping.rs` | 551 | `GroupMode`/`GroupDate` - date grouping ranges + group headers. |
| `navigation.rs` | 259 | Scroll restore, row heights, realized-row tracking. |
| `metadata_index.rs` | 99 | Grid-side metadata index view. |
| `masonry_layout.rs` | 233 | Masonry layout math. |
| `history_tests.rs` | 480 | History view tests. |
| `grid.rs` | 528 | **Orphan file** - tracked but referenced by nothing (not compiled); do not treat as live code. |

### `src/edit/` - non-destructive editor (`mod.rs` style)

`mod.rs` (15) declares `auto_develop`, `export_batch`, `export_benchmark` (debug-only), `filters`, `live_gpu`, `model`, `overlay_store`, `overlays`, `render`, `text_render` and `mod editor`; exports `EditRecipe` and `build_editor`. `editor.rs` **`include!`s** `preview`, `zoom`, `crop`, `controls`, `undo`, `export`, `panel_ui`, `overlays_ui`, `draw_ui`, `text_ui` (all become items of the `editor` module).

| File | Lines | What it does |
|---|---|---|
| `model.rs` | 2202 | `EditRecipe` - the recipe data model (crop, straighten, overlays, text, drawings, filters). The non-destructive unit of truth, stored in `photos.edit_recipe`. |
| `original_pane.rs` | 447 | **Original pane**: Edit's side by side. Draws the original where the canvas's photo lies, so zoom, 1:1 and pan cannot differ; rendered off the GTK thread at screen size, full size only when zoomed past it, again only when the geometry changes. Wired in `editor.rs` (`sync_beside`); test `side_by_side_keeps_both_pictures_in_the_same_place`. |
| `original_view.rs` | 200 | **Original view** (pure): `original_of` (geometry only, Scene2), `OriginalView` (Edit's hold/click button; a changed edit ends it), `viewer_recipes` / `always_develops` (Compare's view-only recipe texts, with a marker `EditRecipe` never reads or writes). Wired in `editor.rs` (`connect_original_button`, `sync_original`) and `window/compare_widgets.rs` (`version_of`). |
| `render.rs` | 2363 | **The rendering chokepoint.** `apply_recipe` / `apply_geometry` / `render_thumbnail` / `render_for_viewer` / `render_for_export` - every CPU surface (thumb, lightbox, export, print, collage) renders through here. Add rendering here. |
| `editor.rs` | 3560 | `EditEditor` - the editor window UI: canvas, pan/zoom, tool wiring, live preview. |
| `live_gpu.rs` | 5960 | GPU live-preview renderer: `EditRendererMode` (env `PIC_EDIT_RENDERER` = auto/gpu/cpu), auto GPU decision with retry, shaders on a `gtk::GLArea` (`LiveGpuCanvas`), CPU `Picture` kept behind the GLArea as fallback. Largest editor file. Doc: `docs/experimental-live-gpu.md`. |
| `overlays_ui.rs` | 1865 | Overlay layer UI: drag/resize/move, layer selection. |
| `export_batch.rs` | 1865 | Batch export: `ExportFormat`, unique naming, per-file export on `std::thread`. |
| `overlays.rs` | 1081 | Overlay loading and compositing: `overlay_file` draws the original while readable, else the copy; decode/scale caches keyed by file identity, so an edited original is decoded anew. `PreparedOverlay` validation. |
| `overlay_store.rs` | 628 | **Overlay store**: `import` (copy a chosen image), `CopyPass::refresh` (copies follow originals; link-only and legacy-cache recipes gain a managed copy), `copy_library_overlays` (startup and library switch, no History event), `remove_unused_copies` (Settings > Clean Overlays; checks every known library, removes nothing if one is unreadable). Trace `PIC_OVERLAY_TRACE=1`. |
| `filters.rs` | 968 | `FilterPreset` enum + CPU filter implementations. |
| `presets.rs` | 316 | **Presets**: `style_of` takes the style out of an edit, `apply` puts it on another photo's, `import_lightroom` saves preset files and reports what was left out. Used by the editor and the photo menu (`BulkRecipePlan::Preset`). Rows: `db/presets.rs`. |
| `lightroom.rs` | 541 | Reads a Lightroom develop preset (`.xmp`, `.lrtemplate`) as a style: `read`. Text in, no GTK or database. |
| `presets_ui.rs` | 587 | My Presets and Imported in the Filters tab (included in `editor.rs`): tiles, dialogs, tile menu. Pictures: `ProxyFeed::styles`. |
| `panel_ui.rs` | 240 | Shared inspector panel components (section heading/divider, collapsible Tools section `editor_collapsible_section` with its saved `editor-section-*` setting, equal-width button group, colour palette, side-by-side slider columns, offset row and position buttons, bottom action row, destructive button) used by Draw, Text and Overlays; styled in `src/css/edit_mode.css` under `.pic-editor-panel`. |
| `draw_ui.rs` | 1125 | Drawing tools panel UI. |
| `text_ui.rs` | 931 | Text layer panel UI (position grid, fonts). |
| `auto_develop.rs` | 668 | Auto-correct: region analysis, challenge scoring, auto plan. |
| `controls.rs` | 622 | Sliders/filter-tile controls, filter thumbnail rendering. |
| `export_benchmark.rs` | 658 | `PIC_EXPORT_BENCH_ALBUM` resize-method benchmark (debug builds). |
| `preview.rs` | 574 | Preview base caching for the editor. |
| `zoom.rs` | 304 | Zoom fit/1:1 math for the canvas. |
| `export_metadata.rs` | 257 | EXIF rebuild (orientation-normalised) for exports. |
| `text_render.rs` | 246 | Pango text measurement/render for text layers. |
| `crop.rs` | 220 | Crop overlay + aspect presets. |
| `undo.rs` | 46 | History/undo button wiring. |
| `continuous_edit.rs` | 348 | **Continuous edit**: a slider drag or typing burst is one Undo step (`ContinuousEdit`, pure, table tests) and `bind_scale`, its GTK adapter (press, physical release, cancel) used by every editor slider (Adjust, Text size/opacity, Overlay opacity, Draw width/opacity). |
| `adjustments.rs` | 230 | **Adjustments**: the one list of Tools sliders (`ALL`: stored key, label, section, range, GLSL uniform). Storage, neutral, Reset adjustments, the panel's sections and the GPU upload all follow it. A new slider: one entry, its `EditRecipe` field, and its maths in `render::apply_tone_scaled` and the `live_gpu` shader. |
| `tone_curve.rs` | 330 | **Tone curves** (#307, pure): one shared and one each for red, green and blue (`ToneCurves`; a colour's curve runs before the shared one): points and their rules, monotone interpolation (`CurveNodes::eval`), stored form (`curve=`, `curver=`, `curveg=`, `curveb=` in the recipe) and the same formula as GLSL for `live_gpu`. Applied after Contrast, before B&W/Sepia. |
| `photo_proxy.rs` | 390 | **Photo proxy** (#307): `ProxyFeed` renders a 512 px copy of the edited photo through `render::render_sized` on its own thread, only while a viewer is looking (GPU and CPU mode alike, layers left out). Feeds the histogram and Edit's navigator. `colour_at` gives the colour at a point as a `PickStage` sees it; `neutral_at` the Warmth and Tint that make it grey. |
| `../navigator.rs` | 400 | **Navigator** (#307): the small preview with a draggable view box over a zoomed photo, shared by Edit (`editor.rs`) and the viewer (`lightbox/pane.rs::viewer_navigator`). Off in Crop and Compare. |
| `detail.rs` | 650 | **Detail stages**: which neighbour-reading adjustments run between Clarity and Sharpen, and in what order (`stages`), for the CPU and the GPU; and Dehaze, Colour Noise Reduction and Texture as Rust and GLSL. GPU against CPU: `smooth_and_vignette_match_the_cpu`, `texture_matches_the_cpu`, `dehaze_matches_the_cpu`. |
| `colour_mixer.rs` | 370 | **Colour mixer** (pure): hue, saturation and luminance for eight colours, and a tint and luminance for blacks, greys and whites (`ColourMixer`), stored as `mixer=` and `neutrals=` in the recipe only when on, and the same formula as GLSL. GPU against CPU: `the_colour_mixer_matches_the_cpu`. |
| `white_balance.rs`, `white_balance_ui.rs` | 180 | **White balance picker** in COLOUR: `neutralise` finds Warmth and Tint by measuring the clicked spot through the real rendering (RAW and other photos apply them differently). Tests `a_picked_grey_is_neutral_afterwards` and, with `PIC_TEST_RAW`, `a_picked_grey_in_a_raw_is_neutral_afterwards`. |
| `mixer_ui.rs` | 140 | COLOUR MIXER section of the Tools tab (`MixerControls`): colour buttons, picking a colour from the photo, three sliders with coloured tracks, and the resets. Pointer and click come from `CanvasPick` (`canvas_pick.rs`), which shows `colour_loupe.rs` (ring in the colour under the pointer, with its name), the colour from `ProxyFeed::colour_at`, its range from `MixerColour::of`. Display test `the_colour_mixer_changes_the_photo_on_screen`. |
| `histogram_ui.rs` | 190 | HISTOGRAM section at the top of the Tools tab (`histogram_panel`): the levels and the clipping marks (`photo_proxy::Clipping`). Display test `the_histogram_says_which_colours_are_clipped`. |
| `curve_ui.rs` | 600 | Tools tab graph (`curve_panel`): the curve over the histogram, the RGB/R/G/B choice, its pointer and keyboard gestures, and the top/bottom and histogram options (settings `editor-curve-place`, `editor-histogram`). Display test `a_blue_curve_drag_is_one_undo_step_and_the_graph_moves_to_the_top`. |
| `export.rs` | 22 | Export action hookup. |

### `src/lightbox/` - full-screen viewer (root `lightbox.rs` + `include!`)

`src/lightbox.rs` (557) holds the `Lightbox` struct (chrome, navigation list, close/handoff state, one `ViewerPane`), the decode counting semaphore/permits, the per-pane foreground decode registry (`viewer_foreground_set` / `_finish` / `_pending`, test `prefetch_waits_while_any_pane_has_a_foreground_decode`), viewer request queue + leases (each `ViewerRequest` has a never-reused `id`). It `include!`s `lightbox/pane.rs`, `impl.rs`, `render.rs`, `offline.rs`, `tests.rs`; `mod opening_transition;`, `mod offline_tests;` and `mod bench_tests;`.

| File | Lines | What it does |
|---|---|---|
| `pane.rs` | 337 | **`ViewerPane`** (candidate 38, Compare Mode Stage 1): one photo surface — picture, pannable viewport, RAW spinner, offline badges, zoom/1:1/pan state, native texture, zoom-render lease, its own load generation and decode lease, a `ViewerPaneId`. `ViewerPane::new(host, photos, index, cache)` adds its widgets to the host overlay and installs the pan drag, pointer tracker, grab cursor and viewport anchors. The Lightbox owns one. |
| `impl.rs` | 2843 | Lightbox implementation: navigation, keys, wheel, close fade, opening transition glue; reaches pane state through `self.pane`. |
| `render.rs` | 2221 | Viewer decode/render: zoom textures, `show_photo`, opening decode results. `show_photo` and the zoom render take the pane's `ViewerPaneId` and name the photo in front of that pane for retained full-size pixels (`set_viewer_retain_front`) and the foreground decode. Neighbour prefetch (thread-locals) is the Lightbox's, not a pane's. |
| `tests.rs` | 1313 | Viewer tests. |
| `offline_tests.rs` | 541 | Offline-mode tests. |
| `bench_tests.rs` | 368 | Ignored large-image benchmark (`bench_lightbox_large_images`, `PIC_BENCH_LIGHTBOX_*`); runner `scripts/bench-lightbox-large-images.sh`. Results: `docs/lightbox-large-image-performance-2026-11-26.md`. |
| `opening_transition.rs` | 331 | Grid->lightbox open transition paintables. |
| `offline.rs` | 276 | Offline (unavailable folder) presentation from cache. |

### `src/thumbnail/` - thumbnail pipeline (root `thumbnail.rs` + `include!`)

`src/thumbnail.rs` (899): quality settings, priority queue, worker orchestration. It `include!`s `cache`, `maintenance`, `recovery`, `viewer`, `nef`, `dng`, `decoders`, `batch`; `mod color`, `mod nef_scene`, `mod raw_quality`.

| File | Lines | What it does |
|---|---|---|
| `viewer.rs` | 1945 | Decode entry points per format (JPEG/HEIC/RAW/SVG dispatch). `decode_for_viewer_retaining`: retained full-size decode (`VIEWER_RETAIN`), one slot per `ViewerPaneId`, ≤ 320 MiB across all panes (a publish over budget is skipped, never evicts another pane), owned by the pane's request in front, taken by its 1:1 decode; `release_viewer_full_decode(pane)`; opaque RGBA resize skips alpha premultiply. Tests `retention_*`, `native_decode_takes_retained_pixels_without_changing_them`, `panes_keep_their_own_pixels_within_one_shared_budget`. |
| `color.rs` | 655 | Embedded ICC validation + RGB->sRGB conversion (liblcms). |
| `nef.rs` | 604 | NEF embedded/uncompressed thumbnail extraction. |
| `raw_quality.rs` | 588 | RAW decode quality options. |
| `raw_source.rs` | 408 | **RAW source** (candidate 44, issue #282): `RawFailure` (unsupported compression, unsupported camera mode, malformed, decoder failure, cancelled) classified from rawler errors; `falls_back_to_camera_jpeg` (only unsupported, only with a camera JPEG); **`SourceProvenance`** (`Decoded` / `CameraJpegFallback`) with `notice(NoticeSurface)` and `export_summary`, the only wording. Produced by `develop_nef_or_camera_jpeg` (viewer.rs, local and remote NEF); carried by `decode_for_viewer_sourced` / `_with_provenance`, the NEF source cache, `decode_raw_source_for_export_sized`, `render::decode_base_for_viewer_sourced` / `render_for_export_sourced`, the editor preview caches, `export_batch::RenderedExport` / `BatchExportOutcome::camera_jpeg_fallbacks`, and lightbox textures (`tag_texture_provenance`, `OfflinePresentation::show_provenance`). Tests: table tests; ignored real-file `unsupported_nef_codec_decodes_native_size_from_the_camera_jpeg` (`PIC_TEST_RAW`), `malformed_raw_never_hides_behind_its_camera_jpeg` (`PIC_TEST_RAW_SUPPORTED`); display `raw_fallback_notice_follows_the_texture_on_screen`; `batch_export_reports_camera_jpeg_fallbacks`. |
| `cache.rs` | 583 | Disk cache paths, sharding, generation guard. |
| `maintenance.rs` | 550 | Cache stats/cleanup vs DB. |
| `decoders.rs` | 546 | TurboJPEG target-size decoders + generic decode. |
| `dng.rs` | 477 | DNG embedded preview extraction. |
| `texture.rs` | 239 | **Orphan file** (decoded-texture LRU, `PIC_THUMB_TEXTURE_CACHE_MB`) - tracked but referenced by nothing; not compiled. |
| `batch.rs` | 195 | Bulk cancellable thumbnail creation. |
| `recovery.rs` | 165 | Missing-cached-preview recovery. |

`src/develop.rs` (77): **RAW development engine** (candidate 45, #282; `docs/architecture/raw-development-45.md`). Interface: `RawProcess`, `DevelopSize::{Full, Half}`, `half_size_long_edge`, `develop_rgba8` (Legacy1 develop + the one quantisation); Scene2: `Scene2Settings`, `scene2_rgba8`, `scene2_half_size_long_edge`, `UnsupportedLayout`. Guard test `only_the_adapter_quantises`. Callers: `thumbnail/viewer.rs` (`develop_nef_scene_frame`, `develop_nef_half_for_export`, `decode_scene2`, `decode_scene2_for_viewer` (lightbox size rule), `decode_scene2_draft`, `scene2_export_size`). Remote `://` references are developed too (`develop::raw_source`, `cache::fingerprint`). Scene2 routing: `render::decode_edit_base` → `EditBase { image, provenance, raw_stage_applied }` + `display_recipe` (editor stand-in, filter tiles, collage, `render_for_viewer`), and `render_for_export_sourced`. Gate A1 `edit/raw_golden_tests.rs` with `scripts/raw-fixtures/`.

| File | Lines | Owns |
|---|---|---|
| `develop/raw_auto.rs` | 302 | **RAW Auto** (#282) checks the tonal range, stores the area tone chosen by `AreaTone::suggest` in a Recipe and skips unsupported sources. Editor and selection share the worker. Diagnostic tests and scoring protocol in `scripts/raw-fixtures/RAW-AUTO.md`. |
| `develop/area_tone.rs` | 730 | **Area tone** (RAW Auto): `AreaTone` (stored values, `suggest`), `AreaMap` (one small map per frame, `CameraImage::area_map`), `shade` for CPU and the same functions as GLSL (`glsl`, through `look::shared_with_glsl!`). GPU: `scene2.frag` `area_*` uniforms, uploaded in `edit/live_gpu.rs` `render_raw`. |
| `develop/denoise.rs` | 255 | **RAW Noise Reduction**: `denoise` cleans the demosaiced camera frame (square root, brightness and two colour differences, wavelet bands shrunk by the measured noise). Called by `CameraImage::cleaned`; the cache key carries the amount (`DevelopKey::with_noise`). |
| `develop/legacy.rs` | 502 | **Legacy1**: the pre-45 Nikon scene renderer (formerly `thumbnail/nef_scene.rs`): dual-illuminant as-shot calibration, PPG/superpixel demosaic, post-WB highlight cap, automatic exposure, luminance tone, chroma gain; returns float `DisplayImage`. Must stay byte-identical (A1). |
| `develop/profile.rs` | 748 | **Camera profiles**: `CameraProfile` holds every calibration of the file (illuminant, XYZ→camera, DNG forward-matrix slot), `ProfileId` for cache keys; Legacy1's exact matrix (`legacy1_xyz_to_camera`, `sensor_to_scene_matrix`); Scene2's `scene2_camera_to_working` (WB in camera space first, mired interpolation, Bradford to D65, linear Rec.2020); `neutral_from_wb`. |
| `develop/sensor.rs` | 323 | **Scene2 sensor stages**: `develop_camera(RawImage, cancelled) -> CameraImage`, always full size (normalise → highlight reconstruction → demosaic → crop; Bayer PPG, X-Trans demosaic; other layouts are an error); cancellation between stages (`cancelled at develop_<stage>`). |
| `develop/highlights.rs` | 326 | **Sensor highlight reconstruction** in the CFA domain (active area only, reference D65 WB, colour ratio from the clip border, any CFA layout). Not the user's Highlights slider. |
| `develop/cache.rs` | 263 | **Developed-frame cache**: `DevelopKey` (file path/mtime/length, decoder version, sensor-stage version, size, optional profile), 384 MiB LRU byte budget, failed/cancelled develops never cached; `get_or_develop`. |
| `develop/pixel.rs` | 288 | **Scene2 pixel stages**: `RawParams` (EV, `WhiteBalance::{AsShot, Kelvin}`, recovery), `PixelParams` (WB + profile + exposure folded into one camera→linear-sRGB matrix; automatic anchor from the frame summary under the as-shot white), `render_rgba8` by row band through the adapter, cancellable; `render_rgba8_half` (Half: each 2×2 block rendered, then averaged in linear light, gate A8); `render_rgba8_draft` (drag draft). |
| `develop/look.rs` | 184 | **Scene2 look**: chroma, gamut compression (Rec.2020 → sRGB), luminance shoulder with recovery knee, S curve, roll to white, sRGB encode; pure per pixel (GPU-ready constants). Legacy1's look stays in `legacy.rs`. |
| `develop/frame.rs` | 36 | `DisplayImage` (f32 sRGB-encoded, before quantisation). |
| `develop/adapter.rs` | 81 | **The one 8-bit boundary** (`to_u16`, `legacy_rgba8`); removed in candidate 47. |

### `src/db/` - SQLite (root `db.rs` + `include!`)

`src/db.rs` (331): full SCHEMA string, row structs (`Photo`, `Folder`, `Album`, `SidebarCounts`, `LibraryCounts`), exclusion helpers. It `include!`s `core`, `libraries`, `albums`, `photos`, `history`, `library_home`, `scrapbook`, `settings`, `overlay_assets`, `tests`, `path_migration`, `network_import`; `pub mod filters; pub mod metadata;`.

| File | Lines | What it does |
|---|---|---|
| `photos.rs` | 979 | Photo/folder inserts, search, raw+JPEG pairing. |
| `filters.rs` | 854 | Metadata filter model: `Field`, `Selection`, `Filters` (metadata only), Smart Album `AlbumRules` (own saved rating, `predicate`), `facets` and `count_matching` over a `BrowseScope`. |
| `browse_scope.rs` | 498 | **Browse scope** (candidate 14): `BrowseScope` (destination, search, toolbar rating, metadata filters; `load`, `effective_rating`, `is_narrowed`, `files_check`, `narrowing`, `predicate`), `Destination`, the typed `RatingFilter` (star ratings, or `Files(FilesChoice)`), `BrowseSnapshot` for stale async results. The only reader of the session rating setting. |
| `files_choice.rs` | 184 | **Files choice** (candidate 49): `FilesChoice` (Online, Offline, Missing, Corrupt, Duplicates), its one table `row()` (key, toolbar label, panel/notice name, tooltip, icon, `follows_availability`), `ALL` (panel order), `TOOLBAR_ORDER`, `from_key`, and the check `keeps(&Photo)` the photo list runs. Read by the toolbar menu (`rating_menu` in `window/library.rs`), the panel's Files menu, `AlbumRules::capture` and the availability refresh in `window/build.rs`. Table test over every choice. |
| `libraries.rs` | 738 | Multi-library registry, create/open/backup (`automatic_backup_if_due`). |
| `tests.rs` | 1423 | DB test helpers + tests. |
| `network_import.rs` | 506 | Network import job state (resumable, pause, catalog). |
| `core.rs` | 347 | `database_path`, `open`/`open_existing`, connection config, legacy schema migration. |
| `migration.rs` | 345 | **Orphan file** (GVfs FUSE-path -> `smb://`/`nfs://` rewrite) - tracked but referenced by nothing; not compiled. |
| `settings.rs` | 237 | Generic settings table + `library_counts`/`sidebar_counts`. |
| `history.rs` | 223 | Edit history, collage project storage. |
| `library_home.rs` | 444 | Home dashboard aggregate queries. Library Hero: pin setting (`library_hero_pin`, `set_library_hero_pin`, old single-id value read as-is), shuffle seed, Reset, the system album (`ensure_library_hero_album`, `add_photos_to_library_hero`, `albums.system = 'library-hero'`) and its bounded seeded sample. |
| `path_migration.rs` | 190 | Stored path rewrite after relocating application storage. |
| `albums.rs` | 443 | Album CRUD + cover frames/photos; Smart Album rules (`create_smart_album`, `set_album_rules`, `album_rules`), the one membership predicate `album_membership`, `manual_albums` (destinations only), `albums_containing_photo` (the photo menu's In Albums). |
| `metadata.rs` | 155 | photo_metadata store/normalize/backfill. |
| `metadata_csv.rs` | 376 | **Metadata export**: `export(library, destination)` writes one CSV row per photo not in the trash, from a read-only snapshot of any library; older catalogues leave missing columns blank. |
| `scrapbook.rs` | 101 | Scrapbook tags/notes. |
| `overlay_assets.rs` | 69 | Legacy overlay asset metadata (display names of hash-only overlays). Copies live on disk: see `edit/overlay_store.rs`. |

### Other directories

- **`src/albums/`** - album wall views: `view.rs` (719, build), `bookshelf.rs` (744, bookshelf theme), `card.rs` (707, album card/photo opening), `coverflow.rs` (372), `coverflow_input.rs` (81), `actions.rs` (408, context menus).
- **`src/collage/`** - `mod.rs` style: `model.rs` (899, `CollageDraft`/`CollageProject`, layout kinds), `editor.rs` (2122, `CollageEditor`), `arrangement.rs` (**Collage arrangement**: which photo sits in which slot; `place`, `swap`, `from_items` rebuilds a restored draft's tree from its rectangles; one gutter rule per layout, `Gaps`), `layout.rs` (full solve `apply` and the Spacing path `apply_spacing` over the arrangement; Fill mosaic search; seed pin `the_same_seed_gives_the_same_layout_in_every_layout_kind`), `smart_mosaic.rs` (Smart AI and Mosaic/Fit search, 40 seeded candidates in parallel with rayon), `commands.rs` (**Collage commands**: `CollageCommand` → `Effect`, `CollageHistory` Undo/Redo, `drop_target`; the editor's controls and tile gestures only send commands), `tile_plan.rs` (**Collage tile plan**, drawn by both the preview's `update_geometry` and the export), `render.rs` (collage export), `persistence.rs` (222).
- **`src/screensaver/`** - root `screensaver.rs` (3200, preferences, mosaic/pile orchestration); `mod gpu; mod matrix; mod style;`. `style.rs` (pure): `Style` and `Style::spec()` (one row per style: saved key, label, subtitle, `Stage`, default tiles, background, photo and Terminal-only flags) and `Stage` (`Wall`, `Prints`, `Flying`, `CoverFlow`, `Cinema`: Settings tile limit, player slots, decode size); table tests inline. Adding a style: the variant, its `CHOICES` entry, its spec row, and its drawing. `gpu.rs` (906, render pipeline) declares `gpu/{pile.rs (1503), flying.rs (1503), cinema.rs (489), coverflow.rs (200)}`; `matrix.rs` (252, Matrix rain easter egg).
- **`src/scanner/`** - root `scanner.rs` (2101, `ScanEvent`, `IndexedPhoto`, `ScanControl`); `progressive.rs` (959, incremental scan incl. network sources) + `progressive/tests.rs` (495); `network_raw.rs` (223, network RAW dimension parsing); `network_dimensions_regression_tests.rs` (457).
- **`src/css/`** - `mod.rs` (196, `BASE` + per-component CSS constants, `resolve_runtime_dir`, `install_foundation`), `theme_discovery.rs` (879, scans `themes/<id>/`, parses theme metadata/CSS), `base.css`, `photo_wall.css`, `edit_mode.css`, `screensaver.css`, `square_corners.css`, platform css (`linux`/`macos`/`windows`), `components/` (partial CSS files: sidebar resize, corner style, metadata filter layout, quick filters, ...; `thumbnail_status.css` owns the gallery thumbnail marks: status bar, selection checkbox, amber warnings, compact sizes below 140 px, logic in `grid/tile.rs` `apply_status_marks` / `refresh_warning_badges` (one warning: unreachable drive `!`, else Missing, else Corrupt) / `sync_badge_scale`; the Missing badge comes from `request_missing_check`, a batched off-thread file check for shown tiles, cached 30 s on `PhotoObject::original_missing`).
- **`src/settings/`** - root `settings.rs` (2939, `SettingsWindow`, corner style, sidebar page, formats page); `tooltips.rs` (Show tooltips switch and hover behaviour); `shortcuts.rs` (Keyboard shortcuts page: the `SHORTCUTS` table, checked against `window/key_dispatch.rs`); `shell.rs` (Settings 2.0 frame: `PAGES` table, grouped sidebar, Settings search `search`/`index_pages`/`reveal`, `default_size`); `library_manager.rs` (pure Library Manager decisions: rows, status, scope, sort, `commands`, `switcher_entries`); `library_manager_widgets.rs` (GTK Library Manager: toolbar, `ColumnView` table, context menu, shortcuts, collapsible inspector); `database.rs` (Maintenance page and the library dialogs: create, add existing, restore, backup, remove others); `menus.rs` (149, feature toggles); `honeycomb.rs` (119, Honeycomb border-width preference, persisted as `honeycomb.border-width` setting).
- **`src/platform/`** - `mod.rs` + per-OS `linux.rs`/`macos.rs`/`windows.rs`: file reveal + native mount monitors.
- **`src/library_home/`** - `hero.rs` (Library Hero, pure choice `compose` + vertical-divider `panels` + cairo `draw`, table and pixel tests), `preview.rs` (shared hero and card sizing, scheduling, delivery and tests), `setup.rs` (208, inline empty-library onboarding and setup shortcuts), `scrapbook.rs` (932, scrapbook dashboard UI), `scrapbook/add_photos.rs` (266, picker).

## 5. Cross-cutting links (the "spine")

1. **Data spine:** `db.rs` (SCHEMA + row structs) -> all `db/*` query files -> consumed by
   `scanner` (writes), `grid`/`lightbox` (reads via `PhotoObject`), `sidebar` (counts/folders/albums).
2. **Render spine:** `edit::render::apply_recipe` (`render.rs`) is the canonical committed CPU
   path, shared by thumbnails, lightbox, export, print, collage, and filter tiles.
   The editor's **live GPU preview is a distinct implementation**: `LiveGpuCanvas` on a
   `gtk::GLArea` in `edit/live_gpu.rs`, gated by `EditRendererMode` (env `PIC_EDIT_RENDERER`,
   auto decision cached with retry, CPU picture kept behind the GLArea as fallback).
   **When adding an effect, inspect both paths and test their visual parity; do not assume
   changing one updates the other.**
3. **Window spine:** `window/build.rs` is the hub. It owns the sidebar (`sidebar::build`), the
   gallery (`grid::view::Gallery`), the `Lightbox`, the `InfoBar`, and wires every callback;
   it `include!`s `dialogs`, `navigation`, `shortcuts`, `layout`, `toolbar`, `immersive`.
   `window.rs` (module root) holds the filter<->gallery wiring and `PhotoActionContext`.
4. **Filter spine:** `sidebar::SidebarFilter` is the navigation currency - produced by the sidebar,
   consumed by `window.rs`, `window/library.rs` (grid refresh), `window/photo_layout.rs`
   (layout persistence), `library_home.rs` (cards), `grid/selection.rs` (nav scope).
5. **Thumbnail spine:** `scanner` -> `thumbnail` (decode workers) -> `thumbnail_display`
   (display workers) -> grid tiles (paintables). `source.rs` gates reads for the lightbox.
   Detail in [Gallery thumbnail & scroll pipeline](#gallery-thumbnail--scroll-pipeline).
6. **Theme spine:** `css/theme_discovery.rs` discovers `themes/<id>/`; `window/theme.rs` applies
   the selected theme CSS; `settings` stores the choice; `sidebar.rs` has its own
   `sidebar-*-visible` setting keys (persisted via `db/settings.rs`).
7. **Network spine:** `network_picker` (UI) -> `network_shares` (facade) ->
   `smb_transport` / `private_smb` / `private_nfs` (userspace, no mounts) -> `scanner` +
   `db/network_import` (resumable jobs).
8. **Export spine:** `edit/export_batch` (batch) and `window/build.rs` export dialogs
   (`show_photo_export_dialog`) -> `edit::render::render_for_export` + `edit/export_metadata`
   -> new file + rebuilt EXIF/sRGB. Runs on plain `std::thread`s (plain Rust values only;
   `PhotoObject` is not Send/Sync).

### Gallery thumbnail & scroll pipeline

Verified 2026-11-22. This area has been tuned against live-app measurements; read it before changing gallery scrolling or thumbnail loading.

**Three gallery surfaces**, chosen by `Gallery::using_virtual_photo_surface()` / `visible_root()`:

| Surface | Widget | Used for |
|---|---|---|
| `gallery.root` | `gtk::GridView` + `SignalListItemFactory` (`grid/view.rs`) | Grid layout when grouping is not Folder (All Photos, Favourites, Albums, Search) |
| `gallery.folder_sectioned_root` | `SectionedFolderView` on a `gtk::Fixed` (`grid/sectioned_folder.rs`) | Folder grouping in Grid layout, and all wall layouts (Photo Wall, Masonry, Honeycomb) |
| `gallery.folder_root` | legacy folder `gtk::ListView` | only with `PICASA_LEGACY_FOLDER_LIST=1` |

**Thumbnail flow** (cached thumbnails are PIC's own JPEG files, 320 px or 640 px with High quality):
1. A tile binds, or a per-frame pump finds a visible tile without a sharp enough thumbnail, and builds a `DisplayRequest` via `photo_presentation_request` (`grid/tile.rs`).
2. `thumbnail_display.rs` workers (4-8 threads) decode it. With a `target_short_edge`, JPEGs are decoded directly at a reduced libjpeg-turbo DCT scale (`open_display_image` -> `thumbnail::decode_jpeg_turbo_rgba_with_target`). Rotation and `edit::render::apply_recipe` run on that smaller image. A cache miss triggers generation in `thumbnail.rs` (`request_priority`).
3. Completions go into a mutex-protected `Vec`. The `gallery_scroll_stack` tick in `window/build.rs` calls `Gallery::present_frame()` every frame, which runs `sync_presentation_target` and then `drain_thumbnail_display_completions`. The drain creates `gdk::MemoryTexture`s on the GTK thread, inserts them into the RAM cache and applies them to tiles by presentation key.

**Presentation targets (zoom-dependent decode size):** `presentation_target_for_tile(tile_width, scale)` = tile width x scale x 1.5, rounded up to the 128/192/256/384 px short-edge buckets; `None` (full size) above that. It is a thread-local updated per frame by `sync_presentation_target`. Cache entries remember the target they were decoded for:
- `folder_thumbnail_cache_get` treats a smaller-than-current entry as a miss;
- `folder_thumbnail_cache_get_with_backstop` returns it as a stand-in, used by the bind paths so a zoom-in never blanks a tile;
- `apply_presentation_paintable` only replaces a shown thumbnail with a *larger* one;
- `SquareTile::presentation_settled()` (loaded *and* sharp enough) is what the pumps filter on.

**Per-frame pumps** (tick callbacks in `window/build.rs`; what each frame does is decided by `ScrollMotion::frame` in `window/scroll_motion.rs`, 12 frames after each move):
- `queue_visible_cached_tiles_async(GalleryScroller::Photos | Folder, budget)`;
- during a direct scrollbar scrub: `apply_visible_cached_paintables(scroller)` plus model-derived targets (`queue_*_scroll_target_cached_tiles_async`);
- `prefetch_cached_tiles(scroller, …)` every third frame.

All of these sit in `grid/presentation.rs`. Each gallery surface answers one question through `visible_presentation_tiles` (the seam): its visible band, and where each tile is placed.

**Scrub and settle** are decided by `window/scroll_motion.rs` (`ScrollMotion::moved` / `settle`); the numbers per gallery are `ALL_PHOTOS` (scrub at 1.75 pages and 900 px, sample every 40 ms on moves, settle 90 ms after a scrub move) and `FOLDERS` (scrub at 1.60 pages, sample every 50 ms in the pump, settle 110 ms after every move). The adapter in `window/build.rs` does the queueing, refreshes and timers.

After a Folder scroll settles, a 16 ms timer prefetches ahead, capped by `Gallery::thumbnail_prefetch_allowance()` (half of what the RAM cache can hold).

**Wheel scrolling** (`window/navigation.rs`):
- `install_smooth_gallery_scroll` (All Photos GridView, Albums home) and `install_folder_smooth_gallery_scroll` (Folder surface) both drive one `WheelGlider`: each wheel click (`GALLERY_WHEEL_STEP_PX`, 160 px) retargets a `WheelGlide`, a cubic Hermite curve from the current position and speed to the destination at rest over 180-360 ms. Whole-pixel writes, relative to where the view is; a pointer press or a jump of more than half a page stops it. `PIC_WHEEL_GLIDE_TRACE=1` logs clicks and frames.
- Touchpad (`ScrollUnit::Surface`) stays native GTK kinetic scrolling in both.

**Invariants learned the hard way:**
- **Allocation lags placement by a frame.** `SectionedFolderView::refresh` re-places tiles in the scroll handler, but `compute_bounds` *and* `gtk::Fixed::child_position` only update in GTK's next layout phase, after the pumps ran. For the sectioned surface, judge visibility with the recorded placement (`folder_tile_span`), never allocation, and do not skip just-placed tiles that still report height 0. Breaking this blanks tiles during fast scrollbar drags.
- **`thumbnail_display::replace_visible_requests` discards every queued visible job** and keeps only the list it is given. Passing a too-small "visible" list cancels the requests bind paths just made.
- **Prefetch must fit the RAM cache.** If the prefetch band exceeds the cache (at High quality the 64 MB cap holds only ~58 full 640 px thumbnails), each pass evicts the previous one and the loop never ends, starving visible tiles.
- **The High-quality upgrade check must use the cache file's own dimensions** (`DisplayImage::cached_width/height`), never the reduced decode. Otherwise every zoomed-out tile rebuilds its thumbnail from the original, in a loop.
- **Tiles keep following the pointer while scrolling.** Making them ignore it (`set_tiles_follow_pointer`, removed) cut hover redraws, but clicks landed on the scroller instead of the photo until scrolling had been still for ~100 ms, so opening a photo took several clicks.
- **Wheel easing must end at rest on time.** A spring's asymptotic tail, shown in whole pixels, crawls 1, 0, 1, 0, 0, 1 px and steps again after the view looks still; an ease-out restarting at full speed on each click moves in a sawtooth. Frame traces show neither reliably, so check the curve itself (`wheel_glide_tests`).
- Visibility tests: `sectioned_folder_visibility_uses_scroll_viewport_not_content_height` (ignored; run under xvfb) covers both the viewport band and the fast-drag case.

## 6. Quick-Edit Guide (task -> files)

| I want to change... | Read these first | Then edit |
|---|---|---|
| **Sidebar** (rows, folders, counts, visibility, pin/hover) | `src/sidebar.rs` (`build`, `SidebarFilter`, `SidebarVisibility`; folder tree `sidebar/folders.rs`, keyboard `sidebar/keyboard.rs`, rows `sidebar/rows.rs`, section heights `sidebar/section_layout.rs`); how it is *shown* (mode, compact rail, drawer, hover peek, pin, breakpoint, immersive overlay): `src/window/sidebar_presentation.rs` + `src/window/sidebar_widgets.rs` (send a `SidebarEvent`; never write the split/dock/column directly) | `src/sidebar.rs`; persistence keys there; counts from `db/settings.rs::sidebar_counts`; wiring in `src/window/build.rs`; divider drag test `tests/compact_sidebar_x11_drag.py`; CSS `navigation-sidebar` + `components/sidebar_resize.css`; CI `compact-sidebar-check.yml` (paths: `window/layout.rs`, `window/build.rs`, `settings.rs`, `css/base.css`, `css/components/sidebar_resize.css`, the drag test) |
| **Properties inspector** (open/close, InfoBar button, page gate, viewer panel, Immersive suspend, scroll restore) | how it is *shown*: `src/window/properties_presentation.rs` + `src/window/properties_widgets.rs` (call `PropertiesWidgets`; never write the Properties split, the viewer panel or the InfoBar button state directly); contents: `properties_photo_content` / `properties_placeholder` in `src/window/photo_actions.rs` | split, divider drag and slide/anchor handlers in `src/window/build.rs`; tests: `properties_presentation` unit tests, `immersive_suspends_properties_without_transient_visibility` (`immersive_tests.rs`), `honeycomb_properties_preserves_visible_photo_through_repeated_toggles`, `gallery_properties_split_resizes_content_without_covering_thumbnails`; CI `selection-infobar-check.yml` (paths: `window/build.rs`, `infobar.rs`) |
| **Immersive Mode** (sidebar edge reveal, pin exit, overlay animation, viewport stability) | `src/window/immersive.rs` (included by `build.rs`; chrome, edge pointer tracking, slide animation), sidebar placement/reveal via `SidebarWidgets` (`window/sidebar_widgets.rs`), `src/window/layout.rs`, `src/window/layout_settle.rs` | Verify `src/window/build.rs` integration and `src/window/immersive_tests.rs`; reuse the existing sidebar; do not animate the gallery/split or alter normal-mode pin behavior unless requested |
| **Honeycomb** (hex layout, border/gap, performance, scrolling) | `src/grid/honeycomb.rs` (hex math), `src/grid/honeycomb_surface.rs` (clip widget), `src/grid/honeycomb_raster.rs` (mask workers), `src/grid/photo_wall.rs` (`PhotoLayout::Honeycomb`), `src/grid/tile.rs` | `src/grid/photo_wall_layout.rs` (geometry), `src/settings/honeycomb.rs` (border-width pref), `src/grid/view.rs` / `src/window/layout.rs` as applicable; test Grid/Wall/Masonry regression alongside Honeycomb (`grid/photo_wall_tests.rs`) |
| **Gallery scroll anchoring / restoration** | `src/grid/view.rs`, `src/grid/navigation.rs`, `src/grid/virtualization.rs` | `src/window/library.rs`, `src/window/layout.rs`; validate scroll position after sidebar toggles and layout changes |
| **Gallery thumbnail loading, pop-in, blank tiles, scroll performance** | [Gallery thumbnail & scroll pipeline](#gallery-thumbnail--scroll-pipeline) first; then `src/grid/virtualization.rs`, `src/grid/tile.rs`, `src/thumbnail_display.rs` | scrub, settle and pump rules in `src/window/scroll_motion.rs` (table tests); their GTK side and the settle prefetch in `src/window/build.rs` (search `grid_motion`, `folder_motion`, `thumbnail_prefetch_allowance`); measure on the live app with `PIC_SCROLL_FRAME_TRACE` (Section 7) |
| **Wheel scroll feel / easing** | `src/window/navigation.rs` (`WheelGlide`, `WheelGlider`) | both galleries share one glide; run `wheel_glide_tests` |
| Header toolbar | `src/window/toolbar.rs` | same; assembled in `window/build.rs` |
| **Toolbar button size, gap, colours, icons** (header tools and InfoBar) | `src/toolbar_action.rs` + `src/css/components/toolbar_actions.css` / `toolbar_action_colours.css` | build buttons with `crate::toolbar_action`, never size them at the call site; themes use `pic_toolbar_*` colours (`docs/THEMES.md#toolbar-actions`); standard in `docs/development/ui-sizing.md`; test `scripts/test-toolbar-actions.sh` |
| **Zoom slider range, tooltip and shown value** (gallery thumbnail size, viewer and editor zoom) | `src/window/zoom_slider.rs` (modes, specs, conversions; table tests) + `src/window/zoom_slider_widgets.rs` (`ZoomSliderWidgets`; never write `info.grid_zoom` directly) | slider input (value changed, wheel, centre reset) stays in `window/build.rs` and uses `zoom_slider::photo_scale` / `thumbnail_width`; guard `scripts/check-presentation-owners.sh` (`zoom-slider`) |
| **Window session** (last view, gallery/albums scroll and anchor photo, last activated photo, window size, sidebar/drawer/compact rail/Properties widths) | `src/window/session_state.rs` (`SessionState::load`, `record`; table tests inline) | the GTK values are read in `window/build.rs` (`leave_snapshot`) and `window/layout.rs` drag ends; startup and a library switch both restore the viewport through `when_gallery_built` + `restore_saved_viewport` (`window/startup.rs`: after the gallery is built and its width has settled); end-to-end check `scripts/library-switch-checks/run.sh` (switch, switch back, Exit confirmation, restart; `PIC_CHECK_VIEW=folder:1` for Folders); never name a session key elsewhere (owner rule `session-state` in `scripts/check-presentation-owners.sh`); startup and a library switch differ only when no view is saved (`Entry`) |
| **Which surface is in front** (zoom slider value/wheel/reset, 1:1, rotate in the editor, browse/Ctrl+A/Ctrl+D/digit keys, Escape/arrows/Space, collection navigation reopening the viewer, Edit/Collage buttons, search over the viewer, mark target, sort controls over the date overview) | `src/window/front_surface.rs` (`front` precedence and `gallery_covered`; table tests `precedence_covers_every_combination`, `gallery_is_covered_by_the_viewer_or_the_date_overview`) | callers ask `front.current()` (or `gallery_covered()` / `date_browser()`), never `lightbox.root.is_visible()`, the stack page name or `is_overview_visible()` (owner rule `front-surface` in `scripts/check-presentation-owners.sh`); the page change handlers and viewer visible-notify handlers still read their own argument until the events stage (candidate 12) |
| **Which photo an action targets** (current photo: InfoBar actions, Space, digit keys, Properties toggle, scanner refresh of the shown photo) | `src/infobar_presentation.rs` (precedence; table tests `selection_changes`, `lightbox_integration`), `src/infobar.rs` (`InfoBar::current_photo`; display test `current_photo_follows_the_shown_photo`) | the precedence in `InfoBarPresentation::handle`; callers read `info.current_photo()` and never keep a copy (owner rule `current-photo` in `scripts/check-presentation-owners.sh`) |
| **Favourite and rating changes** (heart, stars, digit keys 0-5, photo-menu favourite) | `src/window/photo_marks.rs` (which photos and what value; table tests) + `src/window/photo_mark_commands.rs` (call `photo_mark_commands::run` with a `MarkIntent`; never write favourites or ratings to the library or gallery objects directly) | folder favourite in `window/layout.rs` (`db::set_favorite_for_folder`, then `reload_shown_photo`); `db::set_favorite_for_photos` / `set_rating_for_photos` in `db/photos.rs`; tests: `photo_marks` unit tests, `favourites_for_photos_skip_trashed_and_write_all_or_nothing`, display `marks_change_a_whole_selection_or_nothing`; guard `scripts/check-presentation-owners.sh` (`photo-marks`) |
| **Bottom InfoBar** (what it shows: photo metadata, selection strip, empty; button enabled state) | what it *shows*: `src/infobar_presentation.rs` (pure rules) + `src/infobar.rs` (the adapter; report an event such as `show_gallery_selection` or `photo_updated` after changing a photo, never write its buttons' sensitivity directly) | layout, responsive fields and Show-in-InfoBar menu in `infobar.rs`; photo rows via `window/photo_actions.rs`, album menu via `window/albums.rs`; tests: `infobar::presentation` unit tests, `infobar::layout_tests` and `infobar::responsive_tests` (display, one per process under Xvfb); guard `scripts/check-presentation-owners.sh` (`infobar-actions`) |
| Gallery grid / tiles / zoom | `src/grid.rs` (size defaults, `ZOOM_LEVELS` at top), `src/grid/view.rs` (`Gallery`), `src/grid/tile.rs` | grid files; virtualization in `grid/virtualization.rs`; layouts in `window/layout.rs` |
| Selection / keyboard nav | `src/grid/selection.rs` | + `window/shortcuts.rs` |
| Lightbox / viewer | `src/lightbox.rs` (`Lightbox`), `src/lightbox/render.rs` | `lightbox/impl.rs`, decode lanes in `source.rs` |
| Editor UI | `src/edit/editor.rs` (`EditEditor`, `build`) | panels in `edit/controls.rs`, `draw_ui.rs`, `text_ui.rs` (shared pieces in `panel_ui.rs`), `overlays_ui.rs`, `crop.rs` (all `include!`d into `editor.rs`) |
| What an outside photo may do (InfoBar buttons, context menu items) | `src/photo_capabilities.rs` (`PhotoKind::capabilities`, table tests) | `InfoBar::shown_photo` (any kind: Edit, Draw, Export, Print) vs `current_photo` (library only); display test `infobar_exports_and_prints_an_outside_photo`; guard `scripts/check-presentation-owners.sh` (`outside-capabilities`) |
| Editor slider or typing → Undo steps | `src/edit/continuous_edit.rs` (`bind_scale` for a `gtk::Scale`, `ContinuousEdit::type_change` + `settle` for typing) | `EditSession::begin_action`/`mutate_active`/`end_action` in `edit/model.rs`; panels never keep their own `dragging` cell; tests: `edit::continuous_edit` unit tests, display `a_scale_drag_cancelled_by_gtk_is_one_undo_step` |
| A new edit effect / recipe field | `src/edit/model.rs` (`EditRecipe`), `src/edit/render.rs` | a Tools slider: one line in `edit/adjustments.rs` + the recipe field, then both kernels; one that reads neighbours is a stage in `edit/detail.rs`. Otherwise add to model + `render::apply_recipe`; GPU path in `edit/live_gpu.rs` |
| Export | `src/edit/export_batch.rs`, `src/edit/export_metadata.rs` | + dialogs in `window/build.rs` (`show_photo_export_dialog`) |
| Thumbnails / decode | `src/thumbnail.rs`, `src/thumbnail/viewer.rs` | format decoders in `thumbnail/*.rs`; display workers `thumbnail_display.rs`; CI `nef-quality-harness.yml` for NEF paths |
| Folder scanning / import | `src/scanner.rs` (`ScanEvent`, `ScanControl`), `scanner/progressive.rs` | how the window shows a scan: `window/scan_view.rs` (reducer), `window/scan_view_widgets.rs` (timer); SD import `sd_import.rs`; network `scanner/network_raw.rs` |
| Database schema / queries | `src/db.rs` (SCHEMA, row structs) | specific `db/<area>.rs`; migrations in `db/core.rs` (schema) + `db/path_migration.rs` (storage relocation) |
| Settings window | `src/settings.rs` (`SettingsWindow`), frame and search `src/settings/shell.rs` | `settings/database.rs`, `settings/menus.rs`; Library Manager `settings/library_manager.rs` (pure) + `settings/library_manager_widgets.rs` (GTK); stats `db/library_stats.rs`; metadata CSV `db/metadata_csv.rs`; registry marks `db/libraries.rs`; CSS `css/components/settings.css`; generic store `db/settings.rs` |
| Theme accent colour (Darkroom, `accent: user`) | `src/css/accent.rs`, `src/window/theme.rs` (`set_accent`), `accent_row` in `src/settings.rs` | named colours above the theme; `docs/THEMES.md#accent-colour`; test `darkroom_takes_the_users_accent_and_other_themes_do_not` |
| Themes (new/edit theme) | `docs/THEMES.md`, `src/css/theme_discovery.rs` | `themes/<id>/` folder (CSS); application logic in `window/theme.rs` |
| Albums views | `src/albums_view.rs`, `src/albums/view.rs` | `albums/bookshelf.rs`, `albums/card.rs`, `albums/coverflow.rs`; data in `db/albums.rs` |
| Smart Albums (rules, dialog, membership, recounts, Time blocks condition) | `src/db/albums.rs` (`album_membership`, `plan_time_block_albums`), `src/db/filters.rs` (`AlbumRules`) | rules dialog + condition model `src/albums/rules.rs`; New Album / Save as Smart Album / Edit Rules in `window/albums.rs`; recounts and which album list each surface shows in `window/album_list_widgets.rs` (`AlbumList`); actions `win.edit-album-rules`, `win.save-filters-as-smart-album`, `win.refresh-smart-album-counts` registered in `window/build.rs`; docs `docs/metadata-filters.md` |
| Collage | `src/collage/mod.rs` (exports) | `collage/editor.rs`, `collage/layout.rs`, `collage/model.rs`; CI `collage-sidebar-check.yml` |
| Screensaver | `src/screensaver/style.rs` (`Style::spec`, `Stage`), `src/screensaver.rs` | `screensaver/gpu.rs` + `gpu/{pile,flying,cinema,coverflow}.rs` |
| Print | `src/window/print.rs` | renders via `edit::render` |
| Metadata/facet search | `src/db/filters.rs` (`Field`, `Filters`) | `window/metadata_panel.rs`, `window/search.rs` |
| A gallery destination's photo list (formats, RAW+JPEG, Recently Added, Files check, order) | `src/window/photo_list.rs` (`photo_list`) | callers: `refresh_grid_inner` (`window/library.rs`), startup and library switch (`window/build.rs`), collection navigation (`window/collection_navigation_widgets.rs`); GTK side `apply_photo_list_pairing`, `show_photo_list_now`; owner rule `photo-list` |
| What a view browses (rating rule, narrowed check, browse queries) | `src/db/browse_scope.rs` (`BrowseScope`) | sidebar mapping `browse_scope`/`browse_destination` in `window/library.rs`; queries `db::browse_photos`, `browse_albums`, `search_albums`, `filters::facets`, `count_matching`; Files check `apply_files_check` (`window/photo_list.rs`) calling `FilesChoice::keeps` (`src/db/files_choice.rs`) |
| Onboarding | `src/library_home/setup.rs` (`SetupHome`, inline in Home for empty libraries and Getting Started) | `library_home.rs`, `window/build.rs` (`HomeSetupActions`) |
| Home dashboard | `src/library_home.rs` (`LibraryHome`) | `library_home/scrapbook.rs`; data `db/library_home.rs` |
| Library Hero | `src/library_home/hero.rs` (choice + drawing), `src/library_home/preview.rs` (sharp previews), `db/library_home.rs` (pin, shuffle, Hero album) | photo menu `window/photo_actions.rs` (Add to Library Hero, Set as Hero), hero options in `window/build.rs`; rename/delete refused for `Album::is_system` (`db/albums.rs`, `sidebar.rs`, `albums/actions.rs`); `docs/library-hero.md` |
| Network shares | `src/network_shares.rs` | `smb_transport.rs`, `private_smb.rs`, `private_nfs.rs`, `native/*.c`, `network_picker.rs` |
| Window layout/split | `src/window/layout.rs`, `window/layout_settle.rs` | responsive tests `window/responsive_tests.rs` |
| App paths / storage | `src/app_paths.rs` | cache paths in `thumbnail/cache.rs` |

## 7. Diagnostics & CI (see AGENTS.md for full rules)

- Trace env vars (opt-in, read at runtime - never remove): `PICASA_TRACE` (master, 193 refs
  at verification), `PIC_STARTUP_TRACE` (`startup_trace.rs`), `PIC_INSPECTOR_TRACE`,
  `PIC_SCREENSAVER_TRACE`, `PIC_LIGHTBOX_OPEN_TRACE`, `PIC_COLLAGE_TRACE`,
  `PIC_LIBRARY_MAINTENANCE_TRACE`, `PIC_GALLERY_RESTORE_TRACE`, `PIC_METADATA_TRACE`,
  `PIC_EXPORT_BENCH_ALBUM` (debug only). Trace helpers: `nav_transition_trace.rs`,
  `scroll_trace.rs`, `thumbnail_trace.rs`.
- Gallery scroll and thumbnail diagnostics:
  - `PIC_SCROLL_FRAME_TRACE`: per-frame `interval_ms`, layout, `window=WxH` and scroll `value` after each paint. Cheap; use it for honest frame-rate numbers.
  - `PIC_SCROLL_TRACE`: wheel/touchpad input routing.
  - `PIC_THUMBNAIL_TRACE_URI=<substring>`: per-thumbnail pipeline stages; `/` matches everything and is useful to count decodes.
  - `PIC_HONEYCOMB_MASK_TRACE`, `PICASA_TRACE_SCROLL_STACKS`.
  - `PIC_SCROLL_BENCH=folder|photos` (+ optional `PIC_SCROLL_BENCH_RATE=<notches/s>`, default 12): scripted wheel scroll of the Folder view or All Photos on the live app (it waits up to 2 minutes for that view to be on screen) through the real wheel glide (cold, warm, cold2 phases marked `PIC_SCROLL_BENCH phase=`), then closes the window. Combine with `PIC_SCROLL_FRAME_TRACE=1`. Run it once with the pointer resting on the photos and once without, because pointer effects only show with a pointer over the window.
  - `PIC_HONEYCOMB_RENDER_MODE=live|gsk` (Honeycomb render path).
- **Measuring scroll performance:** `PICASA_TRACE` prints per tile bind/assign and itself inflates frame times; it once made zoom steps look like 70-120 ms that were 21-32 ms without it. Use `PIC_SCROLL_FRAME_TRACE` alone, or Sysprof: `sysprof-cli --gtk --use-trace-fd --no-perf <file>.syscap -- ./target/debug/pic-rs` records GTK's per-frame phase marks (update, layout, Validate CSS, snapshot, render, presentation). Stop the capture with SIGINT to `sysprof-cli`. The `.syscap` MARK frames can be read with a small script: 256-byte header, 24-byte frame headers, type 10 = mark.
- Other behavioral env vars: `PIC_EDIT_RENDERER` (auto/gpu/cpu editor renderer),
  `PICASA_LEGACY_FOLDER_LIST` (force legacy folder ListView path),
  `PIC_TEST_EDIT_REFERENCE` (real-photo tests).
- CI (9 workflows, path-scoped; each runs `cargo check --locked` plus targeted tests):
  - `editor-quality.yml`: `src/edit/**`, `src/window/operation_progress.rs` - `edit::` tests
    (render, export_batch, export_metadata, model, filters), `native_preview_geometry_tests`,
    NEF wide-gamut test, plus ignored GPU-parity tests (`gtk_gl_area_*`) under xvfb.
  - `collage-sidebar-check.yml`: `src/collage/editor.rs` - `collage::` + ignored resize test under xvfb.
  - `screensaver-check.yml`: `src/screensaver.rs`, `src/screensaver/**`, `src/main.rs`, `src/window/toolbar.rs` - `screensaver::`.
  - `selection-infobar-check.yml`: `src/infobar.rs`, `src/grid/selection.rs`, `src/window/build.rs`, `src/css/base.css` - full suite + ignored InfoBar test under xvfb.
  - `compact-sidebar-check.yml`: `src/window/layout.rs`, `src/window/build.rs`, `src/settings.rs`, `src/css/base.css`, `src/css/components/sidebar_resize.css`, `tests/compact_sidebar_x11_drag.py` - static regression guards + drag repro.
  - `nef-quality-harness.yml`: `src/thumbnail.rs`, `src/thumbnail/viewer.rs`, `src/thumbnail/raw_quality.rs`, `src/develop.rs`, `src/develop/**` - `raw_quality::tests`, `develop::` tests, NEF cache tests.
  - `scrapbook-skin-check.yml`: `themes/scrapbook/**`, `src/css/theme_discovery.rs`, `src/window/theme.rs`, `src/library_home.rs`, `src/library_home/**`, `src/db/filters.rs`, `src/window/metadata_panel.rs`, `src/library_home_tests.rs`, `src/db.rs`, `src/db/scrapbook.rs`, `src/window/layout.rs`, `src/db/library_home.rs`, `src/main.rs`, `src/albums/card.rs`, `src/css/base.css`.
  - `gpu-packaging-validation.yml`: `workflow_dispatch` only (expensive AppImage GPU validation).
  - `appimage-release.yml`: on GitHub release / packaging script paths.
- Scripted interaction checks (private Xvfb, `cargo run`, a copy of a GUI-harness library): `scripts/front-surface-checks/run.sh` (viewer, editor, date overview, zoom slider) and `scripts/library-switch-checks/run.sh` (library switch, Exit confirmation and restart restore the viewport).
- GUI regression: `scripts/test-gui.sh` (suites via `PIC_GUI_SUITE=all|startup|library|import|viewer|editing|edit-navigation|browse-navigation|screensaver|native|wayland`; `native` delegates to `test-gui-native.sh`), artifacts in `reports/gui-tests/`. See `scripts/README-gui-tests.md`.

## 8. Gotchas

- Module layout is mixed intentionally and **`include!`-based**: `db.rs`, `grid.rs`, `lightbox.rs`,
  `thumbnail.rs` are root files that `include!` most sibling files (so e.g. `grid/view.rs` is
  part of the flat `grid` module, not `grid::view`); `window.rs`/`window/build.rs` and
  `edit/editor.rs` use in-function `include!` for code that needs live widgets in scope.
  `edit` and `collage` use `mod.rs`. Never convert between styles.
- `src/grid/grid.rs`, `src/db/migration.rs`, and `src/thumbnail/texture.rs` are **orphan files**:
  tracked in Git but referenced by nothing and not compiled. Do not edit them expecting behavior
  changes; do not "fix" code by copying from them.
- `window/build.rs` (7,470 lines) and `edit/live_gpu.rs` (5,960) are the two monster files -
  search within them rather than reading top to bottom.
- `window/immersive.rs` is `include!`d inside a `window::build` function in `build.rs`
  (presentation-only; needs live widgets in scope).
- Tests needing display/OpenGL/hardware are `#[ignore]`d; run under
  `xvfb-run -a env GSK_RENDERER=cairo cargo test --locked <name> -- --ignored --test-threads=1`.
- All 1,136 tests share GTK/GLib globals: always `--test-threads=1`.
- `gtk::init()` can run on only one thread per process, so two ignored display tests in one `cargo test` run can fail with "Attempted to initialize GTK from two different threads". Run such tests individually. Tests that only create `gdk::MemoryTexture`s need no `gtk::init()` at all.
- **An installed Flatpak PIC shares the application ID.** While it runs, `cargo run` hands off to it and exits immediately with no output. Run `pgrep -af pic-rs` before launching a dev build, and make sure live testing happens in the dev build, not the Flatpak.
- Wheel smoothing lives in `window/navigation.rs`; scrub, settle and the thumbnail pump in `window/scroll_motion.rs` (see [Gallery thumbnail & scroll pipeline](#gallery-thumbnail--scroll-pipeline)).

## 9. Feature impact and validation matrix

Likely dependencies and test entry points; inspect the current test definitions and `AGENTS.md` before running. All cited suites below were confirmed to exist at verification.

| Feature / entry point | Neighboring features at risk | Focused validation to locate first |
|---|---|---|
| Immersive overlay / `window/immersive.rs` | Sidebar pin/hover, compact mode, responsive split, gallery width and scroll anchoring | `window/immersive_tests.rs`, `window/responsive_tests.rs`; manual hide/reveal cycles in Grid, Honeycomb, Photo Wall, Masonry |
| Sidebar / `sidebar.rs` | Filters, navigation persistence, compact visibility, immersive overlay | `tests/compact_sidebar_x11_drag.py` (standalone repro only), `compact-sidebar-check.yml`, relevant window tests |
| Window split / `window/layout.rs` | All gallery layouts, sidebar, metadata panel, fullscreen/immersive | `window/responsive_tests.rs`, `window/immersive_tests.rs`, `scripts/test-gui.sh` suites |
| Honeycomb / `grid/honeycomb_raster.rs` | Tile caches, mask edges, thumbnail quality, scroll frame times, memory, Photo Wall anchoring | `grid/photo_wall_tests.rs`, `grid/history_tests.rs`; real-gallery scroll check |
| Grid virtualization / `grid/virtualization.rs` | Selection, folder stream, viewport anchoring, grouped view | `grid` tests, history/sectioned-folder tests, interactive scroll/zoom verification |
| Thumbnail / `thumbnail/*.rs` | Grid, lightbox, RAW/NEF/DNG display, cache eviction, edited previews | Decoder/cache-focused tests; `nef-quality-harness.yml` for NEF/RAW paths |
| Editor recipe / `edit/model.rs` + `edit/render.rs` | GPU live preview, export, printed photos, collage, persistence | `editor-quality.yml` (incl. `gtk_gl_area_*` parity tests under xvfb); compare preview and exported image |
| Database / `db.rs` + `db/*.rs` | Libraries, scanner, filters, metadata, migrations | `db/tests.rs`, migration tests, library open/reopen checks |
| Screensaver / `screensaver.rs` | GPU effects, photo picking, preferences and preview | `screensaver::` tests and `screensaver-check.yml` |
| Network shares / `network_shares.rs` | SMB/NFS transport, progressive scan, offline status, recovery | `scanner` network tests; check on unavailable remote source |

**Manual regression rule:** For UI changes, verify not only the target mode but also normal and compact modes, keyboard behavior, scrolling, window resize, and the gallery layouts touched by the change. A standalone GTK repro is **not** a replacement for testing the real application.

## 10. Agent navigation protocol

1. **Read `AGENTS.md` first.** It is authoritative for tools, build/run instructions, tests, branch discipline, and unrelated working-tree changes.
2. **Locate the task** in Section 6, then inspect the listed source, call sites, and relevant tests. Search by symbol/function name, not by recorded line number.
3. **Map the impact** using Sections 5 and 9. Identify state ownership and which layout, cache, renderer, or persistence path is affected.
4. **Minimize scope.** Reuse existing widgets and implementations. Do not recreate the sidebar, add parallel layout state, change persistent settings, restructure modules, or modify unrelated UI just to fix a localized issue.
5. **Preserve invariants.** For immersive transitions, keep gallery viewport geometry/scroll position stable unless resizing is intentional. For rendering changes, preserve thumbnail quality and preview/export consistency (CPU `apply_recipe` vs GPU `LiveGpuCanvas`). For background work, keep GTK objects on the GTK thread.
6. **Validate at the narrowest useful level first**, then run broader build/tests and GUI checks required by `AGENTS.md`. Check warnings, not just exit status. Run `cargo run` for interactive verification when required and a display is available.
7. **Report results accurately:** files touched, behavior changed, tests actually run, skipped checks, known limitations, and Git status. Do not claim visual, hardware, or performance validation without measurements.
8. **Update this index only when architecture changes.** If a module is renamed, moved, newly owns a feature, or gains a significant dependency, update the relevant map/Quick-Edit/matrix entries together. Do not automatically refresh every line count for small code changes.

## 11. Audit refresh checklist

Completed once on 2026-11-14 against commit `3f57bf31` + uncommitted working-tree changes (see metadata). Re-run this checklist when re-verifying:

- Record `git rev-parse HEAD`, branch name, and audit date in the metadata table; note any dirty working tree.
- Confirm that indexed files actually exist; remove or mark absent/orphan paths (current orphans: `grid/grid.rs`, `db/migration.rs`, `thumbnail/texture.rs`), and find newly declared modules.
- Verify ownership from `mod`/`include!` declarations, constructors, call sites, and tests. Treat any old description as a hypothesis until checked.
- Refresh important symbol names and feature relationships first; exact line counts are optional and should remain labeled approximate.
- Check `AGENTS.md` and `.github/workflows/` for the actual commands, CI paths, and test labels; do not invent a suite.
- Check that `window/immersive.rs` inclusion (inside `window/build.rs`) and its interaction with `window/layout.rs` still match the working code.
- Verify the thumbnail/GPU rendering relationship before declaring a universal render pipeline (`edit::render` CPU path vs `edit/live_gpu.rs` GLArea path).
- Keep documentation-only changes separate from code modifications; preserve unrelated working-tree files.

**Verification status:** fully re-verified against the live checkout on 2026-11-14 (commit `3f57bf31`, branch `main`, dirty tree as noted). All paths, module declarations, key symbols, CI paths, and the Quick-Edit Guide were checked against source. No source code was modified as part of this verification.
