//! User-file overlays and CPU compositing.
//!
//! Each overlay keeps a link to the PNG/JPG the user chose and a managed copy
//! (see `overlay_store`). Drawing prefers the original while it is readable,
//! so edits to it show; a moved or deleted original falls back to the copy.
//! Recipes from before copies existed (a bare `file:` link, or a bare hash in
//! a legacy directory) stay readable.
//!
//! Decoded assets are kept in a small process-wide cache so batch operations
//! (thumbnail rendering, batch export of 100 photos sharing one logo) decode
//! each asset at most once.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Instant;

use super::render::{Channels, RenderChannel};
use anyhow::{Context, Result};
use gio::prelude::FileExt;
use image::RgbaImage;
use rayon::prelude::*;

use super::model::{EditRecipe, OverlaySpec};

/// Overrides the managed overlay directory. Used by tests.
pub const OVERLAY_DIR_ENV_VAR: &str = "PIC_OVERLAY_DIR";

const ASSET_CACHE_CAPACITY: usize = 12;
const SCALED_CACHE_CAPACITY: usize = 64;
/// Limit of each of the two caches in bytes: a full-size overlay of a 24 MP
/// export is 96 MB, a logo a few.
const CACHE_BYTES: usize = 256 * 1024 * 1024;

/// Drop the oldest images (first in the list) over `capacity` or `bytes`. The
/// newest always stays: it is in use.
fn trim_cache<K>(cache: &mut Vec<(K, Arc<RgbaImage>)>, capacity: usize, bytes: usize) {
    let mut total: usize = cache.iter().map(|(_, image)| image.as_raw().len()).sum();
    while cache.len() > 1 && (cache.len() > capacity || total > bytes) {
        total -= cache.remove(0).1.as_raw().len();
    }
}

fn overlay_trace() -> bool {
    std::env::var("PIC_OVERLAY_TRACE").is_ok_and(|value| value == "1")
}

type ScaledCache = Mutex<Vec<((String, u32, u32), Arc<RgbaImage>)>>;
static SCALED_CACHE: OnceLock<ScaledCache> = OnceLock::new();
fn scaled_cache() -> &'static ScaledCache {
    SCALED_CACHE.get_or_init(|| Mutex::new(Vec::new()))
}

fn resize_cached(hash: &str, source: &RgbaImage, width: u32, height: u32) -> Arc<RgbaImage> {
    let started = Instant::now();
    let key = (hash.to_owned(), width, height);
    // Keep the lock until a resize finishes. Otherwise several thumbnail workers
    // can miss the same key and simultaneously repeat an expensive Lanczos resize.
    let mut cache = scaled_cache()
        .lock()
        .expect("scaled overlay cache poisoned");
    if let Some(index) = cache.iter().position(|(entry, _)| entry == &key) {
        let entry = cache.remove(index);
        let result = Arc::clone(&entry.1);
        cache.push(entry);
        if overlay_trace() {
            eprintln!(
                "PIC_OVERLAY resize cache=hit size={}x{} elapsed_us={}",
                width,
                height,
                started.elapsed().as_micros()
            );
        }
        return result;
    }

    // Downscaling a large source directly with Lanczos3 repeatedly visits many
    // source pixels per output pixel. Generate a 2x intermediate using the
    // thumbnail area sampler, then perform the final high-quality Lanczos step.
    // Export-quality near-native-size overlays keep the original source.
    let mut prescale = false;
    let result = Arc::new(if source.width() == width && source.height() == height {
        source.clone()
    } else if source.width() > width.saturating_mul(3) && source.height() > height.saturating_mul(3)
    {
        prescale = true;
        let intermediate = image::imageops::thumbnail(
            source,
            width.saturating_mul(2).max(1),
            height.saturating_mul(2).max(1),
        );
        image::imageops::resize(
            &intermediate,
            width,
            height,
            image::imageops::FilterType::Lanczos3,
        )
    } else {
        image::imageops::resize(source, width, height, image::imageops::FilterType::Lanczos3)
    });
    if overlay_trace() {
        eprintln!(
            "PIC_OVERLAY resize cache=miss size={}x{} prescale={} elapsed_us={}",
            width,
            height,
            prescale,
            started.elapsed().as_micros()
        );
    }
    cache.push((key, Arc::clone(&result)));
    trim_cache(&mut cache, SCALED_CACHE_CAPACITY, CACHE_BYTES);
    result
}

type AssetCache = Mutex<Vec<(String, Arc<RgbaImage>)>>;

static ASSET_CACHE: OnceLock<AssetCache> = OnceLock::new();

fn asset_cache() -> &'static AssetCache {
    ASSET_CACHE.get_or_init(|| Mutex::new(Vec::new()))
}

/// The managed overlay directory: one content-addressed copy per image.
pub fn overlays_dir() -> PathBuf {
    if let Some(dir) = std::env::var_os(OVERLAY_DIR_ENV_VAR) {
        return PathBuf::from(dir);
    }
    dirs::data_dir()
        .unwrap_or_else(|| {
            eprintln!("Could not resolve application data directory for overlays");
            dirs::home_dir()
                .unwrap_or_else(std::env::temp_dir)
                .join(".local/share")
        })
        .join(crate::app_paths::APP_DIRECTORY)
        .join("overlays")
}

/// Validated image dimensions used to size the imported overlay.
#[derive(Debug)]
pub struct PreparedOverlay {
    #[cfg(test)]
    pub hash: String,
    pub width: u32,
    pub height: u32,
    /// "png" or "jpg"
    #[cfg(test)]
    pub format: String,
    #[cfg(test)]
    pub original_name: String,
    #[cfg(test)]
    pub bytes: Vec<u8>,
}

/// Read, validate and hash an overlay file chosen by the user. Pure filesystem
/// work: safe to run off the GTK thread. Imports use `overlay_store::import`.
#[cfg(test)]
pub fn prepare_overlay_asset(source: &Path) -> Result<PreparedOverlay> {
    let bytes = std::fs::read(source)
        .with_context(|| format!("could not read overlay image {}", source.display()))?;
    let original_name = source
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("overlay")
        .to_string();
    prepare_overlay_bytes(&bytes, original_name)
}

/// Validate and hash overlay image bytes. Only PNG and JPG/JPEG are accepted,
/// matching the file picker's filters.
pub fn prepare_overlay_bytes(
    bytes: &[u8],
    _original_name: impl Into<String>,
) -> Result<PreparedOverlay> {
    let image_format = image::guess_format(bytes)?;
    if !matches!(
        image_format,
        image::ImageFormat::Png | image::ImageFormat::Jpeg
    ) {
        anyhow::bail!("Only PNG and JPG overlay images are supported");
    }
    #[cfg(test)]
    let format = match image_format {
        image::ImageFormat::Png => "png",
        image::ImageFormat::Jpeg => "jpg",
        _ => unreachable!(),
    };
    #[cfg(test)]
    let original_name = _original_name.into();
    let started = Instant::now();
    let decoded = image::load_from_memory(bytes).context("could not decode the overlay image")?;
    let (width, height) = (decoded.width(), decoded.height());
    if width == 0 || height == 0 {
        anyhow::bail!("the overlay image is empty");
    }
    if overlay_trace() {
        eprintln!(
            "PIC_OVERLAY import_decode size={}x{} elapsed_us={}",
            width,
            height,
            started.elapsed().as_micros()
        );
    }
    Ok(PreparedOverlay {
        #[cfg(test)]
        hash: blake3::hash(bytes).to_hex().to_string(),
        width,
        height,
        #[cfg(test)]
        format: format.to_string(),
        #[cfg(test)]
        original_name,
        #[cfg(test)]
        bytes: bytes.to_vec(),
    })
}

/// Write the asset into the managed directory (idempotent for identical
/// content) and record it in the library database. Kept for legacy asset tests;
/// new imports store a URI to the user's selected file instead.
#[cfg(test)]
pub fn store_overlay_asset(
    connection: &rusqlite::Connection,
    prepared: &PreparedOverlay,
) -> Result<PathBuf> {
    let directory = overlays_dir();
    std::fs::create_dir_all(&directory)
        .with_context(|| format!("could not create overlay directory {}", directory.display()))?;
    let path = directory.join(format!("{}.{}", prepared.hash, prepared.format));
    if !path.exists() {
        // Write to a temporary name then rename, so a render thread can never
        // observe a partially written asset.
        let temporary = directory.join(format!(".{}.tmp", prepared.hash));
        std::fs::write(&temporary, &prepared.bytes)
            .with_context(|| format!("could not write overlay asset {}", temporary.display()))?;
        std::fs::rename(&temporary, &path)
            .with_context(|| format!("could not store overlay asset {}", path.display()))?;
    }
    crate::db::upsert_overlay_asset(
        connection,
        &prepared.hash,
        prepared.width as i64,
        prepared.height as i64,
        &prepared.format,
        &prepared.original_name,
    )?;
    Ok(path)
}

/// The directories that may hold copies by content hash: the managed one, then
/// the legacy one inside the thumbnail cache.
pub(crate) fn copy_directories() -> Vec<PathBuf> {
    let mut directories = vec![overlays_dir()];
    if std::env::var_os(OVERLAY_DIR_ENV_VAR).is_none() {
        if let Ok(thumbnails) = crate::thumbnail::cache_dir() {
            directories.push(thumbnails.join("overlay"));
        }
    }
    directories
}

/// Locate a stored asset file by content hash, trying known extensions. A
/// legacy `file:` reference resolves to that file.
pub fn asset_file_path(hash: &str) -> Option<PathBuf> {
    if hash.is_empty() {
        return None;
    }
    if let Some(path) = source_file_path(hash) {
        return path.is_file().then_some(path);
    }
    for directory in copy_directories() {
        for extension in ["png", "jpg", "jpeg"] {
            let candidate = directory.join(format!("{hash}.{extension}"));
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }
    None
}

pub(crate) fn source_file_path(asset: &str) -> Option<PathBuf> {
    asset
        .starts_with("file:")
        .then(|| gio::File::for_uri(asset).path())
        .flatten()
}

/// Display name of the overlay's original file, including when it has gone
/// missing. Hash-only legacy references use their database metadata.
pub fn source_file_name(overlay: &OverlaySpec) -> Option<String> {
    source_file_path(overlay.source.as_deref().unwrap_or(&overlay.asset))?
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
}

/// The file an overlay is drawn from right now: its original while that is a
/// readable file, else its copy.
pub fn overlay_file(overlay: &OverlaySpec) -> Option<PathBuf> {
    overlay
        .source
        .as_deref()
        .and_then(source_file_path)
        .filter(|path| readable_file(path))
        .or_else(|| asset_file_path(&overlay.asset))
}

pub(crate) fn readable_file(path: &Path) -> bool {
    path.is_file() && std::fs::File::open(path).is_ok()
}

/// Whether the overlay has a readable file (original or copy). Bypasses the
/// decoded-image cache so UI status sees a file removed while PIC runs.
pub fn overlay_readable(overlay: &OverlaySpec) -> bool {
    overlay_file(overlay).is_some_and(|path| std::fs::File::open(path).is_ok())
}

/// Decode (or fetch from the process-wide cache) an overlay's image.
/// Returns `None` for missing or corrupted files; callers skip the overlay
/// instead of failing the whole render.
pub fn load_overlay(overlay: &OverlaySpec) -> Option<Arc<RgbaImage>> {
    load_overlay_keyed(overlay).map(|(_, image)| image)
}

/// [`load_overlay`] plus the cache key of the file it was decoded from. The key
/// changes when the file is replaced or edited, so caches of derived pixels
/// (scaled copies, GPU layers) never serve an old version.
pub fn load_overlay_keyed(overlay: &OverlaySpec) -> Option<(String, Arc<RgbaImage>)> {
    if overlay.asset.is_empty() && overlay.source.is_none() {
        return None;
    }
    let path = overlay_file(overlay)?;
    let metadata = std::fs::metadata(&path).ok()?;
    let modified = metadata
        .modified()
        .ok()
        .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
        .map_or(0, |since| since.as_nanos());
    let key = format!("{}\u{0}{}\u{0}{}", path.display(), metadata.len(), modified);
    {
        let mut cache = asset_cache().lock().ok()?;
        if let Some(position) = cache.iter().position(|(entry, _)| entry == &key) {
            let entry = cache.remove(position);
            cache.push(entry);
            return cache.last().map(|(_, image)| (key, image.clone()));
        }
    }
    let decoded = image::ImageReader::open(&path)
        .ok()?
        .with_guessed_format()
        .ok()?
        .decode()
        .ok()?
        .to_rgba8();
    let image = Arc::new(decoded);
    if let Ok(mut cache) = asset_cache().lock() {
        // An older version of the same file can never be asked for again.
        let prefix = format!("{}\u{0}", path.display());
        cache.retain(|(entry, _)| !entry.starts_with(&prefix));
        cache.push((key.clone(), image.clone()));
        trim_cache(&mut cache, ASSET_CACHE_CAPACITY, CACHE_BYTES);
    }
    Some((key, image))
}

/// Drop every cached overlay decode. Test helper.
#[cfg(test)]
pub fn clear_asset_cache() {
    if let Ok(mut cache) = asset_cache().lock() {
        cache.clear();
    }
}

/// Composite every visible overlay of `recipe` onto `image`.
///
/// This runs strictly after crop, rotation and tone, so overlays stay upright
/// and keep their own colours no matter how the photograph was edited. Missing
/// or corrupted assets are skipped without failing the render.
pub fn composite_overlays<T: RenderChannel>(
    mut image: Channels<T>,
    recipe: &EditRecipe,
) -> Channels<T>
where
    image::Rgba<T>: image::Pixel<Subpixel = T>,
{
    if (recipe.overlays.is_empty() && recipe.text_layers.is_empty() && recipe.drawings.is_empty())
        || image.width() == 0
        || image.height() == 0
    {
        return image;
    }
    let started = Instant::now();
    let photo_width = image.width() as f32;
    let photo_height = image.height() as f32;
    for overlay in &recipe.overlays {
        if !overlay.visible || overlay.opacity <= 0.001 {
            continue;
        }
        let Some((key, asset)) = load_overlay_keyed(overlay) else {
            continue;
        };
        let aspect = asset.width() as f32 / asset.height().max(1) as f32;
        let rect = overlay.rect(photo_width, photo_height, aspect);
        blend_overlay(&mut image, &asset, rect, overlay.opacity, Some(&key));
    }
    for layer in &recipe.text_layers {
        if !layer.visible || layer.opacity <= 0.001 {
            continue;
        }
        let Some(raster) = super::text_render::render_text_rgba(
            layer,
            f64::from(photo_width),
            f64::from(photo_height),
        ) else {
            continue;
        };
        let rect = layer.rect_with_size(
            raster.width() as f32 / photo_width,
            raster.height() as f32 / photo_height,
        );
        blend_overlay(&mut image, &raster, rect, layer.opacity, None);
    }
    composite_drawings(&mut image, &recipe.drawings);
    if overlay_trace() {
        eprintln!(
            "PIC_OVERLAY composite overlays={} text={} size={}x{} elapsed_us={}",
            recipe.overlays.len(),
            recipe.text_layers.len(),
            image.width(),
            image.height(),
            started.elapsed().as_micros()
        );
    }
    image
}

/// Trace a straight-sided shape spanned by the drag corners `a` and `b`,
/// rounding each corner by `item.corner` of the shape's shorter side (each
/// corner at most half its adjacent edge, so curves never overlap).
pub(crate) fn shape_path(
    cr: &gtk4::cairo::Context,
    item: &super::model::DrawAnnotation,
    a: (f64, f64),
    b: (f64, f64),
) {
    let vertices = item.kind.polygon(a, b).unwrap_or_default();
    let count = vertices.len();
    if count < 3 {
        return;
    }
    let radius = item.corner.clamp(0.0, 0.5) as f64 * (b.0 - a.0).abs().min((b.1 - a.1).abs());
    let toward = |from: (f64, f64), to: (f64, f64)| {
        let (dx, dy) = (to.0 - from.0, to.1 - from.1);
        let length = dx.hypot(dy);
        if length <= f64::EPSILON {
            return from;
        }
        let step = radius.min(length / 2.) / length;
        (from.0 + dx * step, from.1 + dy * step)
    };
    // Quadratic corner with the vertex as control point, written as a cubic.
    let third = 2. / 3.;
    for i in 0..count {
        let vertex = vertices[i];
        let before = toward(vertex, vertices[(i + count - 1) % count]);
        let after = toward(vertex, vertices[(i + 1) % count]);
        if i == 0 {
            cr.move_to(before.0, before.1);
        } else {
            cr.line_to(before.0, before.1);
        }
        cr.curve_to(
            before.0 + (vertex.0 - before.0) * third,
            before.1 + (vertex.1 - before.1) * third,
            after.0 + (vertex.0 - after.0) * third,
            after.1 + (vertex.1 - after.1) * third,
            after.0,
            after.1,
        );
    }
    cr.close_path();
}

/// Fill or outline the current closed path. Shared by the renderer and the
/// editor's live Draw layer so both paint a shape the same way.
pub(crate) fn finish_shape(cr: &gtk4::cairo::Context, filled: bool) {
    let _ = if filled { cr.fill() } else { cr.stroke() };
}

/// Rasterize vector annotations with Cairo's antialiased paths at the final
/// output resolution, then source-over blend them into the rendered photo.
fn composite_drawings<T: RenderChannel>(
    image: &mut Channels<T>,
    drawings: &[super::model::DrawAnnotation],
) where
    image::Rgba<T>: image::Pixel<Subpixel = T>,
{
    use super::model::DrawKind;
    use gtk4::cairo::{Context, Format, ImageSurface, LineCap, LineJoin};
    if drawings.is_empty() || image.width() == 0 || image.height() == 0 {
        return;
    }
    let (width, height) = (image.width() as i32, image.height() as i32);
    let Ok(mut surface) = ImageSurface::create(Format::ARgb32, width, height) else {
        return;
    };
    let Ok(cr) = Context::new(&surface) else {
        return;
    };
    cr.set_antialias(gtk4::cairo::Antialias::Best);
    cr.set_line_cap(LineCap::Round);
    cr.set_line_join(LineJoin::Round);
    let short = width.min(height).max(1) as f64;
    for item in drawings {
        if item.points.len() < 2 {
            continue;
        }
        let r = ((item.color >> 24) & 255) as f64 / 255.;
        let g = ((item.color >> 16) & 255) as f64 / 255.;
        let b = ((item.color >> 8) & 255) as f64 / 255.;
        let a = (item.color & 255) as f64 / 255. * item.opacity.clamp(0., 1.) as f64;
        cr.set_source_rgba(r, g, b, a);
        cr.set_line_width((item.width as f64 * short).max(1.));
        let (x0, y0) = item.points[0];
        let (x1, y1) = *item.points.last().unwrap();
        match item.kind {
            DrawKind::Pen | DrawKind::Highlighter => {
                smooth_annotation_path(&cr, &item.points, width as f64, height as f64);
                let _ = cr.stroke();
            }
            DrawKind::Line | DrawKind::Arrow => {
                let ax = x0 as f64 * width as f64;
                let ay = y0 as f64 * height as f64;
                let bx = x1 as f64 * width as f64;
                let by = y1 as f64 * height as f64;
                cr.move_to(ax, ay);
                cr.line_to(bx, by);
                let _ = cr.stroke();
                if item.kind == DrawKind::Arrow {
                    let angle = (by - ay).atan2(bx - ax);
                    let length = (item.width as f64 * short * 4.).max(8.);
                    for (x, y, angle) in [(bx, by, angle), (ax, ay, angle + std::f64::consts::PI)] {
                        if (x == bx && item.arrow_end) || (x == ax && item.arrow_start) {
                            cr.move_to(x, y);
                            cr.line_to(
                                x - length * (angle - 0.55).cos(),
                                y - length * (angle - 0.55).sin(),
                            );
                            cr.move_to(x, y);
                            cr.line_to(
                                x - length * (angle + 0.55).cos(),
                                y - length * (angle + 0.55).sin(),
                            );
                        }
                    }
                    let _ = cr.stroke();
                }
            }
            DrawKind::Rectangle | DrawKind::Triangle | DrawKind::Hexagon => {
                let (w, h) = (width as f64, height as f64);
                let a = (x0 as f64 * w, y0 as f64 * h);
                let b = (x1 as f64 * w, y1 as f64 * h);
                shape_path(&cr, item, a, b);
                finish_shape(&cr, item.filled);
            }
            DrawKind::Ellipse => {
                let ax = x0 as f64 * width as f64;
                let ay = y0 as f64 * height as f64;
                let bx = x1 as f64 * width as f64;
                let by = y1 as f64 * height as f64;
                cr.save().ok();
                cr.translate((ax + bx) / 2., (ay + by) / 2.);
                cr.scale((bx - ax).abs().max(1.) / 2., (by - ay).abs().max(1.) / 2.);
                cr.arc(0., 0., 1., 0., std::f64::consts::TAU);
                cr.restore().ok();
                finish_shape(&cr, item.filled);
            }
        }
    }
    drop(cr);
    surface.flush();
    let Ok(data) = surface.data() else {
        return;
    };
    // Cairo ARgb32 is premultiplied BGRA on little-endian targets (GTK's
    // supported desktop platforms); use native-format guard for portability.
    #[cfg(target_endian = "little")]
    for (dst, src) in image.as_mut().chunks_exact_mut(4).zip(data.chunks_exact(4)) {
        let sa = src[3] as f32 / 255.;
        let da = dst[3].to_byte_scale() / 255.;
        let out_a = sa + da * (1. - sa);
        if out_a <= 0. {
            continue;
        }
        for (channel, s) in [(0, src[2]), (1, src[1]), (2, src[0])] {
            dst[channel] = T::from_byte_scale(
                (s as f32 + dst[channel].to_byte_scale() * da * (1. - sa)) / out_a,
            );
        }
        dst[3] = T::from_byte_scale(out_a * 255.);
    }
    #[cfg(target_endian = "big")]
    for (dst, src) in image.as_mut().chunks_exact_mut(4).zip(data.chunks_exact(4)) {
        let sa = src[0] as f32 / 255.;
        let da = dst[3] as f32 / 255.;
        let out_a = sa + da * (1. - sa);
        if out_a <= 0. {
            continue;
        }
        for (channel, s) in [(0, src[1]), (1, src[2]), (2, src[3])] {
            dst[channel] = ((s as f32 + dst[channel] as f32 * da * (1. - sa)) / out_a)
                .round()
                .clamp(0., 255.) as u8;
        }
        dst[3] = (out_a * 255.).round().clamp(0., 255.) as u8;
    }
}

fn smooth_annotation_path(
    cr: &gtk4::cairo::Context,
    points: &[(f32, f32)],
    width: f64,
    height: f64,
) {
    if points.len() < 2 {
        return;
    }
    cr.move_to(points[0].0 as f64 * width, points[0].1 as f64 * height);
    for i in 1..points.len() - 1 {
        let (x, y) = points[i];
        let (nx, ny) = points[i + 1];
        cr.curve_to(
            x as f64 * width,
            y as f64 * height,
            x as f64 * width,
            y as f64 * height,
            (x + nx) as f64 * width / 2.,
            (y + ny) as f64 * height / 2.,
        );
    }
    let (x, y) = points[points.len() - 1];
    cr.line_to(x as f64 * width, y as f64 * height);
}

/// Source-over blend of `overlay` into `base` inside the normalized `rect`,
/// honouring the overlay's own alpha channel and the requested opacity.
fn blend_overlay<T: RenderChannel>(
    base: &mut Channels<T>,
    overlay: &RgbaImage,
    rect: super::model::NormRect,
    opacity: f32,
    cache_key: Option<&str>,
) where
    image::Rgba<T>: image::Pixel<Subpixel = T>,
{
    let started = Instant::now();
    let base_width = base.width();
    let base_height = base.height();
    if base_width == 0 || base_height == 0 || rect.width <= 0.0 || rect.height <= 0.0 {
        return;
    }
    let opacity = opacity.clamp(0.0, 1.0);
    if opacity <= 0.0 {
        return;
    }

    // Full (possibly overflowing) destination rectangle in base pixels.
    let full_x = rect.left * base_width as f32;
    let full_y = rect.top * base_height as f32;
    let full_w = rect.width * base_width as f32;
    let full_h = rect.height * base_height as f32;
    if full_w < 0.5 || full_h < 0.5 {
        return;
    }

    // Clip to the photo; parts of the overlay outside the photo are dropped.
    let x0 = full_x.floor().max(0.0) as u32;
    let y0 = full_y.floor().max(0.0) as u32;
    let x1 = (full_x + full_w).ceil().min(base_width as f32) as u32;
    let y1 = (full_y + full_h).ceil().min(base_height as f32) as u32;
    if x1 <= x0 || y1 <= y0 {
        return;
    }

    // High-quality resize of the asset to the on-photo size once, then blend.
    let scaled_width = full_w.round().max(1.0) as u32;
    let scaled_height = full_h.round().max(1.0) as u32;
    let scaled: Arc<RgbaImage> = match cache_key {
        Some(key) => resize_cached(key, overlay, scaled_width, scaled_height),
        None => Arc::new(
            if overlay.width() == scaled_width && overlay.height() == scaled_height {
                overlay.clone()
            } else {
                image::imageops::resize(
                    overlay,
                    scaled_width,
                    scaled_height,
                    image::imageops::FilterType::Lanczos3,
                )
            },
        ),
    };

    let scale_u = scaled.width() as f32 / full_w;
    let scale_v = scaled.height() as f32 / full_h;
    let row_bytes = base_width as usize * 4;

    base.as_mut()
        .par_chunks_mut(row_bytes)
        .enumerate()
        .for_each(|(row_y, row)| {
            let y = row_y as u32;
            if y < y0 || y >= y1 {
                return;
            }
            for x in x0..x1 {
                let u = ((x as f32 + 0.5 - full_x) * scale_u - 0.5)
                    .floor()
                    .clamp(0.0, scaled.width() as f32 - 1.0) as u32;
                let v = ((y as f32 + 0.5 - full_y) * scale_v - 0.5)
                    .floor()
                    .clamp(0.0, scaled.height() as f32 - 1.0) as u32;
                let source = scaled.get_pixel(u, v).0;
                let alpha = (source[3] as f32 / 255.0) * opacity;
                if alpha <= 0.0 {
                    continue;
                }
                let inverse = 1.0 - alpha;
                let offset = x as usize * 4;
                let dest = &mut row[offset..offset + 4];
                for channel in 0..3 {
                    dest[channel] = T::from_byte_scale(
                        source[channel] as f32 * alpha + dest[channel].to_byte_scale() * inverse,
                    );
                }
                dest[3] = T::from_byte_scale(255.0 * alpha + dest[3].to_byte_scale() * inverse);
            }
        });
    if overlay_trace() {
        eprintln!(
            "PIC_OVERLAY blend dest={}x{} elapsed_us={}",
            x1 - x0,
            y1 - y0,
            started.elapsed().as_micros()
        );
    }
}

#[cfg(test)]
mod tests {
    use super::super::model::{OverlayAnchor, OverlaySpec, TextLayerSpec};
    use super::*;
    use image::Rgba;
    use std::sync::atomic::{AtomicUsize, Ordering};

    /// Serializes every test that touches the managed overlay directory or the
    /// process-wide asset cache, since both are process-global state.
    static FS_LOCK: Mutex<()> = Mutex::new(());

    fn unique_overlay_dir(tag: &str) -> PathBuf {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let directory = std::env::temp_dir().join(format!(
            "pic-overlays-{}-{}-{}-{}",
            tag,
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed),
            // Distinguish parallel test binaries sharing the same pid.
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&directory).unwrap();
        directory
    }

    fn png_bytes(width: u32, height: u32, pixel: [u8; 4]) -> Vec<u8> {
        let image = RgbaImage::from_pixel(width, height, Rgba(pixel));
        let mut bytes = Vec::new();
        let encoder = image::codecs::png::PngEncoder::new(&mut bytes);
        use image::ImageEncoder;
        encoder
            .write_image(
                image.as_raw(),
                width,
                height,
                image::ExtendedColorType::Rgba8,
            )
            .unwrap();
        bytes
    }

    #[test]
    fn the_caches_are_limited_in_bytes_and_keep_the_newest() {
        let image = |side| Arc::new(RgbaImage::new(side, side));
        let keys = |cache: &Vec<(u32, Arc<RgbaImage>)>| -> Vec<u32> {
            cache.iter().map(|(key, _)| *key).collect()
        };
        // 10 x 10 is 400 bytes.
        let mut cache: Vec<_> = (0..4).map(|key| (key, image(10))).collect();
        trim_cache(&mut cache, 8, 1_000);
        assert_eq!(keys(&cache), [2, 3]);
        trim_cache(&mut cache, 1, 1_000);
        assert_eq!(keys(&cache), [3]);
        cache.push((4, image(100)));
        trim_cache(&mut cache, 8, 1_000);
        assert_eq!(keys(&cache), [4], "larger than the limit, but in use");
    }

    #[test]
    fn prepare_accepts_png_and_rejects_other_formats() {
        let prepared = prepare_overlay_bytes(&png_bytes(4, 4, [10, 20, 30, 255]), "logo.png")
            .expect("png accepted");
        assert_eq!(prepared.format, "png");
        assert_eq!(prepared.width, 4);
        assert_eq!(prepared.height, 4);
        assert_eq!(prepared.hash.len(), 64);

        let mut unsupported_image = Vec::new();
        image::codecs::bmp::BmpEncoder::new(&mut unsupported_image)
            .encode(&[10, 20, 30], 1, 1, image::ExtendedColorType::Rgb8)
            .unwrap();
        let error = prepare_overlay_bytes(&unsupported_image, "logo.bmp").unwrap_err();
        assert!(error.to_string().contains("PNG and JPG"));
    }

    #[test]
    fn identical_content_shares_one_asset_record_and_file() {
        let _guard = FS_LOCK.lock().unwrap();
        let directory = unique_overlay_dir("dedup");
        unsafe { std::env::set_var(OVERLAY_DIR_ENV_VAR, &directory) };
        clear_asset_cache();

        let connection = rusqlite::Connection::open_in_memory().unwrap();
        connection.execute_batch(crate::db::SCHEMA).unwrap();
        let bytes = png_bytes(8, 6, [200, 0, 0, 255]);

        let first = prepare_overlay_bytes(&bytes, "first.png").unwrap();
        let second = prepare_overlay_bytes(&bytes, "elsewhere/first.png").unwrap();
        assert_eq!(first.hash, second.hash);

        let path_a = store_overlay_asset(&connection, &first).unwrap();
        let path_b = store_overlay_asset(&connection, &second).unwrap();
        assert_eq!(path_a, path_b);
        assert!(path_a.is_file());
        let records = crate::db::overlay_assets(&connection).unwrap();
        assert_eq!(records.len(), 1);
        assert_eq!(records[0].hash, first.hash);
        // Re-importing identical content refreshes the recorded filename but
        // never creates a second row.
        assert_eq!(records[0].original_name, "elsewhere/first.png");
        assert_eq!(records[0].width, 8);

        unsafe { std::env::remove_var(OVERLAY_DIR_ENV_VAR) };
        let _ = std::fs::remove_dir_all(directory);
    }

    #[test]
    fn stored_asset_round_trips_through_the_decode_cache() {
        let _guard = FS_LOCK.lock().unwrap();
        let directory = unique_overlay_dir("roundtrip");
        unsafe { std::env::set_var(OVERLAY_DIR_ENV_VAR, &directory) };
        clear_asset_cache();

        let connection = rusqlite::Connection::open_in_memory().unwrap();
        connection.execute_batch(crate::db::SCHEMA).unwrap();
        let prepared = prepare_overlay_bytes(&png_bytes(5, 3, [0, 255, 0, 128]), "g.png").unwrap();
        store_overlay_asset(&connection, &prepared).unwrap();

        let overlay = OverlaySpec::new_centered(&prepared.hash);
        let loaded = load_overlay(&overlay).expect("asset loads");
        assert_eq!((loaded.width(), loaded.height()), (5, 3));
        // Second call is served from cache and returns the same allocation.
        let cached = load_overlay(&overlay).unwrap();
        assert!(Arc::ptr_eq(&loaded, &cached));

        unsafe { std::env::remove_var(OVERLAY_DIR_ENV_VAR) };
        let _ = std::fs::remove_dir_all(directory);
        clear_asset_cache();
    }

    #[test]
    fn missing_asset_is_skipped_and_the_photo_is_untouched() {
        let _guard = FS_LOCK.lock().unwrap();
        let directory = unique_overlay_dir("missing");
        unsafe { std::env::set_var(OVERLAY_DIR_ENV_VAR, &directory) };
        clear_asset_cache();

        let base = RgbaImage::from_pixel(16, 16, Rgba([30, 60, 90, 255]));
        let mut recipe = EditRecipe::default();
        recipe.overlays.push(OverlaySpec::new_centered(
            "0000000000000000000000000000000000000000000000000000000000000000",
        ));

        let output = composite_overlays(base.clone(), &recipe);

        assert_eq!(output.as_raw(), base.as_raw());

        unsafe { std::env::remove_var(OVERLAY_DIR_ENV_VAR) };
        let _ = std::fs::remove_dir_all(directory);
    }

    #[test]
    fn corrupted_asset_file_is_skipped() {
        let _guard = FS_LOCK.lock().unwrap();
        let directory = unique_overlay_dir("corrupt");
        unsafe { std::env::set_var(OVERLAY_DIR_ENV_VAR, &directory) };
        clear_asset_cache();

        let hash = "1111111111111111111111111111111111111111111111111111111111111111";
        std::fs::write(directory.join(format!("{hash}.png")), b"garbage").unwrap();

        let base = RgbaImage::from_pixel(8, 8, Rgba([1, 2, 3, 255]));
        let mut recipe = EditRecipe::default();
        recipe.overlays.push(OverlaySpec::new_centered(hash));

        let output = composite_overlays(base.clone(), &recipe);

        assert_eq!(output.as_raw(), base.as_raw());

        unsafe { std::env::remove_var(OVERLAY_DIR_ENV_VAR) };
        let _ = std::fs::remove_dir_all(directory);
        clear_asset_cache();
    }

    #[test]
    fn transparent_png_blends_with_source_over_alpha() {
        let _guard = FS_LOCK.lock().unwrap();
        let directory = unique_overlay_dir("alpha");
        unsafe { std::env::set_var(OVERLAY_DIR_ENV_VAR, &directory) };
        clear_asset_cache();

        let connection = rusqlite::Connection::open_in_memory().unwrap();
        connection.execute_batch(crate::db::SCHEMA).unwrap();
        // Fully opaque red 4x4 asset.
        let prepared = prepare_overlay_bytes(&png_bytes(4, 4, [255, 0, 0, 255]), "r.png").unwrap();
        store_overlay_asset(&connection, &prepared).unwrap();

        let mut recipe = EditRecipe::default();
        let mut overlay = OverlaySpec::new_centered(&prepared.hash);
        overlay.anchor = OverlayAnchor::TopLeft;
        overlay.x = 0.0;
        overlay.y = 0.0;
        overlay.width = 0.5;
        overlay.opacity = 0.5;
        recipe.overlays.push(overlay);

        let base = RgbaImage::from_pixel(8, 8, Rgba([0, 0, 255, 255]));
        let output = composite_overlays(base.clone(), &recipe);

        // 50% red over opaque blue.
        let inside = output.get_pixel(1, 1).0;
        assert!((inside[0] as i16 - 128).abs() <= 1, "red {}", inside[0]);
        assert!(inside[1] <= 1);
        assert!((inside[2] as i16 - 128).abs() <= 1, "blue {}", inside[2]);
        assert_eq!(inside[3], 255);
        // The uncovered half of the photo is untouched.
        assert_eq!(output.get_pixel(7, 7).0, [0, 0, 255, 255]);

        unsafe { std::env::remove_var(OVERLAY_DIR_ENV_VAR) };
        let _ = std::fs::remove_dir_all(directory);
        clear_asset_cache();
    }

    #[test]
    fn semi_transitive_asset_alpha_and_opacity_multiply() {
        let _guard = FS_LOCK.lock().unwrap();
        let directory = unique_overlay_dir("mulalpha");
        unsafe { std::env::set_var(OVERLAY_DIR_ENV_VAR, &directory) };
        clear_asset_cache();

        let connection = rusqlite::Connection::open_in_memory().unwrap();
        connection.execute_batch(crate::db::SCHEMA).unwrap();
        // Asset alpha 128 (~0.502).
        let prepared =
            prepare_overlay_bytes(&png_bytes(4, 4, [255, 255, 255, 128]), "w.png").unwrap();
        store_overlay_asset(&connection, &prepared).unwrap();

        let mut recipe = EditRecipe::default();
        let mut overlay = OverlaySpec::new_centered(&prepared.hash);
        overlay.anchor = OverlayAnchor::TopLeft;
        overlay.x = 0.0;
        overlay.y = 0.0;
        overlay.width = 1.0;
        overlay.opacity = 0.5;
        recipe.overlays.push(overlay);

        let base = RgbaImage::from_pixel(4, 4, Rgba([0, 0, 0, 255]));
        let output = composite_overlays(base, &recipe);
        let pixel = output.get_pixel(0, 0).0;
        // Effective alpha = 0.502 * 0.5 ≈ 0.251 → white blend ≈ 64.
        assert!(
            (pixel[0] as i16 - 64).abs() <= 2,
            "blended red {}",
            pixel[0]
        );
        assert_eq!(pixel[3], 255);

        unsafe { std::env::remove_var(OVERLAY_DIR_ENV_VAR) };
        let _ = std::fs::remove_dir_all(directory);
        clear_asset_cache();
    }

    #[test]
    fn hidden_and_zero_opacity_overlays_do_not_composite() {
        let _guard = FS_LOCK.lock().unwrap();
        let directory = unique_overlay_dir("invisible");
        unsafe { std::env::set_var(OVERLAY_DIR_ENV_VAR, &directory) };
        clear_asset_cache();

        let connection = rusqlite::Connection::open_in_memory().unwrap();
        connection.execute_batch(crate::db::SCHEMA).unwrap();
        let prepared = prepare_overlay_bytes(&png_bytes(4, 4, [255, 0, 0, 255]), "r.png").unwrap();
        store_overlay_asset(&connection, &prepared).unwrap();

        let base = RgbaImage::from_pixel(8, 8, Rgba([0, 255, 0, 255]));

        let mut hidden = EditRecipe::default();
        let mut overlay = OverlaySpec::new_centered(&prepared.hash);
        overlay.visible = false;
        hidden.overlays.push(overlay);
        assert_eq!(
            composite_overlays(base.clone(), &hidden).as_raw(),
            base.as_raw()
        );

        let mut transparent = EditRecipe::default();
        let mut overlay = OverlaySpec::new_centered(&prepared.hash);
        overlay.opacity = 0.0;
        transparent.overlays.push(overlay);
        assert_eq!(
            composite_overlays(base.clone(), &transparent).as_raw(),
            base.as_raw()
        );

        unsafe { std::env::remove_var(OVERLAY_DIR_ENV_VAR) };
        let _ = std::fs::remove_dir_all(directory);
        clear_asset_cache();
    }

    #[test]
    fn overlay_lands_in_the_expected_region_of_the_final_photo() {
        let _guard = FS_LOCK.lock().unwrap();
        let directory = unique_overlay_dir("placement");
        unsafe { std::env::set_var(OVERLAY_DIR_ENV_VAR, &directory) };
        clear_asset_cache();

        let connection = rusqlite::Connection::open_in_memory().unwrap();
        connection.execute_batch(crate::db::SCHEMA).unwrap();
        let prepared = prepare_overlay_bytes(&png_bytes(4, 4, [255, 0, 0, 255]), "r.png").unwrap();
        store_overlay_asset(&connection, &prepared).unwrap();

        let mut recipe = EditRecipe::default();
        let mut overlay = OverlaySpec::new_centered(&prepared.hash);
        overlay.anchor = OverlayAnchor::BottomRight;
        overlay.x = 1.0;
        overlay.y = 1.0;
        overlay.width = 0.25;
        recipe.overlays.push(overlay);

        // A landscape photo: the overlay hugs the bottom-right corner.
        let output = composite_overlays(
            RgbaImage::from_pixel(40, 20, Rgba([0, 0, 255, 255])),
            &recipe,
        );
        assert_eq!(output.get_pixel(39, 19).0[0], 255, "corner is covered");
        assert_eq!(output.get_pixel(39, 19).0[2], 0);
        assert_eq!(output.get_pixel(0, 0).0, [0, 0, 255, 255]);

        // A portrait photo keeps relative corner placement and pixel aspect.
        let portrait = composite_overlays(
            RgbaImage::from_pixel(20, 40, Rgba([0, 0, 255, 255])),
            &recipe,
        );
        assert_eq!(portrait.get_pixel(19, 39).0[0], 255, "corner is covered");
        assert_eq!(portrait.get_pixel(0, 0).0, [0, 0, 255, 255]);

        unsafe { std::env::remove_var(OVERLAY_DIR_ENV_VAR) };
        let _ = std::fs::remove_dir_all(directory);
        clear_asset_cache();
    }

    #[test]
    fn text_layers_composite_without_any_overlay_assets() {
        let base = RgbaImage::from_pixel(64, 48, Rgba([0, 0, 0, 255]));
        let mut recipe = EditRecipe::default();
        let mut layer = TextLayerSpec::new_default();
        layer.text = "Hi".to_string();
        layer.size = 0.4;
        layer.set_color_rgba(1.0, 1.0, 1.0, 1.0);
        layer.anchor = OverlayAnchor::Center;
        layer.x = 0.5;
        layer.y = 0.5;
        recipe.text_layers.push(layer.clone());

        let output = composite_overlays(base.clone(), &recipe);
        let changed = output
            .pixels()
            .zip(base.pixels())
            .filter(|(a, b)| a != b)
            .count();
        assert!(changed > 0, "white glyphs must alter black pixels");
        let lit = output
            .pixels()
            .any(|pixel| pixel.0[0] > 200 && pixel.0[1] > 200 && pixel.0[2] > 200);
        assert!(lit, "glyph core is near-white");
        assert_eq!(output.get_pixel(0, 0).0, [0, 0, 0, 255], "corner untouched");

        let mut hidden = EditRecipe::default();
        let mut hidden_layer = layer.clone();
        hidden_layer.visible = false;
        hidden.text_layers.push(hidden_layer);
        assert_eq!(
            composite_overlays(base.clone(), &hidden).as_raw(),
            base.as_raw()
        );

        let mut transparent = EditRecipe::default();
        let mut faded = layer;
        faded.opacity = 0.0;
        transparent.text_layers.push(faded);
        assert_eq!(
            composite_overlays(base.clone(), &transparent).as_raw(),
            base.as_raw()
        );
    }

    #[test]
    fn text_paints_above_image_overlays() {
        let _guard = FS_LOCK.lock().unwrap();
        let directory = unique_overlay_dir("text-above");
        unsafe { std::env::set_var(OVERLAY_DIR_ENV_VAR, &directory) };
        clear_asset_cache();

        let connection = rusqlite::Connection::open_in_memory().unwrap();
        connection.execute_batch(crate::db::SCHEMA).unwrap();
        let prepared =
            prepare_overlay_bytes(&png_bytes(8, 8, [255, 0, 0, 255]), "red.png").unwrap();
        store_overlay_asset(&connection, &prepared).unwrap();

        let mut recipe = EditRecipe::default();
        let mut overlay = OverlaySpec::new_centered(&prepared.hash);
        overlay.anchor = OverlayAnchor::Center;
        overlay.x = 0.5;
        overlay.y = 0.5;
        overlay.width = 1.0;
        recipe.overlays.push(overlay);
        let mut layer = TextLayerSpec::new_default();
        layer.text = "W".to_string();
        layer.size = 0.5;
        layer.set_color_rgba(1.0, 1.0, 1.0, 1.0);
        recipe.text_layers.push(layer);

        let output = composite_overlays(
            RgbaImage::from_pixel(48, 48, Rgba([0, 0, 255, 255])),
            &recipe,
        );
        assert_eq!(output.get_pixel(0, 0).0[1], 0, "red covers the photo");
        assert_eq!(output.get_pixel(0, 0).0[0], 255);
        let whitish = output
            .pixels()
            .any(|pixel| pixel.0[0] > 220 && pixel.0[1] > 220 && pixel.0[2] > 220);
        assert!(whitish, "text sits on top of the red overlay");

        unsafe { std::env::remove_var(OVERLAY_DIR_ENV_VAR) };
        let _ = std::fs::remove_dir_all(directory);
        clear_asset_cache();
    }
}
