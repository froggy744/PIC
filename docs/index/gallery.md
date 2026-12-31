# Gallery: grid, walls, scrolling, selection

Every surface that shows photo tiles, and how thumbnails reach them.

See also: decoding in [thumbnails and RAW](thumbnails-raw.md); which photos are listed in [library](library.md); `docs/GALLERY_V2.md`.

## Tasks

| I want to change... | Read first | Then edit / rules / tests |
|---|---|---|
| **Honeycomb** (hex layout, border/gap, performance, scrolling) | `src/grid/honeycomb.rs` (hex math), `src/grid/honeycomb_surface.rs` (clip widget), `src/grid/honeycomb_raster.rs` (mask workers), `src/grid/photo_wall.rs` (`PhotoLayout::Honeycomb`), `src/grid/tile.rs` | `src/grid/photo_wall_layout.rs` (geometry), `src/settings/honeycomb.rs` (border and roundness prefs), `src/grid/view.rs` / `src/window/layout.rs` as applicable; test Grid/Wall/Masonry regression alongside Honeycomb (`grid/photo_wall_tests.rs`) |
| **Gallery scroll anchoring / restoration** | `src/grid/viewport_restore.rs`, `src/grid/surface_layout.rs`, `src/grid/view.rs`, `src/grid/navigation.rs`, `src/grid/virtualization.rs` | `src/window/library.rs`, `src/window/layout.rs`; validate scroll position after sidebar toggles and layout changes |
| **Gallery thumbnail loading, pop-in, blank tiles, scroll performance** | [Gallery thumbnail & scroll pipeline](gallery.md#gallery-thumbnail--scroll-pipeline) first; then `src/grid/virtualization.rs`, `src/grid/tile.rs`, `src/thumbnail_display.rs` | scrub, settle and pump rules in `src/window/scroll_motion.rs` (table tests); their GTK side and the settle prefetch in `src/window/scroll_motion_widgets.rs`; measure on the live app with `PIC_SCROLL_FRAME_TRACE` ([checks](checks.md)) |
| **Wheel scroll feel / easing** | `src/window/navigation.rs` (`WheelGlide`, `WheelGlider`) | both galleries share one glide; run `wheel_glide_tests` |
| Gallery grid / tiles / zoom | `src/grid.rs` (size defaults, `ZOOM_LEVELS` at top), `src/grid/view.rs` (`Gallery`), `src/grid/tile.rs` | grid files; virtualization in `grid/virtualization.rs`; layouts in `window/layout.rs` |
| Selection / keyboard nav | `src/grid/selection.rs` | + `window/shortcuts.rs` |

## How the files fit together

`src/grid.rs` is the module root: tile size defaults and the `ZOOM_LEVELS` ladder. It `include!`s `tile`, `focus_mode`, `photo_drag`, `grouping`, `sectioned_folder`, `photo_wall`, `virtualization`, `presentation`, `view`, `navigation` and `selection` (all one flat `grid` module) and declares the rest as `mod`.

## Files

| File | What it owns |
|---|---|
| `src/nav_transition_trace.rs` | PIC_NAV trace helper for navigation transitions. |
| `src/photo_object.rs` | `PhotoObject` (glib subclass; NOT Send/Sync) - the runtime photo row used by grid/lightbox. **With:** `db::Photo`; used by `grid`, `lightbox`, `collage` |
| `src/scroll_trace.rs` | Scroll tracing helpers. |
| `src/window/scroll_motion.rs` | **Gallery scroll motion**, pure: `ScrollMotion` decides whether a move starts a scrub, when a scrub samples its target, when scrolling has settled (`SettleTicket`) and what each pump frame does (`PumpFrame`). `ALL_PHOTOS` and `FOLDERS` hold each gallery's numbers side by side. Table tests inline. Owner rule `scroll-motion`. **With:** `window/build.rs` (the two galleries' value-changed handlers, pump ticks and settle timers) |
| `src/window/navigation.rs` | Navigation helpers: wheel glide, sidebar crossfade, destination planning, search focus. **With:** `sidebar`, `grid` |
| `src/window/date_browser.rs` | Year/month date browser strip. `back()` (Escape, Backspace, mouse Back) and `forward()` (mouse Forward; history filled by Back, cleared by any other navigation); mouse buttons reach it through `key_dispatch::mouse_command` (slots `date_browser_back_slot` / `date_browser_forward_slot` in `window/build.rs`). Display tests `browser_navigates_year_month_and_unknown_without_losing_indices`, `forward_history_ends_with_any_other_navigation`. **With:** `grid`, `db` |
| `src/window/photo_layout.rs` | Per-section layout persistence (view layouts saved by filter; includes Honeycomb). **With:** `sidebar::SidebarFilter` |
| `src/window/layout_settle.rs` | When the gallery follows a width change: not during a divider drag or hover overlay, once after a Properties slide in the sectioned Grid. **With:** `window/layout.rs` |
| `src/window/startup.rs` | `populate_startup_gallery` - progressive startup gallery fill. **With:** `grid` |
| `src/grid/view.rs` | `Gallery` struct - the main gallery widget (zoom anchors, layout transitions). |
| `src/grid/virtualization.rs` | Folder stream virtualization: chunked loading, row model, scroll extent, model-derived scrub targets (`queue_*_scroll_target_cached_tiles_async`). |
| `src/grid/presentation.rs` | **Gallery thumbnail presentation module.** Interface: `present_frame()` (per frame), `queue_visible_cached_tiles_async` / `apply_visible_cached_paintables` / `prefetch_cached_tiles` keyed by `GalleryScroller`, `thumbnail_prefetch_allowance`. Behind it: the visible-tiles seam (`visible_presentation_tiles`, one adapter per surface), folder placement helpers, decoded-thumbnail RAM cache `ThumbnailPaintableCache`, presentation targets, completion delivery. Pure, unit-tested: `prefetch_order`, `presentation_target_for_tile`, cache LRU. |
| `src/grid/sectioned_folder.rs` | `SectionedFolderView`: PIC's own virtualizer on a `gtk::Fixed` (not a GTK list widget). Used for Folder grouping in Grid layout and for every wall layout (Photo Wall, Masonry, Honeycomb). Re-places tiles on every scroll change (`refresh`), keeps a tile pool, records each tile's placed position (`SectionedFolderTile.position`), owns zoom reflow snapshots. |
| `src/grid/selection.rs` | Multi-selection, keyboard navigation across folders, selection positions, `visible_root()`. |
| `src/grid/tile.rs` | `SquareTile` photo tile widget (bind paths, `apply_presentation_paintable`, `presentation_settled`), scrub/zoom behaviors, Honeycomb mask application. |
| `src/grid/photo_drag.rs` | **Dragging photos out of the gallery**: `PhotoDrag` (the photo ids, PIC only), `install_photo_drag` on both gallery surfaces. A plain press on an already selected photo is held: a move drags the selection, a release is the click; every other press stays the selection box. Pointer test `photo_drag_tests.rs`. **With:** `sidebar/photo_drop.rs` |
| `src/grid/photo_wall.rs` | `PhotoLayout` enum (**Wall/Masonry/Honeycomb**) state, anchor restore, sidebar-transition freeze. |
| `src/grid/photo_wall_tests.rs` | `PhotoLayout` tests (incl. Honeycomb). |
| `src/grid/photo_wall_layout.rs` | Masonry/photo-wall/Honeycomb geometry (integer column widths, anchors). |
| `src/grid/honeycomb_raster.rs` | Honeycomb hex-mask rasterization workers + budgeted cache (4 workers, 64 MB cache / 96 MB pending). |
| `src/grid/honeycomb.rs` | Pointy-top hexagon math: fitted bounds, vertices, `HexEdge` (separator, roundness), `trace` (the one outline drawing: live mask, stored masks, hover and selection lines), point-in-hex. |
| `src/grid/honeycomb_surface.rs` | `PicHoneycombClip` widget: width-constrained clip around the native `GtkFixed` photo surface. |
| `src/grid/grouping.rs` | `GroupMode`/`GroupDate` - date grouping ranges + group headers. "Date added" is when PIC added the photo (`added_seconds`), never the file's date. |
| `src/grid/navigation.rs` | Scroll restore, row heights, realized-row tracking. |
| `src/grid/page_hold.rs` | **Page Up/Down**: `PageHold` decides when the gallery turns the page: once its photos are loaded, or after 150 ms. Every press turns one page; a held key asks again only after the turn. Pure, table test. `selection.rs` loads the page (`load_page_around`), keeps it in `page_ahead`, as a page can be larger than the RAM cache, and turns it (`turn_page_when_loaded`, at the key and every frame). Not for All Photos Grid. |
| `src/grid/heading.rs` | **Group heading**, pure: what stands above a folder or date. `FOLDER_DETAILS` / `DATE_DETAILS` list the details of its second line in order (count, days taken, parent folder); a new one is one `Detail`. `Space` is its height and the room around it, the only place for it: every row position follows. `folder_of` names a photo without a library folder (a saved collage) by its path. Table tests inline. |
| `src/grid/heading_widgets.rs` | `HeadingWidget`: bar, title, details, full path on hover. Look: `css/components/group_headings.css`, one size in every theme; themes colour `.section-heading` and `accent_bg_color`. |
| `src/grid/calm_drag.rs` | **Scrollbar drag**, pure: which page a frame shows (`CalmDrag::frame`), on which row it stops (`row_near`), and the pages per second (`PAGES_PER_SECOND`, Masonry apart). Table tests inline. |
| `src/grid/calm_drag_widgets.rs` | `CalmPage`, around each gallery scroller: draws the page kept during a scrollbar drag, under the live scrollbar. |
| `src/window/scroll_label.rs` | **Scroll label**: beside the scrollbar while it is dragged, what the photos are sorted by (`photo_sort::place_in`: the month, the rating) and the folder of the first photo on the page. Settings > Interface > Effects turns it off. Look: `.scroll-label` in `css/photo_wall.css`, the same in every theme; size by the gallery's width (`size_for`). |
| `src/grid/motion.rs` | **Gallery motion**: scrolling, scrubbing, zooming; `blanks_recycled_tiles`, `scrolling` (read by worker threads too). |
| `src/grid/blank_picture.rs` | **Blank picture**: the plain grey a recycled tile shows while the gallery moves, until its own thumbnail arrives. Never the previous photo (wrong photo under the new name), nor the placeholder (restyles every tile: a third of the frame rate). |
| `src/grid/zoom_settle.rs` | **Zoom settle**: `ZoomSettle::{grid, wall}`, `scale(old_px, elapsed)`, `finished`. Pure, table tests; the frame callbacks are in `view.rs` (All Photos) and `sectioned_folder.rs` (grouped Grid, walls). |
| `src/grid/surface_layout.rs` | **Surface layout**: `SurfaceLayout::{Grid, Wall}` answers `place`, `photo_at`, `visible`, `vertical_neighbor`, `page_target`; `GridLayout::stack` places Grid's sections. Pure, table tests. Asked through `SectionedFolderView::with_layout`. |
| `src/grid/viewport_restore.rs` | **Viewport restore**: `Requests`/`Ticket` (newest wins), `Restore` (pure: user scroll, tries, hold, building; table tests), `run` (GTK side, per frame or timer), `retry` (the same tries for callers in `src/window/`: Open in Folder, collection navigation, date browser). Timed tries run below GTK's layout and drawing. Adapters: `SectionedFolderView::restore_when_ready`, `restore_grid_view_when_ready` (`navigation.rs`), `Gallery::restore_when_built`. |
| `src/grid/folder_stream.rs` | **Kept Folder stream**: `KeptFolderStream` and the one rule for keeping, updating or dropping it (`StreamEvent`: `Browsed`, `Reloaded`, `PhotosChanged`, `ChangeRefreshed`; tests). A change (`StreamEffect`, decided by `window/photo_change.rs`) updates it, takes photos out, or has the same photos put in order again (`reorder_folder_stream`, `window/library.rs`). Callers use `Gallery::folder_stream_event` (`grouping.rs`). All Photos prepares the stream before its first visit from its own photo objects: `prepare_folder_stream` (`window/library.rs`, then `grouping.rs`). |
| `src/grid/metadata_index.rs` | Grid-side metadata index view. |
| `src/grid/masonry_layout.rs` | Masonry layout math. |
| `src/grid/history_tests.rs` | History view tests. |
| `src/grid/focus_mode.rs` | **Focus mode**: in All Photos, every tile but the lit one is dimmed. |
| `src/window/scroll_motion_widgets.rs` | GTK adapter of **gallery scroll motion**: thumbnail queues, refreshes and timers for both scrollers; reports moves and settles to `grid/motion.rs`. |

## What a change here can break

| Change | At risk | Check first |
|---|---|---|
| Honeycomb / `grid/honeycomb_raster.rs` | Tile caches, mask edges, thumbnail quality, scroll frame times, memory, Photo Wall anchoring | `grid/photo_wall_tests.rs`, `grid/history_tests.rs`; real-gallery scroll check |
| Grid virtualization / `grid/virtualization.rs` | Selection, folder stream, viewport anchoring, grouped view | `grid` tests, history/sectioned-folder tests, interactive scroll/zoom verification |

## Gallery thumbnail & scroll pipeline


Verified 2026-11-22. This area has been tuned against live-app measurements; read it before changing gallery scrolling or thumbnail loading.

**Three gallery surfaces**, chosen by `Gallery::using_virtual_photo_surface()` / `visible_root()`:

| Surface | Widget | Used for |
|---|---|---|
| `gallery.root` | `gtk::GridView` + `SignalListItemFactory` (`grid/view.rs`) | Grid layout without grouping (All Photos, Favourites, Albums, Search) |
| `gallery.folder_sectioned_root` | `SectionedFolderView` on a `gtk::Fixed` (`grid/sectioned_folder.rs`) | Every grouping (Folder, dates, History, Similar) in Grid layout, and all wall layouts (Photo Wall, Masonry, Honeycomb) |

**Thumbnail flow** (cached thumbnails are PIC's own JPEG files, 320 px or 640 px with High quality):
1. A tile binds, or a per-frame pump finds a visible tile without a sharp enough thumbnail, and builds a `DisplayRequest` via `photo_presentation_request` (`grid/tile.rs`).
2. `thumbnail_display.rs` workers (4-8 threads) decode it. With a `target_short_edge`, JPEGs are decoded directly at a reduced libjpeg-turbo DCT scale (`open_display_image` -> `thumbnail::decode_jpeg_turbo_rgba_with_target`). Rotation and `edit::render::apply_recipe` run on that smaller image. A cache miss triggers generation in `thumbnail.rs` (`request_priority`).
3. Completions go into a mutex-protected `Vec`. The `gallery_scroll_stack` tick in `window/build.rs` calls `Gallery::present_frame()` every frame, which runs `sync_presentation_target` and then `drain_thumbnail_display_completions`. The drain creates `gdk::MemoryTexture`s on the GTK thread, inserts them into the RAM cache and applies them to tiles by presentation key.

**Quick previews:** a visible network JPEG without a thumbnail first shows the camera's own small picture (`thumbnail/quick_preview.rs`), delivered as a completion with `QUICK_PREVIEW_TARGET` (`Some(1)`). It therefore counts as too small at every zoom: the tile keeps asking, and the real thumbnail replaces it even at the same size. More generation workers do not help on a network drive: 4, 8 and 12 readers all gave about 30 MB/s (2026-12-27).

**Stand-ins of edited RAWs** count as fresh in the RAM cache, or every frame would ask for the develop again. `Gallery::forget_stand_ins` drops them by photo path, shown or not, when the develop is stored or dropped from its queue. They get no stored Honeycomb mask.

**Retries:** a missing thumbnail is not asked for again for 1 s, except when its photo is new in the viewport (`replace_visible_requests`): tiles ask at bind, before the viewport is known, and are refused.

**Presentation targets (zoom-dependent decode size):** `presentation_target_for_tile(tile_width, scale)` = tile width x scale x 1.5, rounded up to the 128/192/256/384 px short-edge buckets; `None` (full size) above that. It is a thread-local updated per frame by `sync_presentation_target`. Cache entries remember the target they were decoded for:
- `folder_thumbnail_cache_get` treats a smaller-than-current entry as a miss;
- `folder_thumbnail_cache_get_with_backstop` returns it as a stand-in, used by the bind paths so a zoom-in never blanks a tile;
- `apply_presentation_paintable` only replaces a shown thumbnail with a *larger* one;
- `SquareTile::presentation_settled()` (loaded *and* sharp enough) is what the pumps filter on.

**Per-frame pumps** (tick callbacks in `window/scroll_motion_widgets.rs`; what each frame does is decided by `ScrollMotion::frame` in `window/scroll_motion.rs`, 12 frames after each move):
- `queue_visible_cached_tiles_async(GalleryScroller::Photos | Folder, budget)`;
- during a direct scrollbar scrub: `apply_visible_cached_paintables(scroller)` plus model-derived targets (`queue_*_scroll_target_cached_tiles_async`);
- `prefetch_cached_tiles(scroller, …)` every third frame.

All of these sit in `grid/presentation.rs`. Each gallery surface answers one question through `visible_presentation_tiles` (the seam): its visible band, and where each tile is placed.

**Load before drawing** (`load_before_drawing`, from `present_frame`): when the gallery moved since the last frame, the thumbnails of that exact position are asked for and the frame waits for them, at most 30 ms (`thumbnail_display::wait_for_viewport`). Half a page or more in one frame is a fast move (`moved_since_last_frame`): until the gallery stands still, thumbnails are decoded at the size they are drawn (`FAST_DRAG_HEADROOM`), then sharper. Do not show blurred copies instead: tried on 2026-12-30, the owner rejected it.

**A scrollbar drag shows whole pages** (`calm_drag.rs`, owner 2026-12-30), one rule at any speed: always a real row at the top, at most 30 pages a second (Masonry 20: only its left column lines up, so it shakes more; 12 felt slow to the owner), the true start and end, and no move when it is let go. Drawn in every frame, each page stopped at another height and the gallery flickered.
- `keep_rows_in_place` puts the scrollbar's value on a row (`change-value`, only while the thumb is held: the wheel over the scrollbar comes there too), so the thumb moves a row at a time.
- The scroll label gets new words only with a new page (`Gallery::dragged_page`, `first_photo_of_page`): no thumbnail, no database, no slower drag (1City).
- Between two pages `CalmPage` draws the last one again; the gallery below has moved on and its photos are not loaded.
- Tried and dropped, all code removed: 8 pages a second with a crossfade ("ugly"), pages gliding by, start and stop speeds (medium drags still flickered), a slide to the exact place on release. Test with about 0.4 rows a frame, not only very fast.

**A fast drag** (`motion::fast_drag`: a fast move with the scrollbar held, until the settle) must have a page of new photos ready in every frame, so decoding and rebuilding tiles run side by side and nothing else gets a worker:
- `load_before_rebuild` asks for the new position in a `value-changed` handler connected **before** the scroller gets its child, so before the child rebuilds its tiles. Keep that order in `window/build.rs`.
- `thumbnail_display::submit` refuses everything else: the gallery rebuilds two to three times as many tiles as it shows. Not for Page Up/Down: those extra tiles are the next page, and refusing them left 15-34 % of the tiles empty.
- Up to four more decode workers help (`fast_drag_worker_count`); the GTK thread is waiting then. They sleep at any other time.
- No Honeycomb masks are prepared; the settle asks for them.

**Scrub and settle** are decided by `window/scroll_motion.rs` (`ScrollMotion::moved` / `settle`); the numbers per gallery are `ALL_PHOTOS` (scrub at 1.75 pages and 900 px, sample every 40 ms on moves, settle 90 ms after every move) and `FOLDERS` (scrub at 1.60 pages, sample every 50 ms in the pump, settle 110 ms after every move). The adapter in `window/scroll_motion_widgets.rs` does the queueing, refreshes and timers, and reports moves and settles to `grid/motion.rs`, which tiles and background workers ask whether the gallery is moving.

After a Folder scroll settles, a 16 ms timer prefetches ahead, capped by `Gallery::thumbnail_prefetch_allowance()` (half of what the RAM cache can hold).

**Wheel scrolling** (`window/navigation.rs`):
- `install_smooth_gallery_scroll` (All Photos GridView, Albums home) and `install_folder_smooth_gallery_scroll` (Folder surface) both drive one `WheelGlider`: each wheel click (`GALLERY_WHEEL_STEP_PX`, 160 px) retargets a `WheelGlide`, a cubic Hermite curve from the current position and speed to the destination at rest over 180-360 ms. Whole-pixel writes, relative to where the view is; a pointer press or a jump of more than half a page stops it. `PIC_WHEEL_GLIDE_TRACE=1` logs clicks and frames.
- Touchpad (`ScrollUnit::Surface`) stays native GTK kinetic scrolling in both.

**Invariants learned the hard way:**
- **Allocation lags placement by a frame.** `SectionedFolderView::refresh` re-places tiles in the scroll handler, but `compute_bounds` *and* `gtk::Fixed::child_position` only update in GTK's next layout phase, after the pumps ran. For the sectioned surface, judge visibility with the recorded placement (`folder_tile_span`), never allocation, and do not skip just-placed tiles that still report height 0. Breaking this blanks tiles during fast scrollbar drags.
- **`thumbnail_display::replace_visible_requests` discards every queued visible job** and keeps only the list it is given. Passing a too-small "visible" list cancels the requests bind paths just made.
- **A finished thumbnail is not in the RAM cache until the next frame drains it.** In between it is no longer pending either, so `submit` and `replace_visible_requests` also check `waits_for_delivery`. Without it a fast scroll loaded about 40 % of the new photos twice (2026-12-30). A Honeycomb tile needs the decoded pixels too, for its mask: they stay beside the texture in the RAM cache (`pixels_of`, shared, no extra memory). Asking the display worker for them again leaves the tile on the slow live mask for longer: 70 against 85 fps.
- **Prefetch must fit the RAM cache.** If the prefetch band exceeds the cache (at High quality the 64 MB cap holds only ~58 full 640 px thumbnails), each pass evicts the previous one and the loop never ends, starving visible tiles. `queue_prefetch_photos` enforces it for every caller, also per scroll frame. Tiles outnumber that budget (All Photos Grid keeps hundreds bound), so the cache also knows, by weak reference, the thumbnails a tile still holds (`held`): they are reused instead of loaded again, and load-ahead skips them. For the same reason a visible pump must skip tiles that already show their picture: it may have left the RAM cache.
- **The High-quality upgrade check must use the cache file's own dimensions** (`DisplayImage::cached_width/height`), never the reduced decode. Otherwise every zoomed-out tile rebuilds its thumbnail from the original, in a loop.
- **Tiles keep following the pointer while scrolling.** Making them ignore it (`set_tiles_follow_pointer`, removed) cut hover redraws, but clicks landed on the scroller instead of the photo until scrolling had been still for ~100 ms, so opening a photo took several clicks. The walls' highlight (`.pointed`, `SquareTile::sync_pointed`) waits for the settle instead, and the tile stays clickable; a scrollbar drag or page turn ends it at once (`drop_highlights`), or its fade keeps the blue outline of a photo no longer chosen on screen; do not go back to `:hover` in `photo_wall.css`. One rule draws the marks round the pointed and the chosen photo in Grid, Photo Wall, Masonry and on album covers, for all themes: `photo_wall.css` (Honeycomb: `stroke_hexagon`, same colours). The pointed one fades in and out, only at rest (`.hover-fades`), and its photo rises: `SquareTile::raise` draws it larger and, in the walls, above its neighbours; the tile's own place and size never change. Album cards rise in CSS, the photostrip in `Track::snapshot`. Settings > Interface > Mouse over photos turns the rise, the shadow and the outline off, each apart: `src/photo_hover.rs` (`saved`, `save`, `apply`; one stylesheet above every theme). One time and curve for all of it, everywhere: `RISE_MS`, `SINK_MS`, `EASING` there; the stylesheet repeats them (a test compares).
- **A tile that leaves the view is moved, not taken out** (`SectionedFolderView::refresh`, `leaving`). Taking a widget out and putting it back makes GTK style it from scratch: two fifths of the work of a fast drag in the walls (2026-12-30). A tile in use (`SquareTile::in_use`: focused, pressed, under the pointer) is still taken out, so that state never goes along to another photo.
- **Every hexagon of one size shares one mask picture** (`shared_hex_mask`). GTK draws a cairo path again for each tile in each frame.
- **Read photo fields directly while binding** (`PhotoObject::marks`, `with_path`, `thumbnail_request`), not with the generated getters: they look the property up by name and copy the text.
- **A tile carries only the parts its photo needs.** GTK restyles every part of each tile a scroll recycles. Build marks when first needed (`ensure_selection_badge`, `ensure_offline_badge`, `ensure_status_bar`), in Grid too, and never set a tooltip while binding: GTK then looks up what is under the pointer. Together they cost All Photos Grid a quarter of its frame rate (2026-12-30).
- **Wheel easing must end at rest on time.** A spring's asymptotic tail, shown in whole pixels, crawls 1, 0, 1, 0, 0, 1 px and steps again after the view looks still; an ease-out restarting at full speed on each click moves in a sawtooth. Frame traces show neither reliably, so check the curve itself (`wheel_glide_tests`).
- Visibility tests: `sectioned_folder_visibility_uses_scroll_viewport_not_content_height` (ignored; run under xvfb) covers both the viewport band and the fast-drag case.

