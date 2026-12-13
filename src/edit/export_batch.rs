use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use crate::operation_outcome::FileOutcome;
use anyhow::{Context, Result};
use image::RgbaImage;

use super::model::EditRecipe;

pub const EDIT_SUFFIX: &str = "_edit";
pub const DEFAULT_BATCH_EXPORT_WORKERS: usize = 6;
const DEFAULT_EXPORT_QUALITY: u8 = 92;

/// Output format chosen in the export dialog (shared by gallery and editor).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ExportFormat {
    Jpeg,
    Png,
    Webp,
}

impl ExportFormat {
    pub const ALL: [ExportFormat; 3] = [ExportFormat::Jpeg, ExportFormat::Png, ExportFormat::Webp];

    pub fn extension(self) -> &'static str {
        match self {
            ExportFormat::Jpeg => "jpg",
            ExportFormat::Png => "png",
            ExportFormat::Webp => "webp",
        }
    }

    pub fn dialog_label(self) -> &'static str {
        match self {
            ExportFormat::Jpeg => "JPEG",
            ExportFormat::Png => "PNG",
            ExportFormat::Webp => "WebP",
        }
    }

    pub fn from_dialog_index(index: u32) -> Self {
        match index {
            1 => ExportFormat::Png,
            2 => ExportFormat::Webp,
            _ => ExportFormat::Jpeg,
        }
    }

    pub fn dialog_labels() -> Vec<&'static str> {
        Self::ALL
            .iter()
            .map(|format| format.dialog_label())
            .collect()
    }
}

pub fn recipe_is_edited(recipe: &str, path: &str) -> bool {
    let is_raw = crate::image_format::uses(
        std::path::Path::new(path),
        crate::image_format::DecoderKind::Raw,
    );
    !EditRecipe::decode_for_photo(recipe, is_raw).is_default()
}

/// Force `file_name` to end with `format`'s extension (stem and any
/// `_edit` suffix preserved).
pub fn file_name_for_format(file_name: &str, format: ExportFormat) -> String {
    let path = Path::new(file_name);
    let stem = path
        .file_stem()
        .and_then(|value| value.to_str())
        .unwrap_or("export");
    format!("{stem}.{}", format.extension())
}

/// Build the on-disk file name for an export.
///
/// Edited photos get `_edit` before the extension (extension case preserved).
/// An existing `_edit` stem is never doubled. Unedited photos keep their
/// normal name.
pub fn export_file_name(original_name: &str, edited: bool) -> String {
    let path = Path::new(original_name);
    let extension = path
        .extension()
        .and_then(|value| value.to_str())
        .map(str::to_string);
    let stem = path
        .file_stem()
        .and_then(|value| value.to_str())
        .unwrap_or("export");
    let base = if edited && !stem.to_ascii_lowercase().ends_with(EDIT_SUFFIX) {
        format!("{stem}{EDIT_SUFFIX}")
    } else {
        stem.to_string()
    };
    match extension {
        Some(extension) => format!("{base}.{extension}"),
        None => base,
    }
}

/// Pick a collision-free file name inside one batch (and against the disk).
///
/// `DSC_1001_edit.jpg` → `DSC_1001_edit_2.jpg` → `DSC_1001_edit_3.jpg`.
pub fn unique_file_name<F>(file_name: &str, reserved: &mut HashSet<String>, mut exists: F) -> String
where
    F: FnMut(&str) -> bool,
{
    if !reserved.contains(file_name) && !exists(file_name) {
        reserved.insert(file_name.to_string());
        return file_name.to_string();
    }
    let path = Path::new(file_name);
    let extension = path
        .extension()
        .and_then(|value| value.to_str())
        .map(str::to_string);
    let stem = path
        .file_stem()
        .and_then(|value| value.to_str())
        .unwrap_or("export")
        .to_string();
    // Large imports can legitimately exceed 10,000 photos. Never fall back
    // to an unchecked, extensionless name after suffix 9999: that could
    // collide with an existing export or produce a file of the wrong type.
    let mut counter = 2u64;
    loop {
        let candidate = match &extension {
            Some(extension) => format!("{stem}_{counter}.{extension}"),
            None => format!("{stem}_{counter}"),
        };
        if !reserved.contains(&candidate) && !exists(&candidate) {
            reserved.insert(candidate.clone());
            return candidate;
        }
        counter = counter
            .checked_add(1)
            .expect("all export filename suffixes exhausted");
    }
}

pub fn unique_export_path(
    folder: &Path,
    file_name: &str,
    reserved: &mut HashSet<String>,
) -> PathBuf {
    let candidate = unique_file_name(file_name, reserved, |name| folder.join(name).exists());
    folder.join(candidate)
}

/// Shrink so the long edge is at most `max_edge`, preserving aspect ratio.
/// Never upscales. `max_edge == 0` leaves the image untouched.
pub fn fit_max_edge(image: RgbaImage, max_edge: u32) -> Result<RgbaImage> {
    if max_edge == 0 {
        return Ok(image);
    }
    let (width, height) = (image.width(), image.height());
    let long_edge = width.max(height);
    if long_edge <= max_edge {
        return Ok(image);
    }
    let scale = max_edge as f32 / long_edge as f32;
    let new_width = ((width as f32 * scale).round() as u32).max(1);
    let new_height = ((height as f32 * scale).round() as u32).max(1);
    let source = fast_image_resize::images::Image::from_vec_u8(
        width,
        height,
        image.into_raw(),
        fast_image_resize::PixelType::U8x4,
    )?;
    let mut destination = fast_image_resize::images::Image::new(
        new_width,
        new_height,
        fast_image_resize::PixelType::U8x4,
    );
    let options = fast_image_resize::ResizeOptions::new().resize_alg(
        fast_image_resize::ResizeAlg::Convolution(fast_image_resize::FilterType::Lanczos3),
    );
    fast_image_resize::Resizer::new().resize(&source, &mut destination, &options)?;
    RgbaImage::from_raw(new_width, new_height, destination.into_vec())
        .context("export resizer returned an invalid RGBA buffer")
}

/// [`fit_max_edge`] for float frames (Scene2 RAW develops): the same
/// Lanczos3 through `fast_image_resize` instead of the `image` crate's
/// single-threaded float resize (776 ms for a 24 MP print in a debug build).
/// Size as `DynamicImage::resize` fits it; alpha is resized like a colour
/// channel and values are held to 0..=1, as that resize did.
pub fn fit_max_edge_float(
    image: image::Rgba32FImage,
    max_edge: u32,
) -> Result<image::Rgba32FImage> {
    let (width, height) = image.dimensions();
    if max_edge == 0 || width.max(height) <= max_edge {
        return Ok(image);
    }
    let ratio = f64::min(
        f64::from(max_edge) / f64::from(width),
        f64::from(max_edge) / f64::from(height),
    );
    let new_width = ((f64::from(width) * ratio).round() as u32).max(1);
    let new_height = ((f64::from(height) * ratio).round() as u32).max(1);
    let source = image.as_raw().as_slice();
    // SAFETY: an f32 slice viewed as its bytes (no invalid bit patterns,
    // u8 has alignment 1); `F32x4` reads them back as the same f32 values.
    let source_bytes = unsafe {
        std::slice::from_raw_parts(source.as_ptr().cast::<u8>(), std::mem::size_of_val(source))
    };
    let source = fast_image_resize::images::ImageRef::new(
        width,
        height,
        source_bytes,
        fast_image_resize::PixelType::F32x4,
    )?;
    let mut pixels = vec![0f32; new_width as usize * new_height as usize * 4];
    {
        // SAFETY: as above, for the destination; the f32 buffer keeps the
        // 4-byte alignment `F32x4` needs.
        let bytes = unsafe {
            std::slice::from_raw_parts_mut(
                pixels.as_mut_ptr().cast::<u8>(),
                std::mem::size_of_val(pixels.as_slice()),
            )
        };
        let mut destination = fast_image_resize::images::Image::from_slice_u8(
            new_width,
            new_height,
            bytes,
            fast_image_resize::PixelType::F32x4,
        )?;
        let options = fast_image_resize::ResizeOptions::new()
            .resize_alg(fast_image_resize::ResizeAlg::Convolution(
                fast_image_resize::FilterType::Lanczos3,
            ))
            .use_alpha(false);
        fast_image_resize::Resizer::new().resize(&source, &mut destination, &options)?;
    }
    // The previous resize held every value to 0..=1 (Lanczos overshoot at
    // hard edges included); keep that.
    {
        use rayon::prelude::*;
        pixels.par_iter_mut().for_each(|v| *v = v.clamp(0.0, 1.0));
    }
    image::Rgba32FImage::from_raw(new_width, new_height, pixels)
        .context("export resizer returned an invalid float buffer")
}

#[derive(Clone, Debug)]
pub struct ExportJob {
    pub source_path: String,
    pub rotation: i32,
    pub edit_recipe: String,
    pub source_width: i64,
    pub source_height: i64,
    pub file_name: String,
    /// Long edge the export is fitted to (0: full size), so the render can
    /// work at output size. Set by the export itself, not by callers.
    pub max_edge: u32,
}

impl ExportJob {
    pub fn from_record(
        path: String,
        rotation: i32,
        edit_recipe: String,
        source_width: i64,
        source_height: i64,
        original_name: &str,
    ) -> Self {
        let edited = recipe_is_edited(&edit_recipe, &path);
        Self {
            source_path: path,
            rotation,
            edit_recipe,
            source_width,
            source_height,
            file_name: export_file_name(original_name, edited),
            max_edge: 0,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct BatchExportOutcome {
    pub exported: usize,
    pub skipped: usize,
    pub failed: usize,
    pub errors: Vec<String>,
    /// Exported RAW photos rendered from their camera JPEG because their
    /// sensor data is unsupported (candidate 44).
    pub camera_jpeg_fallbacks: Vec<String>,
}

impl BatchExportOutcome {
    /// Count one exported photo and where its pixels came from.
    pub fn record_export(
        &mut self,
        job: &ExportJob,
        provenance: &crate::thumbnail::SourceProvenance,
    ) {
        self.exported += 1;
        if provenance.is_camera_jpeg_fallback() {
            self.camera_jpeg_fallbacks.push(job.source_path.clone());
        }
    }

    /// The export summary's line about camera-JPEG fallbacks, if any.
    pub fn camera_jpeg_summary(&self) -> Option<String> {
        crate::thumbnail::SourceProvenance::export_summary(self.camera_jpeg_fallbacks.len())
    }
}

/// An export render: the pixels and where they came from.
pub struct RenderedExport {
    pub image: RgbaImage,
    pub provenance: crate::thumbnail::SourceProvenance,
}

impl From<RgbaImage> for RenderedExport {
    fn from(image: RgbaImage) -> Self {
        Self {
            image,
            provenance: Default::default(),
        }
    }
}

pub fn render_job(job: &ExportJob) -> Result<RenderedExport> {
    let (image, provenance) = super::render::render_for_export_sourced(
        &job.source_path,
        job.rotation,
        &job.edit_recipe,
        job.source_width,
        job.source_height,
        job.max_edge,
    )?;
    Ok(RenderedExport { image, provenance })
}

/// Stage an export in the destination directory. A completed output
/// appears atomically; failed encodes never leave a broken .jpg/.png/.webp.
fn staging_export_path(destination: &Path) -> Result<PathBuf> {
    use std::fs::OpenOptions;
    let parent = destination.parent().unwrap_or_else(|| Path::new("."));
    let name = destination
        .file_name()
        .map(|value| value.to_string_lossy())
        .unwrap_or_else(|| std::borrow::Cow::Borrowed("photo"));
    for counter in 0u32..1024 {
        let candidate = parent.join(format!(
            ".{name}.pic-export-{}-{counter}.tmp",
            std::process::id()
        ));
        match OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&candidate)
        {
            Ok(file) => {
                drop(file);
                return Ok(candidate);
            }
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(error) => return Err(error.into()),
        }
    }
    anyhow::bail!(
        "could not create temporary export file for {}",
        destination.display()
    )
}

/// Publish a fully encoded sibling temporary file without ever replacing an
/// existing destination. Linux's renameat2(NOREPLACE) makes the operation
/// atomic even if another PIC process races us to the same filename.
pub(crate) fn publish_export(
    staging: &Path,
    destination: &Path,
    replace_existing: bool,
) -> Result<()> {
    #[cfg(target_os = "linux")]
    {
        use std::ffi::CString;
        use std::os::unix::ffi::OsStrExt;
        let source = CString::new(staging.as_os_str().as_bytes())?;
        let target = CString::new(destination.as_os_str().as_bytes())?;
        let flags = if replace_existing {
            0
        } else {
            libc::RENAME_NOREPLACE
        };
        let result = unsafe {
            libc::renameat2(
                libc::AT_FDCWD,
                source.as_ptr(),
                libc::AT_FDCWD,
                target.as_ptr(),
                flags,
            )
        };
        if result == 0 {
            return Ok(());
        }
        let error = std::io::Error::last_os_error();
        // A mounted filesystem might not support this rename extension.
        // Preserve the strict no-replace guarantee in the default path.
        if matches!(
            error.raw_os_error(),
            Some(libc::EINVAL) | Some(libc::ENOSYS) | Some(libc::EOPNOTSUPP)
        ) {
            if replace_existing {
                // Same-directory rename remains atomic and replaces the target
                // on Linux when renameat2 is unavailable on the filesystem.
                std::fs::rename(staging, destination)?;
            } else {
                std::fs::hard_link(staging, destination)?;
                std::fs::remove_file(staging)?;
            }
            return Ok(());
        }
        return Err(error.into());
    }
    #[cfg(not(target_os = "linux"))]
    {
        // Cross-process no-replace publication needs a platform-specific API.
        if !replace_existing && destination.exists() {
            anyhow::bail!(
                "refusing to overwrite existing export: {}",
                destination.display()
            );
        }
        std::fs::rename(staging, destination)?;
        Ok(())
    }
}

/// Render and save one job to an exact destination path (caller resolves it).
/// A full output is written beside the final path first and renamed only
/// after encoding succeeds, preserving existing files on a failed export.
pub fn export_job_to<F, R>(
    job: &ExportJob,
    destination: &Path,
    max_edge: u32,
    quality: u8,
    format: ExportFormat,
    render: &F,
) -> Result<crate::thumbnail::SourceProvenance>
where
    F: Fn(&ExportJob) -> Result<R>,
    R: Into<RenderedExport>,
{
    export_job_to_inner(job, destination, max_edge, quality, format, false, render)
}

/// Export to an exact path after the user has explicitly confirmed replacing
/// an existing destination. The staged file is still published atomically.
pub fn export_job_to_confirmed_replace<F, R>(
    job: &ExportJob,
    destination: &Path,
    max_edge: u32,
    quality: u8,
    format: ExportFormat,
    render: &F,
) -> Result<crate::thumbnail::SourceProvenance>
where
    F: Fn(&ExportJob) -> Result<R>,
    R: Into<RenderedExport>,
{
    export_job_to_inner(job, destination, max_edge, quality, format, true, render)
}

fn export_job_to_inner<F, R>(
    job: &ExportJob,
    destination: &Path,
    max_edge: u32,
    quality: u8,
    format: ExportFormat,
    replace_existing: bool,
    render: &F,
) -> Result<crate::thumbnail::SourceProvenance>
where
    F: Fn(&ExportJob) -> Result<R>,
    R: Into<RenderedExport>,
{
    let trace = std::env::var_os("PICASA_TRACE").is_some();
    let export_started = std::time::Instant::now();
    if !replace_existing && destination.exists() {
        anyhow::bail!(
            "refusing to overwrite existing export: {}",
            destination.display()
        );
    }
    let stage_started = std::time::Instant::now();
    let RenderedExport {
        image: rendered,
        provenance,
    } = render(&ExportJob {
        max_edge,
        ..job.clone()
    })?
    .into();
    if trace {
        eprintln!(
            "PIC_EXPORT stage=render_callback elapsed_ms={:.3} size={}x{}",
            stage_started.elapsed().as_secs_f64() * 1000.0,
            rendered.width(),
            rendered.height(),
        );
    }
    let stage_started = std::time::Instant::now();
    let image = fit_max_edge(rendered, max_edge)?;
    if trace {
        eprintln!(
            "PIC_EXPORT stage=fit_max_edge elapsed_ms={:.3} size={}x{} max_edge={}",
            stage_started.elapsed().as_secs_f64() * 1000.0,
            image.width(),
            image.height(),
            max_edge,
        );
    }
    let stage_started = std::time::Instant::now();
    let staging = staging_export_path(destination)?;
    if trace {
        eprintln!(
            "PIC_EXPORT stage=staging_file elapsed_ms={:.3} format={:?}",
            stage_started.elapsed().as_secs_f64() * 1000.0,
            format,
        );
    }
    let result: Result<()> = (|| {
        let stage_started = std::time::Instant::now();
        let exif =
            super::export_metadata::for_export(&job.source_path, image.width(), image.height());
        if trace {
            eprintln!(
                "PIC_EXPORT stage=metadata elapsed_ms={:.3} bytes={}",
                stage_started.elapsed().as_secs_f64() * 1000.0,
                exif.len(),
            );
        }
        let stage_started = std::time::Instant::now();
        super::render::save_export_with_metadata(&image, &staging, format, quality, Some(&exif))?;
        if trace {
            eprintln!(
                "PIC_EXPORT stage=encode elapsed_ms={:.3} size={}x{} format={:?} quality={}",
                stage_started.elapsed().as_secs_f64() * 1000.0,
                image.width(),
                image.height(),
                format,
                quality,
            );
        }
        // The result is only made visible at its final filename once complete.
        let stage_started = std::time::Instant::now();
        publish_export(&staging, destination, replace_existing)
            .with_context(|| format!("could not finish export {}", destination.display()))?;
        if trace {
            eprintln!(
                "PIC_EXPORT stage=publish elapsed_ms={:.3} total_ms={:.3}",
                stage_started.elapsed().as_secs_f64() * 1000.0,
                export_started.elapsed().as_secs_f64() * 1000.0,
            );
        }
        Ok(())
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(staging);
    }
    result.map(|()| provenance)
}

/// Export every job into `folder`, skipping missing sources, continuing after
/// failures, and uniquifying names so nothing is silently overwritten.
///
/// `on_progress(done, total, file_name, failed)` runs after each item so the
/// UI can show a live `n / total` count. When `cancel` is set, the batch stops
/// before the next job; already-written files stay on disk.
pub fn run_batch_export<F, R, P>(
    jobs: &[ExportJob],
    folder: &Path,
    max_edge: u32,
    quality: u8,
    format: ExportFormat,
    render: F,
    on_progress: P,
    cancel: Option<&AtomicBool>,
) -> BatchExportOutcome
where
    F: Fn(&ExportJob) -> Result<R>,
    R: Into<RenderedExport>,
    P: FnMut(usize, usize, &str, usize),
{
    run_batch_export_with_overwrite(
        jobs,
        folder,
        max_edge,
        quality,
        format,
        false,
        render,
        on_progress,
        cancel,
    )
}

/// Batch export with an explicit policy for destination files that already
/// exist. When replacement is disabled, existing and duplicate names receive
/// a numeric suffix as in `run_batch_export`.
pub fn run_batch_export_with_overwrite<F, R, P>(
    jobs: &[ExportJob],
    folder: &Path,
    max_edge: u32,
    quality: u8,
    format: ExportFormat,
    replace_existing: bool,
    render: F,
    mut on_progress: P,
    cancel: Option<&AtomicBool>,
) -> BatchExportOutcome
where
    F: Fn(&ExportJob) -> Result<R>,
    R: Into<RenderedExport>,
    P: FnMut(usize, usize, &str, usize),
{
    let total = jobs.len();
    let mut outcome = BatchExportOutcome::default();
    let mut reserved = HashSet::new();
    for (index, job) in jobs.iter().enumerate() {
        if cancel.is_some_and(|flag| flag.load(Ordering::Relaxed)) {
            let done = index;
            outcome
                .errors
                .push(format!("cancelled after {done} / {total}"));
            on_progress(done, total, "", outcome.failed);
            break;
        }
        let done = index + 1;
        if !crate::source::file_available(&job.source_path) {
            outcome.skipped += 1;
            outcome
                .errors
                .push(format!("skipped (missing): {}", job.source_path));
            on_progress(done, total, &job.file_name, outcome.failed);
            continue;
        }
        let destination =
            batch_export_path(folder, &job.file_name, &mut reserved, replace_existing);
        let result = if replace_existing {
            export_job_to_confirmed_replace(job, &destination, max_edge, quality, format, &render)
        } else {
            export_job_to(job, &destination, max_edge, quality, format, &render)
        };
        match result {
            Ok(provenance) => outcome.record_export(job, &provenance),
            Err(error) => {
                outcome.failed += 1;
                outcome
                    .errors
                    .push(format!("{}: {error:#}", job.source_path));
            }
        }
        on_progress(done, total, &job.file_name, outcome.failed);
    }
    outcome
}

/// Export a batch with a bounded number of concurrent jobs. Destinations are
/// reserved before workers start, while each worker renders and publishes one
/// independent photo at a time. Progress callbacks run on the caller thread.
#[cfg(any(test, debug_assertions))]
pub fn run_batch_export_with_workers<F, R, P>(
    jobs: &[ExportJob],
    folder: &Path,
    max_edge: u32,
    quality: u8,
    format: ExportFormat,
    workers: usize,
    render: F,
    on_progress: P,
    cancel: Option<&AtomicBool>,
) -> BatchExportOutcome
where
    F: Fn(&ExportJob) -> Result<R> + Sync,
    R: Into<RenderedExport>,
    P: FnMut(usize, usize, &str, usize),
{
    run_batch_export_with_workers_and_overwrite(
        jobs,
        folder,
        max_edge,
        quality,
        format,
        workers,
        false,
        render,
        on_progress,
        cancel,
    )
}

/// Concurrent batch export with an explicit existing-file replacement policy.
pub fn run_batch_export_with_workers_and_overwrite<F, R, P>(
    jobs: &[ExportJob],
    folder: &Path,
    max_edge: u32,
    quality: u8,
    format: ExportFormat,
    workers: usize,
    replace_existing: bool,
    render: F,
    on_progress: P,
    cancel: Option<&AtomicBool>,
) -> BatchExportOutcome
where
    F: Fn(&ExportJob) -> Result<R> + Sync,
    R: Into<RenderedExport>,
    P: FnMut(usize, usize, &str, usize),
{
    if workers <= 1 || jobs.len() <= 1 {
        if !replace_existing {
            return run_batch_export(
                jobs,
                folder,
                max_edge,
                quality,
                format,
                render,
                on_progress,
                cancel,
            );
        }
        return run_batch_export_with_overwrite(
            jobs,
            folder,
            max_edge,
            quality,
            format,
            replace_existing,
            render,
            on_progress,
            cancel,
        );
    }
    run_batch_export_with_workers_and_overwrite_reported(
        jobs,
        folder,
        max_edge,
        quality,
        format,
        workers,
        replace_existing,
        render,
        on_progress,
        |_, _, _| {},
        cancel,
    )
}

/// The same export pipeline with outcomes emitted at the point each job settles.
pub fn run_batch_export_with_workers_and_overwrite_reported<F, R, P, Q>(
    jobs: &[ExportJob],
    folder: &Path,
    max_edge: u32,
    quality: u8,
    format: ExportFormat,
    workers: usize,
    replace_existing: bool,
    render: F,
    mut on_progress: P,
    mut on_file: Q,
    cancel: Option<&AtomicBool>,
) -> BatchExportOutcome
where
    F: Fn(&ExportJob) -> Result<R> + Sync,
    R: Into<RenderedExport>,
    P: FnMut(usize, usize, &str, usize),
    Q: FnMut(PathBuf, FileOutcome, String),
{
    let total = jobs.len();
    let mut outcome = BatchExportOutcome::default();
    let mut reserved = HashSet::new();
    // Match serial export semantics: missing sources do not reserve a name,
    // so a later available job with the same name can still use it.
    let destinations = jobs
        .iter()
        .map(|job| {
            crate::source::file_available(&job.source_path)
                .then(|| batch_export_path(folder, &job.file_name, &mut reserved, replace_existing))
        })
        .collect::<Vec<_>>();
    let next = AtomicUsize::new(0);
    let (sender, receiver) = std::sync::mpsc::channel();
    let worker_count = workers.max(1).min(total);

    std::thread::scope(|scope| {
        for _ in 0..worker_count {
            let sender = sender.clone();
            let next = &next;
            let destinations = &destinations;
            let cancel = cancel;
            let render = &render;
            scope.spawn(move || loop {
                if cancel.is_some_and(|flag| flag.load(Ordering::Relaxed)) {
                    break;
                }
                let index = next.fetch_add(1, Ordering::Relaxed);
                if index >= total {
                    break;
                }
                let job = &jobs[index];
                let Some(destination) = destinations[index].as_ref() else {
                    let _ = sender.send((index, Err(None)));
                    continue;
                };
                if !crate::source::file_available(&job.source_path) {
                    let _ = sender.send((index, Err(None)));
                    continue;
                }
                let result = if replace_existing {
                    export_job_to_confirmed_replace(
                        job,
                        destination,
                        max_edge,
                        quality,
                        format,
                        render,
                    )
                } else {
                    export_job_to(job, destination, max_edge, quality, format, render)
                }
                .map_err(|error| Some(format!("{}: {error:#}", job.source_path)));
                let _ = sender.send((index, result));
            });
        }
        drop(sender);

        let mut completed = 0usize;
        for (index, result) in receiver {
            completed += 1;
            match result {
                Ok(provenance) => {
                    outcome.record_export(&jobs[index], &provenance);
                    on_file(
                        destinations[index].clone().unwrap_or_default(),
                        FileOutcome::Exported,
                        String::new(),
                    );
                }
                Err(None) => {
                    on_file(
                        PathBuf::from(&jobs[index].source_path),
                        FileOutcome::Skipped,
                        "Source missing".into(),
                    );
                    outcome.skipped += 1;
                    outcome
                        .errors
                        .push(format!("skipped (missing): {}", jobs[index].source_path));
                }
                Err(Some(error)) => {
                    on_file(
                        PathBuf::from(&jobs[index].source_path),
                        FileOutcome::Failed,
                        error.clone(),
                    );
                    outcome.failed += 1;
                    outcome.errors.push(error);
                }
            }
            on_progress(completed, total, &jobs[index].file_name, outcome.failed);
        }
    });

    let completed = outcome.exported + outcome.skipped + outcome.failed;
    if cancel.is_some_and(|flag| flag.load(Ordering::Relaxed)) && completed < total {
        outcome
            .errors
            .push(format!("cancelled after {completed} / {total}"));
        on_progress(completed, total, "", outcome.failed);
    }
    outcome
}

fn batch_export_path(
    folder: &Path,
    file_name: &str,
    reserved: &mut HashSet<String>,
    replace_existing: bool,
) -> PathBuf {
    if replace_existing && !reserved.contains(file_name) {
        reserved.insert(file_name.to_string());
        folder.join(file_name)
    } else {
        unique_export_path(folder, file_name, reserved)
    }
}

pub fn default_export_quality() -> u8 {
    DEFAULT_EXPORT_QUALITY
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::edit::model::CropRect;

    /// A RAW exported from its camera JPEG is named in the export result,
    /// with one summary line; supported photos and failures are not.
    #[test]
    fn batch_export_reports_camera_jpeg_fallbacks() {
        let folder = std::env::temp_dir().join(format!(
            "pic-export-provenance-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos(),
        ));
        std::fs::create_dir_all(&folder).unwrap();
        let source = |name: &str| {
            let path = folder.join(name);
            std::fs::write(&path, b"source").unwrap();
            path.to_string_lossy().into_owned()
        };
        let jobs = [
            ExportJob::from_record(source("he.NEF"), 0, "".into(), 2, 2, "he.jpg"),
            ExportJob::from_record(source("ok.NEF"), 0, "".into(), 2, 2, "ok.jpg"),
            ExportJob::from_record(source("bad.NEF"), 0, "".into(), 2, 2, "bad.jpg"),
        ];
        let out = folder.join("out");
        std::fs::create_dir_all(&out).unwrap();
        let fallback = crate::thumbnail::SourceProvenance::CameraJpegFallback(
            crate::thumbnail::RawFailure::UnsupportedCompression(
                "NEF compression Some(HighEfficencyStar) is not supported".into(),
            ),
        );
        let render = |job: &ExportJob| -> Result<RenderedExport> {
            let image = RgbaImage::from_pixel(2, 2, image::Rgba([1, 2, 3, 255]));
            if job.source_path.ends_with("bad.NEF") {
                anyhow::bail!("malformed");
            }
            let provenance = if job.source_path.ends_with("he.NEF") {
                fallback.clone()
            } else {
                Default::default()
            };
            Ok(RenderedExport { image, provenance })
        };

        let outcome = run_batch_export(
            &jobs,
            &out,
            0,
            90,
            ExportFormat::Jpeg,
            render,
            |_, _, _, _| {},
            None,
        );

        assert_eq!((outcome.exported, outcome.failed), (2, 1));
        assert_eq!(
            outcome.camera_jpeg_fallbacks,
            vec![jobs[0].source_path.clone()]
        );
        assert_eq!(
            outcome.camera_jpeg_summary().as_deref(),
            Some("1 RAW photo exported from its camera JPEG (RAW sensor data not supported)")
        );
        std::fs::remove_dir_all(folder).ok();
    }

    #[test]
    fn reported_export_emits_actual_file_outcomes() {
        let folder = std::env::temp_dir().join(format!("pic-export-report-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let source = folder.join("source.jpg");
        std::fs::write(&source, b"source").unwrap();
        let jobs = [
            ExportJob::from_record(
                source.to_string_lossy().into_owned(),
                0,
                String::new(),
                2,
                2,
                "good.jpg",
            ),
            ExportJob::from_record(
                folder.join("missing.jpg").to_string_lossy().into_owned(),
                0,
                String::new(),
                2,
                2,
                "missing.jpg",
            ),
        ];
        let out = folder.join("out");
        std::fs::create_dir_all(&out).unwrap();
        let mut files = Vec::new();
        let result = run_batch_export_with_workers_and_overwrite_reported(
            &jobs,
            &out,
            0,
            90,
            ExportFormat::Jpeg,
            2,
            false,
            |_| Ok(RgbaImage::from_pixel(2, 2, image::Rgba([1, 2, 3, 255]))),
            |_, _, _, _| {},
            |path, outcome, reason| files.push((path, outcome, reason)),
            None,
        );
        assert_eq!((result.exported, result.skipped, result.failed), (1, 1, 0));
        assert!(files
            .iter()
            .any(|(path, status, _)| path == &out.join("good.jpg")
                && *status == FileOutcome::Exported));
        assert!(files
            .iter()
            .any(|(path, status, reason)| path == &folder.join("missing.jpg")
                && *status == FileOutcome::Skipped
                && !reason.is_empty()));
        std::fs::remove_dir_all(folder).ok();
    }

    #[test]
    fn edited_name_gets_edit_suffix() {
        assert_eq!(export_file_name("DSC_1001.jpg", true), "DSC_1001_edit.jpg");
        assert_eq!(export_file_name("IMG_4221.JPG", true), "IMG_4221_edit.JPG");
    }

    #[test]
    fn unedited_name_is_preserved() {
        assert_eq!(export_file_name("DSC_1001.jpg", false), "DSC_1001.jpg");
        assert_eq!(export_file_name("IMG_4221.JPG", false), "IMG_4221.JPG");
    }

    #[test]
    fn edit_suffix_is_never_doubled() {
        assert_eq!(
            export_file_name("DSC_1001_edit.jpg", true),
            "DSC_1001_edit.jpg"
        );
        assert_eq!(
            export_file_name("IMG_4221_edit.JPG", true),
            "IMG_4221_edit.JPG"
        );
        assert_eq!(export_file_name("photo_Edit.jpeg", true), "photo_Edit.jpeg");
    }

    #[test]
    fn missing_extension_still_gets_suffix() {
        assert_eq!(export_file_name("noextension", true), "noextension_edit");
        assert_eq!(export_file_name("noextension", false), "noextension");
    }

    #[test]
    fn file_name_for_format_swaps_extension_and_keeps_edit_suffix() {
        assert_eq!(
            file_name_for_format("DSC_1001_edit.jpg", ExportFormat::Png),
            "DSC_1001_edit.png"
        );
        assert_eq!(
            file_name_for_format("DSC_1001_edit.jpg", ExportFormat::Webp),
            "DSC_1001_edit.webp"
        );
        assert_eq!(
            file_name_for_format("photo.PNG", ExportFormat::Jpeg),
            "photo.jpg"
        );
        assert_eq!(
            file_name_for_format("noextension", ExportFormat::Jpeg),
            "noextension.jpg"
        );
    }

    /// 45.7: older PIC versions stored some neutral recipes in full. A
    /// JPEG's is unedited; a RAW's pins the old RAW process, so it is not.
    #[test]
    fn a_stored_neutral_recipe_leaves_a_jpeg_unedited() {
        let stored = "v=1|exposure=0.0000|contrast=0.0000";
        assert!(!recipe_is_edited(stored, "/photos/a.jpg"));
        assert!(recipe_is_edited(stored, "/photos/a.NEF"));
    }

    #[test]
    fn recipe_detection_uses_edit_recipe_defaults() {
        assert!(!recipe_is_edited("", "/photos/a.jpg"));
        assert!(!recipe_is_edited(
            &EditRecipe::default().encode(),
            "/photos/a.jpg"
        ));
        let mut recipe = EditRecipe::default();
        recipe.exposure = 0.5;
        assert!(recipe_is_edited(&recipe.encode(), "/photos/a.jpg"));
        let mut recipe = EditRecipe::default();
        recipe.crop = CropRect {
            left: 0.1,
            top: 0.1,
            right: 0.9,
            bottom: 0.9,
        };
        assert!(recipe_is_edited(&recipe.encode(), "/photos/a.jpg"));
        let mut recipe = EditRecipe::default();
        recipe
            .text_layers
            .push(crate::edit::model::TextLayerSpec::new_default());
        assert!(recipe_is_edited(&recipe.encode(), "/photos/a.jpg"));
        let mut recipe = EditRecipe::default();
        recipe
            .overlays
            .push(crate::edit::model::OverlaySpec::new_centered("asset"));
        assert!(recipe_is_edited(&recipe.encode(), "/photos/a.jpg"));
    }

    #[test]
    fn job_uses_recipe_detection_for_file_name() {
        let job = ExportJob::from_record(
            "/photos/DSC_1001.jpg".into(),
            0,
            String::new(),
            100,
            80,
            "DSC_1001.jpg",
        );
        assert_eq!(job.file_name, "DSC_1001.jpg");
        let mut recipe = EditRecipe::default();
        recipe.contrast = 0.3;
        let job = ExportJob::from_record(
            "/photos/DSC_1001.jpg".into(),
            0,
            recipe.encode(),
            100,
            80,
            "DSC_1001.jpg",
        );
        assert_eq!(job.file_name, "DSC_1001_edit.jpg");
    }

    #[test]
    fn collisions_are_numbered() {
        let mut reserved = HashSet::new();
        let no = |_name: &str| false;
        assert_eq!(
            unique_file_name("DSC_1001_edit.jpg", &mut reserved, no),
            "DSC_1001_edit.jpg"
        );
        assert_eq!(
            unique_file_name("DSC_1001_edit.jpg", &mut reserved, no),
            "DSC_1001_edit_2.jpg"
        );
        assert_eq!(
            unique_file_name("DSC_1001_edit.jpg", &mut reserved, no),
            "DSC_1001_edit_3.jpg"
        );
        let mut reserved = HashSet::new();
        assert_eq!(
            unique_file_name("a.jpg", &mut reserved, |name| name == "a.jpg"),
            "a_2.jpg"
        );
    }

    #[test]
    fn many_duplicate_exports_never_drop_extension_or_reuse_a_filename() {
        let mut reserved = HashSet::new();
        reserved.insert("DSC_5791.png".to_string());
        // Exercise the old fallback path, which began at suffix 10,000.
        for counter in 2..=10_005 {
            reserved.insert(format!("DSC_5791_{counter}.png"));
        }
        let result = unique_file_name("DSC_5791.png", &mut reserved, |name| {
            name == "DSC_5791_10006.png"
        });
        assert_eq!(result, "DSC_5791_10007.png");
        assert!(reserved.contains(&result));
        let next = unique_file_name("DSC_5791.png", &mut reserved, |_| false);
        assert_eq!(next, "DSC_5791_10006.png");
        assert!(reserved.contains(&next));
        assert_ne!(next, result);
        assert!(!reserved.contains("DSC_5791-export"));
    }

    #[test]
    fn fit_max_edge_preserves_portrait_and_landscape() {
        let portrait = RgbaImage::new(3000, 4000);
        let fitted = fit_max_edge(portrait, 1000).unwrap();
        assert_eq!((fitted.width(), fitted.height()), (750, 1000));

        let landscape = RgbaImage::new(4000, 3000);
        let fitted = fit_max_edge(landscape, 1000).unwrap();
        assert_eq!((fitted.width(), fitted.height()), (1000, 750));

        let square = RgbaImage::new(2000, 2000);
        let fitted = fit_max_edge(square, 500).unwrap();
        assert_eq!((fitted.width(), fitted.height()), (500, 500));
    }

    #[test]
    fn a_float_fit_matches_the_previous_float_resize() {
        // A detailed float frame (gradients, a hard edge, an over-range
        // highlight) at an odd size, fitted as Print and capped exports do.
        let (width, height) = (601, 397);
        let source = image::Rgba32FImage::from_fn(width, height, |x, y| {
            let edge = if x > 300 { 1.0 } else { 0.0 };
            let fx = x as f32 / width as f32;
            let fy = y as f32 / height as f32;
            image::Rgba([fx, (fx * 37.0).sin().abs() * fy, edge * 1.2, 1.0])
        });
        let old = image::DynamicImage::ImageRgba32F(source.clone())
            .resize(200, 200, image::imageops::FilterType::Lanczos3)
            .into_rgba32f();
        let new = fit_max_edge_float(source.clone(), 200).unwrap();
        assert_eq!(new.dimensions(), old.dimensions());
        let max = new
            .as_raw()
            .iter()
            .zip(old.as_raw())
            .map(|(a, b)| (a - b).abs())
            .fold(0f32, f32::max);
        // Under half an 8-bit level: the same filter, other rounding.
        assert!(max * 255.0 < 0.5, "max difference {} levels", max * 255.0);
        assert_eq!(
            fit_max_edge_float(source.clone(), 0).unwrap().dimensions(),
            (601, 397)
        );
        assert_eq!(
            fit_max_edge_float(source, 1000).unwrap().dimensions(),
            (601, 397)
        );
    }

    #[test]
    fn fit_max_edge_never_upscales_or_touches_disabled() {
        let small = RgbaImage::new(100, 50);
        let fitted = fit_max_edge(small, 1000).unwrap();
        assert_eq!((fitted.width(), fitted.height()), (100, 50));

        let image = RgbaImage::new(640, 480);
        let fitted = fit_max_edge(image, 0).unwrap();
        assert_eq!((fitted.width(), fitted.height()), (640, 480));
    }

    #[test]
    fn export_never_overwrites_an_existing_file() {
        let folder =
            std::env::temp_dir().join(format!("pic-export-nooverwrite-{}", std::process::id(),));
        std::fs::create_dir_all(&folder).unwrap();
        let destination = folder.join("export.png");
        std::fs::write(&destination, b"keep this original").unwrap();
        let job = ExportJob::from_record("unused".into(), 0, "".into(), 1, 1, "export.png");
        let result = export_job_to(&job, &destination, 0, 92, ExportFormat::Png, &|_| {
            Ok(RgbaImage::new(1, 1))
        });
        assert!(result.is_err());
        assert_eq!(std::fs::read(&destination).unwrap(), b"keep this original");
        std::fs::remove_dir_all(folder).ok();
    }

    #[test]
    fn confirmed_repeat_export_atomically_replaces_existing_file() {
        let folder = std::env::temp_dir().join(format!(
            "pic-export-confirmed-replace-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos(),
        ));
        std::fs::create_dir_all(&folder).unwrap();
        let destination = folder.join("export.png");
        std::fs::write(&destination, b"old export").unwrap();
        let job = ExportJob::from_record("unused".into(), 0, "".into(), 2, 1, "export.png");
        let expected = RgbaImage::from_pixel(2, 1, image::Rgba([40, 80, 120, 255]));

        export_job_to_confirmed_replace(&job, &destination, 0, 92, ExportFormat::Png, &|_| {
            Ok(expected.clone())
        })
        .unwrap();

        assert_eq!(image::open(&destination).unwrap().to_rgba8(), expected);
        let files = std::fs::read_dir(&folder).unwrap().count();
        assert_eq!(files, 1, "staged files must be cleaned after replacement");
        std::fs::remove_dir_all(folder).ok();
    }

    #[test]
    fn failed_confirmed_repeat_export_preserves_existing_file() {
        let folder = std::env::temp_dir().join(format!(
            "pic-export-failed-replace-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos(),
        ));
        std::fs::create_dir_all(&folder).unwrap();
        let destination = folder.join("export.png");
        let original = b"old export";
        std::fs::write(&destination, original).unwrap();
        let job = ExportJob::from_record("unused".into(), 0, "".into(), 2, 1, "export.png");

        let result =
            export_job_to_confirmed_replace(&job, &destination, 0, 92, ExportFormat::Png, &|_| {
                Err::<RgbaImage, _>(anyhow::anyhow!("synthetic render failure"))
            });

        assert!(result.is_err());
        assert_eq!(std::fs::read(&destination).unwrap(), original);
        assert_eq!(std::fs::read_dir(&folder).unwrap().count(), 1);
        std::fs::remove_dir_all(folder).ok();
    }

    #[test]
    fn staged_export_finishes_with_no_temporary_files() {
        let folder = std::env::temp_dir().join(format!(
            "pic-export-atomic-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos(),
        ));
        std::fs::create_dir_all(&folder).unwrap();
        let destination = folder.join("export.png");
        let job = ExportJob::from_record("unused".into(), 0, "".into(), 6, 4, "export.png");
        let original = RgbaImage::from_fn(6, 4, |x, y| {
            image::Rgba([(x * 37) as u8, (y * 43) as u8, 120, (x * 31 + y * 17) as u8])
        });
        export_job_to(&job, &destination, 0, 92, ExportFormat::Png, &|_| {
            Ok(original.clone())
        })
        .unwrap();
        assert_eq!(image::open(&destination).unwrap().to_rgba8(), original);
        let paths = std::fs::read_dir(&folder)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .collect::<Vec<_>>();
        assert_eq!(paths, vec!["export.png"]);
        std::fs::remove_dir_all(folder).ok();
    }

    #[test]
    fn exported_jpeg_has_correct_exif_dimensions_orientation_and_icc() {
        use image::ImageDecoder;
        let dir = std::env::temp_dir().join(format!(
            "pic-export-exif-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos(),
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let source = dir.join("source.png");
        image::DynamicImage::ImageRgba8(RgbaImage::from_pixel(
            50,
            30,
            image::Rgba([120, 80, 50, 255]),
        ))
        .save(&source)
        .unwrap();
        let job = ExportJob::from_record(
            source.display().to_string(),
            90,
            String::new(),
            50,
            30,
            "source.png",
        );
        let destination = dir.join("out.jpg");
        export_job_to(&job, &destination, 0, 95, ExportFormat::Jpeg, &render_job).unwrap();
        let output = image::open(&destination).unwrap();
        assert_eq!((output.width(), output.height()), (30, 50));
        let metadata = exif::Reader::new()
            .read_from_container(&mut std::io::BufReader::new(
                std::fs::File::open(&destination).unwrap(),
            ))
            .unwrap();
        assert_eq!(
            metadata
                .get_field(exif::Tag::Orientation, exif::In::PRIMARY)
                .unwrap()
                .value
                .get_uint(0),
            Some(1)
        );
        assert_eq!(
            metadata
                .get_field(exif::Tag::PixelXDimension, exif::In::PRIMARY)
                .unwrap()
                .value
                .get_uint(0),
            Some(30)
        );
        assert_eq!(
            metadata
                .get_field(exif::Tag::PixelYDimension, exif::In::PRIMARY)
                .unwrap()
                .value
                .get_uint(0),
            Some(50)
        );
        assert!(metadata
            .get_field(exif::Tag::GPSLatitude, exif::In::PRIMARY)
            .is_none());
        let mut decoder = image::codecs::jpeg::JpegDecoder::new(std::io::BufReader::new(
            std::fs::File::open(&destination).unwrap(),
        ))
        .unwrap();
        assert!(
            decoder.icc_profile().unwrap().is_some(),
            "exported JPEG must identify its output sRGB color space"
        );
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn nikon_style_tiff_metadata_survives_export_and_original_is_unchanged() {
        // A minimal TIFF/NEF-style source checks the real metadata reader,
        // not just the in-memory EXIF builder. The pixels are supplied by the
        // render closure because this tiny TIFF carries only camera fields.
        let dir = std::env::temp_dir().join(format!(
            "pic-export-nef-metadata-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos(),
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let source = dir.join("sample.NEF");
        let entries: &[(u16, &[u8])] = &[
            (0x010F, b"NIKON CORPORATION\0"),
            (0x0110, b"NIKON Z 5\0"),
            (0x0132, b"2026:10:18 12:34:56\0"),
        ];
        let mut tiff = b"II\x2a\x00\x08\x00\x00\x00".to_vec();
        tiff.extend_from_slice(&(entries.len() as u16).to_le_bytes());
        let mut offset = (8 + 2 + entries.len() * 12 + 4) as u32;
        let mut values = Vec::new();
        for &(tag, bytes) in entries {
            tiff.extend_from_slice(&tag.to_le_bytes());
            tiff.extend_from_slice(&2u16.to_le_bytes()); // ASCII
            tiff.extend_from_slice(&(bytes.len() as u32).to_le_bytes());
            tiff.extend_from_slice(&offset.to_le_bytes());
            values.extend_from_slice(bytes);
            offset += bytes.len() as u32;
        }
        tiff.extend_from_slice(&0u32.to_le_bytes()); // next IFD
        tiff.extend_from_slice(&values);
        std::fs::write(&source, &tiff).unwrap();

        let job = ExportJob::from_record(
            source.display().to_string(),
            90,
            String::new(),
            20,
            12,
            "sample.NEF",
        );
        let pixels = RgbaImage::from_pixel(12, 20, image::Rgba([75, 120, 180, 255]));
        for (format, suffix) in [
            (ExportFormat::Jpeg, "jpg"),
            (ExportFormat::Png, "png"),
            (ExportFormat::Webp, "webp"),
        ] {
            let destination = dir.join(format!("output.{suffix}"));
            export_job_to(&job, &destination, 0, 94, format, &|_| Ok(pixels.clone())).unwrap();
            let saved = image::open(&destination).unwrap();
            assert_eq!((saved.width(), saved.height()), (12, 20), "{suffix}");
            let bytes = std::fs::read(&destination).unwrap();
            assert!(
                bytes.windows(b"NIKON Z 5".len()).any(|w| w == b"NIKON Z 5"),
                "{suffix} lost the camera model metadata"
            );
            assert!(
                bytes
                    .windows(b"2026:10:18 12:34:56".len())
                    .any(|w| w == b"2026:10:18 12:34:56"),
                "{suffix} lost the photo date metadata"
            );
            assert_eq!(
                std::fs::read(&source).unwrap(),
                tiff,
                "{suffix} export modified the original"
            );
        }
        std::fs::remove_dir_all(dir).ok();
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn concurrent_exports_never_replace_the_first_completed_destination() {
        let dir = std::env::temp_dir().join(format!(
            "pic-export-race-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos(),
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let dest = dir.join("same.png");
        let barrier = std::sync::Arc::new(std::sync::Barrier::new(2));
        let handles = (0..2)
            .map(|index| {
                let destination = dest.clone();
                let barrier = barrier.clone();
                std::thread::spawn(move || {
                    let job = ExportJob::from_record(
                        "unused".into(),
                        0,
                        String::new(),
                        12,
                        10,
                        "same.png",
                    );
                    export_job_to(&job, &destination, 0, 92, ExportFormat::Png, &|_| {
                        barrier.wait(); // both pass the initial exists check
                        Ok(RgbaImage::from_pixel(
                            12,
                            10,
                            image::Rgba([50 + (index * 80) as u8, 100, 150, 255]),
                        ))
                    })
                })
            })
            .collect::<Vec<_>>();
        let results: Vec<_> = handles.into_iter().map(|h| h.join().unwrap()).collect();
        assert_eq!(
            results.iter().filter(|result| result.is_ok()).count(),
            1,
            "one concurrent export must fail instead of replacing the first"
        );
        assert!(dest.exists());
        let survivors = std::fs::read_dir(&dir)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .collect::<Vec<_>>();
        assert_eq!(survivors, vec!["same.png"]);
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn batch_continues_after_failures_and_counts_them() {
        let dir = std::env::temp_dir().join(format!(
            "pic-export-batch-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let jobs: Vec<ExportJob> = (0..5)
            .map(|index| ExportJob {
                source_path: dir.join(format!("src-{index}.jpg")).display().to_string(),
                rotation: 0,
                edit_recipe: String::new(),
                source_width: 4,
                source_height: 4,
                file_name: export_file_name(&format!("photo-{index}.jpg"), index % 2 == 0),
                max_edge: 0,
            })
            .collect();
        for index in [0, 1, 3, 4] {
            std::fs::write(dir.join(format!("src-{index}.jpg")), b"x").unwrap();
        }
        let mut progress = Vec::new();
        let outcome = run_batch_export(
            &jobs,
            &dir,
            0,
            92,
            ExportFormat::Jpeg,
            |job| {
                if job.source_path.ends_with("src-3.jpg") {
                    anyhow::bail!("simulated render failure");
                }
                Ok(RgbaImage::new(4, 4))
            },
            |done, total, name, failed| progress.push((done, total, name.to_string(), failed)),
            None,
        );
        assert_eq!(outcome.exported, 3);
        assert_eq!(outcome.skipped, 1);
        assert_eq!(outcome.failed, 1);
        assert_eq!(progress.len(), 5);
        assert_eq!(progress.last().unwrap().0, 5);
        assert!(dir.join("photo-0_edit.jpg").is_file());
        assert!(dir.join("photo-1.jpg").is_file());
        assert!(dir.join("photo-4_edit.jpg").is_file());
        assert!(!dir.join("photo-2_edit.jpg").exists());
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn parallel_batch_preserves_pixels_missing_sources_and_progress() {
        let dir = std::env::temp_dir().join(format!(
            "pic-export-parallel-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let source = dir.join("source.png");
        let expected = RgbaImage::from_pixel(16, 12, image::Rgba([40, 90, 180, 255]));
        image::DynamicImage::ImageRgba8(expected.clone())
            .save(&source)
            .unwrap();
        let jobs = [
            ExportJob::from_record(
                dir.join("missing.png").display().to_string(),
                0,
                String::new(),
                16,
                12,
                "same.png",
            ),
            ExportJob::from_record(
                source.display().to_string(),
                0,
                String::new(),
                16,
                12,
                "same.png",
            ),
            ExportJob::from_record(
                source.display().to_string(),
                0,
                String::new(),
                16,
                12,
                "same.png",
            ),
            ExportJob::from_record(
                source.display().to_string(),
                0,
                String::new(),
                16,
                12,
                "other.png",
            ),
        ];
        let mut progress = Vec::new();
        let outcome = run_batch_export_with_workers(
            &jobs,
            &dir,
            0,
            92,
            ExportFormat::Png,
            2,
            render_job,
            |done, total, name, failed| {
                progress.push((done, total, name.to_string(), failed));
            },
            None,
        );

        assert_eq!(outcome.exported, 3, "{outcome:?}");
        assert_eq!(outcome.skipped, 1, "{outcome:?}");
        assert_eq!(outcome.failed, 0, "{outcome:?}");
        assert_eq!(progress.len(), jobs.len());
        assert_eq!(progress.last().unwrap().0, jobs.len());
        assert_eq!(progress.last().unwrap().1, jobs.len());
        assert!(dir.join("same.png").is_file());
        assert!(dir.join("same_2.png").is_file());
        assert!(dir.join("other.png").is_file());
        assert_eq!(
            image::open(dir.join("same.png")).unwrap().to_rgba8(),
            expected
        );
        assert_eq!(
            image::open(dir.join("same_2.png")).unwrap().to_rgba8(),
            expected
        );
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn parallel_batch_finishes_in_flight_jobs_then_honors_cancellation() {
        let dir = std::env::temp_dir().join(format!(
            "pic-export-parallel-cancel-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let jobs = (0..4)
            .map(|index| {
                let source = dir.join(format!("source-{index}.png"));
                std::fs::write(&source, b"available").unwrap();
                ExportJob::from_record(
                    source.display().to_string(),
                    0,
                    String::new(),
                    8,
                    8,
                    &format!("photo-{index}.png"),
                )
            })
            .collect::<Vec<_>>();
        let cancel = AtomicBool::new(false);
        let start_barrier = std::sync::Arc::new(std::sync::Barrier::new(3));
        let mut progress = Vec::new();

        std::thread::scope(|scope| {
            let barrier = start_barrier.clone();
            let worker = scope.spawn(|| {
                run_batch_export_with_workers(
                    &jobs,
                    &dir,
                    0,
                    92,
                    ExportFormat::Png,
                    2,
                    move |_| {
                        barrier.wait();
                        Ok(RgbaImage::new(8, 8))
                    },
                    |done, total, name, failed| {
                        progress.push((done, total, name.to_string(), failed));
                    },
                    Some(&cancel),
                )
            });

            // Both workers have claimed a job and entered rendering. Cancel
            // before releasing them so no further jobs can be claimed.
            start_barrier.wait();
            cancel.store(true, Ordering::Relaxed);
            let outcome = worker.join().unwrap();
            assert_eq!(outcome.exported, 2, "{outcome:?}");
            assert_eq!(outcome.skipped, 0, "{outcome:?}");
            assert_eq!(outcome.failed, 0, "{outcome:?}");
            assert!(outcome
                .errors
                .iter()
                .any(|error| error == "cancelled after 2 / 4"));
        });

        assert_eq!(progress.len(), 3);
        assert_eq!(progress.last().unwrap().0, 2);
        assert_eq!(progress.last().unwrap().1, 4);
        assert!(progress.last().unwrap().2.is_empty());
        assert_eq!(
            std::fs::read_dir(&dir)
                .unwrap()
                .filter_map(|entry| entry.ok())
                .count(),
            6
        );
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn batch_exports_uri_and_local_sources_together() {
        let dir = std::env::temp_dir().join(format!(
            "pic-export-uri-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let source = dir.join("source.png");
        image::DynamicImage::ImageRgba8(RgbaImage::from_pixel(
            16,
            16,
            image::Rgba([80, 100, 120, 255]),
        ))
        .save(&source)
        .unwrap();
        let original = std::fs::read(&source).unwrap();
        let uri = format!("file://{}", source.display());
        let mut recipe = EditRecipe::default();
        recipe.exposure = 0.5;
        let jobs = [
            ExportJob::from_record(uri.clone(), 0, recipe.encode(), 16, 16, "uri.png"),
            ExportJob::from_record(
                source.display().to_string(),
                0,
                String::new(),
                16,
                16,
                "local.png",
            ),
        ];
        let outcome = run_batch_export(
            &jobs,
            &dir,
            0,
            92,
            ExportFormat::Png,
            render_job,
            |_, _, _, _| {},
            None,
        );
        assert_eq!(outcome.exported, 2, "{outcome:?}");
        let edited = image::open(dir.join("uri_edit.png")).unwrap().to_rgba8();
        let unedited = image::open(dir.join("local.png")).unwrap().to_rgba8();
        assert!(edited.get_pixel(0, 0)[0] > unedited.get_pixel(0, 0)[0]);
        assert_eq!(std::fs::read(source).unwrap(), original);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn full_quality_png_export_matches_edited_viewer_and_keeps_original() {
        use crate::edit::filters::FilterPreset;
        use crate::edit::model::{CropRect, OverlaySpec, TextLayerSpec};
        let dir = std::env::temp_dir().join(format!(
            "pic-export-parity-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos(),
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let source_path = dir.join("DSC_5791.png");
        let photo = RgbaImage::from_fn(128, 128, |x, y| {
            image::Rgba([(x * 2) as u8, (y * 2) as u8, ((x + y) % 230) as u8, 255])
        });
        image::DynamicImage::ImageRgba8(photo.clone())
            .save(&source_path)
            .unwrap();
        let original_file = std::fs::read(&source_path).unwrap();

        // Use PIC's same managed overlay format, not an external path whose
        // disappearance would make Export silently omit an image layer.
        let logo = RgbaImage::from_pixel(16, 16, image::Rgba([225, 35, 60, 128]));
        let logo_file = dir.join("logo.png");
        image::DynamicImage::ImageRgba8(logo)
            .save(&logo_file)
            .unwrap();
        let prepared = super::super::overlays::prepare_overlay_asset(&logo_file).unwrap();
        let overlay_dir = super::super::overlays::overlays_dir();
        std::fs::create_dir_all(&overlay_dir).unwrap();
        let managed_logo = overlay_dir.join(format!("{}.png", prepared.hash));
        let created_logo = !managed_logo.is_file();
        if created_logo {
            std::fs::write(&managed_logo, &prepared.bytes).unwrap();
        }

        let mut recipe = EditRecipe::default();
        recipe.filter = FilterPreset::Valencia;
        recipe.filter_amount = 0.72;
        recipe.exposure = 0.18;
        recipe.saturation = 0.17;
        recipe.sharpen = 0.25;
        recipe.straighten = 3.0;
        recipe.crop = CropRect {
            left: 0.13,
            top: 0.09,
            right: 0.9,
            bottom: 0.86,
        };
        let mut overlay = OverlaySpec::new_centered(prepared.hash);
        overlay.opacity = 0.6;
        overlay.width = 0.25;
        recipe.overlays.push(overlay);
        recipe.text_layers.push(TextLayerSpec::new_default());

        let job = ExportJob::from_record(
            source_path.display().to_string(),
            90,
            recipe.encode(),
            128,
            128,
            "DSC_5791.png",
        );
        let destination = dir.join("DSC_5791_edit.png");
        export_job_to(&job, &destination, 0, 92, ExportFormat::Png, &render_job).unwrap();

        let expected = super::super::render::apply_recipe(
            super::super::render::apply_library_rotation(photo, 90),
            &recipe,
        );
        let actual = image::open(&destination).unwrap().to_rgba8();
        assert_eq!(actual.dimensions(), expected.dimensions());
        assert_eq!(actual, expected, "lossless Export differs from Edit recipe");
        assert_eq!(
            std::fs::read(&source_path).unwrap(),
            original_file,
            "Export changed the original source file"
        );

        if created_logo {
            std::fs::remove_file(managed_logo).ok();
        }
        std::fs::remove_dir_all(dir).ok();
    }

    /// Run only with a privately held RAW original:
    /// PIC_TEST_EDIT_REFERENCE=/photos/image.NEF cargo test --locked \
    ///   real_raw_export_fidelity_and_privacy -- --ignored --test-threads=1
    ///
    /// This test never uploads photos, never writes beside the original, and
    /// never changes the user's library database or stored edit recipe.
    #[test]
    #[ignore = "requires PIC_TEST_EDIT_REFERENCE pointing to a locally accessible original"]
    fn real_raw_export_fidelity_and_privacy() {
        use crate::edit::filters::FilterPreset;
        use crate::edit::model::CropRect;
        use image::ImageDecoder;

        let reference = std::env::var("PIC_TEST_EDIT_REFERENCE")
            .expect("set PIC_TEST_EDIT_REFERENCE to a local NEF/DNG original");
        let source = Path::new(&reference);
        assert!(
            source.is_file(),
            "RAW original is not a readable local file"
        );
        let original = std::fs::read(source).unwrap();
        let original_hash = blake3::hash(&original);
        // Raw decoder dimensions are sensor-oriented; catalog/Edit bounds are
        // display-oriented after EXIF. Zero-sized bounds would miss a possible
        // downscale caused by stale or incorrect catalog geometry.
        let (raw_width, raw_height) = crate::thumbnail::dimensions(&reference, &original)
            .expect("read native RAW dimensions");
        let orientation = crate::thumbnail::exif_orientation(&reference);
        let (display_width, display_height) = if (5..=8).contains(&orientation) {
            (raw_height, raw_width)
        } else {
            (raw_width, raw_height)
        };
        // Exercise Export as the first full-resolution consumer so the trace
        // proves a cold Export decodes the original, then warms the shared
        // source-frame cache for later full-size reads.
        let full_export = super::super::render::render_for_export(
            &reference,
            0,
            "",
            i64::from(display_width),
            i64::from(display_height),
            0,
        )
        .expect("render the original RAW at full size without edits");
        assert!(
            full_export.width() == display_width && full_export.height() == display_height,
            "full-size Export appears to have used a cached thumbnail: {}x{}",
            full_export.width(),
            full_export.height()
        );
        let full_reference = crate::thumbnail::decode_for_viewer(
            &reference,
            raw_width.max(raw_height),
            raw_width.max(raw_height),
        )
        .expect("decode the original RAW's full-resolution viewer source");
        assert_eq!(
            full_export, full_reference,
            "full-size Export must match the native viewer source, not a cached thumbnail"
        );
        let stale_catalog_export =
            super::super::render::render_for_export(&reference, 0, "", 640, 427, 0)
                .expect("stale thumbnail-sized catalog bounds must not limit RAW Export");
        assert_eq!(
            stale_catalog_export, full_reference,
            "RAW Export must retain full-size source pixels despite stale thumbnail-sized catalog dimensions"
        );

        let recipe = match std::env::var("PIC_TEST_EDIT_RECIPE") {
            Ok(recipe) => EditRecipe::decode(&recipe),
            Err(_) => {
                let mut recipe = EditRecipe::default();
                recipe.filter = FilterPreset::Valencia;
                recipe.filter_amount = 0.7;
                recipe.exposure = 0.2;
                recipe.contrast = 0.12;
                recipe.saturation = 0.1;
                recipe.sharpen = 0.2;
                recipe.crop = CropRect {
                    left: 0.1,
                    top: 0.1,
                    right: 0.9,
                    bottom: 0.9,
                };
                recipe
            }
        };
        let rotation = std::env::var("PIC_TEST_EDIT_ROTATION")
            .ok()
            .and_then(|value| value.parse::<i32>().ok())
            .unwrap_or(90);
        let job = ExportJob::from_record(
            reference.clone(),
            rotation,
            recipe.encode(),
            i64::from(display_width),
            i64::from(display_height),
            "raw.NEF",
        );
        let expected = render_job(&job)
            .expect("RAW viewer decode and CPU Edit rendering must succeed")
            .image;
        assert!(
            expected.width().min(expected.height()) >= 1500,
            "RAW Export appears to have used a small thumbnail: {}x{}",
            expected.width(),
            expected.height()
        );

        let edit_preview = super::super::render::render_for_viewer(
            &reference,
            rotation,
            &recipe,
            display_width,
            display_height,
        )
        .expect("render the same saved recipe through the Edit Mode decode path");
        assert_eq!(
            edit_preview, expected,
            "Edit Mode and full-resolution Export must render the same saved recipe"
        );
        if let Some(output) = std::env::var_os("PIC_TEST_EDIT_OUTPUT") {
            expected
                .save(output)
                .expect("save optional real-RAW edit render");
        }

        let dir = std::env::temp_dir().join(format!(
            "pic-private-raw-export-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos(),
        ));
        std::fs::create_dir_all(&dir).unwrap();

        for (format, extension) in [
            (ExportFormat::Jpeg, "jpg"),
            (ExportFormat::Png, "png"),
            (ExportFormat::Webp, "webp"),
        ] {
            let output = dir.join(format!("rendered.{extension}"));
            export_job_to(&job, &output, 0, 95, format, &render_job).unwrap();
            let actual = image::open(&output).unwrap().to_rgba8();
            assert_eq!(
                actual.dimensions(),
                expected.dimensions(),
                "{extension}: native Export dimensions differ from Edit"
            );
            if format != ExportFormat::Jpeg {
                assert_eq!(
                    actual, expected,
                    "{extension}: lossless Export pixels differ from Edit"
                );
            } else {
                // JPEG is lossy; bound average channel error to catch a
                // mistakenly low-quality encode or colour-profile mismatch.
                let sum: u64 = actual
                    .pixels()
                    .zip(expected.pixels())
                    .map(|(a, b)| {
                        (0..3)
                            .map(|channel| u64::from(a[channel].abs_diff(b[channel])))
                            .sum::<u64>()
                    })
                    .sum();
                let samples = u64::from(actual.width()) * u64::from(actual.height()) * 3;
                let mean = sum as f64 / samples.max(1) as f64;
                assert!(
                    mean <= 8.0,
                    "JPEG at quality 95 has mean RGB error {mean:.2}"
                );
            }

            let mut file = std::io::BufReader::new(std::fs::File::open(&output).unwrap());
            let exif = exif::Reader::new()
                .read_from_container(&mut file)
                .expect("export must have parseable EXIF");
            assert_eq!(
                exif.get_field(exif::Tag::Orientation, exif::In::PRIMARY)
                    .unwrap()
                    .value
                    .get_uint(0),
                Some(1)
            );
            assert_eq!(
                exif.get_field(exif::Tag::PixelXDimension, exif::In::PRIMARY)
                    .unwrap()
                    .value
                    .get_uint(0),
                Some(actual.width())
            );
            assert_eq!(
                exif.get_field(exif::Tag::PixelYDimension, exif::In::PRIMARY)
                    .unwrap()
                    .value
                    .get_uint(0),
                Some(actual.height())
            );
            assert!(exif
                .get_field(exif::Tag::GPSLatitude, exif::In::PRIMARY)
                .is_none());
            assert!(exif
                .get_field(exif::Tag::GPSLongitude, exif::In::PRIMARY)
                .is_none());
            assert!(exif
                .get_field(exif::Tag::Artist, exif::In::PRIMARY)
                .is_none());
            assert!(exif
                .get_field(exif::Tag::Copyright, exif::In::PRIMARY)
                .is_none());
            if format == ExportFormat::Jpeg {
                let mut decoder = image::codecs::jpeg::JpegDecoder::new(std::io::BufReader::new(
                    std::fs::File::open(&output).unwrap(),
                ))
                .unwrap();
                assert!(
                    decoder.icc_profile().unwrap().is_some(),
                    "JPEG must include its output sRGB ICC profile"
                );
            }
        }
        assert_eq!(
            blake3::hash(&std::fs::read(source).unwrap()),
            original_hash,
            "Export must never change the original RAW bytes"
        );
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn batch_stops_when_cancel_flag_is_set() {
        let dir = std::env::temp_dir().join(format!(
            "pic-export-cancel-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("src.jpg"), b"x").unwrap();
        let jobs: Vec<ExportJob> = (0..4)
            .map(|index| ExportJob {
                source_path: dir.join("src.jpg").display().to_string(),
                rotation: 0,
                edit_recipe: String::new(),
                source_width: 4,
                source_height: 4,
                file_name: format!("photo-{index}.jpg"),
                max_edge: 0,
            })
            .collect();
        let cancel = AtomicBool::new(true);
        let mut progress = Vec::new();
        let outcome = run_batch_export(
            &jobs,
            &dir,
            0,
            92,
            ExportFormat::Jpeg,
            |_| Ok(RgbaImage::new(4, 4)),
            |done, total, _, failed| progress.push((done, total, failed)),
            Some(&cancel),
        );
        assert_eq!(outcome.exported, 0);
        assert_eq!(progress.len(), 1);
        assert_eq!(progress[0], (0, 4, 0));
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn batch_output_names_never_collide_on_disk() {
        let dir = std::env::temp_dir().join(format!(
            "pic-export-collide-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("same_edit.jpg"), b"pre-existing").unwrap();
        let jobs: Vec<ExportJob> = (0..2)
            .map(|_| ExportJob {
                source_path: dir.join("src.jpg").display().to_string(),
                rotation: 0,
                edit_recipe: String::new(),
                source_width: 4,
                source_height: 4,
                file_name: "same_edit.jpg".into(),
                max_edge: 0,
            })
            .collect();
        std::fs::write(dir.join("src.jpg"), b"x").unwrap();
        let outcome = run_batch_export(
            &jobs,
            &dir,
            0,
            92,
            ExportFormat::Jpeg,
            |_| Ok(RgbaImage::new(4, 4)),
            |_, _, _, _| {},
            None,
        );
        assert_eq!(outcome.exported, 2);
        assert_eq!(
            std::fs::read(dir.join("same_edit.jpg")).unwrap(),
            b"pre-existing"
        );
        assert!(dir.join("same_edit_2.jpg").is_file());
        assert!(dir.join("same_edit_3.jpg").is_file());
        std::fs::remove_dir_all(&dir).ok();
    }
}
