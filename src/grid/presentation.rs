// Gallery thumbnail presentation module: getting the right thumbnail, at the
// right size, onto every visible gallery tile.
//
// Interface (what the rest of the app uses):
// - `Gallery::present_frame()` once per frame (gallery tick): keeps the decode
//   size in step with zoom, then delivers finished thumbnails.
// - `queue_visible_cached_tiles_async`, `apply_visible_cached_paintables` and
//   `prefetch_cached_tiles`, keyed by `GalleryScroller`, from the scroll pumps.
// - `thumbnail_prefetch_allowance()` for the settle prefetch budget.
//
// Behind it: the visible-tiles seam (`visible_presentation_tiles`, one adapter
// per surface), the decoded-thumbnail RAM cache, presentation targets, and
// delivery. Invariants are listed in AUDIT-INDEX.md, "Gallery thumbnail &
// scroll pipeline" (placement vs allocation, visible-queue replacement,
// prefetch must fit the cache).

/// The longest a frame waits for the thumbnails it is about to show, and how
/// many it asks for.
const LOAD_BEFORE_DRAWING: std::time::Duration = std::time::Duration::from_millis(30);
const LOADED_BEFORE_DRAWING: usize = 192;

/// The gallery scroller a per-frame thumbnail pump belongs to.
///
/// All Photos (`grid_scroll`, the `GtkGridView`) and Folder (`folder_scroll`,
/// the sectioned view or the legacy list) each run their own pump. A pump only
/// acts while its own surface is the one on screen.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GalleryScroller {
    Photos,
    Folder,
}

impl GalleryScroller {
    /// How many visible-screens of photos prefetch reaches (ahead, behind).
    /// Folder reaches further: its sections make jumps between screens larger.
    fn prefetch_reach(self) -> (usize, usize) {
        match self {
            GalleryScroller::Photos => (5, 1),
            GalleryScroller::Folder => (6, 2),
        }
    }
}

/// Photo indexes to prefetch around the visible span `(first, last)`, in
/// priority order: `reach.0` screens ahead in the scroll `direction` (nearest
/// first), then `reach.1` screens behind. A "screen" is the visible count, at
/// least one row of `columns`. Indexes stay within `photo_count`.
fn prefetch_order(
    (first, last): (usize, usize),
    photo_count: usize,
    columns: usize,
    (ahead_screens, behind_screens): (usize, usize),
    direction: f64,
) -> Vec<usize> {
    if photo_count == 0 {
        return Vec::new();
    }
    let visible = last.saturating_sub(first).saturating_add(1).max(columns);
    let ahead = visible.saturating_mul(ahead_screens);
    let behind = visible.saturating_mul(behind_screens);
    let mut order = Vec::with_capacity((ahead + behind).min(photo_count));
    if direction < 0.0 {
        order.extend((first.saturating_sub(ahead)..first).rev());
        order.extend((last + 1)..(last + 1 + behind).min(photo_count));
    } else {
        order.extend((last + 1)..(last + 1 + ahead).min(photo_count));
        order.extend((first.saturating_sub(behind)..first).rev());
    }
    order
}

/// A tile on the active surface with its vertical span in surface coordinates.
struct VisibleTile {
    tile: SquareTile,
    top: f32,
    bottom: f32,
}

/// Snapshot of the active surface: its visible band and every tile that has a
/// usable vertical extent. Tiles outside the band are included; callers decide
/// whether they need the band or the overscan around it.
struct VisibleTiles {
    band: (f32, f32),
    tiles: Vec<VisibleTile>,
}

impl VisibleTiles {
    fn band_center(&self) -> f32 {
        (self.band.0 + self.band.1) * 0.5
    }

    fn on_screen(&self) -> impl Iterator<Item = &VisibleTile> {
        let (top, bottom) = self.band;
        self.tiles
            .iter()
            .filter(move |tile| tile.bottom >= top && tile.top <= bottom)
    }
}

impl Gallery {
    /// The surface root a scroller's tiles live in, if that scroller's surface
    /// is the one currently showing tiles in Grid layout.
    fn presentation_root(&self, scroller: GalleryScroller) -> Option<gtk::Widget> {
        if self.layout() != PhotoLayout::Grid {
            return None;
        }
        // Folder and History sections own the Folder scroller.
        let folder_mode = self.sectioned_grid();
        match scroller {
            GalleryScroller::Photos => {
                (!folder_mode && self.root.height() > 0)
                    .then(|| self.root.clone().upcast())
            }
            GalleryScroller::Folder => {
                folder_mode.then(|| self.folder_sectioned_root.clone().upcast())
            }
        }
    }

    /// Visible band and placed tiles of a scroller's surface (Grid layout).
    ///
    /// - All Photos: the `GtkGridView` is its own viewport; allocations are
    ///   reliable there, so mapped tiles are measured with `compute_bounds`.
    /// - Folder: the sectioned view's `gtk::Fixed` is as tall as the folder,
    ///   so the band comes from the scroll adjustment, and tiles are measured
    ///   where the view *placed* them (`folder_tile_span`), never by their
    ///   allocation, which lags one frame behind a fast scroll.
    fn visible_presentation_tiles(&self, scroller: GalleryScroller) -> Option<VisibleTiles> {
        let root = self.presentation_root(scroller)?;
        let band = match scroller {
            GalleryScroller::Photos => (0.0, root.height() as f32),
            GalleryScroller::Folder => self.folder_viewport_band(&root)?,
        };
        let mut widgets = Vec::new();
        collect_tiles(&root, &mut widgets);
        let tiles = widgets
            .into_iter()
            .filter_map(|tile| {
                let (top, bottom) = match scroller {
                    GalleryScroller::Photos => {
                        if !tile.is_mapped() || tile.height() <= 0 {
                            return None;
                        }
                        let bounds = tile.compute_bounds(&root)?;
                        (bounds.y(), bounds.y() + bounds.height())
                    }
                    GalleryScroller::Folder => {
                        if !self.folder_tile_has_extent(&root, &tile) {
                            return None;
                        }
                        self.folder_tile_span(&root, &tile)?
                    }
                };
                Some(VisibleTile { tile, top, bottom })
            })
            .collect();
        Some(VisibleTiles { band, tiles })
    }

    /// Request thumbnails for the visible tiles of `scroller`'s surface that
    /// do not yet show one sharp enough, nearest the middle of the screen
    /// first; tiles whose thumbnail is already in RAM get it immediately.
    ///
    /// The requests *replace* the queued visible work (see
    /// `thumbnail_display::replace_visible_requests`), so the snapshot must
    /// describe the current viewport. Wall layouts use their layout model.
    pub fn queue_visible_cached_tiles_async(
        &self,
        scroller: GalleryScroller,
        budget: usize,
    ) -> usize {
        if scroller == GalleryScroller::Folder && self.layout() != PhotoLayout::Grid {
            if let Some(scroll) = self.sectioned_folder.scroll.borrow().as_ref() {
                let a = scroll.vadjustment();
                return self.wall_target_requests(a.value(), a.page_size(), budget);
            }
            return 0;
        }
        if budget == 0 {
            return 0;
        }
        let Some(visible) = self.visible_presentation_tiles(scroller) else {
            return 0;
        };
        let center = visible.band_center();
        let mut candidates: Vec<(f32, &SquareTile)> = visible
            .on_screen()
            .filter(|entry| {
                let photo = entry.tile.imp().photo.borrow();
                photo.as_ref().is_some_and(|photo| {
                    visible_thumbnail_candidate(
                        entry.tile.presentation_settled(),
                        photo.thumbnail_available(),
                        photo.corrupt(),
                    )
                })
            })
            .map(|entry| (((entry.top + entry.bottom) * 0.5 - center).abs(), &entry.tile))
            .collect();
        candidates.sort_by(|left, right| left.0.total_cmp(&right.0));

        let mut requests = Vec::new();
        for (_, tile) in candidates.into_iter().take(budget) {
            let Some(photo) = tile.imp().photo.borrow().as_ref().cloned() else {
                continue;
            };
            let Some(mut request) = photo_presentation_request(&photo, true) else {
                continue;
            };
            request.display_width = self.tile_width.get();
            if let Some(paintable) = folder_thumbnail_cache_get(&request.key) {
                tile.apply_presentation_paintable(&request.key, &paintable);
            } else {
                requests.push(request);
            }
        }
        crate::thumbnail_display::replace_visible_requests(requests)
    }

    /// Paint thumbnails already in RAM onto visible tiles of `scroller`'s
    /// surface without touching the decode queue.
    ///
    /// Used every frame during a direct scrollbar scrub: tiles bind once,
    /// usually before their decode completes, and the completion drain misses
    /// tiles recycled again mid-scrub. Re-checking against the RAM cache heals
    /// exactly those tiles.
    pub fn apply_visible_cached_paintables(&self, scroller: GalleryScroller) -> usize {
        if scroller == GalleryScroller::Folder && self.layout() != PhotoLayout::Grid {
            return self.wall_apply_cached();
        }
        let Some(visible) = self.visible_presentation_tiles(scroller) else {
            return 0;
        };
        let mut applied = 0usize;
        for entry in visible.on_screen() {
            if entry.tile.presentation_settled() {
                continue;
            }
            let Some(photo) = entry.tile.imp().photo.borrow().as_ref().cloned() else {
                continue;
            };
            let Some(key) = photo_presentation_key(&photo) else {
                continue;
            };
            if let Some(paintable) = folder_thumbnail_cache_get(&key) {
                if entry.tile.apply_presentation_paintable(&key, &paintable) {
                    applied += 1;
                }
            }
        }
        applied
    }

    /// First and last photo index among the tiles on screen.
    fn visible_photo_index_span(&self, scroller: GalleryScroller) -> Option<(usize, usize)> {
        let visible = self.visible_presentation_tiles(scroller)?;
        let mut span: Option<(usize, usize)> = None;
        for entry in visible.on_screen() {
            let Some(index) = entry.tile.imp().photo_index.get() else {
                continue;
            };
            span = Some(span.map_or((index, index), |(first, last)| {
                (first.min(index), last.max(index))
            }));
        }
        span
    }

    /// Warm decoded thumbnails around the viewport from the photo model, not
    /// just from realized tiles, so a fast scroll finds them already in RAM.
    /// Tiles ahead in the scroll `direction` come first. Wall layouts use
    /// their layout model.
    pub fn prefetch_cached_tiles(
        &self,
        scroller: GalleryScroller,
        budget: usize,
        direction: f64,
    ) -> usize {
        if scroller == GalleryScroller::Folder && self.layout() != PhotoLayout::Grid {
            return self.wall_prefetch(budget, direction);
        }
        if budget == 0 {
            return 0;
        }
        let Some(visible_span) = self.visible_photo_index_span(scroller) else {
            return 0;
        };
        let photos = self.current_photos.borrow();
        let order = prefetch_order(
            visible_span,
            photos.len(),
            self.current_columns.get() as usize,
            scroller.prefetch_reach(),
            direction,
        );
        queue_prefetch_photos(order.into_iter().filter_map(|index| photos.get(index)), budget)
    }

    /// Vertical span of a folder tile in `root` coordinates.
    ///
    /// For the sectioned folder view this is where the view *placed* the
    /// tile, as recorded when it moved it. That is current as soon as the
    /// scroll handler runs. GTK only updates allocations (and with them
    /// `compute_bounds` and even `gtk::Fixed::child_position`) in the next
    /// layout phase, after the thumbnail pumps ran, so during a fast
    /// scrollbar drag those describe the previous frame's viewport.
    fn folder_tile_span(&self, root: &gtk::Widget, tile: &SquareTile) -> Option<(f32, f32)> {
        if root == self.folder_sectioned_root.upcast_ref::<gtk::Widget>() {
            let index = tile.imp().photo_index.get()?;
            let placed = self
                .sectioned_folder
                .live_tiles
                .borrow()
                .get(&(index as u32))
                .filter(|entry| &entry.tile == tile)
                .and_then(|entry| entry.position.get());
            if let Some((_, y)) = placed {
                let top = y + f64::from(FOLDER_ITEM_MARGIN);
                let bottom = top + f64::from(self.tile_height.get().max(1));
                return Some((top as f32, bottom as f32));
            }
        }
        if tile.height() <= 0 {
            return None;
        }
        let bounds = tile.compute_bounds(root)?;
        Some((bounds.y(), bounds.y() + bounds.height()))
    }

    /// Whether a folder tile has a usable vertical extent. A tile the
    /// sectioned view just placed has no allocation until GTK's next layout
    /// phase, but its placed position and the tile height are already known.
    /// Skipping it would drop exactly the tiles a fast drag reveals.
    fn folder_tile_has_extent(&self, root: &gtk::Widget, tile: &SquareTile) -> bool {
        tile.height() > 0 || root == self.folder_sectioned_root.upcast_ref::<gtk::Widget>()
    }

    fn folder_viewport_band(&self, root: &gtk::Widget) -> Option<(f32, f32)> {
        if root.height() <= 0 {
            return None;
        }
        if root == self.folder_sectioned_root.upcast_ref::<gtk::Widget>() {
            let scroll = self.sectioned_folder.scroll.borrow();
            let adjustment = scroll.as_ref()?.vadjustment();
            let top = adjustment.value() as f32;
            let page = adjustment.page_size() as f32;
            if page <= 0.0 {
                return None;
            }
            return Some((top, top + page));
        }
        Some((0.0, root.height() as f32))
    }
}

// ---- Decoded-thumbnail RAM cache and presentation targets ----

/// RAM cache of decoded thumbnails for the visible viewport.
///
/// The scroll pump asks for every visible tile on every frame, so the lookup
/// has to be cheap. Recency is tracked with a stamp per entry instead of
/// moving keys inside `order`: a hit pushes a new `(stamp, key)` record and
/// leaves the old one behind as stale. Eviction skips stale records, and the
/// queue is compacted once stale records dominate, so every operation stays
/// O(1) amortised instead of scanning up to `FOLDER_THUMBNAIL_CACHE_CAPACITY`
/// keys per lookup.
struct ThumbnailPaintableCache {
    /// Recency records, least recently used first. A record is live only
    /// while its stamp matches the entry's current stamp.
    order: VecDeque<(u64, String)>,
    /// Paintable, byte size, the stamp of its most recent use, and the
    /// presentation target it was decoded for (`None` = full size).
    entries: HashMap<String, (gtk::gdk::Paintable, usize, u64, Option<u32>)>,
    /// The entries that are a RAW edit's stand-in, with their photo's path.
    /// They count as fresh, or every frame would ask for the develop again,
    /// so `forget_stand_ins` must drop them.
    stand_ins: HashMap<String, String>,
    /// The decoded pixels behind an entry's texture, which shares them, so
    /// they take no extra memory. For the Honeycomb masks; none for a stand-in.
    pixels: HashMap<String, glib::Bytes>,
    /// Thumbnails that left the budget, with their target, for as long as a
    /// tile still holds them. Tiles outnumber the budget in a large window, so
    /// without this a photo on screen is loaded again to be shown or warmed.
    held: HashMap<String, (glib::WeakRef<gtk::gdk::Paintable>, Option<u32>)>,
    bytes: usize,
    next_stamp: u64,
}

impl ThumbnailPaintableCache {
    fn new() -> Self {
        Self {
            order: VecDeque::new(),
            entries: HashMap::new(),
            stand_ins: HashMap::new(),
            pixels: HashMap::new(),
            held: HashMap::new(),
            bytes: 0,
            next_stamp: 0,
        }
    }

    fn take_stamp(&mut self) -> u64 {
        let stamp = self.next_stamp;
        self.next_stamp = self.next_stamp.wrapping_add(1);
        stamp
    }

    /// Look up `path`, treating an entry decoded for a smaller presentation
    /// target than `required` as a miss. The entry is kept: it is still the
    /// best stand-in until the sharper version arrives and replaces it (see
    /// `get_backstop`).
    fn get(&mut self, path: &str, required: Option<u32>) -> Option<gtk::gdk::Paintable> {
        self.take_back_held(path);
        let (_, _, _, decoded_for) = self.entries.get(path)?;
        if !presentation_target_satisfies(*decoded_for, required) {
            return None;
        }
        self.get_backstop(path).map(|(paintable, _)| paintable)
    }

    /// Look up `path` whatever size it was decoded for, returning the
    /// paintable and the presentation target it was decoded for.
    fn get_backstop(&mut self, path: &str) -> Option<(gtk::gdk::Paintable, Option<u32>)> {
        self.take_back_held(path);
        let newest = self.next_stamp.wrapping_sub(1);
        let current = self.entries.get(path)?.2;
        if current != newest {
            let stamp = self.take_stamp();
            if let Some(entry) = self.entries.get_mut(path) {
                entry.2 = stamp;
            }
            self.order.push_back((stamp, path.to_owned()));
            self.compact_order();
        }
        self.entries
            .get(path)
            .map(|(paintable, _, _, decoded_for)| (paintable.clone(), *decoded_for))
    }

    /// Whether `path` left the budget but a tile still holds it.
    fn is_held(&self, path: &str, required: Option<u32>) -> bool {
        self.held.get(path).is_some_and(|(paintable, decoded_for)| {
            presentation_target_satisfies(*decoded_for, required) && paintable.upgrade().is_some()
        })
    }

    fn take_back_held(&mut self, path: &str) {
        if self.entries.contains_key(path) {
            return;
        }
        if let Some((paintable, decoded_for)) = self.held.remove(path) {
            if let Some(paintable) = paintable.upgrade() {
                self.insert(path.to_owned(), paintable, decoded_for);
            }
        }
    }

    /// Presentation target `paintable` was decoded for, if it is the entry
    /// cached under `path`. Does not touch recency.
    fn target_of(&self, path: &str, paintable: &gtk::gdk::Paintable) -> Option<Option<u32>> {
        self.entries
            .get(path)
            .filter(|(cached, ..)| cached == paintable)
            .map(|(_, _, _, decoded_for)| *decoded_for)
    }

    fn insert(&mut self, path: String, paintable: gtk::gdk::Paintable, target: Option<u32>) {
        let bytes = paintable.intrinsic_width().max(0) as usize
            * paintable.intrinsic_height().max(0) as usize
            * 4;
        let stamp = self.take_stamp();
        self.stand_ins.remove(&path);
        self.pixels.remove(&path);
        self.held.remove(&path);
        if let Some((_, previous, ..)) = self
            .entries
            .insert(path.clone(), (paintable, bytes, stamp, target))
        {
            self.bytes = self.bytes.saturating_sub(previous);
        }
        self.order.push_back((stamp, path));
        self.bytes = self.bytes.saturating_add(bytes);
        self.evict_to_budget();
        self.compact_order();
    }

    fn remove(&mut self, path: &str) {
        self.stand_ins.remove(path);
        self.pixels.remove(path);
        self.held.remove(path);
        // The recency record becomes stale and is skipped or compacted later.
        if let Some((_, bytes, ..)) = self.entries.remove(path) {
            self.bytes = self.bytes.saturating_sub(bytes);
        }
    }

    fn keep_pixels(&mut self, key: &str, pixels: glib::Bytes) {
        if self.entries.contains_key(key) {
            self.pixels.insert(key.to_owned(), pixels);
        }
    }

    /// The pixels of `paintable`, if it is the entry cached under `key`.
    fn pixels_of(&self, key: &str, paintable: &gtk::gdk::Paintable) -> Option<glib::Bytes> {
        self.target_of(key, paintable)?;
        self.pixels.get(key).cloned()
    }

    fn mark_stand_in(&mut self, key: &str, source_path: String) {
        if self.entries.contains_key(key) {
            self.stand_ins.insert(key.to_owned(), source_path);
        }
    }

    /// Drop the stand-ins of these photos, whether or not a tile shows them.
    fn forget_stand_ins(&mut self, source_paths: &HashSet<String>) {
        let keys: Vec<String> = self
            .stand_ins
            .iter()
            .filter(|(_, path)| source_paths.contains(*path))
            .map(|(key, _)| key.clone())
            .collect();
        for key in keys {
            self.remove(&key);
        }
    }

    fn clear(&mut self) {
        self.order.clear();
        self.stand_ins.clear();
        self.pixels.clear();
        self.held.clear();
        self.entries.clear();
        self.bytes = 0;
    }

    fn len(&self) -> usize {
        self.entries.len()
    }

    fn is_live(&self, stamp: u64, path: &str) -> bool {
        self.entries
            .get(path)
            .is_some_and(|(_, _, current, _)| *current == stamp)
    }

    /// Drop stale recency records once they outnumber live ones, keeping the
    /// queue bounded at roughly twice the entry count.
    fn compact_order(&mut self) {
        if self.order.len() <= self.entries.len() * 2 + 64 {
            return;
        }
        let order = std::mem::take(&mut self.order);
        self.order = order
            .into_iter()
            .filter(|(stamp, path)| self.is_live(*stamp, path))
            .collect();
    }

    /// Roughly how many entries fit before eviction starts, judged from the
    /// average size of what is cached now (a full thumbnail when empty).
    fn entry_capacity(&self) -> usize {
        if !crate::thumbnail::high_quality_thumbnails_enabled() {
            return FOLDER_THUMBNAIL_CACHE_CAPACITY;
        }
        let average = if self.entries.is_empty() {
            let edge = crate::thumbnail::thumbnail_size() as usize;
            edge * (edge * 2 / 3) * 4
        } else {
            (self.bytes / self.entries.len()).max(1)
        };
        (folder_thumbnail_cache_quality_bytes() / average).min(FOLDER_THUMBNAIL_CACHE_CAPACITY)
    }

    fn evict_to_budget(&mut self) {
        loop {
            let over_quality_budget = crate::thumbnail::high_quality_thumbnails_enabled()
                && self.bytes > folder_thumbnail_cache_quality_bytes();
            if self.len() <= FOLDER_THUMBNAIL_CACHE_CAPACITY && !over_quality_budget {
                break;
            }
            let Some((stamp, oldest)) = self.order.pop_front() else {
                break;
            };
            if !self.is_live(stamp, &oldest) {
                continue;
            }
            let stand_in = self.stand_ins.remove(&oldest).is_some();
            self.pixels.remove(&oldest);
            if let Some((paintable, bytes, _, target)) = self.entries.remove(&oldest) {
                self.bytes = self.bytes.saturating_sub(bytes);
                if !stand_in {
                    if self.held.len() >= FOLDER_THUMBNAIL_CACHE_CAPACITY * 2 {
                        self.held.retain(|_, (paintable, _)| paintable.upgrade().is_some());
                    }
                    self.held.insert(oldest, (paintable.downgrade(), target));
                }
            }
        }
    }
}

/// Byte budget of the decoded-thumbnail RAM cache with High quality on.
const FOLDER_THUMBNAIL_CACHE_QUALITY_BYTES: usize = 64 * 1024 * 1024;

/// Whether thumbnails are larger than High quality makes them.
fn extra_quality() -> bool {
    crate::thumbnail::thumbnail_size() > crate::thumbnail::ThumbnailQuality::High.edge()
}

/// Extra quality gets twice the budget: one full thumbnail is 2.7 MB.
fn folder_thumbnail_cache_quality_bytes() -> usize {
    FOLDER_THUMBNAIL_CACHE_QUALITY_BYTES * if extra_quality() { 2 } else { 1 }
}

fn folder_thumbnail_cache_entry_capacity() -> usize {
    FOLDER_THUMBNAIL_CACHE.with(|cache| cache.borrow().entry_capacity())
}

/// How many entries prefetch may fill; the rest is for the tiles on screen.
fn folder_thumbnail_cache_prefetch_share() -> usize {
    folder_thumbnail_cache_entry_capacity() / 2
}

fn folder_thumbnail_cache_get(path: &str) -> Option<gtk::gdk::Paintable> {
    let required = current_presentation_target();
    FOLDER_THUMBNAIL_CACHE.with(|cache| cache.borrow_mut().get(path, required))
}

/// Whether a tile holds the thumbnail of `path`, sharp enough, though it left
/// the RAM cache.
fn folder_thumbnail_held_by_a_tile(path: &str) -> bool {
    let required = current_presentation_target();
    FOLDER_THUMBNAIL_CACHE.with(|cache| cache.borrow().is_held(path, required))
}

/// Cached thumbnail for `path` even if it was decoded for a smaller zoom
/// level, with whether it is sharp enough for the current one. A stale one
/// is shown as a stand-in while the sharper version loads, never a blank tile.
fn folder_thumbnail_cache_get_with_backstop(path: &str) -> Option<(gtk::gdk::Paintable, bool)> {
    let required = current_presentation_target();
    FOLDER_THUMBNAIL_CACHE.with(|cache| {
        cache
            .borrow_mut()
            .get_backstop(path)
            .map(|(paintable, decoded_for)| {
                (paintable, presentation_target_satisfies(decoded_for, required))
            })
    })
}

fn folder_thumbnail_cache_target_of(path: &str, paintable: &gtk::gdk::Paintable) -> Option<u32> {
    FOLDER_THUMBNAIL_CACHE
        .with(|cache| cache.borrow().target_of(path, paintable))
        .flatten()
}

fn folder_thumbnail_cache_pixels_of(
    path: &str,
    paintable: &gtk::gdk::Paintable,
) -> Option<glib::Bytes> {
    FOLDER_THUMBNAIL_CACHE.with(|cache| cache.borrow().pixels_of(path, paintable))
}

#[cfg(test)]
fn folder_thumbnail_cache_insert(path: String, paintable: gtk::gdk::Paintable) {
    folder_thumbnail_cache_insert_for_target(path, paintable, None);
}

fn folder_thumbnail_cache_insert_for_target(
    path: String,
    paintable: gtk::gdk::Paintable,
    target: Option<u32>,
) {
    FOLDER_THUMBNAIL_CACHE.with(|cache| cache.borrow_mut().insert(path, paintable, target));
}

/// Short-edge sizes gallery thumbnails are decoded at when zoomed out.
///
/// Few fixed sizes keep the RAM cache reusable across nearby zoom levels.
/// Above the largest one the cached thumbnail is used at full size.
///
/// 150 is exactly what the smallest zoom needs, and 3/8 of a High quality
/// thumbnail. At 192 a wall's screen of tiles did not fit the RAM cache, and
/// uploading each new row made frames late.
const PRESENTATION_TARGET_BUCKETS: [u32; 5] = [128, 150, 192, 256, 384];

/// One more size for Extra quality, whose full thumbnails (683 px short edge)
/// would fill the RAM cache with a screen of mid-sized tiles.
const EXTRA_PRESENTATION_TARGET: u32 = 512;

/// Headroom over the tile width. Masonry and Photo Wall size items from the
/// tile width but justify rows and columns, so an item can be drawn somewhat
/// larger than the nominal tile; Cover-fit Grid tiles need exactly the width.
const PRESENTATION_TARGET_HEADROOM: f64 = 1.5;

/// During a fast scrollbar drag every frame shows a new page, which must load
/// in time: the short edge of a 3:2 photo as wide as its tile, so it is still
/// drawn pixel for pixel. The larger size follows when the drag ends.
const FAST_DRAG_HEADROOM: f64 = 2.0 / 3.0;

/// Whether the user drags the scrollbar. GTK marks it `dragging` meanwhile.
pub(crate) fn scrollbar_held(scroller: &gtk::ScrolledWindow) -> bool {
    let bar = scroller.vscrollbar();
    bar.has_css_class("dragging")
        || bar.first_child().is_some_and(|range| range.has_css_class("dragging"))
}

/// Short edge, in device pixels, gallery thumbnails need for tiles of
/// `tile_width` logical pixels at `scale_factor`, rounded up to a bucket.
fn presentation_target_for_tile(
    tile_width: i32,
    scale_factor: i32,
    headroom: f64,
) -> Option<u32> {
    if tile_width <= 0 {
        return None;
    }
    let needed = f64::from(tile_width) * f64::from(scale_factor.max(1)) * headroom;
    PRESENTATION_TARGET_BUCKETS
        .into_iter()
        .chain(extra_quality().then_some(EXTRA_PRESENTATION_TARGET))
        .find(|bucket| f64::from(*bucket) >= needed)
}

/// Whether a thumbnail decoded for `decoded_for` is sharp enough for
/// `required`. `None` means full size on either side.
fn presentation_target_satisfies(decoded_for: Option<u32>, required: Option<u32>) -> bool {
    match (decoded_for, required) {
        (None, _) => true,
        (Some(_), None) => false,
        (Some(have), Some(need)) => have >= need,
    }
}

fn current_presentation_target() -> Option<u32> {
    PRESENTATION_TARGET.with(Cell::get)
}

/// Publish a new presentation target. Returns true when it grew, meaning
/// thumbnails already on screen may now be too small.
fn set_presentation_target(target: Option<u32>) -> bool {
    let previous = PRESENTATION_TARGET.with(|cell| cell.replace(target));
    previous != target && !presentation_target_satisfies(previous, target)
}

pub(super) fn clear_folder_thumbnail_cache() {
    FOLDER_THUMBNAIL_CACHE.with(|cache| cache.borrow_mut().clear());
}

fn folder_thumbnail_cache_remove(key: &str) {
    FOLDER_THUMBNAIL_CACHE.with(|cache| cache.borrow_mut().remove(key));
}

impl Gallery {
    /// Keep no stand-in of these photos: each asks again when next shown. A
    /// tile showing one now keeps its picture.
    pub fn forget_stand_ins(&self, paths: &[std::path::PathBuf]) {
        if paths.is_empty() {
            return;
        }
        // A stand-in already loaded but not taken in yet would come after.
        self.drain_thumbnail_display_completions();
        let paths = paths
            .iter()
            .map(|path| path.to_string_lossy().into_owned())
            .collect::<HashSet<_>>();
        FOLDER_THUMBNAIL_CACHE.with(|cache| cache.borrow_mut().forget_stand_ins(&paths));
    }

    /// Per-frame entry point of thumbnail presentation, called once per frame
    /// by the gallery tick before painting. It keeps the decode size in step
    /// with the zoom level, then delivers finished thumbnails. The order
    /// matters: completions are judged against the current target.
    pub fn present_frame(&self) -> usize {
        let moved = self.moved_since_last_frame();
        self.sync_presentation_target();
        if let Some((y, page)) = moved {
            self.load_before_drawing(y, page);
        }
        let delivered = self.drain_thumbnail_display_completions();
        self.turn_page_when_loaded();
        delivered
    }

    /// The gallery moved since the last frame: give the thumbnails now on
    /// screen a moment to load, so this frame shows them. A fast scrollbar
    /// drag passes a page per frame; without the wait every page was drawn
    /// before its photos arrived. Nothing waits when they are in memory.
    fn load_before_drawing(&self, y: f64, page: f64) {
        let started = Instant::now();
        // Also when `load_before_rebuild` asked: a page turn may have asked for
        // another position since, and the wait goes by the last one.
        self.ask_for_position(y, page);
        let missing = crate::thumbnail_display::wait_for_viewport(started + LOAD_BEFORE_DRAWING);
        if std::env::var_os("PICASA_TRACE").is_some() {
            eprintln!(
                "PIC_THUMBNAIL load_before_drawing y={y:.0} missing={missing} waited_us={}",
                started.elapsed().as_micros()
            );
        }
    }

    fn ask_for_position(&self, y: f64, page: f64) {
        if self.using_virtual_photo_surface() {
            self.queue_folder_scroll_target_cached_tiles_async(y, page, LOADED_BEFORE_DRAWING);
        } else {
            self.queue_grid_scroll_target_cached_tiles_async(y, page, LOADED_BEFORE_DRAWING);
        }
    }

    /// Ask for the thumbnails of a fast drag's new position before its tiles
    /// are rebuilt, which takes as long as loading them: done one after the
    /// other, every frame of the drag took twice as long.
    ///
    /// Connect this before the scroller gets its child. The child rebuilds
    /// its tiles in its own handler, and handlers run in connection order.
    pub(crate) fn load_before_rebuild(self: &Rc<Self>, scroll: &gtk::ScrolledWindow, surface: GalleryScroller) {
        let weak = Rc::downgrade(self);
        scroll.vadjustment().connect_value_changed(move |adjustment| {
            let Some(gallery) = weak.upgrade() else {
                return;
            };
            let shown = match surface {
                GalleryScroller::Photos => !gallery.using_virtual_photo_surface(),
                GalleryScroller::Folder => gallery.using_virtual_photo_surface(),
            };
            // A drag's first jump is only known as one once it is drawn.
            if !shown || !motion::fast_drag() {
                return;
            }
            if !gallery.calm_drag.borrow().shows_next_frame(Instant::now()) {
                return;
            }
            gallery.ask_for_position(adjustment.value(), adjustment.page_size());
        });
    }

    /// The scroll position and page height, when the gallery moved since the
    /// last frame. Half a page or more in one frame is a fast move, and with
    /// the scrollbar held a fast drag, until the gallery stands still.
    fn moved_since_last_frame(&self) -> Option<(f64, f64)> {
        let folder = self.sectioned_folder.scroll.borrow();
        let scroller = if self.using_virtual_photo_surface() {
            folder.clone()
        } else {
            self.root.parent().and_downcast::<gtk::ScrolledWindow>()
        }?;
        let scroll = scroller.vadjustment();
        let (y, page) = (scroll.value(), scroll.page_size());
        let moving = motion::scrolling() && !motion::zooming();
        let held = scrollbar_held(&scroller) && !motion::zooming();
        let shown = self.calm_drag.borrow_mut().frame(
            y,
            held,
            self.layout() == PhotoLayout::Masonry,
            Instant::now(),
        );
        // Not on screen: its photos would only take the workers' time.
        if shown == calm_drag::Page::Keep {
            if let Some(page) = scroller.parent().and_downcast::<CalmPage>() {
                page.show(shown);
                return None;
            }
        }
        // From the last page that was shown: that many photos are new.
        let distance = (self.drawn_scroll_y.replace(y) - y).abs();
        let back_to_live = scroller
            .parent()
            .and_downcast::<CalmPage>()
            .is_some_and(|page| page.show(shown));
        if !moving {
            self.fast_move.set(false);
            motion::set_fast_drag(false);
            return back_to_live.then_some((y, page));
        }
        if distance >= page * 0.5 {
            self.fast_move.set(true);
            if held {
                motion::set_fast_drag(true);
            }
        }
        (distance > 0.0 || back_to_live).then_some((y, page))
    }

    /// The position of the page a scrollbar drag shows; `None` without one.
    pub(crate) fn dragged_page(&self) -> Option<f64> {
        self.calm_drag.borrow().page()
    }

    /// While the scrollbar is dragged, stop only where a row of photos begins
    /// (`calm_drag.rs`), and stay there when it is let go.
    pub(crate) fn keep_rows_in_place(self: &Rc<Self>, scroll: &gtk::ScrolledWindow) {
        let Some(range) = scroll.vscrollbar().first_child().and_downcast::<gtk::Range>() else {
            return;
        };
        let weak = Rc::downgrade(self);
        let scroller = scroll.downgrade();
        range.connect_change_value(move |range, _, value| {
            // The wheel over the scrollbar and clicks beside its thumb come
            // here too.
            let (Some(gallery), true) = (
                weak.upgrade(),
                scroller.upgrade().is_some_and(|scroller| scrollbar_held(&scroller)),
            ) else {
                return glib::Propagation::Proceed;
            };
            let scroll = range.adjustment();
            let (start, page) = (scroll.lower(), scroll.page_size());
            let end = (scroll.upper() - page).max(start);
            let value = value.clamp(start, end);
            let rows = gallery.lines_in_view(value, page);
            scroll.set_value(calm_drag::row_near(value, &rows, start, end));
            glib::Propagation::Stop
        });
    }

    /// How many thumbnails one settle's background prefetch may add.
    ///
    /// Prefetch keeps going until a pass finds nothing left to load. When its
    /// band is larger than the decoded-thumbnail RAM cache (at High quality
    /// the 64 MB budget holds only ~58 full 640 px thumbnails, while Photo
    /// Wall prefetches three screens ahead), each pass evicts the previous
    /// one and the loop never ends, keeping every display worker busy and
    /// delaying the tiles actually on screen. Cap the total at half of what
    /// the cache can hold, leaving the rest for visible tiles.
    pub fn thumbnail_prefetch_allowance(&self) -> usize {
        folder_thumbnail_cache_prefetch_share()
    }

    /// Keep the gallery's thumbnail decode size in step with the zoom level.
    ///
    /// Called once per frame before draining completions. Zooming out only
    /// makes new decodes smaller. Zooming in (or moving to a higher scale
    /// factor) re-requests sharper thumbnails for the tiles on screen, while
    /// they keep showing the current image until the sharper one arrives.
    fn sync_presentation_target(&self) {
        let root = self.visible_root();
        let headroom = if self.fast_move.get() {
            FAST_DRAG_HEADROOM
        } else {
            PRESENTATION_TARGET_HEADROOM
        };
        let target =
            presentation_target_for_tile(self.tile_width.get(), root.scale_factor(), headroom);
        if !set_presentation_target(target) {
            return;
        }
        let mut tiles = Vec::new();
        collect_tiles(&root, &mut tiles);
        let mut requested = 0usize;
        for tile in tiles {
            if !tile.is_mapped() || !tile.imp().visual_loaded.get() || tile.presentation_settled()
            {
                continue;
            }
            let Some(photo) = tile.imp().photo.borrow().as_ref().cloned() else {
                continue;
            };
            let Some(mut request) = photo_presentation_request(&photo, true) else {
                continue;
            };
            request.display_width = self.tile_width.get();
            // A sharp enough cached version lands on the next pump; only
            // decode what is missing.
            if let Some(paintable) = folder_thumbnail_cache_get(&request.key) {
                tile.apply_presentation_paintable(&request.key, &paintable);
                continue;
            }
            if crate::thumbnail_display::submit(request) {
                requested += 1;
            }
        }
        if std::env::var_os("PICASA_TRACE").is_some() {
            eprintln!(
                "PIC_THUMBNAIL presentation_target_grew target={:?} tile_width={} requested={}",
                target,
                self.tile_width.get(),
                requested
            );
        }
    }

    /// Drain worker completions once per frame. Disk I/O and image transforms
    /// have already happened on background workers; GTK only creates textures,
    /// updates the RAM LRU, and repaints currently realized matching tiles.
    pub fn drain_thumbnail_display_completions(&self) -> usize {
        let completions = crate::thumbnail_display::take_completions();
        let due_retries = crate::thumbnail_display::take_due_retry_keys();
        let mask_enabled = honeycomb_raster::cached_mask_applies(self.tile_width.get());
        let mask_results = if mask_enabled {
            honeycomb_raster::take_ready(honeycomb_raster::current_generation())
        } else {
            Vec::new()
        };
        if completions.is_empty() && due_retries.is_empty() && mask_results.is_empty() {
            if mask_enabled {
                honeycomb_raster::log_metrics_if_due();
            }
            return 0;
        }

        let mut loaded = HashMap::<String, gtk::gdk::Paintable>::new();
        let mut missing = HashSet::<String>::new();
        let cached_mode = honeycomb_raster::cached_mask_applies(self.tile_width.get())
            && self.layout() == PhotoLayout::Honeycomb
            && !motion::zooming();
        let tiles = self.realized_tiles();

        // Resolve the presentation key of every tile once. The key combines
        // the thumbnail path, the rotation and the edit recipe, so building it
        // per completion and per tile made this drain quadratic in the number
        // of visible tiles and delivered thumbnails.
        let mut tile_keys: Vec<Option<String>> = Vec::with_capacity(tiles.len());
        let mut tiles_by_key: HashMap<String, Vec<usize>> = HashMap::new();
        for (index, tile) in tiles.iter().enumerate() {
            let Some(photo) = tile.imp().photo.borrow().as_ref().cloned() else {
                tile_keys.push(None);
                continue;
            };
            let Some(key) = photo_presentation_key(&photo) else {
                tile_keys.push(None);
                continue;
            };
            tiles_by_key.entry(key.clone()).or_default().push(index);
            tile_keys.push(Some(key));
        }

        for completion in completions {
            let completion_outcome = match &completion.outcome {
                crate::thumbnail_display::DisplayOutcome::Loaded { .. } => "loaded",
                crate::thumbnail_display::DisplayOutcome::Missing => "missing",
                crate::thumbnail_display::DisplayOutcome::Failed => "failed",
            };
            crate::thumbnail_trace::event(
                &completion.source_path,
                "completion_delivery",
                completion_outcome,
            );
            let decoded_for = completion.target_short_edge;
            if decoded_for == crate::thumbnail_display::QUICK_PREVIEW_TARGET
                && folder_thumbnail_cache_get_with_backstop(&completion.key).is_some()
            {
                // The real thumbnail was faster.
                continue;
            }
            if matches!(
                completion.outcome,
                crate::thumbnail_display::DisplayOutcome::Loaded { .. }
            ) && !presentation_target_satisfies(decoded_for, current_presentation_target())
            {
                // Decoded for a smaller zoom level than the current one. It is
                // still delivered below as a stand-in (a blank tile is worse
                // than a soft one), and requested again at the current size.
                if let Some(indices) = tiles_by_key.get(&completion.key) {
                        if let Some(tile) = indices
                            .iter()
                            .map(|index| &tiles[*index])
                            .find(|tile| tile.is_mapped())
                        {
                            let photo = tile.imp().photo.borrow().as_ref().cloned();
                            if let Some(mut request) =
                                photo.and_then(|photo| photo_presentation_request(&photo, true))
                            {
                                request.display_width = self.tile_width.get();
                                crate::thumbnail_display::submit(request);
                            }
                        }
                    }
            }
            match completion.outcome {
                crate::thumbnail_display::DisplayOutcome::Loaded {
                    width,
                    height,
                    pixels,
                    stand_in,
                } => {
                    // A quick preview goes by its target instead.
                    let stand_in =
                        stand_in && decoded_for != crate::thumbnail_display::QUICK_PREVIEW_TARGET;
                    let bytes = glib::Bytes::from_owned(pixels);
                    let texture = gtk::gdk::MemoryTexture::new(
                        width,
                        height,
                        gtk::gdk::MemoryFormat::R8g8b8a8,
                        &bytes,
                        width as usize * 4,
                    );
                    let paintable: gtk::gdk::Paintable = texture.upcast();
                    // Cache first so tiles applying it can record which
                    // presentation target it was decoded for.
                    folder_thumbnail_cache_insert_for_target(
                        completion.key.clone(),
                        paintable.clone(),
                        decoded_for,
                    );
                    if stand_in {
                        FOLDER_THUMBNAIL_CACHE.with(|cache| {
                            cache
                                .borrow_mut()
                                .mark_stand_in(&completion.key, completion.source_path.clone())
                        });
                    } else {
                        FOLDER_THUMBNAIL_CACHE.with(|cache| {
                            cache
                                .borrow_mut()
                                .keep_pixels(&completion.key, bytes.clone())
                        });
                    }
                    // The stored Honeycomb masks have the same key as the
                    // photo's own thumbnail: none for a stand-in.
                    if cached_mode && !stand_in && width > 0 && height > 0 {
                        if let Some(indices) = tiles_by_key.get(&completion.key) {
                            for index in indices {
                                let tile = &tiles[*index];
                                if tile.is_mapped() {
                                    tile.apply_presentation_paintable(&completion.key, &paintable);
                                    // During a fast drag the photo is gone before
                                    // its mask is made; the settle asks again.
                                    if !motion::fast_drag() {
                                        tile.prepare_honeycomb_mask(bytes.clone());
                                    }
                                }
                            }
                        }
                    }
                    if let Some(ahead) = self.page_ahead.borrow_mut().get_mut(&completion.key) {
                        *ahead = Some(paintable.clone());
                    }
                    loaded.insert(completion.key, paintable);
                }
                crate::thumbnail_display::DisplayOutcome::Missing
                | crate::thumbnail_display::DisplayOutcome::Failed => {
                    missing.insert(completion.key);
                }
            }
        }

        for (index, tile) in tiles.iter().enumerate() {
            let Some(photo) = tile.imp().photo.borrow().as_ref().cloned() else {
                continue;
            };
            let Some(key) = tile_keys[index].as_ref() else {
                continue;
            };
            if due_retries.contains(key) && tile.is_mapped() {
                crate::thumbnail_trace::event(&photo.path(), "display_retry", "due_visible_tile");
                if let Some(mut request) = photo_presentation_request(&photo, true) {
                    request.display_width = self.tile_width.get();
                    crate::thumbnail_display::submit_latest_visible(request);
                }
            }
            if let Some(paintable) = loaded.get(key) {
                tile.apply_presentation_paintable(key, paintable);
            } else if missing.contains(key) {
                // A missing outcome can arrive after the thumbnail was already
                // delivered and applied. Marking the tile missing then would
                // clear the available flag of a tile that shows a picture, and
                // the tile would keep asking for the same thumbnail again.
                let already_applied = tile.imp().applied_visual_key.borrow().as_deref()
                    == Some(key.as_str());
                if !already_applied {
                    tile.mark_presentation_missing(key);
                }
            }
        }

        let mut mask_count = 0;
        // Once per tile, not once per tile and mask.
        let mut tiles_by_mask: HashMap<_, Vec<&SquareTile>> = HashMap::new();
        if !mask_results.is_empty() {
            for tile in &tiles {
                if let Some(key) = tile.current_honeycomb_mask_key() {
                    tiles_by_mask.entry(key).or_default().push(tile);
                }
            }
        }
        for result in mask_results {
            let (key, pixels, width, height) = honeycomb_raster::result_parts(result);
            let expected_len = (width as usize)
                .checked_mul(height as usize)
                .and_then(|size| size.checked_mul(4));
            if key.output_size() != Some((width, height))
                || expected_len != Some(pixels.len())
            {
                continue;
            }
            honeycomb_raster::cache_insert(key.clone(), pixels.clone());
            let started = Instant::now();
            let mut applied = false;
            for tile in tiles_by_mask.get(&key).into_iter().flatten() {
                applied |= tile.apply_honeycomb_mask_cached(&key, pixels.clone(), width, height);
            }
            let elapsed = started.elapsed().as_micros() as u64;
            if applied {
                honeycomb_raster::record_main_texture_creation(
                    elapsed,
                    width as usize * height as usize * 4,
                );
            }
            if !applied {
                // The cache remains reusable when a tile was recycled while
                // rasterization ran; no stale widget receives the texture.
            }
            mask_count += 1;
        }
        if mask_enabled {
            honeycomb_raster::log_metrics_if_due();
        }
        loaded.len() + missing.len() + mask_count
    }
}

#[cfg(test)]
mod presentation_tests {
    use super::*;

    #[test]
    fn prefetch_reaches_ahead_in_the_scroll_direction_first() {
        // Visible photos 20..=29 (one 10-column screen), 1 ahead + 1 behind.
        let down = prefetch_order((20, 29), 100, 10, (1, 1), 1.0);
        assert_eq!(&down[..10], &(30..40).collect::<Vec<_>>()[..]);
        assert_eq!(&down[10..], &(10..20).rev().collect::<Vec<_>>()[..]);

        let up = prefetch_order((20, 29), 100, 10, (1, 1), -1.0);
        assert_eq!(&up[..10], &(10..20).rev().collect::<Vec<_>>()[..]);
        assert_eq!(&up[10..], &(30..40).collect::<Vec<_>>()[..]);
    }

    #[test]
    fn prefetch_stays_inside_the_library_and_covers_at_least_a_row() {
        assert!(prefetch_order((0, 0), 0, 8, (5, 1), 1.0).is_empty());
        // Near the end: ahead is clipped, behind still filled.
        let end = prefetch_order((95, 99), 100, 5, (2, 1), 1.0);
        assert!(end.iter().all(|index| *index < 95));
        assert_eq!(end.len(), 5);
        // A single visible tile still reaches a full row per screen.
        let single = prefetch_order((50, 50), 1000, 8, (2, 0), 1.0);
        assert_eq!(single, (51..67).collect::<Vec<_>>());
        // Reach multipliers per scroller are kept.
        assert_eq!(GalleryScroller::Photos.prefetch_reach(), (5, 1));
        assert_eq!(GalleryScroller::Folder.prefetch_reach(), (6, 2));
    }
}

#[cfg(test)]
mod folder_thumbnail_cache_tests {
    use super::*;

    #[test]
    #[ignore = "requires a GTK display; run individually"]
    fn selected_quality_keeps_decoded_thumbnail_cache_bounded() {
        gtk::init().unwrap();
        struct Restore(bool);
        impl Drop for Restore {
            fn drop(&mut self) {
                crate::thumbnail::set_high_quality_thumbnails_enabled(self.0);
                clear_folder_thumbnail_cache();
            }
        }
        let _restore = Restore(crate::thumbnail::high_quality_thumbnails_enabled());
        clear_folder_thumbnail_cache();
        crate::thumbnail::set_high_quality_thumbnails_enabled(true);
        let high_bytes = glib::Bytes::from_owned(vec![0u8; 640 * 640 * 4]);
        let high: gtk::gdk::Paintable = gtk::gdk::MemoryTexture::new(
            640,
            640,
            gtk::gdk::MemoryFormat::R8g8b8a8,
            &high_bytes,
            640 * 4,
        )
        .upcast();
        for index in 0..42 {
            folder_thumbnail_cache_insert(format!("high-{index}"), high.clone());
        }
        FOLDER_THUMBNAIL_CACHE.with(|cache| {
            let cache = cache.borrow();
            let bytes = cache
                .entries
                .values()
                .map(|(image, ..)| {
                    image.intrinsic_width() as usize * image.intrinsic_height() as usize * 4
                })
                .sum::<usize>();
            assert!(bytes <= 64 * 1024 * 1024);
        });

        crate::thumbnail::set_high_quality_thumbnails_enabled(false);
        clear_folder_thumbnail_cache();
        let standard_bytes = glib::Bytes::from_owned(vec![0u8; 320 * 320 * 4]);
        let standard: gtk::gdk::Paintable = gtk::gdk::MemoryTexture::new(
            320,
            320,
            gtk::gdk::MemoryFormat::R8g8b8a8,
            &standard_bytes,
            320 * 4,
        )
        .upcast();
        for index in 0..513 {
            folder_thumbnail_cache_insert(format!("standard-{index}"), standard.clone());
        }
        FOLDER_THUMBNAIL_CACHE.with(|cache| {
            assert_eq!(cache.borrow().len(), FOLDER_THUMBNAIL_CACHE_CAPACITY);
        });
    }

    /// Every frame of a scroll warms ahead. A band larger than the RAM cache
    /// evicted its own work each time and decoded the same photos again.
    #[test]
    fn warming_ahead_never_reaches_past_what_the_cache_can_hold() {
        let photos: Vec<PhotoObject> = (0..200)
            .map(|id| {
                let photo = glib::Object::builder::<PhotoObject>()
                    .property("id", 9_000_i64 + id)
                    .property("path", format!("/virtual/warm-{id}.jpg"))
                    .build();
                photo.set_cached_thumbnail_path(format!("/virtual/warm-{id}-thumb.jpg"));
                photo
            })
            .collect();
        let previous = crate::thumbnail::high_quality_thumbnails_enabled();
        clear_folder_thumbnail_cache();
        crate::thumbnail::set_high_quality_thumbnails_enabled(true);
        let capacity = folder_thumbnail_cache_entry_capacity();
        let queued = queue_prefetch_photos(photos.iter(), photos.len());
        crate::thumbnail::set_high_quality_thumbnails_enabled(previous);
        assert!(capacity < photos.len(), "the cache holds {capacity}");
        assert!(
            (1..=capacity / 2).contains(&queued),
            "queued {queued} of {capacity}"
        );
    }

    #[test]
    fn presentation_target_rounds_up_to_a_bucket_with_headroom() {
        // The smallest zoom needs 150 device px, and gets no more.
        assert_eq!(presentation_target_for_tile(100, 1, PRESENTATION_TARGET_HEADROOM), Some(150));
        assert_eq!(presentation_target_for_tile(101, 1, PRESENTATION_TARGET_HEADROOM), Some(192));
        assert_eq!(presentation_target_for_tile(80, 1, PRESENTATION_TARGET_HEADROOM), Some(128));
        assert_eq!(presentation_target_for_tile(170, 1, PRESENTATION_TARGET_HEADROOM), Some(256));
        // HiDPI doubles the device pixels needed.
        assert_eq!(presentation_target_for_tile(100, 2, PRESENTATION_TARGET_HEADROOM), Some(384));
        // Tiles beyond the largest bucket use the full cached thumbnail.
        assert_eq!(presentation_target_for_tile(300, 1, PRESENTATION_TARGET_HEADROOM), None);
        assert_eq!(presentation_target_for_tile(0, 1, PRESENTATION_TARGET_HEADROOM), None);

        // Extra quality keeps mid-sized tiles below its full size.
        let previous = crate::thumbnail::high_quality_thumbnails_enabled();
        crate::thumbnail::set_thumbnail_quality(crate::thumbnail::ThumbnailQuality::Extra);
        let extra = [300, 640].map(|tile| presentation_target_for_tile(tile, 1, PRESENTATION_TARGET_HEADROOM));
        crate::thumbnail::set_high_quality_thumbnails_enabled(previous);
        assert_eq!(extra, [Some(512), None]);
    }

    #[test]
    fn a_fast_drag_decodes_at_the_size_the_tiles_are_drawn() {
        let target = |tile| presentation_target_for_tile(tile, 1, FAST_DRAG_HEADROOM);
        // A 3:2 photo 218 px wide is 145 px high.
        assert_eq!(target(218), Some(150));
        // Large tiles keep the full thumbnail.
        assert_eq!(target(698), None);
    }

    #[test]
    fn presentation_target_growth_is_detected_only_when_sharper_is_needed() {
        assert!(presentation_target_satisfies(None, None));
        assert!(presentation_target_satisfies(None, Some(128)));
        assert!(presentation_target_satisfies(Some(256), Some(192)));
        assert!(!presentation_target_satisfies(Some(192), Some(256)));
        assert!(!presentation_target_satisfies(Some(384), None));

        let previous = current_presentation_target();
        set_presentation_target(Some(256));
        assert!(!set_presentation_target(Some(128)), "zooming out is not growth");
        assert!(!set_presentation_target(Some(128)), "unchanged is not growth");
        assert!(set_presentation_target(Some(192)));
        assert!(set_presentation_target(None), "full size is larger than any bucket");
        set_presentation_target(previous);
    }

    #[test]
    fn a_cached_thumbnail_keeps_its_pixels_as_long_as_its_own_texture() {
        let pixels = glib::Bytes::from_owned(vec![9u8; 4 * 4 * 4]);
        let texture = || -> gtk::gdk::Paintable {
            gtk::gdk::MemoryTexture::new(4, 4, gtk::gdk::MemoryFormat::R8g8b8a8, &pixels, 4 * 4)
                .upcast()
        };
        let (first, sharper) = (texture(), texture());
        let mut cache = ThumbnailPaintableCache::new();
        cache.insert("photo".to_string(), first.clone(), Some(128));
        assert!(cache.pixels_of("photo", &first).is_none());
        cache.keep_pixels("photo", pixels.clone());
        assert_eq!(cache.pixels_of("photo", &first), Some(pixels.clone()));
        // Another texture, another size: never the pixels of the one before.
        cache.insert("photo".to_string(), sharper.clone(), None);
        assert!(cache.pixels_of("photo", &sharper).is_none());
        cache.keep_pixels("photo", pixels.clone());
        assert!(cache.pixels_of("photo", &first).is_none());
        // Gone with the entry, or they would stay in memory for good.
        cache.remove("photo");
        cache.keep_pixels("photo", pixels.clone());
        for index in 0..=FOLDER_THUMBNAIL_CACHE_CAPACITY {
            cache.insert(index.to_string(), first.clone(), None);
            cache.keep_pixels(&index.to_string(), pixels.clone());
        }
        assert_eq!(cache.pixels.len(), cache.len());
        cache.clear();
        assert!(cache.pixels.is_empty());
    }

    #[test]
    fn a_thumbnail_a_tile_still_holds_is_reused_after_it_left_the_budget() {
        let pixels = glib::Bytes::from_owned(vec![0u8; 4 * 4 * 4]);
        let texture = || -> gtk::gdk::Paintable {
            gtk::gdk::MemoryTexture::new(4, 4, gtk::gdk::MemoryFormat::R8g8b8a8, &pixels, 4 * 4)
                .upcast()
        };
        let mut cache = ThumbnailPaintableCache::new();
        let fill = |cache: &mut ThumbnailPaintableCache| {
            for index in 0..FOLDER_THUMBNAIL_CACHE_CAPACITY {
                cache.insert(index.to_string(), texture(), None);
            }
        };
        let on_a_tile = texture();
        cache.insert("shown".to_string(), on_a_tile.clone(), Some(256));
        cache.insert("gone".to_string(), texture(), Some(256));
        cache.insert("stand-in".to_string(), on_a_tile.clone(), Some(256));
        cache.mark_stand_in("stand-in", "/virtual/raw.nef".to_string());
        fill(&mut cache);
        assert!(cache.is_held("shown", Some(256)));
        assert!(!cache.is_held("shown", None), "too small after a zoom-in");
        assert!(!cache.is_held("gone", Some(256)));
        assert!(cache.get("gone", Some(256)).is_none());
        // Its develop may have been stored since: always asked for again.
        assert!(cache.get("stand-in", Some(256)).is_none());
        assert_eq!(cache.get("shown", Some(256)), Some(on_a_tile.clone()));
        assert_eq!(cache.len(), FOLDER_THUMBNAIL_CACHE_CAPACITY);
        // A changed thumbnail is dropped by key, on a tile or not.
        fill(&mut cache);
        cache.remove("shown");
        assert!(cache.get("shown", Some(256)).is_none());
    }

    #[test]
    fn decoded_thumbnail_cache_misses_entries_too_small_for_the_zoom() {
        let bytes = glib::Bytes::from_owned(vec![0u8; 4 * 4 * 4]);
        let texture: gtk::gdk::Paintable =
            gtk::gdk::MemoryTexture::new(4, 4, gtk::gdk::MemoryFormat::R8g8b8a8, &bytes, 4 * 4)
                .upcast();
        let mut cache = ThumbnailPaintableCache::new();
        cache.insert("small".to_string(), texture.clone(), Some(128));
        cache.insert("full".to_string(), texture.clone(), None);

        assert!(cache.get("small", Some(128)).is_some());
        assert!(cache.get("full", Some(128)).is_some());
        assert!(cache.get("full", None).is_some());
        // Zoomed in: the 128 px entry is a miss, but stays as a stand-in.
        assert!(cache.get("small", Some(256)).is_none());
        assert_eq!(cache.len(), 2);
        assert_eq!(
            cache.get_backstop("small").map(|(_, target)| target),
            Some(Some(128))
        );
        assert_eq!(cache.target_of("small", &texture), Some(Some(128)));
        assert_eq!(cache.target_of("full", &texture), Some(None));
    }

    #[test]
    fn decoded_thumbnail_cache_evicts_least_recently_used() {
        // `MemoryTexture` is a plain GObject; no display or `gtk::init` needed.
        let previous_quality = crate::thumbnail::high_quality_thumbnails_enabled();
        crate::thumbnail::set_high_quality_thumbnails_enabled(false);
        let bytes = glib::Bytes::from_owned(vec![0u8; 4 * 4 * 4]);
        let texture: gtk::gdk::Paintable =
            gtk::gdk::MemoryTexture::new(4, 4, gtk::gdk::MemoryFormat::R8g8b8a8, &bytes, 4 * 4)
                .upcast();

        let mut cache = ThumbnailPaintableCache::new();
        for index in 0..FOLDER_THUMBNAIL_CACHE_CAPACITY {
            cache.insert(format!("photo-{index}"), texture.clone(), None);
        }
        // Touch the oldest entry many times: it must become most recent, and
        // the repeated hits must not grow the recency queue without bound.
        for _ in 0..10_000 {
            assert!(cache.get("photo-0", None).is_some());
            assert!(cache.get("photo-5", None).is_some());
        }
        assert!(cache.order.len() <= cache.entries.len() * 2 + 64);

        // A removed entry leaves a stale record that eviction must skip.
        cache.remove("photo-2");
        cache.insert("photo-2".to_string(), texture.clone(), None);

        cache.insert("new-a".to_string(), texture.clone(), None);
        cache.insert("new-b".to_string(), texture.clone(), None);
        assert_eq!(cache.len(), FOLDER_THUMBNAIL_CACHE_CAPACITY);
        assert!(cache.get("photo-0", None).is_some(), "recently used entry evicted");
        assert!(cache.get("photo-5", None).is_some(), "recently used entry evicted");
        assert!(cache.get("photo-2", None).is_some(), "re-inserted entry evicted");
        assert!(!cache.entries.contains_key("photo-1"), "least recently used survived");
        assert!(!cache.entries.contains_key("photo-3"), "least recently used survived");
        assert!(cache.get("photo-4", None).is_some());

        crate::thumbnail::set_high_quality_thumbnails_enabled(previous_quality);
    }
}
