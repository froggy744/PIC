//! Lifecycle of the heavy full-resolution buffers (45.8, #282).
//!
//! The developed camera frame (`develop::cache`, 290–520 MB for a 24–45 MP
//! RAW) and the viewer's Legacy1 NEF source frames exist to serve something
//! on screen: a viewer pane (the lightbox, each Compare pane) or the editor.
//! Each of those holds a [`FullResolutionUse`] while it is open. When the last
//! one ends, the buffers are released after [`IDLE_GRACE`], unless a new use
//! starts first (the editor handing back to the viewer, a Compare pane
//! reopening), so leaving and returning at once never develops again.
//! While nothing is open, no frame is kept (see [`active`]); frames
//! developed for thumbnails, export or print are never kept
//! (`develop::DevelopIntent::Background`, candidate 78). Lightweight preview
//! caches (thumbnails, viewport-sized display textures) are not managed here.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;
use std::time::Duration;

/// Buffers taken out of a cache, to be dropped off the GTK thread.
pub struct Released {
    pub bytes: usize,
    _buffers: Box<dyn Send>,
}

impl Released {
    pub fn new(buffers: impl Send + 'static, bytes: usize) -> Self {
        Self {
            bytes,
            _buffers: Box::new(buffers),
        }
    }
}

/// How long released buffers stay after the last use ends.
pub const IDLE_GRACE: Duration = Duration::from_secs(2);

/// Count of open uses and a generation that changes on every acquire, so a
/// release scheduled before a new use started never fires.
#[derive(Debug, Default)]
struct Uses {
    count: usize,
    generation: u64,
}

impl Uses {
    fn acquire(&mut self) {
        self.count += 1;
        self.generation = self.generation.wrapping_add(1);
    }

    /// End one use. `Some(generation)` when it was the last one: release
    /// once the grace has passed if `idle_since(generation)` still holds.
    fn release(&mut self) -> Option<u64> {
        self.count = self.count.saturating_sub(1);
        (self.count == 0).then_some(self.generation)
    }

    fn idle_since(&self, generation: u64) -> bool {
        self.count == 0 && self.generation == generation
    }
}

static USES: Mutex<Uses> = Mutex::new(Uses {
    count: 0,
    generation: 0,
});
/// Mirror of `USES.count` for worker threads (no lock on the hot path).
static ACTIVE: AtomicUsize = AtomicUsize::new(0);

/// True while a viewer pane or the editor is open: only then do caches keep
/// full-resolution frames.
pub fn active() -> bool {
    ACTIVE.load(Ordering::Relaxed) > 0
}

/// A viewer pane or the editor showing a photo. Dropping it ends the use.
#[must_use]
pub struct FullResolutionUse(());

impl FullResolutionUse {
    /// Start a use (GTK thread).
    pub fn acquire() -> Self {
        let mut uses = USES.lock().unwrap_or_else(|e| e.into_inner());
        uses.acquire();
        ACTIVE.store(uses.count, Ordering::Relaxed);
        crate::background_compute::foreground_changed(true);
        Self(())
    }
}

impl Drop for FullResolutionUse {
    fn drop(&mut self) {
        let idle = {
            let mut uses = USES.lock().unwrap_or_else(|e| e.into_inner());
            let idle = uses.release();
            ACTIVE.store(uses.count, Ordering::Relaxed);
            idle
        };
        if ACTIVE.load(Ordering::Relaxed) == 0 {
            crate::background_compute::foreground_changed(false);
        }
        if let Some(generation) = idle {
            // The thread-safe variant: it runs on the GTK main loop and needs
            // no ownership of the main context by the dropping thread.
            gtk4::glib::timeout_add_once(IDLE_GRACE, move || {
                if USES
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .idle_since(generation)
                {
                    release_now();
                }
            });
        }
    }
}

/// Drop every full-resolution buffer the caches hold. Buffers still in use
/// by a running render stay alive until it finishes (they are shared). The
/// memory is unmapped on a helper thread: freeing 300-500 MB stalls for tens
/// of milliseconds.
pub fn release_now() {
    let develop = crate::develop::release_cached_frames();
    let sources = crate::thumbnail::release_viewer_nef_sources();
    if std::env::var_os("PICASA_TRACE").is_some() {
        eprintln!(
            "PIC_DECODE stage=full_resolution_release develop_bytes={} nef_source_bytes={}",
            develop.bytes, sources.bytes
        );
    }
    // If the spawn fails, the buffers are dropped right here.
    let _ = std::thread::Builder::new()
        .name("full-resolution-release".to_string())
        .spawn(move || drop((develop, sources)));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn buffers_are_released_only_after_the_last_use_ends() {
        let mut uses = Uses::default();
        uses.acquire(); // viewer
        uses.acquire(); // editor opened over it
        assert_eq!(uses.release(), None, "the viewer still shows the photo");
        let idle = uses.release().expect("the last use ended");
        assert!(uses.idle_since(idle));
    }

    #[test]
    fn a_use_that_starts_within_the_grace_keeps_the_buffers() {
        // The editor closes and the viewer reopens at once: the release
        // scheduled by the editor must not fire, even after the viewer
        // closes again (its own release is scheduled then).
        let mut uses = Uses::default();
        uses.acquire();
        let first = uses.release().unwrap();
        uses.acquire();
        assert!(!uses.idle_since(first), "a new use started");
        let second = uses.release().unwrap();
        assert!(!uses.idle_since(first), "a stale release stays cancelled");
        assert!(uses.idle_since(second));
    }
}
