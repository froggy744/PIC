struct DecodedThumbnailSource {
    image: image::RgbImage,
    source_width: u32,
    source_height: u32,
    scale: &'static str,
}

static VIEWER_ORIENTATION_CACHE: OnceLock<Mutex<HashMap<(PathBuf, u128), u16>>> = OnceLock::new();
// A 24MP Nikon developed into RGB16 occupies ~145 MiB. Allow one such
// source frame to survive the transition from 1:1 into Edit without
// forcing a second sensor decode, while keeping the cache bounded.
const VIEWER_NEF_SOURCE_CACHE_BYTES: usize = 192 * 1024 * 1024;

struct ViewerNefSourceCacheEntry {
    path: PathBuf,
    modified_ns: u128,
    file_size: u64,
    source_width: u32,
    source_height: u32,
    image: Arc<DynamicImage>,
    bytes: usize,
    /// Why this frame is the camera JPEG rather than the sensor develop.
    raw_fallback: Option<raw_source::RawFailure>,
}

/// The full-size decode of the photo in front of the viewer, for formats that
/// cannot decode at a reduced size (PNG, TIFF, WebP, ...). A fit decode of such
/// a file already produced every source pixel; keeping them lets 1:1 zoom skip
/// a second read + decode (~600 ms for a 6072x9000 PNG).
///
/// Ownership: the GTK thread names the photo in front and the decode request
/// that owns it (`viewer_retain_front`). Only that request, while it still has
/// consumers, may publish pixels, and only the native (1:1) request of that
/// owner takes them back out, so a stale or cancelled worker can neither
/// publish nor remove a newer request's pixels. One slot per viewer pane, at
/// most `VIEWER_RETAIN_LIMIT_BYTES` of decoded buffer across all panes, a
/// pane's slot dropped when that pane moves to another photo or closes.
/// Transient decode buffers and GPU textures are not counted here.
pub const VIEWER_RETAIN_LIMIT_BYTES: usize = 320 * 1024 * 1024;

#[cfg(test)]
static VIEWER_RETAIN_LIMIT_OVERRIDE: AtomicUsize = AtomicUsize::new(0);

fn viewer_retain_limit() -> usize {
    #[cfg(test)]
    {
        let limit = VIEWER_RETAIN_LIMIT_OVERRIDE.load(Ordering::Relaxed);
        if limit != 0 {
            return limit;
        }
    }
    VIEWER_RETAIN_LIMIT_BYTES
}

/// One viewer pane (the lightbox's picture today; Compare Mode will have
/// two). Retention and the foreground decode are tracked per pane, so one
/// pane's navigation never drops or blocks another pane's pixels.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ViewerPaneId(u64);

impl ViewerPaneId {
    /// A new id, never reused.
    pub fn next() -> Self {
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
        Self(NEXT.fetch_add(1, Ordering::Relaxed))
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct ViewerRetainPhoto {
    reference: String,
    fingerprint: crate::source::ViewerSourceFingerprint,
}

struct ViewerRetainedDecode {
    photo: ViewerRetainPhoto,
    image: Arc<DynamicImage>,
}

struct ViewerRetainState {
    /// Per pane: the photo in front and the request allowed to publish.
    fronts: Vec<(ViewerPaneId, ViewerRetainPhoto, Option<u64>)>,
    /// Per pane: the retained full-size decode, at most one each.
    slots: Vec<(ViewerPaneId, ViewerRetainedDecode)>,
}

impl ViewerRetainState {
    fn take_slot_if(
        &mut self,
        pane: ViewerPaneId,
        drop: impl Fn(&ViewerRetainedDecode) -> bool,
    ) -> Option<ViewerRetainedDecode> {
        let position = self
            .slots
            .iter()
            .position(|(owner, slot)| *owner == pane && drop(slot))?;
        Some(self.slots.swap_remove(position).1)
    }

    fn retained_bytes_except(&self, pane: ViewerPaneId) -> usize {
        self.slots
            .iter()
            .filter(|(owner, _)| *owner != pane)
            .map(|(_, slot)| slot.image.as_bytes().len())
            .sum()
    }
}

static VIEWER_RETAIN: Mutex<ViewerRetainState> = Mutex::new(ViewerRetainState {
    fronts: Vec::new(),
    slots: Vec::new(),
});

/// The decode request asking to publish or take retained pixels.
pub struct ViewerRetention<'a> {
    /// Unique id of the viewer request (never reused).
    pub owner: u64,
    /// False once the request lost every consumer (cancelled or superseded).
    pub active: &'a dyn Fn() -> bool,
}

/// Free evicted pixels off the calling (GTK) thread: unmapping a 150-300 MB
/// buffer stalls for tens of milliseconds.
fn viewer_retain_drop_later(slot: ViewerRetainedDecode, action: &str) {
    viewer_retain_trace(action, slot.image.as_bytes().len(), &slot.photo.reference);
    // If the spawn fails, the closure and the slot are dropped right here.
    let _ = std::thread::Builder::new()
        .name("viewer-retain-drop".to_string())
        .spawn(move || drop(slot));
}

fn viewer_retain_trace(action: &str, bytes: usize, reference: &str) {
    if std::env::var_os("PICASA_TRACE").is_some() {
        eprintln!(
            "PIC_DECODE stage=full_decode_retain action={action} bytes={bytes} uri={}",
            viewer_trace_reference(reference),
        );
    }
}

/// Name the photo now in front of `pane` (GTK thread). Drops pixels the pane
/// kept for any other photo; `owner` is the request that may publish for this
/// one. Other panes' pixels are left alone.
pub fn viewer_retain_front(
    pane: ViewerPaneId,
    reference: &str,
    fingerprint: crate::source::ViewerSourceFingerprint,
    owner: Option<u64>,
) {
    let photo = ViewerRetainPhoto {
        reference: reference.to_owned(),
        fingerprint,
    };
    let dropped = {
        let mut state = VIEWER_RETAIN.lock().unwrap();
        let dropped = state.take_slot_if(pane, |slot| slot.photo != photo);
        state.fronts.retain(|(front_pane, _, _)| *front_pane != pane);
        state.fronts.push((pane, photo, owner));
        dropped
    };
    if let Some(slot) = dropped {
        viewer_retain_drop_later(slot, "release_navigation");
    }
}

/// Drop `pane`'s retained full-size decode and forget its photo in front.
/// Called when the pane's viewer closes.
pub fn release_viewer_full_decode(pane: ViewerPaneId) {
    let dropped = {
        let mut state = VIEWER_RETAIN.lock().unwrap();
        state.fronts.retain(|(front_pane, _, _)| *front_pane != pane);
        state.take_slot_if(pane, |_| true)
    };
    if let Some(slot) = dropped {
        viewer_retain_drop_later(slot, "release_close");
    }
}

/// Bytes currently retained across all panes (tests).
#[cfg(test)]
fn viewer_retained_bytes() -> usize {
    VIEWER_RETAIN
        .lock()
        .unwrap()
        .slots
        .iter()
        .map(|(_, slot)| slot.image.as_bytes().len())
        .sum()
}

fn viewer_retain_lookup(photo: &ViewerRetainPhoto) -> Option<Arc<DynamicImage>> {
    VIEWER_RETAIN
        .lock()
        .unwrap()
        .slots
        .iter()
        .find(|(_, slot)| slot.photo == *photo)
        .map(|(_, slot)| slot.image.clone())
}

/// The pane whose photo in front is `photo` and whose publishing request is
/// `retention`'s, while that request is still active. Request ids are never
/// reused, so at most one pane matches.
fn viewer_retain_owner_pane(
    state: &ViewerRetainState,
    photo: &ViewerRetainPhoto,
    retention: &ViewerRetention<'_>,
) -> Option<ViewerPaneId> {
    let pane = state
        .fronts
        .iter()
        .find(|(_, front, owner)| front == photo && *owner == Some(retention.owner))
        .map(|(pane, _, _)| *pane)?;
    (retention.active)().then_some(pane)
}

/// Keep `image` for the photo in front. The ownership check and the store
/// happen under one lock, so a request cancelled or superseded on the GTK
/// thread (which updates `front` under the same lock) cannot publish late.
fn viewer_retain_publish(
    photo: &ViewerRetainPhoto,
    retention: &ViewerRetention<'_>,
    image: &Arc<DynamicImage>,
) -> &'static str {
    let bytes = image.as_bytes().len();
    let mut state = VIEWER_RETAIN.lock().unwrap();
    let Some(pane) = viewer_retain_owner_pane(&state, photo, retention) else {
        return "skip_not_owner";
    };
    // One budget for all panes. Another pane's pixels are never evicted to
    // make room; this pane's own older slot is replaced below.
    if bytes.saturating_add(state.retained_bytes_except(pane)) > viewer_retain_limit() {
        return "skip_limit";
    }
    let replaced = state.take_slot_if(pane, |_| true);
    state.slots.push((
        pane,
        ViewerRetainedDecode {
            photo: photo.clone(),
            image: image.clone(),
        },
    ));
    drop(state);
    // The pane's previous slot is for this photo (navigation already dropped
    // any other), so this only frees a superseded copy, off the lock.
    drop(replaced);
    "publish"
}

/// Hand the retained pixels to the owner's 1:1 decode, which keeps them as
/// its native texture; holding both would double the memory at 1:1.
fn viewer_retain_take(
    photo: &ViewerRetainPhoto,
    retention: &ViewerRetention<'_>,
    image: &Arc<DynamicImage>,
) -> bool {
    let mut state = VIEWER_RETAIN.lock().unwrap();
    let Some(pane) = viewer_retain_owner_pane(&state, photo, retention) else {
        return false;
    };
    state
        .take_slot_if(pane, |slot| Arc::ptr_eq(&slot.image, image))
        .is_some()
}

static VIEWER_NEF_SOURCE_CACHE: OnceLock<Mutex<VecDeque<ViewerNefSourceCacheEntry>>> =
    OnceLock::new();
#[cfg(target_os = "linux")]
static REMOTE_JPEG_ORIENTATION_CACHE: OnceLock<Mutex<HashMap<(String, i64, i64), u16>>> =
    OnceLock::new();

fn is_jpeg(path: &str) -> bool {
    crate::image_format::uses(path, crate::image_format::DecoderKind::TurboJpeg)
}

fn is_heif(path: &str) -> bool {
    crate::image_format::uses(path, crate::image_format::DecoderKind::Heif)
}

fn is_raw(path: &str) -> bool {
    crate::image_format::uses(path, crate::image_format::DecoderKind::Raw)
}

fn is_svg(path: &str) -> bool {
    crate::image_format::uses(path, crate::image_format::DecoderKind::Svg)
}

fn decode_heif(bytes: &[u8]) -> Result<DecodedThumbnailSource> {
    let decoded = heif_oxide::decode_bytes(bytes).context("HEIC/HEIF decode failed")?;
    let image = image::RgbaImage::from_raw(decoded.width, decoded.height, decoded.to_rgba8())
        .context("HEIC/HEIF decoder returned an invalid pixel buffer")?;
    Ok(DecodedThumbnailSource {
        source_width: decoded.width,
        source_height: decoded.height,
        image: DynamicImage::ImageRgba8(image).to_rgb8(),
        scale: "1/1",
    })
}

fn is_nikon_raw(path: &str) -> bool {
    crate::image_format::for_path(path).is_some_and(|format| format.id == "nikon_raw")
}

/// A RAW whose thumbnail comes from the camera's JPEG at thumbnail size, so
/// several can be made at once. Network files other than NEF are read whole.
fn thumbnail_from_camera_jpeg(path: &str) -> bool {
    #[cfg(target_os = "linux")]
    if crate::network_shares::private(path) {
        return is_nikon_raw(path);
    }
    is_nikon_raw(path)
        || Path::new(path).extension().is_some_and(|extension| {
            ["arw", "cr2", "cr3", "raf", "rw2"]
                .iter()
                .any(|camera| extension.eq_ignore_ascii_case(camera))
        })
}

fn is_dng(path: &str) -> bool {
    crate::image_format::for_path(path).is_some_and(|format| format.id == "dng")
}

fn decode_viewer_jpeg(
    bytes: &[u8],
    target_width: u32,
    target_height: u32,
    reference: &str,
) -> Result<DynamicImage> {
    if !color::jpeg_has_icc_profile(bytes) {
        if std::env::var_os("PICASA_TRACE").is_some() {
            eprintln!(
                "COLOR TRACE jpeg_icc path={} status=none assume=sRGB",
                viewer_trace_reference(reference),
            );
        }
        if let Ok(image) = decode_jpeg_turbo_rgba_with_target(bytes, target_width, target_height) {
            return Ok(DynamicImage::ImageRgba8(image));
        }
    }
    let decoded = decode_jpeg_turbo_with_target(bytes, target_width, target_height)
        .or_else(|_| decode_with_image(bytes))?;
    let corrected = color::color_manage_jpeg_rgb(bytes, decoded.image, reference);
    Ok(DynamicImage::ImageRgb8(corrected))
}

/// A display source with no sensor development or full-image RAW fallback.
/// Read network JPEG orientation from the same bytes as the pixels.
pub(crate) fn home_source(reference: &str, target: u32) -> Result<DynamicImage> {
    let jpeg = |bytes: &[u8]| decode_viewer_jpeg(bytes, target, target, reference);
    let (image, orientation) = if is_nikon_raw(reference) {
        let bytes = if crate::network_shares::private(reference) {
            remote_nef_embedded_jpeg(reference, true)?
        } else {
            nef_embedded_preview(&crate::source::materialize(reference)?)?
        }
        .context("no embedded Nikon preview")?;
        (jpeg(&bytes)?, exif_orientation(reference))
    } else if is_raw(reference) {
        rawler_decode(reference, "home_preview", || {
            if is_dng(reference) && crate::network_shares::private(reference) {
                let mut reader = RemoteNefReader::open(reference)?;
                let size = reader.size;
                let preview = dng_embedded_preview_from_reader(&mut reader, size)?
                    .context("no embedded DNG preview")?;
                reader.seek(SeekFrom::Start(0))?;
                return Ok((
                    DynamicImage::ImageRgb8(preview.image),
                    orientation_from_container(&mut reader),
                ));
            }
            let (source, orientation) = if reference.contains("://") {
                let bytes = crate::source::read(reference)?;
                let orientation = orientation_from_container(&mut Cursor::new(&bytes));
                let source = rawler::rawsource::RawSource::new_from_shared_vec(Arc::new(bytes))
                    .with_path(Path::new(reference));
                (source, orientation)
            } else {
                let local = crate::source::materialize(reference)?;
                let orientation = exif_orientation(reference);
                if is_dng(reference) {
                    if let Some(preview) = dng_embedded_preview(&local)? {
                        return Ok((DynamicImage::ImageRgb8(preview.image), orientation));
                    }
                }
                (rawler::rawsource::RawSource::new(&local)?, orientation)
            };
            let image = rawler::get_decoder(&source)?
                .preview_image(&source, &rawler::decoders::RawDecodeParams::default())?
                .context("no embedded RAW preview")?;
            Ok((image, orientation))
        })?
    } else if crate::clip::is_clip(reference) {
        (DynamicImage::ImageRgb8(crate::clip::picture::still(reference)?), 1)
    } else {
        let bytes = crate::source::read(reference)?;
        if is_jpeg(reference) {
            (jpeg(&bytes)?, jpeg_orientation_from_header(&bytes))
        } else if is_heif(reference) {
            (DynamicImage::ImageRgb8(decode_heif(&bytes)?.image), 1)
        } else if is_svg(reference) {
            let (_, w, h) = load_svg_pixbuf(&bytes, 1, 1)?;
            let scale = target as f64 / w.min(h).max(1) as f64;
            let (pixels, _, _) = decode_svg_rgba(
                &bytes,
                (w as f64 * scale).ceil().min(8192.) as u32,
                (h as f64 * scale).ceil().min(8192.) as u32,
            )?;
            (DynamicImage::ImageRgba8(pixels), 1)
        } else {
            (
                image::load_from_memory(&bytes)?,
                orientation_from_container(&mut Cursor::new(&bytes)),
            )
        }
    };
    Ok(apply_orientation(image, orientation))
}

fn decode_nef_jpeg_thumbnail(
    bytes: &[u8],
    max_edge: u32,
    reference: &str,
) -> Result<DecodedThumbnailSource> {
    let mut decoded = decode_jpeg_turbo_with_scale(bytes, |header| {
        embedded_scale_for(header.width, header.height, max_edge)
    })
    .or_else(|_| decode_with_image(bytes))?;
    decoded.image = color::color_manage_jpeg_rgb(bytes, decoded.image, reference);
    Ok(decoded)
}

/// Nikon sensor-to-display rendering (native detail, Edit, full-size Export).
/// The embedded JPEG is not examined or blended into this sensor-derived
/// output. PIC applies the file's calibration and its own tone/colour stage.
fn develop_nef_scene_frame(
    raw_source: &rawler::rawsource::RawSource,
    reference: &str,
) -> Result<DynamicImage> {
    let started = std::time::Instant::now();
    let image = rawler_decode(reference, "nef_scene_v2", || {
        let trace = std::env::var_os("PICASA_TRACE").is_some();
        let decoder_started = trace.then(std::time::Instant::now);
        let decoder = rawler::get_decoder(raw_source)?;
        let params = rawler::decoders::RawDecodeParams::default();
        let unpack_started = trace.then(std::time::Instant::now);
        let pixels = decoder.raw_image(raw_source, &params, false)?;
        if let (Some(decoder_started), Some(unpack_started)) = (decoder_started, unpack_started) {
            eprintln!(
                "PIC_DECODE stage=nef_sensor_unpack decoder_ms={:.3} elapsed_ms={:.3}",
                (unpack_started - decoder_started).as_secs_f64() * 1000.0,
                unpack_started.elapsed().as_secs_f64() * 1000.0,
            );
        }
        crate::develop::develop_rgba8(&pixels, crate::develop::DevelopSize::Full)
            .map(DynamicImage::ImageRgba8)
    })?;
    if std::env::var_os("PICASA_TRACE").is_some() {
        eprintln!(
            "PIC_DECODE stage=nef_scene_v2 elapsed_ms={:.3} image={}x{}",
            started.elapsed().as_secs_f64() * 1000.0,
            image.width(),
            image.height()
        );
    }
    Ok(image)
}

/// [`develop_nef_scene_frame`], or the full-size camera JPEG when the RAW
/// source says the sensor data is unsupported (e.g. Nikon High
/// Efficiency★). Returns the failure that caused a fallback, so callers can
/// say so instead of calling the photo corrupt. Candidate 44, issue #282.
fn develop_nef_or_camera_jpeg(
    raw_source: &rawler::rawsource::RawSource,
    reference: &str,
    camera_jpeg: Option<&[u8]>,
) -> Result<(DynamicImage, Option<raw_source::RawFailure>)> {
    let error = match develop_nef_scene_frame(raw_source, reference) {
        Ok(image) => return Ok((image, None)),
        Err(error) => error,
    };
    let failure = raw_source::RawFailure::classify(&error);
    let Some(bytes) = camera_jpeg.filter(|_| failure.falls_back_to_camera_jpeg(true)) else {
        return Err(error);
    };
    let (width, height) = jpeg_dimensions(bytes)?;
    let image = decode_viewer_jpeg(bytes, width, height, reference)?;
    if std::env::var_os("PICASA_TRACE").is_some() {
        eprintln!(
            "PIC_DECODE stage=raw_source_fallback source=camera_jpeg output={}x{} reason={failure:?} path={}",
            image.width(),
            image.height(),
            viewer_trace_reference(reference),
        );
    }
    Ok((image, Some(failure)))
}

/// Account for the real pixel storage, not the 8-bit display representation.
fn viewer_nef_cached_image_bytes(image: &DynamicImage) -> Option<usize> {
    match image {
        DynamicImage::ImageRgb8(pixels) => Some(pixels.as_raw().len()),
        DynamicImage::ImageRgba8(pixels) => Some(pixels.as_raw().len()),
        DynamicImage::ImageRgb16(pixels) => pixels.as_raw().len().checked_mul(2),
        DynamicImage::ImageRgba16(pixels) => pixels.as_raw().len().checked_mul(2),
        _ => None,
    }
}

fn viewer_nef_source_fingerprint(path: &Path) -> Option<(u128, u64)> {
    let metadata = std::fs::metadata(path).ok()?;
    let modified_ns = metadata
        .modified()
        .ok()?
        .duration_since(std::time::UNIX_EPOCH)
        .ok()?
        .as_nanos();
    Some((modified_ns, metadata.len()))
}

#[cfg(test)]
mod nef_high_precision_cache_tests {
    use super::*;

    #[test]
    fn accurately_counts_high_precision_frame_bytes() {
        let rgb = DynamicImage::ImageRgb16(image::ImageBuffer::from_pixel(
            6016, 4016, image::Rgb([0u16; 3])
        ));
        let bytes = viewer_nef_cached_image_bytes(&rgb).expect("RGB16 supported");
        assert_eq!(bytes, 6016 * 4016 * 3 * 2);
        assert!(bytes <= VIEWER_NEF_SOURCE_CACHE_BYTES,
            "24MP 16-bit sensor frame should be cacheable");
    }

    #[test]
    fn embedded_nef_fit_never_reuses_sensor_cache_frame() {
        assert!(!viewer_requests_native_pixels(6016, 4016, 1, 1440, 900));
        assert!(viewer_requests_native_pixels(6016, 4016, 1, u32::MAX, u32::MAX));
    }

    #[test]
    fn counts_8bit_and_16bit_buffers_using_actual_storage() {
        let rgb8 = DynamicImage::ImageRgb8(image::RgbImage::new(2, 3));
        let rgb16 = DynamicImage::ImageRgb16(image::ImageBuffer::<image::Rgb<u16>, Vec<u16>>::new(2, 3));
        assert_eq!(viewer_nef_cached_image_bytes(&rgb8), Some(18));
        assert_eq!(viewer_nef_cached_image_bytes(&rgb16), Some(36));
    }
}

/// A kept frame for a native request; only a foreground hit makes it the
/// newest (candidate 78).
fn viewer_nef_source_cache_lookup(
    path: &Path,
    orientation: u16,
    viewport_width: u32,
    viewport_height: u32,
    intent: crate::develop::DevelopIntent,
) -> Option<(Arc<DynamicImage>, u32, u32, Option<raw_source::RawFailure>)> {
    let (modified_ns, file_size) = viewer_nef_source_fingerprint(path)?;
    let cache = VIEWER_NEF_SOURCE_CACHE.get_or_init(|| Mutex::new(VecDeque::new()));
    let mut cache = cache.lock().ok()?;
    let position = cache.iter().position(|entry| {
        entry.path == path
            && entry.modified_ns == modified_ns
            && entry.file_size == file_size
    })?;
    let entry = cache.remove(position)?;
    let put_back = |cache: &mut VecDeque<ViewerNefSourceCacheEntry>, entry| match intent {
        crate::develop::DevelopIntent::Foreground => cache.push_front(entry),
        crate::develop::DevelopIntent::Background => cache.insert(position, entry),
    };
    // A cached full-resolution sensor frame must never replace Nikon's
    // embedded camera JPEG during Fit/bounded browsing. Cache only serves
    // native-resolution requests; the preview path remains instant.
    if !viewer_requests_native_pixels(
        entry.source_width,
        entry.source_height,
        orientation,
        viewport_width,
        viewport_height,
    ) {
        put_back(&mut cache, entry);
        return None;
    }
    let (target_width, target_height) = viewer_target_dimensions(
        entry.source_width,
        entry.source_height,
        orientation,
        viewport_width,
        viewport_height,
    );
    if entry.image.width() < target_width || entry.image.height() < target_height {
        put_back(&mut cache, entry);
        return None;
    }
    let image = entry.image.clone();
    let raw_fallback = entry.raw_fallback.clone();
    put_back(&mut cache, entry);
    Some((image, target_width, target_height, raw_fallback))
}

/// Files whose Legacy1 NEF frames the source cache keeps (tests).
#[cfg(test)]
pub(crate) fn viewer_nef_source_paths() -> Vec<PathBuf> {
    VIEWER_NEF_SOURCE_CACHE
        .get()
        .map(|cache| {
            let cache = cache.lock().unwrap_or_else(|e| e.into_inner());
            cache.iter().map(|entry| entry.path.clone()).collect()
        })
        .unwrap_or_default()
}

/// Take every frame out of the Legacy1 NEF source cache (the last viewer
/// pane or editor closed; see `crate::full_resolution`).
pub fn release_viewer_nef_sources() -> crate::full_resolution::Released {
    let frames: Vec<ViewerNefSourceCacheEntry> = VIEWER_NEF_SOURCE_CACHE
        .get()
        .map(|cache| cache.lock().unwrap_or_else(|e| e.into_inner()).drain(..).collect())
        .unwrap_or_default();
    // The viewer-size Scene2 results go with them (rotation reuse).
    let (scene2, scene2_bytes) = scene2_viewer_frames().take_all();
    let bytes = frames.iter().map(|entry| entry.bytes).sum::<usize>() + scene2_bytes;
    crate::full_resolution::Released::new((frames, scene2), bytes)
}

fn viewer_nef_source_cache_insert(
    path: &Path,
    source_width: u32,
    source_height: u32,
    image: Arc<DynamicImage>,
    raw_fallback: Option<raw_source::RawFailure>,
) {
    let Some((modified_ns, file_size)) = viewer_nef_source_fingerprint(path) else {
        return;
    };
    let Some(bytes) = viewer_nef_cached_image_bytes(image.as_ref()) else {
        return;
    };
    if bytes > VIEWER_NEF_SOURCE_CACHE_BYTES {
        return;
    }
    let cache = VIEWER_NEF_SOURCE_CACHE.get_or_init(|| Mutex::new(VecDeque::new()));
    let mut cache = cache.lock().expect("NEF source cache lock");
    cache.retain(|entry| entry.path != path);
    cache.push_front(ViewerNefSourceCacheEntry {
        path: path.to_path_buf(),
        modified_ns,
        file_size,
        source_width,
        source_height,
        image,
        bytes,
        raw_fallback,
    });
    let mut total_bytes: usize = cache.iter().map(|entry| entry.bytes).sum();
    if std::env::var_os("PICASA_TRACE").is_some() {
        let entry = cache.front().expect("inserted NEF source cache entry");
        eprintln!(
            "PIC_DECODE source_frame_cache result=insert size={}x{} bytes={} retained_bytes={}",
            entry.image.width(),
            entry.image.height(),
            entry.bytes,
            total_bytes,
        );
    }
    while total_bytes > VIEWER_NEF_SOURCE_CACHE_BYTES && cache.len() > 1 {
        if let Some(removed) = cache.pop_back() {
            total_bytes = total_bytes.saturating_sub(removed.bytes);
        }
    }
}

#[cfg(test)]
fn decode_raw_thumbnail(reference: &str) -> Result<DecodedThumbnailSource> {
    decode_raw_thumbnail_with_max(reference, thumbnail_size())
}

fn decode_raw_thumbnail_with_max(reference: &str, max_edge: u32) -> Result<DecodedThumbnailSource> {
    decode_raw_thumbnail_inner(reference, max_edge)
}

fn decode_raw_thumbnail_inner(reference: &str, max_edge: u32) -> Result<DecodedThumbnailSource> {
    #[cfg(target_os = "linux")]
    if crate::network_shares::private(reference) {
        return decode_remote_raw_thumbnail(reference, max_edge).map(|(image, _)| image);
    }
    let local_path = crate::source::materialize(reference)?;
    let mut failures = Vec::new();

    if is_dng(reference) {
        match rawler_decode(reference, "thumbnail_dng_embedded", || {
            dng_thumbnail_preview(&local_path, max_edge)
        }) {
            Ok(Some(preview)) => return Ok(preview),
            Ok(None) => {},
            Err(error) => failures.push(format!("Samsung embedded preview: {error}")),
        }
    }

    // Read Nikon embedded images directly before asking rawler to decode;
    // applying them to DNG/CR2/ARW/etc. can misinterpret unrelated TIFF data.
    if is_nikon_raw(reference) {
        if let Ok(Some(bytes)) = nef_thumbnail_jpeg(&local_path, max_edge) {
            if let Ok(mut decoded) = decode_nef_jpeg_thumbnail(&bytes, max_edge, reference) {
                decoded.scale = "smallest sufficient camera JPEG";
                return Ok(decoded);
            }
        }
        for largest in [true, false] {
            let bytes = if largest {
                nef_embedded_preview(&local_path)
            } else {
                nef_embedded_thumbnail(&local_path)
            };
            match bytes {
                Ok(Some(bytes)) => {
                    // Preserve preview quality while TurboJPEG decodes directly
                    // at thumbnail scale rather than at camera resolution.
                    match decode_nef_jpeg_thumbnail(&bytes, max_edge, reference) {
                        Ok(mut decoded) => {
                            decoded.scale = if largest {
                                "embedded JPEG preview"
                            } else {
                                "embedded JPEG thumbnail"
                            };
                            return Ok(decoded);
                        }
                        Err(error) => failures.push(format!("Nikon JPEG preview decode: {error}")),
                    }
                }
                Ok(None) => failures.push("Nikon JPEG preview: not found".into()),
                Err(error) => failures.push(format!("Nikon JPEG preview: {error}")),
            }
        }
        match nef_uncompressed_thumbnail(&local_path) {
            Ok(Some(thumbnail)) => return Ok(thumbnail),
            Ok(None) => failures.push("Nikon uncompressed thumbnail: not found".into()),
            Err(error) => failures.push(format!("Nikon uncompressed thumbnail: {error}")),
        }
    }

    // The camera's JPEG, decoded at thumbnail size like a NEF's. Any problem
    // here leaves the photo to the slower ways below.
    if let Ok(Some(mut decoded)) = rawler_decode(reference, "thumbnail_camera_jpeg", || {
        let source = rawler::rawsource::RawSource::new_on_demand(&local_path)?;
        rawler::get_decoder(&source)?
            .preview_jpeg(&source, &rawler::decoders::RawDecodeParams::default())?
            .map(|bytes| decode_nef_jpeg_thumbnail(&bytes, max_edge, reference))
            .transpose()
    }) {
        decoded.scale = "camera JPEG";
        return Ok(decoded);
    }

    // Call the embedded-image methods directly. The analyze helpers silently
    // fall back to full RAW development when an embedded image is absent.
    match rawler_decode(reference, "thumbnail_preview", || {
        let source = rawler::rawsource::RawSource::new(&local_path)?;
        rawler::get_decoder(&source)?
            .preview_image(&source, &rawler::decoders::RawDecodeParams::default())?
            .context("no embedded RAW preview")
    }) {
        Ok(image) => {
            let source_width = image.width();
            let source_height = image.height();

            return Ok(DecodedThumbnailSource {
                image: image.to_rgb8(),
                source_width,
                source_height,
                scale: "raw preview",
            });
        }
        Err(error) => {
            failures.push(format!("preview extraction: {error}"));
        }
    }

    match rawler_decode(reference, "thumbnail", || {
        let source = rawler::rawsource::RawSource::new(&local_path)?;
        rawler::get_decoder(&source)?
            .thumbnail_image(&source, &rawler::decoders::RawDecodeParams::default())?
            .context("no embedded RAW thumbnail")
    }) {
        Ok(image) => {
            let source_width = image.width();
            let source_height = image.height();
            return Ok(DecodedThumbnailSource {
                image: image.to_rgb8(),
                source_width,
                source_height,
                scale: "raw thumbnail",
            });
        }
        Err(error) => {
            failures.push(format!("thumbnail extraction: {error}"));
        }
    }

    // Samsung DNGs can have an incomplete preview after intact sensor data.
    // Only try the expensive recovery after both embedded strategies fail.
    if is_dng(reference) {
        match decode_dng_sensor_thumbnail_with_max(&local_path, max_edge) {
            Ok(decoded) => return Ok(decoded),
            Err(error) => failures.push(format!("full RAW recovery: {error:#}")),
        }
    }
    Err(anyhow::anyhow!(
        "RAW thumbnail strategies failed: {}",
        failures.join("; ")
    ))
}

fn decode_dng_sensor_thumbnail_with_max(
    path: &Path,
    max_edge: u32,
) -> Result<DecodedThumbnailSource> {
    // Serialize full-sensor recovery across bulk and visible workers, and
    // keep rawler's internal Rayon work off the unbounded global pool.
    static POOL: OnceLock<
        std::result::Result<Mutex<rayon::ThreadPool>, rayon::ThreadPoolBuildError>,
    > = OnceLock::new();
    let pool = POOL.get_or_init(|| {
        rayon::ThreadPoolBuilder::new()
            .num_threads(1)
            .build()
            .map(Mutex::new)
    });
    let pool = pool
        .as_ref()
        .map_err(|error| anyhow::anyhow!("DNG recovery pool: {error}"))?;
    let pool = pool
        .lock()
        .map_err(|_| anyhow::anyhow!("DNG recovery pool poisoned"))?;
    let path = path.to_owned();
    let (send, receive) = std::sync::mpsc::sync_channel(1);
    pool.spawn(move || {
        let result = (|| -> Result<DecodedThumbnailSource> {
            let image = rawler_decode(&path.to_string_lossy(), "thumbnail_full", || {
                Ok(rawler::analyze::extract_full_pixels(
                    &path,
                    &rawler::decoders::RawDecodeParams::default(),
                )?)
            })?;
            let (source_width, source_height) = (image.width(), image.height());
            Ok(DecodedThumbnailSource {
                image: resize_with_max(image.into_rgb8(), max_edge)?,
                source_width,
                source_height,
                scale: "full RAW recovery",
            })
        })();
        let _ = send.send(result);
    });
    // Blocking receive deliberately avoids install(): a caller in a Rayon
    // batch must not steal another recovery task while holding this mutex.
    receive.recv().context("DNG recovery worker disconnected")?
}

/// Decode a display-quality image for the lightbox. `viewport_width` and
/// `viewport_height` are physical display pixels, already adjusted for any
/// user rotation. Nikon Fit uses the embedded JPEG; native detail uses the
/// sensor-derived scene renderer with the per-file camera colour calibration.
/// JPEG sources retain TurboJPEG's native DCT scaling.
#[cfg_attr(not(test), allow(dead_code))] // tests; the app decodes with a source or a recipe
pub fn decode_for_viewer(
    reference: &str,
    viewport_width: u32,
    viewport_height: u32,
) -> Result<image::RgbaImage> {
    decode_for_viewer_with_cancel(reference, viewport_width, viewport_height, None, || false)
}

/// Long edge of a local, non-RAW original, read from its file header, or
/// `None` (RAW, remote or unreadable). Renderers that decode a reduced copy
/// use it to size effects in source pixels; EXIF orientation keeps the long
/// edge.
pub fn source_long_edge(reference: &str) -> Option<u32> {
    if is_raw(reference) || reference.contains("://") {
        return None;
    }
    let (width, height) = image::image_dimensions(reference).ok()?;
    Some(width.max(height))
}

/// Decode a RAW original for an export whose output long edge is
/// `output_fraction` × the decoded long edge and is fitted to `max_edge`.
/// A local Nikon NEF whose half-size sensor develop (each 2×2 Bayer block one
/// pixel, no interpolation) still covers `max_edge` with 1.5× to spare is
/// developed at half size, about four times less work; anything else
/// decodes at full size. Returns where the pixels came from (candidate 44).
pub fn decode_raw_source_for_export_sized(
    reference: &str,
    max_edge: u32,
    output_fraction: f32,
) -> Result<(image::RgbaImage, SourceProvenance)> {
    let eligible = max_edge > 0
        && output_fraction > 0.0
        && is_nikon_raw(reference)
        && !reference.contains("://")
        && std::env::var_os("PIC_NEF_HALF_EXPORT").is_none_or(|value| value != "0");
    if eligible {
        match develop_nef_half_for_export(reference, max_edge, output_fraction) {
            Ok(Some(image)) => return Ok((image, SourceProvenance::Decoded)),
            Ok(None) => {}
            // An unsupported codec falls back to the camera JPEG below.
            Err(error)
                if raw_source::RawFailure::classify(&error).falls_back_to_camera_jpeg(true) => {}
            Err(error) => return Err(error),
        }
    }
    anyhow::ensure!(is_raw(reference), "not a supported RAW source: {reference}");
    // An export keeps no NEF frame: it would push out the viewer's
    // (candidate 78).
    decode_for_viewer_with_provenance(
        reference,
        u32::MAX,
        u32::MAX,
        None,
        None,
        crate::develop::DevelopIntent::Background,
        || false,
    )
}

/// A Scene2 develop of a RAW, local or remote (candidate 45): the recipe's
/// RAW-stage `settings` act on the sensor data. Oriented like every viewer
/// decode. `Ok(None)` means "show it the way Legacy1 does": not a RAW, a
/// sensor layout Scene2 cannot develop, or unsupported sensor data that
/// falls back to the camera JPEG (candidate 44). Malformed files and
/// cancellation are errors and never fall back. `intent` decides only what
/// the develop cache keeps (candidate 78).
pub fn decode_scene2_float(
    reference: &str,
    settings: &crate::develop::Scene2Settings,
    size: crate::develop::DevelopSize,
    intent: crate::develop::DevelopIntent,
    cancelled: &(dyn Fn() -> bool + Sync),
) -> Result<Option<image::Rgba32FImage>> {
    if !is_raw(reference) {
        return Ok(None);
    }
    let started = std::time::Instant::now();
    let image = match crate::develop::scene2_float(
        Path::new(reference),
        size,
        settings,
        intent,
        cancelled,
    ) {
        Ok(image) => image,
        Err(error) if error.downcast_ref::<crate::develop::UnsupportedLayout>().is_some() => {
            return Ok(None)
        }
        Err(error)
            if raw_source::RawFailure::classify(&error).falls_back_to_camera_jpeg(true) =>
        {
            return Ok(None)
        }
        Err(error) => return Err(error),
    };
    let oriented = apply_orientation(
        DynamicImage::ImageRgba32F(image),
        exif_orientation(reference),
    )
    .into_rgba32f();
    if std::env::var_os("PICASA_TRACE").is_some() {
        eprintln!(
            "PIC_DECODE stage=scene2 size={size:?} elapsed_ms={:.3} output={}x{}",
            started.elapsed().as_secs_f64() * 1000.0,
            oriented.width(),
            oriented.height(),
        );
    }
    Ok(Some(oriented))
}

/// A Scene2 drag draft of a RAW (`develop::scene2_draft_float`) at
/// the native frame's oriented size: the small draft is oriented first
/// (cheap), then each of its pixels fills its block. `None` when the photo
/// has no developed full-size frame yet, or for anything [`decode_scene2_float`]
/// would not develop.
pub fn decode_scene2_draft_float(
    reference: &str,
    settings: &crate::develop::Scene2Settings,
    step: u32,
) -> Result<Option<image::Rgba32FImage>> {
    if !is_raw(reference) {
        return Ok(None);
    }
    let Some(draft) =
        crate::develop::scene2_draft_float(Path::new(reference), settings, step, &|| false)?
    else {
        return Ok(None);
    };
    let orientation = exif_orientation(reference);
    let small =
        apply_orientation(DynamicImage::ImageRgba32F(draft.image), orientation).into_rgba32f();
    let (width, height) = if (5..=8).contains(&orientation) {
        (draft.height, draft.width)
    } else {
        (draft.width, draft.height)
    };
    Ok(Some(replicate_blocks(&small, step, width, height)))
}

/// Each pixel of `small` filling its `step`×`step` block of a
/// `width`×`height` image (edge blocks cut off).
fn replicate_blocks(
    small: &image::Rgba32FImage,
    step: u32,
    width: u32,
    height: u32,
) -> image::Rgba32FImage {
    use rayon::prelude::*;
    let (step, row_channels) = (step.max(1) as usize, width as usize * 4);
    let mut channels = vec![0.0; row_channels * height as usize];
    channels
        .par_chunks_mut(row_channels)
        .enumerate()
        .for_each(|(y, row)| {
            let source = (y / step).min(small.height() as usize - 1);
            let from = &small.as_raw()[source * small.width() as usize * 4..]
                [..small.width() as usize * 4];
            for (x, pixel) in row.chunks_exact_mut(4).enumerate() {
                let column = (x / step).min(small.width() as usize - 1);
                pixel.copy_from_slice(&from[column * 4..column * 4 + 4]);
            }
        });
    image::Rgba32FImage::from_raw(width, height, channels)
        .expect("replicated draft matches its size")
}

/// The viewer's picture of a Scene2 RAW at `viewport_width`×`viewport_height`
/// (candidate 45.6): unedited photos keep the camera JPEG for bounded
/// remote requests or while it covers a local request. Otherwise use the
/// sensor develop with the RAW stage, fitted to the viewport (half size
/// when that covers the request).
/// `None` too for anything [`decode_scene2_float`] would not develop.
/// An `edited` photo always develops. The viewer asks for that only where
/// the original is compared with an edit: Fit recolours the camera JPEG
/// instead (`recolour_camera_jpeg`), because scrolling waits for the photo.
///
/// The last results at viewer size are kept while a viewer pane or the
/// editor is open ([`Scene2ViewerFrames`]), so rotating the photo or coming
/// back to it does not run the pixel stages again.
pub fn decode_scene2_for_viewer_float(
    reference: &str,
    settings: &crate::develop::Scene2Settings,
    edited: bool,
    viewport_width: u32,
    viewport_height: u32,
    intent: crate::develop::DevelopIntent,
    cancelled: &(dyn Fn() -> bool + Sync),
) -> Result<Option<image::Rgba32FImage>> {
    let key = Scene2ViewerKey::new(reference, settings, edited, viewport_width, viewport_height);
    if let Some(image) = key.as_ref().and_then(|key| scene2_viewer_frames().get(key)) {
        if std::env::var_os("PICASA_TRACE").is_some() {
            eprintln!(
                "PIC_DECODE stage=scene2_viewer_cache_hit output={}x{}",
                image.width(),
                image.height()
            );
        }
        return Ok(Some(image.as_ref().clone()));
    }
    let developed = develop_scene2_for_viewer_float(
        reference,
        settings,
        edited,
        viewport_width,
        viewport_height,
        intent,
        cancelled,
    )?;
    if let (Some(key), Some(image), true) =
        (key, developed.as_ref(), crate::full_resolution::active())
    {
        scene2_viewer_frames().insert(key, Arc::new(image.clone()));
    }
    Ok(developed)
}

/// What a viewer-size Scene2 result depends on. Remote files and native
/// (1:1) requests are not kept: those frames are full size.
#[derive(Clone, Debug, PartialEq)]
struct Scene2ViewerKey {
    path: PathBuf,
    modified_ns: u128,
    file_size: u64,
    settings: crate::develop::Scene2Settings,
    edited: bool,
    viewport: (u32, u32),
}

impl Scene2ViewerKey {
    fn new(
        reference: &str,
        settings: &crate::develop::Scene2Settings,
        edited: bool,
        viewport_width: u32,
        viewport_height: u32,
    ) -> Option<Self> {
        if reference.contains("://") || (viewport_width, viewport_height) == (u32::MAX, u32::MAX) {
            return None;
        }
        let path = PathBuf::from(reference);
        let (modified_ns, file_size) = viewer_nef_source_fingerprint(&path)?;
        Some(Self {
            path,
            modified_ns,
            file_size,
            settings: *settings,
            edited,
            viewport: (viewport_width, viewport_height),
        })
    }
}

/// The last viewer-size Scene2 results: two, so a photo's landscape and
/// portrait requests (a rotation) both stay. A 24 MP photo at a 1080p
/// viewer is 10-25 MB per entry (float RGBA).
struct Scene2ViewerFrames {
    entries: VecDeque<(Scene2ViewerKey, Arc<image::Rgba32FImage>)>,
}

impl Scene2ViewerFrames {
    const CAPACITY: usize = 2;

    const fn new() -> Self {
        Self {
            entries: VecDeque::new(),
        }
    }

    fn get(&mut self, key: &Scene2ViewerKey) -> Option<Arc<image::Rgba32FImage>> {
        let index = self.entries.iter().position(|(k, _)| k == key)?;
        let entry = self.entries.remove(index)?;
        let image = Arc::clone(&entry.1);
        self.entries.push_back(entry);
        Some(image)
    }

    fn insert(&mut self, key: Scene2ViewerKey, image: Arc<image::Rgba32FImage>) {
        // Another photo, or new settings for this one: earlier results of
        // other photos and settings are of no further use.
        self.entries
            .retain(|(k, _)| k.path == key.path && k.settings == key.settings && k != &key);
        while self.entries.len() >= Self::CAPACITY {
            self.entries.pop_front();
        }
        self.entries.push_back((key, image));
    }

    fn take_all(&mut self) -> (Vec<Arc<image::Rgba32FImage>>, usize) {
        let images: Vec<_> = self.entries.drain(..).map(|(_, image)| image).collect();
        let bytes = images
            .iter()
            .map(|image| image.as_raw().len() * std::mem::size_of::<f32>())
            .sum();
        (images, bytes)
    }
}

static SCENE2_VIEWER_FRAMES: Mutex<Scene2ViewerFrames> = Mutex::new(Scene2ViewerFrames::new());

#[cfg(test)]
mod scene2_viewer_frames_tests {
    use super::*;

    fn key(path: &str, exposure: f32, viewport: (u32, u32)) -> Scene2ViewerKey {
        Scene2ViewerKey {
            path: PathBuf::from(path),
            modified_ns: 1,
            file_size: 1,
            settings: crate::develop::Scene2Settings {
                exposure,
                ..Default::default()
            },
            edited: true,
            viewport,
        }
    }

    fn image(width: u32) -> Arc<image::Rgba32FImage> {
        Arc::new(image::Rgba32FImage::new(width, 1))
    }

    #[test]
    fn a_rotation_back_and_forth_reuses_both_viewer_results() {
        let mut frames = Scene2ViewerFrames::new();
        let landscape = key("a.nef", 0.3, (1675, 973));
        let portrait = key("a.nef", 0.3, (973, 1675));
        frames.insert(landscape.clone(), image(1));
        frames.insert(portrait.clone(), image(2));
        assert_eq!(frames.get(&landscape).unwrap().width(), 1);
        assert_eq!(frames.get(&portrait).unwrap().width(), 2);
        // New settings for the photo, or another photo, start over.
        assert!(frames.get(&key("a.nef", 0.5, (1675, 973))).is_none());
        frames.insert(key("a.nef", 0.5, (1675, 973)), image(3));
        assert!(frames.get(&landscape).is_none() && frames.get(&portrait).is_none());
        frames.insert(key("b.nef", 0.5, (1675, 973)), image(4));
        assert_eq!(frames.entries.len(), 1);
        let (released, bytes) = frames.take_all();
        assert_eq!((released.len(), bytes), (1, 4 * 4 * 4));
        assert!(frames.entries.is_empty());
    }
}

fn scene2_viewer_frames() -> std::sync::MutexGuard<'static, Scene2ViewerFrames> {
    SCENE2_VIEWER_FRAMES
        .lock()
        .unwrap_or_else(|e| e.into_inner())
}

/// Whether the camera JPEG inside a local RAW is large enough for this
/// viewport, so Fit needs no develop.
fn camera_jpeg_covers(reference: &str, width: u32, height: u32) -> bool {
    nef_embedded_preview_dimensions(Path::new(reference))
        .ok()
        .flatten()
        .is_some_and(|(preview_width, preview_height)| {
            !viewer_requests_native_pixels(
                preview_width,
                preview_height,
                exif_orientation(reference),
                width,
                height,
            )
        })
}

/// Whether Fit shows this local photo in a moment, so that several may load
/// at once: a JPEG, or a RAW shown from its camera JPEG. Others decode every
/// pixel or develop, which takes long or much memory.
pub fn viewer_fit_is_quick(reference: &str, width: u32, height: u32) -> bool {
    is_jpeg(reference) || (is_raw(reference) && camera_jpeg_covers(reference, width, height))
}

fn develop_scene2_for_viewer_float(
    reference: &str,
    settings: &crate::develop::Scene2Settings,
    edited: bool,
    viewport_width: u32,
    viewport_height: u32,
    intent: crate::develop::DevelopIntent,
    cancelled: &(dyn Fn() -> bool + Sync),
) -> Result<Option<image::Rgba32FImage>> {
    if !is_raw(reference) {
        return Ok(None);
    }
    let (width, height) = (viewport_width.max(1), viewport_height.max(1));
    let native = (width, height) == (u32::MAX, u32::MAX);
    if !native
        && !edited
        && (reference.contains("://") || camera_jpeg_covers(reference, width, height))
    {
        return Ok(None);
    }
    let size = if crate::develop::scene2_half_size_long_edge(Path::new(reference))
        .is_ok_and(|half| half as u64 >= u64::from(width.max(height)))
    {
        crate::develop::DevelopSize::Half
    } else {
        crate::develop::DevelopSize::Full
    };
    let Some(image) = decode_scene2_float(
        reference,
        settings,
        size,
        intent,
        cancelled,
    )?
    else {
        return Ok(None);
    };
    Ok(Some(if image.width() > width || image.height() > height {
        DynamicImage::ImageRgba32F(image)
            .resize(width, height, image::imageops::FilterType::Lanczos3)
            .into_rgba32f()
    } else {
        image
    }))
}

#[cfg(test)]
pub(crate) fn decode_scene2_for_viewer(
    reference: &str,
    settings: &crate::develop::Scene2Settings,
    viewport_width: u32,
    viewport_height: u32,
    cancelled: &(dyn Fn() -> bool + Sync),
) -> Result<Option<image::RgbaImage>> {
    Ok(decode_scene2_for_viewer_float(
        reference,
        settings,
        false,
        viewport_width,
        viewport_height,
        crate::develop::DevelopIntent::Foreground,
        cancelled,
    )?
    .map(|frame| DynamicImage::ImageRgba32F(frame).into_rgba8()))
}

/// Size of a Scene2 export develop: Half when its long edge × the output
/// fraction still covers `max_edge` with 1.5× to spare (the Legacy1 rule,
/// `develop_nef_half_for_export`), otherwise Full.
pub fn scene2_export_size(
    reference: &str,
    max_edge: u32,
    output_fraction: f32,
) -> crate::develop::DevelopSize {
    let half_covers = max_edge > 0
        && output_fraction > 0.0
        && !reference.contains("://")
        && crate::develop::scene2_half_size_long_edge(Path::new(reference)).is_ok_and(
            |long_edge| long_edge as f32 * output_fraction >= max_edge as f32 * 1.5,
        );
    if half_covers {
        crate::develop::DevelopSize::Half
    } else {
        crate::develop::DevelopSize::Full
    }
}

fn develop_nef_half_for_export(
    reference: &str,
    max_edge: u32,
    output_fraction: f32,
) -> Result<Option<image::RgbaImage>> {
    let started = std::time::Instant::now();
    let raw_source = rawler::rawsource::RawSource::new(Path::new(reference))?;
    let image = rawler_decode(reference, "nef_scene_half", || {
        let decoder = rawler::get_decoder(&raw_source)?;
        let params = rawler::decoders::RawDecodeParams::default();
        // Keep at least 1.5× oversampling for the final resize. On D800 NEFs
        // the half-size develop measured 5-10% less edge contrast at 1.2×
        // (3000 px) and 5.6% less at 1.8× (2048 px), 38.8 dB from full size.
        // Check against a dummy decode (headers, crop and CFA, no sensor
        // decompression) so an ineligible export does not unpack twice.
        let header = decoder.raw_image(&raw_source, &params, true)?;
        let covers = crate::develop::half_size_long_edge(&header)
            .is_some_and(|long_edge| long_edge as f32 * output_fraction >= max_edge as f32 * 1.5);
        drop(header);
        if !covers {
            return Ok(None);
        }
        let pixels = decoder.raw_image(&raw_source, &params, false)?;
        crate::develop::develop_rgba8(&pixels, crate::develop::DevelopSize::Half)
            .map(|image| Some(DynamicImage::ImageRgba8(image)))
    })?;
    let Some(image) = image else {
        return Ok(None);
    };
    let oriented = apply_orientation(
        DynamicImage::ImageRgba8(image.into_rgba8()),
        exif_orientation(reference),
    )
    .into_rgba8();
    if std::env::var_os("PICASA_TRACE").is_some() {
        eprintln!(
            "PIC_DECODE stage=nef_scene_half elapsed_ms={:.3} output={}x{} max_edge={max_edge}",
            started.elapsed().as_secs_f64() * 1000.0,
            oriented.width(),
            oriented.height(),
        );
    }
    Ok(Some(oriented))
}

/// Decode a local RAW file for the lightbox. Nikon FIT uses the embedded
/// camera JPEG; Nikon native detail/Edit/Export uses sensor-developed RGB.
/// Other RAW formats keep their existing embedded-preview/fallback behavior.
/// Returns the image plus target dimensions before EXIF orientation.
fn decode_local_raw_for_viewer<F>(
    reference: &str,
    orientation: u16,
    viewport_width: u32,
    viewport_height: u32,
    intent: crate::develop::DevelopIntent,
    cancelled: &F,
    raw_fallback: &mut Option<raw_source::RawFailure>,
) -> Result<(Arc<DynamicImage>, u32, u32)>
where
    F: Fn() -> bool,
{
    let materialize_started = std::time::Instant::now();
    let local_path = crate::source::materialize(reference)?;
    if std::env::var_os("PICASA_TRACE").is_some() {
        eprintln!(
            "PIC_DECODE stage=raw_materialize elapsed_ms={:.3}",
            materialize_started.elapsed().as_secs_f64() * 1000.0,
        );
    }
    check_viewer_cancelled(cancelled, "after_materialize")?;

    let cached_source = is_nikon_raw(reference)
        .then(|| {
            viewer_nef_source_cache_lookup(
                &local_path,
                orientation,
                viewport_width,
                viewport_height,
                intent,
            )
        })
        .flatten();
    if let Some((image, target_width, target_height, cached_fallback)) = cached_source {
        *raw_fallback = cached_fallback;
        if std::env::var_os("PICASA_TRACE").is_some() {
            eprintln!(
                "PIC_DECODE source_frame_cache result=hit size={}x{} target={}x{}",
                image.width(),
                image.height(),
                target_width,
                target_height,
            );
        }
        return Ok((image, target_width, target_height));
    } else if is_nikon_raw(reference) && std::env::var_os("PICASA_TRACE").is_some() {
        eprintln!("PIC_DECODE source_frame_cache result=miss");
    }

    check_viewer_cancelled(cancelled, "before_embedded_preview_read")?;
    let embedded_preview_started = std::time::Instant::now();
    let embedded_preview = nef_embedded_preview(&local_path)?;
    if std::env::var_os("PICASA_TRACE").is_some() {
        eprintln!(
            "PIC_DECODE stage=nef_embedded_preview elapsed_ms={:.3} found={}",
            embedded_preview_started.elapsed().as_secs_f64() * 1000.0,
            embedded_preview.is_some(),
        );
    }

    let needs_full_resolution_frame = if is_nikon_raw(reference) {
        match embedded_preview.as_deref() {
            Some(bytes) => {
                let (source_width, source_height) = jpeg_dimensions(bytes)?;
                viewer_requests_native_pixels(
                    source_width,
                    source_height,
                    orientation,
                    viewport_width,
                    viewport_height,
                )
            }
            None => true,
        }
    } else {
        false
    };
    if needs_full_resolution_frame {
        check_viewer_cancelled(cancelled, "before_nef_camera_frame_decode")?;
        let raw_source = rawler::rawsource::RawSource::new(&local_path)?;
        let (image, fallback) = develop_nef_or_camera_jpeg(
            &raw_source,
            reference,
            embedded_preview.as_deref(),
        )?;
        check_viewer_cancelled(cancelled, "after_nef_camera_frame_decode")?;
        let source_width = image.width();
        let source_height = image.height();
        let (target_width, target_height) = viewer_target_dimensions(
            source_width,
            source_height,
            orientation,
            viewport_width,
            viewport_height,
        );
        let image = Arc::new(image);
        if intent == crate::develop::DevelopIntent::Foreground {
            viewer_nef_source_cache_insert(
                &local_path,
                source_width,
                source_height,
                image.clone(),
                fallback.clone(),
            );
        }
        *raw_fallback = fallback;
        if std::env::var_os("PICASA_TRACE").is_some() {
            eprintln!(
                "PIC_DECODE stage=nef_full_resolution_frame output={}x{} target={}x{} source=sensor_render",
                source_width, source_height, target_width, target_height,
            );
        }
        return Ok((image, target_width, target_height));
    }

    if let Some(bytes) = embedded_preview {
        check_viewer_cancelled(cancelled, "after_embedded_preview_read")?;
        let (source_width, source_height) = jpeg_dimensions(&bytes)?;
        let (target_width, target_height) = viewer_target_dimensions(
            source_width,
            source_height,
            orientation,
            viewport_width,
            viewport_height,
        );

        check_viewer_cancelled(cancelled, "before_turbojpeg_decode")?;
        let jpeg_decode_started = std::time::Instant::now();
        let image = decode_viewer_jpeg(&bytes, target_width, target_height, reference)?;
        check_viewer_cancelled(cancelled, "after_turbojpeg_decode")?;
        if std::env::var_os("PICASA_TRACE").is_some() {
            eprintln!(
                "PIC_DECODE stage=nef_embedded_jpeg_decode elapsed_ms={:.3} output={}x{} bytes={}",
                jpeg_decode_started.elapsed().as_secs_f64() * 1000.0,
                image.width(),
                image.height(),
                bytes.len(),
            );
        }
        let image = Arc::new(image);
        if intent == crate::develop::DevelopIntent::Foreground {
            viewer_nef_source_cache_insert(
                &local_path,
                source_width,
                source_height,
                image.clone(),
                None,
            );
        }
        return Ok((image, target_width, target_height));
    }

    check_viewer_cancelled(cancelled, "before_raw_preview_decode")?;
    let raw_params = rawler::decoders::RawDecodeParams::default();
    let image = match rawler_decode(reference, "viewer_preview", || {
        Ok(rawler::analyze::extract_preview_pixels(
            &local_path,
            &raw_params,
        )?)
    }) {
        Ok(image) => image,
        Err(preview_error) => {
            // Some DNG files have a truncated embedded preview while
            // their sensor data is still readable. Develop the RAW
            // image as a viewer fallback. DNG thumbnails have a
            // separate bounded recovery path after preview failure.
            check_viewer_cancelled(cancelled, "before_full_raw_decode")?;
            let full = rawler_decode(reference, "viewer_full", || {
                Ok(rawler::analyze::extract_full_pixels(&local_path, &raw_params)?)
            }).map_err(
                |full_error| {
                    anyhow::anyhow!(
                        "RAW viewer strategies failed: preview: {preview_error}; full RAW: {full_error}"
                    )
                },
            )?;
            check_viewer_cancelled(cancelled, "after_full_raw_decode")?;
            full
        }
    };
    check_viewer_cancelled(cancelled, "after_raw_preview_decode")?;
    let source_width = image.width();
    let source_height = image.height();
    let (target_width, target_height) = viewer_target_dimensions(
        source_width,
        source_height,
        orientation,
        viewport_width,
        viewport_height,
    );
    Ok((Arc::new(image), target_width, target_height))
}

#[cfg(target_os = "linux")]
fn decode_remote_raw_thumbnail(reference: &str, max_edge: u32) -> Result<(DecodedThumbnailSource, u16)> {
    if is_nikon_raw(reference) {
        if let Ok(Some(thumbnail)) = remote_nef_thumbnail(reference, max_edge) {
            return Ok(thumbnail);
        }
        let bytes = remote_nef_embedded_jpeg(reference, false)?
            .context("Remote NEF has no embedded JPEG thumbnail")?;
        let decoded = decode_nef_jpeg_thumbnail(&bytes, max_edge, reference)?;
        return Ok((decoded, exif_orientation(reference)));
    }

    if is_dng(reference) {
        let preview = rawler_decode(reference, "thumbnail_dng_range", || {
            let mut reader = RemoteNefReader::open(reference)?;
            let size = reader.size;
            let Some(mut decoded) = dng_embedded_preview_from_reader_with_max(
                &mut reader, size, max_edge,
            )? else {
                return Ok(None);
            };
            reader.seek(SeekFrom::Start(0))?;
            let orientation = orientation_from_container(&mut reader);
            decoded.image = resize_with_max(decoded.image, max_edge)?;
            Ok(Some((decoded, orientation)))
        });
        if let Ok(Some(preview)) = preview {
            return Ok(preview);
        }
        // Keep full-file recovery for DNGs without a directly readable preview.
    }

    // One dedicated worker bounds simultaneous downloads and sensor development.
    // Blocking receive avoids Rayon callers stealing another task under the lock.
    static POOL: OnceLock<Result<Mutex<rayon::ThreadPool>, rayon::ThreadPoolBuildError>> = OnceLock::new();
    let pool = POOL.get_or_init(|| rayon::ThreadPoolBuilder::new()
        .num_threads(1).build().map(Mutex::new));
    let pool = pool.as_ref().map_err(|error| anyhow::anyhow!("{error}"))?
        .lock().map_err(|_| anyhow::anyhow!("Remote RAW thumbnail pool poisoned"))?;
    let reference = reference.to_owned();
    let (send, receive) = std::sync::mpsc::sync_channel(1);
    pool.spawn(move || {
        let result = (|| {
            let bytes = crate::source::read(&reference)?;
            decode_remote_raw_thumbnail_bytes(&reference, &bytes, max_edge)
        })();
        let _ = send.send(result);
    });
    receive.recv().context("Remote RAW thumbnail worker disconnected")?
}

#[cfg(target_os = "linux")]
fn decode_remote_raw_thumbnail_bytes(reference: &str, bytes: &[u8], max_edge: u32) -> Result<(DecodedThumbnailSource, u16)> {
    let orientation = orientation_from_container(&mut Cursor::new(bytes));
    let image = decode_remote_raw_image(reference, bytes, true)?;
    let (source_width, source_height) = (image.width(), image.height());
    Ok((DecodedThumbnailSource {
        image: resize_with_max(image.into_rgb8(), max_edge)?,
        source_width,
        source_height,
        scale: "remote RAW preview",
    }, orientation))
}

#[cfg(target_os = "linux")]
fn decode_remote_dng_for_viewer(reference: &str, bytes: &[u8]) -> Result<DynamicImage> {
    decode_remote_raw_image(reference, bytes, false)
}

#[cfg(target_os = "linux")]
fn decode_remote_raw_image(reference: &str, bytes: &[u8], thumbnail: bool) -> Result<DynamicImage> {
    let required_dimensions = if !thumbnail && is_dng(reference) {
        use rawler::formats::tiff::{reader::TiffReader, GenericTiffReader};
        let mut reader = Cursor::new(bytes);
        GenericTiffReader::new(&mut reader, 0, 0, Some(16), &[]).ok()
            .and_then(|tiff| tiff.find_ifds_with_filter(|ifd| {
                ifd.get_entry(254u16)
                    .and_then(|entry| entry.get_u32(0).ok().flatten())
                    .unwrap_or(0) == 0
            }).into_iter().filter_map(|ifd| dng_ifd_dimensions(ifd).ok())
                .max_by_key(|&(w, h)| u64::from(w) * u64::from(h)))
    } else {
        None
    };
    let sufficient = |width: u32, height: u32| required_dimensions
        .is_none_or(|(w, h)| width >= w && height >= h);
    let embedded_failure = match if is_dng(reference) {
        dng_embedded_preview_from_bytes(bytes)
    } else {
        Ok(None)
    } {
        Ok(Some(preview)) if sufficient(preview.image.width(), preview.image.height()) =>
            return Ok(DynamicImage::ImageRgb8(preview.image)),
        Ok(Some(_)) => Some("embedded preview is smaller than the DNG sensor image".into()),
        Ok(None) => None,
        Err(error) => Some(format!("DNG embedded preview: {error:#}")),
    };

    rawler_decode(reference, "viewer_preview", || {
        let rawfile = rawler::rawsource::RawSource::new_from_shared_vec(std::sync::Arc::new(
            bytes.to_vec(),
        ))
        .with_path(Path::new(reference));
        let decoder = rawler::get_decoder(&rawfile)?;
        let params = rawler::decoders::RawDecodeParams::default();
        let mut failures = Vec::new();
        match decoder.preview_image(&rawfile, &params) {
            Ok(Some(preview)) if sufficient(preview.width(), preview.height()) => return Ok(preview),
            Ok(Some(_)) => failures.push("embedded preview is thumbnail-sized".into()),
            Ok(None) => failures.push("RAW decoder has no embedded preview".into()),
            Err(error) => failures.push(format!("embedded preview: {error:#}")),
        }
        if thumbnail {
            match decoder.thumbnail_image(&rawfile, &params) {
                Ok(Some(image)) => return Ok(image),
                Ok(None) => failures.push("RAW decoder has no thumbnail".into()),
                Err(error) => failures.push(format!("thumbnail: {error:#}")),
            }
        }
        match decoder.full_image(&rawfile, &params) {
            Ok(Some(full)) => return Ok(full),
            Ok(None) => failures.push("RAW decoder has no full image".into()),
            Err(error) => failures.push(format!("full image: {error:#}")),
        }
        let raw = match decoder.raw_image(&rawfile, &params, false) {
            Ok(raw) => raw,
            Err(error) => anyhow::bail!(
                "{}; sensor decode: {error:#}",
                failures.join("; ")
            ),
        };
        rawler::imgop::develop::RawDevelop::default()
            .develop_intermediate(&raw)
            .context("failed to develop remote RAW sensor pixels")?
            .to_dynamic_image()
            .ok_or_else(|| anyhow::anyhow!("failed to convert remote RAW pixels to an image"))
    })
    .map_err(|error| {
        anyhow::anyhow!(
            "Remote RAW strategies failed: {}; raw decode: {error:#}",
            embedded_failure.as_deref().unwrap_or("embedded DNG preview unavailable")
        )
    })
}

pub fn decode_for_viewer_with_cancel<F>(
    reference: &str,
    viewport_width: u32,
    viewport_height: u32,
    read_context: Option<&crate::source::ViewerReadContext>,
    cancelled: F,
) -> Result<image::RgbaImage>
where
    F: Fn() -> bool,
{
    decode_for_viewer_retaining(
        reference,
        viewport_width,
        viewport_height,
        read_context,
        None,
        cancelled,
    )
}

/// `decode_for_viewer_with_cancel` for the lightbox: with `retention`, a
/// full-size decode of the photo in front is kept for its 1:1 zoom.
pub fn decode_for_viewer_retaining<F>(
    reference: &str,
    viewport_width: u32,
    viewport_height: u32,
    read_context: Option<&crate::source::ViewerReadContext>,
    retention: Option<&ViewerRetention<'_>>,
    cancelled: F,
) -> Result<image::RgbaImage>
where
    F: Fn() -> bool,
{
    decode_for_viewer_with_provenance(
        reference,
        viewport_width,
        viewport_height,
        read_context,
        retention,
        crate::develop::DevelopIntent::Foreground,
        cancelled,
    )
    .map(|(image, _)| image)
}

/// [`decode_for_viewer`] plus where the pixels came from (candidate 44).
pub fn decode_for_viewer_sourced(
    reference: &str,
    viewport_width: u32,
    viewport_height: u32,
) -> Result<(image::RgbaImage, SourceProvenance)> {
    decode_for_viewer_with_provenance(
        reference,
        viewport_width,
        viewport_height,
        None,
        None,
        crate::develop::DevelopIntent::Foreground,
        || false,
    )
}

/// [`decode_for_viewer_retaining`] plus where the pixels came from: a RAW
/// whose sensor data is unsupported is shown from its camera JPEG and says
/// so (candidate 44, issue #282). A [`Background`] request keeps no Legacy1
/// NEF frame (candidate 78).
///
/// [`Background`]: crate::develop::DevelopIntent::Background
pub fn decode_for_viewer_with_provenance<F>(
    reference: &str,
    viewport_width: u32,
    viewport_height: u32,
    read_context: Option<&crate::source::ViewerReadContext>,
    retention: Option<&ViewerRetention<'_>>,
    intent: crate::develop::DevelopIntent,
    cancelled: F,
) -> Result<(image::RgbaImage, SourceProvenance)>
where
    F: Fn() -> bool,
{
    let mut raw_fallback: Option<raw_source::RawFailure> = None;
    let decode_started = std::time::Instant::now();
    let mut source_read_ms = 0.0;
    let orientation_started = std::time::Instant::now();
    check_viewer_cancelled(&cancelled, "before_orientation_metadata")?;
    // HEIF container transforms are applied by heif-oxide during decode.
    let mut orientation = if is_heif(reference)
        || is_svg(reference)
        || crate::clip::is_clip(reference)
    {
        1
    } else {
        exif_orientation(reference)
    };
    check_viewer_cancelled(&cancelled, "after_orientation_metadata")?;
    if std::env::var_os("PICASA_TRACE").is_some() {
        eprintln!(
            "PIC_DECODE stage=orientation_metadata elapsed_ms={:.3} orientation={}",
            orientation_started.elapsed().as_secs_f64() * 1000.0,
            orientation,
        );
    }

    let source_decode_started = std::time::Instant::now();
    let (image, target_width, target_height) = if is_raw(reference) {
        #[cfg(target_os = "linux")]
        if crate::network_shares::private(reference) {
            if is_nikon_raw(reference) {
                let camera_reference = if (viewport_width, viewport_height)
                    == (u32::MAX, u32::MAX)
                {
                    None
                } else {
                    check_viewer_cancelled(&cancelled, "before_remote_embedded_preview")?;
                    let preview_started = std::time::Instant::now();
                    let bytes = remote_nef_embedded_jpeg(reference, true)?.ok_or_else(|| {
                        anyhow::anyhow!("Remote NEF has no embedded JPEG preview")
                    })?;
                    if std::env::var_os("PICASA_TRACE").is_some() {
                        eprintln!(
                            "PIC_DECODE stage=remote_nef_embedded_preview elapsed_ms={:.3} bytes={}",
                            preview_started.elapsed().as_secs_f64() * 1000.0,
                            bytes.len(),
                        );
                    }
                    Some(bytes)
                };
                let needs_full_resolution_frame = match camera_reference.as_deref() {
                    Some(bytes) => {
                        let (source_width, source_height) = jpeg_dimensions(bytes)?;
                        viewer_requests_native_pixels(
                            source_width,
                            source_height,
                            orientation,
                            viewport_width,
                            viewport_height,
                        )
                    }
                    None => true,
                };
                if needs_full_resolution_frame {
                    check_viewer_cancelled(&cancelled, "before_remote_nef_camera_frame_read")?;
                    let source_started = std::time::Instant::now();
                    let bytes = read_viewer_source(reference, read_context)?;
                    source_read_ms += source_started.elapsed().as_secs_f64() * 1000.0;
                    check_viewer_cancelled(&cancelled, "after_remote_nef_camera_frame_read")?;
                    let raw_source = rawler::rawsource::RawSource::new_from_shared_vec(
                        Arc::new(bytes.as_ref().to_vec()),
                    )
                    .with_path(Path::new(reference));
                    let embedded_reference = match camera_reference {
                        Some(jpeg) => Some(jpeg),
                        None => nef_embedded_preview_from_bytes(&bytes)?,
                    };
                    let (image, fallback) = develop_nef_or_camera_jpeg(
                        &raw_source,
                        reference,
                        embedded_reference.as_deref(),
                    )?;
                    check_viewer_cancelled(&cancelled, "after_remote_nef_camera_frame_decode")?;
                    raw_fallback = fallback;
                    let (source_width, source_height) = (image.width(), image.height());
                    let (target_width, target_height) = viewer_target_dimensions(
                        source_width,
                        source_height,
                        orientation,
                        viewport_width,
                        viewport_height,
                    );
                    if std::env::var_os("PICASA_TRACE").is_some() {
                        eprintln!(
                            "PIC_DECODE stage=remote_nef_full_resolution_frame source_read_ms={source_read_ms:.3} source=sensor_render dimensions={}x{} target={}x{}",
                            source_width, source_height, target_width, target_height,
                        );
                    }
                    (Arc::new(image), target_width, target_height)
                } else {
                    let bytes = camera_reference.expect("bounded NEF has a camera preview");
                    let (source_width, source_height) = jpeg_dimensions(&bytes)?;
                    let (target_width, target_height) = viewer_target_dimensions(
                        source_width,
                        source_height,
                        orientation,
                        viewport_width,
                        viewport_height,
                    );
                    let image = decode_viewer_jpeg(
                        &bytes,
                        target_width,
                        target_height,
                        reference,
                    )?;
                    check_viewer_cancelled(&cancelled, "after_remote_nef_jpeg_decode")?;
                    (Arc::new(image), target_width, target_height)
                }
            } else if is_dng(reference) {
                check_viewer_cancelled(&cancelled, "before_remote_dng_read")?;
                let source_started = std::time::Instant::now();
                let bytes = read_viewer_source(reference, read_context)?;
                source_read_ms += source_started.elapsed().as_secs_f64() * 1000.0;
                check_viewer_cancelled(&cancelled, "after_remote_dng_read")?;
                orientation = orientation_from_container(&mut Cursor::new(bytes.as_ref()));
                let image = decode_remote_dng_for_viewer(reference, &bytes)?;
                check_viewer_cancelled(&cancelled, "after_remote_dng_decode")?;
                let source_width = image.width();
                let source_height = image.height();
                let (target_width, target_height) = viewer_target_dimensions(
                    source_width,
                    source_height,
                    orientation,
                    viewport_width,
                    viewport_height,
                );
                (Arc::new(image), target_width, target_height)
            } else {
                anyhow::bail!(
                    "Remote RAW preview is unsupported for this format; original was not downloaded"
                );
            }
        } else {
            decode_local_raw_for_viewer(
                reference,
                orientation,
                viewport_width,
                viewport_height,
                intent,
                &cancelled,
                &mut raw_fallback,
            )?
        }
        #[cfg(not(target_os = "linux"))]
        decode_local_raw_for_viewer(
            reference,
            orientation,
            viewport_width,
            viewport_height,
            intent,
            &cancelled,
            &mut raw_fallback,
        )?
    } else if crate::clip::is_clip(reference) {
        check_viewer_cancelled(&cancelled, "before_clip_picture")?;
        let image = crate::clip::picture::still(reference)?;
        let (target_width, target_height) = viewer_target_dimensions(
            image.width(),
            image.height(),
            orientation,
            viewport_width,
            viewport_height,
        );
        (
            Arc::new(DynamicImage::ImageRgb8(image)),
            target_width,
            target_height,
        )
    } else if is_jpeg(reference) {
        // A network read is synchronous and the SMB/NFS backends serialize
        // their sessions. Bail out before entering that lock when navigation
        // has already made this request obsolete.
        check_viewer_cancelled(&cancelled, "before_source_read")?;
        let source_started = std::time::Instant::now();
        let bytes = read_viewer_source(reference, read_context)?;
        source_read_ms += source_started.elapsed().as_secs_f64() * 1000.0;
        let (source_width, source_height) = jpeg_dimensions(&bytes)?;
        let (target_width, target_height) = viewer_target_dimensions(
            source_width,
            source_height,
            orientation,
            viewport_width,
            viewport_height,
        );

        check_viewer_cancelled(&cancelled, "before_jpeg_decode")?;
        let image = decode_viewer_jpeg(&bytes, target_width, target_height, reference)?;
        check_viewer_cancelled(&cancelled, "after_jpeg_decode")?;
        (Arc::new(image), target_width, target_height)
    } else if is_svg(reference) {
        check_viewer_cancelled(&cancelled, "before_source_read")?;
        let source_started = std::time::Instant::now();
        let bytes = read_viewer_source(reference, read_context)?;
        source_read_ms += source_started.elapsed().as_secs_f64() * 1000.0;
        check_viewer_cancelled(&cancelled, "before_svg_decode")?;
        let (image, _, _) = decode_svg_rgba(&bytes, viewport_width, viewport_height)?;
        check_viewer_cancelled(&cancelled, "after_svg_decode")?;
        let target_width = image.width();
        let target_height = image.height();
        (
            Arc::new(DynamicImage::ImageRgba8(image)),
            target_width,
            target_height,
        )
    } else if is_heif(reference) {
        check_viewer_cancelled(&cancelled, "before_source_read")?;
        let source_started = std::time::Instant::now();
        let bytes = read_viewer_source(reference, read_context)?;
        source_read_ms += source_started.elapsed().as_secs_f64() * 1000.0;
        check_viewer_cancelled(&cancelled, "before_heif_decode")?;
        let decoded = decode_heif(&bytes)?;
        check_viewer_cancelled(&cancelled, "after_heif_decode")?;
        let source_width = decoded.source_width;
        let source_height = decoded.source_height;
        let image = DynamicImage::ImageRgb8(decoded.image);
        let (target_width, target_height) = viewer_target_dimensions(
            source_width,
            source_height,
            orientation,
            viewport_width,
            viewport_height,
        );
        (Arc::new(image), target_width, target_height)
    } else {
        let retain_photo = read_context
            .and_then(|context| context.fingerprint())
            .map(|fingerprint| ViewerRetainPhoto {
                reference: reference.to_owned(),
                fingerprint,
            });
        let retained = retain_photo.as_ref().and_then(viewer_retain_lookup);
        let reused = retained.is_some();
        let image = if let Some(image) = retained {
            if std::env::var_os("PICASA_TRACE").is_some() {
                eprintln!(
                    "PIC_DECODE stage=full_decode_reuse decoded={}x{}",
                    image.width(),
                    image.height(),
                );
            }
            image
        } else {
            check_viewer_cancelled(&cancelled, "before_source_read")?;
            let source_started = std::time::Instant::now();
            let bytes = read_viewer_source(reference, read_context)?;
            source_read_ms += source_started.elapsed().as_secs_f64() * 1000.0;
            let reader = ImageReader::new(Cursor::new(bytes)).with_guessed_format()?;
            check_viewer_cancelled(&cancelled, "before_generic_decode")?;
            let image = Arc::new(reader.decode()?);
            check_viewer_cancelled(&cancelled, "after_generic_decode")?;
            image
        };
        let source_width = image.width();
        let source_height = image.height();
        let (target_width, target_height) = viewer_target_dimensions(
            source_width,
            source_height,
            orientation,
            viewport_width,
            viewport_height,
        );
        if let (Some(photo), Some(retention)) = (retain_photo.as_ref(), retention) {
            let bytes = image.as_bytes().len();
            let native = viewport_width == u32::MAX && viewport_height == u32::MAX;
            // Only worth keeping when this request discards pixels a zoom needs.
            let downscaled = target_width < source_width || target_height < source_height;
            if !reused && downscaled {
                viewer_retain_trace(viewer_retain_publish(photo, retention, &image), bytes, reference);
            } else if reused && native && viewer_retain_take(photo, retention, &image) {
                viewer_retain_trace("take_native", bytes, reference);
            }
        }
        (image, target_width, target_height)
    };

    let decoded_width = image.width();
    let decoded_height = image.height();
    if std::env::var_os("PICASA_TRACE").is_some() {
        eprintln!(
            "PIC_DECODE stage=source_decode format={} elapsed_ms={:.3} source_read_ms={:.3} decoded={}x{} target={}x{}",
            crate::image_format::for_path(reference).map_or("unknown", |f| f.id),
            source_decode_started.elapsed().as_secs_f64() * 1000.0,
            source_read_ms,
            decoded_width,
            decoded_height,
            target_width,
            target_height,
        );
    }

    // Resize before orientation. Rotating only display-sized pixels avoids a
    // large copy for orientations 5-8.
    check_viewer_cancelled(&cancelled, "before_resize")?;
    let resize_started = std::time::Instant::now();
    let image = resize_viewer_image_owned(image, target_width, target_height)?;
    check_viewer_cancelled(&cancelled, "after_resize")?;
    if std::env::var_os("PICASA_TRACE").is_some() {
        eprintln!(
            "PIC_DECODE stage=resize elapsed_ms={:.3} output={}x{}",
            resize_started.elapsed().as_secs_f64() * 1000.0,
            image.width(),
            image.height(),
        );
    }

    check_viewer_cancelled(&cancelled, "before_final_orientation")?;
    let orientation_apply_started = std::time::Instant::now();
    let oriented = apply_orientation(DynamicImage::ImageRgba8(image), orientation).into_rgba8();
    check_viewer_cancelled(&cancelled, "after_final_orientation")?;
    if std::env::var_os("PICASA_TRACE").is_some() {
        eprintln!(
            "PIC_DECODE stage=orientation_apply elapsed_ms={:.3} output={}x{}",
            orientation_apply_started.elapsed().as_secs_f64() * 1000.0,
            oriented.width(),
            oriented.height(),
        );
        eprintln!(
            "PIC_DECODE viewer format={} requested={}x{} decoded={}x{} output={}x{} orientation={}",
            crate::image_format::for_path(reference).map_or("unknown", |f| f.id),
            viewport_width,
            viewport_height,
            decoded_width,
            decoded_height,
            oriented.width(),
            oriented.height(),
            orientation,
        );
        eprintln!(
            "PIC_VIEWER decode_stage source_ms={:.3} cpu_ms={:.3} uri={}",
            source_read_ms,
            (decode_started.elapsed().as_secs_f64() * 1000.0 - source_read_ms).max(0.0),
            viewer_trace_reference(reference),
        );
    }
    Ok((
        oriented,
        raw_fallback.map_or(SourceProvenance::Decoded, SourceProvenance::CameraJpegFallback),
    ))
}

fn read_viewer_source(
    reference: &str,
    context: Option<&crate::source::ViewerReadContext>,
) -> Result<std::sync::Arc<[u8]>> {
    match context {
        Some(context) => Ok(crate::source::read_for_viewer(reference, context)?.bytes),
        None => Ok(crate::source::read(reference)?.into()),
    }
}

pub(crate) fn viewer_trace_reference(reference: &str) -> String {
    let Some((scheme, rest)) = reference.split_once("://") else {
        return reference.to_owned();
    };
    let safe_rest = rest
        .rsplit_once('@')
        .map(|(_, value)| value)
        .unwrap_or(rest);
    format!("{scheme}://{safe_rest}")
}

fn check_viewer_cancelled<F>(cancelled: &F, stage: &str) -> Result<()>
where
    F: Fn() -> bool,
{
    if cancelled() {
        anyhow::bail!("cancelled at {stage}");
    }
    Ok(())
}

fn viewer_target_dimensions(
    source_width: u32,
    source_height: u32,
    orientation: u16,
    viewport_width: u32,
    viewport_height: u32,
) -> (u32, u32) {
    let swaps_axes = matches!(orientation, 5..=8);
    let (oriented_width, oriented_height) = if swaps_axes {
        (source_height, source_width)
    } else {
        (source_width, source_height)
    };
    let scale = (viewport_width.max(1) as f64 / oriented_width.max(1) as f64)
        .min(viewport_height.max(1) as f64 / oriented_height.max(1) as f64)
        .min(1.0);
    let target_oriented_width =
        ((oriented_width as f64 * scale).round() as u32).clamp(1, oriented_width.max(1));
    let target_oriented_height =
        ((oriented_height as f64 * scale).round() as u32).clamp(1, oriented_height.max(1));
    if swaps_axes {
        (target_oriented_height, target_oriented_width)
    } else {
        (target_oriented_width, target_oriented_height)
    }
}

fn viewer_requests_native_pixels(
    source_width: u32,
    source_height: u32,
    orientation: u16,
    viewport_width: u32,
    viewport_height: u32,
) -> bool {
    viewer_target_dimensions(
        source_width,
        source_height,
        orientation,
        viewport_width,
        viewport_height,
    ) == (source_width, source_height)
}

fn resize_viewer_rgb(
    source: &image::RgbImage,
    destination_width: u32,
    destination_height: u32,
) -> Result<image::RgbImage> {
    if source.width() == destination_width && source.height() == destination_height {
        return Ok(source.clone());
    }
    let source_image = ImageRef::new(
        source.width(),
        source.height(),
        source.as_raw(),
        PixelType::U8x3,
    )?;
    let mut destination_image = Image::new(destination_width, destination_height, PixelType::U8x3);
    // Hamming is the resizer's compact photographic downscale filter. It has
    // bilinear-class cost with sharper downscale quality and avoids the much
    // wider default Lanczos3 kernel used by ResizeOptions::default().
    let options = ResizeOptions::new().resize_alg(ResizeAlg::Convolution(FilterType::Hamming));
    Resizer::new().resize(&source_image, &mut destination_image, &options)?;
    image::RgbImage::from_raw(
        destination_width,
        destination_height,
        destination_image.into_vec(),
    )
    .context("viewer RGB resizer returned an invalid buffer")
}

fn resize_viewer_rgba(
    source: &image::RgbaImage,
    destination_width: u32,
    destination_height: u32,
) -> Result<image::RgbaImage> {
    if source.width() == destination_width && source.height() == destination_height {
        return Ok(source.clone());
    }
    let source_image = ImageRef::new(
        source.width(),
        source.height(),
        source.as_raw(),
        PixelType::U8x4,
    )?;
    let mut destination_image = Image::new(destination_width, destination_height, PixelType::U8x4);
    // The resizer premultiplies alpha by default: a full-size copy of the
    // source on one thread (~100-200 ms for a 40-75 MP PNG). Many RGBA PNGs
    // are fully opaque, where premultiplying is the identity, so skip it then.
    let started = std::time::Instant::now();
    let opaque = rgba_fully_opaque(source);
    let options = ResizeOptions::new()
        .resize_alg(ResizeAlg::Convolution(FilterType::Hamming))
        .use_alpha(!opaque);
    Resizer::new().resize(&source_image, &mut destination_image, &options)?;
    if std::env::var_os("PICASA_TRACE").is_some() {
        eprintln!(
            "PIC_DECODE stage=rgba_resize elapsed_ms={:.3} opaque={} output={}x{}",
            started.elapsed().as_secs_f64() * 1000.0,
            opaque,
            destination_width,
            destination_height,
        );
    }
    image::RgbaImage::from_raw(
        destination_width,
        destination_height,
        destination_image.into_vec(),
    )
    .context("viewer RGBA resizer returned an invalid buffer")
}

/// Thumbnails made before the checkerboard (`transparency.rs`) show a
/// transparent photo on black. Nothing in the file says so, and looking for
/// them would mean decoding every PNG again. So the viewer, which has the
/// pixels, asks for a new thumbnail, once a session, in the background.
/// SVGs have their own cache version instead.
pub(crate) fn renew_transparent_thumbnail(
    reference: &str,
    mtime: i64,
    size_bytes: i64,
    pixels: &image::RgbaImage,
) {
    if crate::image_format::uses(reference, crate::image_format::DecoderKind::Image)
        && !rgba_fully_opaque(pixels)
    {
        request_quality_upgrade(reference.to_owned(), Some(mtime), Some(size_bytes));
    }
}

/// True when every alpha byte is 255, scanned in bands on the rayon pool.
fn rgba_fully_opaque(source: &image::RgbaImage) -> bool {
    use rayon::prelude::*;
    source
        .as_raw()
        .par_chunks(4 * 65_536)
        .all(|band| band.chunks_exact(4).all(|pixel| pixel[3] == 255))
}

/// Opaque RGBA copy of `source`, converted in row bands on the rayon pool.
/// Same bytes as `DynamicImage::ImageRgb8(..).into_rgba8()`. The buffer is
/// allocated zeroed (lazily mapped) and every byte, alpha included, is
/// written by the bands, so page faults are spread over the threads too.
fn rgb_to_rgba(source: &image::RgbImage) -> image::RgbaImage {
    use rayon::prelude::*;
    let (width, height) = source.dimensions();
    let row = width as usize;
    let mut pixels = vec![0u8; row * height as usize * 4];
    if row > 0 {
        pixels
            .par_chunks_mut(row * 4 * 64)
            .zip(source.as_raw().par_chunks(row * 3 * 64))
            .for_each(|(destination, source)| {
                for (to, from) in destination.chunks_exact_mut(4).zip(source.chunks_exact(3)) {
                    to.copy_from_slice(&[from[0], from[1], from[2], 255]);
                }
            });
    }
    image::RgbaImage::from_raw(width, height, pixels).expect("RGBA buffer matches dimensions")
}

/// `resize_viewer_image` that moves a same-size RGBA source into the result
/// instead of copying it (a 1:1 decode of a 75 MP RGBA PNG copied ~290 MB).
/// A shared source (still retained, or cached elsewhere) is copied as before.
fn resize_viewer_image_owned(
    source: Arc<DynamicImage>,
    destination_width: u32,
    destination_height: u32,
) -> Result<image::RgbaImage> {
    let same_size_rgba = matches!(*source, DynamicImage::ImageRgba8(_))
        && source.width() == destination_width
        && source.height() == destination_height;
    if same_size_rgba {
        match Arc::try_unwrap(source) {
            Ok(DynamicImage::ImageRgba8(image)) => {
                if std::env::var_os("PICASA_TRACE").is_some() {
                    eprintln!(
                        "PIC_DECODE stage=rgba_conversion elapsed_ms=0.000 output={}x{} source=rgba_moved",
                        destination_width, destination_height,
                    );
                }
                Ok(image)
            }
            Ok(other) => resize_viewer_image(&other, destination_width, destination_height),
            Err(shared) => resize_viewer_image(&shared, destination_width, destination_height),
        }
    } else {
        resize_viewer_image(&source, destination_width, destination_height)
    }
}

fn resize_viewer_image(
    source: &DynamicImage,
    destination_width: u32,
    destination_height: u32,
) -> Result<image::RgbaImage> {
    match source {
        DynamicImage::ImageRgb8(source) => {
            let started = std::time::Instant::now();
            // A same-size "resize" only copied the decode; convert it directly.
            let same_size =
                source.width() == destination_width && source.height() == destination_height;
            let resized;
            let rgb = if same_size {
                source
            } else {
                resized = resize_viewer_rgb(source, destination_width, destination_height)?;
                &resized
            };
            let rgba = rgb_to_rgba(rgb);
            if std::env::var_os("PICASA_TRACE").is_some() {
                eprintln!(
                    "PIC_DECODE stage=rgba_conversion elapsed_ms={:.3} output={}x{} source={}",
                    started.elapsed().as_secs_f64() * 1000.0,
                    destination_width,
                    destination_height,
                    if same_size { "rgb_direct" } else { "rgb_resized" },
                );
            }
            Ok(rgba)
        }
        DynamicImage::ImageRgba8(source) => resize_viewer_rgba(
            source,
            destination_width,
            destination_height,
        ),
        _ => {
            let started = std::time::Instant::now();
            let rgba = source.to_rgba8();
            if std::env::var_os("PICASA_TRACE").is_some() {
                eprintln!(
                    "PIC_DECODE stage=rgba_conversion elapsed_ms={:.3} output={}x{} source=full",
                    started.elapsed().as_secs_f64() * 1000.0,
                    rgba.width(),
                    rgba.height(),
                );
            }
            resize_viewer_rgba(&rgba, destination_width, destination_height)
        }
    }
}

pub fn exif_orientation(reference: &str) -> u16 {
    #[cfg(target_os = "linux")]
    if crate::network_shares::private(reference) {
        if is_nikon_raw(reference) {
            return remote_nef_orientation(reference).unwrap_or(1);
        }
        if is_jpeg(reference) {
            return remote_jpeg_orientation(reference).unwrap_or(1);
        }
    }
    let local = match crate::source::materialize(reference) {
        Ok(path) => path,
        Err(_) => return 1,
    };
    let modified = fs::metadata(&local)
        .and_then(|metadata| metadata.modified())
        .ok()
        .and_then(|modified| modified.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|duration| duration.as_nanos())
        .unwrap_or(0);
    let key = (local.clone(), modified);
    let cache = VIEWER_ORIENTATION_CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    if let Some(orientation) = cache.lock().unwrap().get(&key).copied() {
        return orientation;
    }

    let orientation = fs::File::open(local)
        .ok()
        .map(|mut file| orientation_from_container(&mut file))
        .unwrap_or(1);
    let mut cache = cache.lock().unwrap();
    if cache.len() >= 256 {
        if let Some(oldest) = cache.keys().next().cloned() {
            cache.remove(&oldest);
        }
    }
    cache.insert(key, orientation);
    orientation
}

/// Inspect only the JPEG header for EXIF orientation on native network
/// shares. Network originals cannot be materialized, and reading the whole
/// image here would duplicate the viewer's later source read.
#[cfg(target_os = "linux")]
fn remote_jpeg_orientation(reference: &str) -> Option<u16> {
    let metadata = crate::network_shares::stat(reference).ok()?;
    let key = (
        reference.to_owned(),
        metadata.mtime.unwrap_or(0),
        i64::try_from(metadata.size).ok()?,
    );
    let cache = REMOTE_JPEG_ORIENTATION_CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    if let Some(orientation) = cache.lock().ok()?.get(&key).copied() {
        return Some(orientation);
    }

    // Camera EXIF blocks are stored near the start of JPEG files. A bounded
    // prefix supports large metadata blocks without downloading the original.
    let header = crate::source::read_range(reference, 0, 256 * 1024).ok()?;
    let orientation = jpeg_orientation_from_header(&header);

    let mut cache = cache.lock().ok()?;
    if cache.len() >= 512 {
        if let Some(oldest) = cache.keys().next().cloned() {
            cache.remove(&oldest);
        }
    }
    cache.insert(key, orientation);
    Some(orientation)
}

pub(super) fn jpeg_orientation_from_header(header: &[u8]) -> u16 {
    crate::photo_metadata::read_exif(&mut Cursor::new(header))
        .and_then(|exif| {
            exif.get_field(exif::Tag::Orientation, exif::In::PRIMARY)
                .and_then(|field| match &field.value {
                    exif::Value::Short(values) => values.first().copied(),
                    exif::Value::Long(values) => values.first().copied().map(|value| value as u16),
                    _ => None,
                })
        })
        .filter(|orientation| (1..=8).contains(orientation))
        .unwrap_or(1)
}

/// Float frames (RAW develops) are turned in float: an 8-bit detour would
/// cost two full-size conversions and quantise the develop before the recipe.
/// Every other image is turned as RGBA8.
pub fn apply_orientation(image: DynamicImage, orientation: u16) -> DynamicImage {
    if !(2..=8).contains(&orientation) {
        return image;
    }
    match image {
        DynamicImage::ImageRgba32F(frame) => {
            DynamicImage::ImageRgba32F(orient_buffer(&frame, orientation))
        }
        other => DynamicImage::ImageRgba8(orient_buffer(&other.to_rgba8(), orientation)),
    }
}

/// EXIF orientations 2..=8 on any pixel type; any other value copies. Every
/// core turns a few rows of the result: a full-size float frame is 390 MB.
fn orient_buffer<P: image::Pixel + 'static>(
    image: &image::ImageBuffer<P, Vec<P::Subpixel>>,
    orientation: u16,
) -> image::ImageBuffer<P, Vec<P::Subpixel>>
where
    P::Subpixel: Send + Sync,
{
    use image::Primitive;
    use rayon::prelude::*;
    /// Rows and columns turned together, so that a quarter turn stays in the
    /// processor's cache.
    const TILE: usize = 32;
    let channels = usize::from(P::CHANNEL_COUNT);
    let (width, height) = (image.width() as usize, image.height() as usize);
    if width == 0 || height == 0 || !(2..=8).contains(&orientation) {
        return image.clone();
    }
    let turned = orientation >= 5;
    let (out_width, out_height) = if turned { (height, width) } else { (width, height) };
    // Where the pixel for a place in the result comes from.
    let from = |x: usize, y: usize| match orientation {
        2 => (width - 1 - x, y),
        3 => (width - 1 - x, height - 1 - y),
        4 => (x, height - 1 - y),
        5 => (y, x),
        6 => (y, height - 1 - x),
        7 => (width - 1 - y, height - 1 - x),
        _ => (width - 1 - y, x),
    };
    let source = image.as_raw();
    let mut pixels = vec![P::Subpixel::DEFAULT_MIN_VALUE; out_width * out_height * channels];
    pixels
        .par_chunks_mut(out_width * channels * TILE)
        .enumerate()
        .for_each(|(block, rows)| {
            for left in (0..out_width).step_by(TILE) {
                let right = (left + TILE).min(out_width);
                for (y, row) in rows.chunks_exact_mut(out_width * channels).enumerate() {
                    let y = block * TILE + y;
                    let out = &mut row[left * channels..right * channels];
                    for (x, pixel) in (left..right).zip(out.chunks_exact_mut(channels)) {
                        let (x, y) = from(x, y);
                        let at = (y * width + x) * channels;
                        pixel.copy_from_slice(&source[at..at + channels]);
                    }
                }
            }
        });
    image::ImageBuffer::from_raw(out_width as u32, out_height as u32, pixels)
        .expect("a turned picture has as many pixels")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    #[test]
    fn a_float_frame_is_turned_upright_without_losing_precision() {
        let mut frame = image::Rgba32FImage::new(3, 2);
        let marked = image::Rgba([0.123_456_7_f32, 0.5, 1.25, 1.0]);
        frame.put_pixel(2, 1, marked);
        for orientation in 2..=8u16 {
            let DynamicImage::ImageRgba32F(turned) =
                apply_orientation(DynamicImage::ImageRgba32F(frame.clone()), orientation)
            else {
                panic!("orientation {orientation} left float");
            };
            let expected = if orientation >= 5 { (2, 3) } else { (3, 2) };
            assert_eq!(turned.dimensions(), expected, "orientation {orientation}");
            assert_eq!(
                turned.pixels().filter(|pixel| **pixel == marked).count(),
                1,
                "orientation {orientation}"
            );
        }
    }

    #[test]
    fn every_orientation_puts_each_pixel_in_its_place() {
        use image::imageops::{flip_horizontal, flip_vertical, rotate180, rotate270, rotate90};
        // Wider and taller than a tile, with ragged edges.
        let image = image::RgbaImage::from_fn(71, 45, |x, y| {
            image::Rgba([x as u8, y as u8, (x ^ y) as u8, 255])
        });
        for (orientation, expected) in [
            (2, flip_horizontal(&image)),
            (3, rotate180(&image)),
            (4, flip_vertical(&image)),
            (5, rotate270(&flip_horizontal(&image))),
            (6, rotate90(&image)),
            (7, rotate90(&flip_horizontal(&image))),
            (8, rotate270(&image)),
        ] {
            assert!(
                orient_buffer(&image, orientation) == expected,
                "orientation {orientation}"
            );
        }
    }

    struct RetainFixture {
        path: std::path::PathBuf,
        fingerprint: crate::source::ViewerSourceFingerprint,
    }

    impl RetainFixture {
        fn new(name: &str, image: DynamicImage) -> Self {
            let path = std::env::temp_dir()
                .join(format!("pic-retain-{}-{name}.png", std::process::id()));
            image.save(&path).unwrap();
            let size_bytes = std::fs::metadata(&path).unwrap().len() as i64;
            Self {
                path,
                fingerprint: crate::source::ViewerSourceFingerprint {
                    mtime: 1_700_000_000,
                    size_bytes,
                },
            }
        }

        fn reference(&self) -> &str {
            self.path.to_str().unwrap()
        }

        fn front(&self, owner: Option<u64>) {
            self.front_in(TEST_PANE, owner);
        }

        fn front_in(&self, pane: ViewerPaneId, owner: Option<u64>) {
            viewer_retain_front(pane, self.reference(), self.fingerprint, owner);
        }

        fn decode_with(
            &self,
            width: u32,
            height: u32,
            owner: u64,
            active: bool,
            during: impl Fn(),
        ) -> image::RgbaImage {
            let fingerprint = self.fingerprint;
            let context = crate::source::ViewerReadContext::new(
                || crate::source::ViewerReadLane::Foreground,
                || false,
                Some(fingerprint),
            );
            let active = move || active;
            let retention = ViewerRetention {
                owner,
                active: &active,
            };
            let during_called = Cell::new(false);
            decode_for_viewer_retaining(
                self.reference(),
                width,
                height,
                Some(&context),
                Some(&retention),
                || {
                    if !during_called.replace(true) {
                        during();
                    }
                    false
                },
            )
            .unwrap()
        }

        fn fit(&self, owner: u64) -> image::RgbaImage {
            self.decode_with(64, 64, owner, true, || {})
        }

        fn native(&self, owner: u64) -> image::RgbaImage {
            self.decode_with(u32::MAX, u32::MAX, owner, true, || {})
        }
    }

    impl Drop for RetainFixture {
        fn drop(&mut self) {
            let _ = std::fs::remove_file(&self.path);
        }
    }

    fn retain_rgb(name: &str) -> RetainFixture {
        RetainFixture::new(
            name,
            DynamicImage::ImageRgb8(image::RgbImage::from_fn(320, 200, |x, y| {
                image::Rgb([(x % 251) as u8, (y % 241) as u8, ((x * y) % 239) as u8])
            })),
        )
    }

    fn retain_rgba(name: &str) -> RetainFixture {
        RetainFixture::new(
            name,
            DynamicImage::ImageRgba8(image::RgbaImage::from_fn(300, 210, |x, y| {
                image::Rgba([(x % 251) as u8, (y % 241) as u8, 90, ((x + y) % 256) as u8])
            })),
        )
    }

    /// The pane the single-viewer retention tests run in.
    const TEST_PANE: ViewerPaneId = ViewerPaneId(u64::MAX);
    /// A second pane, as Compare Mode will have.
    const OTHER_TEST_PANE: ViewerPaneId = ViewerPaneId(u64::MAX - 1);

    fn reset_retention() {
        let dropped = {
            let mut state = VIEWER_RETAIN.lock().unwrap();
            state.fronts.clear();
            std::mem::take(&mut state.slots)
        };
        drop(dropped);
        VIEWER_RETAIN_LIMIT_OVERRIDE.store(0, Ordering::Relaxed);
    }

    /// The retention tests share VIEWER_RETAIN and the limit override, so
    /// they run one at a time even under a parallel `cargo test`, each
    /// starting and ending with an empty slot and the default limit.
    struct RetentionTestGuard(#[allow(dead_code)] std::sync::MutexGuard<'static, ()>);

    impl Drop for RetentionTestGuard {
        fn drop(&mut self) {
            reset_retention();
        }
    }

    fn retention_guard() -> RetentionTestGuard {
        static LOCK: Mutex<()> = Mutex::new(());
        let guard = LOCK.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        reset_retention();
        RetentionTestGuard(guard)
    }

    #[test]
    fn retention_publishes_only_for_the_owner_of_the_photo_in_front() {
        let _guard = retention_guard();
        let a = retain_rgb("owner-a");
        let b = retain_rgb("owner-b");
        a.front(Some(1));
        a.fit(1);
        assert_eq!(viewer_retained_bytes(), 320 * 200 * 3);
        // A neighbour prefetch (not the owner, not in front) leaves it alone.
        b.fit(2);
        assert!(viewer_retain_lookup(&ViewerRetainPhoto {
            reference: a.reference().to_owned(),
            fingerprint: a.fingerprint,
        })
        .is_some());
        reset_retention();
    }

    #[test]
    fn cancelled_or_closed_decode_does_not_publish() {
        let _guard = retention_guard();
        let a = retain_rgb("cancel");
        a.front(Some(1));
        a.decode_with(64, 64, 1, false, || {});
        assert_eq!(viewer_retained_bytes(), 0, "cancelled request published");
        // The viewer closes while the worker is decoding.
        a.front(Some(1));
        a.decode_with(64, 64, 1, true, || release_viewer_full_decode(TEST_PANE));
        assert_eq!(viewer_retained_bytes(), 0, "late worker refilled a closed viewer");
        reset_retention();
    }

    #[test]
    fn navigation_drops_pixels_and_stale_workers_cannot_publish_or_take() {
        let _guard = retention_guard();
        let a = retain_rgb("nav-a");
        let b = retain_rgb("nav-b");
        a.front(Some(1));
        a.fit(1);
        assert!(viewer_retained_bytes() > 0);
        // Navigating to a JPEG/RAW/cached photo names it without an owner.
        b.front(None);
        assert_eq!(viewer_retained_bytes(), 0, "previous photo's pixels kept");
        a.fit(1);
        assert_eq!(viewer_retained_bytes(), 0, "stale worker published");

        // Back on A with a newer request: the old request cannot remove them.
        a.front(Some(3));
        a.fit(3);
        let kept = viewer_retained_bytes();
        assert!(kept > 0);
        a.native(1);
        assert_eq!(viewer_retained_bytes(), kept, "stale 1:1 decode took a newer slot");
        reset_retention();
    }

    #[test]
    fn promoted_prefetch_publishes_when_it_finishes() {
        let _guard = retention_guard();
        let a = retain_rgb("promote");
        a.front(None);
        a.decode_with(64, 64, 7, true, || {});
        assert_eq!(viewer_retained_bytes(), 0, "unowned prefetch published");
        // Promoted to foreground while decoding: ownership decides at the end.
        a.decode_with(64, 64, 8, true, || a.front(Some(8)));
        assert_eq!(viewer_retained_bytes(), 320 * 200 * 3);
        reset_retention();
    }

    #[test]
    fn retain_limit_uses_the_decoded_buffer_size() {
        let _guard = retention_guard();
        let a = retain_rgb("limit");
        let decoded = 320 * 200 * 3;
        a.front(Some(1));
        VIEWER_RETAIN_LIMIT_OVERRIDE.store(decoded - 1, Ordering::Relaxed);
        a.fit(1);
        assert_eq!(viewer_retained_bytes(), 0, "over-limit decode retained");
        VIEWER_RETAIN_LIMIT_OVERRIDE.store(decoded, Ordering::Relaxed);
        a.fit(1);
        assert_eq!(viewer_retained_bytes(), decoded);
        assert_eq!(VIEWER_RETAIN_LIMIT_BYTES, 320 * 1024 * 1024);
        reset_retention();
    }

    #[test]
    fn panes_keep_their_own_pixels_within_one_shared_budget() {
        let _guard = retention_guard();
        let a = retain_rgb("pane-a");
        let b = retain_rgb("pane-b");
        let c = retain_rgb("pane-c");
        let decoded = 320 * 200 * 3;
        a.front_in(TEST_PANE, Some(1));
        a.fit(1);
        b.front_in(OTHER_TEST_PANE, Some(2));
        b.fit(2);
        assert_eq!(viewer_retained_bytes(), 2 * decoded, "both panes retain");

        // One pane moving to another photo leaves the other pane's pixels.
        c.front_in(OTHER_TEST_PANE, None);
        assert_eq!(viewer_retained_bytes(), decoded, "navigation dropped another pane");
        assert!(viewer_retain_lookup(&ViewerRetainPhoto {
            reference: a.reference().to_owned(),
            fingerprint: a.fingerprint,
        })
        .is_some());

        // The limit is for all panes together; the other pane is not evicted.
        VIEWER_RETAIN_LIMIT_OVERRIDE.store(2 * decoded - 1, Ordering::Relaxed);
        b.front_in(OTHER_TEST_PANE, Some(3));
        b.fit(3);
        assert_eq!(viewer_retained_bytes(), decoded, "shared budget exceeded");

        // A pane's own 1:1 decode takes only its own pixels.
        a.native(1);
        assert_eq!(viewer_retained_bytes(), 0);

        // Closing one pane keeps the other's.
        VIEWER_RETAIN_LIMIT_OVERRIDE.store(0, Ordering::Relaxed);
        a.front_in(TEST_PANE, Some(4));
        a.fit(4);
        b.fit(3);
        assert_eq!(viewer_retained_bytes(), 2 * decoded);
        release_viewer_full_decode(OTHER_TEST_PANE);
        assert_eq!(viewer_retained_bytes(), decoded, "closing a pane dropped the other");
        reset_retention();
    }

    #[test]
    fn native_decode_takes_retained_pixels_without_changing_them() {
        let _guard = retention_guard();
        for fixture in [retain_rgb("take-rgb"), retain_rgba("take-rgba")] {
            reset_retention();
            let expected = image::open(&fixture.path).unwrap().to_rgba8();
            fixture.front(Some(1));
            fixture.fit(1);
            assert!(viewer_retained_bytes() > 0);
            // Another request's 1:1 decode reuses but does not take.
            let shared = fixture.native(2);
            assert_eq!(shared.as_raw(), expected.as_raw());
            assert!(viewer_retained_bytes() > 0);
            // The owner's 1:1 decode takes ownership: nothing is held twice.
            let native = fixture.native(1);
            assert_eq!(native.as_raw(), expected.as_raw(), "1:1 pixels changed");
            assert_eq!(viewer_retained_bytes(), 0, "pixels held twice at 1:1");
            // Without a slot the same-size RGBA move gives identical pixels.
            let fresh = fixture.native(1);
            assert_eq!(fresh.as_raw(), expected.as_raw());
        }
        reset_retention();
    }

    #[test]
    fn opaque_rgba_resize_skips_alpha_without_changing_pixels() {
        let opaque = image::RgbaImage::from_fn(301, 257, |x, y| {
            image::Rgba([(x * 7) as u8, (y * 5) as u8, (x ^ y) as u8, 255])
        });
        assert!(rgba_fully_opaque(&opaque));
        let fast = resize_viewer_rgba(&opaque, 97, 83).unwrap();

        let source = ImageRef::new(301, 257, opaque.as_raw(), PixelType::U8x4).unwrap();
        let mut premultiplied = Image::new(97, 83, PixelType::U8x4);
        let options = ResizeOptions::new()
            .resize_alg(ResizeAlg::Convolution(FilterType::Hamming))
            .use_alpha(true);
        Resizer::new()
            .resize(&source, &mut premultiplied, &options)
            .unwrap();
        assert_eq!(fast.as_raw(), premultiplied.buffer());

        let mut translucent = opaque.clone();
        translucent.get_pixel_mut(300, 256)[3] = 254;
        assert!(!rgba_fully_opaque(&translucent));
    }

    #[test]
    fn viewer_rgba_conversion_matches_into_rgba8_at_same_and_smaller_size() {
        // More than one 64-row band, odd width.
        let rgb = image::RgbImage::from_fn(97, 211, |x, y| {
            image::Rgb([(x * 5) as u8, (y * 3) as u8, (x + y) as u8])
        });
        let source = DynamicImage::ImageRgb8(rgb.clone());
        let direct = resize_viewer_image(&source, 97, 211).unwrap();
        assert_eq!(direct, DynamicImage::ImageRgb8(rgb.clone()).into_rgba8());

        let resized = resize_viewer_image(&source, 40, 87).unwrap();
        let expected = resize_viewer_rgb(&rgb, 40, 87).unwrap();
        assert_eq!(resized, DynamicImage::ImageRgb8(expected).into_rgba8());
    }

    #[test]
    fn canceled_remote_dng_reaches_its_network_read_stage() {
        let checks = Cell::new(0);
        let error = decode_for_viewer_with_cancel(
            "nfs://example.invalid/share/photo.dng",
            800,
            600,
            None,
            || {
                let next = checks.get() + 1;
                checks.set(next);
                next >= 3
            },
        )
        .expect_err("cancelled DNG request must stop before network I/O");

        assert_eq!(error.to_string(), "cancelled at before_remote_dng_read");
    }

    #[test]
    fn cancelled_remote_jpeg_stops_before_source_read() {
        let checks = Cell::new(0);
        let error = decode_for_viewer_with_cancel(
            "smb://example.invalid/share/photo.jpg",
            1124,
            794,
            None,
            || {
                let next = checks.get() + 1;
                checks.set(next);
                next >= 3
            },
        )
        .expect_err("cancelled request must not attempt a network read");
        assert!(error
            .to_string()
            .contains("cancelled at before_source_read"));
        assert_eq!(checks.get(), 3);
    }

    #[test]
    fn reads_exif_orientation_from_a_jpeg_header_prefix() {
        let header = [
            0xff, 0xd8, // SOI
            0xff, 0xe1, 0x00, 0x22, // APP1 segment, 32 byte payload
            b'E', b'x', b'i', b'f', 0, 0, // EXIF identifier
            b'I', b'I', 0x2a, 0, 8, 0, 0, 0, // TIFF header
            1, 0, // one IFD entry
            0x12, 0x01, 3, 0, 1, 0, 0, 0, 6, 0, 0, 0, // orientation = 6
            0, 0, 0, 0, // next IFD
            0xff, 0xda, // SOS follows
        ];
        assert_eq!(jpeg_orientation_from_header(&header), 6);
    }
}

#[cfg(test)]
mod raw_thumbnail_tests {
    use super::*;

    #[test]
    #[ignore = "set PICASA_TEST_RAW to profile a local RAW thumbnail"]
    fn profiles_requested_raw_thumbnail() {
        let path = std::env::var("PICASA_TEST_RAW").expect("PICASA_TEST_RAW must name a fixture");
        let started = std::time::Instant::now();
        let decoded = decode_raw_thumbnail(&path).unwrap();
        eprintln!("RAW thumbnail strategy={} elapsed_ms={} source={}x{} output={}x{}",
            decoded.scale, started.elapsed().as_millis(), decoded.source_width,
            decoded.source_height, decoded.image.width(), decoded.image.height());
        assert!(decoded.image.width() > 0);
        assert!(decoded.image.height() > 0);
        let destination = std::env::temp_dir().join(format!(
            "pic-profile-thumbnail-{}.jpg", std::process::id()
        ));
        let started = std::time::Instant::now();
        create_uncached(&path, &destination).unwrap();
        let thumbnail = image::open(&destination).unwrap();
        eprintln!("RAW thumbnail cache_generation_ms={} cached_dimensions={}x{}",
            started.elapsed().as_millis(), thumbnail.width(), thumbnail.height());
        assert!(thumbnail.width().max(thumbnail.height()) <= thumbnail_size());
        fs::remove_file(destination).unwrap();
    }

    #[test]
    fn non_nikon_raw_never_uses_nikon_thumbnail_fallbacks() {
        for path in [
            "photo.dng",
            "photo.DNG",
            "photo.CR2",
            "photo.ARW",
            "photo.RAF",
        ] {
            assert!(is_raw(path));
            assert!(!is_nikon_raw(path));
        }
        assert!(is_nikon_raw("photo.NEF"));
        assert!(is_nikon_raw("photo.nrw"));
        assert!(is_dng("photo.DNG"));
        assert!(!is_dng("photo.NEF"));
    }

    #[test]
    fn broken_dng_returns_all_strategy_errors_and_releases_recovery_worker() {
        use rayon::prelude::*;

        let directory = std::env::temp_dir().join(format!(
            "pic-broken-dng-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir(&directory).unwrap();
        let path = directory.join("broken.DNG");
        fs::write(&path, b"II\x2a\x00\x08\x00\x00\x00").unwrap();
        let pool = rayon::ThreadPoolBuilder::new()
            .num_threads(2)
            .build()
            .unwrap();
        // Exercise callers from a parallel bulk pool as well as repeated
        // failures, so an error cannot leave the recovery mutex held.
        pool.install(|| {
            (0..4).into_par_iter().for_each(|_| {
                let error = decode_raw_thumbnail(path.to_str().unwrap())
                    .err()
                    .unwrap()
                    .to_string();
                assert!(error.contains("preview extraction:"), "{error}");
                assert!(error.contains("thumbnail extraction:"), "{error}");
                assert!(error.contains("full RAW recovery:"), "{error}");
                assert!(!error.contains("Nikon"), "{error}");
            });
        });
        fs::remove_file(path).unwrap();
        fs::remove_dir(directory).unwrap();
    }

    #[test]
    #[ignore = "set PICASA_TEST_DNG to a DNG with a broken preview and readable sensor data"]
    fn recovers_requested_dng_with_broken_preview() {
        let path = std::env::var("PICASA_TEST_DNG").expect("PICASA_TEST_DNG must name a fixture");
        let before = fs::metadata(&path).unwrap();
        let params = rawler::decoders::RawDecodeParams::default();
        assert!(rawler_decode(&path, "test_preview", || Ok(
            rawler::analyze::extract_preview_pixels(&path, &params)?
        ))
        .is_err());
        assert!(rawler_decode(&path, "test_thumbnail", || Ok(
            rawler::analyze::extract_thumbnail_pixels(&path, &params)?
        ))
        .is_err());
        let decoded = decode_raw_thumbnail(&path).unwrap();
        assert_eq!(decoded.scale, "full RAW recovery");
        assert!(decoded.source_width > thumbnail_size());
        assert!(decoded.source_height > thumbnail_size());
        assert_eq!(
            decoded.image.width().max(decoded.image.height()),
            thumbnail_size()
        );

        let destination =
            std::env::temp_dir().join(format!("pic-dng-test-{}.jpg", std::process::id()));
        create_uncached(&path, &destination).unwrap();
        let cached = image::open(&destination).unwrap();
        assert_eq!(cached.width().max(cached.height()), thumbnail_size());
        fs::remove_file(destination).unwrap();
        let after = fs::metadata(&path).unwrap();
        assert_eq!(before.len(), after.len());
        assert_eq!(before.modified().unwrap(), after.modified().unwrap());
    }
}


#[cfg(test)]
mod embedded_nef_color_profile_tests {
    use super::*;

    #[test]
    fn embedded_nef_jpeg_converts_wide_gamut_to_srgb_for_viewer_and_export() {
        use image::ImageEncoder;
        let xy = |x, y| lcms2::CIExyY { x, y, Y: 1.0 };
        let primaries = lcms2::CIExyYTRIPLE {
            Red: xy(0.7347, 0.2653),
            Green: xy(0.1596, 0.8404),
            Blue: xy(0.0366, 0.0001),
        };
        let gamma = lcms2::ToneCurve::new(1.8);
        let icc = lcms2::Profile::new_rgb(
            &xy(0.3457, 0.3585), &primaries, &[&gamma, &gamma, &gamma],
        ).unwrap().icc().unwrap();
        let source_rgb = image::RgbImage::from_pixel(128, 96, image::Rgb([128, 64, 32]));
        let mut jpeg = Vec::new();
        let mut encoder = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut jpeg, 100);
        encoder.set_icc_profile(icc).unwrap();
        encoder.write_image(
            source_rgb.as_raw(), 128, 96, image::ExtendedColorType::Rgb8,
        ).unwrap();

        // A classic little-endian TIFF root IFD pointing to one embedded JPEG,
        // matching the Nikon NEF JPEGInterchangeFormat tags. No private photo.
        let mut nef = b"II\x2a\0\x08\0\0\0".to_vec();
        nef.extend_from_slice(&2u16.to_le_bytes());
        for (tag, value) in [(0x0201u16, 38u32), (0x0202u16, jpeg.len() as u32)] {
            nef.extend_from_slice(&tag.to_le_bytes());
            nef.extend_from_slice(&4u16.to_le_bytes());
            nef.extend_from_slice(&1u32.to_le_bytes());
            nef.extend_from_slice(&value.to_le_bytes());
        }
        nef.extend_from_slice(&0u32.to_le_bytes());
        assert_eq!(nef.len(), 38);
        nef.extend_from_slice(&jpeg);
        assert_eq!(
            nef_embedded_preview_from_bytes(&nef).unwrap().as_deref(),
            Some(jpeg.as_slice()),
            "remote bounded viewer must find the same embedded camera JPEG"
        );
        let path = std::env::temp_dir().join(format!(
            "pic-nef-icc-{}-{}.NEF", std::process::id(),
            std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)
                .unwrap().as_nanos(),
        ));
        std::fs::write(&path, &nef).unwrap();
        let reference = path.to_str().unwrap();
        let thumbnail = decode_raw_thumbnail_inner(reference, 64).unwrap();
        assert_eq!(thumbnail.scale, "smallest sufficient camera JPEG");
        assert_eq!(
            (thumbnail.source_width, thumbnail.source_height),
            (128, 96)
        );
        assert_eq!(thumbnail.image.dimensions(), (64, 48));
        let thumbnail_pixel = thumbnail.image.get_pixel(16, 16).0;
        for (actual, expected) in thumbnail_pixel.into_iter().zip([191u8, 53, 29]) {
            assert!(actual.abs_diff(expected) <= 8,
                "cached NEF thumbnail lost its embedded JPEG ICC transform: {thumbnail_pixel:?}");
        }

        let decoded = decode_viewer_jpeg(&jpeg, 128, 96, reference).unwrap();
        let pixel = decoded.to_rgb8().get_pixel(32, 32).0;
        // This is the calibrated camera-look reference consumed by the sensor
        // renderer. Independently verified ProPhoto RGB -> sRGB transform.
        for (actual, expected) in pixel.into_iter().zip([191u8, 53, 29]) {
            assert!(actual.abs_diff(expected) <= 8,
                "embedded NEF camera reference lost its ICC transform: {pixel:?}");
        }
        std::fs::remove_file(path).unwrap();
    }

    /// Run with PIC_TEST_RAW pointing at a local NEF to prove the half-size
    /// export check reads the same geometry from headers as from a full
    /// unpack, and still accepts or rejects half size at the 1.5× boundary.
    #[test]
    #[ignore = "requires PIC_TEST_RAW pointing to a local Nikon NEF"]
    fn real_nef_half_export_checks_size_before_unpacking() {
        let reference = std::env::var("PIC_TEST_RAW")
            .expect("set PIC_TEST_RAW to a local Nikon NEF");
        let raw_source =
            rawler::rawsource::RawSource::new(std::path::Path::new(&reference)).unwrap();
        let decoder = rawler::get_decoder(&raw_source).unwrap();
        let params = rawler::decoders::RawDecodeParams::default();
        let header = decoder.raw_image(&raw_source, &params, true).unwrap();
        let unpacked = decoder.raw_image(&raw_source, &params, false).unwrap();
        let half_edge = crate::develop::half_size_long_edge(&header)
            .expect("dummy decode should expose a Bayer CFA");
        assert_eq!(Some(half_edge), crate::develop::half_size_long_edge(&unpacked),
            "header-only geometry must match the unpacked image");
        drop(unpacked);

        let largest_eligible = (half_edge as f32 / 1.5).floor() as u32;
        let image = develop_nef_half_for_export(&reference, largest_eligible, 1.0)
            .unwrap()
            .expect("half size covers an export at exactly 1.5x oversampling");
        assert_eq!(image.width().max(image.height()) as usize, half_edge);
        assert!(develop_nef_half_for_export(&reference, largest_eligible + 1, 1.0)
            .unwrap()
            .is_none(), "half size must be rejected below 1.5x oversampling");
    }

    /// Run with PIC_TEST_RAW pointing at a local NEF to prove the detailed
    /// viewer output is sensor-developed and not the embedded JPEG frame.
    #[test]
    #[ignore = "requires PIC_TEST_RAW pointing to a local Nikon NEF"]
    fn real_nef_sensor_render_uses_full_source_and_camera_look_reference() {
        let reference = std::env::var("PIC_TEST_RAW")
            .expect("set PIC_TEST_RAW to a local Nikon NEF");
        let source = std::path::Path::new(&reference);
        let source_bytes = std::fs::read(source).unwrap();
        let source_hash = blake3::hash(&source_bytes);
        let embedded = nef_embedded_preview(source).unwrap().unwrap();
        let (width, height) = jpeg_dimensions(&embedded).unwrap();
        let orientation = exif_orientation(&reference);
        let (fit_target_width, fit_target_height) =
            viewer_target_dimensions(width, height, orientation, 128, 96);
        let fit_reference = decode_viewer_jpeg(
            &embedded,
            fit_target_width,
            fit_target_height,
            &reference,
        )
        .unwrap();
        let (fit, fit_width, fit_height) = decode_local_raw_for_viewer(
            &reference,
            orientation,
            128,
            96,
            crate::develop::DevelopIntent::Foreground,
            &|| false,
            &mut None,
        )
        .expect("decode the fast embedded-JPEG Fit path");
        assert_eq!((fit_width, fit_height), (fit_target_width, fit_target_height));
        assert_eq!(fit.to_rgb8(), fit_reference.to_rgb8(),
            "bounded Fit requests should retain Nikon's camera-rendered JPEG");

        let (image, target_width, target_height) = decode_local_raw_for_viewer(
            &reference,
            orientation,
            u32::MAX,
            u32::MAX,
            crate::develop::DevelopIntent::Foreground,
            &|| false,
            &mut None,
        )
        .expect("develop NEF sensor pixels for the detailed viewer");
        assert_eq!((target_width, target_height), (image.width(), image.height()));
        assert!(image.width() >= 5000 && image.height() >= 3000,
            "sensor render is not full resolution: {}x{}", image.width(), image.height());

        assert_eq!((image.width(), image.height()), (width, height));
        let camera = decode_viewer_jpeg(&embedded, width, height, &reference)
            .unwrap()
            .to_rgb8();
        let developed = image.to_rgb8();
        let mut different = 0usize;
        let mut total_delta = 0u64;
        let mut channel_delta = [0u64; 3];
        let mut samples = 0usize;
        for y in (0..height).step_by(16) {
            for x in (0..width).step_by(16) {
                let actual = developed.get_pixel(x, y).0;
                let expected = camera.get_pixel(x, y).0;
                let delta: u64 = (0..3)
                    .map(|channel| u64::from(actual[channel].abs_diff(expected[channel])))
                    .sum();
                total_delta += delta;
                for channel in 0..3 {
                    channel_delta[channel] +=
                        u64::from(actual[channel].abs_diff(expected[channel]));
                }
                different += usize::from(delta > 0);
                samples += 1;
            }
        }
        assert!(different > samples / 4,
            "viewer is still copying embedded JPEG pixels: {different}/{samples} sample pixels differ");
        for (channel, total) in channel_delta.into_iter().enumerate() {
            let mean_delta = total as f64 / samples as f64;
            assert!(mean_delta < 25.0,
                "camera look has a channel cast: channel={channel} mean_abs_delta={mean_delta:.2}");
        }
        assert_eq!(blake3::hash(&std::fs::read(source).unwrap()), source_hash,
            "sensor development must leave the original NEF unchanged");
        if let Some(output) = std::env::var_os("PIC_TEST_OUTPUT") {
            image
                .to_rgb8()
                .save(output)
                .expect("write optional real-NEF render for visual inspection");
        }
        eprintln!(
            "PIC_TEST_NEF sensor_output={}x{} samples={} differing_pixels={} mean_abs_rgb_delta={:.2}",
            image.width(), image.height(), samples, different,
            total_delta as f64 / (samples * 3) as f64,
        );
    }
}
