//! GTK adapter of gallery scroll motion ([`super::scroll_motion`]): turns
//! its answers into thumbnail queues, refreshes and timers for the All
//! Photos and Folder scrollers, and reports moves and settles to
//! [`crate::grid::motion`].

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::{Duration, Instant};

use gtk::glib;
use gtk::prelude::*;
use gtk4 as gtk;
use libadwaita as adw;

use super::scroll_motion;
use crate::grid;

/// Follow both gallery scrollers for the window's lifetime.
pub(super) fn install(
    window: &adw::ApplicationWindow,
    gallery: &Rc<grid::Gallery>,
    grid_scroll: &gtk::ScrolledWindow,
    folder_scroll: &gtk::ScrolledWindow,
) {
    install_frame_trace(window, gallery, grid_scroll, folder_scroll);
    install_all_photos(gallery, grid_scroll);
    install_folders(gallery, folder_scroll);
}

/// The gallery stopped: recycled tiles may blank again, the photo under the
/// pointer is highlighted, and the thumbnail upgrades that waited start.
fn scroll_settled() {
    grid::motion::scroll_settled();
    grid::highlight_tile_under_pointer();
    crate::thumbnail_display::request_waiting_upgrades();
}

/// The gallery moved by `delta`. Dragging the scrollbar and turning a page
/// also end the highlight under the pointer.
fn gallery_moved(scroller: Option<&gtk::ScrolledWindow>, scrubbing: bool, delta: f64, page: f64) {
    grid::motion::scroll_moved(scrubbing);
    if delta.abs() >= page * 0.5 || scroller.is_some_and(grid::scrollbar_held) {
        grid::drop_highlights();
    }
}

fn install_frame_trace(
    window: &adw::ApplicationWindow,
    gallery: &Rc<grid::Gallery>,
    grid_scroll: &gtk::ScrolledWindow,
    folder_scroll: &gtk::ScrolledWindow,
) {
    // Optional native frame-clock trace for real-gallery scroll profiling.
    // The adjustment is driven by GTK; this records presentation intervals
    // without involving screenshot or accessibility polling in the samples.
    if std::env::var_os("PIC_SCROLL_FRAME_TRACE").is_some() {
        for (source, scroller) in [("grid", &grid_scroll), ("folder", &folder_scroll)] {
            let trace_installed = Rc::new(Cell::new(false));
            let trace_installed_for_event = trace_installed.clone();
            let trace_until = Rc::new(Cell::new(None::<Instant>));
            let trace_until_for_event = trace_until.clone();
            let last_frame = Rc::new(Cell::new(None::<Instant>));
            let window_for_scroll_trace = window.clone();
            let gallery_for_scroll_trace = gallery.clone();
            let adjustment_for_scroll_trace = scroller.vadjustment();
            scroller
                .vadjustment()
                .connect_value_changed(move |_| {
                    trace_until_for_event.set(Some(Instant::now() + Duration::from_millis(250)));
                    if trace_installed_for_event.get() {
                        return;
                    }
                    let Some(clock) = window_for_scroll_trace
                        .surface()
                        .map(|surface| surface.frame_clock())
                    else {
                        return;
                    };
                    trace_installed_for_event.set(true);
                    let trace_until = trace_until_for_event.clone();
                    let last_frame = last_frame.clone();
                    let gallery_for_paint = gallery_for_scroll_trace.clone();
                    let window_for_paint = window_for_scroll_trace.clone();
                    let adjustment_for_paint = adjustment_for_scroll_trace.clone();
                    clock.connect_after_paint(move |_| {
                        let now = Instant::now();
                        let Some(until) = trace_until.get() else {
                            return;
                        };
                        if now > until {
                            last_frame.set(None);
                            return;
                        }
                        if let Some(previous) = last_frame.replace(Some(now)) {
                            // Window size and scroll position let frame pacing be
                            // compared per simulated screen size, and motion
                            // smoothness measured as pixels moved per frame.
                            eprintln!(
                                "PIC_SCROLL_FRAME source={source} layout={:?} window={}x{} value={:.1} elapsed_ms={:.3} interval_ms={:.3}",
                                gallery_for_paint.layout(),
                                window_for_paint.width(),
                                window_for_paint.height(),
                                adjustment_for_paint.value(),
                                now.duration_since(until - Duration::from_millis(250)).as_secs_f64()
                                    * 1000.0,
                                now.duration_since(previous).as_secs_f64() * 1000.0,
                            );
                        } else {
                            last_frame.set(Some(now));
                        }
                    });
                });
        }
    }
}

fn install_all_photos(gallery: &Rc<grid::Gallery>, grid_scroll: &gtk::ScrolledWindow) {
    // Non-Folder GridView (Library, Favourites, Recently Added, Albums,
    // Search) needs the same current-viewport protection as Folder mode. Fast
    // scrollbar motion can otherwise leave hundreds of stale bind requests in
    // front of the final viewport and make thumbnails appear blank until idle.
    // What All Photos does while it moves: scrub, target sampling, settle
    // and the per-frame thumbnail pump (see `window/scroll_motion.rs`).
    let grid_motion = Rc::new(RefCell::new(scroll_motion::ScrollMotion::new(
        scroll_motion::ALL_PHOTOS,
    )));
    let grid_scroll_direction = Rc::new(Cell::new(0.0_f64));
    let last_grid_scroll_y = Rc::new(Cell::new(0.0_f64));
    // The latest scrub position and page, for the settle's final target.
    let grid_scrub_latest = Rc::new(Cell::new((0.0_f64, 0.0_f64)));

    let settle_check: Rc<RefCell<Option<glib::SourceId>>> = Rc::new(RefCell::new(None));

    let grid_scroll_bar = grid_scroll.downgrade();
    let gallery_for_group_scroll = gallery.clone();
    let grid_motion_for_event = grid_motion.clone();
    let grid_scroll_direction_for_event = grid_scroll_direction.clone();
    grid_scroll
        .vadjustment()
        .connect_value_changed(move |adjustment| {
            let value = adjustment.value();
            let previous = last_grid_scroll_y.replace(value);
            let delta = value - previous;
            grid_scroll_direction_for_event.set(delta.signum());
            // A scrollbar scrub can teleport farther than GTK can realize
            // GridView children in the same frame, so a scrub queues its
            // destination from the photo model instead of waiting for widget
            // binds. Once started, every following move belongs to the same
            // drag until it settles: the final thumb movement can be much
            // smaller than the first jump.
            let page = adjustment.page_size();
            let moved = grid_motion_for_event
                .borrow_mut()
                .moved(delta, page, Instant::now());
            let spec = scroll_motion::ALL_PHOTOS;
            gallery_moved(grid_scroll_bar.upgrade().as_ref(), moved.scrubbing, delta, page);
            if moved.scrubbing {
                grid_scrub_latest.set((value, page));
            }
            if moved.sample {
                gallery_for_group_scroll.queue_grid_scroll_target_cached_tiles_async(
                    value,
                    page,
                    spec.target_tiles,
                );
            }
            if let Some(source) = settle_check.borrow_mut().take() {
                source.remove();
            }
            let ticket = moved.settle;
            let motion = grid_motion_for_event.clone();
            let latest = grid_scrub_latest.clone();
            let gallery = gallery_for_group_scroll.clone();
            let settle_slot = settle_check.clone();
            let source = glib::timeout_add_local_once(spec.settle_after, move || {
                settle_slot.borrow_mut().take();
                let Some(settled) = motion.borrow_mut().settle(ticket) else {
                    return;
                };
                if settled.after_scrub {
                    // Force the final destination once more: the thumb may
                    // have been released between two samples.
                    let (value, page) = latest.get();
                    gallery.queue_grid_scroll_target_cached_tiles_async(
                        value,
                        page,
                        spec.target_tiles,
                    );
                }
                scroll_settled();
                gallery.refresh_visible_grid_tiles();
            });
            settle_check.replace(Some(source));

            gallery_for_group_scroll.update_group_header_for_scroll(value);
        });

    let gallery_for_grid_motion_tick = gallery.clone();
    let grid_motion_for_tick = grid_motion.clone();
    crate::frame_watch::watch(grid_scroll, move |_, _| {
        let frame = grid_motion_for_tick.borrow_mut().frame(Instant::now());
        let Some(frame) = frame else {
            return glib::ControlFlow::Continue;
        };
        let spec = scroll_motion::ALL_PHOTOS;

        // During a scrub the model-derived target queued by the adjustment
        // callback is authoritative. Do NOT replace it with widget-derived
        // visibility here: GtkGridView may still expose recycled cells from
        // the previous viewport for several frames. Applying the paintables
        // the workers already finished is still required, though: during
        // fast movement a tile binds once, usually before its decode
        // completes, and the completion drain misses tiles that were recycled
        // again before the decode arrived. Re-checking visible tiles against
        // the RAM cache every frame heals exactly those tiles.
        if frame.scrubbing {
            gallery_for_grid_motion_tick
                .apply_visible_cached_paintables(grid::GalleryScroller::Photos);
        } else {
            gallery_for_grid_motion_tick.queue_visible_cached_tiles_async(
                grid::GalleryScroller::Photos,
                spec.visible_tiles,
            );
        }

        // During a scrollbar teleport all decode capacity belongs to the
        // target viewport; warming ahead resumes once GTK has had several
        // frames to rebind the destination cells.
        if frame.warm_ahead {
            gallery_for_grid_motion_tick.prefetch_cached_tiles(
                grid::GalleryScroller::Photos,
                spec.warm_tiles,
                grid_scroll_direction.get(),
            );
        }

        glib::ControlFlow::Continue
    });
}

fn install_folders(gallery: &Rc<grid::Gallery>, folder_scroll: &gtk::ScrolledWindow) {
    let gallery_for_folder_scroll = gallery.clone();
    let latest_folder_scroll_y = Rc::new(Cell::new(0.0_f64));
    // Last scroll direction, used to warm thumbnails ahead of the user rather
    // than both sides equally.
    let folder_scroll_direction = Rc::new(Cell::new(0.0_f64));
    let folder_scroll_direction_for_event = folder_scroll_direction.clone();
    // Thumbnail loading is intentionally debounced until Folder motion stops.
    // GtkListView may rebind thousands of intermediate rows during a scrollbar
    // jump; loading thumbnails from each bind is pure wasted main-thread work.
    let folder_thumbnail_debounce: Rc<RefCell<Option<glib::SourceId>>> =
        Rc::new(RefCell::new(None));
    let folder_thumbnail_debounce_for_event = folder_thumbnail_debounce.clone();
    let folder_thumbnail_prefetch: Rc<RefCell<Option<glib::SourceId>>> =
        Rc::new(RefCell::new(None));
    let folder_thumbnail_prefetch_for_event = folder_thumbnail_prefetch.clone();
    // What Folders does while it moves: scrub, target sampling, settle and
    // the per-frame thumbnail pump (see `window/scroll_motion.rs`). Only a
    // real multi-page scrollbar scrub counts; Page Up/Down does not, because
    // Folder row bind submits its own async visible request.
    let folder_motion = Rc::new(RefCell::new(scroll_motion::ScrollMotion::new(
        scroll_motion::FOLDERS,
    )));
    let folder_motion_for_event = folder_motion.clone();
    let latest_folder_scroll_y_for_tick = latest_folder_scroll_y.clone();
    let folder_vadjustment = folder_scroll.vadjustment();
    let folder_scroll_bar = folder_scroll.downgrade();
    // The settled loader paints the final viewport after motion stops. During
    // active motion, drive thumbnail work from GTK frame ticks instead of a
    // 16 ms timeout. A timeout can run before GtkListView has rebound/allocated
    // the rows for a large scrollbar jump, which warms the old viewport and
    // leaves the new one blank. The pump keeps retrying long enough for
    // recycled rows and async cache decodes to catch up.
    let gallery_for_thumbnail_motion_tick = gallery.clone();
    let folder_scroll_direction_for_tick = folder_scroll_direction.clone();
    crate::frame_watch::watch(folder_scroll, move |_, _| {
        let frame = folder_motion.borrow_mut().frame(Instant::now());
        let Some(frame) = frame else {
            return glib::ControlFlow::Continue;
        };
        let spec = scroll_motion::FOLDERS;

        // Always prioritise the tiles actually visible in the frame GTK is
        // about to paint. queue_visible... uses reserved async capacity, so
        // stale prefetch requests cannot starve a scrollbar jump.
        if frame.scrubbing {
            // The model-derived scrub target is authoritative while the thumb is
            // teleporting. GtkListView may still expose rows from the previous
            // viewport, so never let those recycled widgets replace the target
            // queue during an active direct scrub. Thumbnails the workers have
            // already finished must still be displayed: rows bind once, usually
            // before their decode completes, and the completion drain misses
            // rows recycled again mid-scrub. Applying RAM hits every frame
            // heals those rows without touching the decode queue.
            gallery_for_thumbnail_motion_tick
                .apply_visible_cached_paintables(grid::GalleryScroller::Folder);
        } else {
            gallery_for_thumbnail_motion_tick.queue_visible_cached_tiles_async(
                grid::GalleryScroller::Folder,
                spec.visible_tiles,
            );
        }

        // Scrub decode targets are frame-driven: the first sample fires in the
        // jump frame itself, then at most every `sample_every` while the drag
        // continues.
        if frame.sample {
            let page = folder_vadjustment.page_size().max(1.0);
            gallery_for_thumbnail_motion_tick.queue_folder_scroll_target_cached_tiles_async(
                latest_folder_scroll_y_for_tick.get(),
                page,
                spec.target_tiles,
            );
        }

        // Warming ahead is useful, but doing the larger offscreen scan on every
        // frame is unnecessary, so it runs on every third pump frame.
        if frame.warm_ahead {
            gallery_for_thumbnail_motion_tick.prefetch_cached_tiles(
                grid::GalleryScroller::Folder,
                spec.warm_tiles,
                folder_scroll_direction_for_tick.get(),
            );
        }

        glib::ControlFlow::Continue
    });

    folder_scroll
        .vadjustment()
        .connect_value_changed(move |adjustment| {
            let raw_scroll_y = adjustment.value();
            // GtkListView keeps its scroll anchor on device-pixel boundaries
            // (same reason the wheel path quantizes in
            // install_smooth_gallery_scroll). Fractional scrollbar-drag values
            // make GTK immediately write a rounded value back, which reads as
            // a tiny bounce at drag end. Snap to whole pixels instead; the
            // re-entrant value_changed sees an integral value and no-ops.
            let scroll_y = raw_scroll_y.round();
            if scroll_y != raw_scroll_y {
                adjustment.set_value(scroll_y);
            }
            let previous_y = latest_folder_scroll_y.replace(scroll_y);
            let direction = scroll_y - previous_y;
            if direction != 0.0 {
                folder_scroll_direction_for_event.set(direction);
            }
            // Folder bind submits its own visible-priority async request on
            // every RAM miss. That is sufficient for wheel motion and Page
            // Up/Down; only a multi-page scrollbar scrub uses model-derived
            // target preloading, sampled by the pump.
            let page_size = adjustment.page_size().max(1.0);
            let moved =
                folder_motion_for_event
                    .borrow_mut()
                    .moved(direction, page_size, Instant::now());
            gallery_moved(folder_scroll_bar.upgrade().as_ref(), moved.scrubbing, direction, page_size);

            // Keep only the cheap position bookkeeping in the raw adjustment
            // callback. Widget picking and sidebar work are throttled below so
            // wheel/touchpad/scrollbar motion cannot spend a frame walking GTK
            // widgets merely to update a visual location marker.
            gallery_for_folder_scroll.update_group_header_for_scroll(scroll_y);

            // Cancel the previous settle callback and arm a new one. Only the
            // final viewport after the settle delay gets a full visible
            // refresh; the frame pump (re-armed by every move) covers
            // wheel/touchpad motion, kinetic scrolling and scrollbar jumps
            // in between.
            if let Some(source) = folder_thumbnail_debounce_for_event.borrow_mut().take() {
                source.remove();
            }
            if let Some(source) = folder_thumbnail_prefetch_for_event.borrow_mut().take() {
                source.remove();
            }
            let ticket = moved.settle;
            let gallery_for_visible = gallery_for_folder_scroll.clone();
            let debounce_slot = folder_thumbnail_debounce_for_event.clone();
            let prefetch_slot = folder_thumbnail_prefetch_for_event.clone();
            let direction_for_settle = folder_scroll_direction_for_event.get();
            let final_scroll_y = latest_folder_scroll_y.clone();
            let final_page_size = page_size;
            let motion_for_settle = folder_motion_for_event.clone();
            let spec = scroll_motion::FOLDERS;
            let source = glib::timeout_add_local(spec.settle_after, move || {
                debounce_slot.borrow_mut().take();
                if motion_for_settle.borrow_mut().settle(ticket).is_none() {
                    return glib::ControlFlow::Break;
                }
                // End the shared motion state before the visible refresh so
                // tiles that never received their thumbnail drop the stale
                // backstop image and return to the normal placeholder state.
                scroll_settled();
                gallery_for_visible.queue_folder_scroll_target_cached_tiles_async(
                    final_scroll_y.get(),
                    final_page_size,
                    spec.target_tiles,
                );
                // Defer the visible refresh to the next main-loop pass so GTK
                // can finish this frame's post-jump anchor/allocation work
                // before tiles drop their stale backstop paintables. Unloading
                // in the same callback interleaves with the ListView's row
                // re-positioning and reads as a small bounce at drag end.
                // Queueing decodes stays inline; it does not touch widgets.
                let gallery_for_settle_refresh = gallery_for_visible.clone();
                glib::timeout_add_local_once(Duration::ZERO, move || {
                    gallery_for_settle_refresh.refresh_visible_folder_tiles();
                });

                // GtkListView can realize the last destination row a few frames
                // *after* the settle callback above. Give those newly-created
                // tiles a short visible-only catch-up window before spending
                // worker capacity on speculative ahead/behind prefetch. This is
                // deliberately additive: it never replaces queued visible work.
                let gallery_for_prefetch = gallery_for_visible.clone();
                let prefetch_slot_for_tick = prefetch_slot.clone();
                let catchup_frames = Rc::new(Cell::new(6u8));
                let catchup_frames_for_tick = catchup_frames.clone();
                let prefetch_allowance = gallery_for_prefetch.thumbnail_prefetch_allowance();
                let prefetched_total = Cell::new(0usize);
                let prefetch_source =
                    glib::timeout_add_local(Duration::from_millis(16), move || {
                        let frames_left = catchup_frames_for_tick.get();
                        if frames_left > 0 {
                            gallery_for_prefetch.refresh_visible_folder_tiles();
                            catchup_frames_for_tick.set(frames_left - 1);
                            return glib::ControlFlow::Continue;
                        }

                        let remaining = prefetch_allowance.saturating_sub(prefetched_total.get());
                        let loaded = gallery_for_prefetch.prefetch_cached_tiles(
                            grid::GalleryScroller::Folder,
                            remaining.min(24),
                            direction_for_settle,
                        );
                        prefetched_total.set(prefetched_total.get() + loaded);
                        // Stop once everything is loaded, or once this settle
                        // has prefetched what the RAM cache can hold; more
                        // would only evict its own earlier work, forever.
                        if (loaded == 0 || prefetched_total.get() >= prefetch_allowance)
                            && !gallery_for_prefetch.thumbnail_display_work_pending()
                        {
                            prefetch_slot_for_tick.borrow_mut().take();
                            glib::ControlFlow::Break
                        } else {
                            glib::ControlFlow::Continue
                        }
                    });
                prefetch_slot.replace(Some(prefetch_source));
                glib::ControlFlow::Break
            });
            folder_thumbnail_debounce_for_event.replace(Some(source));
        });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::photo_object::PhotoObject;

    fn settle(milliseconds: u64) {
        let context = glib::MainContext::default();
        let until = Instant::now() + Duration::from_millis(milliseconds);
        while Instant::now() < until {
            while context.pending() {
                context.iteration(false);
            }
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    #[test]
    #[ignore = "requires a GTK display; run with --ignored --test-threads=1"]
    fn a_wheel_scroll_ends_the_gallery_motion_in_both_galleries() {
        gtk::init().unwrap();
        let _ = adw::init();
        let gallery = Rc::new(grid::Gallery::new(
            &[],
            160,
            |_| {},
            |_, _, _| {},
            |_, _, _, _| {},
            |_, _| {},
            |_| {},
        ));
        let photos = (1..=2000_i64)
            .map(|id| {
                glib::Object::builder::<PhotoObject>()
                    .property("id", id)
                    .build()
            })
            .collect::<Vec<PhotoObject>>();
        let store = gtk::gio::ListStore::new::<PhotoObject>();
        store.extend_from_slice(&photos);
        gallery
            .root
            .set_model(Some(&gtk::NoSelection::new(Some(store))));
        let grid_scroll = gtk::ScrolledWindow::builder().child(&gallery.root).build();
        let tall = gtk::Box::builder().height_request(20_000).build();
        let folder_scroll = gtk::ScrolledWindow::builder().child(&tall).build();
        let both = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        both.set_homogeneous(true);
        both.append(&grid_scroll);
        both.append(&folder_scroll);
        let window = adw::ApplicationWindow::builder()
            .default_width(1200)
            .default_height(700)
            .content(&both)
            .build();
        window.present();
        settle(300);
        install(&window, &gallery, &grid_scroll, &folder_scroll);
        for scroller in [&grid_scroll, &folder_scroll] {
            let adjustment = scroller.vadjustment();
            adjustment.set_value(adjustment.value() + 160.0);
            assert!(grid::motion::scrolling(), "the move is not reported");
            settle(400);
            assert!(!grid::motion::scrolling(), "the wheel move never settled");
        }
        window.close();
    }
}
