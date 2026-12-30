//! Whether the gallery is moving, for every thread.
//!
//! The scroll adapter (`window/scroll_motion_widgets.rs`) reports the first
//! move and the settle; each zoom animation reports its start and end. The
//! GTK thread asks how to clear recycled tiles. Background
//! workers ask whether to hold back work that only improves what is already
//! on screen, so the state must not be thread-local: a worker would read its
//! own copy, which is never set.

use std::sync::atomic::{AtomicBool, Ordering};

struct Motion {
    scrolling: AtomicBool,
    scrubbing: AtomicBool,
    zooming: AtomicBool,
    fast_drag: AtomicBool,
}

static MOTION: Motion = Motion {
    scrolling: AtomicBool::new(false),
    scrubbing: AtomicBool::new(false),
    zooming: AtomicBool::new(false),
    fast_drag: AtomicBool::new(false),
};

/// The gallery's scroll position moved; `scrub` when a scrub is under way.
/// Lasts until [`scroll_settled`].
pub(crate) fn scroll_moved(scrub: bool) {
    MOTION.scrolling.store(true, Ordering::Release);
    if scrub {
        MOTION.scrubbing.store(true, Ordering::Release);
    }
}

/// Scrolling stopped: the scroll, and any scrub, is over.
pub(crate) fn scroll_settled() {
    MOTION.fast_drag.store(false, Ordering::Release);
    MOTION.scrubbing.store(false, Ordering::Release);
    MOTION.scrolling.store(false, Ordering::Release);
}

/// Whether the gallery is scrolling. Background work that only improves
/// what is already on screen, such as rebuilding a thumbnail in the higher
/// resolution, waits until it settles; doing it while the user scrolls
/// spends the decode budget on photos that are about to leave the viewport.
pub(crate) fn scrolling() -> bool {
    MOTION.scrolling.load(Ordering::Acquire)
}

pub(super) fn set_zooming(active: bool) {
    MOTION.zooming.store(active, Ordering::Release);
}

pub(super) fn zooming() -> bool {
    MOTION.zooming.load(Ordering::Acquire)
}

pub(crate) fn set_fast_drag(active: bool) {
    MOTION.fast_drag.store(active, Ordering::Release);
}

/// Whether the user holds the scrollbar and drags it half a page or more per
/// frame. Every frame then shows new photos, and only those on screen may be
/// loaded: the gallery rebuilds two to three times as many tiles as it shows.
///
/// Not for Page Up and Page Down: there the tiles off screen are the next
/// page, and loading them ahead is what keeps it from being empty.
pub(crate) fn fast_drag() -> bool {
    MOTION.fast_drag.load(Ordering::Acquire)
}

/// Whether a recycled tile shows a blank picture (`blank_picture`) until its
/// own thumbnail arrives, instead of the placeholder.
///
/// Wheel scrolling counts as motion too: showing the placeholder on every
/// rebound All Photos tile and hiding it a moment later toggled CSS on each
/// one, and the style revalidation held a zoomed-out grid to ~79 fps on a
/// 120 Hz display (~115 fps without). The settle gives the placeholder to any
/// tile still without its own thumbnail (`refresh_visible_grid_tiles`).
pub(super) fn blanks_recycled_tiles() -> bool {
    scrolling() || MOTION.scrubbing.load(Ordering::Acquire) || zooming()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_worker_sees_the_gallery_scroll_and_settle() {
        let on_a_worker = || std::thread::spawn(scrolling).join().unwrap();
        scroll_settled();
        assert!(!on_a_worker());
        scroll_moved(false);
        assert!(on_a_worker());
        scroll_settled();
        assert!(!on_a_worker());
    }
}
