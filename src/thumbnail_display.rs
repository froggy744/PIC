use std::collections::{HashSet, VecDeque};
use std::path::Path;
use std::sync::{Arc, Condvar, Mutex, OnceLock};

use crate::thumbnail::{DevelopMiss, EditedSource};

const DISPLAY_QUEUE_CAPACITY: usize = 1024;
fn display_worker_count() -> usize {
    // Thumbnail presentation reads only PIC's small local JPEG cache. On
    // modern CPUs a few extra workers substantially improve dense 8-column /
    // ~96-thumbnail Page Up/Down without touching originals or blocking GTK.
    std::thread::available_parallelism()
        .map(|count| count.get().clamp(4, 8))
        .unwrap_or(4)
}

/// More workers that only help during a fast scrollbar drag: the GTK thread
/// then waits for them, so the cores it leaves idle are free.
fn fast_drag_worker_count() -> usize {
    std::thread::available_parallelism()
        .map_or(0, |count| count.get().saturating_sub(display_worker_count()).min(4))
}

fn start_workers(queue: &Arc<Queue>) {
    for (count, fast_drag_only) in [
        (display_worker_count(), false),
        (fast_drag_worker_count(), true),
    ] {
        for _ in 0..count {
            let queue = queue.clone();
            std::thread::spawn(move || worker_loop(queue, fast_drag_only));
        }
    }
}

type Queue = (Mutex<VecDeque<DisplayRequest>>, Condvar);

static DISPLAY_QUEUE: OnceLock<Arc<Queue>> = OnceLock::new();
static DISPLAY_PENDING: OnceLock<Mutex<HashSet<String>>> = OnceLock::new();
static DISPLAY_COMPLETIONS: OnceLock<Mutex<Vec<DisplayCompletion>>> = OnceLock::new();
/// The keys last given to [`replace_visible_requests`].
static DISPLAY_VIEWPORT: Mutex<Vec<String>> = Mutex::new(Vec::new());
/// A worker finished a thumbnail; goes with `DISPLAY_PENDING`.
static DISPLAY_LOADED: Condvar = Condvar::new();

const RETRY_MISSING: std::time::Duration = std::time::Duration::from_secs(1);
const RETRY_FAILED: std::time::Duration = std::time::Duration::from_secs(30);

#[derive(Default)]
struct DisplayRetries(VecDeque<(String, std::time::Instant)>);

impl DisplayRetries {
    fn take_due(&mut self, now: std::time::Instant) -> HashSet<String> {
        let mut due = HashSet::new();
        self.0.retain(|(key, deadline)| {
            if *deadline <= now {
                due.insert(key.clone());
                false
            } else {
                true
            }
        });
        due
    }

    fn allowed(&mut self, key: &str, now: std::time::Instant) -> bool {
        !self
            .0
            .iter()
            .any(|(entry, deadline)| entry == key && *deadline > now)
    }

    /// Let photos ask at once for a thumbnail that was only missing.
    fn forget_missing(&mut self, keys: &HashSet<&str>, now: std::time::Instant) {
        self.0
            .retain(|(key, deadline)| *deadline > now + RETRY_MISSING || !keys.contains(&**key));
    }

    fn record(&mut self, key: &str, outcome: &DisplayOutcome, now: std::time::Instant) {
        self.0.retain(|(entry, _)| entry != key);
        let wait = match outcome {
            DisplayOutcome::Missing => RETRY_MISSING,
            DisplayOutcome::Failed => RETRY_FAILED,
            DisplayOutcome::Loaded { .. } => return,
        };
        self.0.push_back((
            key.to_owned(),
            now + wait,
        ));
        while self.0.len() > DISPLAY_QUEUE_CAPACITY {
            self.0.pop_front();
        }
    }
}

static DISPLAY_RETRIES: OnceLock<Mutex<DisplayRetries>> = OnceLock::new();

fn display_retry_allowed(key: &str) -> bool {
    DISPLAY_RETRIES
        .get_or_init(|| Mutex::new(DisplayRetries::default()))
        .lock()
        .map(|mut retries| retries.allowed(key, std::time::Instant::now()))
        .unwrap_or(true)
}

pub fn take_due_retry_keys() -> HashSet<String> {
    DISPLAY_RETRIES
        .get()
        .and_then(|retries| retries.lock().ok())
        .map(|mut retries| retries.take_due(std::time::Instant::now()))
        .unwrap_or_default()
}

/// A newly created preview can be displayed immediately, without waiting for a retry.
pub fn invalidate_retry(key: &str) {
    if let Some(retries) = DISPLAY_RETRIES.get() {
        if let Ok(mut retries) = retries.lock() {
            retries.0.retain(|(entry, _)| entry != key);
        }
    }
}

/// A thumbnail to rebuild at the higher quality once the gallery is still.
#[derive(Debug, Clone, PartialEq, Eq)]
struct QualityUpgrade {
    path: String,
    mtime: i64,
    size_bytes: i64,
}

/// Upgrades found while the gallery was scrolling, oldest first. Only the
/// newest matter: the older ones have most likely left the view, and are
/// found again when shown again.
static WAITING_UPGRADES: Mutex<VecDeque<QualityUpgrade>> = Mutex::new(VecDeque::new());
const MOST_WAITING_UPGRADES: usize = 256;

fn upgrade_when_settled(upgrade: QualityUpgrade) {
    // Decided under the lock: a settle clears the motion before it takes the
    // waiting list, so an upgrade is either on that list or requested here.
    if let Ok(mut waiting) = WAITING_UPGRADES.lock() {
        if crate::grid::motion::scrolling() {
            if !waiting.contains(&upgrade) {
                waiting.push_back(upgrade);
                if waiting.len() > MOST_WAITING_UPGRADES {
                    waiting.pop_front();
                }
            }
            return;
        }
    }
    request_upgrade(upgrade);
}

fn request_upgrade(upgrade: QualityUpgrade) {
    crate::thumbnail::request_quality_upgrade(
        upgrade.path,
        Some(upgrade.mtime),
        Some(upgrade.size_bytes),
    );
}

fn take_waiting_upgrades() -> VecDeque<QualityUpgrade> {
    WAITING_UPGRADES
        .lock()
        .map(|mut waiting| std::mem::take(&mut *waiting))
        .unwrap_or_default()
}

/// Request the upgrades that waited for scrolling to stop. Off the GTK
/// thread: each request checks that its original is reachable.
pub fn request_waiting_upgrades() {
    let waiting = take_waiting_upgrades();
    if waiting.is_empty() {
        return;
    }
    let _ = std::thread::Builder::new()
        .name("pic-thumbnail-upgrades".into())
        .spawn(move || waiting.into_iter().for_each(request_upgrade));
}

/// Display width assumed when the caller does not know the tile size.
pub(crate) const DEFAULT_DISPLAY_WIDTH: i32 = 1024;

#[derive(Debug, Clone)]
pub struct DisplayRequest {
    pub key: String,
    pub cached_path: String,
    pub source_path: String,
    pub mtime: i64,
    pub size_bytes: i64,
    pub rotation: i32,
    pub edit_recipe: String,
    pub source_width: i64,
    pub source_height: i64,
    pub visible_priority: bool,
    /// Width in pixels the thumbnail is shown at.
    ///
    /// A zoomed-out gallery shows hundreds of tiles at once, and rebuilding
    /// every one of them at the high resolution would stall the view for
    /// seconds. Small tiles are perfectly served by the regular thumbnail,
    /// so the requested width decides whether an upgrade is worth it.
    pub display_width: i32,
    /// Shrink the decoded thumbnail so its short edge is this many device
    /// pixels, before rotation and edits are applied.
    ///
    /// Only the photo gallery sets this. A zoomed-out gallery shows hundreds
    /// of ~100 px tiles; uploading a 640 px texture for each one made frames
    /// that received a burst of thumbnails miss their deadline. `None` keeps
    /// the cached thumbnail at full size.
    pub target_short_edge: Option<u32>,
}

#[derive(Debug)]
pub enum DisplayOutcome {
    Loaded {
        width: i32,
        height: i32,
        pixels: Vec<u8>,
        /// A RAW edit whose develop is still to come: show it, but ask
        /// again. See `thumbnail::EditedSource`.
        stand_in: bool,
    },
    Missing,
    Failed,
}

#[derive(Debug)]
pub struct DisplayCompletion {
    pub key: String,
    pub source_path: String,
    pub outcome: DisplayOutcome,
    /// The request's `target_short_edge`, so the gallery can tell whether a
    /// result was shrunk for a smaller zoom level than the current one.
    pub target_short_edge: Option<u32>,
}

pub fn presentation_key(
    cached_path: &str,
    source_path: &str,
    rotation: i32,
    edit_recipe: &str,
    source_width: i64,
    source_height: i64,
) -> String {
    let raw = crate::image_format::uses(source_path, crate::image_format::DecoderKind::Raw);
    format!(
        "{}\0rot={}\0edit={}\0raw={}\0dims={}x{}",
        cached_path,
        rotation.rem_euclid(360),
        edit_recipe,
        raw as u8,
        if raw { source_width } else { 0 },
        if raw { source_height } else { 0 }
    )
}

pub fn request_for(
    cached_path: String,
    source_path: String,
    mtime: i64,
    size_bytes: i64,
    rotation: i32,
    edit_recipe: String,
    source_width: i64,
    source_height: i64,
    visible_priority: bool,
) -> DisplayRequest {
    let key = presentation_key(
        &cached_path,
        &source_path,
        rotation,
        &edit_recipe,
        source_width,
        source_height,
    );
    DisplayRequest {
        key,
        cached_path,
        source_path,
        mtime,
        size_bytes,
        rotation,
        edit_recipe,
        source_width,
        source_height,
        visible_priority,
        display_width: DEFAULT_DISPLAY_WIDTH,
        target_short_edge: None,
    }
}

pub fn submit(request: DisplayRequest) -> bool {
    submit_with_policy(request, false)
}

/// The gallery's thumbnail of a photo, edits and rotation applied, read on
/// the calling thread from the caches only: a missing or unreadable entry
/// is `None` and never queues a develop or a regeneration.
pub fn cached_image(request: &DisplayRequest) -> Option<image::RgbaImage> {
    match load_cached_display_thumbnail(request) {
        DisplayOutcome::Loaded {
            width,
            height,
            pixels,
            ..
        } => image::RgbaImage::from_raw(width as u32, height as u32, pixels),
        DisplayOutcome::Missing | DisplayOutcome::Failed => None,
    }
}

/// Submit a visible request that represents the newest recycled Folder tile.
///
/// Folder ListView can bind the new viewport while older visible requests from
/// rows already scrolled past are still queued. Those newest tiles must not sit
/// behind stale visible work, otherwise the last visible row appears blank for
/// several frames. This path inserts at the front and, if necessary, evicts the
/// oldest queued work from the back. Already-running work is never cancelled.
pub fn submit_latest_visible(mut request: DisplayRequest) -> bool {
    request.visible_priority = true;
    submit_with_policy(request, true)
}

fn submit_with_policy(request: DisplayRequest, newest_visible_first: bool) -> bool {
    // The gallery asks for the photos on screen itself, all at once
    // (`replace_visible_requests`); a rebuilt tile may well be off screen.
    if crate::grid::motion::fast_drag() {
        crate::thumbnail_trace::event(&request.source_path, "display_submit", "left_to_fast_drag");
        return false;
    }
    if !display_retry_allowed(&request.key) {
        crate::thumbnail_trace::event(&request.source_path, "display_submit", "retry_suppressed");
        return false;
    }
    let pending = DISPLAY_PENDING.get_or_init(|| Mutex::new(HashSet::new()));
    let Ok(mut pending) = pending.lock() else {
        crate::thumbnail_trace::event(
            &request.source_path,
            "display_submit",
            "pending_lock_failed",
        );
        return false;
    };
    if !pending.insert(request.key.clone()) {
        crate::thumbnail_trace::event(&request.source_path, "display_submit", "duplicate_pending");
        return false;
    }
    // After the pending check: a worker hands in its result before it clears
    // the pending mark, so the photo is always found in one of the two.
    if waits_for_delivery(&request) {
        pending.remove(&request.key);
        crate::thumbnail_trace::event(
            &request.source_path,
            "display_submit",
            "duplicate_undelivered",
        );
        return false;
    }
    drop(pending);

    let queue = DISPLAY_QUEUE.get_or_init(|| {
        let queue = Arc::new((
            Mutex::new(VecDeque::<DisplayRequest>::new()),
            Condvar::new(),
        ));
        start_workers(&queue);
        queue
    });

    let (jobs, wake) = &**queue;
    let Ok(mut jobs) = jobs.lock() else {
        if let Ok(mut pending) = DISPLAY_PENDING
            .get_or_init(|| Mutex::new(HashSet::new()))
            .lock()
        {
            pending.remove(&request.key);
        }
        crate::thumbnail_trace::event(&request.source_path, "display_submit", "queue_lock_failed");
        return false;
    };

    let mut evicted_key = None;
    if jobs.len() >= DISPLAY_QUEUE_CAPACITY {
        if request.visible_priority {
            // Normal visible work preserves centre-out FIFO order and only
            // sacrifices background prefetch. Folder bind's newest-first path
            // is different: when the queue is entirely visible work, the tail
            // is necessarily older than the tile being bound now, so evict it.
            if let Some(index) = jobs.iter().rposition(|job| !job.visible_priority) {
                if let Some(job) = jobs.remove(index) {
                    crate::thumbnail_trace::event(
                        &job.source_path,
                        "display_submit",
                        "evicted_for_visible_request",
                    );
                    evicted_key = Some(job.key);
                }
            } else if newest_visible_first {
                if let Some(job) = jobs.pop_back() {
                    crate::thumbnail_trace::event(
                        &job.source_path,
                        "display_submit",
                        "evicted_for_newer_visible_request",
                    );
                    evicted_key = Some(job.key);
                }
            } else {
                drop(jobs);
                if let Ok(mut pending) = DISPLAY_PENDING
                    .get_or_init(|| Mutex::new(HashSet::new()))
                    .lock()
                {
                    pending.remove(&request.key);
                }
                crate::thumbnail_trace::event(
                    &request.source_path,
                    "display_submit",
                    "capacity_rejected",
                );
                return false;
            }
        } else {
            drop(jobs);
            if let Ok(mut pending) = DISPLAY_PENDING
                .get_or_init(|| Mutex::new(HashSet::new()))
                .lock()
            {
                pending.remove(&request.key);
            }
            crate::thumbnail_trace::event(
                &request.source_path,
                "display_submit",
                "capacity_rejected",
            );
            return false;
        }
    }

    let trace_uri = request.source_path.clone();
    let trace_outcome = if request.visible_priority {
        "queued_visible"
    } else {
        "queued_prefetch"
    };
    if request.visible_priority {
        if newest_visible_first {
            jobs.push_front(request);
        } else {
            let index = jobs
                .iter()
                .position(|job| !job.visible_priority)
                .unwrap_or(jobs.len());
            jobs.insert(index, request);
        }
    } else {
        jobs.push_back(request);
    }
    crate::thumbnail_trace::event(&trace_uri, "display_submit", trace_outcome);
    // Not just one: it could be a worker that only helps during a drag.
    wake.notify_all();
    drop(jobs);

    if let Some(evicted_key) = evicted_key {
        if let Ok(mut pending) = DISPLAY_PENDING
            .get_or_init(|| Mutex::new(HashSet::new()))
            .lock()
        {
            pending.remove(&evicted_key);
        }
    }
    true
}

/// Replace queued visible-priority work with the thumbnails for the viewport
/// GTK is painting *now*.
///
/// GridView/ListView can recycle hundreds of items during a scrollbar jump. If
/// every bind is allowed to leave a visible-priority request behind, old
/// viewports can fill the queue and starve the final viewport. This operation
/// drops only queued (not already-running) visible work, keeps background
/// prefetch, promotes matching background requests, and inserts the current
/// viewport in caller order.
pub fn replace_visible_requests(mut requests: Vec<DisplayRequest>) -> usize {
    if let Ok(mut viewport) = DISPLAY_VIEWPORT.lock() {
        viewport.clear();
        viewport.extend(requests.iter().map(|request| request.key.clone()));
    }
    let arrived = crate::thumbnail::retain_visible_generation_requests(&requests);
    if requests.is_empty() {
        return 0;
    }
    // Tiles ask as they are bound, before this viewport was known, and were
    // refused. Now their photos count as visible.
    if let Some(mut retries) = DISPLAY_RETRIES.get().and_then(|all| all.lock().ok()) {
        let keys = requests
            .iter()
            .filter(|request| arrived.contains(&request.source_path))
            .map(|request| request.key.as_str())
            .collect();
        retries.forget_missing(&keys, std::time::Instant::now());
    }

    for request in &mut requests {
        request.visible_priority = true;
    }

    let pending_mutex = DISPLAY_PENDING.get_or_init(|| Mutex::new(HashSet::new()));
    let Ok(mut pending) = pending_mutex.lock() else {
        return 0;
    };

    let queue = DISPLAY_QUEUE.get_or_init(|| {
        let queue = Arc::new((
            Mutex::new(VecDeque::<DisplayRequest>::new()),
            Condvar::new(),
        ));
        start_workers(&queue);
        queue
    });
    let (jobs_mutex, wake) = &**queue;
    let Ok(mut jobs) = jobs_mutex.lock() else {
        return 0;
    };

    // Remove stale visible jobs from previous viewports. Jobs already popped by
    // workers are not in this deque and remain protected by DISPLAY_PENDING.
    let mut retained = VecDeque::with_capacity(jobs.len());
    while let Some(job) = jobs.pop_front() {
        if job.visible_priority {
            crate::thumbnail_trace::event(
                &job.source_path,
                "display_queue",
                "discarded_by_viewport",
            );
            pending.remove(&job.key);
        } else {
            retained.push_back(job);
        }
    }
    *jobs = retained;

    let mut inserted = 0usize;
    for request in requests {
        if !display_retry_allowed(&request.key) {
            continue;
        }
        // A background-prefetch request for the same thumbnail can be promoted
        // instead of decoded twice.
        if let Some(index) = jobs.iter().position(|job| job.key == request.key) {
            if let Some(mut job) = jobs.remove(index) {
                job.visible_priority = true;
                jobs.insert(inserted, job);
                inserted += 1;
            }
            continue;
        }

        // If the key is still pending after stale queued work was removed, one
        // of the workers is already decoding it. Do not enqueue a duplicate.
        if pending.contains(&request.key) || waits_for_delivery(&request) {
            continue;
        }

        // Current viewport work wins over speculative prefetch when the queue
        // is full. Background jobs are discarded from the far end first.
        while jobs.len() >= DISPLAY_QUEUE_CAPACITY {
            let Some(index) = jobs.iter().rposition(|job| !job.visible_priority) else {
                break;
            };
            if let Some(evicted) = jobs.remove(index) {
                crate::thumbnail_trace::event(
                    &evicted.source_path,
                    "display_queue",
                    "evicted_for_visible_request",
                );
                pending.remove(&evicted.key);
            }
        }
        if jobs.len() >= DISPLAY_QUEUE_CAPACITY {
            break;
        }

        pending.insert(request.key.clone());
        jobs.insert(inserted, request);
        inserted += 1;
    }

    if inserted > 0 {
        wake.notify_all();
    }
    inserted
}

/// Wait until the thumbnails last given to [`replace_visible_requests`] are
/// loaded, at most until `deadline`. Returns how many are not.
pub fn wait_for_viewport(deadline: std::time::Instant) -> usize {
    let Ok(viewport) = DISPLAY_VIEWPORT.lock() else {
        return 0;
    };
    let Ok(pending) = DISPLAY_PENDING
        .get_or_init(|| Mutex::new(HashSet::new()))
        .lock()
    else {
        return 0;
    };
    // The workers need this lock for every thumbnail: go on from the first
    // one still missing instead of looking at all of them again each time.
    let mut loaded = 0;
    let wait = deadline.saturating_duration_since(std::time::Instant::now());
    DISPLAY_LOADED
        .wait_timeout_while(pending, wait, |pending| {
            while viewport.get(loaded).is_some_and(|key| !pending.contains(key)) {
                loaded += 1;
            }
            loaded < viewport.len()
        })
        .map_or(0, |(pending, _)| {
            viewport.iter().filter(|key| pending.contains(*key)).count()
        })
}

/// Thumbnails asked for that the gallery does not have yet.
pub fn pending_count() -> usize {
    let loading = DISPLAY_PENDING
        .get_or_init(|| Mutex::new(HashSet::new()))
        .lock()
        .map(|pending| pending.len())
        .unwrap_or_default();
    let undelivered = DISPLAY_COMPLETIONS
        .get_or_init(|| Mutex::new(Vec::new()))
        .lock()
        .map(|completions| completions.len())
        .unwrap_or_default();
    loading + undelivered
}

/// Whether this very thumbnail is loaded and only waits for the next frame's
/// [`take_completions`]. It is no longer pending and not in the gallery's RAM
/// cache yet, so without this check it is loaded a second time. Another size,
/// a stand-in, a quick preview or a failure does not answer the request.
fn waits_for_delivery(request: &DisplayRequest) -> bool {
    DISPLAY_COMPLETIONS
        .get_or_init(|| Mutex::new(Vec::new()))
        .lock()
        .is_ok_and(|completions| {
            completions.iter().any(|completion| {
                completion.key == request.key
                    && completion.target_short_edge == request.target_short_edge
                    && matches!(
                        completion.outcome,
                        DisplayOutcome::Loaded {
                            stand_in: false,
                            ..
                        }
                    )
            })
        })
}

/// The `target_short_edge` of a quick preview: smaller than any real one, so
/// the gallery shows it as a stand-in and keeps asking for the thumbnail.
pub const QUICK_PREVIEW_TARGET: Option<u32> = Some(1);

pub(crate) fn deliver_quick_preview(request: &DisplayRequest, image: image::RgbaImage) {
    let completion = DisplayCompletion {
        key: request.key.clone(),
        source_path: request.source_path.clone(),
        outcome: DisplayOutcome::Loaded {
            width: image.width() as i32,
            height: image.height() as i32,
            pixels: image.into_raw(),
            stand_in: true,
        },
        target_short_edge: QUICK_PREVIEW_TARGET,
    };
    if let Ok(mut completions) = DISPLAY_COMPLETIONS
        .get_or_init(|| Mutex::new(Vec::new()))
        .lock()
    {
        completions.push(completion);
    }
}

pub fn take_completions() -> Vec<DisplayCompletion> {
    DISPLAY_COMPLETIONS
        .get_or_init(|| Mutex::new(Vec::new()))
        .lock()
        .map(|mut completions| std::mem::take(&mut *completions))
        .unwrap_or_default()
}

fn worker_loop(queue: Arc<Queue>, fast_drag_only: bool) {
    loop {
        let request = {
            let (jobs, wake) = &*queue;
            let mut jobs = jobs
                .lock()
                .expect("thumbnail display queue should not be poisoned");
            while jobs.is_empty() || fast_drag_only && !crate::grid::motion::fast_drag() {
                jobs = wake
                    .wait(jobs)
                    .expect("thumbnail display queue should not be poisoned");
            }
            jobs.pop_front()
                .expect("thumbnail display queue was checked above")
        };

        crate::thumbnail_trace::event(
            &request.source_path,
            "display_worker",
            if request.visible_priority {
                "start_visible"
            } else {
                "start_prefetch"
            },
        );
        let outcome = load_display_thumbnail(&request);
        let loaded_stand_in = matches!(outcome, DisplayOutcome::Loaded { stand_in: true, .. });
        let outcome_name = match &outcome {
            DisplayOutcome::Loaded { .. } => "loaded",
            DisplayOutcome::Missing => "missing",
            DisplayOutcome::Failed => "failed",
        };
        crate::thumbnail_trace::event(&request.source_path, "display_worker", outcome_name);
        if let Ok(mut retries) = DISPLAY_RETRIES
            .get_or_init(|| Mutex::new(DisplayRetries::default()))
            .lock()
        {
            retries.record(&request.key, &outcome, std::time::Instant::now());
        }
        let completion = DisplayCompletion {
            key: request.key.clone(),
            source_path: request.source_path.clone(),
            outcome,
            target_short_edge: request.target_short_edge,
        };
        if let Ok(mut completions) = DISPLAY_COMPLETIONS
            .get_or_init(|| Mutex::new(Vec::new()))
            .lock()
        {
            completions.push(completion);
        }
        if let Ok(mut pending) = DISPLAY_PENDING
            .get_or_init(|| Mutex::new(HashSet::new()))
            .lock()
        {
            pending.remove(&request.key);
        }
        DISPLAY_LOADED.notify_all();
        // The develop may have been stored while this loaded, and the gallery
        // told before it had the stand-in. Only now can it ask again.
        if loaded_stand_in
            && !matches!(
                edited_source(&request, DevelopMiss::Leave),
                EditedSource::StandIn(_)
            )
        {
            crate::thumbnail::stand_in_ended(&request.source_path);
        }
    }
}

fn load_display_thumbnail(request: &DisplayRequest) -> DisplayOutcome {
    load_thumbnail_with_policy(request, DevelopMiss::MakeOrQueue, true)
}

/// Read from the caches only: never regenerates a miss from an original.
pub fn load_cached_display_thumbnail(request: &DisplayRequest) -> DisplayOutcome {
    load_thumbnail_with_policy(request, DevelopMiss::Leave, false)
}

/// [`load_cached_display_thumbnail`] that also gets a RAW edit's develop
/// going when it is not stored yet, as the gallery does.
pub fn load_edited_display_thumbnail(
    request: &DisplayRequest,
    miss: DevelopMiss,
) -> DisplayOutcome {
    load_thumbnail_with_policy(request, miss, false)
}

fn edited_source(request: &DisplayRequest, miss: DevelopMiss) -> EditedSource {
    crate::thumbnail::edited_source(
        &request.source_path,
        Some(request.mtime),
        Some(request.size_bytes),
        &crate::edit::EditRecipe::decode(&request.edit_recipe),
        miss,
    )
}

/// Whether the photo's thumbnail is still a stand-in; queues its develop.
pub fn awaits_develop(request: &DisplayRequest) -> bool {
    matches!(
        edited_source(request, DevelopMiss::Queue),
        EditedSource::StandIn(_)
    )
}

fn load_thumbnail_with_policy(
    request: &DisplayRequest,
    miss: DevelopMiss,
    regenerate: bool,
) -> DisplayOutcome {
    let mut recipe = crate::edit::EditRecipe::decode(&request.edit_recipe);
    let stand_in = match edited_source(request, miss) {
        EditedSource::Developed(stored, display) => {
            if let Some(outcome) = load_developed_thumbnail(request, &stored, &display) {
                return outcome;
            }
            recipe = display;
            // PIC's own file, and unreadable: have it made again.
            if regenerate && std::fs::remove_file(&stored).is_ok() {
                edited_source(request, miss);
                true
            } else {
                !regenerate
            }
        }
        EditedSource::StandIn(display) => {
            recipe = display;
            true
        }
        EditedSource::Plain => false,
    };
    // Legacy flat-layout compatibility runs on this worker, never during GTK
    // model construction or ListView binding.
    // The request already carries the deterministic sharded path.  Probe it
    // first; only fall back to the legacy flat-layout search when absent.
    // This avoids repeating compatibility lookups for every frame refresh.
    let canonical = Path::new(&request.cached_path).to_path_buf();
    let path = if canonical.is_file() {
        canonical
    } else {
        crate::thumbnail::existing_cache_path(
            &request.source_path,
            Some(request.mtime),
            Some(request.size_bytes),
        )
        .ok()
        .flatten()
        .unwrap_or(canonical)
    };
    if !path.is_file() {
        crate::thumbnail_trace::event(&request.source_path, "thumbnail_cache", "miss");
        if !regenerate {
            return DisplayOutcome::Missing;
        }
        if crate::thumbnail::known_decode_failure(&request.source_path, &path) {
            if std::env::var_os("PICASA_TRACE").is_some() {
                eprintln!(
                    "PIC_THUMBNAIL skip reason=decode_failed uri={}",
                    request.source_path
                );
            }
            return DisplayOutcome::Failed;
        }
        crate::thumbnail::request_quick_preview(request);
        crate::thumbnail::request_priority(
            request.source_path.clone(),
            Some(request.mtime),
            Some(request.size_bytes),
            request.visible_priority,
        );
        return DisplayOutcome::Missing;
    }

    crate::thumbnail_trace::event(&request.source_path, "thumbnail_cache", "hit");

    let DisplayImage {
        mut image,
        decoded_at_target,
        cached_width,
        cached_height,
    } = match open_display_image(&path, request.target_short_edge) {
        Ok(decoded) => decoded,
        Err(_error) => {
            if !regenerate {
                return DisplayOutcome::Failed;
            }
            // This is PIC's own cache file. A decode failure means the cache is
            // unusable, not that the original is corrupt. Remove it and let the
            // normal priority generator rebuild it from the source in the
            // background.
            let _ = std::fs::remove_file(path);
            crate::thumbnail::request_priority(
                request.source_path.clone(),
                Some(request.mtime),
                Some(request.size_bytes),
                request.visible_priority,
            );
            return DisplayOutcome::Failed;
        }
    };

    // The cache key does not encode quality and the cache is shared by every
    // library, so a 320 px entry left by a High quality-off library can still
    // be presented here. Keep showing it for now, but rebuild it in place when
    // the original is reachable.
    // Judge the cache file's own size, never the reduced-scale decode: a
    // shrunk decode always looks low resolution and would rebuild the
    // thumbnail from the original again and again.
    let too_small = request.display_width >= crate::grid::tile_needs_high_quality_width()
        && crate::thumbnail::thumbnail_needs_quality_upgrade(cached_width, cached_height);
    let blurry = || {
        request.display_width > 160
            && crate::thumbnail::from_tiny_nef_jpeg(
                &request.source_path,
                (cached_width, cached_height),
                Some((request.source_width.into(), request.source_height.into())),
            )
    };
    if regenerate && (too_small || blurry()) {
        upgrade_when_settled(QualityUpgrade {
            path: request.source_path.clone(),
            mtime: request.mtime,
            size_bytes: request.size_bytes,
        });
    }

    if crate::image_format::uses(&request.source_path, crate::image_format::DecoderKind::Raw) {
        image = crop_raw_cached_preview(image, request.source_width, request.source_height);
    }

    // Shrink before rotation and edits so both run on the smaller image.
    if let Some(target) = request.target_short_edge.filter(|_| !decoded_at_target) {
        image = shrink_to_short_edge(image, target);
    }

    image = crate::edit::render::apply_library_rotation(image, request.rotation);
    if !recipe.is_default() {
        let size = crate::edit::render::RenderSize {
            source_long_edge: request.source_width.max(request.source_height).max(0) as u32,
            max_edge: 0,
        };
        image = crate::edit::render::render_sized(
            image,
            0,
            &recipe,
            size,
            &mut crate::edit::render::NoObserver,
        )
        .expect("a render nobody cancels always completes");
    }

    DisplayOutcome::Loaded {
        width: image.width() as i32,
        height: image.height() as i32,
        pixels: image.into_raw(),
        stand_in,
    }
}

/// A Scene2-edited RAW (candidate 46): its stored develop, which has the
/// RAW stage, then only the display stages, as the editor and Fit do.
fn load_developed_thumbnail(
    request: &DisplayRequest,
    stored: &Path,
    recipe: &crate::edit::EditRecipe,
) -> Option<DisplayOutcome> {
    let DisplayImage {
        mut image,
        decoded_at_target,
        ..
    } = open_display_image(stored, request.target_short_edge).ok()?;
    if let Some(target) = request.target_short_edge.filter(|_| !decoded_at_target) {
        image = shrink_to_short_edge(image, target);
    }
    image = crate::edit::render::apply_library_rotation(image, request.rotation);
    let size = crate::edit::render::RenderSize {
        source_long_edge: request.source_width.max(request.source_height).max(0) as u32,
        max_edge: 0,
    };
    let image = crate::edit::render::render_sized(
        image,
        0,
        recipe,
        size,
        &mut crate::edit::render::NoObserver,
    )
    .expect("a render nobody cancels always completes");
    crate::thumbnail_trace::event(&request.source_path, "thumbnail_cache", "scene2_hit");
    Some(DisplayOutcome::Loaded {
        width: image.width() as i32,
        height: image.height() as i32,
        pixels: image.into_raw(),
        stand_in: false,
    })
}

/// Decode a cached thumbnail for display.
///
/// With a presentation target, PIC's JPEG cache files are decoded directly at
/// the smallest libjpeg-turbo DCT scale (1/8 .. 7/8) whose short edge still
/// covers the target. That is cheaper than a full decode, so zoomed-out tiles
/// arrive sooner instead of later, and the result is not resized again.
/// Anything else (no target, non-JPEG cache file, turbo failure) takes the
/// regular full decode and is shrunk afterwards.
struct DisplayImage {
    image: image::RgbaImage,
    /// Already decoded at the presentation target; no further shrink needed.
    decoded_at_target: bool,
    /// Dimensions of the cache file itself, before any reduced-scale decode.
    cached_width: u32,
    cached_height: u32,
}

fn open_display_image(path: &Path, target: Option<u32>) -> image::ImageResult<DisplayImage> {
    if let Some(target) = target {
        if let Ok(bytes) = std::fs::read(path) {
            if let (Ok((cached_width, cached_height)), Ok(image)) = (
                crate::thumbnail::jpeg_dimensions(&bytes),
                crate::thumbnail::decode_jpeg_turbo_rgba_with_target(&bytes, target, target),
            ) {
                return Ok(DisplayImage {
                    image,
                    decoded_at_target: true,
                    cached_width,
                    cached_height,
                });
            }
        }
    }
    image::open(path).map(|image| {
        let image = image.to_rgba8();
        let (cached_width, cached_height) = image.dimensions();
        DisplayImage {
            image,
            decoded_at_target: false,
            cached_width,
            cached_height,
        }
    })
}

/// Downscale `image` so its short edge is `target` pixels, keeping the aspect
/// ratio. Images whose short edge is already at or below `target` are
/// returned unchanged; this never upscales.
fn shrink_to_short_edge(image: image::RgbaImage, target: u32) -> image::RgbaImage {
    let (width, height) = image.dimensions();
    let short = width.min(height);
    if target == 0 || short <= target {
        return image;
    }
    let scale = f64::from(target) / f64::from(short);
    let new_width = ((f64::from(width) * scale).round() as u32).max(1);
    let new_height = ((f64::from(height) * scale).round() as u32).max(1);
    image::imageops::resize(
        &image,
        new_width,
        new_height,
        image::imageops::FilterType::CatmullRom,
    )
}

pub(crate) fn crop_raw_cached_preview(
    mut image: image::RgbaImage,
    source_width: i64,
    source_height: i64,
) -> image::RgbaImage {
    if source_width <= 0 || source_height <= 0 || image.width() == 0 || image.height() == 0 {
        return image;
    }

    let image_ratio = image.width() as f64 / image.height() as f64;
    let direct_ratio = source_width as f64 / source_height as f64;
    let swapped_ratio = source_height as f64 / source_width as f64;
    // EXIF orientation is already baked into the disk thumbnail. Avoid reading
    // the original RAW merely to discover whether its axes were swapped: the
    // cached preview itself tells us which sensor ratio is the plausible one.
    let direct_error = (image_ratio.ln() - direct_ratio.ln()).abs();
    let swapped_error = (image_ratio.ln() - swapped_ratio.ln()).abs();
    let target_ratio = if swapped_error < direct_error {
        swapped_ratio
    } else {
        direct_ratio
    };

    let image_width = image.width();
    let image_height = image.height();
    if image_ratio > target_ratio {
        let crop_width =
            ((image_height as f64 * target_ratio).round() as u32).clamp(1, image_width);
        let left = (image_width - crop_width) / 2;
        image = image::imageops::crop_imm(&image, left, 0, crop_width, image_height).to_image();
    } else if image_ratio < target_ratio {
        let crop_height =
            ((image_width as f64 / target_ratio).round() as u32).clamp(1, image_height);
        let top = (image_height - crop_height) / 2;
        image = image::imageops::crop_imm(&image, 0, top, image_width, crop_height).to_image();
    }
    image
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn upgrades_found_while_scrolling_wait_for_the_settle() {
        let upgrade = |n: i64| QualityUpgrade {
            path: format!("/virtual/upgrade-{n}.jpg"),
            mtime: n,
            size_bytes: 1,
        };
        take_waiting_upgrades();
        crate::grid::motion::scroll_moved(false);
        for n in [1, 2, 1] {
            upgrade_when_settled(upgrade(n));
        }
        crate::grid::motion::scroll_settled();
        assert_eq!(take_waiting_upgrades(), [upgrade(1), upgrade(2)]);
        // Still: requested at once, nothing left waiting.
        upgrade_when_settled(upgrade(3));
        assert!(take_waiting_upgrades().is_empty());
    }

    #[test]
    fn expired_preview_retry_wakes_display_without_navigation() {
        let now = std::time::Instant::now();
        let mut retries = DisplayRetries::default();
        retries.record("visible", &DisplayOutcome::Missing, now);
        retries.record("other", &DisplayOutcome::Failed, now);
        assert!(retries.take_due(now).is_empty());
        assert_eq!(
            retries.take_due(now + std::time::Duration::from_secs(1)),
            HashSet::from(["visible".to_owned()])
        );
        assert!(retries
            .take_due(now + std::time::Duration::from_secs(1))
            .is_empty());
        assert!(!retries.allowed("other", now));
    }

    /// A tile asks as it is bound, before its viewport is known, and is
    /// refused. That must not keep it waiting once the viewport is known.
    #[test]
    fn a_photo_new_in_the_viewport_does_not_wait_for_its_retry() {
        let request = |name: &str| {
            let (cached, source) = (format!("/absent/{name}-thumb"), format!("/absent/{name}"));
            request_for(cached, source, 1, 1, 0, String::new(), 40, 30, true)
        };
        let refused = |name: &str, outcome: DisplayOutcome| {
            DISPLAY_RETRIES
                .get_or_init(|| Mutex::new(DisplayRetries::default()))
                .lock()
                .unwrap()
                .record(&request(name).key, &outcome, std::time::Instant::now());
        };
        replace_visible_requests(vec![request("before.jpg")]);
        refused("coming.jpg", DisplayOutcome::Missing);
        refused("broken.jpg", DisplayOutcome::Failed);
        let viewport = || vec![request("coming.jpg"), request("broken.jpg")];
        assert_eq!(replace_visible_requests(viewport()), 1);
        assert!(!display_retry_allowed(&request("broken.jpg").key));
        // Still there: now the wait counts.
        refused("coming.jpg", DisplayOutcome::Missing);
        assert_eq!(replace_visible_requests(viewport()), 0);
    }

    #[test]
    fn a_frame_waits_for_its_thumbnails_but_not_past_the_deadline() {
        use std::time::{Duration, Instant};
        let key = "a-frame-waits".to_owned();
        let pending = || {
            DISPLAY_PENDING
                .get_or_init(|| Mutex::new(HashSet::new()))
                .lock()
                .unwrap()
        };
        pending().insert(key.clone());
        *DISPLAY_VIEWPORT.lock().unwrap() = vec![key.clone(), "loaded-already".into()];
        assert_eq!(wait_for_viewport(Instant::now() + Duration::from_millis(5)), 1);

        let started = Instant::now();
        let worker = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(20));
            pending().remove(&key);
            DISPLAY_LOADED.notify_all();
        });
        assert_eq!(wait_for_viewport(started + Duration::from_secs(20)), 0);
        assert!(started.elapsed() < Duration::from_secs(10));
        worker.join().unwrap();
        DISPLAY_VIEWPORT.lock().unwrap().clear();
    }

    /// A rebuilt tile may well be off screen. During a fast drag its request
    /// took a worker from a photo the frame was waiting for.
    #[test]
    fn a_fast_drag_loads_only_the_photos_on_screen() {
        let request = |name: &str| {
            let (cached, source) = (format!("/absent/{name}-thumb"), format!("/absent/{name}.jpg"));
            request_for(cached, source, 1, 1, 0, String::new(), 40, 30, true)
        };
        crate::grid::motion::set_fast_drag(true);
        assert!(!submit(request("off-screen")));
        assert!(!submit_latest_visible(request("off-screen")));
        assert_eq!(replace_visible_requests(vec![request("on-screen")]), 1);
        crate::grid::motion::scroll_settled();
        assert!(submit(request("off-screen")));
    }

    /// Between a worker finishing and the next frame, tiles and the load-ahead
    /// ask again. Loaded already, so it must not be loaded a second time.
    #[test]
    fn a_thumbnail_waiting_for_the_next_frame_is_not_loaded_again() {
        let (cached, source) = ("/absent/done-thumb".to_owned(), "/absent/done.jpg");
        let request = request_for(cached, source.into(), 1, 1, 0, String::new(), 40, 30, true);
        let finish = |stand_in, target_short_edge| {
            take_completions();
            DISPLAY_COMPLETIONS
                .get_or_init(|| Mutex::new(Vec::new()))
                .lock()
                .unwrap()
                .push(DisplayCompletion {
                    key: request.key.clone(),
                    source_path: request.source_path.clone(),
                    outcome: DisplayOutcome::Loaded {
                        width: 1,
                        height: 1,
                        pixels: vec![0; 4],
                        stand_in,
                    },
                    target_short_edge,
                });
        };
        finish(false, None);
        assert!(!submit(request.clone()));
        assert!(!submit_latest_visible(request.clone()));
        assert_eq!(replace_visible_requests(vec![request.clone()]), 0);
        assert!(pending_count() > 0, "the load-ahead would stop too early");
        // These do not answer the request.
        finish(true, None);
        assert!(!waits_for_delivery(&request));
        finish(false, QUICK_PREVIEW_TARGET);
        assert!(!waits_for_delivery(&request));
        // Handed over: a photo that left the RAM cache may be asked for again.
        finish(false, None);
        take_completions();
        assert!(!waits_for_delivery(&request));
    }

    #[test]
    fn missing_preview_retries_are_bounded_and_expire() {
        let now = std::time::Instant::now();
        let mut retries = DisplayRetries::default();
        retries.record("missing", &DisplayOutcome::Missing, now);
        retries.record("failed", &DisplayOutcome::Failed, now);
        for _ in 0..1000 {
            assert!(!retries.allowed("missing", now));
            assert!(!retries.allowed("failed", now));
        }
        assert!(retries.allowed("new-fingerprint", now));
        assert!(retries.allowed("missing", now + std::time::Duration::from_secs(1)));
        assert!(!retries.allowed("failed", now + std::time::Duration::from_secs(1)));
        assert!(retries.allowed("failed", now + std::time::Duration::from_secs(30)));
        for i in 0..2048 {
            retries.record(&i.to_string(), &DisplayOutcome::Missing, now);
        }
        assert!(retries.0.len() <= DISPLAY_QUEUE_CAPACITY);
    }

    #[test]
    fn failed_source_marker_does_not_schedule_generation_or_repeat_display_work() {
        let source = format!(
            "nfs://test.invalid/preview-failure-{}.jpg",
            std::process::id()
        );
        let cached = crate::thumbnail::cache_path(&source, Some(123), Some(456)).unwrap();
        std::fs::create_dir_all(cached.parent().unwrap()).unwrap();
        let marker = cached.with_extension("failed");
        crate::thumbnail::mark_decode_failure(&source, &cached);
        let request = request_for(
            cached.to_string_lossy().into_owned(),
            source,
            123,
            456,
            0,
            String::new(),
            100,
            100,
            true,
        );
        let outcome = load_display_thumbnail(&request);
        std::fs::remove_file(marker).unwrap();
        assert!(matches!(outcome, DisplayOutcome::Failed));
        DISPLAY_RETRIES
            .get_or_init(|| Mutex::new(DisplayRetries::default()))
            .lock()
            .unwrap()
            .record(&request.key, &outcome, std::time::Instant::now());
        assert!(!submit(request.clone()));
        assert!(!submit_latest_visible(request.clone()));
        assert_eq!(replace_visible_requests(vec![request.clone()]), 0);
        invalidate_retry(&request.key);
        assert!(display_retry_allowed(&request.key));
    }

    #[test]
    fn high_quality_upgrade_only_applies_below_640() {
        let previous = crate::thumbnail::high_quality_thumbnails_enabled();
        crate::thumbnail::set_high_quality_thumbnails_enabled(true);
        assert!(crate::thumbnail::thumbnail_needs_quality_upgrade(320, 180));
        assert!(!crate::thumbnail::thumbnail_needs_quality_upgrade(640, 360));
        crate::thumbnail::set_high_quality_thumbnails_enabled(false);
        assert!(!crate::thumbnail::thumbnail_needs_quality_upgrade(320, 180));
        crate::thumbnail::set_high_quality_thumbnails_enabled(previous);
    }

    #[test]
    fn presentation_key_changes_with_visual_state() {
        let base = presentation_key("/cache/a.jpg", "/photo/a.nef", 0, "", 6000, 4000);
        assert_ne!(
            base,
            presentation_key("/cache/a.jpg", "/photo/a.nef", 90, "", 6000, 4000)
        );
        assert_ne!(
            base,
            presentation_key("/cache/a.jpg", "/photo/a.nef", 0, "v=1;e=0.5", 6000, 4000)
        );
        assert_ne!(
            base,
            presentation_key("/cache/a.jpg", "/photo/a.nef", 0, "", 4000, 6000)
        );
    }

    #[test]
    fn raw_crop_accepts_rotated_sensor_ratio_without_original_io() {
        let image = image::RgbaImage::new(200, 300);
        let cropped = crop_raw_cached_preview(image, 6000, 4000);
        assert_eq!(cropped.dimensions(), (200, 300));
    }

    #[test]
    fn raw_crop_removes_letterbox_bars_on_either_sensor_axis() {
        // A 4:3 embedded preview of a 3:2 sensor, as stored and as rotated.
        let landscape = crop_raw_cached_preview(image::RgbaImage::new(640, 480), 6000, 4000);
        assert_eq!(landscape.dimensions(), (640, 427));
        let portrait = crop_raw_cached_preview(image::RgbaImage::new(480, 640), 6000, 4000);
        assert_eq!(portrait.dimensions(), (427, 640));
        let portrait_sensor = crop_raw_cached_preview(image::RgbaImage::new(480, 640), 4000, 6000);
        assert_eq!(portrait_sensor.dimensions(), (427, 640));
    }

    #[test]
    fn display_decode_uses_scaled_jpeg_decode_for_a_target() {
        let dir =
            std::env::temp_dir().join(format!("pic-display-decode-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("thumb.jpg");
        image::RgbImage::from_pixel(640, 427, image::Rgb([90, 120, 150]))
            .save(&path)
            .unwrap();

        let full = open_display_image(&path, None).unwrap();
        assert_eq!(full.image.dimensions(), (640, 427));
        assert!(!full.decoded_at_target);
        assert_eq!((full.cached_width, full.cached_height), (640, 427));

        let decoded = open_display_image(&path, Some(192)).unwrap();
        assert!(decoded.decoded_at_target);
        // The quality-upgrade check must see the cache file's size, not the
        // reduced decode, or every zoomed-out tile triggers a rebuild.
        assert_eq!((decoded.cached_width, decoded.cached_height), (640, 427));
        let small = decoded.image;
        let short = small.width().min(small.height());
        assert!((192..384).contains(&short), "short edge {short}");
        assert!(small.width() < 640, "decoded at a reduced DCT scale");
        // Colour survives the scaled decode.
        let pixel = small.get_pixel(small.width() / 2, small.height() / 2);
        assert!((i16::from(pixel[2]) - 150).abs() <= 4, "{pixel:?}");

        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn shrink_to_short_edge_keeps_aspect_and_never_upscales() {
        let landscape = shrink_to_short_edge(image::RgbaImage::new(640, 427), 192);
        assert_eq!(landscape.dimensions(), (288, 192));
        let portrait = shrink_to_short_edge(image::RgbaImage::new(427, 640), 128);
        assert_eq!(portrait.dimensions(), (128, 192));
        let small = shrink_to_short_edge(image::RgbaImage::new(320, 213), 256);
        assert_eq!(small.dimensions(), (320, 213));
        let panorama = shrink_to_short_edge(image::RgbaImage::new(640, 100), 128);
        assert_eq!(panorama.dimensions(), (640, 100));
    }

    #[test]
    fn shrink_to_short_edge_averages_instead_of_sampling() {
        // A one-pixel checkerboard must average to mid grey, not alias to a
        // solid colour, or zoomed-out tiles would shimmer.
        let mut image = image::RgbaImage::new(640, 640);
        for (x, y, pixel) in image.enumerate_pixels_mut() {
            let value = if (x + y) % 2 == 0 { 255 } else { 0 };
            *pixel = image::Rgba([value, value, value, 255]);
        }
        let shrunk = shrink_to_short_edge(image, 128);
        assert_eq!(shrunk.dimensions(), (128, 128));
        let centre = shrunk.get_pixel(64, 64)[0];
        assert!((100..=155).contains(&centre), "centre value {centre}");
    }
}
