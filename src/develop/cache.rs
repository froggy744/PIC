//! The developed camera-RGB cache (candidate 45 §5, #282): owns the
//! sensor-stage output ([`CameraImage`]) so slider changes, re-renders and
//! Compare reuse it instead of demosaicing again.
//!
//! Of the recipe only the RAW noise reduction is in the key: it changes the
//! frame itself, every other slider applies after this cache. The key also
//! changes when the file, the decoder, the sensor-stage arithmetic,
//! the develop size or the colour profile changes. Bytes are budgeted (LRU),
//! except that the newest frame is always kept, alone if it is larger than
//! the whole budget (45.8: 36–45 MP cameras); a
//! failed or cancelled develop is never inserted. Frames are kept only while
//! a viewer pane or the editor is open, and all are released once the last
//! one closes (`crate::full_resolution`).

use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex};
use std::time::SystemTime;

use anyhow::{Context, Result};

use super::profile::ProfileId;
use super::sensor::CameraImage;
use super::{DevelopIntent, DevelopSize};

/// The cache's byte budget: one full-size 24 MP frame (6048×4032×12 B ≈
/// 293 MB) and a smaller one. Half size renders from the full frame (45.8),
/// so a photo has one frame; a larger frame is kept alone (see `insert`).
pub(super) const BUDGET_BYTES: usize = 384 * 1024 * 1024;

/// A photo's cleaned frame and the uncleaned one it was made from may stay
/// together up to this size (two 24-26 MP frames), so moving the RAW noise
/// slider does not demosaic again. Larger pairs keep only the newest.
const PAIR_BYTES: usize = 640 * 1024 * 1024;

/// Version of the decoder: rawler's crate version and PIC's patch revision
/// (`third-party/rawler/PIC-PATCH.md`). Bump the revision when the patch
/// changes.
const DECODER_VERSION: &str = "rawler-0.8.0+pic1";
/// Version of the sensor-stage arithmetic (normalise, highlight
/// reconstruction, demosaic, crop). Bump on any change to their output.
const SENSOR_STAGES_VERSION: u32 = 2;

/// The decoder and sensor-stage versions, for caches of developed output
/// kept outside this one (candidate 46 thumbnails).
pub(super) fn version() -> String {
    format!("{DECODER_VERSION}/{SENSOR_STAGES_VERSION}")
}

/// The frame before any noise reduction, the automatic one included: what
/// the RAW noise slider starts from. (The bits of a NaN: never a setting.)
const UNCLEANED: u32 = u32::MAX;

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(super) struct DevelopKey {
    path: PathBuf,
    modified: Option<SystemTime>,
    file_len: u64,
    decoder: &'static str,
    sensor_stages: u32,
    size: DevelopSize,
    /// `None`: the file's own calibration (covered by the file fingerprint).
    /// `Some`: an explicit profile chosen instead of it.
    profile: Option<ProfileId>,
    /// The bits of `Scene2Settings::noise`, or [`UNCLEANED`].
    noise: u32,
}

/// Modification time and length of a RAW file: a local path, or a remote
/// reference (`smb://`, `nfs://` or another GIO URI), stat-ed without
/// reading it.
fn fingerprint(path: &Path) -> Result<(Option<SystemTime>, u64)> {
    let reference = path.to_string_lossy();
    if !reference.contains("://") {
        let metadata =
            std::fs::metadata(path).with_context(|| format!("RAW file {}", path.display()))?;
        return Ok((metadata.modified().ok(), metadata.len()));
    }
    let seconds = |s: i64| {
        u64::try_from(s)
            .ok()
            .map(|s| SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(s))
    };
    #[cfg(target_os = "linux")]
    if crate::network_shares::private(&reference) {
        let metadata = crate::network_shares::stat(&reference)?;
        return Ok((metadata.mtime.and_then(seconds), metadata.size));
    }
    use gtk4::gio::prelude::FileExt;
    let info = crate::source::file(&reference)
        .query_info(
            "standard::size,time::modified",
            gtk4::gio::FileQueryInfoFlags::NONE,
            gtk4::gio::Cancellable::NONE,
        )
        .with_context(|| format!("RAW file {reference}"))?;
    let modified = info
        .modification_date_time()
        .and_then(|time| seconds(time.to_unix()));
    Ok((modified, u64::try_from(info.size()).unwrap_or(0)))
}

impl DevelopKey {
    pub(super) fn for_file(
        path: &Path,
        size: DevelopSize,
        profile: Option<ProfileId>,
    ) -> Result<Self> {
        let (modified, file_len) = fingerprint(path)?;
        Ok(Self {
            path: path.to_owned(),
            modified,
            file_len,
            decoder: DECODER_VERSION,
            sensor_stages: SENSOR_STAGES_VERSION,
            size,
            profile,
            noise: 0,
        })
    }

    /// The key of this photo's frame with `noise` reduction.
    pub(super) fn with_noise(&self, noise: f32) -> Self {
        Self {
            noise: noise.to_bits(),
            ..self.clone()
        }
    }

    /// The key of this photo's frame before any noise reduction.
    pub(super) fn uncleaned(&self) -> Self {
        Self {
            noise: UNCLEANED,
            ..self.clone()
        }
    }

    /// The same photo's frame, whatever its noise reduction.
    fn same_photo(&self, other: &Self) -> bool {
        *self
            == Self {
                noise: self.noise,
                ..other.clone()
            }
    }
}

struct Entry {
    key: DevelopKey,
    image: Arc<CameraImage>,
}

/// A develop in progress: later requests for the same key wait for it
/// instead of developing the same frame again (#282: opening an edited
/// NEF ran the sensor develop twice at once).
#[derive(Default)]
struct InFlight {
    /// `None` while running; then the frame, or `None` if it failed or was
    /// cancelled (a waiter then develops itself).
    done: Mutex<Option<Option<Arc<CameraImage>>>>,
    ready: Condvar,
    #[cfg(test)]
    waiters: std::sync::atomic::AtomicUsize,
}

/// Byte-budgeted LRU of developed frames (most recently used last).
pub(super) struct DevelopCache {
    budget: usize,
    entries: Vec<Entry>,
    in_flight: Vec<(DevelopKey, Arc<InFlight>)>,
}

impl DevelopCache {
    pub(super) const fn new(budget: usize) -> Self {
        Self {
            budget,
            entries: Vec::new(),
            in_flight: Vec::new(),
        }
    }

    pub(super) fn bytes(&self) -> usize {
        self.entries.iter().map(|e| e.image.bytes()).sum()
    }

    fn get(&mut self, key: &DevelopKey) -> Option<Arc<CameraImage>> {
        let index = self.entries.iter().position(|e| &e.key == key)?;
        let entry = self.entries.remove(index);
        let image = Arc::clone(&entry.image);
        self.entries.push(entry);
        Some(image)
    }

    /// [`Self::get`] for `intent`: a background request leaves the order of
    /// the kept frames as the photos on screen made it.
    fn get_for(&mut self, key: &DevelopKey, intent: DevelopIntent) -> Option<Arc<CameraImage>> {
        match intent {
            DevelopIntent::Foreground => self.get(key),
            DevelopIntent::Background => self
                .entries
                .iter()
                .find(|e| &e.key == key)
                .map(|e| Arc::clone(&e.image)),
        }
    }

    /// Take every frame out (the caller drops them).
    fn take_all(&mut self) -> Vec<Arc<CameraImage>> {
        self.entries.drain(..).map(|e| e.image).collect()
    }

    fn insert(&mut self, key: DevelopKey, image: Arc<CameraImage>) {
        self.entries.retain(|e| e.key != key);
        let partner = self
            .entries
            .iter()
            .rposition(|e| {
                e.key.same_photo(&key)
                    && (e.key.noise == UNCLEANED) != (key.noise == UNCLEANED)
                    && e.image.bytes() + image.bytes() <= PAIR_BYTES
            })
            .map(|at| self.entries.remove(at));
        let wanted = image.bytes() + partner.as_ref().map_or(0, |e| e.image.bytes());
        // The newest frame is always kept, even past the budget (a 36–45 MP
        // frame is 418–523 MiB): it is the one being viewed or edited, and
        // dropping it would demosaic again on every slider change. Older
        // frames give way, so at most one frame ever exceeds the budget.
        while !self.entries.is_empty() && self.bytes() + wanted > self.budget {
            self.entries.remove(0);
        }
        self.entries.extend(partner);
        self.entries.push(Entry { key, image });
    }
}

/// The process-wide cache.
static CACHE: Mutex<DevelopCache> = Mutex::new(DevelopCache::new(BUDGET_BYTES));

/// The cached frame for `key`, or develop it with `develop` (outside the
/// lock, so other photos stay available meanwhile). A foreground frame is
/// kept while a viewer pane or the editor is open; a background request
/// (export, print, thumbnails) shares a kept or in-flight frame but never
/// keeps its own (candidate 78).
///
/// A request for a frame already being developed waits for it (polling
/// `cancelled`) instead of developing it a second time; a foreground
/// request that shared a background develop keeps the frame.
pub(super) fn get_or_develop(
    key: DevelopKey,
    intent: DevelopIntent,
    develop: impl FnOnce() -> Result<CameraImage>,
    cancelled: &dyn Fn() -> bool,
) -> Result<Arc<CameraImage>> {
    get_or_develop_in(
        &CACHE,
        key,
        develop,
        intent,
        crate::full_resolution::active,
        cancelled,
    )
}

/// Take every frame out of the cache (the last viewer or editor closed).
pub(super) fn release_all() -> crate::full_resolution::Released {
    let frames = CACHE.lock().unwrap_or_else(|e| e.into_inner()).take_all();
    let bytes = frames.iter().map(|f| f.bytes()).sum();
    crate::full_resolution::Released::new(frames, bytes)
}

/// Files whose frames the cache keeps, oldest first (tests).
#[cfg(test)]
pub(super) fn kept_paths() -> Vec<PathBuf> {
    let cache = CACHE.lock().unwrap_or_else(|e| e.into_inner());
    cache.entries.iter().map(|e| e.key.path.clone()).collect()
}

/// The cached frame for `key`, never developing one.
pub(super) fn cached(key: &DevelopKey) -> Option<Arc<CameraImage>> {
    CACHE.lock().unwrap_or_else(|e| e.into_inner()).get(key)
}

/// The cached frame for `key`, or else the same photo's newest one with
/// another noise reduction. For pictures that are not kept.
pub(super) fn cached_near(key: &DevelopKey) -> Option<Arc<CameraImage>> {
    let mut cache = CACHE.lock().unwrap_or_else(|e| e.into_inner());
    cache.get(key).or_else(|| {
        let near = cache.entries.iter().rfind(|e| e.key.same_photo(key))?;
        Some(Arc::clone(&near.image))
    })
}

fn trace() -> bool {
    std::env::var_os("PICASA_TRACE").is_some()
}

/// Publishes the leader's result and retires its in-flight entry, also when
/// the develop fails, is cancelled or panics. The frame goes into the cache
/// under the same lock, so no request finds neither and develops again.
struct Leader<'a> {
    cache: &'a Mutex<DevelopCache>,
    key: &'a DevelopKey,
    flight: Arc<InFlight>,
    image: Option<Arc<CameraImage>>,
    keep: bool,
}

impl Drop for Leader<'_> {
    fn drop(&mut self) {
        {
            let mut cache = self.cache.lock().unwrap_or_else(|e| e.into_inner());
            cache
                .in_flight
                .retain(|(_, flight)| !Arc::ptr_eq(flight, &self.flight));
            if let (Some(image), true) = (&self.image, self.keep) {
                cache.insert(self.key.clone(), Arc::clone(image));
            }
        }
        *self.flight.done.lock().unwrap_or_else(|e| e.into_inner()) = Some(self.image.clone());
        self.flight.ready.notify_all();
    }
}

/// [`get_or_develop`] on `cache`; `active` says whether a viewer pane or
/// the editor is open.
fn get_or_develop_in(
    cache: &Mutex<DevelopCache>,
    key: DevelopKey,
    develop: impl FnOnce() -> Result<CameraImage>,
    intent: DevelopIntent,
    active: impl Fn() -> bool,
    cancelled: &dyn Fn() -> bool,
) -> Result<Arc<CameraImage>> {
    let keep = || intent == DevelopIntent::Foreground && active();
    let flight = loop {
        let mut guard = cache.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(image) = guard.get_for(&key, intent) {
            if trace() {
                eprintln!(
                    "PIC_DECODE stage=develop_cache_hit size={:?} bytes={}",
                    key.size,
                    image.bytes()
                );
            }
            return Ok(image);
        }
        let running = guard
            .in_flight
            .iter()
            .find(|(k, _)| k == &key)
            .map(|(_, flight)| Arc::clone(flight));
        let Some(running) = running else {
            let flight = Arc::new(InFlight::default());
            guard.in_flight.push((key.clone(), Arc::clone(&flight)));
            break flight;
        };
        drop(guard);
        let started = std::time::Instant::now();
        if let Some(image) = wait_for(&running, cancelled)? {
            // A leader that keeps nothing (a background job) leaves the
            // frame to a waiter that does (the viewer or editor).
            if keep() {
                let mut guard = cache.lock().unwrap_or_else(|e| e.into_inner());
                if guard.get(&key).is_none() {
                    guard.insert(key.clone(), Arc::clone(&image));
                }
            }
            if trace() {
                eprintln!(
                    "PIC_DECODE stage=develop_shared size={:?} waited_ms={:.3}",
                    key.size,
                    started.elapsed().as_secs_f64() * 1000.0
                );
            }
            return Ok(image);
        }
        // The other develop failed or was cancelled: try again.
    };
    let mut leader = Leader {
        cache,
        key: &key,
        flight,
        image: None,
        keep: false,
    };
    let image = Arc::new(develop()?);
    // Asked after developing: a viewer that closed meanwhile keeps nothing.
    leader.keep = keep();
    leader.image = Some(Arc::clone(&image));
    Ok(image)
}

/// Wait for another request's develop; `Ok(None)` if it produced nothing.
fn wait_for(flight: &InFlight, cancelled: &dyn Fn() -> bool) -> Result<Option<Arc<CameraImage>>> {
    #[cfg(test)]
    flight
        .waiters
        .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    let mut done = flight.done.lock().unwrap_or_else(|e| e.into_inner());
    loop {
        if let Some(result) = done.as_ref() {
            return Ok(result.clone());
        }
        if cancelled() {
            // Classified as Cancelled, like the sensor stages' own checks.
            anyhow::bail!("cancelled at develop_wait");
        }
        done = flight
            .ready
            .wait_timeout(done, std::time::Duration::from_millis(20))
            .unwrap_or_else(|e| e.into_inner())
            .0;
    }
}

#[cfg(test)]
mod tests {
    use super::super::profile::CameraProfile;
    use super::*;

    fn frame(pixels: usize) -> CameraImage {
        CameraImage {
            width: pixels as u32,
            height: 1,
            pixels: vec![[0.5; 3]; pixels],
            as_shot_neutral: [1.0; 3],
            profile: CameraProfile::new(Vec::new()),
            reconstructed: 0,
            summary: Vec::new(),
            iso: 100.0,
            noise: 0.0,
            area: Default::default(),
            upload: Default::default(),
        }
    }

    /// A request for the photo on screen while a viewer or the editor is open.
    fn viewing(
        cache: &Mutex<DevelopCache>,
        key: DevelopKey,
        develop: impl FnOnce() -> Result<CameraImage>,
    ) -> Result<Arc<CameraImage>> {
        get_or_develop_in(
            cache,
            key,
            develop,
            DevelopIntent::Foreground,
            || true,
            &|| false,
        )
    }

    /// A foreground request with nothing open.
    fn nothing_open(
        cache: &Mutex<DevelopCache>,
        key: DevelopKey,
        develop: impl FnOnce() -> Result<CameraImage>,
    ) -> Result<Arc<CameraImage>> {
        get_or_develop_in(
            cache,
            key,
            develop,
            DevelopIntent::Foreground,
            || false,
            &|| false,
        )
    }

    fn key(name: &str) -> DevelopKey {
        DevelopKey {
            path: PathBuf::from(name),
            modified: None,
            file_len: 1,
            decoder: DECODER_VERSION,
            sensor_stages: SENSOR_STAGES_VERSION,
            size: DevelopSize::Full,
            profile: None,
            noise: 0,
        }
    }

    #[test]
    fn a_cleaned_frame_keeps_the_plain_one_it_was_made_from() {
        // Room for one of these frames, as with a 24 MP photo.
        let cache = Mutex::new(DevelopCache::new(200));
        let develops = std::cell::Cell::new(0);
        let develop = || {
            develops.set(develops.get() + 1);
            Ok(frame(10))
        };
        let plain = key("photo.nef").uncleaned();
        viewing(&cache, key("other.nef"), develop).unwrap();
        viewing(&cache, plain.clone(), develop).unwrap();
        viewing(&cache, plain.with_noise(0.4), develop).unwrap();
        viewing(&cache, plain.with_noise(0.6), develop).unwrap();
        assert_eq!(develops.get(), 4, "each amount is its own frame");
        viewing(&cache, plain.clone(), develop).unwrap();
        viewing(&cache, plain.with_noise(0.6), develop).unwrap();
        assert_eq!(develops.get(), 4, "both stayed");
        assert_eq!(cache.lock().unwrap().entries.len(), 2, "only this pair");
        viewing(&cache, key("other.nef"), develop).unwrap();
        assert_eq!(cache.lock().unwrap().entries.len(), 1, "back in the budget");
    }

    #[test]
    fn the_byte_budget_is_enforced_least_recently_used_first() {
        // Frames of 120 bytes (10 pixels × 12 B); room for three.
        let cache = Mutex::new(DevelopCache::new(400));
        let develops = std::cell::Cell::new(0);
        let develop = || {
            develops.set(develops.get() + 1);
            Ok(frame(10))
        };
        for name in ["a", "b", "c"] {
            viewing(&cache, key(name), develop).unwrap();
        }
        viewing(&cache, key("a"), develop).unwrap(); // a is now newest
        viewing(&cache, key("d"), develop).unwrap(); // evicts b
        assert_eq!(develops.get(), 4);
        assert!(cache.lock().unwrap().bytes() <= 400);
        viewing(&cache, key("a"), develop).unwrap();
        viewing(&cache, key("c"), develop).unwrap();
        assert_eq!(develops.get(), 4, "a and c stayed");
        viewing(&cache, key("b"), develop).unwrap();
        assert_eq!(develops.get(), 5, "b was evicted");
        // Larger than the whole budget (a 36–45 MP frame, 45.8): it is the
        // photo being viewed or edited, so it is kept alone, never
        // developed again while it stays the most recent.
        let big = viewing(&cache, key("big"), || Ok(frame(40))).unwrap();
        assert_eq!(big.pixels.len(), 40);
        assert_eq!(cache.lock().unwrap().entries.len(), 1);
        viewing(&cache, key("big"), || panic!("kept")).unwrap();
        // The next photo replaces it: one oversized frame at most.
        viewing(&cache, key("a"), develop).unwrap();
        assert!(cache.lock().unwrap().bytes() <= 400);
    }

    #[test]
    fn decoder_process_size_and_profile_changes_miss_the_cache() {
        let cache = Mutex::new(DevelopCache::new(10_000));
        let develops = std::cell::Cell::new(0);
        let develop = || {
            develops.set(develops.get() + 1);
            Ok(frame(1))
        };
        let base = key("photo.nef");
        let mut variants = vec![base.clone()];
        variants.push(DevelopKey {
            decoder: "rawler-0.9.0+pic1",
            ..base.clone()
        });
        variants.push(DevelopKey {
            sensor_stages: SENSOR_STAGES_VERSION + 1,
            ..base.clone()
        });
        variants.push(DevelopKey {
            size: DevelopSize::Half,
            ..base.clone()
        });
        variants.push(DevelopKey {
            profile: Some(CameraProfile::new(Vec::new()).id()),
            ..base.clone()
        });
        variants.push(DevelopKey {
            file_len: 2,
            ..base.clone()
        });
        variants.push(DevelopKey {
            modified: Some(SystemTime::UNIX_EPOCH),
            ..base.clone()
        });
        for variant in &variants {
            viewing(&cache, variant.clone(), develop).unwrap();
        }
        assert_eq!(develops.get(), variants.len(), "every change is a miss");
        viewing(&cache, base, develop).unwrap();
        assert_eq!(develops.get(), variants.len(), "the same key hits");
    }

    #[test]
    fn a_failed_or_cancelled_develop_is_not_cached() {
        let cache = Mutex::new(DevelopCache::new(10_000));
        let error = get_or_develop_in(
            &cache,
            key("x"),
            || anyhow::bail!("cancelled at develop_demosaic"),
            DevelopIntent::Foreground,
            || true,
            &|| false,
        )
        .err()
        .unwrap();
        assert_eq!(
            crate::thumbnail::RawFailure::classify(&error),
            crate::thumbnail::RawFailure::Cancelled
        );
        assert!(cache.lock().unwrap().entries.is_empty());
        let developed = std::cell::Cell::new(false);
        get_or_develop_in(
            &cache,
            key("x"),
            || {
                developed.set(true);
                Ok(frame(1))
            },
            DevelopIntent::Foreground,
            || true,
            &|| false,
        )
        .unwrap();
        assert!(developed.get(), "the next request develops again");
    }

    /// Start a develop of `name` on another thread that holds until `go`
    /// is sent, and return once it is registered as in flight.
    fn hold_develop(
        cache: &'static Mutex<DevelopCache>,
        name: &'static str,
        intent: DevelopIntent,
        outcome: Result<usize, &'static str>,
        develops: &'static std::sync::atomic::AtomicUsize,
    ) -> (
        std::sync::mpsc::Sender<()>,
        std::thread::JoinHandle<Result<Arc<CameraImage>>>,
    ) {
        let (go, wait) = std::sync::mpsc::channel::<()>();
        let leader = std::thread::spawn(move || {
            get_or_develop_in(
                cache,
                key(name),
                || {
                    develops.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                    wait.recv().unwrap();
                    outcome.map(frame).map_err(|e| anyhow::anyhow!(e))
                },
                intent,
                || true,
                &|| false,
            )
        });
        while cache.lock().unwrap().in_flight.is_empty() {
            std::thread::yield_now();
        }
        (go, leader)
    }

    fn flight(cache: &Mutex<DevelopCache>) -> Arc<InFlight> {
        Arc::clone(&cache.lock().unwrap().in_flight[0].1)
    }

    fn wait_for_waiter(flight: &InFlight) {
        while flight.waiters.load(std::sync::atomic::Ordering::SeqCst) == 0 {
            std::thread::yield_now();
        }
    }

    #[test]
    fn a_second_request_waits_for_the_develop_in_flight_instead_of_developing_again() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        static CACHE: Mutex<DevelopCache> = Mutex::new(DevelopCache::new(10_000));
        static DEVELOPS: AtomicUsize = AtomicUsize::new(0);
        // Nothing open (keep = false), so the shared frame cannot come from
        // the cache: only from the develop in flight.
        let (go, leader) = hold_develop(
            &CACHE,
            "edited.nef",
            DevelopIntent::Background,
            Ok(10),
            &DEVELOPS,
        );
        let running = flight(&CACHE);
        let second = std::thread::spawn(|| {
            get_or_develop_in(
                &CACHE,
                key("edited.nef"),
                || {
                    DEVELOPS.fetch_add(1, Ordering::SeqCst);
                    Ok(frame(10))
                },
                DevelopIntent::Foreground,
                || false,
                &|| false,
            )
        });
        wait_for_waiter(&running);
        go.send(()).unwrap();
        let first = leader.join().unwrap().unwrap();
        let second = second.join().unwrap().unwrap();
        assert_eq!(DEVELOPS.load(Ordering::SeqCst), 1, "developed once");
        assert!(Arc::ptr_eq(&first, &second), "one shared frame");
        assert!(CACHE.lock().unwrap().in_flight.is_empty());
    }

    #[test]
    fn a_viewer_keeps_the_frame_it_shared_from_a_background_develop() {
        use std::sync::atomic::AtomicUsize;
        static CACHE: Mutex<DevelopCache> = Mutex::new(DevelopCache::new(10_000));
        static DEVELOPS: AtomicUsize = AtomicUsize::new(0);
        // A background develop (export, print) is in flight; the viewer
        // waits for it and keeps the shared frame.
        let (go, leader) = hold_develop(
            &CACHE,
            "shared.nef",
            DevelopIntent::Background,
            Ok(4),
            &DEVELOPS,
        );
        let running = flight(&CACHE);
        let viewer = std::thread::spawn(|| {
            get_or_develop_in(
                &CACHE,
                key("shared.nef"),
                || panic!("the viewer shares the develop"),
                DevelopIntent::Foreground,
                || true,
                &|| false,
            )
        });
        wait_for_waiter(&running);
        go.send(()).unwrap();
        leader.join().unwrap().unwrap();
        let shared = viewer.join().unwrap().unwrap();
        let kept = CACHE.lock().unwrap().get(&key("shared.nef")).unwrap();
        assert!(Arc::ptr_eq(&shared, &kept));
        assert_eq!(DEVELOPS.load(std::sync::atomic::Ordering::SeqCst), 1);
    }

    #[test]
    fn a_background_request_shares_the_viewers_develop_in_flight() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        static CACHE: Mutex<DevelopCache> = Mutex::new(DevelopCache::new(10_000));
        static DEVELOPS: AtomicUsize = AtomicUsize::new(0);
        // The viewer's develop is in flight; a print of the same photo waits
        // for it, and the viewer's frame is kept.
        let (go, viewer) = hold_develop(
            &CACHE,
            "viewed.nef",
            DevelopIntent::Foreground,
            Ok(4),
            &DEVELOPS,
        );
        let running = flight(&CACHE);
        let print = std::thread::spawn(|| {
            get_or_develop_in(
                &CACHE,
                key("viewed.nef"),
                || panic!("the print shares the develop"),
                DevelopIntent::Background,
                || true,
                &|| false,
            )
        });
        wait_for_waiter(&running);
        go.send(()).unwrap();
        let viewed = viewer.join().unwrap().unwrap();
        let printed = print.join().unwrap().unwrap();
        assert!(Arc::ptr_eq(&viewed, &printed), "one shared frame");
        assert_eq!(DEVELOPS.load(Ordering::SeqCst), 1);
        let kept = CACHE.lock().unwrap().get(&key("viewed.nef")).unwrap();
        assert!(Arc::ptr_eq(&viewed, &kept));
    }

    #[test]
    fn a_background_request_neither_keeps_its_frame_nor_reorders_the_kept_ones() {
        // Frames of 120 bytes; room for two.
        let cache = Mutex::new(DevelopCache::new(250));
        let develops = std::cell::Cell::new(0);
        let develop = || {
            develops.set(develops.get() + 1);
            Ok(frame(10))
        };
        let background = |name: &str| {
            get_or_develop_in(
                &cache,
                key(name),
                develop,
                DevelopIntent::Background,
                || true,
                &|| false,
            )
            .unwrap()
        };
        let kept = || -> Vec<PathBuf> {
            let cache = cache.lock().unwrap();
            cache.entries.iter().map(|e| e.key.path.clone()).collect()
        };
        viewing(&cache, key("a"), develop).unwrap();
        viewing(&cache, key("b"), develop).unwrap();
        // A print of another photo while the viewer is open: developed,
        // not kept, nothing evicted.
        background("c");
        assert_eq!(develops.get(), 3);
        assert_eq!(kept(), [PathBuf::from("a"), PathBuf::from("b")]);
        // A print of a kept photo shares its frame and leaves the order.
        background("a");
        assert_eq!(develops.get(), 3);
        assert_eq!(kept(), [PathBuf::from("a"), PathBuf::from("b")]);
        // So the viewer's next photo still pushes out the oldest it viewed.
        viewing(&cache, key("d"), develop).unwrap();
        assert_eq!(kept(), [PathBuf::from("b"), PathBuf::from("d")]);
    }

    #[test]
    fn a_waiter_develops_itself_when_the_develop_in_flight_fails() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        static CACHE: Mutex<DevelopCache> = Mutex::new(DevelopCache::new(10_000));
        static DEVELOPS: AtomicUsize = AtomicUsize::new(0);
        let (go, leader) = hold_develop(
            &CACHE,
            "x.nef",
            DevelopIntent::Background,
            Err("cancelled at develop_demosaic"),
            &DEVELOPS,
        );
        let running = flight(&CACHE);
        let second = std::thread::spawn(|| {
            get_or_develop_in(
                &CACHE,
                key("x.nef"),
                || {
                    DEVELOPS.fetch_add(1, Ordering::SeqCst);
                    Ok(frame(3))
                },
                DevelopIntent::Foreground,
                || false,
                &|| false,
            )
        });
        wait_for_waiter(&running);
        go.send(()).unwrap();
        assert!(leader.join().unwrap().is_err());
        assert_eq!(second.join().unwrap().unwrap().pixels.len(), 3);
        assert_eq!(DEVELOPS.load(Ordering::SeqCst), 2);
    }

    #[test]
    fn a_cancelled_waiter_stops_waiting_while_the_develop_goes_on() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        static CACHE: Mutex<DevelopCache> = Mutex::new(DevelopCache::new(10_000));
        static DEVELOPS: AtomicUsize = AtomicUsize::new(0);
        let (go, leader) =
            hold_develop(&CACHE, "y.nef", DevelopIntent::Background, Ok(1), &DEVELOPS);
        let error = get_or_develop_in(
            &CACHE,
            key("y.nef"),
            || panic!("a waiter never develops"),
            DevelopIntent::Foreground,
            || false,
            &|| true,
        )
        .err()
        .unwrap();
        assert_eq!(
            crate::thumbnail::RawFailure::classify(&error),
            crate::thumbnail::RawFailure::Cancelled
        );
        go.send(()).unwrap();
        assert!(leader.join().unwrap().is_ok());
        assert_eq!(DEVELOPS.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn frames_are_kept_only_while_a_viewer_or_editor_is_open_and_released_after() {
        let cache = Mutex::new(DevelopCache::new(10_000));
        let develops = std::cell::Cell::new(0);
        let develop = || {
            develops.set(develops.get() + 1);
            Ok(frame(10))
        };
        // Nothing open: not kept.
        nothing_open(&cache, key("a"), develop).unwrap();
        nothing_open(&cache, key("a"), develop).unwrap();
        assert_eq!(develops.get(), 2);
        assert_eq!(cache.lock().unwrap().bytes(), 0);
        // A viewer or the editor is open: kept and reused.
        viewing(&cache, key("a"), develop).unwrap();
        viewing(&cache, key("b"), develop).unwrap();
        viewing(&cache, key("a"), develop).unwrap();
        assert_eq!(develops.get(), 4);
        // The last one closed: everything goes, and the next open develops.
        let released = cache.lock().unwrap().take_all();
        assert_eq!(released.iter().map(|f| f.bytes()).sum::<usize>(), 240);
        assert_eq!(cache.lock().unwrap().bytes(), 0);
        viewing(&cache, key("a"), develop).unwrap();
        assert_eq!(develops.get(), 5);
    }
}
