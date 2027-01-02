fn photo_presentation_key(photo: &PhotoObject) -> Option<String> {
    photo.presentation_key()
}

fn photo_presentation_request(
    photo: &PhotoObject,
    visible_priority: bool,
) -> Option<crate::thumbnail_display::DisplayRequest> {
    let mut request = photo.thumbnail_request(visible_priority)?;
    request.target_short_edge = current_presentation_target();
    Some(request)
}

/// Tiles at least this wide are shown from the high resolution thumbnail.
///
/// A zoomed-out gallery shows hundreds of tiles at once, and rebuilding every
/// one of them at the high resolution decodes and re-encodes the original for
/// each of them. Below this width the regular thumbnail is still sharp, so
/// the gallery keeps using it.
const HIGH_QUALITY_TILE_WIDTH: i32 = 150;

/// Smallest tile width that is shown from the high resolution thumbnail.
pub(crate) fn tile_needs_high_quality_width() -> i32 {
    HIGH_QUALITY_TILE_WIDTH
}

fn queue_photo_presentation_async(photo: &PhotoObject, visible_priority: bool) -> bool {
    let Some(request) = photo_presentation_request(photo, visible_priority) else {
        return false;
    };
    if folder_thumbnail_cache_get(&request.key).is_some() {
        return false;
    }
    crate::thumbnail_display::submit(request)
}

/// Everything the mask of a hexagon tile depends on.
#[derive(Clone, Copy, PartialEq)]
struct HexMaskShape {
    /// The tile, in logical pixels.
    size: (i32, i32),
    hexagon: (f64, f64),
    edge: honeycomb::HexEdge,
    scale: i32,
}

thread_local! {
    /// Newest last. The gallery's tiles all have one shape; a zoom passes
    /// through many, one after the other.
    static HEX_MASKS: RefCell<VecDeque<(HexMaskShape, gtk::gsk::RenderNode)>> =
        const { RefCell::new(VecDeque::new()) };
}

fn shared_hex_mask(shape: HexMaskShape) -> Option<gtk::gsk::RenderNode> {
    HEX_MASKS.with_borrow_mut(|masks| {
        if let Some((_, node)) = masks.iter().find(|(made, _)| *made == shape) {
            return Some(node.clone());
        }
        let node = draw_hex_mask(shape)?;
        if masks.len() >= 4 {
            masks.pop_front();
        }
        masks.push_back((shape, node.clone()));
        Some(node)
    })
}

/// The mask of a hexagon photo that is not in the gallery, `size` logical
/// pixels: Library Home's.
pub(crate) fn hexagon_mask(
    size: (i32, i32),
    roundness: u32,
    scale: i32,
) -> Option<gtk::gsk::RenderNode> {
    shared_hex_mask(HexMaskShape {
        size,
        hexagon: (f64::from(size.0), f64::from(size.1)),
        edge: honeycomb::HexEdge {
            separator: 0,
            roundness,
        },
        scale,
    })
}

/// A photo cut to such a hexagon for good, `scale` pixels to the logical one:
/// the middle of the photo, with the gallery's `border` left out. For photos
/// that move as a whole (the screensaver); any thread.
pub(crate) fn cut_hexagon(
    photo: &image::RgbaImage,
    size: (u32, u32),
    scale: u32,
    border: u32,
    roundness: u32,
) -> Option<image::RgbaImage> {
    let (width, height) = (size.0.checked_mul(scale)?, size.1.checked_mul(scale)?);
    if width == 0 || height == 0 || photo.width() == 0 || photo.height() == 0 {
        return None;
    }
    // The largest part of the photo with the hexagon's proportions.
    let fit = (f64::from(photo.width()) / f64::from(width))
        .min(f64::from(photo.height()) / f64::from(height));
    let part = |edge: u32, whole: u32| ((f64::from(edge) * fit).round() as u32).clamp(1, whole);
    let (w, h) = (part(width, photo.width()), part(height, photo.height()));
    let (x, y) = ((photo.width() - w) / 2, (photo.height() - h) / 2);
    let middle = image::imageops::crop_imm(photo, x, y, w, h).to_image();
    let shown = image::imageops::resize(
        &middle,
        width,
        height,
        image::imageops::FilterType::CatmullRom,
    );
    honeycomb_raster::rasterize_hex_cover(
        shown.as_raw(),
        width,
        height,
        size.0,
        size.1,
        scale,
        honeycomb::HexEdge {
            separator: border,
            roundness,
        },
    )
}

/// Whether the point is on such a photo.
pub(crate) fn on_hexagon(size: (i32, i32), roundness: u32, x: f64, y: f64) -> bool {
    honeycomb::contains(f64::from(size.0), f64::from(size.1), roundness, x, y)
}

fn draw_hex_mask(shape: HexMaskShape) -> Option<gtk::gsk::RenderNode> {
    use gtk::cairo;
    let (width, height) = (shape.size.0 * shape.scale, shape.size.1 * shape.scale);
    let mut surface = cairo::ImageSurface::create(cairo::Format::ARgb32, width, height).ok()?;
    {
        let cr = cairo::Context::new(&surface).ok()?;
        cr.scale(f64::from(shape.scale), f64::from(shape.scale));
        // Leaving the separator's inner half out of the mask lets the gallery
        // background show through, with no second masked pass per tile.
        let (w, h) = shape.hexagon;
        let inset = f64::from(shape.edge.separator) / 2.0;
        honeycomb::trace(&cr, w, h, shape.edge, inset);
        cr.set_source_rgba(1.0, 1.0, 1.0, 1.0);
        cr.fill().ok()?;
    }
    let stride = surface.stride() as usize;
    let pixels = glib::Bytes::from(&*surface.data().ok()?);
    let texture = gtk::gdk::MemoryTexture::new(
        width,
        height,
        // Cairo's own order; white, so only the alpha differs.
        gtk::gdk::MemoryFormat::B8g8r8a8Premultiplied,
        &pixels,
        stride,
    );
    let bounds = gtk::graphene::Rect::new(0.0, 0.0, shape.size.0 as f32, shape.size.1 as f32);
    Some(gtk::gsk::TextureNode::new(&texture, &bounds).upcast())
}

/// A small photo is raised by at most this part of its size, at the standard
/// rise (`photo_hover::raise_px`).
const MOST_RAISED: f32 = 0.06;

thread_local! {
    static TILE_UNDER_POINTER: glib::WeakRef<SquareTile> = glib::WeakRef::new();
    /// The tiles whose highlight CSS fades (`.hover-fades`).
    static FADING_TILES: RefCell<Vec<glib::WeakRef<SquareTile>>> = const { RefCell::new(Vec::new()) };
}

/// The scrollbar is dragged or a page turned: no highlight, and at once. Its
/// fade also held on to the blue outline of a photo no longer chosen, so old
/// outlines stayed on screen page after page.
pub(crate) fn drop_highlights() {
    for tile in FADING_TILES.take() {
        if let Some(tile) = tile.upgrade() {
            tile.sync_pointed();
        }
    }
}

/// Scrolling stopped: the photo now under the pointer gets its highlight.
pub(crate) fn highlight_tile_under_pointer() {
    if let Some(tile) = TILE_UNDER_POINTER.with(glib::WeakRef::upgrade) {
        tile.sync_pointed();
    }
}

/// Local cache warming can cover several screens. Remote originals get only
/// a small current band, shared with the generator so late stale display
/// completions cannot enqueue reads for an old viewport.
///
/// `photos` come nearest first; only as many as the RAM cache can keep are
/// looked at. A scroll asks every frame, and a longer band would evict its own
/// earlier work and decode the same photos over and over.
fn queue_prefetch_photos<'a>(
    photos: impl Iterator<Item = &'a PhotoObject>,
    budget: usize,
) -> usize {
    let photos = photos
        // The nearest photos usually have a tile already, just off screen.
        .filter(|photo| {
            !photo_presentation_key(photo).is_some_and(|key| folder_thumbnail_held_by_a_tile(&key))
        })
        .take(folder_thumbnail_cache_prefetch_share())
        .collect::<Vec<_>>();
    let wanted = photos
        .iter()
        .map(|photo| photo.path())
        .filter(|path| crate::thumbnail::private_network_preview(path))
        .take(8)
        .collect::<HashSet<_>>();
    crate::thumbnail::retain_network_prefetch_paths(&wanted);
    let mut queued = 0;
    for photo in photos {
        if queued >= budget {
            break;
        }
        let path = photo.path();
        if crate::thumbnail::private_network_preview(&path) && !wanted.contains(&path) {
            continue;
        }
        if queue_photo_presentation_async(photo, false) {
            queued += 1;
        }
    }
    queued
}

const FILENAME_CAPTION_HEIGHT: i32 = 24;
/// Height of the History view's edit line ("Photo · YYYY-MM-DD HH:MM"),
/// drawn in its own row under the filename row (or straight under the
/// thumbnail when filenames are hidden).
const HISTORY_CAPTION_HEIGHT: i32 = 18;
/// Each further line of a caption (a similar photo's details have several).
const CAPTION_LINE_HEIGHT: i32 = 16;

/// Row pitch that already surrounds every tile: 6 px of CSS padding/margin on
/// the top and bottom edge of the grid item or Folder line.
const TILE_ROW_SPACING: i32 = 12;

/// Margin every folder tile keeps around its thumbnail (the padding the old
/// FlowBoxChild supplied). GTK adds it to the tile's placed position, so a
/// section heading needs the same margin to line up with the first column
/// instead of sitting 6 px to its left.
pub(crate) const FOLDER_ITEM_MARGIN: i32 = 6;

thread_local! {
    static FILENAME_LABEL_TRACE_STATS: RefCell<(u64, u128, u128)> =
        const { RefCell::new((0, 0, 0)) };
}

/// Height of the single-line filename row drawn under the square thumbnail.
/// It is always *added* to the tile: the image never gives up any of its own
/// height for the caption.
fn filename_caption_height(visible: bool) -> i32 {
    if visible {
        FILENAME_CAPTION_HEIGHT
    } else {
        0
    }
}

/// Total height of one grid item: the square thumbnail plus the optional
/// filename row below it. Every row-pitch calculation must go through this so
/// rows can never overlap a caption.
fn tile_block_height(tile_height: i32, filename_visible: bool) -> i32 {
    tile_height.max(1) + filename_caption_height(filename_visible)
}

/// Lines of the caption `photos` carry: History's edit line, a similar
/// photo's details, none in every other view. The same for every photo of a
/// view. Row pitches leave room for it whatever the grouping or sort.
fn photos_caption_lines(photos: &RefCell<Vec<PhotoObject>>) -> i32 {
    photos.try_borrow().map_or(0, |photos| {
        photos
            .first()
            .and_then(PhotoObject::history_caption)
            .map_or(0, |caption| caption_lines(&caption))
    })
}

fn caption_lines(caption: &str) -> i32 {
    caption.split('\n').count() as i32
}

fn history_caption_height(lines: i32) -> i32 {
    if lines > 0 {
        HISTORY_CAPTION_HEIGHT + (lines - 1) * CAPTION_LINE_HEIGHT
    } else {
        0
    }
}

/// Grid item height including the History view's edit line. Gallery row
/// pitch uses this so the sticky History headings track the real rows.
fn gallery_tile_block_height(
    tile_height: i32,
    filename_visible: bool,
    history_lines: i32,
) -> i32 {
    tile_block_height(tile_height, filename_visible) + history_caption_height(history_lines)
}

/// Memoised Honeycomb mask key for one tile.
///
/// The key is only valid while the presentation revision, the source size and
/// the tile geometry stay the same.
struct HoneycombMaskKeyCache {
    presentation_key: String,
    source_width: u32,
    source_height: u32,
    tile_width: u32,
    tile_height: u32,
    scale_factor: u32,
    edge: honeycomb::HexEdge,
    mtime: i64,
    size_bytes: i64,
    key: crate::grid::honeycomb_raster::MaskCacheKey,
}

/// Pure geometry for one tile, split out of `size_allocate` so the square-image
/// guarantee is testable without a display.
///
/// The image frame keeps the full `tile_width x tile_height` square whenever
/// the parent allocates at least that much; the caption row is laid out under
/// the square and only ever extends the block downwards.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct TileLayout {
    frame_x: i32,
    frame_y: i32,
    frame_width: i32,
    frame_height: i32,
    caption_y: i32,
    caption_height: i32,
    history_y: i32,
    history_height: i32,
    block_height: i32,
}

fn tile_layout(
    tile_width: i32,
    tile_height: i32,
    allocated_width: i32,
    allocated_height: i32,
    caption_visible: bool,
    history_lines: i32,
) -> TileLayout {
    let tile_width = tile_width.max(1);
    let tile_height = tile_height.max(1);
    let allocated_width = allocated_width.max(1);
    let allocated_height = allocated_height.max(1);
    let caption_height = filename_caption_height(caption_visible);
    let history_height = history_caption_height(history_lines);
    let frame_width = tile_width.min(allocated_width);
    let frame_height = tile_height.min(allocated_height);
    let block_height = frame_height + caption_height + history_height;
    let frame_x = ((allocated_width - frame_width) / 2).max(0);
    let frame_y = ((allocated_height - block_height) / 2).max(0);
    TileLayout {
        frame_x,
        frame_y,
        frame_width,
        frame_height,
        caption_y: frame_y + frame_height,
        caption_height,
        history_y: frame_y + frame_height + caption_height,
        history_height,
        block_height,
    }
}

/// The label gets no tooltip: it takes no pointer, so the tile's own shows
/// (`SquareTile::tooltip`). Setting one makes GTK look up what is under the
/// pointer, for every tile a scroll recycles.
fn update_filename_label(label: &gtk::Label, filename: &str) {
    if label.text().as_str() == filename {
        return;
    }

    let tracing = std::env::var_os("PICASA_TRACE").is_some();
    let started = tracing.then(Instant::now);
    label.set_text(filename);
    let Some(started) = started else {
        return;
    };

    let elapsed_us = started.elapsed().as_micros();
    let batch = FILENAME_LABEL_TRACE_STATS.with(|stats| {
        let mut stats = stats.borrow_mut();
        stats.0 += 1;
        stats.1 += elapsed_us;
        stats.2 = stats.2.max(elapsed_us);
        if stats.0 >= 64 {
            let batch = *stats;
            *stats = (0, 0, 0);
            Some(batch)
        } else {
            None
        }
    });
    if let Some((count, total_us, max_us)) = batch {
        eprintln!(
            "PIC_FILENAME label_update_batch count={count} total_us={total_us} max_us={max_us}"
        );
    }
}

mod square_tile {
    use std::cell::{Cell, RefCell};
    use std::rc::Rc;

    use glib::subclass::prelude::*;
    use gtk::prelude::*;
    use gtk::subclass::prelude::*;
    use gtk4 as gtk;

    use crate::photo_object::PhotoObject;

    #[derive(Default)]
    pub struct SquareTile {
        pub honeycomb: Cell<bool>,
        pub(in crate::grid) hex_edge: Cell<super::honeycomb::HexEdge>,
        pub hex_width: Cell<f64>,
        pub hex_height: Cell<f64>,
        pub hex_selected: Cell<bool>,
        /// How much of the hexagon's hover edge shows, 0 to 1.
        pub raised: Cell<f32>,
        pub raising: RefCell<Option<libadwaita::TimedAnimation>>,
        /// Made for this width, height and scale factor.
        pub hex_mask: RefCell<Option<(i32, i32, i32, gtk::gsk::RenderNode)>>,
        pub honeycomb_mask_cached: Cell<bool>,
        pub honeycomb_mask_original: RefCell<Option<gtk::gdk::Paintable>>,
        pub honeycomb_mask_size: Cell<(i32, i32)>,
        pub honeycomb_mask_scale_factor: Cell<i32>,
        pub(super) honeycomb_mask_lookup_key:
            RefCell<Option<super::honeycomb_raster::MaskCacheKey>>,
        /// Memoised Honeycomb mask key for this tile.
        ///
        /// The key embeds the presentation revision, the source size and the
        /// tile geometry. Rebuilding it for every visible tile on every
        /// layout refresh allocated a string and rehashed it thousands of
        /// times per second, which kept the GTK thread busy even while the
        /// library was idle.
        pub(super) honeycomb_mask_key_cache: RefCell<Option<super::HoneycombMaskKeyCache>>,
        pub width: Cell<i32>,
        pub height: Cell<i32>,
        // Presentation-only FLIP offset. GTK allocation remains at the real
        // destination; snapshotting is temporarily translated from the old
        // visual position while a resize reflow animates.
        pub presentation_offset_x: Cell<f32>,
        pub presentation_offset_y: Cell<f32>,
        // In-cell zoom scale. GTK allocation stays at the destination tile
        // size; snapshotting scales the image frame around its centre.
        // Zero means identity so the derived Default stays safe.
        pub presentation_scale: Cell<f32>,
        pub filename_visible: Cell<bool>,
        pub filename_label: RefCell<Option<gtk::Label>>,
        /// History view edit line, a row below the filename (created lazily).
        pub history_label: RefCell<Option<gtk::Label>>,
        pub favorite_indicators_visible: Cell<bool>,
        pub photo: RefCell<Option<PhotoObject>>,
        pub visual_loaded: Cell<bool>,
        pub applied_visual_key: RefCell<Option<String>>,
        /// Thumbnail paintable applied under `applied_visual_key`. Kept apart
        /// from the picture's paintable, which Honeycomb replaces with a
        /// masked texture.
        pub applied_visual_paintable: RefCell<Option<gtk::gdk::Paintable>>,
        /// Presentation target the applied thumbnail was decoded for
        /// (`None` = full size); see `presentation_settled`.
        pub applied_visual_target: Cell<Option<u32>>,
        // Folder mode stores the backing photo index on each realized tile so
        // prefetch can warm the photo model ahead of the viewport rather than
        // being limited to GTK's currently realized widget pool.
        pub photo_index: Cell<Option<usize>>,
        // Stored so the offline badge can be created lazily on first use
        // (folder tiles no longer build it eagerly).
        pub unavailable: RefCell<Option<Rc<dyn Fn(PhotoObject, gtk::Widget)>>>,
        /// Focus-mode dim level drawn now, 0 (lit) to 1 (fully dimmed).
        pub focus_dim: Cell<f32>,
        /// Level the focus-mode fade is heading to.
        pub focus_dim_target: Cell<f32>,
        pub focus_fade_tick: RefCell<Option<gtk::TickCallbackId>>,
        /// Black layer inside the photo frame that dims rectangular tiles;
        /// built on first use. The frame clips it to the theme's corners.
        pub focus_dim_layer: RefCell<Option<gtk::Box>>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for SquareTile {
        const NAME: &'static str = "PicasaSquareTile";
        type Type = super::SquareTile;
        type ParentType = gtk::Widget;
    }

    impl ObjectImpl for SquareTile {
        fn dispose(&self) {
            self.photo.take();
            while let Some(child) = self.obj().first_child() {
                child.unparent();
            }
        }
    }

    impl SquareTile {
        /// Focus mode, Honeycomb: darken an unlit hexagon. Hexagon tiles
        /// overlap their neighbours' corners, so the shade is masked to the
        /// hexagon. Rectangular tiles use `focus_dim_layer` instead.
        fn snapshot_focus_dim(&self, snapshot: &gtk::Snapshot) {
            let level = self.focus_dim.get();
            if level <= 0.001 {
                return;
            }
            let obj = self.obj();
            let (w, h) = (obj.width(), obj.height());
            if w <= 0 || h <= 0 {
                return;
            }
            self.ensure_hex_mask(w, h);
            snapshot.push_mask(gtk::gsk::MaskMode::Alpha);
            if let Some((.., node)) = self.hex_mask.borrow().as_ref() {
                snapshot.append_node(node);
            }
            snapshot.pop();
            snapshot.append_color(
                &gtk::gdk::RGBA::new(0.0, 0.0, 0.0, level * super::FOCUS_DIM_STRENGTH),
                &gtk::graphene::Rect::new(0.0, 0.0, w as f32, h as f32),
            );
            snapshot.pop();
        }

        /// Build (or reuse) the alpha mask of this tile's hexagon: one picture
        /// for every tile of the same size. Drawn as a path, GTK made it again
        /// for each tile in each frame.
        fn ensure_hex_mask(&self, w: i32, h: i32) {
            let scale = self.obj().scale_factor().max(1);
            let stale = self
                .hex_mask
                .borrow()
                .as_ref()
                .is_none_or(|(mw, mh, made_for, _)| (*mw, *mh, *made_for) != (w, h, scale));
            if !stale {
                return;
            }
            let shape = super::HexMaskShape {
                size: (w, h),
                hexagon: (self.hex_width.get().max(1.0), self.hex_height.get().max(1.0)),
                edge: self.hex_edge.get(),
                scale,
            };
            self.hex_mask
                .replace(super::shared_hex_mask(shape).map(|node| (w, h, scale, node)));
        }

        /// A line along the hexagon's edge, its middle `inset` px inside it.
        fn stroke_hexagon(
            &self,
            snapshot: &gtk::Snapshot,
            colour: &str,
            opacity: f32,
            inset: f64,
            line: f64,
        ) {
            let obj = self.obj();
            let (w, h) = (obj.width() as f64, obj.height() as f64);
            #[allow(deprecated)] // Theme colour lookup has no GTK 4.12 replacement.
            let colour = obj
                .style_context()
                .lookup_color(colour)
                .unwrap_or_else(|| obj.color());
            let cr = snapshot.append_cairo(&gtk::graphene::Rect::new(0.0, 0.0, w as f32, h as f32));
            super::honeycomb::trace(
                &cr,
                self.hex_width.get().max(1.0),
                self.hex_height.get().max(1.0),
                self.hex_edge.get(),
                inset,
            );
            cr.set_source_rgba(
                colour.red() as f64,
                colour.green() as f64,
                colour.blue() as f64,
                (opacity * colour.alpha()) as f64,
            );
            cr.set_line_width(line);
            let _ = cr.stroke();
        }

        /// How much larger a photo of this size is drawn now.
        fn raise_scale(&self, width: f32, height: f32) -> f32 {
            let by = 2.0 * crate::photo_hover::raise_px() / width.max(height).max(1.0);
            let most = super::MOST_RAISED * crate::photo_hover::raise_part();
            1.0 + by.min(most) * self.raised.get()
        }

        fn snapshot_hexagon(&self, snapshot: &gtk::Snapshot) {
            let obj = self.obj();
            let w = obj.width();
            let h = obj.height();
            if w <= 0 || h <= 0 {
                return;
            }
            if !self.honeycomb_mask_cached.get() {
                self.ensure_hex_mask(w, h);
                snapshot.push_mask(gtk::gsk::MaskMode::Alpha);
                if let Some((.., node)) = self.hex_mask.borrow().as_ref() {
                    snapshot.append_node(node);
                }
                snapshot.pop();
            }
            if let Some(child) = obj.first_child() {
                // Layout/recycling can briefly leave the GtkOverlay child
                // without an allocation while the parent tile is visible.
                // GTK warns if snapshot_child is invoked in that state.
                if child.is_mapped() && child.width() > 0 && child.height() > 0 {
                    obj.snapshot_child(&child, snapshot);
                }
            }
            // The lattice retains its 2px geometric gap. A 3px separator band
            // on each hex edge removes 1.5px inside per side: 5px visible
            // separation. The band is cut out of the photo itself (the live
            // hex mask or the pre-masked texture), so the gallery background
            // shows through. Borderless keeps the same masks and hit-testing.
            let selected = self.hex_selected.get();
            let hover = self.raised.get();
            if selected {
                self.stroke_hexagon(snapshot, "accent_bg_color", 1.0, 2.0, 3.0);
            } else if hover > 0.0 {
                // The marks of `photo_wall.css`: the hover colour, and a
                // thin line inside it.
                let line = "pic_photo_pointed_line";
                self.stroke_hexagon(snapshot, line, 0.8 * hover, 3.5, 1.0);
                self.stroke_hexagon(snapshot, "pic_photo_pointed", hover, 1.5, 3.0);
            }
            if !self.honeycomb_mask_cached.get() {
                snapshot.pop();
            }
            self.snapshot_focus_dim(snapshot);
        }

        #[cfg(test)]
        pub(super) fn snapshot_honeycomb_for_bench(&self, snapshot: &gtk::Snapshot) {
            self.snapshot_hexagon(snapshot);
        }

        fn caption_visible(&self) -> bool {
            self.filename_visible.get()
                && self
                    .filename_label
                    .borrow()
                    .as_ref()
                    .is_some_and(|label| label.is_visible())
        }

        pub(super) fn history_lines(&self) -> i32 {
            self.history_label
                .borrow()
                .as_ref()
                .filter(|label| label.is_visible())
                .map_or(0, |label| super::caption_lines(&label.text()))
        }
    }

    impl WidgetImpl for SquareTile {
        fn contains(&self, x: f64, y: f64) -> bool {
            if self.honeycomb.get() {
                super::honeycomb::contains(
                    self.hex_width.get(),
                    self.hex_height.get(),
                    self.hex_edge.get().roundness,
                    x,
                    y,
                )
            } else {
                self.parent_contains(x, y)
            }
        }

        fn measure(&self, orientation: gtk::Orientation, _for_size: i32) -> (i32, i32, i32, i32) {
            let requested = match orientation {
                gtk::Orientation::Horizontal => self.width.get().max(1),
                // The vertical request is the square thumbnail plus the
                // filename row underneath it, so a caption can never squeeze
                // the image out of its TILE_SIZE x TILE_SIZE allocation.
                gtk::Orientation::Vertical => {
                    self.height.get().max(1)
                        + super::filename_caption_height(self.caption_visible())
                        + super::history_caption_height(self.history_lines())
                }
                _ => self.width.get().max(1),
            };

            let requested = if self.obj().has_css_class("photo-wall-tile") {
                match orientation {
                    gtk::Orientation::Horizontal => self.width.get(),
                    _ => self.height.get(),
                }
            } else {
                requested
            };
            (requested, requested, -1, -1)
        }

        fn size_allocate(&self, width: i32, height: i32, baseline: i32) {
            if self.honeycomb_mask_cached.get()
                && (self.honeycomb_mask_size.get() != (width, height)
                    || self.honeycomb_mask_scale_factor.get() != self.obj().scale_factor())
            {
                // Restoring the picture invalidates its allocation, so do it
                // before allocating the frame rather than during snapshot.
                self.obj().clear_honeycomb_mask_cached();
            }
            let layout = super::tile_layout(
                self.width.get(),
                self.height.get(),
                width,
                height,
                self.caption_visible(),
                self.history_lines(),
            );

            if let Some(child) = self.obj().first_child() {
                // Keep status/action badges in the central band of the polygon.
                // Reset the original offsets when this pooled tile changes layout.
                if let Some(frame) = child.downcast_ref::<gtk::Overlay>() {
                    // Rectangular tiles keep every mark the same distance from
                    // the edges: closer on compact tiles (`set_tile_size`).
                    let honeycomb = self.honeycomb.get();
                    let edge = super::badge_edge_inset(frame);
                    let inset = if honeycomb { height / 4 + 4 } else { edge };
                    let side = if honeycomb { 8 } else { edge };
                    for class in [
                        "offline-badge",
                        "corrupt-badge",
                        "missing-badge",
                        "selection-badge",
                        super::STATUS_BAR_CLASS,
                    ] {
                        if let Some(badge) = super::find_overlay_child(frame, class) {
                            if badge.valign() == gtk::Align::Start {
                                badge.set_margin_top(inset);
                            } else {
                                badge.set_margin_bottom(inset);
                            }
                            if badge.halign() == gtk::Align::Start {
                                badge.set_margin_start(side);
                            } else {
                                badge.set_margin_end(side);
                            }
                        }
                    }
                }
                let transform = gtk::gsk::Transform::new().translate(&gtk::graphene::Point::new(
                    layout.frame_x as f32,
                    layout.frame_y as f32,
                ));

                child.allocate(
                    layout.frame_width,
                    layout.frame_height,
                    baseline,
                    Some(transform),
                );
                if layout.caption_height > 0 {
                    if let Some(label) = self.filename_label.borrow().as_ref() {
                        let label_transform =
                            gtk::gsk::Transform::new().translate(&gtk::graphene::Point::new(
                                layout.frame_x as f32,
                                layout.caption_y as f32,
                            ));
                        label.allocate(
                            layout.frame_width,
                            layout.caption_height,
                            baseline,
                            Some(label_transform),
                        );
                    }
                }
                if layout.history_height > 0 {
                    if let Some(label) = self.history_label.borrow().as_ref() {
                        let label_transform =
                            gtk::gsk::Transform::new().translate(&gtk::graphene::Point::new(
                                layout.frame_x as f32,
                                layout.history_y as f32,
                            ));
                        label.allocate(
                            layout.frame_width,
                            layout.history_height,
                            baseline,
                            Some(label_transform),
                        );
                    }
                }
            }
        }

        fn snapshot(&self, snapshot: &gtk::Snapshot) {
            if self.honeycomb.get() {
                let (width, height) = (self.obj().width() as f32, self.obj().height() as f32);
                let raise = self.raise_scale(width, height);
                snapshot.save();
                snapshot.translate(&gtk::graphene::Point::new(width / 2.0, height / 2.0));
                snapshot.scale(raise, raise);
                snapshot.translate(&gtk::graphene::Point::new(-width / 2.0, -height / 2.0));
                self.snapshot_hexagon(snapshot);
                snapshot.restore();
                return;
            }

            let dx = self.presentation_offset_x.get();
            let dy = self.presentation_offset_y.get();
            let stored_scale = self.presentation_scale.get();
            let scale = if stored_scale > 0.001 {
                stored_scale
            } else {
                1.0
            };
            let scaled = (scale - 1.0).abs() > 0.001;
            let translated = dx.abs() > 0.01 || dy.abs() > 0.01;
            let width = self.obj().width() as f32;
            let height = self.obj().height() as f32;

            // Clip the thumbnail to the cell while it is scaled. Zoom-out
            // starts above 1.0; without a clip it paints over neighbours and
            // reads as tiles sliding around.
            if scaled {
                snapshot.push_clip(&gtk::graphene::Rect::new(
                    0.0,
                    0.0,
                    width.max(1.0),
                    height.max(1.0),
                ));
            }

            let mut child = self.obj().first_child();
            let mut is_frame = true;
            while let Some(widget) = child {
                let next = widget.next_sibling();
                if widget.is_visible() {
                    // Scale only the image frame, around its own centre. The
                    // filename caption stays put so zoom is a thumbnail
                    // transform, not a whole-tile FLIP.
                    if (scaled || self.raised.get() > 0.0) && is_frame {
                        snapshot.save();
                        let layout = super::tile_layout(
                            self.width.get(),
                            self.height.get(),
                            width.round() as i32,
                            height.round() as i32,
                            self.caption_visible(),
                            self.history_lines(),
                        );
                        let cx = (layout.frame_x + layout.frame_width / 2) as f32;
                        let cy = (layout.frame_y + layout.frame_height / 2) as f32;
                        snapshot.translate(&gtk::graphene::Point::new(cx, cy));
                        let raise =
                            self.raise_scale(layout.frame_width as f32, layout.frame_height as f32);
                        snapshot.scale(scale * raise, scale * raise);
                        snapshot.translate(&gtk::graphene::Point::new(-cx, -cy));
                        if translated {
                            snapshot.translate(&gtk::graphene::Point::new(dx, dy));
                        }
                        self.obj().snapshot_child(&widget, snapshot);
                        snapshot.restore();
                    } else if translated && is_frame {
                        snapshot.save();
                        snapshot.translate(&gtk::graphene::Point::new(dx, dy));
                        self.obj().snapshot_child(&widget, snapshot);
                        snapshot.restore();
                    } else {
                        self.obj().snapshot_child(&widget, snapshot);
                    }
                }
                is_frame = false;
                child = next;
            }

            if scaled {
                snapshot.pop();
            }
        }
    }
}

#[cfg(test)]
mod filename_caption_tests {
    use super::*;

    #[test]
    fn rectangular_images_keep_axes_with_and_without_captions() {
        for (width, height) in [(240, 100), (80, 160)] {
            for captions in [false, true] {
                let caption = if captions { 24 } else { 0 };
                let geometry = tile_layout(width, height, width, height + caption, captions, 0);
                assert_eq!(
                    (geometry.frame_width, geometry.frame_height),
                    (width, height)
                );
                assert_eq!(geometry.caption_y, height);
                assert_eq!(geometry.block_height, height + caption);
            }
        }
    }

    /// The four smallest zoom-ladder levels that were reported to render the
    /// thumbnail visibly non-square once the filename row was present.
    const VERIFY_SIZES: [i32; 4] = [100, 117, 137, 160];

    #[test]
    fn caption_row_is_appended_below_the_square_image() {
        for tile_size in VERIFY_SIZES {
            for caption_visible in [false, true] {
                let caption = filename_caption_height(caption_visible);
                assert_eq!(caption, if caption_visible { 24 } else { 0 });
                assert_eq!(
                    tile_block_height(tile_size, caption_visible),
                    tile_size + caption
                );

                // A parent that allocates exactly the measured block height
                // must still hand the image its whole square.
                let block = tile_size + caption;
                let layout = tile_layout(tile_size, tile_size, tile_size, block, caption_visible, 0);
                assert_eq!(layout.frame_width, tile_size, "width at {tile_size}px");
                assert_eq!(layout.frame_height, tile_size, "height at {tile_size}px");
                assert_eq!(layout.caption_height, caption);
                assert_eq!(layout.block_height, block);
                assert_eq!(layout.caption_y, layout.frame_y + tile_size);
                assert!(layout.caption_y + caption <= block);
            }
        }
    }

    #[test]
    fn history_line_sits_below_the_filename_row_outside_the_image() {
        for tile_size in VERIFY_SIZES {
            for (filename, lines) in [(false, 1), (true, 1), (false, 4)] {
                let block = gallery_tile_block_height(tile_size, filename, lines);
                let layout = tile_layout(tile_size, tile_size, tile_size, block, filename, lines);
                assert_eq!(layout.frame_height, tile_size);
                assert_eq!(
                    layout.history_height,
                    HISTORY_CAPTION_HEIGHT + (lines - 1) * CAPTION_LINE_HEIGHT
                );
                assert_eq!(layout.history_y, layout.caption_y + layout.caption_height);
                assert!(layout.history_y >= layout.frame_y + tile_size);
                assert_eq!(layout.history_y + layout.history_height, block);
            }
        }
    }

    #[test]
    fn filename_visibility_never_changes_the_image_allocation() {
        for tile_size in VERIFY_SIZES {
            let without = tile_layout(tile_size, tile_size, tile_size, tile_size, false, 0);
            let with = tile_layout(
                tile_size,
                tile_size,
                tile_size,
                tile_size + FILENAME_CAPTION_HEIGHT,
                true,
                0,
            );
            assert_eq!(with.frame_width, without.frame_width);
            assert_eq!(with.frame_height, without.frame_height);
            assert_eq!(with.frame_height, tile_size);
            assert_eq!(
                with.frame_width, with.frame_height,
                "frame must stay square"
            );
        }
    }

    #[test]
    fn folder_rows_reserve_the_caption_between_squares() {
        for tile_size in VERIFY_SIZES {
            assert_eq!(folder_line_height(tile_size, false), tile_size + 12);
            assert_eq!(
                folder_line_height(tile_size, true),
                tile_size + FILENAME_CAPTION_HEIGHT + 12
            );
        }
    }

    /// Real GTK allocation check: the Overlay that owns the picture must end
    /// up exactly `size x size` whether or not the filename row is shown.
    #[test]
    #[ignore = "requires a GTK display; run with --ignored --test-threads=1"]
    fn allocated_thumbnail_frame_is_square_at_every_zoom_level() {
        gtk::init().unwrap();
        let context = glib::MainContext::default();
        let settle = || {
            for _ in 0..30 {
                while context.pending() {
                    context.iteration(false);
                }
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
        };

        for tile_size in VERIFY_SIZES {
            for caption_visible in [false, true] {
                let frame = gtk::Overlay::new();
                let tile = SquareTile::new(tile_size, tile_size, &frame);
                tile.set_halign(gtk::Align::Start);
                tile.set_valign(gtk::Align::Start);
                tile.set_filename_visible(caption_visible);
                let window = gtk::Window::builder().child(&tile).build();
                window.present();
                settle();

                let (_, natural_width, _, _) = tile.measure(gtk::Orientation::Horizontal, -1);
                let (_, natural_height, _, _) = tile.measure(gtk::Orientation::Vertical, -1);
                assert_eq!(
                    natural_height,
                    tile_size + filename_caption_height(caption_visible),
                    "tile height at {tile_size}px caption={caption_visible}"
                );
                assert_eq!(natural_width, tile_size, "tile width at {tile_size}px");
                assert_eq!(
                    (frame.width(), frame.height()),
                    (tile_size, tile_size),
                    "image frame at {tile_size}px caption={caption_visible}"
                );
                window.close();
                settle();
            }
        }
    }
}

glib::wrapper! {
    pub struct SquareTile(ObjectSubclass<square_tile::SquareTile>)
        @extends gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl SquareTile {
    #[cfg(test)]
    pub(super) fn snapshot_honeycomb_for_bench(&self, snapshot: &gtk::Snapshot) {
        self.imp().snapshot_honeycomb_for_bench(snapshot);
    }

    pub(crate) fn new(width: i32, height: i32, child: &impl IsA<gtk::Widget>) -> Self {
        let tile: Self = glib::Object::new();
        tile.imp().width.set(width.max(1));
        tile.imp().height.set(height.max(1));
        tile.imp().filename_visible.set(false);
        tile.imp().favorite_indicators_visible.set(true);
        child.as_ref().set_parent(&tile);
        tile.sync_badge_scale();
        register_focus_tile(&tile);
        // Focus mode lights the tile the pointer enters. GTK sets PRELIGHT on
        // every ancestor of the hovered widget, and Honeycomb's `contains`
        // keeps it to the hexagon. Losing PRELIGHT changes nothing, so the
        // last tile stays lit across the gaps.
        tile.connect_state_flags_changed(|tile, previous| {
            tile.sync_pointed();
            if tile.state_flags().contains(gtk::StateFlags::PRELIGHT)
                && !previous.contains(gtk::StateFlags::PRELIGHT)
            {
                if let Some(photo_id) = tile.imp().photo.borrow().as_ref().map(PhotoObject::id) {
                    focus_mode_follow(photo_id);
                }
            }
        });
        // Asked for when it is shown, so a recycled tile can never name the
        // photo it held before, and binding stays free of tooltip work. After
        // the other handlers: Settings' "Show tooltips" guard must run first.
        tile.set_has_tooltip(true);
        tile.connect_closure(
            "query-tooltip",
            true,
            glib::closure_local!(
                |tile: Self, _x: i32, _y: i32, _keyboard: bool, tooltip: gtk::Tooltip| {
                    let text = tile.tooltip();
                    tooltip.set_text(text.as_deref());
                    text.is_some()
                }
            ),
        );
        tile
    }

    /// Highlight the tile under the pointer, but never while photos slide past
    /// it: restyling each of them made frames late. The tile takes clicks all
    /// the time.
    fn sync_pointed(&self) {
        let under = self.state_flags().contains(gtk::StateFlags::PRELIGHT);
        if under {
            TILE_UNDER_POINTER.with(|tile| tile.set(Some(self)));
        }
        let still = !motion::scrolling();
        // CSS fades the highlight only on tiles with this class.
        let fades = still && (under || self.has_css_class("hover-fades"));
        if fades != self.has_css_class("hover-fades") {
            if fades {
                self.add_css_class("hover-fades");
                FADING_TILES.with_borrow_mut(|tiles| tiles.push(self.downgrade()));
            } else {
                self.remove_css_class("hover-fades");
            }
        }
        let pointed = under && still;
        self.raise(pointed);
        self.zoom(pointed);
        if pointed != self.has_css_class("pointed") {
            if pointed {
                self.add_css_class("pointed");
            } else {
                self.remove_css_class("pointed");
            }
        }
    }

    /// Focused, pressed, or under the pointer: a state of this photo that must
    /// not go along when the tile gets another one.
    fn in_use(&self) -> bool {
        self.imp().raised.get() > 0.0
            || self.state_flags().intersects(
                gtk::StateFlags::PRELIGHT
                    | gtk::StateFlags::ACTIVE
                    | gtk::StateFlags::FOCUSED
                    | gtk::StateFlags::FOCUS_WITHIN,
            )
    }

    /// Raise the photo under the pointer, or let it sink back, from where it
    /// is now. Only what is drawn moves, not the tile: no layout, and clicks
    /// land where they did. Honeycomb's hover edge fades with it.
    fn raise(&self, pointed: bool) {
        use libadwaita::prelude::AnimationExt;
        let imp = self.imp();
        let to = f32::from(pointed);
        let moving = imp.raising.borrow().as_ref().map(|raising| {
            (
                raising.state() == libadwaita::AnimationState::Playing,
                raising.value_to() as f32,
            )
        });
        let heading = match moving {
            Some((true, target)) => target,
            _ => imp.raised.get(),
        };
        if heading == to {
            return;
        }
        if let Some(raising) = imp.raising.take() {
            raising.pause();
        }
        if pointed {
            self.draw_above_neighbours();
        }
        let tile = self.downgrade();
        let target = libadwaita::CallbackAnimationTarget::new(move |level| {
            if let Some(tile) = tile.upgrade() {
                tile.set_raised(level as f32);
            }
        });
        // The outline and the shadow fade in CSS meanwhile, in the same time.
        let time = crate::photo_hover::time_ms(pointed);
        let from = f64::from(imp.raised.get());
        let raising = libadwaita::TimedAnimation::new(self, from, f64::from(to), time, target);
        raising.set_easing(crate::photo_hover::EASING);
        raising.play();
        imp.raising.replace(Some(raising));
    }

    /// Zoom the photo under the pointer inside its tile, or let it go back.
    /// The stored picture of a Honeycomb photo has its hexagon in it, so a
    /// photo that zooms uses the live mask until it is back.
    fn zoom(&self, pointed: bool) {
        let Some(picture) = self.picture() else {
            return;
        };
        if pointed && crate::photo_hover::zoom() > 0.0 {
            self.clear_honeycomb_mask_cached();
        }
        let tile = self.downgrade();
        crate::photo_zoom::point(&picture, pointed, move || {
            if let Some(tile) = tile.upgrade().filter(|tile| tile.imp().honeycomb.get()) {
                tile.try_apply_cached_honeycomb_mask();
            }
        });
    }

    fn zoomed(&self) -> bool {
        self.picture()
            .is_some_and(|picture| crate::photo_zoom::is_zoomed(&picture))
    }

    fn picture(&self) -> Option<gtk::Picture> {
        let frame = self.first_child().and_downcast::<gtk::Overlay>()?;
        frame.child().and_downcast::<gtk::Picture>()
    }

    fn set_raised(&self, level: f32) {
        self.imp().raised.set(level);
        // The walls clip each photo to its tile.
        if self.has_css_class("photo-wall-tile") {
            self.set_overflow(if level > 0.0 {
                gtk::Overflow::Visible
            } else {
                gtk::Overflow::Hidden
            });
        }
        self.queue_draw();
    }

    /// The walls' photos touch, and a later one is drawn over an earlier one.
    fn draw_above_neighbours(&self) {
        let Some(wall) = self.parent().and_downcast::<gtk::Fixed>() else {
            return;
        };
        if wall.last_child().as_ref() != Some(self.upcast_ref()) {
            self.insert_before(&wall, None::<&gtk::Widget>);
        }
    }

    /// The photo's file name; for similar photos, whose names repeat, also
    /// its folder.
    fn tooltip(&self) -> Option<String> {
        let photo = self.imp().photo.borrow().as_ref().cloned()?;
        let name = photo.filename();
        Some(match photo.section().and(photo.folder_path()) {
            Some(folder) => format!("{name}\n{folder}"),
            None => name,
        })
    }

    /// Bring the focus-mode dim level in line with the shared state. Binds
    /// jump straight there; a lit-photo change fades (see `focus_fade_level`).
    fn sync_focus_dim(&self, animate: bool) {
        let imp = self.imp();
        let photo_id = imp.photo.borrow().as_ref().map(PhotoObject::id);
        let target = if focus_mode_dims(photo_id) { 1.0 } else { 0.0 };
        let changed = imp.focus_dim_target.replace(target) != target;
        let fading = imp.focus_fade_tick.borrow().is_some();
        // A running fade toward the same target may continue; a bind (no
        // animation) settles it at once, so a tile unmapped mid-fade can
        // never stay stuck part-way.
        if !changed && if fading { animate } else { imp.focus_dim.get() == target } {
            return;
        }
        if let Some(tick) = imp.focus_fade_tick.take() {
            tick.remove();
        }
        let from = imp.focus_dim.get();
        // Reduced-motion desktops (gtk-enable-animations off) jump.
        if !animate || !self.is_mapped() || !self.settings().is_gtk_enable_animations() {
            if from != target {
                self.show_focus_dim(target);
            }
            return;
        }
        let start = Cell::new(None::<i64>);
        let tick = self.add_tick_callback(move |tile, clock| {
            let now = clock.frame_time();
            let started = start.get().unwrap_or(now);
            start.set(Some(started));
            let (level, done) = focus_fade_level(from, target, now - started);
            tile.show_focus_dim(level);
            if done {
                tile.imp().focus_fade_tick.take();
                glib::ControlFlow::Break
            } else {
                glib::ControlFlow::Continue
            }
        });
        imp.focus_fade_tick.replace(Some(tick));
    }

    /// Draw the focus-mode dim at `level` (0 lit, 1 fully dimmed): black
    /// at `FOCUS_DIM_STRENGTH` over the photo, and the filename faded to
    /// match. Dimming toward black reads as "lights down" in light and dark
    /// themes alike.
    fn show_focus_dim(&self, level: f32) {
        let imp = self.imp();
        imp.focus_dim.set(level);
        let shade = level * FOCUS_DIM_STRENGTH;
        if let Some(label) = imp.filename_label.borrow().as_ref() {
            label.set_opacity(1.0 - shade as f64);
        }
        if let Some(label) = imp.history_label.borrow().as_ref() {
            label.set_opacity(1.0 - shade as f64);
        }
        let rectangular = !imp.honeycomb.get();
        let layer = imp.focus_dim_layer.borrow().clone();
        if rectangular && shade > 0.001 {
            let Some(frame) = self.first_child().and_downcast::<gtk::Overlay>() else {
                return;
            };
            let layer = layer.unwrap_or_else(|| {
                let layer = gtk::Box::new(gtk::Orientation::Vertical, 0);
                layer.add_css_class("focus-dim-layer");
                layer.set_can_target(false);
                layer.set_halign(gtk::Align::Fill);
                layer.set_valign(gtk::Align::Fill);
                frame.add_overlay(&layer);
                imp.focus_dim_layer.replace(Some(layer.clone()));
                layer
            });
            // Badges are added lazily; keep the shade above them.
            if frame.last_child().as_ref() != Some(layer.upcast_ref()) {
                layer.insert_before(&frame, None::<&gtk::Widget>);
            }
            layer.set_opacity(shade as f64);
            layer.set_visible(true);
        } else if let Some(layer) = layer {
            layer.set_visible(false);
        }
        if !rectangular {
            self.queue_draw();
        }
    }

    pub(crate) fn photo(&self) -> Option<PhotoObject> {
        self.imp().photo.borrow().as_ref().cloned()
    }

    pub(crate) fn transition_paintable(&self) -> Option<gtk::gdk::Paintable> {
        let frame = self.first_child().and_downcast::<gtk::Overlay>()?;
        let picture = frame.child().and_downcast::<gtk::Picture>()?;
        picture
            .paintable()
            .and_then(crate::photo_zoom::photo_of)
            .filter(|paintable| !blank_picture::is_blank(paintable))
    }

    pub(crate) fn lightbox_transition_source(
        &self,
        fallback: impl FnOnce() -> Option<gtk::gdk::Paintable>,
    ) -> Option<(gtk::Widget, gtk::gdk::Paintable)> {
        if self.imp().honeycomb.get() {
            // The widget identifies the layout; Lightbox never paints this source.
            return Some((
                self.clone().upcast(),
                gtk::WidgetPaintable::new(Some(self)).upcast(),
            ));
        }
        self.transition_paintable()
            .or_else(fallback)
            .map(|paintable| (self.clone().upcast(), paintable))
    }

    pub(crate) fn presentation_offset(&self) -> (f32, f32) {
        (
            self.imp().presentation_offset_x.get(),
            self.imp().presentation_offset_y.get(),
        )
    }

    pub(crate) fn set_presentation_offset(&self, x: f32, y: f32) {
        if (self.imp().presentation_offset_x.get() - x).abs() < 0.01
            && (self.imp().presentation_offset_y.get() - y).abs() < 0.01
        {
            return;
        }
        self.imp().presentation_offset_x.set(x);
        self.imp().presentation_offset_y.set(y);
        self.queue_draw();
    }

    pub(crate) fn presentation_scale(&self) -> f32 {
        let scale = self.imp().presentation_scale.get();
        if scale > 0.001 {
            scale
        } else {
            1.0
        }
    }

    pub(crate) fn set_presentation_scale(&self, scale: f32) {
        let scale = scale.clamp(0.01, 4.0);
        if (self.presentation_scale() - scale).abs() < 0.001 {
            return;
        }
        self.imp().presentation_scale.set(scale);
        self.queue_draw();
    }

    fn set_tile_size(&self, width: i32, height: i32) {
        // Subpixel Wall images may round to an empty allocation. Preserve
        // shared edges instead of forcing a pixel that overlaps a neighbour.
        let minimum = if self.has_css_class("photo-wall-tile") {
            0
        } else {
            1
        };
        let width = width.max(minimum);
        let height = height.max(minimum);
        if self.imp().width.get() == width && self.imp().height.get() == height {
            return;
        }
        self.clear_honeycomb_mask_cached();
        self.imp().width.set(width);
        self.imp().height.set(height);
        self.sync_badge_scale();
        self.queue_resize();
    }

    /// Mark the frame `thumb-compact` while the tile is narrower than
    /// `COMPACT_BADGE_WIDTH`; `thumbnail_status.css` sizes the marks from it.
    /// Writes only when the tile crosses the threshold, so zooming restyles
    /// each tile at most once.
    fn sync_badge_scale(&self) {
        let Some(frame) = self.first_child().and_downcast::<gtk::Overlay>() else {
            return;
        };
        let compact = self.imp().width.get() < COMPACT_BADGE_WIDTH;
        if frame.has_css_class(COMPACT_CLASS) == compact {
            return;
        }
        if compact {
            frame.add_css_class(COMPACT_CLASS);
        } else {
            frame.remove_css_class(COMPACT_CLASS);
        }
        for class in ["corrupt-badge", "missing-badge"] {
            if let Some(badge) = find_overlay_child(&frame, class) {
                show_warning_form(&badge, compact);
            }
        }
    }

    /// Show a single-line filename in its own row below the square thumbnail.
    ///
    /// The caption is *added* to the tile's vertical size request: the image
    /// frame always keeps its full TILE_SIZE x TILE_SIZE square, and row
    /// geometry (grid item height, Folder line height) grows by exactly
    /// `filename_caption_height()`.
    pub(crate) fn set_filename_visible(&self, visible: bool) -> bool {
        let visible = visible && !self.has_css_class("masonry-tile");
        let changed = self.imp().filename_visible.replace(visible) != visible;
        let mut created = false;
        if visible && self.imp().filename_label.borrow().is_none() {
            let label = gtk::Label::new(None);
            label.set_xalign(0.0);
            label.set_yalign(0.5);
            label.set_ellipsize(gtk::pango::EllipsizeMode::End);
            label.set_single_line_mode(true);
            label.set_margin_start(4);
            label.set_margin_end(4);
            label.set_can_target(false);
            label.add_css_class("thumbnail-filename");
            label.set_opacity(1.0 - (self.imp().focus_dim.get() * FOCUS_DIM_STRENGTH) as f64);
            label.set_parent(self);
            self.imp().filename_label.replace(Some(label));
            created = true;
        }
        if let Some(label) = self.imp().filename_label.borrow().as_ref() {
            if let Some(photo) = self.photo() {
                update_filename_label(label, &photo.filename());
            }
            label.set_visible(visible);
        }
        if changed || created {
            // The vertical size request changed (caption row added/removed),
            // so parents must re-measure, not just re-allocate.
            self.queue_resize();
        }
        created
    }

    /// Show the History view's edit line in its own row under the filename
    /// (or under the thumbnail when filenames are hidden), never over the
    /// photo. Like the filename row it is *added* to the tile height.
    fn update_history_label(&self, caption: Option<String>) {
        let caption = caption.filter(|_| {
            !self.has_css_class("masonry-tile") && !self.has_css_class("photo-wall-tile")
        });
        let imp = self.imp();
        let lines_before = imp.history_lines();
        match caption {
            Some(caption) => {
                if imp.history_label.borrow().is_none() {
                    let label = gtk::Label::new(None);
                    label.set_xalign(0.0);
                    label.set_yalign(0.0);
                    label.set_ellipsize(gtk::pango::EllipsizeMode::End);
                    label.set_margin_start(4);
                    label.set_margin_end(4);
                    label.set_can_target(false);
                    label.add_css_class("thumbnail-filename");
                    label.add_css_class("history-caption");
                    label.add_css_class("dim-label");
                    label.set_opacity(1.0 - (imp.focus_dim.get() * FOCUS_DIM_STRENGTH) as f64);
                    label.set_parent(self);
                    imp.history_label.replace(Some(label));
                }
                if let Some(label) = imp.history_label.borrow().as_ref() {
                    if label.text().as_str() != caption {
                        label.set_text(&caption);
                        // Several lines: the first is their heading.
                        let details = caption.split_once('\n').map(|(heading, _)| {
                            let attributes = gtk::pango::AttrList::new();
                            let mut bold =
                                gtk::pango::AttrInt::new_weight(gtk::pango::Weight::Semibold);
                            bold.set_end_index(heading.len() as u32);
                            attributes.insert(bold);
                            let mut quiet =
                                gtk::pango::AttrInt::new_foreground_alpha(u16::MAX / 10 * 7);
                            quiet.set_start_index(heading.len() as u32);
                            attributes.insert(quiet);
                            attributes
                        });
                        if details.is_some() {
                            label.remove_css_class("dim-label");
                        } else {
                            label.add_css_class("dim-label");
                        }
                        label.set_attributes(details.as_ref());
                    }
                    label.set_visible(true);
                }
            }
            None => {
                if let Some(label) = imp.history_label.borrow().as_ref() {
                    label.set_visible(false);
                }
            }
        }
        if lines_before != imp.history_lines() {
            self.queue_resize();
        }
    }

    /// Switch between cropping photos to the tile (Cover, the default) and
    /// letterboxing the whole photo (Contain) so portrait and landscape
    /// thumbnails both show the complete picture.
    fn set_content_fit(&self, fit: gtk::ContentFit) {
        let Some(frame) = self.first_child().and_downcast::<gtk::Overlay>() else {
            return;
        };
        if let Some(picture) = frame.child().and_downcast::<gtk::Picture>() {
            picture.set_content_fit(fit);
        }
    }

    /// Remember how to open the unavailable dialog so the offline badge can be
    /// created lazily instead of on every folder tile.
    fn set_unavailable_handler(&self, handler: Rc<dyn Fn(PhotoObject, gtk::Widget)>) {
        self.imp().unavailable.replace(Some(handler));
    }

    fn ensure_offline_badge(&self, frame: &gtk::Overlay) -> gtk::Button {
        if let Some(existing) = find_overlay_child(frame, "offline-badge") {
            if let Ok(button) = existing.downcast::<gtk::Button>() {
                return button;
            }
        }
        let badge = gtk::Button::with_label("!");
        badge.set_halign(gtk::Align::Start);
        badge.set_valign(gtk::Align::Start);
        badge.set_margin_top(badge_edge_inset(frame));
        badge.set_margin_start(badge_edge_inset(frame));
        badge.add_css_class("offline-badge");
        badge.set_tooltip_text(Some("Original photo unavailable"));
        badge.set_visible(false);
        frame.add_overlay(&badge);
        if let Some(handler) = self.imp().unavailable.borrow().clone() {
            let tile = self.downgrade();
            badge.connect_clicked(move |badge| {
                let Some(tile) = tile.upgrade() else {
                    return;
                };
                let Some(photo) = tile.imp().photo.borrow().as_ref().cloned() else {
                    return;
                };
                handler(photo, badge.clone().upcast());
            });
        }
        badge
    }

    fn set_favorite_indicator_visible(&self, visible: bool) {
        self.imp().favorite_indicators_visible.set(visible);
        self.refresh_favorite_indicator();
    }

    fn refresh_favorite_indicator(&self) {
        self.refresh_status_bar();
    }

    fn refresh_rating_indicator(&self) {
        self.refresh_status_bar();
    }

    /// Show the photo's edited, rating and favourite marks in the one
    /// bottom-right status bar. The bar is built the first time a photo needs
    /// it and hidden when no mark is active.
    fn refresh_status_bar(&self) {
        let Some(photo) = self.imp().photo.borrow().clone() else {
            return;
        };
        let Some(frame) = self.first_child().and_downcast::<gtk::Overlay>() else {
            return;
        };
        let (edited, rating, favorite) = photo.marks();
        let marks = StatusMarks {
            edited,
            rating: rating.clamp(0, 5),
            favorite: self.imp().favorite_indicators_visible.get() && favorite,
            clip_ms: photo.clip_ms(),
        };
        apply_status_marks(&frame, marks);
    }

    fn set_photo_deferred(&self, photo: &PhotoObject) {
        let same_photo = self
            .imp()
            .photo
            .borrow()
            .as_ref()
            .is_some_and(|current| current.id_direct() == photo.id_direct());
        let same_visual =
            same_photo && *self.imp().applied_visual_key.borrow() == photo_presentation_key(photo);
        if !same_visual {
            self.unload_visual();
        }
        self.imp().photo.replace(Some(photo.clone()));
        self.sync_focus_dim(false);
        if photo.corrupt_direct() {
            self.clear_corrupt_visual();
        }
    }

    fn clear_corrupt_visual(&self) {
        self.imp().visual_loaded.set(true);
        self.imp().applied_visual_key.borrow_mut().take();
        self.clear_honeycomb_mask_cached();
        if let Some(photo) = self.imp().photo.borrow().as_ref() {
            photo.set_thumbnail_available(false);
        }
        if let Some(frame) = self.first_child().and_downcast::<gtk::Overlay>() {
            if let Some(picture) = frame.child().and_downcast::<gtk::Picture>() {
                picture.set_paintable(gtk::gdk::Paintable::NONE);
                picture.add_css_class("missing-thumbnail");
                if let Some(placeholder) = picture.next_sibling().and_downcast::<gtk::Image>() {
                    placeholder.set_visible(true);
                }
            }
        }
    }

    /// Whether this tile shows its thumbnail at a size good enough for the
    /// current zoom. A tile showing a smaller stand-in after a zoom-in still
    /// needs its sharper thumbnail, so visibility pumps keep requesting it.
    fn presentation_settled(&self) -> bool {
        self.imp().visual_loaded.get()
            && presentation_target_satisfies(
                self.imp().applied_visual_target.get(),
                current_presentation_target(),
            )
    }

    fn is_sharper_than_applied(&self, paintable: &gtk::gdk::Paintable) -> bool {
        let applied = self.imp().applied_visual_paintable.borrow();
        let Some(applied) = applied.as_ref() else {
            return false;
        };
        let short_edge =
            |p: &gtk::gdk::Paintable| p.intrinsic_width().min(p.intrinsic_height());
        short_edge(paintable) > short_edge(applied)
    }

    /// The real thumbnail always replaces the camera's own small picture,
    /// which can differ from the photo even at the same size.
    fn replaces_quick_preview(&self, key: &str, paintable: &gtk::gdk::Paintable) -> bool {
        let quick = crate::thumbnail_display::QUICK_PREVIEW_TARGET;
        self.imp().applied_visual_target.get() == quick
            && folder_thumbnail_cache_target_of(key, paintable) != quick
    }

    fn apply_presentation_paintable(
        &self,
        expected_key: &str,
        paintable: &gtk::gdk::Paintable,
    ) -> bool {
        let started = std::time::Instant::now();
        let Some(photo) = self.imp().photo.borrow().as_ref().cloned() else {
            return false;
        };
        if photo_presentation_key(&photo).as_deref() != Some(expected_key) {
            return false;
        }
        if photo.corrupt_direct() {
            return false;
        }
        // The same key can arrive again as a sharper texture after a zoom-in
        // (see `presentation_target_for_tile`). Replace the shown thumbnail
        // only by a larger one; re-applying an equal one would redraw the
        // tile and drop its Honeycomb mask for nothing.
        if self.imp().visual_loaded.get()
            && self.imp().applied_visual_key.borrow().as_deref() == Some(expected_key)
            && !self.is_sharper_than_applied(paintable)
            && !self.replaces_quick_preview(expected_key, paintable)
        {
            // Same picture at no larger size: the best this photo has (its
            // cached thumbnail may simply be small). Adopt its target so the
            // tile counts as settled and is not requested again every frame.
            self.imp()
                .applied_visual_target
                .set(folder_thumbnail_cache_target_of(expected_key, paintable));
            return true;
        }
        self.clear_honeycomb_mask_cached();
        let Some(picture) = self.picture() else {
            return false;
        };
        crate::photo_zoom::show(&picture, paintable);
        if picture.has_css_class("missing-thumbnail") {
            picture.remove_css_class("missing-thumbnail");
        }
        if let Some(placeholder) = picture.next_sibling().and_downcast::<gtk::Image>() {
            if placeholder.is_visible() {
                placeholder.set_visible(false);
            }
        }
        photo.set_thumbnail_available(true);
        self.imp().visual_loaded.set(true);
        *self.imp().applied_visual_key.borrow_mut() = Some(expected_key.to_owned());
        self.imp()
            .applied_visual_paintable
            .replace(Some(paintable.clone()));
        self.imp()
            .applied_visual_target
            .set(folder_thumbnail_cache_target_of(expected_key, paintable));
        trace_first_visible_thumbnail_after_paint(self.upcast_ref());
        crate::thumbnail_trace::event(&photo.path(), "tile_apply", "paintable_applied");
        if std::env::var_os("PICASA_TRACE").is_some() {
            eprintln!(
                "PIC_THUMBNAIL paintable_assign elapsed_us={}",
                started.elapsed().as_micros()
            );
        }
        true
    }

    fn mark_presentation_missing(&self, expected_key: &str) -> bool {
        let Some(photo) = self.imp().photo.borrow().as_ref().cloned() else {
            return false;
        };
        if photo_presentation_key(&photo).as_deref() != Some(expected_key) {
            return false;
        }
        let Some(frame) = self.first_child().and_downcast::<gtk::Overlay>() else {
            return false;
        };
        let Some(picture) = frame.child().and_downcast::<gtk::Picture>() else {
            return false;
        };
        self.clear_honeycomb_mask_cached();
        picture.set_paintable(gtk::gdk::Paintable::NONE);
        if !picture.has_css_class("missing-thumbnail") {
            picture.add_css_class("missing-thumbnail");
        }
        if let Some(placeholder) = picture.next_sibling().and_downcast::<gtk::Image>() {
            if !placeholder.is_visible() {
                placeholder.set_visible(true);
            }
        }
        photo.set_thumbnail_available(false);
        // The presentation worker has already requested background regeneration.
        // Treat the placeholder as the current settled state so a frame pump does
        // not requeue the same missing cache file continuously. A targeted
        // ThumbnailCreated/priority completion invalidates this state.
        self.imp().visual_loaded.set(true);
        crate::thumbnail_trace::event(&photo.path(), "tile_apply", "missing_placeholder_settled");
        true
    }

    fn refresh_badges_from_model(&self) {
        let Some(photo) = self.imp().photo.borrow().as_ref().cloned() else {
            return;
        };
        let Some(frame) = self.first_child().and_downcast::<gtk::Overlay>() else {
            return;
        };

        if let Some(label) = self.imp().filename_label.borrow().as_ref() {
            photo.with_filename(|name| update_filename_label(label, name));
            if label.is_visible() != self.imp().filename_visible.get() {
                label.set_visible(self.imp().filename_visible.get());
            }
        }

        self.update_history_label(photo.history_caption_direct());

        self.refresh_warning_badges(&frame, &photo);
        self.refresh_status_bar();
    }

    /// Build the display request for this tile.
    ///
    /// The requested quality follows the size the tile is actually shown at,
    /// so a zoomed-out view does not rebuild hundreds of high resolution
    /// thumbnails.
    fn presentation_request(
        &self,
        photo: &PhotoObject,
        visible_priority: bool,
    ) -> Option<crate::thumbnail_display::DisplayRequest> {
        let mut request = photo_presentation_request(photo, visible_priority)?;
        request.display_width = self.width();
        Some(request)
    }

    fn queue_presentation_visual_async(&self, visible_priority: bool) -> bool {
        let Some(photo) = self.imp().photo.borrow().as_ref().cloned() else {
            return false;
        };
        let Some(request) = self.presentation_request(&photo, visible_priority) else {
            return false;
        };

        if let Some((paintable, fresh)) = folder_thumbnail_cache_get_with_backstop(&request.key) {
            self.apply_presentation_paintable(&request.key, &paintable);
            if !fresh {
                // Decoded for a smaller zoom level: keep it on screen while
                // the sharper version loads.
                crate::thumbnail_display::submit(request);
            }
            return true;
        }

        // During scrolling (wheel or a direct scrollbar scrub) GTK can recycle
        // the same handful of GridView cells hundreds of times per second. Keep
        // the blank picture (`unload_visual`) instead of restyling the tile as
        // empty on every rebind. The correct thumbnail replaces it when the
        // worker completion arrives. Once scrubbing settles,
        // refresh_visible_grid_tiles() restores the normal placeholder.
        if !motion::blanks_recycled_tiles() {
            if let Some(frame) = self.first_child().and_downcast::<gtk::Overlay>() {
                if let Some(picture) = frame.child().and_downcast::<gtk::Picture>() {
                    picture.set_paintable(gtk::gdk::Paintable::NONE);
                    if !picture.has_css_class("missing-thumbnail") {
                        picture.add_css_class("missing-thumbnail");
                    }
                    if let Some(placeholder) = picture.next_sibling().and_downcast::<gtk::Image>() {
                        if !placeholder.is_visible() {
                            placeholder.set_visible(true);
                        }
                    }
                }
            }
        }

        crate::thumbnail_display::submit(request)
    }

    fn load_visual(&self) {
        self.refresh_badges_from_model();
        if self.imp().visual_loaded.get() {
            return;
        }
        let Some(photo) = self.imp().photo.borrow().as_ref().cloned() else {
            return;
        };
        if photo.corrupt_direct() {
            self.clear_corrupt_visual();
            return;
        }
        let cache_hit = if let Some(key) = photo_presentation_key(&photo) {
            if let Some(paintable) = folder_thumbnail_cache_get(&key) {
                self.apply_presentation_paintable(&key, &paintable);
                true
            } else {
                false
            }
        } else {
            false
        };
        if !cache_hit {
            self.queue_presentation_visual_async(true);
        }
    }

    fn unload_visual(&self) {
        self.imp().visual_loaded.set(false);
        self.imp().applied_visual_key.borrow_mut().take();
        self.clear_honeycomb_mask_cached();
        if let Some(frame) = self.first_child().and_downcast::<gtk::Overlay>() {
            if let Some(picture) = frame.child().and_downcast::<gtk::Picture>() {
                if motion::blanks_recycled_tiles() {
                    blank_picture::blank(&picture);
                } else {
                    picture.set_paintable(gtk::gdk::Paintable::NONE);
                }
            }
        }
    }

    fn bind_photo(&self, photo: &PhotoObject) {
        self.clear_honeycomb_mask_cached();
        let started = std::time::Instant::now();
        photo.with_path(|path| crate::thumbnail_trace::event(path, "tile_bind", "grid_photo"));
        self.set_photo_deferred(photo);
        self.load_visual();
        if std::env::var_os("PICASA_TRACE").is_some() {
            eprintln!(
                "PIC_THUMBNAIL gtk_bind elapsed_us={} id={}",
                started.elapsed().as_micros(),
                photo.id()
            );
        }
    }

    /// Binding a sectioned tile must stay strictly presentation-only.
    ///
    /// A large scrollbar jump can recycle hundreds or thousands of tiles. Do not stat files, probe originals, request thumbnail
    /// generation, or render RAW/edit transforms here. Those operations turn
    /// harmless widget recycling into synchronous main-thread work.
    fn bind_photo_folder_fast(&self, photo: &PhotoObject, photo_index: usize) {
        photo.with_path(|path| crate::thumbnail_trace::event(path, "tile_bind", "folder_fast_photo"));
        self.clear_honeycomb_mask_cached();
        // Folder bind immediately paints the correct paintable, so replace the
        // photo in place instead of running the full unload path. The old path
        // cleared the paintable and toggled CSS on every recycled tile, which
        // invalidated GTK's style tree for the whole realized list on each
        // scroll frame (measured: gtk_css_node_validate_internal dominated).
        let same_photo = self
            .imp()
            .photo
            .borrow()
            .as_ref()
            .is_some_and(|current| current.id_direct() == photo.id_direct());
        if !same_photo {
            self.imp().photo.replace(Some(photo.clone()));
            self.sync_focus_dim(false);
        }
        self.imp().photo_index.set(Some(photo_index));

        let Some(bound) = self.imp().photo.borrow().as_ref().cloned() else {
            return;
        };
        // From the photo being bound: a photo edited again keeps its id, so
        // the tile may still hold the object with the earlier edit date.
        self.update_history_label(photo.history_caption_direct());
        if let Some(label) = self.imp().filename_label.borrow().as_ref() {
            bound.with_filename(|name| update_filename_label(label, name));
            if label.is_visible() != self.imp().filename_visible.get() {
                label.set_visible(self.imp().filename_visible.get());
            }
        }
        let Some(frame) = self.first_child().and_downcast::<gtk::Overlay>() else {
            return;
        };
        let Some(picture) = frame.child().and_downcast::<gtk::Picture>() else {
            return;
        };
        if bound.corrupt_direct() {
            self.clear_corrupt_visual();
            self.refresh_badges_from_model();
            return;
        } else if let Some(child) = find_overlay_child(&frame, "corrupt-badge") {
            child.set_visible(false);
        }

        // RAM-only fast path. Never touch the filesystem from a bind,
        // but reuse a paintable that the settled-viewport loader has already
        // decoded. This keeps nearby thumbnails visible during wheel scrolling
        // without restoring the old per-bind I/O/RAW/edit work.
        let presentation_key = photo_presentation_key(&bound);
        let memory_lookup = presentation_key
            .as_deref()
            .and_then(folder_thumbnail_cache_get_with_backstop);
        let memory_fresh = memory_lookup.as_ref().is_some_and(|(_, fresh)| *fresh);
        let memory_hit = memory_lookup.map(|(paintable, _)| paintable);
        if let Some(paintable) = memory_hit.as_ref() {
            crate::thumbnail_trace::event(
                &bound.path(),
                "tile_apply",
                "folder_ram_paintable_applied",
            );
            picture.set_paintable(Some(paintable));
            // A RAM fast-path thumbnail is already the correct visual for this
            // photo. Keep its key in sync with the paintable, exactly as the
            // async completion path does, especially for recycled tiles.
            self.imp().applied_visual_key.replace(presentation_key.clone());
            self.imp()
                .applied_visual_paintable
                .replace(Some(paintable.clone()));
            if let Some(key) = presentation_key.as_deref() {
                self.imp()
                    .applied_visual_target
                    .set(folder_thumbnail_cache_target_of(key, paintable));
            }
            if picture.has_css_class("missing-thumbnail") {
                picture.remove_css_class("missing-thumbnail");
            }
            if !memory_fresh {
                // Decoded for a smaller zoom level: keep it as a stand-in and
                // load the sharper version.
                if let Some(request) = self.presentation_request(&bound, true) {
                    crate::thumbnail_display::submit_latest_visible(request);
                }
            }
        } else {
            self.imp().applied_visual_key.borrow_mut().take();
            // The picture of a recycled tile belongs to the *previous* photo:
            // show a blank of the same size, never another photo under this
            // name. The same photo keeps its own picture. Immediately submit
            // the *current* photo to the async presentation queue. The
            // completion drain validates the presentation key before replacing
            // the paintable, so a tile that gets recycled again cannot receive
            // the wrong image.
            if !same_photo {
                blank_picture::blank(&picture);
            }
            //
            // This is intentionally different from the old Folder design,
            // which displayed an empty template here and waited for a later
            // viewport pump to rediscover the tile. During Page Up/Down and
            // scrollbar scrubbing that rediscovery can lag several frames.
            if picture.paintable().is_none() {
                if !picture.has_css_class("missing-thumbnail") {
                    picture.add_css_class("missing-thumbnail");
                }
            }
            if let Some(request) = self.presentation_request(&bound, true) {
                crate::thumbnail_display::submit_latest_visible(request);
            }
        }

        self.refresh_warning_badges(&frame, &bound);
        self.refresh_status_bar();
        if let Some(placeholder) = picture.next_sibling().and_downcast::<gtk::Image>() {
            // Only show the empty template when there is genuinely no paintable
            // to keep on screen. A recycled tile shows a blank picture until
            // its correct async result arrives.
            let visible = memory_hit.is_none() && picture.paintable().is_none();
            if placeholder.is_visible() != visible {
                placeholder.set_visible(visible);
            }
        }
        self.imp().visual_loaded.set(memory_hit.is_some());
    }

    fn set_hex_dimensions(&self, width: f64, height: f64, edge: honeycomb::HexEdge) {
        if self.imp().hex_edge.replace(edge) != edge {
            // The edge is part of the mask and the pre-masked texture.
            self.clear_honeycomb_mask_cached();
            self.imp().hex_mask.take();
            self.queue_draw();
        }
        if self.imp().hex_width.replace(width) != width || self.imp().hex_height.get() != height {
            self.clear_honeycomb_mask_cached();
            self.imp().hex_height.set(height);
            self.imp().hex_mask.take();
            self.queue_draw();
        }
    }

    fn honeycomb_mask_cache_key(
        &self,
        presentation_key: &str,
        source_width: u32,
        source_height: u32,
    ) -> Option<honeycomb_raster::MaskCacheKey> {
        if !self.imp().honeycomb.get() || !self.is_mapped() || motion::zooming() {
            return None;
        }
        let tile_width: u32 = self.width().try_into().ok()?;
        let tile_height: u32 = self.height().try_into().ok()?;
        let scale_factor: u32 = self.scale_factor().try_into().ok()?;
        let edge = self.imp().hex_edge.get();
        let photo = self.imp().photo.borrow();
        let photo = photo.as_ref()?;
        let mtime = photo.mtime();
        let size_bytes = photo.size_bytes();

        // Reuse the memoised key while nothing that identifies the mask has
        // changed. Rebuilding it allocated and hashed a string for every
        // visible tile on every layout refresh.
        if let Some(cached) = self.imp().honeycomb_mask_key_cache.borrow().as_ref() {
            if cached.presentation_key == presentation_key
                && cached.source_width == source_width
                && cached.source_height == source_height
                && cached.tile_width == tile_width
                && cached.tile_height == tile_height
                && cached.scale_factor == scale_factor
                && cached.edge == edge
                && cached.mtime == mtime
                && cached.size_bytes == size_bytes
            {
                return Some(cached.key.clone());
            }
        }

        if photo_presentation_key(photo).as_deref() != Some(presentation_key) {
            return None;
        }
        let revision = format!("{presentation_key}:{mtime}:{size_bytes}");
        let key = honeycomb_raster::MaskCacheKey::new(
            revision,
            source_width,
            source_height,
            tile_width,
            tile_height,
            scale_factor,
            edge,
        )?;
        self.imp().honeycomb_mask_key_cache.replace(Some(HoneycombMaskKeyCache {
            presentation_key: presentation_key.to_owned(),
            source_width,
            source_height,
            tile_width,
            tile_height,
            scale_factor,
            edge,
            mtime,
            size_bytes,
            key: key.clone(),
        }));
        Some(key)
    }

    fn honeycomb_source_dimensions(&self) -> Option<(u32, u32)> {
        let frame = self.first_child().and_downcast::<gtk::Overlay>()?;
        let picture = frame.child().and_downcast::<gtk::Picture>()?;
        let paintable = if self.imp().honeycomb_mask_cached.get() {
            self.imp().honeycomb_mask_original.borrow().clone()?
        } else {
            picture.paintable()?
        };
        Some((
            paintable.intrinsic_width().try_into().ok()?,
            paintable.intrinsic_height().try_into().ok()?,
        ))
    }

    fn current_honeycomb_mask_key(&self) -> Option<honeycomb_raster::MaskCacheKey> {
        let (source_width, source_height) = self.honeycomb_source_dimensions()?;
        let photo = self.imp().photo.borrow();
        let photo = photo.as_ref()?;
        let presentation_key = photo_presentation_key(photo)?;
        self.honeycomb_mask_cache_key(&presentation_key, source_width, source_height)
    }

    fn prepare_honeycomb_mask(&self, source: glib::Bytes) {
        if !honeycomb_raster::cached_mask_applies(self.width()) || !self.is_mapped() {
            return;
        }
        let Some(key) = self.current_honeycomb_mask_key() else {
            return;
        };
        if self.imp().honeycomb_mask_cached.get() {
            return;
        }
        self.imp()
            .honeycomb_mask_lookup_key
            .replace(Some(key.clone()));
        if let Some(pixels) = honeycomb_raster::cache_get(&key) {
            if let Some((width, height)) = key.output_size() {
                let started = Instant::now();
                self.apply_honeycomb_mask_cached(&key, pixels, width, height);
                honeycomb_raster::record_main_texture_creation(
                    started.elapsed().as_micros() as u64,
                    width as usize * height as usize * 4,
                );
            }
            return;
        }
        honeycomb_raster::note_fallback();
        if !honeycomb_raster::submit(key, source, honeycomb_raster::current_generation()) {
            self.imp().honeycomb_mask_lookup_key.borrow_mut().take();
        }
    }

    fn apply_honeycomb_mask_cached(
        &self,
        key: &honeycomb_raster::MaskCacheKey,
        bytes: glib::Bytes,
        width: u32,
        height: u32,
    ) -> bool {
        let Some((source_width, source_height)) = self.honeycomb_source_dimensions() else {
            return false;
        };
        let Some(photo) = self.imp().photo.borrow().as_ref().cloned() else {
            return false;
        };
        let Some(presentation_key) = photo_presentation_key(&photo) else {
            return false;
        };
        if self
            .honeycomb_mask_cache_key(&presentation_key, source_width, source_height)
            .as_ref()
            != Some(key)
            || key.output_size() != Some((width, height))
        {
            if std::env::var_os("PIC_HONEYCOMB_MASK_TRACE").is_some() {
                eprintln!(
                    "PIC_HONEYCOMB_MASK_APPLY_REJECTED source={}x{} tile={}x{} scale={} key_source={}x{} key_tile={}x{} key_scale={} output={}x{}",
                    source_width,
                    source_height,
                    self.width(),
                    self.height(),
                    self.scale_factor(),
                    key.source_width,
                    key.source_height,
                    key.tile_width,
                    key.tile_height,
                    key.scale_factor,
                    width,
                    height,
                );
            }
            return false;
        }
        let Some(frame) = self.first_child().and_downcast::<gtk::Overlay>() else {
            return false;
        };
        let Some(picture) = frame.child().and_downcast::<gtk::Picture>() else {
            return false;
        };
        if crate::photo_zoom::is_zoomed(&picture) {
            return false;
        }
        if !self.imp().honeycomb_mask_cached.get() {
            self.imp()
                .honeycomb_mask_original
                .replace(picture.paintable());
        }
        let texture = gtk::gdk::MemoryTexture::new(
            width as i32,
            height as i32,
            gtk::gdk::MemoryFormat::R8g8b8a8,
            &bytes,
            width as usize * 4,
        );
        picture.set_paintable(Some(&texture));
        self.imp().honeycomb_mask_cached.set(true);
        // The masked texture was rasterised from this photo's thumbnail, so
        // the thumbnail is available even though the plain paintable was
        // never applied. Without this the tile keeps asking for a thumbnail
        // it already has.
        photo.set_thumbnail_available(true);
        self.imp()
            .honeycomb_mask_lookup_key
            .replace(Some(key.clone()));
        self.imp()
            .honeycomb_mask_size
            .set((self.width(), self.height()));
        self.imp()
            .honeycomb_mask_scale_factor
            .set(self.scale_factor());
        self.queue_draw();
        true
    }

    /// Release the in-flight mask lookup without touching the painted tile.
    ///
    /// A queued rasterisation can be discarded when the mask generation
    /// changes (zoom, layout switch). Without releasing the lookup key the
    /// tile would never ask again and would stay on the live GSK fallback.
    pub(super) fn release_honeycomb_mask_lookup(&self) {
        self.imp().honeycomb_mask_lookup_key.borrow_mut().take();
    }

    /// Release the textures this tile holds.
    ///
    /// A tile that leaves the viewport keeps its decoded thumbnail and its
    /// masked texture alive while it waits in the pool. With a large viewport
    /// that is hundreds of megabytes of thumbnails nobody is looking at.
    pub(super) fn release_presentation_resources(&self) {
        self.clear_honeycomb_mask_cached();
        if let Some(frame) = self
            .first_child()
            .and_downcast::<gtk::Overlay>()
            .and_then(|frame| frame.child().and_downcast::<gtk::Picture>())
        {
            frame.set_paintable(gtk::gdk::Paintable::NONE);
        }
    }

    fn clear_honeycomb_mask_cached(&self) {
        let was_cached = self.imp().honeycomb_mask_cached.replace(false);
        self.imp().honeycomb_mask_lookup_key.borrow_mut().take();
        self.imp().honeycomb_mask_key_cache.borrow_mut().take();
        let original = self.imp().honeycomb_mask_original.take();
        self.imp().honeycomb_mask_size.set((0, 0));
        self.imp().honeycomb_mask_scale_factor.set(0);
        // No cached texture was installed: keep the normal GSK paintable intact.
        if !was_cached {
            return;
        }
        if let Some(picture) = self
            .first_child()
            .and_downcast::<gtk::Overlay>()
            .and_then(|frame| frame.child().and_downcast::<gtk::Picture>())
        {
            picture.set_paintable(original.as_ref());
        }
    }

    // A thumbnail is already visible, but the mask worker requires decoded RGBA
    // bytes. The RAM cache still has them for a recent photo; otherwise ask the
    // display worker instead of reading textures back from Vulkan on the GTK
    // thread. The lookup key ensures a single in-flight request per
    // tile/geometry; failed submissions retry. True when this cost a texture or
    // a load, of which the caller allows a few per frame.
    fn queue_cached_honeycomb_mask_source(&self) -> bool {
        if !honeycomb_raster::cached_mask_applies(self.width())
            || !self.imp().honeycomb.get()
            || !self.is_mapped()
            || !self.imp().visual_loaded.get()
            || self.imp().honeycomb_mask_cached.get()
            || self.zoomed()
        {
            return false;
        }
        // A zoom changes the tile geometry, so the mask rasterisation in flight
        // would be discarded. Wait for the zoom to settle instead of burning
        // CPU on masks for a geometry that is about to change again.
        if motion::zooming() {
            return false;
        }
        let Some(photo) = self.imp().photo.borrow().as_ref().cloned() else {
            return false;
        };
        let Some(key) = photo_presentation_key(&photo) else {
            return false;
        };
        if self.imp().applied_visual_key.borrow().as_deref() != Some(key.as_str()) {
            return false;
        }
        let Some(mask_key) = self.current_honeycomb_mask_key() else {
            return false;
        };
        if self.imp().honeycomb_mask_lookup_key.borrow().as_ref() == Some(&mask_key) {
            return false;
        }
        // A completed mask might already be available in the cache.
        if self.try_apply_cached_honeycomb_mask() {
            return true;
        }
        let pixels = self
            .imp()
            .applied_visual_paintable
            .borrow()
            .as_ref()
            .and_then(|shown| folder_thumbnail_cache_pixels_of(&key, shown));
        if let Some(pixels) = pixels {
            self.prepare_honeycomb_mask(pixels);
            return false;
        }
        let Some(request) = self.presentation_request(&photo, true) else {
            return false;
        };
        if crate::thumbnail_display::submit(request) {
            self.imp().honeycomb_mask_lookup_key.replace(Some(mask_key));
            return true;
        }
        false
    }

    fn try_apply_cached_honeycomb_mask(&self) -> bool {
        if !honeycomb_raster::cached_mask_applies(self.width())
            || self.imp().honeycomb_mask_cached.get()
        {
            return self.imp().honeycomb_mask_cached.get();
        }
        let Some((source_width, source_height)) = self.honeycomb_source_dimensions() else {
            return false;
        };
        let Some(photo) = self.imp().photo.borrow().as_ref().cloned() else {
            return false;
        };
        let Some(presentation_key) = photo_presentation_key(&photo) else {
            return false;
        };
        let Some(key) =
            self.honeycomb_mask_cache_key(&presentation_key, source_width, source_height)
        else {
            return false;
        };
        if self.imp().honeycomb_mask_lookup_key.borrow().as_ref() == Some(&key) {
            return false;
        }
        let Some(bytes) = honeycomb_raster::cache_get(&key) else {
            honeycomb_raster::note_fallback();
            return false;
        };
        self.imp()
            .honeycomb_mask_lookup_key
            .replace(Some(key.clone()));
        let Some((width, height)) = key.output_size() else {
            return false;
        };
        let started = Instant::now();
        let applied = self.apply_honeycomb_mask_cached(&key, bytes, width, height);
        honeycomb_raster::record_main_texture_creation(
            started.elapsed().as_micros() as u64,
            (width as usize) * (height as usize) * 4,
        );
        applied
    }

    fn set_honeycomb(&self, enabled: bool) {
        if self.imp().honeycomb.replace(enabled) != enabled {
            self.clear_honeycomb_mask_cached();
            if enabled {
                self.add_css_class("honeycomb-tile");
            } else {
                self.remove_css_class("honeycomb-tile");
                self.imp().hex_mask.take();
            }
            // Honeycomb and rectangular tiles draw the focus dim differently.
            self.show_focus_dim(self.imp().focus_dim.get());
            self.queue_draw();
        }
    }
    fn accepts_point(&self, x: f64, y: f64) -> bool {
        !self.imp().honeycomb.get()
            || honeycomb::contains(
                self.imp().hex_width.get(),
                self.imp().hex_height.get(),
                self.imp().hex_edge.get().roundness,
                x,
                y,
            )
    }

    fn set_manual_selected(&self, selected: bool) {
        if self.imp().hex_selected.replace(selected) != selected {
            self.queue_draw();
        }
        let Some(frame) = self.first_child().and_downcast::<gtk::Overlay>() else {
            return;
        };
        if selected {
            self.show_selection_badge();
        }
        let has_class = frame.has_css_class("folder-photo-selected");
        if selected && !has_class {
            frame.add_css_class("folder-photo-selected");
        } else if !selected && has_class {
            frame.remove_css_class("folder-photo-selected");
        }
    }

    /// Recycling can hide the selection badge. Opacity is the real on/off
    /// switch via CSS, so a selected tile only has to make sure it is there.
    fn show_selection_badge(&self) {
        let Some(frame) = self.first_child().and_downcast::<gtk::Overlay>() else {
            return;
        };
        let badge = ensure_selection_badge(&frame);
        if !badge.is_visible() {
            badge.set_visible(true);
        }
    }

    fn refresh_thumbnail(&self) {
        self.refresh_thumbnail_with_probe(true);
    }

    fn refresh_availability(&self) {
        let Some(photo) = self.imp().photo.borrow().clone() else {
            return;
        };
        // Use the value the async probe or the availability worker already
        // stored; never stat the original on the GTK thread here.
        if let Some(frame) = self.first_child().and_downcast::<gtk::Overlay>() {
            self.refresh_warning_badges(&frame, &photo);
        }
    }

    /// Show at most one warning in the top-left corner: an unreachable
    /// original ("!"), else a missing original file, else a corrupt file.
    /// Every path that shows a warning goes through here, so two warnings
    /// never sit on top of each other.
    fn refresh_warning_badges(&self, frame: &gtk::Overlay, photo: &PhotoObject) {
        use crate::source::availability::Availability;
        let shown = photo.availability();
        let unavailable = shown == Availability::Offline;
        let missing = shown == Availability::Missing;
        let corrupt = shown == Availability::Corrupt;
        if unavailable {
            let badge = self.ensure_offline_badge(frame);
            if !badge.get_visible() {
                badge.set_visible(true);
            }
        } else if let Some(child) = find_overlay_child(frame, "offline-badge") {
            if child.get_visible() {
                child.set_visible(false);
            }
        }
        for (class, shown) in [("missing-badge", missing), ("corrupt-badge", corrupt)] {
            if shown {
                let badge = ensure_text_warning(frame, class);
                if !badge.get_visible() {
                    badge.set_visible(true);
                }
            } else if let Some(child) = find_overlay_child(frame, class) {
                if child.get_visible() {
                    child.set_visible(false);
                }
            }
        }
        // Only a reachable original can be missing; an offline drive or
        // share keeps its "!" and is never probed.
        if !unavailable {
            request_missing_check(self, photo);
        }
    }

    /// Check this tile's original again now, even if it was checked within
    /// `MISSING_RECHECK` (the window became active again, for example after
    /// a file manager deleted or restored the file).
    pub(crate) fn recheck_original(&self) {
        let Some(photo) = self.imp().photo.borrow().clone() else {
            return;
        };
        photo.set_missing_checked_at(None);
        self.refresh_warnings();
    }

    /// Re-show this tile's warnings from its photo's current state.
    fn refresh_warnings(&self) {
        let Some(photo) = self.imp().photo.borrow().clone() else {
            return;
        };
        if let Some(frame) = self.first_child().and_downcast::<gtk::Overlay>() {
            self.refresh_warning_badges(&frame, &photo);
        }
    }

    fn refresh_thumbnail_with_probe(&self, _probe_thumbnail: bool) {
        let Some(photo) = self.imp().photo.borrow().clone() else {
            return;
        };
        crate::thumbnail_trace::event(&photo.path(), "tile_refresh", "thumbnail_refresh_requested");
        if let Some(key) = photo_presentation_key(&photo) {
            folder_thumbnail_cache_remove(&key);
        }
        self.imp().visual_loaded.set(false);
        self.imp().applied_visual_key.borrow_mut().take();
        self.refresh_badges_from_model();
        self.queue_presentation_visual_async(true);
    }
}

fn find_overlay_child(frame: &gtk::Overlay, css_class: &str) -> Option<gtk::Widget> {
    let mut child = frame.first_child();
    while let Some(current) = child {
        if current.has_css_class(css_class) {
            return Some(current);
        }
        child = current.next_sibling();
    }
    None
}

/// Folder tiles are built without badges; almost no photo needs one, and
/// creating extra widgets per tile was the dominant cost of rebuilding the
/// Folder rows (~250-520 ms per column change). These helpers create a badge the
/// first time it is actually needed.
const STATUS_BAR_CLASS: &str = "thumb-status-bar";
const STATUS_ICON_SIZE: i32 = 12;
/// Tiles narrower than this get the compact marks (`thumb-compact`).
const COMPACT_BADGE_WIDTH: i32 = 140;
const COMPACT_CLASS: &str = "thumb-compact";

/// Distance of the marks from a rectangular tile's edges.
fn badge_edge_inset(frame: &gtk::Overlay) -> i32 {
    if frame.has_css_class(COMPACT_CLASS) {
        4
    } else {
        6
    }
}

/// The marks shown in a thumbnail's status bar.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct StatusMarks {
    edited: bool,
    /// 0 (unrated) to 5.
    rating: i32,
    favorite: bool,
    /// A video's length, 0 while unknown.
    clip_ms: Option<i64>,
}

impl StatusMarks {
    fn any(self) -> bool {
        self.clip_ms.is_some() || self.edited || self.rating > 0 || self.favorite
    }

    /// Which separators show: one between each pair of visible neighbours.
    fn separators(self) -> (bool, bool, bool) {
        let rated = self.rating > 0;
        (
            self.clip_ms.is_some() && (self.edited || rated || self.favorite),
            self.edited && (rated || self.favorite),
            rated && self.favorite,
        )
    }

    fn tooltip(self) -> String {
        let mut parts = Vec::new();
        if let Some(ms) = self.clip_ms {
            parts.push(match crate::clip::length_text(ms) {
                Some(length) => format!("Video, {length}"),
                None => "Video".to_owned(),
            });
        }
        if self.edited {
            parts.push("Edited".to_owned());
        }
        if self.rating > 0 {
            parts.push(format!("Rating: {} of 5", self.rating));
        }
        if self.favorite {
            parts.push("Favourite".to_owned());
        }
        parts.join(" \u{b7} ")
    }
}

#[cfg(test)]
#[test]
fn a_video_shares_the_badge_with_the_other_marks() {
    let marks = |clip_ms, edited, rating, favorite| StatusMarks {
        edited,
        rating,
        favorite,
        clip_ms,
    };
    for (marks, separators, tooltip) in [
        (marks(Some(83_000), false, 0, false), (false, false, false), "Video, 1:23"),
        (marks(Some(0), false, 0, true), (true, false, false), "Video \u{b7} Favourite"),
        (
            marks(Some(83_000), false, 3, true),
            (true, false, true),
            "Video, 1:23 \u{b7} Rating: 3 of 5 \u{b7} Favourite",
        ),
        (marks(None, true, 0, true), (false, true, false), "Edited \u{b7} Favourite"),
    ] {
        assert!(marks.any());
        assert_eq!((marks.separators(), marks.tooltip().as_str()), (separators, tooltip));
    }
    assert!(!marks(None, false, 0, false).any());
}

/// Show `marks` in the frame's status bar, building the bar on first use.
/// Writes only what changed, so rebinding a recycled tile stays cheap.
fn apply_status_marks(frame: &gtk::Overlay, marks: StatusMarks) {
    if !marks.any() {
        if let Some(bar) = find_overlay_child(frame, STATUS_BAR_CLASS) {
            if bar.get_visible() {
                bar.set_visible(false);
            }
        }
        return;
    }
    let bar = ensure_status_bar(frame);
    let (clip_sep, edited_sep, rating_sep) = marks.separators();
    let mut child = bar.first_child();
    while let Some(current) = child {
        let visible = if current.has_css_class("thumb-status-clip") {
            if let Some(length) = current.last_child().and_downcast::<gtk::Label>() {
                let text = marks.clip_ms.and_then(crate::clip::length_text);
                if length.is_visible() != text.is_some() {
                    length.set_visible(text.is_some());
                }
                if let Some(text) = text.filter(|text| *text != length.text()) {
                    length.set_text(&text);
                }
            }
            marks.clip_ms.is_some()
        } else if current.has_css_class("thumb-status-sep-clip") {
            clip_sep
        } else if current.has_css_class("thumb-status-edited") {
            marks.edited
        } else if current.has_css_class("thumb-status-sep-edited") {
            edited_sep
        } else if current.has_css_class("thumb-status-rating") {
            if marks.rating > 0 {
                if let Some(value) = current.last_child().and_downcast::<gtk::Label>() {
                    let text = marks.rating.to_string();
                    if value.text() != text {
                        value.set_text(&text);
                    }
                }
            }
            marks.rating > 0
        } else if current.has_css_class("thumb-status-sep-rating") {
            rating_sep
        } else {
            marks.favorite
        };
        if current.get_visible() != visible {
            current.set_visible(visible);
        }
        child = current.next_sibling();
    }
    let tooltip = marks.tooltip();
    if bar.tooltip_text().as_deref() != Some(tooltip.as_str()) {
        bar.set_tooltip_text(Some(&tooltip));
    }
    if !bar.get_visible() {
        bar.set_visible(true);
    }
}

fn ensure_status_bar(frame: &gtk::Overlay) -> gtk::Widget {
    if let Some(existing) = find_overlay_child(frame, STATUS_BAR_CLASS) {
        return existing;
    }
    let icon = |name: &str, class: &str| {
        let image = gtk::Image::from_icon_name(name);
        image.add_css_class(class);
        image
    };
    let separator = |class: &str| {
        let separator = gtk::Separator::new(gtk::Orientation::Vertical);
        separator.add_css_class(class);
        separator
    };

    let rating = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    rating.add_css_class("thumb-status-rating");
    rating.append(&icon("starred-symbolic", "thumb-status-star"));
    let value = gtk::Label::new(None);
    value.add_css_class("thumb-status-value");
    rating.append(&value);

    let clip = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    clip.add_css_class("thumb-status-clip");
    clip.append(&icon(
        crate::toolbar_action::icons::VIDEO,
        "thumb-status-clip-icon",
    ));
    let length = gtk::Label::new(None);
    length.add_css_class("thumb-status-value");
    clip.append(&length);

    let bar = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    bar.add_css_class(STATUS_BAR_CLASS);
    bar.set_halign(gtk::Align::End);
    bar.set_valign(gtk::Align::End);
    bar.set_margin_bottom(badge_edge_inset(frame));
    bar.set_margin_end(badge_edge_inset(frame));
    bar.append(&clip);
    bar.append(&separator("thumb-status-sep-clip"));
    bar.append(&icon("document-edit-symbolic", "thumb-status-edited"));
    bar.append(&separator("thumb-status-sep-edited"));
    bar.append(&rating);
    bar.append(&separator("thumb-status-sep-rating"));
    bar.append(&icon("emote-love-symbolic", "thumb-status-favorite"));
    bar.set_visible(false);
    frame.add_overlay(&bar);
    bar.upcast()
}

/// A top-left warning with text on normal tiles and an amber icon on
/// compact ones: `corrupt-badge` or `missing-badge`.
fn ensure_text_warning(frame: &gtk::Overlay, class: &str) -> gtk::Widget {
    if let Some(existing) = find_overlay_child(frame, class) {
        return existing;
    }
    let (icon, text, tooltip) = if class == "missing-badge" {
        (
            "image-missing-symbolic",
            "Missing",
            "Original file missing",
        )
    } else {
        (
            "dialog-warning-symbolic",
            "Corrupt",
            "Original file unreadable",
        )
    };
    let badge = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    badge.add_css_class(class);
    badge.add_css_class("thumb-text-warning");
    badge.append(&gtk::Image::from_icon_name(icon));
    badge.append(&gtk::Label::new(Some(text)));
    badge.set_halign(gtk::Align::Start);
    badge.set_valign(gtk::Align::Start);
    badge.set_margin_top(badge_edge_inset(frame));
    badge.set_margin_start(badge_edge_inset(frame));
    badge.set_tooltip_text(Some(tooltip));
    badge.set_visible(false);
    let badge = badge.upcast::<gtk::Widget>();
    show_warning_form(&badge, frame.has_css_class(COMPACT_CLASS));
    frame.add_overlay(&badge);
    badge
}

/// Show a text warning's icon (compact tiles) or its text.
fn show_warning_form(badge: &gtk::Widget, compact: bool) {
    if let Some(icon) = badge.first_child() {
        icon.set_visible(compact);
    }
    if let Some(text) = badge.last_child() {
        text.set_visible(!compact);
    }
}

/// How long a file check for the Missing badge stays valid. Checks are
/// event driven (a tile shown, rebound or refreshed for availability); there
/// is no timer, so an idle gallery does no file I/O and a restored file loses
/// its badge at the next such event after this.
const MISSING_RECHECK: std::time::Duration = std::time::Duration::from_secs(30);
/// Files checked per worker run; one run per lane at a time.
const MISSING_PROBE_BATCH: usize = 32;
/// A run that has not answered by then is set aside, so a hung share
/// cannot hold up the photos queued behind it.
const MISSING_PROBE_STALL: std::time::Duration = std::time::Duration::from_secs(2);
/// Set-aside runs whose thread is still blocked; at the cap a lane waits
/// for one to return, so a dead share cannot use up threads.
const MISSING_MAX_STUCK: usize = 4;

/// Local files and network shares (`nfs://`, `smb://`) are checked in
/// separate lanes, so a slow share never delays local photos.
#[derive(Clone, Copy, PartialEq, Eq)]
enum ProbeLane {
    Local,
    Network,
}

impl ProbeLane {
    fn of(path: &str) -> Self {
        if path.contains("://") {
            Self::Network
        } else {
            Self::Local
        }
    }
}

#[derive(Default)]
struct LaneState {
    /// Newest request last; it runs first.
    queue: Vec<i64>,
    running: bool,
    stuck: usize,
}

/// A photo waiting for a file check, with the tiles that asked for it.
struct MissingRequest {
    photo: PhotoObject,
    path: String,
    folder_id: i64,
    tiles: Vec<glib::WeakRef<SquareTile>>,
}

/// Photos waiting for a file check. Photos no tile shows any more are
/// dropped before they are checked, so fast scrolling cannot build a backlog.
#[derive(Default)]
struct MissingProbe {
    waiting: std::collections::HashMap<i64, MissingRequest>,
    local: LaneState,
    network: LaneState,
}

impl MissingProbe {
    fn lane(&mut self, lane: ProbeLane) -> &mut LaneState {
        match lane {
            ProbeLane::Local => &mut self.local,
            ProbeLane::Network => &mut self.network,
        }
    }
}

thread_local! {
    static MISSING_PROBE: RefCell<MissingProbe> = RefCell::default();
}

use crate::source::original_probe::OriginalProbe;

/// Whether `tile` still shows the photo a check was made for. The path is
/// compared too: after a library switch another photo can reuse the id.
fn tile_shows_photo(tile: &SquareTile, id: i64, path: &str) -> bool {
    tile.imp()
        .photo
        .borrow()
        .as_ref()
        .is_some_and(|photo| photo.id() == id && photo.path() == path)
}

/// Ask a worker whether `photo`'s original file still exists, unless it was
/// checked within `MISSING_RECHECK`. Never touches the disk on the GTK thread.
fn request_missing_check(tile: &SquareTile, photo: &PhotoObject) {
    if photo
        .missing_checked_at()
        .is_some_and(|checked| checked.elapsed() < MISSING_RECHECK)
    {
        return;
    }
    let path = photo.path();
    if path.is_empty() {
        return;
    }
    let id = photo.id();
    let folder_id = photo.folder_id();
    let lane = ProbeLane::of(&path);
    let queued = MISSING_PROBE.with(|probe| {
        let mut probe = probe.borrow_mut();
        // Stalled folders are shared with the Files → Missing filter
        // (`source::original_probe`): a share that hung for either is
        // skipped by both.
        if OriginalProbe::shared().folder_stalled(folder_id) {
            return false;
        }
        match probe.waiting.get_mut(&id) {
            Some(request) if request.path == path => {
                if !request.tiles.iter().any(|weak| weak.upgrade().as_ref() == Some(tile)) {
                    request.tiles.push(tile.downgrade());
                }
                false
            }
            _ => {
                probe.waiting.insert(
                    id,
                    MissingRequest {
                        photo: photo.clone(),
                        path,
                        folder_id,
                        tiles: vec![tile.downgrade()],
                    },
                );
                probe.lane(lane).queue.push(id);
                true
            }
        }
    });
    if queued {
        crate::source::original_probe::trace(|| format!("queue id={id} folder={folder_id} path={}", photo.path()));
        run_missing_probe(lane);
    }
}

/// Start the next run in `lane` if it is idle and under the stuck cap.
fn run_missing_probe(lane: ProbeLane) {
    let batch: Vec<(i64, String)> = MISSING_PROBE.with(|probe| {
        let mut probe = probe.borrow_mut();
        let state = probe.lane(lane);
        if state.running || state.stuck >= MISSING_MAX_STUCK {
            return Vec::new();
        }
        let mut batch = Vec::new();
        while batch.len() < MISSING_PROBE_BATCH {
            let Some(id) = probe.lane(lane).queue.pop() else {
                break;
            };
            let shown = probe.waiting.get(&id).is_some_and(|request| {
                ProbeLane::of(&request.path) == lane
                    // A folder whose check just hung is skipped as a whole.
                    && !OriginalProbe::shared().folder_stalled(request.folder_id)
                    && request.tiles.iter().any(|weak| {
                        weak.upgrade()
                            .is_some_and(|tile| tile_shows_photo(&tile, id, &request.path))
                    })
            });
            if shown {
                batch.push((id, probe.waiting[&id].path.clone()));
            } else if probe
                .waiting
                .get(&id)
                .is_some_and(|request| ProbeLane::of(&request.path) == lane)
            {
                probe.waiting.remove(&id);
            }
        }
        probe.lane(lane).running = !batch.is_empty();
        batch
    });
    if batch.is_empty() {
        return;
    }

    // The worker records each answer as it goes, so a run set aside by the
    // watchdog still delivers what it finished and names the file it hung on.
    let answers = std::sync::Arc::new(std::sync::Mutex::new(Vec::<(i64, bool)>::new()));
    let ids: Vec<i64> = batch.iter().map(|(id, _)| *id).collect();
    let settled = Rc::new(Cell::new(false));

    let watchdog = {
        let answers = answers.clone();
        let ids = ids.clone();
        let settled = settled.clone();
        glib::timeout_add_local_once(MISSING_PROBE_STALL, move || {
            if settled.replace(true) {
                return;
            }
            let answered = std::mem::take(&mut *answers.lock().unwrap());
            let hung = ids.get(answered.len()).copied();
            let unchecked: Vec<i64> = ids.iter().skip(answered.len() + 1).copied().collect();
            MISSING_PROBE.with(|probe| {
                let mut probe = probe.borrow_mut();
                if let Some(request) = hung.and_then(|id| probe.waiting.remove(&id)) {
                    OriginalProbe::shared().mark_stalled(request.folder_id);
                    crate::source::original_probe::trace(|| {
                        format!("stall folder={} path={}", request.folder_id, request.path)
                    });
                }
                let state = probe.lane(lane);
                state.running = false;
                state.stuck += 1;
                // Unchecked photos go back to the front of the line.
                state.queue.extend(unchecked.iter().rev());
            });
            apply_missing_answers(answered);
            run_missing_probe(lane);
        })
    };

    glib::MainContext::default().spawn_local(async move {
        let worker_answers = answers.clone();
        let finished = gtk::gio::spawn_blocking(move || {
            for (id, path) in batch {
                let exists = crate::source::file_available(&path);
                worker_answers.lock().unwrap().push((id, exists));
            }
        })
        .await
        .is_ok();
        if settled.replace(true) {
            // The watchdog already moved on; this thread is free again.
            MISSING_PROBE.with(|probe| {
                let mut probe = probe.borrow_mut();
                let state = probe.lane(lane);
                state.stuck = state.stuck.saturating_sub(1);
            });
            run_missing_probe(lane);
            return;
        }
        watchdog.remove();
        let answered = std::mem::take(&mut *answers.lock().unwrap());
        MISSING_PROBE.with(|probe| {
            let mut probe = probe.borrow_mut();
            probe.lane(lane).running = false;
            if !finished {
                // A failed run releases its photos for a later request.
                for id in &ids {
                    probe.waiting.remove(id);
                }
            }
        });
        apply_missing_answers(answered);
        run_missing_probe(lane);
    });
}

/// Store each answer on the photo and redraw the tiles that still show it.
fn apply_missing_answers(answers: Vec<(i64, bool)>) {
    let now = std::time::Instant::now();
    let finished: Vec<(MissingRequest, bool)> = MISSING_PROBE.with(|probe| {
        let mut probe = probe.borrow_mut();
        answers
            .into_iter()
            .filter_map(|(id, exists)| probe.waiting.remove(&id).map(|request| (request, exists)))
            .collect()
    });
    for (request, exists) in finished {
        let id = request.photo.id();
        crate::source::original_probe::trace(|| format!("answer id={id} exists={exists} path={}", request.path));
        request.photo.set_missing_checked_at(Some(now));
        request.photo.set_original_missing(!exists);
        for tile in request.tiles.iter().filter_map(|weak| weak.upgrade()) {
            if !tile_shows_photo(&tile, id, &request.path) {
                continue;
            }
            // A rebuilt model can show the same photo as a new object, and
            // several tiles can share one object (Photo Wall keeps a
            // measuring tile), so redraw each instead of comparing.
            if let Some(shown) = tile.imp().photo.borrow().as_ref() {
                shown.set_missing_checked_at(Some(now));
                shown.set_original_missing(!exists);
            }
            tile.refresh_warnings();
        }
    }
}

fn ensure_selection_badge(frame: &gtk::Overlay) -> gtk::Image {
    if let Some(existing) = find_overlay_child(frame, "selection-badge") {
        if let Ok(image) = existing.downcast::<gtk::Image>() {
            return image;
        }
    }
    let badge = gtk::Image::from_icon_name("object-select-symbolic");
    badge.set_pixel_size(STATUS_ICON_SIZE);
    badge.set_halign(gtk::Align::End);
    badge.set_valign(gtk::Align::Start);
    badge.set_margin_top(badge_edge_inset(frame));
    badge.set_margin_end(badge_edge_inset(frame));
    badge.add_css_class("selection-badge");
    badge.set_visible(false);
    frame.add_overlay(&badge);
    badge
}

/// Nikon RAW thumbnails can contain a letterboxed embedded preview whose
/// pixel aspect ratio does not match the camera image dimensions. GTK cannot
/// crop bars that are already part of the cached pixels, so crop the small
/// cached image before handing it to the normal Cover-rendered Picture.
///
/// `None` for a photo that is not a RAW or has no cached thumbnail.
pub(crate) fn raw_cached_thumbnail(photo: &PhotoObject) -> Option<gtk::gdk::Paintable> {
    let source_path = photo.path();
    if !crate::image_format::uses(&source_path, crate::image_format::DecoderKind::Raw) {
        return None;
    }

    let source_width = photo.width();
    let source_height = photo.height();
    if source_width <= 0 || source_height <= 0 {
        return None;
    }

    let rotation = photo.rotation().rem_euclid(360);
    let edit_recipe = photo.edit_recipe();
    if let Some(paintable) = raw_thumbnail_cache_get(&source_path, rotation, &edit_recipe) {
        return Some(paintable);
    }

    let mut request = photo_presentation_request(photo, true)?;
    request.target_short_edge = None;
    let crate::thumbnail_display::DisplayOutcome::Loaded {
        width,
        height,
        pixels,
        stand_in,
    } = crate::thumbnail_display::load_edited_display_thumbnail(
        &request,
        crate::thumbnail::DevelopMiss::Queue,
    )
    else {
        return None;
    };
    let bytes = glib::Bytes::from_owned(pixels);
    let texture = gtk::gdk::MemoryTexture::new(
        width,
        height,
        gtk::gdk::MemoryFormat::R8g8b8a8,
        &bytes,
        width as usize * 4,
    );
    let paintable: gtk::gdk::Paintable = texture.upcast();
    if !stand_in {
        raw_thumbnail_cache_insert(source_path, rotation, edit_recipe, paintable.clone());
    }
    Some(paintable)
}

fn raw_thumbnail_cache_get(path: &str, rotation: i32, recipe: &str) -> Option<gtk::gdk::Paintable> {
    RAW_THUMBNAIL_CACHE.with(|cache| {
        let mut cache = cache.borrow_mut();
        let index = cache
            .iter()
            .position(|(cached_path, cached_rotation, cached_recipe, _)| {
                cached_path == path && *cached_rotation == rotation && cached_recipe == recipe
            })?;
        let entry = cache.remove(index)?;
        let paintable = entry.3.clone();
        cache.push_back(entry);
        Some(paintable)
    })
}

fn raw_thumbnail_cache_insert(
    path: String,
    rotation: i32,
    recipe: String,
    paintable: gtk::gdk::Paintable,
) {
    RAW_THUMBNAIL_CACHE.with(|cache| {
        let mut cache = cache.borrow_mut();
        cache.retain(|(cached_path, cached_rotation, cached_recipe, _)| {
            cached_path != &path || *cached_rotation != rotation || cached_recipe != &recipe
        });
        cache.push_back((path, rotation, recipe, paintable));
        while cache.len() > RAW_THUMBNAIL_CACHE_CAPACITY {
            cache.pop_front();
        }
    });
}
