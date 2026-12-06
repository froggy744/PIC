//! The developed camera-RGB cache (candidate 45 §5, #282): owns the
//! sensor-stage output ([`CameraImage`]) so slider changes, re-renders and
//! Compare reuse it instead of demosaicing again.
//!
//! Recipe values are not in the key (every slider applies after this cache).
//! The key changes when the file, the decoder, the sensor-stage arithmetic,
//! the develop size or the colour profile changes. Bytes are budgeted (LRU),
//! except that the newest frame is always kept, alone if it is larger than
//! the whole budget (45.8: 36–45 MP cameras); a
//! failed or cancelled develop is never inserted. Frames are kept only while
//! a viewer pane or the editor is open, and all are released once the last
//! one closes (`crate::full_resolution`).

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::SystemTime;

use anyhow::{Context, Result};

use super::profile::ProfileId;
use super::sensor::CameraImage;
use super::DevelopSize;

/// The cache's byte budget: one full-size 24 MP frame (6048×4032×12 B ≈
/// 293 MB) and a smaller one. Half size renders from the full frame (45.8),
/// so a photo has one frame; a larger frame is kept alone (see `insert`).
pub(super) const BUDGET_BYTES: usize = 384 * 1024 * 1024;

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
    let seconds = |s: i64| u64::try_from(s).ok().map(|s| SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(s));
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
    let modified = info.modification_date_time().and_then(|time| seconds(time.to_unix()));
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
        })
    }
}

struct Entry {
    key: DevelopKey,
    image: Arc<CameraImage>,
}

/// Byte-budgeted LRU of developed frames (most recently used last).
pub(super) struct DevelopCache {
    budget: usize,
    entries: Vec<Entry>,
}

impl DevelopCache {
    pub(super) const fn new(budget: usize) -> Self {
        Self {
            budget,
            entries: Vec::new(),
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

    /// Take every frame out (the caller drops them).
    fn take_all(&mut self) -> Vec<Arc<CameraImage>> {
        self.entries.drain(..).map(|e| e.image).collect()
    }

    fn insert(&mut self, key: DevelopKey, image: Arc<CameraImage>) {
        self.entries.retain(|e| e.key != key);
        // The newest frame is always kept, even past the budget (a 36–45 MP
        // frame is 418–523 MiB): it is the one being viewed or edited, and
        // dropping it would demosaic again on every slider change. Older
        // frames give way, so at most one frame ever exceeds the budget.
        while !self.entries.is_empty() && self.bytes() + image.bytes() > self.budget {
            self.entries.remove(0);
        }
        self.entries.push(Entry { key, image });
    }
}

/// The process-wide cache.
static CACHE: Mutex<DevelopCache> = Mutex::new(DevelopCache::new(BUDGET_BYTES));

/// The cached frame for `key`, or develop it with `develop` (outside the
/// lock, so other photos stay available meanwhile). The new frame is kept
/// while a viewer pane or the editor is open; a thumbnail or batch export
/// develops with nothing open and does not keep it.
pub(super) fn get_or_develop(
    key: DevelopKey,
    develop: impl FnOnce() -> Result<CameraImage>,
) -> Result<Arc<CameraImage>> {
    get_or_develop_in(&CACHE, key, develop, crate::full_resolution::active)
}

/// Take every frame out of the cache (the last viewer or editor closed).
pub(super) fn release_all() -> crate::full_resolution::Released {
    let frames = CACHE.lock().unwrap_or_else(|e| e.into_inner()).take_all();
    let bytes = frames.iter().map(|f| f.bytes()).sum();
    crate::full_resolution::Released::new(frames, bytes)
}

/// The cached frame for `key`, never developing one.
pub(super) fn cached(key: &DevelopKey) -> Option<Arc<CameraImage>> {
    CACHE.lock().unwrap_or_else(|e| e.into_inner()).get(key)
}

fn get_or_develop_in(
    cache: &Mutex<DevelopCache>,
    key: DevelopKey,
    develop: impl FnOnce() -> Result<CameraImage>,
    keep: impl Fn() -> bool,
) -> Result<Arc<CameraImage>> {
    if let Some(image) = cache.lock().unwrap_or_else(|e| e.into_inner()).get(&key) {
        if std::env::var_os("PICASA_TRACE").is_some() {
            eprintln!(
                "PIC_DECODE stage=develop_cache_hit size={:?} bytes={}",
                key.size,
                image.bytes()
            );
        }
        return Ok(image);
    }
    let image = Arc::new(develop()?);
    // Asked after developing: a viewer that closed meanwhile keeps nothing.
    if keep() {
        cache
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(key, Arc::clone(&image));
    }
    Ok(image)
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
        }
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
        }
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
            get_or_develop_in(&cache, key(name), develop, || true).unwrap();
        }
        get_or_develop_in(&cache, key("a"), develop, || true).unwrap(); // a is now newest
        get_or_develop_in(&cache, key("d"), develop, || true).unwrap(); // evicts b
        assert_eq!(develops.get(), 4);
        assert!(cache.lock().unwrap().bytes() <= 400);
        get_or_develop_in(&cache, key("a"), develop, || true).unwrap();
        get_or_develop_in(&cache, key("c"), develop, || true).unwrap();
        assert_eq!(develops.get(), 4, "a and c stayed");
        get_or_develop_in(&cache, key("b"), develop, || true).unwrap();
        assert_eq!(develops.get(), 5, "b was evicted");
        // Larger than the whole budget (a 36–45 MP frame, 45.8): it is the
        // photo being viewed or edited, so it is kept alone, never
        // developed again while it stays the most recent.
        let big = get_or_develop_in(&cache, key("big"), || Ok(frame(40)), || true).unwrap();
        assert_eq!(big.pixels.len(), 40);
        assert_eq!(cache.lock().unwrap().entries.len(), 1);
        get_or_develop_in(&cache, key("big"), || panic!("kept"), || true).unwrap();
        // The next photo replaces it: one oversized frame at most.
        get_or_develop_in(&cache, key("a"), develop, || true).unwrap();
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
            get_or_develop_in(&cache, variant.clone(), develop, || true).unwrap();
        }
        assert_eq!(develops.get(), variants.len(), "every change is a miss");
        get_or_develop_in(&cache, base, develop, || true).unwrap();
        assert_eq!(develops.get(), variants.len(), "the same key hits");
    }

    #[test]
    fn a_failed_or_cancelled_develop_is_not_cached() {
        let cache = Mutex::new(DevelopCache::new(10_000));
        let error = get_or_develop_in(&cache, key("x"), || {
            anyhow::bail!("cancelled at develop_demosaic")
        }, || true)
        .err()
        .unwrap();
        assert_eq!(
            crate::thumbnail::RawFailure::classify(&error),
            crate::thumbnail::RawFailure::Cancelled
        );
        assert!(cache.lock().unwrap().entries.is_empty());
        let developed = std::cell::Cell::new(false);
        get_or_develop_in(&cache, key("x"), || {
            developed.set(true);
            Ok(frame(1))
        }, || true)
        .unwrap();
        assert!(developed.get(), "the next request develops again");
    }

    #[test]
    fn frames_are_kept_only_while_a_viewer_or_editor_is_open_and_released_after() {
        let cache = Mutex::new(DevelopCache::new(10_000));
        let develops = std::cell::Cell::new(0);
        let develop = || {
            develops.set(develops.get() + 1);
            Ok(frame(10))
        };
        // Nothing open (a thumbnail or batch export): not kept.
        get_or_develop_in(&cache, key("a"), develop, || false).unwrap();
        get_or_develop_in(&cache, key("a"), develop, || false).unwrap();
        assert_eq!(develops.get(), 2);
        assert_eq!(cache.lock().unwrap().bytes(), 0);
        // A viewer or the editor is open: kept and reused.
        get_or_develop_in(&cache, key("a"), develop, || true).unwrap();
        get_or_develop_in(&cache, key("b"), develop, || true).unwrap();
        get_or_develop_in(&cache, key("a"), develop, || true).unwrap();
        assert_eq!(develops.get(), 4);
        // The last one closed: everything goes, and the next open develops.
        let released = cache.lock().unwrap().take_all();
        assert_eq!(released.iter().map(|f| f.bytes()).sum::<usize>(), 240);
        assert_eq!(cache.lock().unwrap().bytes(), 0);
        get_or_develop_in(&cache, key("a"), develop, || true).unwrap();
        assert_eq!(develops.get(), 5);
    }
}
