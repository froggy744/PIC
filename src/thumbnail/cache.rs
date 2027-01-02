static CACHE_DIR: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();
static CACHE_MAINTENANCE_LOCK: OnceLock<RwLock<()>> = OnceLock::new();

fn cache_generation_guard() -> Result<RwLockReadGuard<'static, ()>> {
    CACHE_MAINTENANCE_LOCK
        .get_or_init(|| RwLock::new(()))
        .read()
        .map_err(|_| anyhow::anyhow!("thumbnail cache maintenance lock poisoned"))
}

pub(crate) fn cache_maintenance_guard() -> Result<RwLockWriteGuard<'static, ()>> {
    CACHE_MAINTENANCE_LOCK
        .get_or_init(|| RwLock::new(()))
        .write()
        .map_err(|_| anyhow::anyhow!("thumbnail cache maintenance lock poisoned"))
}

pub fn cache_dir() -> Result<PathBuf> {
    // Cache the resolved directory: this is called once per PhotoObject built
    // (tens of thousands per refresh), and create_dir_all is a syscall each
    // time. The directory never changes within a session.
    if let Some(directory) = CACHE_DIR.get() {
        return Ok(directory.clone());
    }
    let directory = dirs::cache_dir()
        .context("could not determine the user's cache directory")?
        .join("pic-rs")
        .join("thumbs");
    fs::create_dir_all(&directory)
        .with_context(|| format!("could not create cache directory {}", directory.display()))?;
    let _ = CACHE_DIR.set(directory.clone());
    Ok(directory)
}

pub fn cache_path(path: &str, mtime: Option<i64>, size_bytes: Option<i64>) -> Result<PathBuf> {
    let file_name = cache_file_name(path, mtime, size_bytes);
    Ok(shard_dir_for(&file_name)?.join(file_name))
}

fn cache_path_in(
    thumbs: &Path,
    path: &str,
    mtime: Option<i64>,
    size_bytes: Option<i64>,
) -> PathBuf {
    let file_name = cache_file_name(path, mtime, size_bytes);
    shard_dir_in(&thumbs.join("files"), &file_name).join(file_name)
}

/// The original RC3 cache layout: `thumbs/files/<bucket>/<hash>.jpg`.
/// Buckets are derived from the key, never discovered by scanning the cache.
pub fn shard_dir_for(file_name: &str) -> Result<PathBuf> {
    Ok(shard_dir_in(&cache_dir()?.join("files"), file_name))
}

fn shard_dir_in(shard_root: &Path, file_name: &str) -> PathBuf {
    let folder = cache_shard_char(file_name)
        .map(|folder| folder.to_string())
        .unwrap_or_else(|| "misc".to_owned());
    shard_root.join(folder)
}

/// Map the first four hexadecimal characters of a cache key into the original
/// 36 alphanumeric buckets (`0-9`, `a-z`).
pub fn cache_shard_char(file_name: &str) -> Option<char> {
    const SHARDS: &[u8; 36] = b"0123456789abcdefghijklmnopqrstuvwxyz";
    let value = u16::from_str_radix(file_name.get(..4)?, 16).ok()?;
    Some(SHARDS[(value % SHARDS.len() as u16) as usize] as char)
}

fn flat_cache_path(path: &str, mtime: Option<i64>, size_bytes: Option<i64>) -> Result<PathBuf> {
    Ok(cache_dir()?.join(cache_file_name(path, mtime, size_bytes)))
}

/// The cache file name for a photo's current fingerprint: pure hashing with no
/// filesystem access, so maintenance code can compute expected keys for any
/// cache directory. The key inputs (path, cache version, mtime, size) are the
/// original ones and must not change.
pub fn cache_file_name(path: &str, mtime: Option<i64>, size_bytes: Option<i64>) -> String {
    let mut hasher = blake3::Hasher::new();
    hasher.update(path.as_bytes());
    let cache_version = if remote_nef(path) {
        REMOTE_NEF_THUMBNAIL_CACHE_VERSION
    } else if remote_jpeg(path) {
        REMOTE_JPEG_THUMBNAIL_CACHE_VERSION
    } else if (path.starts_with("nfs://") || path.starts_with("smb://")) && is_raw(path) {
        REMOTE_RAW_THUMBNAIL_CACHE_VERSION
    } else if is_dng(path) {
        DNG_THUMBNAIL_CACHE_VERSION
    } else if crate::image_format::uses(path, crate::image_format::DecoderKind::Raw) {
        RAW_THUMBNAIL_CACHE_VERSION
    } else if is_svg(path) {
        SVG_THUMBNAIL_CACHE_VERSION
    } else {
        THUMBNAIL_CACHE_VERSION
    };
    hasher.update(cache_version);
    hasher.update(b"\0");
    hasher.update(mtime.unwrap_or_default().to_string().as_bytes());
    hasher.update(b"\0");
    hasher.update(size_bytes.unwrap_or_default().to_string().as_bytes());
    format!("{}.jpg", hasher.finalize().to_hex())
}

fn remote_jpeg(path: &str) -> bool {
    #[cfg(target_os = "linux")]
    {
        crate::network_shares::private(path)
            && crate::image_format::uses(path, crate::image_format::DecoderKind::TurboJpeg)
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = path;
        false
    }
}

fn remote_nef(path: &str) -> bool {
    #[cfg(target_os = "linux")]
    {
        crate::network_shares::private(path) && is_nikon_raw(path)
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = path;
        false
    }
}

/// `existing_cache_path` without its trace line, for looking up a whole
/// library at once.
pub fn existing_cache_path_untraced(
    path: &str,
    mtime: Option<i64>,
    size_bytes: Option<i64>,
) -> Result<Option<PathBuf>> {
    existing_cache_path_in(&cache_dir()?, path, mtime, size_bytes)
}

pub fn existing_cache_path(
    path: &str,
    mtime: Option<i64>,
    size_bytes: Option<i64>,
) -> Result<Option<PathBuf>> {
    let started = std::time::Instant::now();
    existing_cache_path_in(&cache_dir()?, path, mtime, size_bytes).map(|result| {
        if std::env::var_os("PICASA_TRACE").is_some() {
            eprintln!("PIC_THUMBNAIL cache_lookup result={} elapsed_us={} uri={}", if result.is_some() { "hit" } else { "miss" }, started.elapsed().as_micros(), path);
        }
        result
    })
}

fn existing_cache_path_in(
    thumbs: &Path,
    path: &str,
    mtime: Option<i64>,
    size_bytes: Option<i64>,
) -> Result<Option<PathBuf>> {
    let candidate = cache_path_in(thumbs, path, mtime, size_bytes);
    if candidate.is_file() {
        return Ok(Some(candidate));
    }
    // Flat caches predate sharding. This is a pair of direct `is_file`
    // lookups, not a directory scan, and lets offline originals stay usable.
    let legacy = thumbs.join(cache_file_name(path, mtime, size_bytes));
    Ok(legacy.is_file().then_some(legacy))
}

/// Keep the thumbnail of a photo whose file was moved or renamed. Best effort:
/// without it, the thumbnail is made again when the photo is shown.
pub fn follow_moved_photo(old: &str, new: &str, mtime: Option<i64>, size_bytes: Option<i64>) {
    let (Ok(Some(from)), Ok(to)) = (
        existing_cache_path_untraced(old, mtime, size_bytes),
        cache_path(new, mtime, size_bytes),
    ) else {
        return;
    };
    if from != to && !to.exists() {
        if let Some(folder) = to.parent() {
            let _ = fs::create_dir_all(folder);
        }
        let _ = fs::rename(from, to);
    }
}

pub fn create(path: &str, mtime: Option<i64>, size_bytes: Option<i64>) -> Result<PathBuf> {
    let _cache_guard = cache_generation_guard()?;
    let started = std::time::Instant::now();
    crate::thumbnail_trace::event(path, "cache_generation", "start");
    let destination = cache_path(path, mtime, size_bytes)?;
    let failure_marker = destination.with_extension("failed");
    // A High quality session may have inherited a 320 px entry from a library
    // whose High quality setting was off. A marked upgrade regenerates in place.
    let upgrading = priority_upgrade_marked(&destination);
    if destination.is_file() && !upgrading {
        crate::thumbnail_trace::event(path, "cache_generation", "already_ready");
        if std::env::var_os("PICASA_TRACE").is_some() {
            eprintln!(
                "PIC_THUMBNAIL cache_hit uri={path} cache={}",
                destination.display()
            );
        }
        return Ok(destination);
    }
    let legacy = flat_cache_path(path, mtime, size_bytes)?;
    if legacy.is_file() && !upgrading {
        crate::thumbnail_trace::event(path, "cache_generation", "legacy_cache_ready");
        // Do not move an entry from a GTK-visible lookup path. Keeping it is
        // safe, avoids a blocking migration, and preserves offline access.
        return Ok(legacy);
    }
    let legacy_failure_marker = legacy.with_extension("failed");
    if legacy_failure_marker.is_file() && known_decode_failure(path, &legacy) {
        crate::thumbnail_trace::event(path, "cache_generation", "legacy_decode_failure_suppressed");
        return Ok(legacy);
    }
    if failure_marker.is_file() {
        if !known_decode_failure(path, &destination) {
            // Legacy markers also recorded offline/read errors. Retry them
            // once; only confirmed decode failures now suppress future work.
            let _ = fs::remove_file(&failure_marker);
        } else {
            crate::thumbnail_trace::event(path, "cache_generation", "decode_failure_suppressed");
            return Ok(destination);
        }
    }
    let in_flight = IN_FLIGHT.get_or_init(|| Mutex::new(HashSet::new()));
    let claimed = in_flight
        .lock()
        .map_err(|_| anyhow::anyhow!("thumbnail in-flight registry poisoned"))?
        .insert(destination.clone());
    if !claimed {
        crate::thumbnail_trace::event(path, "cache_generation", "already_in_flight");
        return Ok(destination);
    }

    let result = create_uncached(path, &destination);
    if result.is_ok() {
        clear_priority_upgrade(&destination);
    }
    if let Ok(mut entries) = in_flight.lock() {
        entries.remove(&destination);
    }
    if let Err(error) = &result {
        let source_available = is_damaged_source(error)
            && crate::source::file_available(path);
        if source_available {
            // Avoid retrying a known corrupt/unsupported source on every launch.
            // The marker is keyed by the source fingerprint, so a changed file
            // naturally gets a new cache key and can be attempted again.
            mark_decode_failure(path, &destination);
            if let Some(reason) = confirmed_decode_failure_reason(error) {
                if let Err(report_error) = append_decode_issue(path, &reason) {
                    eprintln!("Could not write thumbnail issue report: {report_error}");
                }
            }
        }
    }
    if std::env::var_os("PICASA_TRACE").is_some() {
        match &result {
            Ok(cache) => eprintln!(
                "PIC_THUMBNAIL cache_write uri={path} cache={} elapsed_ms={}",
                cache.display(),
                started.elapsed().as_millis()
            ),
            Err(error) => eprintln!("PIC_THUMBNAIL failed uri={path} error={error:#}"),
        }
    }
    let outcome = match &result {
        Ok(_) => "ready".to_owned(),
        Err(error) => format!("error={error:#}"),
    };
    crate::thumbnail_trace::event(path, "cache_generation", &outcome);
    result
}

/// Whether `error` says the file itself cannot be decoded. A file that could
/// not be read is no such thing: it may be fine the next time.
fn is_damaged_source(error: &anyhow::Error) -> bool {
    !error
        .chain()
        .any(|cause| cause.is::<std::io::Error>() || cause.is::<glib::Error>())
}

fn confirmed_decode_failure_reason(error: &anyhow::Error) -> Option<String> {
    for cause in error.chain() {
        if let Some(error) = cause.downcast_ref::<image::ImageError>() {
            if let image::ImageError::Decoding(_) = error {
                return Some(format!("{error}"));
            }
            return None;
        }
        if let Some(error) = cause.downcast_ref::<rawler::RawlerError>() {
            if let rawler::RawlerError::DecoderFailed(message) = error {
                let message = message.to_ascii_lowercase();
                if message.contains("i/o error") || message.contains("read error") {
                    return None;
                }
                return Some(error.to_string());
            }
            return None;
        }
    }

    let message = format!("{error:#}");
    let lower = message.to_ascii_lowercase();
    if lower.contains("unsupported")
        || lower.contains("not supported")
        || lower.contains("cannot be scaled")
    {
        return None;
    }
    ["turbojpeg pixel decode failed", "turbojpeg header decode failed", "invalid jpeg header"]
        .iter()
        .any(|prefix| lower.contains(prefix))
        .then_some(message)
}

fn append_decode_issue(path: &str, reason: &str) -> std::io::Result<()> {
    let report_path = std::env::temp_dir().join("pic-thumbnail-issues.log");
    let mut report = fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(report_path)?;
    let clean = |value: &str| {
        value
            .replace('\\', "\\\\")
            .replace('\t', "\\t")
            .replace('\r', "\\r")
            .replace('\n', "\\n")
    };
    writeln!(
        report,
        "{}\tdecode failure\t{}\t{}",
        chrono::Local::now().to_rfc3339(),
        clean(path),
        clean(reason)
    )
}

const DECODE_FAILURE_MARKER: &[u8] = b"thumbnail decode failed v2\n";
/// Before v3 a stopped or broken read from a share was marked as well.
const NETWORK_DECODE_FAILURE_MARKER: &[u8] = b"thumbnail decode failed v3\n";
/// Before v4 a long film on a share was marked for its large index (#240).
const NETWORK_CLIP_FAILURE_MARKER: &[u8] = b"thumbnail decode failed v4\n";

fn decode_failure_marker(path: &str) -> &'static [u8] {
    if path.starts_with("nfs://") || path.starts_with("smb://") {
        if crate::clip::is_clip(path) {
            NETWORK_CLIP_FAILURE_MARKER
        } else {
            NETWORK_DECODE_FAILURE_MARKER
        }
    } else {
        DECODE_FAILURE_MARKER
    }
}

/// Remember that this version of the photo cannot be decoded.
pub(crate) fn mark_decode_failure(path: &str, destination: &Path) {
    let _ = fs::write(destination.with_extension("failed"), decode_failure_marker(path));
}

pub(crate) fn known_decode_failure(path: &str, destination: &Path) -> bool {
    !is_heif(path)
        && fs::read(destination.with_extension("failed"))
            .is_ok_and(|contents| contents == decode_failure_marker(path))
}

/// Forget that a catalogued photo could not be decoded, so it is tried again.
/// Returns the photo's modification time and size.
pub(crate) fn forget_decode_failure(library: &Path, path: &str) -> (Option<i64>, Option<i64>) {
    let (mtime, size_bytes) = crate::db::open_existing(library)
        .ok()
        .and_then(|db| crate::db::photo_by_path(&db, path).ok().flatten())
        .map(|photo| (photo.mtime, photo.size_bytes))
        .unwrap_or((None, None));
    for preview in [
        cache_path(path, mtime, size_bytes),
        flat_cache_path(path, mtime, size_bytes),
    ]
    .into_iter()
    .flatten()
    {
        let _ = fs::remove_file(preview.with_extension("failed"));
    }
    (mtime, size_bytes)
}

fn create_uncached(path: &str, destination: &PathBuf) -> Result<PathBuf> {
    create_uncached_with_max(path, destination, thumbnail_size())
}

fn create_uncached_with_max(path: &str, destination: &PathBuf, max_edge: u32) -> Result<PathBuf> {
    if let Some(parent) = destination.parent() {
        fs::create_dir_all(parent)?;
    }

    let mut remote_source_orientation = None;
    #[cfg(target_os = "linux")]
    let remote_raw = if crate::network_shares::private(path) && is_raw(path) {
        let (decoded, orientation) = decode_remote_raw_thumbnail(path, max_edge)?;
        remote_source_orientation = Some(orientation);
        Some(decoded.image)
    } else {
        None
    };
    #[cfg(not(target_os = "linux"))]
    let remote_raw: Option<image::RgbImage> = None;
    let source = if let Some(image) = remote_raw {
        image
    } else if is_raw(path) {
        decode_raw_thumbnail_with_max(path, max_edge)?.image
    } else if crate::clip::is_clip(path) {
        crate::clip::picture::still(path)?
    } else {
        let bytes = crate::source::read(path)?;
        if is_jpeg(path) {
            #[cfg(target_os = "linux")]
            if crate::network_shares::private(path) {
                // The original JPEG is already in memory for thumbnail
                // decoding. Read its orientation from those bytes instead of
                // issuing a second NFS/SMB metadata range request.
                remote_source_orientation = Some(jpeg_orientation_from_header(&bytes));
            }
            let decoded = decode_jpeg_turbo_with_max(&bytes, max_edge)
                .or_else(|_| decode_with_image(&bytes))?;
            color::color_manage_jpeg_rgb(&bytes, decoded.image, path)
        } else if is_heif(path) {
            decode_heif(&bytes)?.image
        } else if is_svg(path) {
            decode_svg_thumbnail_with_max(&bytes, max_edge)?.image
        } else {
            decode_with_image(&bytes)?.image
        }
    };

    // heif-oxide applies HEIF container transforms (`irot`/`imir`/`clap`) as
    // part of decoding, so its pixels already have display orientation. Do
    // not apply an EXIF orientation a second time; some HEIC files contain
    // both forms of orientation metadata.
    let orientation = if is_heif(path) || is_svg(path) || crate::clip::is_clip(path) {
        1
    } else {
        remote_source_orientation.unwrap_or_else(|| exif_orientation(path))
    };
    let source = apply_orientation(DynamicImage::ImageRgb8(source), orientation).to_rgb8();
    let resized = resize_with_max(source, max_edge)?;
    let output_width = resized.width();
    let output_height = resized.height();

    let mut encoded = Vec::new();
    JpegEncoder::new(&mut encoded).write_image(
        resized.as_raw(),
        output_width,
        output_height,
        ColorType::Rgb8.into(),
    )?;
    // Write beside the destination and rename so a concurrent reader (or the
    // in-place High quality upgrade) never observes a half-written JPEG.
    let temporary = destination.with_extension("thumb-tmp");
    if let Err(error) = fs::write(&temporary, encoded) {
        let _ = fs::remove_file(&temporary);
        return Err(error.into());
    }
    if let Err(error) = fs::rename(&temporary, destination) {
        let _ = fs::remove_file(&temporary);
        return Err(error.into());
    }
    Ok(destination.clone())
}

#[cfg(test)]
mod cache_layout_tests {
    use super::*;

    static NEXT: AtomicUsize = AtomicUsize::new(0);

    pub(super) fn fixture_for_wall() -> PathBuf {
        fixture()
    }

    fn fixture() -> PathBuf {
        let directory = std::env::temp_dir().join(format!(
            "pic-thumbnail-layout-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir_all(&directory).unwrap();
        directory
    }

    #[test]
    fn paths_are_deterministic_and_use_original_alphanumeric_shards() {
        let root = fixture();
        let first = cache_path_in(&root, "/photos/a.jpg", Some(1), Some(2));
        let second = cache_path_in(&root, "/photos/a.jpg", Some(1), Some(2));
        assert_eq!(first, second);
        assert!(first.starts_with(root.join("files")));
        let bucket = first
            .parent()
            .unwrap()
            .file_name()
            .unwrap()
            .to_str()
            .unwrap();
        assert_eq!(bucket.len(), 1);
        assert!(bucket.as_bytes()[0].is_ascii_alphanumeric());
        let _ = fs::remove_dir_all(root);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn native_network_jpegs_use_the_orientation_cache_version() {
        assert!(remote_jpeg("nfs://DietPi.local/photos/test.jpg"));
        assert!(remote_jpeg("smb://server/share/test.JPG"));
        assert!(!remote_jpeg("/photos/test.jpg"));
        assert!(!remote_jpeg("nfs://DietPi.local/photos/test.png"));
    }

    #[test]
    fn distinct_hash_prefixes_distribute_across_buckets() {
        let buckets: HashSet<_> = (0..2000u64)
            .map(|value| cache_shard_char(&format!("{value:04x}{value:060x}.jpg")).unwrap())
            .collect();
        assert_eq!(buckets.len(), 36);
    }

    #[test]
    fn existing_sharded_and_flat_entries_are_found_without_a_scan() {
        let root = fixture();
        let sharded = cache_path_in(&root, "/photos/sharded.jpg", Some(1), Some(2));
        fs::create_dir_all(sharded.parent().unwrap()).unwrap();
        fs::write(&sharded, b"jpeg").unwrap();
        assert_eq!(
            existing_cache_path_in(&root, "/photos/sharded.jpg", Some(1), Some(2)).unwrap(),
            Some(sharded)
        );
        let name = cache_file_name("/photos/flat.jpg", Some(3), Some(4));
        let flat = root.join(name);
        fs::write(&flat, b"jpeg").unwrap();
        assert_eq!(
            existing_cache_path_in(&root, "/photos/flat.jpg", Some(3), Some(4)).unwrap(),
            Some(flat)
        );
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn writing_a_thumbnail_creates_its_missing_shard_directory() {
        let root = fixture();
        let source = root.join("source.png");
        image::RgbImage::from_pixel(8, 6, image::Rgb([20, 90, 160]))
            .save(&source)
            .unwrap();
        let destination = cache_path_in(&root, "/photos/new.png", Some(5), Some(6));
        assert!(!destination.parent().unwrap().exists());
        create_uncached(source.to_str().unwrap(), &destination).unwrap();
        assert!(destination.is_file());
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn selected_quality_controls_new_jpeg_thumbnail_dimensions() {
        struct Restore(bool);
        impl Drop for Restore {
            fn drop(&mut self) {
                set_high_quality_thumbnails_enabled(self.0);
            }
        }
        let _restore = Restore(high_quality_thumbnails_enabled());
        let root = fixture();
        let source = root.join("quality.jpg");
        image::RgbImage::from_pixel(1200, 800, image::Rgb([90, 120, 150]))
            .save(&source)
            .unwrap();
        for (enabled, expected) in [(false, 320), (true, 640)] {
            set_high_quality_thumbnails_enabled(enabled);
            let destination = root.join(format!("selected-{expected}.jpg"));
            create_uncached(source.to_str().unwrap(), &destination).unwrap();
            let image = image::open(destination).unwrap();
            assert_eq!(image.width().max(image.height()), expected);
        }
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    #[ignore = "requires PICASA_TEST_JPEG"]
    fn selected_quality_controls_real_jpeg_thumbnail_dimensions() {
        selected_real_source_dimensions("PICASA_TEST_JPEG");
    }

    #[test]
    #[ignore = "requires PICASA_TEST_RAW_METADATA"]
    fn selected_quality_controls_real_nef_thumbnail_dimensions() {
        selected_real_source_dimensions("PICASA_TEST_RAW_METADATA");
    }

    fn selected_real_source_dimensions(variable: &str) {
        struct Restore(bool);
        impl Drop for Restore {
            fn drop(&mut self) {
                set_high_quality_thumbnails_enabled(self.0);
            }
        }
        let _restore = Restore(high_quality_thumbnails_enabled());
        let source = std::env::var(variable).unwrap();
        let root = fixture();
        for (enabled, expected) in [(false, 320), (true, 640)] {
            set_high_quality_thumbnails_enabled(enabled);
            let destination = root.join(format!("selected-{expected}.jpg"));
            create_uncached(&source, &destination).unwrap();
            let image = image::open(destination).unwrap();
            assert_eq!(image.width().max(image.height()), expected);
        }
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn exif_rotated_test_photo_is_cached_in_display_orientation() {
        let root = fixture();
        let source = root.join("source.jpg");
        let image = image::RgbImage::from_fn(16, 8, |x, _| {
            if x < 8 {
                image::Rgb([240, 10, 10])
            } else {
                image::Rgb([10, 10, 240])
            }
        });
        let mut bytes = Vec::new();
        let mut encoder = JpegEncoder::new_with_quality(&mut bytes, 100);
        // Little-endian TIFF with one IFD entry: orientation 6, clockwise 90 degrees.
        encoder
            .set_exif_metadata(vec![
                b'I', b'I', 42, 0, 8, 0, 0, 0, // TIFF header and IFD offset
                1, 0, // one IFD entry
                0x12, 0x01, 3, 0, 1, 0, 0, 0, 6, 0, 0, 0, // orientation SHORT = 6
                0, 0, 0, 0, // no next IFD
            ])
            .unwrap();
        encoder
            .write_image(image.as_raw(), 16, 8, ColorType::Rgb8.into())
            .unwrap();
        fs::write(&source, bytes).unwrap();

        let destination = root.join("oriented.jpg");
        create_uncached_with_max(source.to_str().unwrap(), &destination, 16).unwrap();
        let cached = image::open(&destination).unwrap().to_rgb8();
        assert_eq!(cached.dimensions(), (8, 16));
        // Clockwise rotation places the red left half above the blue right half.
        let top = cached.get_pixel(2, 2);
        let bottom = cached.get_pixel(2, 13);
        assert!(top[0] > 200 && top[2] < 60, "top pixel: {top:?}");
        assert!(
            bottom[2] > 200 && bottom[0] < 60,
            "bottom pixel: {bottom:?}"
        );
        let _ = fs::remove_dir_all(root);
    }
}
