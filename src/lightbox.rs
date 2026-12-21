use std::cell::{Cell, RefCell};
use std::collections::{HashMap, VecDeque};
use std::future::Future;
use std::pin::Pin;
use std::rc::Rc;
use std::sync::{
    atomic::{AtomicBool, AtomicUsize, Ordering},
    Arc, Condvar, Mutex, OnceLock,
};
use std::task::{Context, Poll, Waker};
use std::time::{Duration, Instant};

use gtk::prelude::*;
use gtk4 as gtk;

use crate::photo_object::PhotoObject;

mod opening_transition;
use opening_transition::OpeningTransitionImage;

/// A cooperative decode used to be gated behind a single-permit Mutex, which
/// serialized every navigation: a new photo's decode thread would block on
/// the mutex until the *previous* photo's full decode finished, even though
/// that previous result was already stale and about to be discarded. That
/// made rapid navigation (arrow keys / scroll) as slow as decoding every
/// skipped photo in sequence.
///
/// A small counting semaphore keeps a handful of decodes in flight at once
/// (so we still don't spawn unbounded full-resolution RAW decodes if someone
/// holds an arrow key down) without forcing them to run one at a time.
struct DecodeSemaphore {
    available: Mutex<usize>,
    condvar: Condvar,
}

impl DecodeSemaphore {
    fn new(permits: usize) -> Self {
        Self {
            available: Mutex::new(permits),
            condvar: Condvar::new(),
        }
    }

    fn acquire_while(&self, keep_running: impl Fn() -> bool) -> Option<DecodePermit<'_>> {
        let mut available = self.available.lock().unwrap();
        while *available == 0 {
            if !keep_running() {
                return None;
            }
            let (next, _) = self
                .condvar
                .wait_timeout(available, Duration::from_millis(5))
                .unwrap();
            available = next;
        }
        if !keep_running() {
            return None;
        }
        *available -= 1;
        Some(DecodePermit { semaphore: self })
    }
}

struct DecodePermit<'a> {
    semaphore: &'a DecodeSemaphore,
}

impl Drop for DecodePermit<'_> {
    fn drop(&mut self) {
        let mut available = self.semaphore.available.lock().unwrap();
        *available += 1;
        self.semaphore.condvar.notify_one();
    }
}

const MAX_CONCURRENT_VIEWER_DECODES: usize = 3;
const VIEWER_PADDING: i32 = 0;
/// Highest magnification the continuous zoom paths allow, in native-image
/// terms. The InfoBar slider's right endpoint is this multiple of 1:1.
pub(crate) const LIGHTBOX_MAX_ZOOM_FACTOR: f64 = 2.0;
/// `applied_native_scale` sentinel: no manual zoom has been written since the
/// last reset, so any scale a control reports has to be applied. Native scales
/// are never negative, so this can never collide with a real value.
const APPLIED_SCALE_UNKNOWN: f64 = -1.0;

/// The single writer of the viewer's internal zoom state.
///
/// `applied_native_scale` records the last native-image scale the geometry path
/// applied, so a control that reports the same value again can be dropped
/// before any metadata, fit or layout work happens. Every path that changes
/// `zoom` therefore has to invalidate that record through here: a stale one
/// makes the next slider request look like a repeat and get dropped, leaving
/// the image at its old magnification while the slider shows the new one. The
/// fit-relative `zoom` can only be turned into a native scale where the fit
/// maths runs, so a change invalidates the record instead of recomputing it.
fn set_zoom_state(zoom: &Cell<f64>, applied_native_scale: &Cell<f64>, value: f64) {
    zoom.set(value);
    // Fit is the native scale 0.0 and is therefore already exact. Every other
    // value, including the reserved negative 1:1 mode, has to be recomputed by
    // the path that knows the fit scale.
    applied_native_scale.set(if value == 0.0 {
        0.0
    } else {
        APPLIED_SCALE_UNKNOWN
    });
}
static VIEWER_DECODE_GATE: OnceLock<DecodeSemaphore> = OnceLock::new();
// Per viewer pane: the load generation of its foreground decode while one is
// outstanding. Prefetch must not use decode slots while the user is waiting
// for a photo in any pane. Generations are only compared within one pane.
static VIEWER_FOREGROUND: Mutex<Vec<(crate::thumbnail::ViewerPaneId, u64)>> =
    Mutex::new(Vec::new());

/// `pane` now waits for the foreground decode of `generation`; 0 means it
/// waits for none.
fn viewer_foreground_set(pane: crate::thumbnail::ViewerPaneId, generation: u64) {
    let mut panes = VIEWER_FOREGROUND.lock().unwrap();
    panes.retain(|(owner, _)| *owner != pane);
    if generation != 0 {
        panes.push((pane, generation));
    }
}

/// The foreground decode of `generation` finished in `pane`; a newer one the
/// pane started since stays outstanding.
fn viewer_foreground_finish(pane: crate::thumbnail::ViewerPaneId, generation: u64) {
    VIEWER_FOREGROUND
        .lock()
        .unwrap()
        .retain(|entry| *entry != (pane, generation));
}

/// True while any pane waits for a foreground decode.
fn viewer_foreground_pending() -> bool {
    !VIEWER_FOREGROUND.lock().unwrap().is_empty()
}

#[derive(Clone, Debug, Eq, Hash, PartialEq)]
struct ViewerRequestKey {
    path: String,
    mtime: i64,
    size_bytes: i64,
    rotation: i32,
    edit_recipe: String,
    target_width: u32,
    target_height: u32,
    /// The photo's long edge, so effects sized in source pixels look the
    /// same at the viewer's size as in a full-size export.
    source_long_edge: u32,
}

struct ViewerDecodeResult {
    width: u32,
    height: u32,
    /// Built on the decode worker so the GTK thread never copies pixels.
    pixels: gtk::glib::Bytes,
    /// Where the pixels came from: a RAW shown from its camera JPEG because
    /// its sensor data is unsupported says so (candidate 44).
    provenance: crate::thumbnail::SourceProvenance,
}

type ViewerDecodeOutcome = Result<Arc<ViewerDecodeResult>, Arc<str>>;

struct ViewerResultSlot {
    value: Mutex<Option<ViewerDecodeOutcome>>,
    wakers: Mutex<Vec<Waker>>,
}

impl ViewerResultSlot {
    fn new() -> Arc<Self> {
        Arc::new(Self {
            value: Mutex::new(None),
            wakers: Mutex::new(Vec::new()),
        })
    }

    fn send(&self, value: ViewerDecodeOutcome) {
        *self.value.lock().unwrap() = Some(value);
        for waker in self.wakers.lock().unwrap().drain(..) {
            waker.wake();
        }
    }

    fn wait(slot: Arc<Self>) -> ViewerResultFuture {
        ViewerResultFuture { slot }
    }

    fn ready(&self) -> bool {
        self.value.lock().unwrap().is_some()
    }
}

struct ViewerResultFuture {
    slot: Arc<ViewerResultSlot>,
}

impl Future for ViewerResultFuture {
    type Output = ViewerDecodeOutcome;

    fn poll(self: Pin<&mut Self>, context: &mut Context<'_>) -> Poll<Self::Output> {
        if let Some(result) = self.slot.value.lock().unwrap().as_ref() {
            return Poll::Ready(result.clone());
        }
        self.slot
            .wakers
            .lock()
            .unwrap()
            .push(context.waker().clone());
        if let Some(result) = self.slot.value.lock().unwrap().as_ref() {
            Poll::Ready(result.clone())
        } else {
            Poll::Pending
        }
    }
}

struct ViewerRequest {
    /// Never reused; names the request that owns retained viewer pixels.
    id: u64,
    consumers: AtomicUsize,
    foreground: AtomicBool,
    result: Arc<ViewerResultSlot>,
}

impl ViewerRequest {
    fn has_consumers(&self) -> bool {
        self.consumers.load(Ordering::Acquire) != 0
    }
}

/// Tell the decoder which photo is in front of `pane` and which request owns
/// its retained full-size pixels (`None` when it is shown from a cache).
fn set_viewer_retain_front(
    pane: crate::thumbnail::ViewerPaneId,
    key_path: &str,
    mtime: i64,
    size_bytes: i64,
    owner: Option<u64>,
) {
    crate::thumbnail::viewer_retain_front(
        pane,
        key_path,
        crate::source::ViewerSourceFingerprint { mtime, size_bytes },
        owner,
    );
}

struct ViewerRequestLease {
    key: ViewerRequestKey,
    request: Arc<ViewerRequest>,
    cancelled: AtomicBool,
    released: AtomicBool,
}

impl ViewerRequestLease {
    fn new(key: ViewerRequestKey, request: Arc<ViewerRequest>, foreground: bool) -> Arc<Self> {
        request.consumers.fetch_add(1, Ordering::AcqRel);
        if foreground {
            request.foreground.store(true, Ordering::Release);
        }
        Arc::new(Self {
            key,
            request,
            cancelled: AtomicBool::new(false),
            released: AtomicBool::new(false),
        })
    }

    fn cancel(&self) {
        self.cancelled.store(true, Ordering::Release);
        self.release();
    }

    fn release(&self) {
        if !self.released.swap(true, Ordering::AcqRel) {
            if self.request.consumers.fetch_sub(1, Ordering::AcqRel) == 1
                && self.request.result.ready()
            {
                remove_finished_viewer_request(&self.key, &self.request);
            }
        }
    }

    fn cancelled(&self) -> bool {
        self.cancelled.load(Ordering::Acquire)
    }
}

enum ViewerRequestClaim {
    New,
    JoinedForeground,
    PromotedPrefetch,
}

static VIEWER_REQUESTS: OnceLock<Mutex<HashMap<ViewerRequestKey, Arc<ViewerRequest>>>> =
    OnceLock::new();

fn claim_viewer_request(
    key: &ViewerRequestKey,
    foreground: bool,
) -> (
    Arc<ViewerRequest>,
    Arc<ViewerRequestLease>,
    ViewerRequestClaim,
) {
    let requests = VIEWER_REQUESTS.get_or_init(|| Mutex::new(HashMap::new()));
    let mut requests = requests.lock().unwrap();
    if let Some(request) = requests.get(key).cloned() {
        let was_foreground = request.foreground.load(Ordering::Acquire);
        let lease = ViewerRequestLease::new(key.clone(), request.clone(), foreground);
        let claim = if foreground && !was_foreground {
            ViewerRequestClaim::PromotedPrefetch
        } else {
            ViewerRequestClaim::JoinedForeground
        };
        return (request, lease, claim);
    }
    static NEXT_VIEWER_REQUEST_ID: std::sync::atomic::AtomicU64 =
        std::sync::atomic::AtomicU64::new(1);
    let request = Arc::new(ViewerRequest {
        id: NEXT_VIEWER_REQUEST_ID.fetch_add(1, Ordering::Relaxed),
        consumers: AtomicUsize::new(0),
        foreground: AtomicBool::new(foreground),
        result: ViewerResultSlot::new(),
    });
    requests.insert(key.clone(), request.clone());
    let lease = ViewerRequestLease::new(key.clone(), request.clone(), foreground);
    (request, lease, ViewerRequestClaim::New)
}

fn finish_viewer_request(
    key: &ViewerRequestKey,
    request: &Arc<ViewerRequest>,
    result: ViewerDecodeOutcome,
) {
    request.result.send(result);
    if !request.has_consumers() {
        remove_finished_viewer_request(key, request);
    }
}

fn remove_finished_viewer_request(key: &ViewerRequestKey, request: &Arc<ViewerRequest>) {
    let requests = VIEWER_REQUESTS.get_or_init(|| Mutex::new(HashMap::new()));
    let mut requests = requests.lock().unwrap();
    if requests
        .get(key)
        .is_some_and(|current| Arc::ptr_eq(current, request))
    {
        requests.remove(key);
    }
}

type PhotoChangedHandler = Rc<RefCell<Option<Box<dyn Fn(PhotoObject)>>>>;
type OneToOneSyncHandler = Rc<RefCell<Option<Box<dyn Fn(bool)>>>>;
type ZoomSyncHandler = Rc<RefCell<Option<Box<dyn Fn(f64)>>>>;
type ContextMenuHandler = Rc<RefCell<Option<Box<dyn Fn(PhotoObject, gtk::Widget, f64, f64)>>>>;
type CollectionNavigationHandler = Rc<RefCell<Option<Box<dyn Fn(i32)>>>>;

#[derive(Clone)]
struct NativeTextureCache {
    path: String,
    mtime: i64,
    size_bytes: i64,
    rotation: i32,
    edit_recipe: String,
    texture: gtk::gdk::MemoryTexture,
}

pub(super) struct DisplayTextureCacheEntry {
    path: String,
    mtime: i64,
    size_bytes: i64,
    rotation: i32,
    edit_recipe: String,
    target_width: u32,
    target_height: u32,
    texture: gtk::gdk::MemoryTexture,
    // Approximate RGBA footprint, used by the byte budget below.
    bytes: usize,
}

pub(super) type DisplayTextureCache = Rc<RefCell<VecDeque<DisplayTextureCacheEntry>>>;

// Full-size RAW/NEF viewer decodes can be expensive. Keep enough recently
// viewed display textures in RAM that stepping back through a burst is served
// from the cache instead of decoding again.
const DISPLAY_TEXTURE_CACHE_CAPACITY: usize = 32;
// Texture memory scales with the viewport, so a pure count is unsafe on large
// displays: a 4K viewer texture is ~33 MB. Cap total cached pixels as well and
// evict least-recently-used entries past either limit. At the default window
// size a texture is ~3.5 MB, so the count limit binds first and the budget only
// protects large/zoomed viewports.
const DISPLAY_TEXTURE_CACHE_BYTE_BUDGET: usize = 256 * 1024 * 1024;

#[derive(Default)]
struct WheelNavigationState {
    pending_target: Option<usize>,
    active_direction: i32,
}

impl WheelNavigationState {
    fn begin(&mut self, direction: i32) {
        self.pending_target = None;
        self.active_direction = direction;
    }

    fn queue_step(&mut self, current: usize, direction: i32, len: usize) -> Option<usize> {
        let base = self.pending_target.unwrap_or(current);
        let target = navigation_step(base, direction, len);
        (target != base).then(|| {
            self.pending_target = Some(target);
            target
        })
    }

    fn take_pending_target(&mut self) -> Option<usize> {
        self.active_direction = 0;
        self.pending_target.take()
    }

    fn cancel(&mut self) {
        self.pending_target = None;
        self.active_direction = 0;
    }
}

fn navigation_step(current: usize, direction: i32, len: usize) -> usize {
    if direction < 0 {
        current.saturating_sub(1)
    } else if direction > 0 && len > 0 {
        (current + 1).min(len - 1)
    } else {
        current
    }
}

/// Where the viewer stands after its photos changed from `old` to `new`:
/// on the shown photo, or when that is gone on the nearest one still there
/// (the following ones first). `None` when `new` is empty.
fn surviving_position(old: &[i64], current: usize, new: &[i64]) -> Option<usize> {
    let places: std::collections::HashMap<i64, usize> =
        new.iter().enumerate().map(|(at, id)| (*id, at)).collect();
    let (before, from) = old.split_at(current.min(old.len()));
    from.iter()
        .chain(before.iter().rev())
        .find_map(|id| places.get(id).copied())
        .or((!new.is_empty()).then_some(0))
}

pub struct Lightbox {
    pub root: gtk::Overlay,
    pane: ViewerPane,
    backdrop: gtk::Box,
    photos: Rc<RefCell<Vec<PhotoObject>>>,
    index: Rc<Cell<usize>>,
    last_width: Rc<Cell<i32>>,
    last_height: Rc<Cell<i32>>,
    opening_fit_pending: Rc<Cell<bool>>,
    key_navigation_ready: Rc<Cell<bool>>,
    wheel_navigation: Rc<RefCell<WheelNavigationState>>,
    photo_changed: PhotoChangedHandler,
    // The photos being browsed, or facts about them, changed.
    photos_changed: RefCell<Option<Rc<dyn Fn()>>>,
    // Keeps the toolbar 1:1 toggle in sync when the lightbox changes the mode
    // itself (for example Ctrl+wheel leaves 1:1 for a manual zoom).
    one_to_one_sync: OneToOneSyncHandler,
    // Reports the visible photo scale in native-image terms: 0.0 is Fit,
    // 1.0 is 100% / 1:1, and values above 1.0 are magnified.
    zoom_sync: ZoomSyncHandler,
    context_menu: ContextMenuHandler,
    collection_navigation: CollectionNavigationHandler,
    // Normal user closes fade out; programmatic close() remains immediate.
    close_requested: Rc<dyn Fn()>,
    close_started: Rc<RefCell<Option<Rc<dyn Fn()>>>>,
    close_prepare: Rc<RefCell<Option<Rc<dyn Fn()>>>>,
    // A destination can finish loading behind the opaque viewer before fade.
    close_ready: Rc<RefCell<Option<Rc<dyn Fn() -> bool>>>>,
    close_generation: Rc<Cell<u64>>,
    close_in_progress: Rc<Cell<bool>>,
    // Set while the viewer fades out over the editor (`fade_out_to`).
    handoff_in_progress: Rc<Cell<bool>>,
    // Overlays above the viewer that fade with it during a handoff.
    handoff_companions: Rc<RefCell<Vec<gtk::Widget>>>,
    // Set when the viewer is a pane of a larger view (Compare Mode): user
    // close requests go here instead of closing the viewer.
    embedded_close: Rc<RefCell<Option<Rc<dyn Fn()>>>>,
    // See `Lightbox::set_photo_ready_handler`.
    photo_ready: Rc<RefCell<Option<Rc<dyn Fn()>>>>,
}

/// Duration of the viewer's close fade when the user closes it.
const CLOSE_FADE_MS: u32 = 160;

/// Duration of every fade into or out of the editor: the viewer's handoff
/// and the editor page's crossfades. Shorter than a viewer close because
/// the editor already shows the photo when the fade starts.
pub const EDITOR_FADE_MS: u32 = 80;

/// Longest the viewer (or the page under it) stays on screen waiting for
/// the editor's first frame before giving way anyway; past this the click
/// would feel ignored.
pub const HANDOFF_WAIT_LIMIT: Duration = Duration::from_millis(150);

/// Smoothstep fade lasting `duration_ms`: the opacity after `elapsed`, and
/// whether it ended.
fn close_fade_opacity(elapsed: Duration, duration_ms: u32) -> (f64, bool) {
    let progress = (elapsed.as_secs_f64() * 1000.0 / f64::from(duration_ms.max(1))).clamp(0.0, 1.0);
    let eased = progress * progress * (3.0 - 2.0 * progress);
    (1.0 - eased, progress >= 1.0)
}

fn set_raw_loading_spinner(root: &gtk::Overlay, spinning: bool) {
    let mut child = root.first_child();
    while let Some(widget) = child {
        child = widget.next_sibling();
        if widget.widget_name() == "lightbox-raw-loading-spinner" {
            if spinning {
                // Above the opening animation's picture, added after it.
                widget.insert_before(root, None::<&gtk::Widget>);
            }
            crate::photo_loading::set_active(&widget, spinning);
            return;
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub(super) struct ViewportZoomAnchor {
    old_width: i32,
    old_height: i32,
    old_h_value: f64,
    old_v_value: f64,
    old_h_lower: f64,
    old_v_lower: f64,
    old_h_page: f64,
    old_v_page: f64,
    pointer_x: f64,
    pointer_y: f64,
}

// Structural split only: included files remain in this module scope.
include!("lightbox/pane.rs");
include!("lightbox/impl.rs");
include!("lightbox/render.rs");
include!("lightbox/offline.rs");
include!("lightbox/tests.rs");

#[cfg(test)]
mod foreground_tests {
    use super::*;
    use crate::thumbnail::ViewerPaneId;

    #[test]
    fn prefetch_waits_while_any_pane_has_a_foreground_decode() {
        let a = ViewerPaneId::next();
        let b = ViewerPaneId::next();
        assert!(!viewer_foreground_pending());
        viewer_foreground_set(a, 5);
        viewer_foreground_set(b, 9);
        assert!(viewer_foreground_pending());
        // A finish for an older generation leaves the newer one pending.
        viewer_foreground_finish(a, 4);
        viewer_foreground_finish(b, 9);
        assert!(viewer_foreground_pending(), "pane a still decoding");
        viewer_foreground_finish(a, 5);
        assert!(!viewer_foreground_pending());
        // Generations are per pane: the same number in another pane is not it.
        viewer_foreground_set(a, 7);
        viewer_foreground_finish(b, 7);
        assert!(
            viewer_foreground_pending(),
            "pane b finished pane a's decode"
        );
        viewer_foreground_set(a, 0);
        assert!(!viewer_foreground_pending());
    }
}

#[cfg(test)]
#[path = "lightbox/bench_tests.rs"]
mod bench_tests;
#[cfg(test)]
#[path = "lightbox/offline_tests.rs"]
mod offline_tests;
