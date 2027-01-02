# Metadata filters

![PIC V1 — filter metadata panel](../screenshots/screenshots-V1/filter%20metadata%20panel.jpg)

![PIC V1 — grid metadata view](../screenshots/screenshots-V1/grid%20metadata%20view.jpg)

## Using filters

The **Filters** button sits in a compact filter row below the app header, beside the category dropdowns. Its active marker indicates applied filters. The photo count and active-filter count sit at the right, beside **Clear all** and library **Refresh**. Closing the Explorer retains active filters; individual value/range chips remove one selection, and **Clear all** resets metadata and the existing rating filter.

The row starts with Camera, Manufacturer, Capture date, File type and Rating. The plus control opens the category checklist; choices are saved per library. Categories combine with AND. Multiple values in a category combine with OR. Numeric and date bounds are inclusive; dates use `YYYY-MM-DD`, shutter ranges use seconds. **Capture time** filters by time of day on any date: pick hours (e.g. 06:00 – 06:59) or enter an inclusive `HH:MM` range; a range such as 22:00 to 02:00 passes midnight. Combine it with Capture date for a time on certain days. Available categories include lens, ISO, aperture, shutter speed, focal length, exposure, white balance, dimensions, GPS, favourite, edited, EXIF presence and, while videos are on, **Photos or videos**. Rating uses PIC's original rating state.

The **Filters** button expands three metadata columns above the photo grid; collapsing it returns that space to browsing. Each column has a field dropdown, its own search entry and scrollable values with catalog counts. Use the compact **+** and **−** controls to add or remove columns, or drag the column-edge grip to resize. Columns and widths are saved per library. New and default configurations start with Camera, Aperture and Shutter speed. Choices and disjunctive counts come from catalog metadata in the current browsing scope. Lists display 100 choices at a time; **Show more** makes remaining values accessible without creating thousands of GTK controls at once.

The **Refresh** icon on the right refreshes the library. The indexing icon at the end of the filter controls starts metadata indexing; its tooltip identifies the action. Indexing scans previously imported originals on a worker, with progress and cancellation. Originals are never modified. Unavailable/changed files remain eligible for retry. Refresh a changed folder before retrying. Existing camera/lens metadata and file types are available immediately after migration, before expanded EXIF indexing.

Filters are session browsing state: panel close/reopen and layout changes preserve them; application startup and library switching reset them. PIC's global search and continuous Folder stream retain their existing semantics. Activating filters on the Library overview opens All Photos. Bookshelf keeps album cards and updates their matching counts/covers, including zero-result albums.

## Architecture and changed files

- `src/db.rs`, `src/db/{core,metadata}.rs`: additive `photo_metadata` table, indexes, original strings plus normalized keys, database-only seeding, guarded metadata updates.
- `src/db/{filters,photos,albums,history}.rs`: one parameterized SQL predicate shared by browsing queries and facets. Existing unfiltered administrative APIs remain available.
- `src/photo_metadata.rs`, `src/scanner.rs`, `src/db/network_import.rs`: existing EXIF/import pipeline supplies searchable fields, including TIFF/NEF and JPEG EXIF. No new dependencies.
- `src/metadata_index.rs`, `src/main.rs`: cancellable background indexing with source fingerprint checks and bounded batches; preserves edit recipes, history and thumbnail fingerprints.
- `src/window/{metadata_panel,toolbar,build,library,layout,photo_actions}.rs`, `src/window.rs`, `src/albums/card.rs`: filter row, three-column Explorer, asynchronous counts/facets, stale-response guards, gallery refresh pipeline, collection/layout integration and Bookshelf covers.
- `src/css/base.css`, `resources/custom-icons/metadata-filter-symbolic.svg`, `resources/icons.gresource{,.xml}`: theme-derived styling and bundled symbolic icon.

Enable `PIC_METADATA_TRACE=1` for facet-query durations and indexing totals. Existing navigation traces continue to report gallery/model refresh timing.

## Validation (2026-10-17)

Latest filter UI redesign, run on `feature/metadata-filters`:

- `cargo check`: passed.
- `cargo test count_matches_grid_filters_and_scope -- --test-threads=1`: passed. Covers matching counts across global, folder and album scopes, including rating.
- GTK tests `metadata_panel_theme_layout_and_close_reopen` and `metadata_filters_actual_window_folder_album_and_layouts`: passed individually. The panel test checks Standard GTK4 at 900px and 420px; the live-window test checks folder/album filtering and Grid, Photo Wall and Masonry.
- `rustfmt --edition 2021 --check src/window/metadata_panel.rs src/db/filters.rs`: passed; `git diff --check`: passed.
- `cargo fmt --all -- --check` reports the repository's existing formatting differences across unrelated files. They were left untouched.
- Running both ignored GTK tests in one process is unsupported by the current harness because GTK rejects initialization from two test threads; each test passes when run separately.

Earlier metadata feature validation, before this UI redesign:

Executed locally on `feature/metadata-filters`:

- `cargo test -- --test-threads=1`: **693 passed, 0 failed, 148 ignored**. Display-dependent tests are intentionally ignored in this run.
- `cargo test metadata_ -- --test-threads=1 --nocapture`: **27 passed, 0 failed, 6 ignored**. Covers combined camera/lens/ISO filters, OR choices, empty/cleared sets, missing versus pending EXIF, normalization/originals, migrations, folders/albums/search/ratings, synthetic NEF/JPEG extraction, cancellation/unavailable sources and successful PNG backfill preserving edits/fingerprints.
- Isolated Xvfb native GTK test `metadata_filters_actual_window_folder_album_and_layouts`: **passed**. Checks toolbar adjacency, real camera/ISO controls, persisted membership, close/reopen, Clear All, album counts and the existing gallery refresh path across Grid, Photo Wall and Masonry.
- Isolated Xvfb native GTK test `metadata_panel_theme_layout_and_close_reopen`: **passed** across **26 themes**, at 900px and 420px widths. This was an earlier run; generated screenshots were inspected for Monochrome Studio and Terminal. Following the user’s updated instruction, the final test now checks only Standard GTK4 and the toolbar button is icon-only.
- The Standard GTK4-only test at both widths and the live-window/layout test passed before this redesign. No all-theme checks were run for the current redesign.
- `cargo build`: passed.
- `cargo clippy --all-targets`: completed successfully, with existing project warnings; this is not a warning-free Clippy run.
- `rustfmt` applied to new Rust modules and added implementation blocks; `git diff --check` passed. Repository-wide `cargo fmt --check` reports pre-existing formatting differences, starting in unchanged `src/albums_view.rs`; unrelated files were not reformatted.
- Existing `scripts/test-gui.sh` library suite: startup/sample gallery, persisted ratings and folder membership passed. The run then stopped when AT-SPI bus activation was denied (`org.a11y.Bus: Permission denied`). **The full accessibility-driven suite did not pass.**

Reproduce the dedicated display tests separately (GTK tests must be serialized):

```sh
xvfb-run -a dbus-run-session -- env GTK_A11Y=none GSK_RENDERER=cairo cargo test metadata_filters_actual_window_folder_album_and_layouts -- --ignored --test-threads=1 --nocapture
xvfb-run -a dbus-run-session -- env GTK_A11Y=none GSK_RENDERER=cairo cargo test metadata_panel_theme_layout_and_close_reopen -- --ignored --test-threads=1 --nocapture
```

### Performance and practical limits

The in-memory catalog benchmark contained **100,004 photos**. A combined camera/ISO query materialized **25,001 matching records in 56 ms** on this machine. All source paths were offline; filtering did not open originals. This measures SQL/result construction, not cold-disk performance or end-to-end GUI latency.

Facet counts describe catalog matches before existing format visibility, RAW/JPEG pairing and Recently Added presentation limits; those existing presentation rules still govern displayed photos. The legacy Corrupt filter continues using its existing inspection path and is not incorporated into SQL facet counts.

Cancellation takes effect after the current source read; an already-blocked network read cannot be interrupted by the indexer. The existing bounded remote EXIF reader can leave fields unavailable when metadata lies outside its header budget. Proprietary MakerNote-only lens identifiers are not invented or decoded by a new dependency. RAW coverage here uses synthetic standards-based NEF/TIFF containers; no new real-camera RAW corpus or manual Wayland smoke run was available.

Smart Albums build on these filters; see below.

## Smart Albums

A Smart Album is an album whose photos are chosen by saved filter rules instead of being added by hand. Both kinds are one feature: they share the Albums sidebar section, the Albums overview (Grid, Bookshelf, Cover Flow), sorting, covers and context menus. A small symbolic icon (`pic-smart-album-symbolic`) marks Smart Albums; the overview's **Type** dropdown (All types by default) shows one kind or both.

- **Create:** New Album → **Smart Album** → **Next** opens the rules dialog, where the name can still be changed; it is checked on **Create**. The name is optional when conditions make several albums (Album per year, Album per month, Time blocks): their dates or times alone name them (“2019”, “2019-12 December”). The New Album dialog is the same everywhere (the sidebar's Albums **+**, Add to Album's **New Album…**) and always offers both kinds; photos from Add to Album go into a new manual album, while a new Smart Album's rules choose its photos.
- **Add to Album:** one list (`show_album_popover` / `build_album_popover`, `window/albums.rs`) for the InfoBar button, the photo menu (a popover beside its row, no dialog) and the Properties **+ Album** button beside **+ Add tag**. It lists manual albums only.
- **In Albums:** the photo menu lists the albums and Smart Albums the photo is in (`db::albums_containing_photo`, through `album_membership`), each opening as its sidebar row does (`win.open-album`).
- **Save as Smart Album…:** the filter row button (beside Clear) copies the active metadata filters and the toolbar rating filter into a new Smart Album, after a name and a review of the conditions. The copy is independent: later browsing changes never alter it. Online, Offline and Corrupt are not stored metadata; an active one is left out and named in the dialog.
- **Rules:** one condition per field, AND between conditions, OR between the values chosen for one condition, inclusive ranges, exactly as the filter panel. Every filter field except Files is available; each offers only the comparisons the filter predicate supports (value fields: *is any of*; numbers and capture date: also *between*, *at least*, *at most*). An album needs at least one valid rule; zero matching photos is allowed.
- **Capture month** and **Capture year** (Smart Album conditions only, not in the filter panel: `Field::CaptureMonth` and `Field::CaptureYear` are outside `Field::ALL`): Month = December is every December, with Year = 2019 that one only. Like Capture date, Capture time and Time blocks they read `filters::CAPTURED`: the stored capture date, or the camera date in `photos.taken_at` for photos whose full EXIF fields were not read yet. A photo with neither is under *Missing / unknown* (a file date is not a capture date). Earlier PIC versions cannot read such an album's rules and show it empty.
- **Album per year** (condition, new Smart Albums and Edit Rules on albums made with it): its values are years, with **All years**. PIC makes one Smart Album for each chosen year that has photos matching the other conditions, named “Dec 2018”, “Dec 2019”, … after the album name; each is saved as the other conditions plus Capture year. Running it again adds only albums whose names are new. It cannot be combined with Capture year or Time blocks.
- **Album per month** (condition, new Smart Albums and Edit Rules on albums made with it): the same for months, with **All months**. Alone: “January”, “February”, … over all years (add Capture year for one year). With Album per year: a calendar, one album for each month of each chosen year that has photos, “2019-12 December”. At most 200 albums at once. Code for both: `Field::YearAlbums`, `Field::MonthAlbums`, `db::plan_albums`, `db::create_planned_albums`.
- **Time blocks** (condition, new Smart Albums and Edit Rules on albums made with it): its comparison is *every hour* or *every 30 minutes*, and **Choose…** lists the clock blocks photos in the whole library were taken in (09:00 – 09:29, 09:30 – 09:59, …, any date) with their counts, plus **All times**. Instead of one album, PIC makes one Smart Album for each chosen block and day that has photos matching all the conditions, named as chosen under **Album Names**: *Time* (“09:00–09:30”, the default), *Date and time* (ddmmyy, “131226 - 09:00–09:30”), *Name and time* or *Name, date and time*. The dialog shows how many and an example name (“1,840 matching photos in 14 time albums, such as “09:00–09:30””) and which already exist. Album names are unique, so names without the date need photos from one day (add a Capture date condition), and next event's 09:00–09:30 album needs a name with the date. Each is an ordinary Smart Album saved as the other conditions plus Capture date = that day and Capture time within the block, so photos imported later join the block they were taken in, and earlier PIC versions read it. Add a Capture date or Source folder condition to keep one event; more than 200 albums is refused, Capture time cannot be combined with it, photos without a capture time go in no block, and running it again only adds albums whose names are new. It is not a filter panel category (`Field::TimeBlocks` is outside `Field::ALL`). Code: `filters::time_block_facets`, `db::plan_time_block_albums`, `db::create_planned_albums`.
- **Export Album…** (sidebar album menu and album card menu): opens the normal Export dialog with the whole album: its photos under the library's format and RAW+JPEG pairing settings, without the session's browsing filters. Code: `photo_list::album_export_photos`, action `win.export-album`.
- **Delete Albums…** (Albums view header): tick several albums, albums and Smart Albums alike, and delete them with one confirmation. Search narrows the list (e.g. “121226” for one event's time albums) and **Select All Shown** ticks what matches. Photos are never deleted; PIC's own albums are not listed. Code: `albums_view::present_delete_albums`, `db::delete_albums` (one transaction, all or none).
- **Edit Rules…** on one of several albums made together (Album per year, Album per month, Time blocks) edits the one rule that made them, name included, for all of them. The dialog says how many albums that changes and, before saving, how many it changes, adds and deletes. An album stays, with its id and cover, while its year, month or time block is still chosen, even if no photo matches any more; newly chosen ones that have photos are added; ones no longer chosen are deleted (never photos). An album renamed by hand keeps its name, and a deleted one is not made again until its year, month or time block is newly chosen (`album_sets.deleted` keeps which were deleted; the rule goes with its last album). A name another album has is refused and nothing changes. The rule is kept in the `album_sets` table and `albums.set_id`; each album also keeps its own plain rules, which is all other queries and earlier PIC versions read. Yearly and monthly albums from before sets were kept are recognised when they were stored within a few seconds, are named alike and share their other conditions. Code: `src/db/album_sets.rs` (`saved_album_set`, `plan_album_set_change`, `change_album_set`).
- **Delete Smart Albums…** (sidebar and album card menus of a Smart Album) deletes every album made with the same rule after one confirmation that says how many and names the first and last; photos stay. For an album made on its own it asks to delete just that album. Code: `show_delete_rule_albums` in `src/window/albums.rs`.
- **Edit Rules…** (sidebar and album card menus) on any other Smart Album changes the rules in place: id, name, cover and presentation settings stay. Rename, cover actions and Delete Album are the existing album actions. Deleting a Smart Album removes only its definition and presentation settings, never photos.
- **Read-only sources:** Smart Albums can be opened, browsed, filtered and used by the Screensaver and Scrapbook, but they are never manual destinations (Add to Album, Scrapbook Add Photo to Album and + Add photos, Remove from Album).
- **Browsing filters narrow** a Smart Album like any album, without changing its rules. Searching photos by album name covers manual albums only; Smart Albums are found by name in the album search suggestions.

### Implementation

- `albums.rules` (nullable TEXT, additive migration in `migrate_album_schema`): `NULL` is a manual album, otherwise `filters::AlbumRules` JSON. Unlike `Filters`, `AlbumRules` serializes the rating choice.
- `db::album_membership` is the single membership predicate every album consumer uses: `album_photos` for manual albums, the existing `Filters::predicate` for Smart Albums. There is no stored Smart Album membership. Missing, unreadable or unsupported rules match no photos, never the whole library.
- Counts and membership follow photo changes through existing events: photo mark commands, Properties and Library Home tags, editor saves, bulk edit/reset, rotation, trash, scanner imports/removals and metadata indexing. `refresh_smart_album_counts` (`window/albums.rs`) recounts on a worker, coalesces bursts, does nothing in libraries without Smart Albums, and never runs while scrolling. Inside an open Smart Album whose rules use the changed field, the gallery is rebuilt. Source-folder rules follow the storage path migration (`path_migration.rs` rewrites `albums.rules`); the old GVFS path migration (`db/migration.rs`) is no longer compiled.
- Rules dialog and condition model: `src/albums/rules.rs`. The line under the conditions comes from `preview`, on a worker; only the newest answer shows, and Save on a set of albums waits for it.

- **Never count Smart Albums on the GTK thread.** Counting reads the whole library, and a hundred of them held the window for seconds (issue #322). `filters::count_each` counts all albums in one read, working each field out once per photo. `db::albums` and `db::browse_albums` count, and belong on a worker; callers that need names, kinds or covers use `db::album_list`, whose Smart Albums are `db::NOT_COUNTED`: shown without a number, never as 0. So a library opens without their counts, creating albums counts nothing, and search suggestions say “Smart Album”. A batched recount waits while a worker is still counting. The album surfaces show the last known counts and covers at once and the worker's when they arrive (`Timing::KnownThenWorker` in `window/album_list.rs`; covers through `albums_view::pick_covers`). `db::albums_containing_photo` asks about its one photo only (`AlbumRules::photo_predicate`).

### Downgrade limitation

Earlier PIC versions ignore `albums.rules` and show a Smart Album as an empty manual album. Photos added to it there are stored as manual members, which this version ignores for Smart Albums. Back on this version the album keeps its rules.

No branch was merged into main or force-pushed.
