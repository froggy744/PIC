# Library data: database, scanning, imports, network, photo lists

What is in the library, how it gets there, and which photos a view lists.

See also: how a scan appears in the gallery: `window/scan_view.rs` below; Settings pages in [app](app.md); `docs/metadata-filters.md`.

## Tasks

| I want to change... | Read first | Then edit / rules / tests |
|---|---|---|
| Folder scanning / import | `src/scanner.rs` (`ScanEvent`, `ScanControl`), `scanner/progressive.rs` | how the window shows a scan: `window/scan_view.rs` (reducer), `window/scan_view_widgets.rs` (timer); SD import `sd_import.rs`; network RAW dimensions `photo_metadata/network_raw.rs` |
| Database schema / queries | `src/db.rs` (SCHEMA, row structs) | specific `db/<area>.rs`; migrations in `db/core.rs` (schema) + `db/path_migration.rs` (storage relocation) |
| Metadata/facet search | `src/db/filters.rs` (`Field`, `Filters`) | `window/metadata_panel.rs`, `window/search.rs` |
| A gallery destination's photo list (formats, RAW+JPEG, Recently Added, Files check, order) | `src/window/photo_list.rs` (`photo_list`) | callers: `refresh_grid_inner` (`window/library.rs`), startup and library switch (`window/build.rs`), collection navigation (`window/collection_navigation_widgets.rs`); GTK side `apply_photo_list_pairing`, `show_photo_list_now`; owner rule `photo-list` |
| What a view browses (rating rule, narrowed check, browse queries) | `src/db/browse_scope.rs` (`BrowseScope`) | sidebar mapping `browse_scope`/`browse_destination` in `window/library.rs`; queries `db::browse_photos`, `browse_albums`, `search_albums`, `filters::facets`, `count_matching`; Files check `apply_files_check` (`window/photo_list.rs`) calling `FilesChoice::keeps` (`src/db/files_choice.rs`) |
| Network shares | `src/network_shares.rs` | `smb_transport.rs`, `private_smb.rs`, `private_nfs.rs`, `native/*.c`, `network_picker.rs` |

## How the files fit together

`src/db.rs` holds SCHEMA and the row structs. It `include!`s `folder_scope`, `core`, `libraries`, `albums`, `photos`, `history`, `library_home`, `scrapbook`, `settings`, `overlay_assets`, `presets`, `tests`, `path_migration` and `network_import`, and declares the rest as `mod`.

Network path: `network_picker` (UI) -> `network_shares` -> `smb_transport` / `private_smb` / `private_nfs` (no mounts) -> `scanner` + `db/network_import` (resumable jobs).

## Files

| File | What it owns |
|---|---|
| `src/metadata_index.rs` | Cancellable metadata-only backfill (off GTK thread). **With:** `db`, `photo_metadata` |
| `src/photo_metadata.rs` | **Photo metadata** (candidate 125): `read_metadata` (date, camera, lens, exposure, display size; bounded header reads on network shares) and `read_exif`. `photo_metadata/network_raw.rs` finds RAW dimensions in a few small reads. Tests inline. **With:** `db::PhotoMetadata`, `network_shares`; used by `scanner`, `metadata_index`, `window/open_files`, `edit/export_metadata`, `thumbnail` |
| `src/network_picker.rs` | Direct-share import picker UI (Linux-only, `#[cfg(target_os = "linux")]`). **With:** `network_shares` |
| `src/network_shares.rs` | Userspace SMB+NFS facade (`visit_scan`, `Entry`); no kernel/GIO mounts. (Linux-only.) **With:** `smb_transport`, `private_smb`, `private_nfs` |
| `src/private_nfs.rs` | Rust side of the userspace NFS client (dlopen libnfs). (Linux-only.) **With:** `native/private_nfs.c`, `network_shares` |
| `src/private_smb.rs` | Rust side of the userspace SMB client (dlopen libsmbclient). (Linux-only.) **With:** `native/private_smb.c`, `smb_transport` |
| `src/csv_file.rs` | **CSV file**: `save(destination, header, fill)`, the one CSV writer (quoting, temporary file, rename). **With:** `db/metadata_csv`, `window/operation_report` |
| `src/sd_import.rs` | Camera/SD-card import dialog (mount detect, preview, selection). **With:** `card_copy`, `window/activity` |
| `src/card_copy.rs` | **Card copy** (candidate 123, no GTK): `CardCopy::run` copies files into the import folder and reports each; `CopyEnd` says how it ended and whether to add to the library. Tests inline. **With:** `edit::export_batch::publish_export`; called by `sd_import` |
| `src/smb_transport.rs` | Runtime-dlopened libsmbclient transport (SMB URI parsing, browsing, download). (Linux-only.) **With:** `network_shares`, `private_smb` |
| `src/source/availability.rs` | **Photo availability** (candidate 50): `Availability::decide(source_reachable, original_missing, corrupt)`, the one offline > missing > corrupt order used by the tile badge, `FilesChoice::keeps` and the viewer (`PhotoObject::availability`/`original_readable`). Table test. |
| `src/source/root_availability.rs` | **Root availability** (candidate 96.2): `RootAvailability` (`source::roots()`), the one owner of imported-root reachability: `open_library` (local roots answered within a short wait, shares in the background), `set_roots`/`add_root`, `refresh` (deduplicated per root, last answer kept), `state`/`reachable` (never probe), `publish_folders`/`folder_reachable`, a listener on change, a stall watchdog (4 s) and at most 8 probes in flight; `RootProber` seam with `FileSystemProber` and a scripted test adapter. The window side (`AvailabilityUi`, `install_mount_watch`, `refresh_availability_now`) is in `window/availability.rs`; `db::folders` only reads it. **With:** `db/photos.rs`, `window/availability.rs`, `window/build.rs` |
| `src/similar.rs` | **Similar photos**: `find(connection, id)` ranks a photo's versions (metadata and file number) and look-alikes (512-bit gradient fingerprint of cached thumbnails, remembered for the session; `LOOK_ALIKE` threshold); `query` / `queried_photo` are its search text. Read by `BrowseScope::predicate` (members) and `photo_list` (order, sections for `GroupMode::Similar`, details, RAW+JPEG shown separately); `window/result_heading.rs` says the result, and missing thumbnails, above the grid; opened by the photo menu through `PhotoActionContext::find_similar` (`window/build.rs`). Trace: `PIC_SIMILAR` under `PICASA_TRACE`. |
| `src/duplicate_files.rs` | **Duplicate files**: `retain(photos)` keeps photos whose picture is in another file too (same size or same shot, then a sample, then the whole file; JPEGs through `picture_hash`, without embedded text; links to one file skipped) and returns the sets and how many could not be checked; `rank` puts the copy to keep first, `extras` lists what Select Extra Copies selects (never a copy with its own edits or album, never the last one there). Run by `FilesChoice::Duplicates`; `window/result_heading.rs` says the result above the grid. |
| `src/scanner/leftover_records.rs` | **Leftover records**: old records of moved photos whose copy the library already has. `find` plans (changes nothing), `tidy` removes the old record, or gives it the copy's place when it carries work; uncertain pairs, empty files and work on both stay. Needs a turn between scans (`scanner::NoScan`). A scan itself never does this (`scanner/missing_photos.rs`). **With:** `window/missing_photos.rs` |
| `src/source/original_probe.rs` | **Original probe** (candidate 50, smaller version): `OriginalProbe::shared().check(path, folder_id) -> Option<bool>`, a bounded "original still there?" check any thread can call (per-thread helper, 2 s stall, stalled folders skipped 60 s, at most 4 stuck checks), plus `folder_stalled`/`mark_stalled`. `batch()` answers a whole list from one listing per folder, local or on a share (one connection for all folders; a folder that is gone means its files are missing; names compared without percent-encoding). Used by Files → Missing (`FilesChoice::retain`); the badge probe in `grid/tile.rs` shares its stalled folders. Fake-check tests. **With:** `db/files_choice.rs`, `grid/tile.rs` |
| `src/window/library_opening.rs` | **Library opening** (candidate 112): `LibraryCatalogue::read` (strict, for a switch) or `read_or_default` (startup), then `open` gives an `OpenedLibrary` (settings, session, folders, albums, counts, filter, sort, photo list, unfinished network imports, `page`, `viewport`). Tests inline; the real switch: `a_library_switch_reopens_its_own_album_or_keeps_the_open_library` in `library_settings.rs`. **With:** `window/build.rs` (startup, `switch_library_slot`) |
| `src/window/scan_job.rs` | **Scan job** (candidate 79, pure apart from `stop_for_cleared_database`): `ScanJob` with private fields; `queue_import`, `begin_refresh` / `refresh_ready`, `retry`, `begin_maintenance`, `start_next`, `finished` / `cancelled`, `stop`, `leave_library`; also `ScanJobKind` and `PhotoScanRequestReason`. **With:** `scanner::ScanControl`, `window/activity` |
| `src/window/scan_view.rs` | **Scan view** reducer (candidate 19, pure): `ScanView::admit` (generation, reset, Stop gate), `on_event` (append admission, in-place rereads, rebuild rules, job bookkeeping on Finished/Cancelled, messages) returning `ScanEffect`s, `begin_tick` / `end_tick` (batches 192 photos, 128 tiles; sidebar counts at 50 photos or 250 ms). Sees the window through `ScanViewFacts`. Table and event-sequence tests. **With:** `scanner::ScanEvent`, `window/scan_job.rs`, `db::BrowseScope` |
| `src/window/scan_view_widgets.rs` | **Scan view** GTK adapter: the 50 ms scan timer (`install(ScanTimerParts)`), refresh-prepare events, at most 64 events / 8 ms per tick, effects through `photo_changed`, `refresh_smart_album_counts`, `refresh_grid`; prints `PIC_WATCH` / `PIC_SCAN_UI` / `SCAN FAILED` / `SCAN COMPLETE` lines. **With:** `window/scan_view.rs`, `window/library.rs`, `sidebar` |
| `src/window/folder_watch.rs` | **Folder watch** (candidate 87, pure): `watch_targets` (the watched folders and their catalogued subfolders, each mapped to its imported root via `watch_scan_root`), `FolderWatch::reconcile` (`WatchPlan`: monitors to cancel and add, catch-up roots; another library drops everything), `changed`, `due` (750 ms quiet, never while a scan runs, longest-quiet root first), `clear_pending`. Table tests. **With:** `db::Folder` |
| `src/window/folder_watch_gio.rs` | **Folder watch** GIO adapter `FolderWatcher`: owns the `gio::FileMonitor`s, the observable probe (no direct network sources; `is_dir` locally, cached availability for URIs), `rebuild`, `take_due`, `clear_pending`; prints `PIC_WATCH rebuild` / `event` / `dispatch` and `WATCH ERROR`. **With:** `window/build.rs` (`rebuild_folder_watches`, the 250 ms watch poll, maintenance cancel) |
| `src/window/photo_list.rs` | **Photo list** (candidate 15): `PhotoListRequest` (filter, `BrowseScope`, sort, `favorites_only`), `photo_list` (query, formats, RAW+JPEG pairing, Recently Added limit, Files check, then Folder stream / History order / sort; returns photos plus pairing mode and pair folders), `photo_list_has_photos` (no ordering). Owns `collection_photos`, `limit_recently_added`, `apply_files_check`. No GTK; used by the grid refresh, startup, library switch and collection navigation. Owner rule `photo-list`. **With:** `db`, `image_format`, `window/library.rs` (sorting) |
| `src/window/library.rs` | Folder navigation, grid refresh, viewport anchoring per `SidebarFilter`. `browse_destination` / `browse_scope` map a sidebar destination and search onto the **browse scope** (`albums_home_scope` for the Albums home); the grid refresh runs the **photo list** pipeline on a worker and applies it while current (`apply_photo_list_pairing`); `show_photo_list_now` shows a GTK-thread list (library switch, collection navigation) after invalidating running refreshes; `toolbar_rating_applies` decides where the toolbar rating counts (not on Ratings / Rating(n)); `scan_may_append_new_photos` gates the scan's progressive appends. **With:** `sidebar`, `grid`, `db` |
| `src/window/local_import.rs` | Folder imports (candidate 116): `ImportSource::{Local, Network, Card}.import` is the one check and dialog for an excluded folder; `queue_local_import` registers a local or card folder and queues it on the scan job (refuses an excluded one); `register_elsewhere` gives a card copy that ends after a library switch to the library it was started in; `pause_network_imports` saves stopped network imports as paused. **With:** `db`, `window/scan_job.rs`, `window/build.rs` |
| `src/window/availability.rs` | The window side of root availability: `install_mount_watch` (from the start of window build), `AvailabilityUi` (folder view read off the GTK thread, applied only on change unless forced), `refresh_availability_now`, `open_library_roots`; unavailable-photo dialog, thumbnail recovery. **With:** `source.rs`, `thumbnail`, `db` |
| `src/window/search.rs` | Search entry wiring + folder/photo suggestion popovers. **With:** `db/filters.rs` |
| `src/db/photos.rs` | Photo/folder inserts, search, raw+JPEG pairing. |
| `src/db/filters.rs` | Metadata filter model: `Field`, `Selection`, `Filters` (metadata only), Smart Album `AlbumRules` (own saved rating, `predicate`), `facets` and `count_matching` over a `BrowseScope`. |
| `src/db/browse_scope.rs` | **Browse scope** (candidate 14): `BrowseScope` (destination, search, toolbar rating, metadata filters; `load`, `effective_rating`, `is_narrowed`, `files_check`, `narrowing`, `predicate`), `Destination`, the typed `RatingFilter` (star ratings, or `Files(FilesChoice)`), `BrowseSnapshot` for stale async results. The only reader of the session rating setting. |
| `src/db/files_choice.rs` | **Files choice** (candidate 49): `FilesChoice` (Online, Offline, Missing, Corrupt, Duplicates), its one table `row()` (key, toolbar label, panel/notice name, tooltip, icon, `follows_availability`), `ALL` (panel order), `TOOLBAR_ORDER`, `from_key`, and the check `keeps(&Photo)` the photo list runs. Read by the toolbar menu (`rating_menu` in `window/library.rs`), the panel's Files menu, `AlbumRules::capture` and the availability refresh in `window/build.rs`. Table test over every choice. |
| `src/db/libraries.rs` | Multi-library registry, create/open/backup (`automatic_backup_if_due`). |
| `src/db/tests.rs` | DB test helpers + tests. |
| `src/db/folder_scope.rs` | **Folder scope** (candidate 129): `path_is_inside` / `inside_sql`, the one exact rule for a path inside a folder. |
| `src/db/network_import.rs` | **Network import job** (candidate 135): the only reader and writer of the `network_import_*` and `network_photo_work` tables: states, progress, folders listed and to do, pairs, work queue. |
| `src/db/database_snapshot.rs` | **Database snapshot** (candidate 133): `take(source, destination)`, the one copy behind manual and automatic backups and restoring; used by `libraries.rs`. |
| `src/db/scan_memory.rs` | **Scan memory** (candidate 134): storage and newest photo per folder (table `folder_scan_memory`, removed with the folder); used by `scanner.rs` and `scanner/missing_photos.rs`. |
| `src/db/library_arrival.rs` | **Library arrival** (candidate 131): `LibraryArrival::{Create, Open, Restore}.bring_in()`, the one way a library comes into PIC; used by `settings/database.rs` and `src/library_recovery.rs` (the recovery window at startup). |
| `src/db/core.rs` | `database_path`, `open`/`open_existing`, **catalogue write** (`write`: every save of several steps begins with it, never with `unchecked_transaction`), connection config, legacy schema migration. |
| `src/db/migration.rs` | **Orphan file** (GVfs FUSE-path -> `smb://`/`nfs://` rewrite) - tracked but referenced by nothing; not compiled. |
| `src/db/settings.rs` | Generic settings table + `library_counts`/`sidebar_counts`. |
| `src/db/history.rs` | Edit history, collage project storage. |
| `src/db/library_home.rs` | Home dashboard aggregate queries. Library Hero: pin setting (`library_hero_pin`, `set_library_hero_pin`, old single-id value read as-is), shuffle seed, Reset, the system album (`ensure_library_hero_album`, `add_photos_to_library_hero`, `albums.system = 'library-hero'`) and its bounded seeded sample. |
| `src/db/path_migration.rs` | Stored path rewrite after relocating application storage. |
| `src/db/albums.rs` | Album CRUD + cover frames/photos; Smart Album rules (`create_smart_album`, `set_album_rules`, `album_rules`), the one membership predicate `album_membership`, `manual_albums` (destinations only), `albums` / `browse_albums` (with counts, for workers) and `album_list` (Smart Albums `NOT_COUNTED`), `albums_containing_photo` (the photo menu's In Albums). |
| `src/db/album_sets.rs` | **Album sets**: the one rule behind Smart Albums made together (`album_sets` table, `albums.set_id`). `create_planned_albums` makes them, `album_sets.deleted` remembers the ones deleted by hand, `saved_album_set` finds an album's set (also recognises older ones), `plan_album_set_change` + `change_album_set` edit the rule for all of them. |
| `src/db/metadata.rs` | photo_metadata store/normalize/backfill. |
| `src/db/metadata_csv.rs` | **Metadata export**: `export(library, destination)` writes one CSV row per photo not in the trash, from a read-only snapshot of any library; older catalogues leave missing columns blank. |
| `src/db/scrapbook.rs` | Scrapbook tags/notes. |
| `src/db/overlay_assets.rs` | Legacy overlay asset metadata (display names of hash-only overlays). Copies live on disk: see `edit/overlay_store.rs`. |
| `src/window/photo_sort.rs` | **Photo sort**: which sort and grouping each destination shows, and the order itself. |
| `src/window/history_switch.rs` | History's All / Collages / Photos switch above the grid. |
| `src/window/result_heading.rs` | The heading above the grid for Duplicates and Find Similar Photos. |
| `src/db/presets.rs` | Saved editing styles (My Presets) rows. |
| `src/db/library_stats.rs` | **Library statistics** for the Library Manager, read without opening the library. |
| `src/photo_metadata/network_dimensions_regression_tests.rs` | Tests: photo dimensions read over a network share. |

## Whole directories

- **`src/scanner/`** - root `scanner.rs` (2073, `spawn_scan_mode` reports the one end of a scan; `ScanEvent`, `IndexedPhoto`, `ScanControl`); `progressive.rs` (959, incremental scan incl. network sources) + `progressive/tests.rs` (495); `intake.rs` (**scan intake**: which listed files and folders a scan takes, and RAW+JPEG pair halves); `scan_catalogue.rs` (**scan catalogue**: every scan write, `RunningCounts`, `NetworkCatalogue`); `missing_photos.rs` (**missing photos**: what becomes of photos a complete scan did not list, moved photos keep their row; tests inline).

## What a change here can break

| Change | At risk | Check first |
|---|---|---|
| Database / `db.rs` + `db/*.rs` | Libraries, scanner, filters, metadata, migrations | `db/tests.rs`, migration tests, library open/reopen checks |
| Network shares / `network_shares.rs` | SMB/NFS transport, progressive scan, offline status, recovery | `scanner` network tests; check on unavailable remote source |
