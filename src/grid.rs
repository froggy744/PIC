use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet, VecDeque};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;

use chrono::{Local, TimeZone};

use gio::prelude::*;
use glib::subclass::prelude::*;
use gtk::prelude::*;
use gtk4 as gtk;

use crate::db::{Folder, Photo};
use crate::photo_object::PhotoObject;

static FIRST_VISIBLE_THUMBNAIL_TRACE_STARTED: AtomicBool = AtomicBool::new(false);

fn trace_first_visible_thumbnail_after_paint(widget: &gtk::Widget) {
    if std::env::var_os("PIC_STARTUP_TRACE").is_none()
        || !widget.is_mapped()
        || FIRST_VISIBLE_THUMBNAIL_TRACE_STARTED.swap(true, Ordering::Relaxed)
    {
        return;
    }

    crate::startup_trace::mark("first_mapped_thumbnail_assigned", None);
    let assigned_at = Instant::now();
    let Some(native) = widget.native() else {
        return;
    };
    let Some(surface) = native.surface() else {
        return;
    };
    let painted = Rc::new(Cell::new(false));
    let painted_once = painted.clone();
    surface.frame_clock().connect_after_paint(move |_| {
        if !painted_once.replace(true) {
            crate::startup_trace::mark("first_mapped_thumbnail_after_paint", Some(assigned_at));
        }
    });
}

mod honeycomb;
mod honeycomb_raster;
mod honeycomb_surface;
#[path = "grid/masonry_layout.rs"]
mod masonry_layout;
mod metadata_index;
mod photo_wall_layout;
#[cfg(test)]
#[path = "grid/photo_drag_tests.rs"]
pub(crate) mod photo_drag_tests;
#[cfg(test)]
#[path = "grid/photo_wall_tests.rs"]
mod photo_wall_tests;

#[cfg(test)]
#[path = "grid/history_tests.rs"]
mod history_tests;

// EDIT THESE TWO VALUES to set your default thumbnail width and height.
// They are independent. Example: 180 x 120, 200 x 140, 220 x 160.
const DEFAULT_TILE_WIDTH: i32 = 180;
const DEFAULT_TILE_HEIGHT: i32 = 120;

// Existing +/- zoom remains enabled. Height scales by the same factor as the
// width change, preserving the custom shape above.
const MIN_TILE_WIDTH: i32 = 100;
const MAX_TILE_WIDTH: i32 = 470;
// Largest size the automatic ~4-per-row default may pick. The levels above
// it are reached only by zooming in, so wide monitors keep their many-column
// default instead of jumping to huge tiles.
const AUTO_DEFAULT_MAX_TILE_WIDTH: i32 = 300;
// Photo Wall, Masonry and Honeycomb stop here: their geometry and the
// Honeycomb masks do not hold up at the Grid's 3 x 3 sizes (#285).
const WALL_MAX_TILE_WIDTH: i32 = 300;

// Perceptually uniform zoom ladder. Every level is ~17% wider than the one
// before (a fixed pixel step feels huge on small thumbnails and invisible on
// large ones; ratio steps feel equal at every size). The first and last
// levels are pinned to MIN/MAX_TILE_WIDTH. All zoom input snaps to these
// levels so +/-, Ctrl+wheel and Reset always land on the same canonical
// sizes instead of drifting with the starting width.
// The top levels give a 3 x 3 page in the Grid (#285): 405 shows 3 columns
// at 1080p with the sidebar open, 470 shows 3 columns and 3 rows on a
// fullscreen 1920 x 1080 gallery.
// Only the Grid uses them; the wall layouts stop at WALL_MAX_TILE_WIDTH.
pub(crate) const ZOOM_LEVELS: [i32; 11] = [100, 117, 137, 160, 187, 219, 256, 300, 350, 405, 470];

/// The zoom levels `layout` offers: the whole ladder for the Grid, up to
/// `WALL_MAX_TILE_WIDTH` for the wall layouts.
pub(crate) fn zoom_levels(layout: PhotoLayout) -> &'static [i32] {
    if layout == PhotoLayout::Grid {
        &ZOOM_LEVELS
    } else {
        let end = ZOOM_LEVELS
            .iter()
            .position(|&level| level == WALL_MAX_TILE_WIDTH)
            .map_or(ZOOM_LEVELS.len(), |index| index + 1);
        &ZOOM_LEVELS[..end]
    }
}

/// `width` limited to the largest zoom level `layout` offers.
fn clamp_zoom_for_layout(layout: PhotoLayout, width: i32) -> i32 {
    let levels = zoom_levels(layout);
    width.clamp(levels[0], levels[levels.len() - 1])
}

/// Gallery-v2 default: render Folder mode through the shared photo GtkGridView.
///
/// This keeps photo membership independent from the current column count, so
/// zoom changes presentation geometry instead of rebuilding Folder row objects.
/// The legacy GtkListView path is retained as an emergency comparison/fallback
/// and can be enabled with PICASA_LEGACY_FOLDER_LIST=1.
pub(crate) fn sectioned_folder_view_enabled() -> bool {
    !std::env::var("PICASA_LEGACY_FOLDER_LIST").is_ok_and(|value| value == "1")
}

pub(crate) fn nearest_zoom_level(width: i32) -> i32 {
    let mut best = ZOOM_LEVELS[0];
    for level in ZOOM_LEVELS {
        if (level - width).abs() < (best - width).abs() {
            best = level;
        }
    }
    best
}

fn zoom_level_index(level: i32) -> usize {
    ZOOM_LEVELS
        .iter()
        .position(|&candidate| candidate == level)
        .unwrap_or(0)
}

pub(crate) fn next_zoom_level(width: i32) -> i32 {
    let index = zoom_level_index(nearest_zoom_level(width));
    ZOOM_LEVELS[(index + 1).min(ZOOM_LEVELS.len() - 1)]
}

pub(crate) fn prev_zoom_level(width: i32) -> i32 {
    let index = zoom_level_index(nearest_zoom_level(width));
    ZOOM_LEVELS[index.saturating_sub(1)]
}

/// Tile width that shows ~4 thumbnails per row at `surface_width`, snapped to
/// the largest ladder level that still fits 4 columns. Mirrors the column
/// math of `columns_for_width` (48px gutters, +30px per-tile allowance).
pub(crate) fn zoom_level_for_four_columns(surface_width: i32) -> i32 {
    let available = (surface_width - 48).max(200);
    let ideal = (available as f64 / 4.0 - 30.0).round() as i32;
    let ideal = ideal.clamp(MIN_TILE_WIDTH, AUTO_DEFAULT_MAX_TILE_WIDTH);
    ZOOM_LEVELS
        .iter()
        .rev()
        .copied()
        .find(|&level| level <= ideal)
        .unwrap_or(MIN_TILE_WIDTH)
}

/// Grid column count for a content `width` and `tile_width`: 48px gutters,
/// +30px per-tile allowance. The ceiling exists so absurdly narrow tiles
/// cannot appear, not to limit wide monitors: on 2K/4K surfaces the default
/// 300px tiles fill 9-11 columns, and capping below that leaves dead space.
fn grid_columns(width: i32, tile_width: i32) -> u32 {
    let available = (width - 48).max(200);
    ((available as f64) / (tile_width as f64 + 30.0))
        .floor()
        .clamp(1.0, 12.0) as u32
}

/// Cubic ease-in-out in `t ∈ [0, 1]`. Symmetric, no overshoot.
fn ease_in_out_cubic(t: f64) -> f64 {
    let t = t.clamp(0.0, 1.0);
    if t < 0.5 {
        4.0 * t * t * t
    } else {
        1.0 - (-2.0 * t + 2.0).powi(3) / 2.0
    }
}

/// In-cell start scale after GTK has already committed `to_width`.
///
/// `from_width / to_width` keeps the thumbnail's on-screen size equal to the
/// previous ladder step, so zoom-in grows in place and zoom-out shrinks in
/// place. No position interpolation — that is what makes tiles fly.
fn in_cell_zoom_start_scale(from_width: i32, to_width: i32) -> f32 {
    from_width.max(1) as f32 / to_width.max(1) as f32
}

// Pointer travel (px) required before a folder press becomes a rubberband drag
// instead of a click. Keeps double-click detection intact.
const DRAG_CLAIM_THRESHOLD: f64 = 6.0;

const RAW_THUMBNAIL_CACHE_CAPACITY: usize = 256;
// Folder scrolling must never decode or stat thumbnails from the ListView
// bind callback. Keep a modest RAM LRU of paintables that were loaded by the
// viewport loaders so recycled rows can still show an instant thumbnail while
// the user scrolls through nearby photos. Motion prefetch fills this cache off
// the GTK thread; the ListView bind itself remains RAM-only.
const FOLDER_THUMBNAIL_CACHE_CAPACITY: usize = 512;
thread_local! {
    static RAW_THUMBNAIL_CACHE: RefCell<VecDeque<(String, i32, String, gtk::gdk::Paintable)>> =
        const { RefCell::new(VecDeque::new()) };
    static FOLDER_THUMBNAIL_CACHE: RefCell<ThumbnailPaintableCache> =
        RefCell::new(ThumbnailPaintableCache::new());
    static GRID_SCRUB_ACTIVE: Cell<bool> = const { Cell::new(false) };
    static GRID_ZOOM_ANIMATION_ACTIVE: Cell<bool> = const { Cell::new(false) };
    static GALLERY_SCROLLING: Cell<bool> = const { Cell::new(false) };
    /// Short-edge size gallery thumbnails are currently decoded at; see
    /// `presentation_target_for_tile`. `None` means full cached size.
    static PRESENTATION_TARGET: Cell<Option<u32>> = const { Cell::new(None) };
}

/// Whether the gallery is currently moving.
///
/// Background work that only improves what is already on screen, such as
/// rebuilding a thumbnail in the higher resolution, waits until the gallery
/// settles. Doing it while the user scrolls spends the decode budget on
/// photos that are about to leave the viewport.
pub(crate) fn set_gallery_scrolling(active: bool) {
    GALLERY_SCROLLING.with(|flag| flag.set(active));
}

pub(crate) fn gallery_scrolling() -> bool {
    GALLERY_SCROLLING.with(Cell::get)
}

// The grid stays one Rust module for private-state compatibility, while its
// implementation is split into focused source files for maintenance.
include!("grid/tile.rs");
include!("grid/focus_mode.rs");
include!("grid/photo_drag.rs");
include!("grid/grouping.rs");
include!("grid/sectioned_folder.rs");
include!("grid/photo_wall.rs");
include!("grid/virtualization.rs");
include!("grid/presentation.rs");
include!("grid/view.rs");
include!("grid/navigation.rs");
include!("grid/selection.rs");

#[cfg(test)]
mod zoom_ladder_tests {
    use super::{
        clamp_zoom_for_layout, ease_in_out_cubic, folder_line_height, grid_columns,
        in_cell_zoom_start_scale, nearest_zoom_level, next_zoom_level, prev_zoom_level,
        zoom_level_for_four_columns, zoom_levels, PhotoLayout, DEFAULT_TILE_HEIGHT,
        DEFAULT_TILE_WIDTH, ZOOM_LEVELS,
    };

    #[test]
    fn ladder_steps_feel_uniform() {
        for pair in ZOOM_LEVELS.windows(2) {
            let ratio = pair[1] as f64 / pair[0] as f64;
            assert!(
                (1.15..=1.20).contains(&ratio),
                "step {pair:?} ratio {ratio} outside natural range"
            );
        }
    }

    #[test]
    fn stepping_from_legacy_defaults_stays_on_ladder() {
        // The old fixed default 136 and the old initial width 180 sit between
        // levels; stepping must snap onto the ladder, never reproduce them.
        assert_eq!(next_zoom_level(136), 160);
        assert_eq!(prev_zoom_level(136), 117);
        assert_eq!(next_zoom_level(180), 219);
        assert_eq!(prev_zoom_level(180), 160);
        // Ends clamp.
        assert_eq!(next_zoom_level(300), 350);
        assert_eq!(next_zoom_level(470), 470);
        assert_eq!(prev_zoom_level(100), 100);
        assert_eq!(nearest_zoom_level(136), 137);
    }

    #[test]
    fn four_column_default_fits_narrow_and_clamps_wide() {
        // 1080p with the default sidebar open (surface ~1498): exactly the
        // 4-thumbnails-per-row view at the ladder maximum.
        assert_eq!(zoom_level_for_four_columns(1498), 300);
        // 1366x768 laptop (surface ~1066): 4 columns at a smaller level.
        assert_eq!(zoom_level_for_four_columns(1066), 219);
        // Very wide surfaces clamp to the ladder maximum; the column count
        // then grows with width instead of the tile size.
        assert_eq!(zoom_level_for_four_columns(2560), 300);
        // Tiny surfaces clamp to the minimum.
        assert_eq!(zoom_level_for_four_columns(320), 100);
    }

    #[test]
    fn largest_levels_give_a_three_by_three_grid_page() {
        // #285. Fullscreen 1920 x 1080 hides the sidebar; the gallery is the
        // whole width less a scrollbar.
        let top = *ZOOM_LEVELS.last().unwrap();
        for width in [1880, 1920] {
            assert_eq!(grid_columns(width, top), 3, "fullscreen width {width}");
        }
        // Three photo rows (tile plus row spacing, filenames hidden as by
        // default) fit in the fullscreen gallery height below the toolbar.
        let tile_height =
            (DEFAULT_TILE_HEIGHT as f64 * top as f64 / DEFAULT_TILE_WIDTH as f64).round() as i32;
        assert!(3 * folder_line_height(tile_height, false) <= 1000);
        // 1080p with the sidebar open: the level below the top shows 3 columns.
        assert_eq!(grid_columns(1498, 405), 3);
        // The old maximum still shows 4 columns there, and more when wider.
        assert_eq!(grid_columns(1498, 300), 4);
        assert_eq!(grid_columns(1920, 300), 5);
    }

    #[test]
    fn wall_layouts_stop_at_the_old_maximum() {
        assert_eq!(zoom_levels(PhotoLayout::Grid), &ZOOM_LEVELS);
        for layout in [
            PhotoLayout::PhotoWall,
            PhotoLayout::Masonry,
            PhotoLayout::Honeycomb,
        ] {
            assert_eq!(zoom_levels(layout), &ZOOM_LEVELS[..8], "{layout:?}");
            assert_eq!(clamp_zoom_for_layout(layout, 470), 300, "{layout:?}");
            assert_eq!(clamp_zoom_for_layout(layout, 187), 187, "{layout:?}");
        }
        assert_eq!(clamp_zoom_for_layout(PhotoLayout::Grid, 470), 470);
    }

    #[test]
    fn ease_in_out_cubic_is_symmetric_and_bounded() {
        assert!((ease_in_out_cubic(0.0) - 0.0).abs() < 1e-9);
        assert!((ease_in_out_cubic(1.0) - 1.0).abs() < 1e-9);
        assert!((ease_in_out_cubic(0.5) - 0.5).abs() < 1e-9);
        let early = ease_in_out_cubic(0.25);
        let late = ease_in_out_cubic(0.75);
        assert!(early < 0.5 && late > 0.5);
        assert!((early + late - 1.0).abs() < 1e-9);
        assert!(early < 0.25, "ease-in should lag the linear ramp");
        assert!(late > 0.75, "ease-out should lead the linear ramp");
    }

    #[test]
    fn in_cell_start_scale_preserves_old_visual_size() {
        // Zoom in: old 160 in a 187 cell starts smaller, then grows to 1.
        let zoom_in = in_cell_zoom_start_scale(160, 187);
        assert!((zoom_in - 160.0 / 187.0).abs() < 1e-5);
        assert!(zoom_in < 1.0);
        // Zoom out: old 187 in a 160 cell starts larger (clipped), then shrinks.
        let zoom_out = in_cell_zoom_start_scale(187, 160);
        assert!((zoom_out - 187.0 / 160.0).abs() < 1e-5);
        assert!(zoom_out > 1.0);
        // One ladder step either way is ~17%, not a FLIP translation.
        assert!(zoom_in > 0.80 && zoom_out < 1.25);
    }
}

#[cfg(test)]
mod folder_stream_tests {
    use super::{
        collect_tiles, folder_chunk_size, folder_dragged_positions, folder_line_height,
        folder_navigation_scope, folder_section_plan, folder_selection_after_click,
        folder_virtual_row_matches, folder_virtual_rows, FolderCatalogEntry, FolderRowData,
        FolderRowKind, FolderTileBounds, FolderVirtualRow, GroupRange,
    };

    #[test]
    #[ignore = "requires a GTK display; run with --ignored --test-threads=1"]
    fn progressive_folder_append_keeps_existing_photo_rows() {
        use super::{gtk, FolderRowObject, Gallery, GroupMode};
        use gtk::prelude::*;

        gtk::init().unwrap();
        let gallery = Gallery::new(
            &[],
            180,
            |_| {},
            |_, _, _| {},
            |_, _, _, _| {},
            |_, _| {},
            |_| {},
        );
        gallery.group_mode.set(GroupMode::Folder);
        gallery.current_columns.set(4);
        let photos = (1..=32_i64)
            .map(|id| crate::db::Photo {
                id,
                path: format!("/probe/folder/photo-{id}.jpg"),
                folder_id: Some(1),
                folder_path: Some("/probe/folder".into()),
                taken_at: None,
                camera: None,
                aperture: None,
                lens: None,
                shutter_speed: None,
                iso: None,
                focal_length: None,
                exposure_bias: None,
                width: Some(16),
                height: Some(16),
                size_bytes: Some(1),
                mtime: Some(1),
                added_at: id,
                rotation: 0,
                edit_recipe: String::new(),
                favorite: false,
                rating: 0,
                trashed: false,
                history_caption: None,
                section: None,
                edited_at: 0,
            })
            .collect::<Vec<_>>();
        gallery.append_photos(&photos[..18]);
        let first_photo_row = gallery.folder_store.item(1).unwrap();

        gallery.append_photos(&photos[18..]);

        assert!(first_photo_row == gallery.folder_store.item(1).unwrap());
        assert_eq!(gallery.folder_store.n_items(), 9);
        let header = gallery
            .folder_store
            .item(0)
            .and_downcast::<FolderRowObject>()
            .unwrap();
        assert_eq!(header.data().count, 32);
        let last_row = gallery
            .folder_store
            .item(8)
            .and_downcast::<FolderRowObject>()
            .unwrap();
        assert_eq!(last_row.data().photo_ids, vec![29, 30, 31, 32]);
        assert_eq!(gallery.current_photos.borrow().len(), 32);
    }

    #[test]
    #[ignore = "requires a GTK display; run with --ignored --test-threads=1"]
    fn sidebar_width_changes_do_not_scroll_or_lose_the_visible_photo() {
        use super::{gtk, Gallery, GroupMode, PhotoObject};
        use glib::subclass::types::ObjectSubclassIsExt;
        use gtk::prelude::*;

        struct LegacyFolderListGuard(Option<std::ffi::OsString>);
        impl Drop for LegacyFolderListGuard {
            fn drop(&mut self) {
                if let Some(value) = self.0.take() {
                    std::env::set_var("PICASA_LEGACY_FOLDER_LIST", value);
                } else {
                    std::env::remove_var("PICASA_LEGACY_FOLDER_LIST");
                }
            }
        }

        fn settle() {
            let context = glib::MainContext::default();
            for _ in 0..30 {
                while context.pending() {
                    context.iteration(false);
                }
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
        }

        gtk::init().unwrap();
        let _legacy_folder_list =
            LegacyFolderListGuard(std::env::var_os("PICASA_LEGACY_FOLDER_LIST"));
        std::env::set_var("PICASA_LEGACY_FOLDER_LIST", "1");
        let gallery = Gallery::new(
            &[],
            148,
            |_| {},
            |_, _, _| {},
            |_, _, _, _| {},
            |_, _| {},
            |_| {},
        );
        gallery.group_mode.set(GroupMode::Folder);
        gallery.current_photos.replace(
            (1..=1200_i64)
                .map(|id| {
                    glib::Object::builder::<PhotoObject>()
                        .property("id", id)
                        .property("folder-id", 1_i64)
                        .property("original-available", true)
                        .build()
                })
                .collect(),
        );
        gallery.rebuild_group_ranges();
        gallery.rebuild_folder_rows();
        gallery.update_width(1124);
        let scroll = gtk::ScrolledWindow::builder()
            .child(&gallery.folder_root)
            .build();
        let window = gtk::Window::builder()
            .default_width(1124)
            .default_height(600)
            .child(&scroll)
            .build();
        window.present();
        settle();
        scroll.vadjustment().set_value(8000.0);
        settle();
        gallery.update_group_header_for_scroll(scroll.vadjustment().value());

        // Six columns put the centre probe between tiles. The anchor must be
        // a visible photo, never the first photo of this long folder.
        let before = gallery.photo_for_visible_folder_row().unwrap().id();
        assert!(before > 100, "deep viewport anchored to photo {before}");
        let y = scroll.vadjustment().value();
        gallery.zoom_anchor.set(Some(before));
        for width in [1135, 1157, 1184, 1217, 1246, 1273, 1246, 1124] {
            gallery.update_width(width);
            settle();
            assert_eq!(
                scroll.vadjustment().value(),
                y,
                "sidebar width {width} scrolled"
            );
            assert_eq!(
                gallery.zoom_anchor.get(),
                Some(before),
                "width-only resize consumed zoom anchor"
            );
            assert_eq!(gallery.photo_for_visible_folder_row().unwrap().id(), before);
        }

        gallery.zoom_anchor.set(None);
        for width in [1440, 1124].into_iter().cycle().take(8) {
            window.set_default_size(width, 600);
            settle();
            // Drive the gallery from GTK's real logical allocation; the
            // requested width can be clamped by the Wayland work area.
            gallery.update_width(scroll.width());
            settle();
            let after = gallery.photo_for_visible_folder_row().unwrap().id();
            assert_eq!(after, before, "column change lost anchor at width {width}");
        }
        gallery.zoom_anchor.set(Some(before));

        // An actual zoom within the same columns still updates row geometry
        // and consumes its saved anchor, even when the width is unchanged.
        gallery.tile_height.set(gallery.tile_height.get() + 10);
        gallery.update_layout(1124, true);
        assert_eq!(gallery.zoom_anchor.get(), None);
        settle();
        let after = gallery.photo_for_visible_folder_row().unwrap().id();
        assert_eq!(after, before, "zoom lost anchor");

        // Ordinary scrolling must move the logical anchor too; retaining the
        // resize anchor must never pin the viewport to an old photo.
        scroll.vadjustment().set_value(16000.0);
        settle();
        gallery.update_group_header_for_scroll(scroll.vadjustment().value());
        let scrolled = gallery.photo_for_visible_folder_row().unwrap().id();
        assert_ne!(scrolled, before);
        window.set_default_size(1440, 600);
        settle();
        gallery.update_width(scroll.width());
        settle();
        assert_eq!(
            gallery.photo_for_visible_folder_row().unwrap().id(),
            scrolled
        );

        // A second column change can arrive before GTK has allocated the first
        // rebuild. Its adjustment may transiently reset to zero (as in the
        // reported 7→6→5 transition). Never capture that transient viewport.
        gallery.update_width(1124);
        scroll.vadjustment().set_value(0.0);
        window.set_default_size(970, 600);
        settle();
        gallery.update_width(scroll.width());
        settle();
        let mut tiles = Vec::new();
        collect_tiles(gallery.folder_root.upcast_ref(), &mut tiles);
        let anchor_tile = tiles
            .into_iter()
            .find(|tile| {
                tile.is_mapped()
                    && tile.is_visible()
                    && tile.width() > 0
                    && tile.height() > 0
                    && tile
                        .imp()
                        .photo
                        .borrow()
                        .as_ref()
                        .is_some_and(|photo| photo.id() == scrolled)
            })
            .expect("overlapping column changes unrealized the anchor photo");
        let anchor_bounds = anchor_tile
            .compute_bounds(&gallery.folder_root)
            .expect("anchor photo bounds");
        assert!(
            anchor_bounds.y().abs() <= 10.0,
            "overlapping column changes lost the original anchor: photo={scrolled} bounds={anchor_bounds:?} scroll={:.1}",
            scroll.vadjustment().value(),
        );
        window.close();
    }

    #[test]
    #[ignore = "requires a GTK display; run with --ignored --test-threads=1"]
    fn folder_grid_inspector_reveal_preserves_visible_photo_row() {
        use super::{gtk, Gallery, GroupMode, PhotoObject};
        use gtk::prelude::*;

        fn settle() {
            let context = glib::MainContext::default();
            for _ in 0..24 {
                while context.pending() {
                    context.iteration(false);
                }
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
        }

        gtk::init().unwrap();
        let gallery = std::rc::Rc::new(Gallery::new(
            &[],
            148,
            |_| {},
            |_, _, _| {},
            |_, _, _, _| {},
            |_, _| {},
            |_| {},
        ));
        gallery.group_mode.set(GroupMode::Folder);
        gallery.current_photos.replace(
            (1..=1200_i64)
                .map(|id| {
                    glib::Object::builder::<PhotoObject>()
                        .property("id", id)
                        .property("folder-id", 1_i64)
                        .property("original-available", true)
                        .build()
                })
                .collect(),
        );
        gallery.rebuild_group_ranges();
        let scroll = gtk::ScrolledWindow::builder()
            .child(&gallery.folder_sectioned_root)
            .build();
        gallery.attach_sectioned_folder_scroll(&scroll);
        let window = gtk::Window::builder()
            .default_width(1224)
            .default_height(650)
            .child(&scroll)
            .build();
        window.present();
        settle();
        gallery.update_width(1224);
        settle();
        scroll.vadjustment().set_value(12000.0);
        settle();

        // Exactly the inspector path: keep the existing columns throughout
        // the native slide, commit the destination width once, then restore
        // the photo captured BEFORE the slide (never the selected-photo id).
        for width in [918, 1224, 918, 1224] {
            let anchor = gallery
                .capture_inspector_grid_anchor()
                .expect("Folder Grid must provide a visible photo anchor");
            assert!(anchor.0 > 10, "must test deep into the folder");
            window.set_default_size(width, 650);
            settle();
            gallery.update_width(width);

            // GTK allocates a resized Fixed/spacer and updates
            // GtkScrolledWindow.vadjustment.upper() on later frames.
            // A false return before the extent catches up is expected;
            // retry just like the real Properties transition does.
            let mut restored = false;
            for _ in 0..20 {
                settle();
                restored = gallery.restore_inspector_grid_anchor(anchor);
                settle();
                if restored
                    && gallery
                        .inspector_grid_anchor_error(anchor)
                        .is_some_and(|error| error.abs() <= 2.0)
                {
                    break;
                }
            }
            let displacement = gallery.inspector_grid_anchor_error(anchor);
            let adjustment = scroll.vadjustment();
            assert!(
                restored,
                "inspector width {width} never restored photo {}: requested_height={:.1} adjustment_upper={:.1} page={:.1} displacement={displacement:?}",
                anchor.0,
                gallery.sectioned_folder.total_height.get(),
                adjustment.upper(), adjustment.page_size(),
            );
            assert!(
                displacement.is_some_and(|err| err.abs() <= 2.0),
                "inspector width {width} moved photo {} by {displacement:?} pixels (upper={:.1} desired_height={:.1})",
                anchor.0,
                adjustment.upper(),
                gallery.sectioned_folder.total_height.get(),
            );
        }
        window.close();
    }

    #[test]
    fn exact_folder_row_offset_uses_header_and_photo_heights() {
        let rows = vec![
            FolderVirtualRow {
                kind: FolderRowKind::Header,
                start: 0,
                end: 0,
            },
            FolderVirtualRow {
                kind: FolderRowKind::Photos,
                start: 0,
                end: 5,
            },
            FolderVirtualRow {
                kind: FolderRowKind::Photos,
                start: 5,
                end: 10,
            },
            FolderVirtualRow {
                kind: FolderRowKind::Header,
                start: 10,
                end: 10,
            },
            FolderVirtualRow {
                kind: FolderRowKind::Photos,
                start: 10,
                end: 15,
            },
        ];

        // At tile height 88 photo rows are 100 px while headers stay at 70 px.
        // Before row 4 there are two headers and two photo rows: 70+100+100+70.
        assert_eq!(super::folder_row_offset(&rows, 4, 88, false), 340.0);
        // With the filename row visible every photo line is 24 px taller, so
        // the same rows land 48 px lower.
        assert_eq!(super::folder_row_offset(&rows, 4, 88, true), 388.0);
    }

    #[test]
    fn folder_model_rows_use_compact_headers_and_zoomed_photo_lines() {
        assert_eq!(
            super::folder_model_row_height(FolderRowKind::Header, 88, false),
            super::FOLDER_HEADER_HEIGHT
        );
        assert_eq!(
            super::folder_model_row_height(FolderRowKind::Photos, 88, false),
            100
        );
        assert_eq!(
            super::folder_model_row_height(FolderRowKind::Header, 155, false),
            super::FOLDER_HEADER_HEIGHT
        );
        assert_eq!(
            super::folder_model_row_height(FolderRowKind::Photos, 155, false),
            167
        );
        // Headers never grow for captions; photo lines carry the caption row
        // below the square thumbnail instead of shrinking it.
        assert_eq!(
            super::folder_model_row_height(FolderRowKind::Header, 88, true),
            super::FOLDER_HEADER_HEIGHT
        );
        assert_eq!(
            super::folder_model_row_height(FolderRowKind::Photos, 88, true),
            124
        );
        assert_eq!(
            super::folder_model_row_height(FolderRowKind::Photos, 155, true),
            191
        );
    }

    fn sample_ranges() -> Vec<GroupRange> {
        vec![
            GroupRange {
                start: 0,
                end: 5,
                label: "Pictures".to_string(),
                folder_id: 10,
            },
            GroupRange {
                start: 5,
                end: 18,
                label: "Drone".to_string(),
                folder_id: 11,
            },
        ]
    }

    #[test]
    fn parent_folder_with_recursive_photos_is_navigation_only() {
        let ranges = vec![GroupRange {
            start: 0,
            end: 5,
            label: "Drone Building".to_string(),
            folder_id: 274,
        }];
        let catalog = vec![
            FolderCatalogEntry {
                folder_id: 11,
                parent_id: None,
                photo_count: 5,
            },
            FolderCatalogEntry {
                folder_id: 274,
                parent_id: Some(11),
                photo_count: 5,
            },
        ];

        let plan = folder_section_plan(&ranges, &catalog, &[11, 274]);
        assert_eq!(plan.len(), 1);
        assert_eq!(plan[0].folder_id, 274);
        assert_eq!(plan[0].range_index, Some(0));
    }

    #[test]
    fn dietpi_uri_alias_navigates_by_folder_relationship_to_nested_photos() {
        let clicked = "smb://DietPi.local:445/4TBP/Work";
        let indexed = "smb://dietpi.local/4tbp/Work/Arise2014";
        assert!(!std::path::Path::new(indexed).starts_with(std::path::Path::new(clicked)));

        let scope = folder_navigation_scope(
            [
                (59, Some(11)),
                (60, Some(59)),
                (180, Some(60)),
                (28, Some(27)),
            ],
            59,
        );

        assert!(scope.contains(&59));
        assert!(scope.contains(&60));
        assert!(scope.contains(&180));
        assert!(!scope.contains(&28));
    }

    #[test]
    #[ignore = "requires a GTK display; run with --ignored --test-threads=1"]
    fn dietpi_uri_alias_scrolls_to_nested_photo_through_folder_relationships() {
        use super::{gtk, Gallery, GroupMode, PhotoObject};
        use crate::db::Folder;

        gtk::init().unwrap();
        let gallery = Gallery::new(
            &[],
            148,
            |_| {},
            |_, _, _| {},
            |_, _, _, _| {},
            |_, _| {},
            |_| {},
        );
        gallery.group_mode.set(GroupMode::Folder);
        gallery
            .current_photos
            .replace(vec![glib::Object::builder::<PhotoObject>()
                .property("id", 700_i64)
                .property("folder-id", 180_i64)
                .property("folder-path", "smb://dietpi.local/4tbp/Work/Arise2014")
                .property("original-available", true)
                .build()]);
        let folder = |id, path: &str, parent_id, photo_count| Folder {
            id,
            path: path.to_owned(),
            name: path.rsplit('/').next().unwrap().to_owned(),
            parent_id,
            imported_root: id == 59,
            watched: true,
            photo_count,
            subfolder_count: 0,
            available: true,
        };
        let folders = vec![
            folder(59, "smb://DietPi.local:445/4TBP/Work", None, 0),
            folder(60, "smb://dietpi.local/4tbp/Work", Some(59), 0),
            folder(180, "smb://dietpi.local/4tbp/Work/Arise2014", Some(60), 1),
        ];
        gallery.set_folder_catalog(&folders, &[59, 60, 180]);
        gallery.rebuild_group_ranges();
        gallery.rebuild_folder_rows();

        assert!(gallery.scroll_to_folder(59, &folders[0].path));
    }

    #[test]
    fn local_folder_navigation_includes_nested_folders_only() {
        let scope =
            folder_navigation_scope([(10, None), (11, Some(10)), (12, Some(11)), (20, None)], 10);

        assert!(scope.contains(&10));
        assert!(scope.contains(&11));
        assert!(scope.contains(&12));
        assert!(!scope.contains(&20));
    }

    #[test]
    fn filesystem_ancestors_do_not_add_gallery_headers() {
        let ranges = vec![GroupRange {
            start: 0,
            end: 5,
            label: "Drone Building".to_string(),
            folder_id: 274,
        }];
        let catalog = vec![
            FolderCatalogEntry {
                folder_id: 1,
                parent_id: None,
                photo_count: 5,
            },
            FolderCatalogEntry {
                folder_id: 11,
                parent_id: Some(1),
                photo_count: 5,
            },
            FolderCatalogEntry {
                folder_id: 274,
                parent_id: Some(11),
                photo_count: 5,
            },
        ];

        let plan = folder_section_plan(&ranges, &catalog, &[1, 11, 274]);
        assert_eq!(
            plan.iter()
                .map(|section| section.folder_id)
                .collect::<Vec<_>>(),
            vec![274]
        );
    }

    #[test]
    fn empty_parent_folder_does_not_add_blank_gallery_section() {
        let ranges = sample_ranges();
        let catalog = vec![FolderCatalogEntry {
            folder_id: 99,
            parent_id: None,
            photo_count: 0,
        }];
        let plan = folder_section_plan(&ranges, &catalog, &[99, 10, 11]);
        assert_eq!(
            plan.iter()
                .map(|section| section.folder_id)
                .collect::<Vec<_>>(),
            vec![10, 11]
        );
    }

    #[test]
    fn folder_virtual_stream_uses_one_fixed_photo_line_per_column_width() {
        let rows = folder_virtual_rows(&sample_ranges(), 3);
        assert_eq!(rows.len(), 9);
        assert_eq!(rows[0].kind, FolderRowKind::Header);
        assert_eq!((rows[1].start, rows[1].end), (0, 3));
        assert_eq!((rows[2].start, rows[2].end), (3, 5));
        assert_eq!(rows[3].kind, FolderRowKind::Header);
        assert_eq!((rows[4].start, rows[4].end), (5, 8));
        assert_eq!((rows[5].start, rows[5].end), (8, 11));
        assert_eq!((rows[6].start, rows[6].end), (11, 14));
        assert_eq!((rows[7].start, rows[7].end), (14, 17));
        assert_eq!((rows[8].start, rows[8].end), (17, 18));
    }

    #[test]
    fn folder_chunk_size_equals_columns() {
        for columns in 1..=8u32 {
            assert_eq!(folder_chunk_size(columns), columns as usize);
        }
    }

    #[test]
    fn folder_photo_line_height_is_fixed() {
        assert_eq!(folder_line_height(100, false), 112);
        assert_eq!(folder_line_height(163, false), 175);
        // The filename caption row is added under the square thumbnail, so the
        // line grows by exactly FILENAME_CAPTION_HEIGHT and never overlaps the
        // next row of squares.
        assert_eq!(folder_line_height(100, true), 136);
        assert_eq!(folder_line_height(163, true), 199);
    }

    #[test]
    fn folder_virtual_photo_lines_cover_each_range_without_gaps() {
        for columns in 1..=8u32 {
            let rows = folder_virtual_rows(&sample_ranges(), folder_chunk_size(columns));
            for range in sample_ranges() {
                let covered = rows
                    .iter()
                    .filter(|row| row.kind == FolderRowKind::Photos)
                    .filter(|row| row.start >= range.start && row.end <= range.end)
                    .flat_map(|row| row.start..row.end)
                    .collect::<Vec<_>>();
                assert_eq!(covered, (range.start..range.end).collect::<Vec<_>>());
                assert!(rows
                    .iter()
                    .filter(|row| row.kind == FolderRowKind::Photos)
                    .filter(|row| row.start >= range.start && row.end <= range.end)
                    .all(|row| row.end - row.start <= columns as usize));
            }
        }
    }

    #[test]
    fn folder_click_selection_matches_grid_semantics() {
        assert_eq!(
            folder_selection_after_click(8, &[], None, 2, false, false),
            vec![2]
        );
        assert_eq!(
            folder_selection_after_click(8, &[2], Some(2), 5, true, false),
            vec![2, 5]
        );
        assert_eq!(
            folder_selection_after_click(8, &[2], Some(2), 5, false, true),
            vec![2, 3, 4, 5]
        );
        assert_eq!(
            folder_selection_after_click(8, &[1, 3], None, 5, false, true),
            vec![5]
        );
        assert_eq!(
            folder_selection_after_click(0, &[], None, 5, false, false),
            Vec::<u32>::new()
        );
    }

    #[test]
    fn folder_drag_selection_returns_intersecting_tiles_in_model_order() {
        let tiles = vec![
            FolderTileBounds {
                position: 0,
                x: 0.0,
                y: 0.0,
                width: 100.0,
                height: 100.0,
            },
            FolderTileBounds {
                position: 1,
                x: 110.0,
                y: 0.0,
                width: 100.0,
                height: 100.0,
            },
            FolderTileBounds {
                position: 2,
                x: 0.0,
                y: 110.0,
                width: 100.0,
                height: 100.0,
            },
        ];
        assert_eq!(
            folder_dragged_positions(&tiles, (50.0, 50.0), (160.0, 160.0)),
            vec![0, 1, 2]
        );
        assert_eq!(
            folder_dragged_positions(&tiles, (250.0, 250.0), (300.0, 300.0)),
            Vec::<u32>::new()
        );
        assert_eq!(
            folder_dragged_positions(&tiles, (160.0, 0.0), (50.0, 50.0)),
            vec![0, 1]
        );
    }

    #[test]
    fn folder_drag_rectangle_handles_reverse_pointer_direction() {
        assert_eq!(
            super::folder_drag_rectangle((120.0, 90.0), (20.0, 10.0)),
            (20.0, 10.0, 100.0, 80.0)
        );
    }

    #[test]
    fn folder_section_plan_changes_presentation_without_changing_source_ranges() {
        let original = sample_ranges();
        let plan = folder_section_plan(&original, &[], &[11, 10]);

        assert_eq!(
            plan.iter()
                .map(|section| section.folder_id)
                .collect::<Vec<_>>(),
            vec![11, 10]
        );
        assert_eq!(plan[0].range_index, Some(1));
        assert_eq!(plan[1].range_index, Some(0));
        assert_eq!(
            original
                .iter()
                .map(|range| range.folder_id)
                .collect::<Vec<_>>(),
            vec![10, 11]
        );
    }

    #[test]
    fn folder_virtual_row_match_compares_identity_fields() {
        let base = FolderRowData {
            kind: FolderRowKind::Header,
            folder_id: 7,
            folder_path: "/photos".to_string(),
            label: "photos".to_string(),
            count: 3,
            start: 0,
            end: 0,
            photo_ids: Vec::new(),
        };
        assert!(folder_virtual_row_matches(&base, &base.clone()));

        let mut different_folder = base.clone();
        different_folder.folder_id = 8;
        assert!(!folder_virtual_row_matches(&base, &different_folder));

        let mut different_count = base.clone();
        different_count.count = 4;
        assert!(!folder_virtual_row_matches(&base, &different_count));

        let mut different_photos = base.clone();
        different_photos.kind = FolderRowKind::Photos;
        different_photos.start = 0;
        different_photos.end = 2;
        different_photos.photo_ids = vec![10, 11];
        let mut same_geometry_new_photos = different_photos.clone();
        same_geometry_new_photos.photo_ids = vec![10, 12];
        assert!(!folder_virtual_row_matches(
            &different_photos,
            &same_geometry_new_photos
        ));
    }
}
