mod frame;
pub use frame::{Channels, RenderChannel, RenderFrame};

use anyhow::{Context, Result};
use image::{Rgba, RgbaImage};
use rayon::prelude::*;

mod measure;
pub(super) use measure::{can_measure, measure_auto, turned_size, unturned};

mod float_tone;
pub(crate) use float_tone::{apply_float_tone_scaled, ToneImage, ToneSample};

use super::detail::DetailStage;
use super::filters;
use super::model::{CropRect, EditRecipe};
use super::tone::{AUTO_COLOR_GAIN, AUTO_CONTRAST_RANGE};

pub fn apply_library_rotation<T: RenderChannel + 'static>(
    image: Channels<T>,
    rotation: i32,
) -> Channels<T>
where
    image::Rgba<T>: image::Pixel<Subpixel = T>,
{
    match rotation.rem_euclid(360) {
        90 => image::imageops::rotate90(&image),
        180 => image::imageops::rotate180(&image),
        270 => image::imageops::rotate270(&image),
        _ => image,
    }
}

pub fn apply_geometry<T: RenderChannel + 'static>(
    mut image: Channels<T>,
    recipe: &EditRecipe,
) -> Channels<T>
where
    image::Rgba<T>: image::Pixel<Subpixel = T>,
{
    if recipe.straighten.abs() >= 0.01 {
        image = rotate_autocrop(&image, recipe.straighten.to_radians());
    }
    if !recipe.crop.is_full() {
        image = crop_normalized(&image, recipe.crop);
    }
    image
}

/// Reproject drawings when the Straighten angle changes. Points are first
/// moved from the current cropped frame back through the old rotation, then
/// into the newly autocropped frame and back through the recipe crop.
pub fn remap_drawings_for_straighten(
    drawings: &mut [super::model::DrawAnnotation],
    source_size: (u32, u32),
    crop: CropRect,
    old_degrees: f32,
    new_degrees: f32,
) {
    if drawings.is_empty() || (old_degrees - new_degrees).abs() < 0.0001 {
        return;
    }
    let crop = crop.normalized();
    let crop_w = (crop.right - crop.left).max(0.01);
    let crop_h = (crop.bottom - crop.top).max(0.01);
    let source_w = source_size.0.max(1) as f32;
    let source_h = source_size.1.max(1) as f32;
    let output_size = |degrees: f32| {
        if degrees.abs() < 0.01 || source_w < 2.0 || source_h < 2.0 {
            (source_w, source_h)
        } else {
            let (w, h) = largest_rotated_rect(source_w, source_h, degrees.to_radians());
            (w.floor().max(1.0), h.floor().max(1.0))
        }
    };
    let (old_w, old_h) = output_size(old_degrees);
    let (new_w, new_h) = output_size(new_degrees);
    let old_short = (old_w * crop_w).min(old_h * crop_h).max(1.0);
    let new_short = (new_w * crop_w).min(new_h * crop_h).max(1.0);
    let old_angle = old_degrees.to_radians();
    let new_angle = new_degrees.to_radians();
    let (old_cos, old_sin) = (old_angle.cos(), old_angle.sin());
    let (new_cos, new_sin) = (new_angle.cos(), new_angle.sin());
    for item in drawings {
        for (x, y) in &mut item.points {
            let old_x = (crop.left + *x * crop_w) * old_w - old_w * 0.5;
            let old_y = (crop.top + *y * crop_h) * old_h - old_h * 0.5;
            let source_x = old_cos * old_x + old_sin * old_y + source_w * 0.5;
            let source_y = -old_sin * old_x + old_cos * old_y + source_h * 0.5;
            let new_dx = source_x - source_w * 0.5;
            let new_dy = source_y - source_h * 0.5;
            let new_x = new_cos * new_dx - new_sin * new_dy + new_w * 0.5;
            let new_y = new_sin * new_dx + new_cos * new_dy + new_h * 0.5;
            *x = (new_x / new_w - crop.left) / crop_w;
            *y = (new_y / new_h - crop.top) / crop_h;
        }
        item.width = (item.width * old_short / new_short).clamp(0.0001, 0.1);
    }
}

/// [`render_decoded`] in one call, for tests: no rotation, tracing or
/// cancellation.
#[cfg(test)]
pub fn apply_recipe(image: impl Into<RenderFrame>, recipe: &EditRecipe) -> RgbaImage {
    render_decoded(image, 0, recipe, &mut NoObserver)
        .expect("a render nobody cancels always completes")
}

/// The stages of [`render_decoded`], in the order they run.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RenderStage {
    LibraryRotation,
    Geometry,
    /// Shrinking to the export size; reported only when it ran.
    Fit,
    Tone,
    Overlays,
}

/// What a caller can watch and stop while a photo renders: tracing and
/// cancellation live here, so no caller has to copy the stage order.
pub trait RenderObserver {
    /// Polled between stages and inside the tone effects.
    fn cancelled(&self) -> bool {
        false
    }
    /// Called after each stage that completed and was not cancelled.
    fn stage_done(
        &mut self,
        _stage: RenderStage,
        _elapsed: std::time::Duration,
        _dimensions: (u32, u32),
    ) {
    }
}

/// Observer for callers that need neither tracing nor cancellation.
pub struct NoObserver;

impl RenderObserver for NoObserver {}

/// Render decoded pixels (EXIF orientation already applied) the one way every
/// surface shows them: PIC library rotation, geometry, tone, then image, text
/// and drawing overlays. Returns `None` only when the observer cancelled.
///
/// This is the single chokepoint used by thumbnails, the lightbox, the main
/// viewer, export, printing, collage and the Filters tab's tiles, so an edit
/// appears identically everywhere the photo is rendered. The editor's live
/// preview intentionally skips the overlay step and draws overlays on a
/// dedicated canvas layer instead, so dragging stays smooth.
pub fn render_decoded(
    image: impl Into<RenderFrame>,
    rotation: i32,
    recipe: &EditRecipe,
    observer: &mut dyn RenderObserver,
) -> Option<RgbaImage> {
    render_sized(image, rotation, recipe, RenderSize::FULL, observer)
}

/// How the decoded pixels relate to the photo, so effects sized in source
/// pixels (sharpen, smooth, grain, Newspaper's dither) look the same at
/// every size.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RenderSize {
    /// Long edge of the original photo in pixels; 0 when the decoded image
    /// is the original's full size.
    pub source_long_edge: u32,
    /// Long edge the output is fitted to; 0 for no limit.
    pub max_edge: u32,
}

impl RenderSize {
    pub const FULL: Self = Self {
        source_long_edge: 0,
        max_edge: 0,
    };
}

/// [`render_decoded`] at a given [`RenderSize`]. With `max_edge`, the image
/// is shrunk to it right after geometry, with the same resize a full-size
/// export ends with, so the dimensions are unchanged while tone and overlays
/// run on the output pixels.
pub fn render_sized(
    image: impl Into<RenderFrame>,
    rotation: i32,
    recipe: &EditRecipe,
    size: RenderSize,
    observer: &mut dyn RenderObserver,
) -> Option<RgbaImage> {
    let image = image.into();
    // Output pixels per source pixel; rotation and crop keep it.
    let mut scale = if size.source_long_edge > 0 {
        (image.width().max(image.height()) as f32 / size.source_long_edge as f32).min(1.0)
    } else {
        1.0
    };
    let stage_started = std::time::Instant::now();
    let image = image.rotate(rotation);
    if observer.cancelled() {
        return None;
    }
    observer.stage_done(
        RenderStage::LibraryRotation,
        stage_started.elapsed(),
        image.dimensions(),
    );

    let stage_started = std::time::Instant::now();
    let image = image.geometry(recipe);
    if observer.cancelled() {
        return None;
    }
    observer.stage_done(
        RenderStage::Geometry,
        stage_started.elapsed(),
        image.dimensions(),
    );

    let geometry_long = image.width().max(image.height());
    let image = if size.max_edge > 0 && geometry_long > size.max_edge {
        let stage_started = std::time::Instant::now();
        let image = image.fit(size.max_edge);
        scale *= image.width().max(image.height()) as f32 / geometry_long as f32;
        if observer.cancelled() {
            return None;
        }
        observer.stage_done(
            RenderStage::Fit,
            stage_started.elapsed(),
            image.dimensions(),
        );
        image
    } else {
        image
    };

    let stage_started = std::time::Instant::now();
    let image = {
        let watcher: &dyn RenderObserver = observer;
        image.tone(recipe, scale, || watcher.cancelled())?
    };
    if observer.cancelled() {
        return None;
    }
    observer.stage_done(
        RenderStage::Tone,
        stage_started.elapsed(),
        image.dimensions(),
    );

    let stage_started = std::time::Instant::now();
    let image = image.overlays(recipe);
    if observer.cancelled() {
        return None;
    }
    observer.stage_done(
        RenderStage::Overlays,
        stage_started.elapsed(),
        image.dimensions(),
    );
    Some(image.into_rgba8())
}

pub fn estimated_output_dimensions(width: u32, height: u32, recipe: &EditRecipe) -> (u32, u32) {
    let (mut width, mut height) = (width.max(1) as f32, height.max(1) as f32);
    if recipe.straighten.abs() >= 0.01 {
        let rotated = largest_rotated_rect(width, height, recipe.straighten.to_radians());
        width = rotated.0.max(1.0);
        height = rotated.1.max(1.0);
    }
    let crop = recipe.crop.normalized();
    width *= (crop.right - crop.left).max(0.01);
    height *= (crop.bottom - crop.top).max(0.01);
    (
        width.round().max(1.0) as u32,
        height.round().max(1.0) as u32,
    )
}

/// A cached thumbnail with the photo's edit. `source_long_edge` is the
/// original's ([`RenderSize`]): without it Sharpen, Noise and Grain act on
/// thumbnail pixels as if those were the photo's, many times too strongly.
pub fn render_thumbnail(
    path: &str,
    rotation: i32,
    recipe: &EditRecipe,
    source_long_edge: u32,
) -> Result<RgbaImage> {
    let image = image::open(path)
        .with_context(|| format!("could not open cached thumbnail {path}"))?
        .to_rgba8();
    let size = RenderSize {
        source_long_edge,
        max_edge: 0,
    };
    Ok(render_sized(image, rotation, recipe, size, &mut NoObserver)
        .expect("a render nobody cancels always completes"))
}

#[cfg_attr(not(test), allow(dead_code))] // tests; the app uses decode_edit_base
pub fn decode_base_for_viewer(
    reference: &str,
    rotation: i32,
    width: u32,
    height: u32,
) -> Result<RgbaImage> {
    decode_base_for_viewer_sourced(reference, rotation, width, height).map(|(image, _)| image)
}

/// [`decode_base_for_viewer`] plus where the pixels came from (candidate 44).
pub fn decode_base_for_viewer_sourced(
    reference: &str,
    rotation: i32,
    width: u32,
    height: u32,
) -> Result<(RgbaImage, crate::thumbnail::SourceProvenance)> {
    let (image, provenance) =
        crate::thumbnail::decode_for_viewer_sourced(reference, width.max(1), height.max(1))?;
    Ok((apply_library_rotation(image, rotation), provenance))
}

/// The pixels an edit starts from, before [`apply_recipe`]'s display
/// stages.
pub struct EditBase {
    /// Decoded, EXIF-oriented and library-rotated.
    pub image: RenderFrame,
    pub provenance: crate::thumbnail::SourceProvenance,
    /// The recipe's RAW stage (Scene2 exposure, white balance, recovery)
    /// already acted on the sensor data.
    pub raw_stage_applied: bool,
}

impl EditBase {
    /// The recipe the display stages get for this base: without the RAW
    /// stage when it was applied, so nothing applies twice.
    pub fn display_recipe(&self, recipe: &EditRecipe) -> EditRecipe {
        if self.raw_stage_applied {
            recipe.display_stage()
        } else {
            recipe.clone()
        }
    }
}

/// The base of an edited render no larger than `width`×`height`: a Scene2
/// RAW is developed with the recipe's RAW stage (half size when that still
/// covers the bounds); anything else, or a RAW Scene2 cannot develop, is
/// [`decode_base_for_viewer_sourced`].
pub fn decode_edit_base(
    reference: &str,
    rotation: i32,
    recipe: &EditRecipe,
    width: u32,
    height: u32,
) -> Result<EditBase> {
    let is_raw = crate::image_format::uses(
        std::path::Path::new(reference),
        crate::image_format::DecoderKind::Raw,
    );
    decode_edit_base_raw(
        reference,
        rotation,
        recipe.scene2_settings(is_raw),
        width,
        height,
    )
}

/// [`decode_edit_base`] from the RAW-stage settings alone (`None`: no RAW
/// stage), for the editor, whose display recipe may lack them.
pub fn decode_edit_base_raw(
    reference: &str,
    rotation: i32,
    raw: Option<crate::develop::Scene2Settings>,
    width: u32,
    height: u32,
) -> Result<EditBase> {
    let (width, height) = (width.max(1), height.max(1));
    if let Some(settings) = raw {
        let size = if crate::develop::scene2_half_size_long_edge(std::path::Path::new(reference))
            .is_ok_and(|half| half as u64 >= u64::from(width.max(height)))
        {
            crate::develop::DevelopSize::Half
        } else {
            crate::develop::DevelopSize::Full
        };
        if let Some(image) = crate::thumbnail::decode_scene2_float(
            reference,
            &settings,
            size,
            crate::develop::DevelopIntent::Foreground,
            &|| false,
        )? {
            let image = if image.width() > width || image.height() > height {
                image::DynamicImage::ImageRgba32F(image)
                    .resize(width, height, image::imageops::FilterType::Lanczos3)
                    .into_rgba32f()
            } else {
                image
            };
            return Ok(EditBase {
                image: apply_library_rotation(image, rotation).into(),
                provenance: crate::thumbnail::SourceProvenance::Decoded,
                raw_stage_applied: true,
            });
        }
    }
    let (image, provenance) = decode_base_for_viewer_sourced(reference, rotation, width, height)?;
    Ok(EditBase {
        image: image.into(),
        provenance,
        raw_stage_applied: false,
    })
}

pub fn render_for_viewer(
    reference: &str,
    rotation: i32,
    recipe: &EditRecipe,
    width: u32,
    height: u32,
) -> Result<RgbaImage> {
    let base = decode_edit_base(reference, 0, recipe, width, height)?;
    let recipe = base.display_recipe(recipe);
    Ok(
        render_decoded(base.image, rotation, &recipe, &mut NoObserver)
            .expect("a render nobody cancels always completes"),
    )
}

/// Render a full-quality export from plain Rust values.
///
/// Keep GTK/GLib objects out of this API so callers can safely run the heavy
/// decode/render work on a `std::thread`. `PhotoObject` is a GTK object and is
/// intentionally neither `Send` nor `Sync`.
///
/// `max_edge` is the long edge the export will be fitted to (0: full size).
/// The image is shrunk to that size after geometry, so tone and overlays run
/// on the output pixels instead of the full sensor resolution; size-dependent
/// effects are scaled to match (see [`RenderSize`]).
pub fn render_for_export(
    reference: &str,
    rotation: i32,
    edit_recipe: &str,
    source_width: i64,
    source_height: i64,
    max_edge: u32,
) -> Result<RgbaImage> {
    render_for_export_sourced(
        reference,
        rotation,
        edit_recipe,
        source_width,
        source_height,
        max_edge,
    )
    .map(|(image, _)| image)
}

/// [`render_for_export`] plus where the source pixels came from, so Export
/// and Print can say when a RAW was rendered from its camera JPEG
/// (candidate 44).
pub fn render_for_export_sourced(
    reference: &str,
    rotation: i32,
    edit_recipe: &str,
    source_width: i64,
    source_height: i64,
    max_edge: u32,
) -> Result<(RgbaImage, crate::thumbnail::SourceProvenance)> {
    // Background CPU budget (candidate 84): the decode, develop and render
    // fan out over the background pool, not the viewer's and editor's.
    crate::background_compute::run(|| {
        render_for_export_sourced_in_budget(
            reference,
            rotation,
            edit_recipe,
            source_width,
            source_height,
            max_edge,
        )
    })
}

fn render_for_export_sourced_in_budget(
    reference: &str,
    rotation: i32,
    edit_recipe: &str,
    source_width: i64,
    source_height: i64,
    max_edge: u32,
) -> Result<(RgbaImage, crate::thumbnail::SourceProvenance)> {
    let trace = std::env::var_os("PICASA_TRACE").is_some();
    let render_started = std::time::Instant::now();
    // Never use a portrait-only viewport for a landscape source or vice
    // versa. EXIF orientation is applied by the decoder and PIC library
    // rotation only after the native decode. RAW exports ignore catalog
    // bounds: stale dimensions must never cap a full-resolution original.
    let recipe = EditRecipe::decode(edit_recipe);
    // The interactive renderer can skip missing overlay assets to remain
    // usable while offline. Export must not silently drop a visible logo or
    // watermark from a supposedly finished image.
    for overlay in &recipe.overlays {
        if overlay.visible
            && overlay.opacity > 0.001
            && super::overlays::load_overlay(overlay).is_none()
        {
            anyhow::bail!(
                "cannot export: required image overlay asset {} is missing or unreadable",
                overlay.asset
            );
        }
    }
    // Keep Export on the full-resolution CPU reference, but expose each stage
    // independently so slow decode, pixel processing, and overlay work are
    // distinguishable in one PICASA_TRACE run.
    let decode_started = std::time::Instant::now();
    let mut raw_stage_applied = false;
    let (decoded, provenance) =
        if crate::image_format::uses(reference, crate::image_format::DecoderKind::Raw) {
            // The output long edge is this fraction of the decoded long edge
            // (straighten and crop shrink it); the aspect comes from the catalog.
            let output_fraction = if source_width > 0 && source_height > 0 {
                let (width, height) = (source_width as u32, source_height as u32);
                let (width, height) = match rotation.rem_euclid(360) {
                    90 | 270 => (height, width),
                    _ => (width, height),
                };
                let (out_width, out_height) = estimated_output_dimensions(width, height, &recipe);
                out_width.max(out_height) as f32 / width.max(height) as f32
            } else {
                0.0
            };
            let is_raw = crate::image_format::uses(
                std::path::Path::new(reference),
                crate::image_format::DecoderKind::Raw,
            );
            let scene2 = match recipe.scene2_settings(is_raw) {
                Some(settings) => {
                    let size =
                        crate::thumbnail::scene2_export_size(reference, max_edge, output_fraction);
                    // Export, print and quick save keep no frame: it would
                    // push out the photo on screen (candidate 78).
                    crate::thumbnail::decode_scene2_float(
                        reference,
                        &settings,
                        size,
                        crate::develop::DevelopIntent::Background,
                        &|| false,
                    )?
                }
                None => None,
            };
            match scene2 {
                Some(image) => {
                    raw_stage_applied = true;
                    (
                        RenderFrame::Float(image),
                        crate::thumbnail::SourceProvenance::Decoded,
                    )
                }
                None => crate::thumbnail::decode_raw_source_for_export_sized(
                    reference,
                    max_edge,
                    output_fraction,
                )
                .map(|(image, provenance)| (RenderFrame::Bytes(image), provenance))?,
            }
        } else {
            let (width, height) = if source_width > 0 && source_height > 0 {
                // A square decode bound preserves native resolution even when EXIF
                // orientation and library rotation swap the source axes.
                let long_edge = (source_width as u32).max(source_height as u32);
                (long_edge, long_edge)
            } else {
                (u32::MAX, u32::MAX)
            };
            crate::thumbnail::decode_for_viewer_sourced(reference, width.max(1), height.max(1))
                .map(|(image, provenance)| (RenderFrame::Bytes(image), provenance))?
        };
    let decode_elapsed = decode_started.elapsed();
    // A Scene2 develop already applied the RAW stage: never twice.
    let recipe = if raw_stage_applied {
        recipe.display_stage()
    } else {
        recipe
    };
    let mut observer = ExportTrace {
        trace,
        recipe: &recipe,
        decode_elapsed,
    };
    let size = RenderSize {
        source_long_edge: 0,
        max_edge,
    };
    let output = render_sized(decoded, rotation, &recipe, size, &mut observer)
        .expect("export renders are never cancelled mid-photo");
    if trace {
        eprintln!(
            "PIC_EXPORT stage=render_complete elapsed_ms={:.3} size={}x{} renderer=cpu",
            render_started.elapsed().as_secs_f64() * 1000.0,
            output.width(),
            output.height(),
        );
    }
    Ok((output, provenance))
}

/// Export's `PIC_EXPORT stage=` lines. `decode_rotate` keeps its old meaning
/// (decode plus library rotation); the export benchmark parses these names.
struct ExportTrace<'a> {
    trace: bool,
    recipe: &'a EditRecipe,
    decode_elapsed: std::time::Duration,
}

impl RenderObserver for ExportTrace<'_> {
    fn stage_done(
        &mut self,
        stage: RenderStage,
        elapsed: std::time::Duration,
        (width, height): (u32, u32),
    ) {
        if !self.trace {
            return;
        }
        let ms = |duration: std::time::Duration| duration.as_secs_f64() * 1000.0;
        match stage {
            RenderStage::LibraryRotation => eprintln!(
                "PIC_EXPORT stage=decode_rotate elapsed_ms={:.3} size={width}x{height} renderer=cpu",
                ms(self.decode_elapsed + elapsed),
            ),
            RenderStage::Geometry => eprintln!(
                "PIC_EXPORT stage=geometry elapsed_ms={:.3} size={width}x{height}",
                ms(elapsed),
            ),
            RenderStage::Fit => eprintln!(
                "PIC_EXPORT stage=prefit elapsed_ms={:.3} size={width}x{height}",
                ms(elapsed),
            ),
            RenderStage::Tone => eprintln!(
                "PIC_EXPORT stage=tone elapsed_ms={:.3} size={width}x{height}",
                ms(elapsed),
            ),
            RenderStage::Overlays => {
                let visible = |opacity: f32, shown: bool| shown && opacity > 0.001;
                eprintln!(
                    "PIC_EXPORT stage=overlays elapsed_ms={:.3} size={width}x{height} image_layers={} text_layers={} drawings={}",
                    ms(elapsed),
                    self.recipe.overlays.iter().filter(|layer| visible(layer.opacity, layer.visible)).count(),
                    self.recipe.text_layers.iter().filter(|layer| visible(layer.opacity, layer.visible)).count(),
                    self.recipe.drawings.len(),
                );
            }
        }
    }
}

fn crop_normalized<T: RenderChannel + 'static>(image: &Channels<T>, crop: CropRect) -> Channels<T>
where
    image::Rgba<T>: image::Pixel<Subpixel = T>,
{
    let (x, y, width, height) = crop_bounds(image.width(), image.height(), crop);
    image::imageops::crop_imm(image, x, y, width, height).to_image()
}

/// Left, top, width and height of `crop` in pixels.
fn crop_bounds(width: u32, height: u32, crop: CropRect) -> (u32, u32, u32, u32) {
    let crop = crop.normalized();
    let width = width.max(1);
    let height = height.max(1);
    let x = (crop.left * width as f32).round() as u32;
    let y = (crop.top * height as f32).round() as u32;
    let right = (crop.right * width as f32).round() as u32;
    let bottom = (crop.bottom * height as f32).round() as u32;
    let x = x.min(width - 1);
    let y = y.min(height - 1);
    let crop_width = right.saturating_sub(x).clamp(1, width - x);
    let crop_height = bottom.saturating_sub(y).clamp(1, height - y);
    (x, y, crop_width, crop_height)
}

/// Composite a filter at a configurable intensity before manual tone tools.
fn blend_filter_amount<T: ToneSample>(
    image: &mut ToneImage<T>,
    original: &ToneImage<T>,
    amount: f32,
) where
    Rgba<T>: image::Pixel<Subpixel = T>,
{
    let t = amount.clamp(0.0, 1.0);
    image
        .as_mut()
        .par_chunks_mut(4)
        .zip(original.as_raw().par_chunks(4))
        .for_each(|(processed, base)| {
            for channel in 0..3 {
                let value = base[channel].byte_scale()
                    + (processed[channel].byte_scale() - base[channel].byte_scale()) * t;
                processed[channel] = T::from_byte_scale(value);
            }
            processed[3] = base[3];
        });
}

#[cfg(test)]
pub(crate) fn apply_tone(image: RgbaImage, recipe: &EditRecipe) -> RgbaImage {
    apply_tone_with_cancel(image, recipe, || false)
        .expect("tone rendering with a non-cancelled request always completes")
}

#[cfg(test)]
pub(crate) fn apply_tone_with_cancel<F>(
    image: RgbaImage,
    recipe: &EditRecipe,
    cancelled: F,
) -> Option<RgbaImage>
where
    F: Fn() -> bool,
{
    apply_tone_scaled(image, recipe, 1.0, cancelled)
}

/// Tone for pixels that show the photo at `scale` output pixels per source
/// pixel (1.0: full size). Effects sized in source pixels (sharpen's radius,
/// smooth's window, grain, Newspaper's dither) are scaled so a shrunk render
/// looks like the full-size render shrunk. At 1.0 the result is exactly the
/// full-size tone.
pub(crate) fn apply_tone_scaled<T: ToneSample, F>(
    image: ToneImage<T>,
    recipe: &EditRecipe,
    scale: f32,
    cancelled: F,
) -> Option<ToneImage<T>>
where
    Rgba<T>: image::Pixel<Subpixel = T>,
    F: Fn() -> bool,
{
    apply_tone_measured(
        image,
        recipe,
        scale,
        cancelled,
        &mut AutoFindings::default(),
    )
}

/// What Auto Brightness and Auto Enhance measured in a photo and so do to it
/// (`None`: they leave it alone). The manual settings come after them and
/// change nothing here.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) struct AutoFindings {
    pub(super) brightness: Option<AutoBrightness>,
    pub(super) enhance: Option<super::auto_develop::Plan>,
}

/// [`apply_tone_scaled`], also telling what the automatic corrections found.
fn apply_tone_measured<T: ToneSample, F>(
    mut image: ToneImage<T>,
    recipe: &EditRecipe,
    scale: f32,
    cancelled: F,
    findings: &mut AutoFindings,
) -> Option<ToneImage<T>>
where
    Rgba<T>: image::Pixel<Subpixel = T>,
    F: Fn() -> bool,
{
    let scale = if scale.is_finite() {
        scale.clamp(0.01, 1.0)
    } else {
        1.0
    };
    if cancelled() {
        return None;
    }
    let tone_started = std::time::Instant::now();
    // Keep the unedited image as-is. Besides avoiding a full pixel loop for
    // the common zero-adjustment state, this preserves every decoded detail
    // and makes reset pixel-identical to the source preview.
    if super::tone::is_neutral(recipe) {
        return Some(image);
    }
    let filter_amount = recipe.filter_amount.clamp(0.0, 1.0);
    let filter_started = std::time::Instant::now();
    if recipe.filter != filters::FilterPreset::None && filter_amount > 0.0 {
        if filter_amount >= 1.0 {
            // Keep the legacy 100% path identical, with no extra copy.
            filters::apply_filter_scaled(&mut image, recipe.filter, scale);
        } else {
            let unfiltered = image.clone();
            filters::apply_filter_scaled(&mut image, recipe.filter, scale);
            blend_filter_amount(&mut image, &unfiltered, filter_amount);
        }
    }
    if std::env::var_os("PICASA_TRACE").is_some() {
        eprintln!(
            "PIC_EDIT_EFFECT op=filter dimensions={}x{} elapsed_ms={:.3} preset={:?} amount={:.3}",
            image.width(),
            image.height(),
            filter_started.elapsed().as_secs_f64() * 1000.0,
            recipe.filter,
            filter_amount,
        );
    }
    if cancelled() {
        return None;
    }

    let auto_started = std::time::Instant::now();
    let has_auto =
        recipe.auto_color || recipe.auto_contrast || recipe.auto_brightness || recipe.auto_enhance;
    if has_auto && filter_amount > 0.0 {
        // Preserve the identical existing 100% automatic correction path.
        // At partial strength, apply *all* enabled Quick Fixes together, then
        // blend back toward the pre-auto image. This is one shared amount
        // (including creative looks); manual tone/exposure follows separately.
        let before_auto = (filter_amount < 1.0).then(|| image.clone());
        if recipe.auto_color {
            apply_auto_color(&mut image);
        }
        if recipe.auto_contrast {
            apply_auto_contrast(&mut image);
        }
        if recipe.auto_brightness {
            findings.brightness = apply_auto_brightness(&mut image);
        }
        if recipe.auto_enhance {
            findings.enhance = super::auto_develop::enhance(&mut image, recipe.legacy_auto_enhance);
        }
        if let Some(original) = before_auto {
            blend_filter_amount(&mut image, &original, filter_amount);
        }
    }
    if std::env::var_os("PICASA_TRACE").is_some() {
        eprintln!(
            "PIC_EDIT_EFFECT op=auto_adjust dimensions={}x{} elapsed_ms={:.3} auto_color={} auto_contrast={} auto_brightness={}",
            image.width(),
            image.height(),
            auto_started.elapsed().as_secs_f64() * 1000.0,
            recipe.auto_color,
            recipe.auto_contrast,
            recipe.auto_brightness,
        );
    }
    if cancelled() {
        return None;
    }

    let exposure = 2.0_f32.powf(recipe.exposure);
    let temperature = recipe.temperature;
    let tint = recipe.tint;
    let saturation = 1.0 + recipe.saturation;
    let vibrance = recipe.vibrance;
    let mixer = (!recipe.mixer.is_neutral()).then_some(recipe.mixer);
    let curves = recipe.curves.kernel();
    let grading = recipe.grading.kernel();
    let tone_map_started = std::time::Instant::now();
    image.as_mut().par_chunks_mut(4).for_each(|pixel| {
        let alpha = pixel[3];
        let mut r = pixel[0].unit();
        let mut g = pixel[1].unit();
        let mut b = pixel[2].unit();

        r *= exposure;
        g *= exposure;
        b *= exposure;

        // Work on luminance, not three equal RGB offsets. Fill Light is a
        // broad lower-midrange lift; Shadows concentrates on deeper tones;
        // Highlights acts on the upper range. A shared gain retains colour
        // ratios instead of washing dark areas grey.
        if recipe.fill_light.abs() > 0.0001
            || recipe.shadows.abs() > 0.0001
            || recipe.highlights.abs() > 0.0001
        {
            let luma = rgb_luma(r, g, b);
            if luma > 0.001 && (luma < 1.0 || recipe.highlights < 0.0) {
                let target = map_tone_regions(luma, recipe, exposure);
                let gain = (target / luma).clamp(0.12, 5.0);
                r *= gain;
                g *= gain;
                b *= gain;
            }
        }

        // Endpoint controls act on a narrower range than Shadows/Highlights.
        // The equal RGB offset lets Blacks lift true black and Whites lower
        // true white, which luminance gain alone cannot do.
        if recipe.blacks.abs() > 0.0001 || recipe.whites.abs() > 0.0001 {
            let y = rgb_luma(r, g, b).clamp(0.0, 1.0);
            let black_mask = 1.0 - smoothstep(0.04, 0.42, y);
            let white_mask = smoothstep(0.58, 0.96, y);
            let offset = 0.22
                * (recipe.blacks * black_mask * black_mask
                    + recipe.whites * white_mask * white_mask);
            r += offset;
            g += offset;
            b += offset;
        }

        r *= 1.0 + temperature * 0.18;
        b *= 1.0 - temperature * 0.18;
        g *= 1.0 + temperature.abs() * 0.015;
        r *= 1.0 + tint * 0.10;
        g *= 1.0 - tint * 0.12;
        b *= 1.0 + tint * 0.10;

        let gray = 0.2126 * r + 0.7152 * g + 0.0722 * b;
        r = gray + (r - gray) * saturation;
        g = gray + (g - gray) * saturation;
        b = gray + (b - gray) * saturation;
        if vibrance.abs() > 0.0001 {
            let chroma = (r.max(g).max(b) - r.min(g).min(b)).clamp(0.0, 1.0);
            let factor = 1.0 + vibrance * (1.0 - chroma) * 0.8;
            r = gray + (r - gray) * factor;
            g = gray + (g - gray) * factor;
            b = gray + (b - gray) * factor;
        }

        if let Some(mixer) = &mixer {
            [r, g, b] = mixer.apply([r, g, b]);
        }
        if recipe.contrast.abs() > 0.0001 {
            r = apply_contrast_curve(r, recipe.contrast);
            g = apply_contrast_curve(g, recipe.contrast);
            b = apply_contrast_curve(b, recipe.contrast);
        }
        if let Some(curves) = &curves {
            [r, g, b] = curves.apply([r, g, b]);
        }

        // B&W and Sepia tiles also respect Filter Amount; manual exposure,
        // warmth, contrast and other tools remain independent of this value.
        let pre_look = (r, g, b);
        if recipe.black_white {
            let y = rgb_luma(r, g, b).clamp(0.0, 1.0);
            r = y;
            g = y;
            b = y;
        }
        if recipe.sepia {
            // Photographic sepia is a toned monochrome print, not a full-strength
            // RGB matrix. Preserve luminance, then add a restrained warm tint.
            let y = rgb_luma(r, g, b).clamp(0.0, 1.0);
            let strength = 0.75 * (1.0 - 0.20 * (2.0 * y - 1.0).abs());
            r = y * (1.0 + 0.080 * strength);
            g = y * (1.0 - 0.006 * strength);
            b = y * (1.0 - 0.180 * strength);
        }
        if (recipe.black_white || recipe.sepia) && filter_amount < 1.0 {
            r = pre_look.0 + (r - pre_look.0) * filter_amount;
            g = pre_look.1 + (g - pre_look.1) * filter_amount;
            b = pre_look.2 + (b - pre_look.2) * filter_amount;
        }
        if let Some(grading) = &grading {
            [r, g, b] = grading.apply([r, g, b]);
        }
        pixel.copy_from_slice(&[T::from_unit(r), T::from_unit(g), T::from_unit(b), alpha]);
    });
    if std::env::var_os("PICASA_TRACE").is_some() {
        eprintln!(
            "PIC_EDIT_EFFECT op=tone_map dimensions={}x{} elapsed_ms={:.3}",
            image.width(),
            image.height(),
            tone_map_started.elapsed().as_secs_f64() * 1000.0,
        );
    }
    if cancelled() {
        return None;
    }

    let clarity_started = std::time::Instant::now();
    if recipe.clarity.abs() > 0.001 && image.width() > 2 && image.height() > 2 {
        apply_clarity(&mut image, recipe.clarity);
    }
    if std::env::var_os("PICASA_TRACE").is_some() {
        eprintln!(
            "PIC_EDIT_EFFECT op=clarity dimensions={}x{} elapsed_ms={:.3} amount={:.3} enabled={}",
            image.width(),
            image.height(),
            clarity_started.elapsed().as_secs_f64() * 1000.0,
            recipe.clarity,
            recipe.clarity.abs() > 0.001,
        );
    }
    if cancelled() {
        return None;
    }

    for stage in super::detail::stages(&super::adjustments::Values::of(recipe)) {
        if image.width() <= 2 || image.height() <= 2 {
            break;
        }
        let stage_started = std::time::Instant::now();
        match stage {
            DetailStage::ColourNoise => {
                super::detail::reduce_colour_noise(&mut image, recipe.colour_noise, scale);
            }
            DetailStage::Dehaze => super::detail::apply_dehaze(&mut image, recipe.dehaze),
            DetailStage::Texture => {
                super::detail::apply_texture(&mut image, recipe.texture, scale);
            }
            DetailStage::Smooth => smooth_detail(&mut image, recipe.smooth, scale),
        }
        if std::env::var_os("PICASA_TRACE").is_some() {
            eprintln!(
                "PIC_EDIT_EFFECT op={stage:?} dimensions={}x{} elapsed_ms={:.3}",
                image.width(),
                image.height(),
                stage_started.elapsed().as_secs_f64() * 1000.0,
            );
        }
        if cancelled() {
            return None;
        }
    }

    if recipe.sharpen > 0.001 && image.width() > 2 && image.height() > 2 {
        let sharpen_started = std::time::Instant::now();
        // Unsharp masking is linear: sigma in output pixels = sigma in source
        // pixels × scale gives the same boost at every photo frequency.
        sharpen_unsharp(&mut image, 1.1 * scale, recipe.sharpen * 1.6);
        if std::env::var_os("PICASA_TRACE").is_some() {
            eprintln!(
                "PIC_EDIT_EFFECT op=sharpen dimensions={}x{} elapsed_ms={:.3} amount={:.3}",
                image.width(),
                image.height(),
                sharpen_started.elapsed().as_secs_f64() * 1000.0,
                recipe.sharpen,
            );
        }
    }
    if cancelled() {
        return None;
    }
    let grain_started = std::time::Instant::now();
    if recipe.grain > 0.001 {
        filters::apply_grain(
            &mut image,
            recipe.grain * 0.24 * filters::grain_scale(scale),
        );
    }
    if recipe.vignette.abs() > 0.001 {
        apply_vignette(&mut image, recipe.vignette);
    }
    if std::env::var_os("PICASA_TRACE").is_some() {
        eprintln!(
            "PIC_EDIT_EFFECT op=grain dimensions={}x{} apply_ms={:.3} amount={:.3} enabled={}",
            image.width(),
            image.height(),
            grain_started.elapsed().as_secs_f64() * 1000.0,
            recipe.grain,
            recipe.grain > 0.001,
        );
        eprintln!(
            "PIC_EDIT_EFFECT op=tone_total dimensions={}x{} elapsed_ms={:.3}",
            image.width(),
            image.height(),
            tone_started.elapsed().as_secs_f64() * 1000.0,
        );
    }
    if cancelled() {
        return None;
    }
    Some(image)
}

/// Smooth transition between tonal regions (no abrupt masks or banding).
fn smoothstep(low: f32, high: f32, y: f32) -> f32 {
    let t = ((y - low) / (high - low)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// Parametric masked gamma curves preserve black/white anchors and keep
/// exposure/fill/shadows/highlights distinct; no broad additive RGB wash.
fn map_tone_regions(luma: f32, recipe: &EditRecipe, exposure: f32) -> f32 {
    let y = luma.clamp(0.0, 1.0);
    use super::tone::*;
    let fill = y.powf(2.0_f32.powf(-recipe.fill_light * FILL_GAIN));
    let shadows = y.powf(2.0_f32.powf(-recipe.shadows * SHADOWS_GAIN));
    let highlights =
        1.0 - (1.0 - y).powf(2.0_f32.powf(recipe.highlights.max(0.0) * HIGHLIGHTS_GAIN));

    let fill_mask = 1.0 - smoothstep(FILL_MASK.0, FILL_MASK.1, y);
    let shadow_mask = 1.0 - smoothstep(SHADOWS_MASK.0, SHADOWS_MASK.1, y);
    let highlight_mask = smoothstep(HIGHLIGHTS_MASK.0, HIGHLIGHTS_MASK.1, y);
    let lifted = (y
        + (fill - y) * fill_mask * FILL_WEIGHT
        + (shadows - y) * shadow_mask * SHADOWS_WEIGHT
        + (highlights - y) * highlight_mask * HIGHLIGHTS_WEIGHT)
        .clamp(0.0, 1.0);
    if recipe.highlights < 0.0 {
        // After the lifts, or a lifted midtone would pass the lowered tones.
        recovered_highlights(lifted + (luma - y), -recipe.highlights, exposure)
    } else {
        lifted
    }
}

/// Normalised 1-D Gaussian taps (radius = ceil(3 sigma)).
fn gaussian_taps(sigma: f32) -> Vec<f32> {
    let radius = (sigma * 3.0).ceil().max(1.0) as usize;
    let mut taps: Vec<f32> = (0..=2 * radius)
        .map(|i| {
            let d = i as f32 - radius as f32;
            (-(d * d) / (2.0 * sigma * sigma)).exp()
        })
        .collect();
    let sum: f32 = taps.iter().sum();
    taps.iter_mut().for_each(|t| *t /= sum);
    taps
}

/// Unsharp mask with a separable Gaussian, done in two parallel row passes.
/// Pass 1 blurs horizontally into a scratch buffer; pass 2 blurs vertically
/// and writes the sharpened pixel straight back. Both passes run in parallel,
/// and alpha is left untouched.
fn sharpen_unsharp<T: ToneSample>(image: &mut ToneImage<T>, sigma: f32, amount: f32)
where
    Rgba<T>: image::Pixel<Subpixel = T>,
{
    let (w, h) = (image.width() as usize, image.height() as usize);
    let stride = w * 4;
    let taps = gaussian_taps(sigma);
    let r = taps.len() / 2;
    let mut scratch = vec![T::from_unit(0.0); stride * h];

    image
        .as_raw()
        .par_chunks(stride)
        .zip(scratch.par_chunks_mut(stride))
        .for_each_init(
            || vec![0f32; stride],
            |acc, (src, dst)| {
                acc.fill(0.0);
                let interior = r..w.saturating_sub(r);
                if !interior.is_empty() {
                    let (lo, hi) = (interior.start * 4, interior.end * 4);
                    for (j, &t) in taps.iter().enumerate() {
                        let start = lo + j * 4 - r * 4;
                        let s = &src[start..start + (hi - lo)];
                        for (a, &v) in acc[lo..hi].iter_mut().zip(s) {
                            *a += t * v.byte_scale();
                        }
                    }
                }
                for x in (0..r.min(w)).chain(w.saturating_sub(r).max(r)..w) {
                    for c in 0..3 {
                        let mut sum = 0.0;
                        for (j, &t) in taps.iter().enumerate() {
                            let sx = (x + j).saturating_sub(r).min(w - 1);
                            sum += t * src[sx * 4 + c].byte_scale();
                        }
                        acc[x * 4 + c] = sum;
                    }
                }
                for (i, (d, &a)) in dst.iter_mut().zip(acc.iter()).enumerate() {
                    *d = if i % 4 == 3 {
                        src[i]
                    } else {
                        T::from_byte_scale(a)
                    };
                }
            },
        );

    image
        .as_mut()
        .par_chunks_mut(stride)
        .enumerate()
        .for_each_init(
            || vec![0f32; stride],
            |acc, (y, row)| {
                acc.fill(0.0);
                for (j, &t) in taps.iter().enumerate() {
                    let sy = (y + j).saturating_sub(r).min(h - 1);
                    let s = &scratch[sy * stride..(sy + 1) * stride];
                    for (a, &v) in acc.iter_mut().zip(s) {
                        *a += t * v.byte_scale();
                    }
                }
                for (i, (p, &soft)) in row.iter_mut().zip(acc.iter()).enumerate() {
                    if i % 4 == 3 {
                        continue;
                    }
                    let original = p.byte_scale();
                    *p = T::from_byte_scale(original + (original - soft) * amount);
                }
            },
        );
}

/// Separable Gaussian blur of a single f32 plane, parallel by row.
fn blur_plane(plane: &mut Vec<f32>, w: usize, h: usize, sigma: f32) {
    let taps = gaussian_taps(sigma);
    let r = taps.len() / 2;
    let mut tmp = vec![0f32; w * h];
    plane
        .par_chunks(w)
        .zip(tmp.par_chunks_mut(w))
        .for_each(|(src, dst)| {
            let interior = r..w.saturating_sub(r);
            if !interior.is_empty() {
                let (lo, hi) = (interior.start, interior.end);
                dst[lo..hi].fill(0.0);
                for (j, &t) in taps.iter().enumerate() {
                    let s = &src[j..j + (hi - lo)];
                    for (d, &v) in dst[lo..hi].iter_mut().zip(s) {
                        *d += t * v;
                    }
                }
            }
            for x in (0..r.min(w)).chain(w.saturating_sub(r).max(r)..w) {
                let mut sum = 0.0;
                for (j, &t) in taps.iter().enumerate() {
                    sum += t * src[(x + j).saturating_sub(r).min(w - 1)];
                }
                dst[x] = sum;
            }
        });
    plane.par_chunks_mut(w).enumerate().for_each(|(y, out)| {
        out.fill(0.0);
        for (j, &t) in taps.iter().enumerate() {
            let sy = (y + j).saturating_sub(r).min(h - 1);
            for (o, &v) in out.iter_mut().zip(&tmp[sy * w..(sy + 1) * w]) {
                *o += t * v;
            }
        }
    });
}

/// Clarity is a broad local-contrast boost in luminance only, strongest in
/// midtones. The local-average map is built at <=1200 px (box-averaged
/// straight from the source in parallel), blurred there, and sampled
/// bilinearly inside the final per-pixel pass, so nothing full-size is
/// allocated, resized or processed single-threaded.
fn apply_clarity<T: ToneSample>(image: &mut ToneImage<T>, amount: f32)
where
    Rgba<T>: image::Pixel<Subpixel = T>,
{
    let (width, height) = image.dimensions();
    if width < 3 || height < 3 {
        return;
    }
    let (w, h) = (width as usize, height as usize);
    let stride = w * 4;
    let downsample = (width.max(height) as f32 / 1200.0).max(1.0);
    let sw = ((width as f32 / downsample).round() as usize).max(1);
    let sh = ((height as f32 / downsample).round() as usize).max(1);

    // 1. Box-average luma (0..255 scale) into the small map.
    let mut small = vec![0f32; sw * sh];
    {
        let raw = image.as_raw();
        small.par_chunks_mut(sw).enumerate().for_each(|(sy, out)| {
            let y0 = sy * h / sh;
            let y1 = (((sy + 1) * h / sh).max(y0 + 1)).min(h);
            for (sx, o) in out.iter_mut().enumerate() {
                let x0 = sx * w / sw;
                let x1 = (((sx + 1) * w / sw).max(x0 + 1)).min(w);
                let mut sum = 0.0f64;
                for y in y0..y1 {
                    let row = &raw[y * stride + x0 * 4..y * stride + x1 * 4];
                    for p in row.chunks_exact(4) {
                        sum += 54.0 * p[0].byte_scale() as f64
                            + 183.0 * p[1].byte_scale() as f64
                            + 19.0 * p[2].byte_scale() as f64;
                    }
                }
                *o = sum as f32 / (256.0 * ((y1 - y0) * (x1 - x0)) as f32);
            }
        });
    }

    // 2. Blur the small map.
    let sigma = (sw.min(sh) as f32 * 0.008).clamp(1.5, 20.0);
    blur_plane(&mut small, sw, sh, sigma);

    // 3. Bilinear-sample the blurred map while applying local contrast.
    let sample_axis = |len: usize, small_len: usize| -> Vec<(usize, usize, f32)> {
        let scale = small_len as f32 / len as f32;
        (0..len)
            .map(|i| {
                let s = ((i as f32 + 0.5) * scale - 0.5).clamp(0.0, (small_len - 1) as f32);
                let i0 = s as usize;
                (i0, (i0 + 1).min(small_len - 1), s - i0 as f32)
            })
            .collect()
    };
    let xs = sample_axis(w, sw);
    let ys = sample_axis(h, sh);
    image
        .as_mut()
        .par_chunks_mut(stride)
        .enumerate()
        .for_each(|(y, row)| {
            let (y0, y1, fy) = ys[y];
            let (r0, r1) = (
                &small[y0 * sw..(y0 + 1) * sw],
                &small[y1 * sw..(y1 + 1) * sw],
            );
            for (p, &(x0, x1, fx)) in row.chunks_exact_mut(4).zip(xs.iter()) {
                if p[3].byte_scale() == 0.0 {
                    continue;
                }
                let top = r0[x0] + (r0[x1] - r0[x0]) * fx;
                let bottom = r1[x0] + (r1[x1] - r1[x0]) * fx;
                let local_y = (top + (bottom - top) * fy) / 255.0;
                let y = rgb_luma(p[0].byte_scale(), p[1].byte_scale(), p[2].byte_scale()) / 255.0;
                let midtones = (4.0 * y * (1.0 - y)).clamp(0.0, 1.0);
                let detail = (y - local_y).clamp(-0.24, 0.24);
                let target = (y + detail * midtones * amount * 1.85).clamp(0.0, 1.0);
                let gain = (target / y.max(0.01)).clamp(0.25, 3.0);
                for channel in &mut p[0..3] {
                    *channel = T::from_byte_scale(channel.byte_scale() * gain);
                }
            }
        });
}

/// Edge-aware 5x5 colour average for fine texture. Alpha and strong borders
/// are preserved, and amount zero takes the unmodified fast path.
fn smooth_detail<T: ToneSample>(image: &mut ToneImage<T>, amount: f32, scale: f32)
where
    Rgba<T>: image::Pixel<Subpixel = T>,
{
    // The 5×5 window spans 2 source pixels each way; at a smaller scale it
    // spans fewer output pixels, and below half size none.
    let radius = if scale >= 1.0 {
        2
    } else {
        (2.0 * scale).floor() as usize
    };
    if radius == 0 {
        return;
    }
    let distance_scale = scale * scale;
    let (width, height) = (image.width() as usize, image.height() as usize);
    let source = image.as_raw().clone();
    let row_bytes = width * 4;
    // Make the middle of the control useful without making the final step jump.
    let strength = 1.0 - (1.0 - amount).powi(2);
    image
        .as_mut()
        .par_chunks_mut(row_bytes)
        .enumerate()
        .for_each(|(y, row)| {
            for (x, pixel) in row.chunks_exact_mut(4).enumerate() {
                if pixel[3].byte_scale() < 16.0 {
                    continue;
                }
                let center = rgb_luma(
                    pixel[0].byte_scale(),
                    pixel[1].byte_scale(),
                    pixel[2].byte_scale(),
                );
                let mut sum = [
                    pixel[0].byte_scale(),
                    pixel[1].byte_scale(),
                    pixel[2].byte_scale(),
                ];
                let mut total = 1.0_f32;
                for ny in y.saturating_sub(radius)..=(y + radius).min(height - 1) {
                    for nx in x.saturating_sub(radius)..=(x + radius).min(width - 1) {
                        if nx == x && ny == y {
                            continue;
                        }
                        let offset = ny * row_bytes + nx * 4;
                        let other = &source[offset..offset + 4];
                        if other[3].byte_scale() < 16.0 {
                            continue;
                        }
                        let difference = (center
                            - rgb_luma(
                                other[0].byte_scale(),
                                other[1].byte_scale(),
                                other[2].byte_scale(),
                            ))
                        .abs();
                        let range = difference / 32.0;
                        let edge = 1.0 / (1.0 + range * range * range * range);
                        let dx = nx.abs_diff(x) as f32;
                        let dy = ny.abs_diff(y) as f32;
                        let spatial = 1.0 / (1.0 + (dx * dx + dy * dy) / distance_scale);
                        let weight = spatial * edge;
                        for channel in 0..3 {
                            sum[channel] += other[channel].byte_scale() * weight;
                        }
                        total += weight;
                    }
                }
                for channel in 0..3 {
                    let averaged = sum[channel] / total;
                    pixel[channel] = T::from_byte_scale(
                        pixel[channel].byte_scale()
                            + (averaged - pixel[channel].byte_scale()) * strength,
                    );
                }
            }
        });
}

/// Radial edge shading in cropped output coordinates, after all tone/detail
/// operations so the visible photo edges determine the falloff.
fn apply_vignette<T: ToneSample>(image: &mut ToneImage<T>, amount: f32)
where
    Rgba<T>: image::Pixel<Subpixel = T>,
{
    let (width, height) = (image.width() as usize, image.height() as usize);
    let row_bytes = width * 4;
    image
        .as_mut()
        .par_chunks_mut(row_bytes)
        .enumerate()
        .for_each(|(y, row)| {
            let dy = (y as f32 + 0.5) * 2.0 / height as f32 - 1.0;
            for (x, pixel) in row.chunks_exact_mut(4).enumerate() {
                if pixel[3].byte_scale() < 16.0 {
                    continue;
                }
                let dx = (x as f32 + 0.5) * 2.0 / width as f32 - 1.0;
                let mask = smoothstep(0.15, 1.65, dx * dx + dy * dy);
                for channel in &mut pixel[..3] {
                    let value = channel.byte_scale();
                    let adjusted = if amount >= 0.0 {
                        value * (1.0 - amount * 0.7 * mask)
                    } else {
                        value + (255.0 - value) * (-amount * 0.5 * mask)
                    };
                    *channel = T::from_byte_scale(adjusted);
                }
            }
        });
}

pub(super) fn rgb_luma(r: f32, g: f32, b: f32) -> f32 {
    0.2126 * r + 0.7152 * g + 0.0722 * b
}

fn apply_contrast_curve(value: f32, contrast: f32) -> f32 {
    let x = value.clamp(0.0, 1.0);
    // Keep the visible slider range expressive without letting +1.0 collapse
    // ordinary near-black/near-white detail to pure clipping.
    let amount = contrast.clamp(-1.0, 1.0) * super::tone::CONTRAST_STRENGTH;
    // Smooth S-curve with fixed black, midpoint and white anchors. Positive
    // values deepen shadows and lift highlights; negative values compress them.
    let curve = 4.0 * (x - 0.5) * x * (1.0 - x);
    (x + amount * curve).clamp(0.0, 1.0)
}

fn apply_auto_color<T: ToneSample>(image: &mut ToneImage<T>)
where
    Rgba<T>: image::Pixel<Subpixel = T>,
{
    if let Some(gains) = auto_color_gains(image) {
        balance_colour(image, gains);
    }
}

/// Auto Colour reads every n-th pixel of the photo, row after row.
fn auto_color_step(width: u32, height: u32) -> usize {
    ((width as u64 * height as u64) / 200_000).max(1) as usize
}

/// `None`: leave the photo as it is.
fn auto_color_gains<T: ToneSample>(image: &ToneImage<T>) -> Option<[f64; 3]>
where
    Rgba<T>: image::Pixel<Subpixel = T>,
{
    // Estimate a restrained neutral correction from low-chroma midtones only.
    // Sampling saturated scenery/skin would mistake intentional colour for a
    // cast; when the photo has no reliable neutrals, leave it untouched.
    let mut sums = [0.0_f64; 3];
    let mut count = 0.0_f64;
    let step = auto_color_step(image.width(), image.height());
    for pixel in image.pixels().step_by(step) {
        if pixel[3].byte_scale() < 16.0 {
            continue;
        }
        let [r, g, b] = [
            pixel[0].byte_scale() as f64,
            pixel[1].byte_scale() as f64,
            pixel[2].byte_scale() as f64,
        ];
        let luma = (0.2126 * r + 0.7152 * g + 0.0722 * b) / 255.0;
        if !(0.07..=0.93).contains(&luma) {
            continue;
        }
        let chroma = (r.max(g).max(b) - r.min(g).min(b)) / r.max(g).max(b).max(1.0);
        if chroma > 0.32 {
            continue;
        }
        let weight = (1.0 - chroma / 0.32).powi(2);
        sums[0] += r * weight;
        sums[1] += g * weight;
        sums[2] += b * weight;
        count += weight;
    }
    if count < 0.5 {
        if std::env::var_os("PICASA_TRACE").is_some() {
            eprintln!("PIC_EDIT_AUTO color skipped=no_neutral_samples samples={count:.1}");
        }
        return None;
    }

    let means = [sums[0] / count, sums[1] / count, sums[2] / count];
    let neutral = 0.2126 * means[0] + 0.7152 * means[1] + 0.0722 * means[2];
    let gains = [
        (neutral / means[0].max(1.0)).clamp(AUTO_COLOR_GAIN.0, AUTO_COLOR_GAIN.1),
        (neutral / means[1].max(1.0)).clamp(AUTO_COLOR_GAIN.0, AUTO_COLOR_GAIN.1),
        (neutral / means[2].max(1.0)).clamp(AUTO_COLOR_GAIN.0, AUTO_COLOR_GAIN.1),
    ];
    if std::env::var_os("PICASA_TRACE").is_some() {
        eprintln!(
            "PIC_EDIT_AUTO color samples={count:.1} gains={:.3},{:.3},{:.3}",
            gains[0], gains[1], gains[2],
        );
    }
    Some(gains)
}

fn balance_colour<T: ToneSample>(image: &mut ToneImage<T>, gains: [f64; 3])
where
    Rgba<T>: image::Pixel<Subpixel = T>,
{
    image.as_mut().par_chunks_mut(4).for_each(|pixel| {
        if pixel[3].byte_scale() < 16.0 {
            return;
        }
        for c in 0..3 {
            pixel[c] = T::from_byte_scale((pixel[c].byte_scale() as f64 * gains[c]) as f32);
        }
    });
}

fn apply_auto_contrast<T: ToneSample>(image: &mut ToneImage<T>)
where
    Rgba<T>: image::Pixel<Subpixel = T>,
{
    if let Some(plan) = auto_contrast_plan(image) {
        stretch_contrast(image, plan);
    }
}

/// The gain and the luminance it turns about, from the pixels Auto
/// Brightness reads too. `None`: leave the photo as it is.
fn auto_contrast_plan<T: ToneSample>(image: &ToneImage<T>) -> Option<(f32, f32)>
where
    Rgba<T>: image::Pixel<Subpixel = T>,
{
    let mut histogram = [0u64; 256];
    let step = auto_brightness_step(image.width(), image.height());
    let mut samples = 0u64;
    for pixel in image.pixels().step_by(step) {
        if pixel[3].byte_scale() < 16.0 {
            continue;
        }
        let bucket = rgb_luma(
            pixel[0].byte_scale(),
            pixel[1].byte_scale(),
            pixel[2].byte_scale(),
        )
        .round()
        .clamp(0.0, 255.0) as usize;
        histogram[bucket] += 1;
        samples += 1;
    }
    if samples < 4 {
        if std::env::var_os("PICASA_TRACE").is_some() {
            eprintln!("PIC_EDIT_AUTO contrast skipped=too_few_samples samples={samples}");
        }
        return None;
    }

    // Robust percentile bounds: small specular reflections and individual
    // dark pixels must not decide the whole photo's black/white points.
    let clip = if samples >= 100 {
        ((samples as f64 * 0.01).round() as u64).max(1)
    } else {
        0
    };
    let mut total = 0u64;
    let mut low = 0usize;
    for (i, count) in histogram.iter().enumerate() {
        total += *count;
        if total > clip {
            low = i;
            break;
        }
    }
    total = 0;
    let mut high = 255usize;
    for (i, count) in histogram.iter().enumerate().rev() {
        total += *count;
        if total > clip {
            high = i;
            break;
        }
    }
    if high <= low + 6 {
        if std::env::var_os("PICASA_TRACE").is_some() {
            eprintln!("PIC_EDIT_AUTO contrast skipped=narrow_range low={low} high={high}");
        }
        return None;
    }
    let low = low as f32 / 255.0;
    let high = high as f32 / 255.0;
    let span = high - low;
    // Protect compressed-histogram/low-light photographs from a huge global
    // stretch. Anchor the contrast about scene luminance rather than forcing
    // arbitrary percentile samples all the way to pure black or white.
    let contrast = (0.95 / span).clamp(1.12, 3.2);
    let pivot = (low + high) * 0.5;
    if std::env::var_os("PICASA_TRACE").is_some() {
        eprintln!(
            "PIC_EDIT_AUTO contrast samples={samples} low={low:.3} high={high:.3} gain={contrast:.3}",
        );
    }
    Some((contrast, pivot))
}

fn stretch_contrast<T: ToneSample>(image: &mut ToneImage<T>, (contrast, pivot): (f32, f32))
where
    Rgba<T>: image::Pixel<Subpixel = T>,
{
    image.as_mut().par_chunks_mut(4).for_each(|pixel| {
        if pixel[3].byte_scale() < 16.0 {
            return;
        }
        let y = rgb_luma(
            pixel[0].byte_scale(),
            pixel[1].byte_scale(),
            pixel[2].byte_scale(),
        ) / 255.0;
        if y <= 0.0001 {
            return;
        }
        let stretched =
            ((y - pivot) * contrast + pivot).clamp(AUTO_CONTRAST_RANGE.0, AUTO_CONTRAST_RANGE.1);
        let corrected = y + (stretched - y) * 0.75;
        // Scale luminance uniformly to retain hue/chroma as far as possible,
        // rather than adding an RGB offset that desaturates colour.
        let gain = (corrected / y).clamp(0.2, 3.0);
        for c in 0..3 {
            pixel[c] = T::from_byte_scale(pixel[c].byte_scale() * gain);
        }
    });
}

/// Auto Brightness for one photo: a gamma, and the luminance range over which
/// it fades out (`None`: the whole range).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct AutoBrightness {
    pub(super) gamma: f32,
    pub(super) shadow_range: Option<(f32, f32)>,
}

/// Auto Brightness reads every n-th pixel of the photo, row after row.
pub(super) fn auto_brightness_step(width: u32, height: u32) -> usize {
    ((width as u64 * height as u64) / 250_000).max(1) as usize
}

/// `pixels` are the sampled pixels on the 0–255 scale. `None`: leave the
/// photo as it is.
pub(super) fn auto_brightness_plan(
    pixels: impl Iterator<Item = [f32; 4]>,
) -> Option<AutoBrightness> {
    let mut histogram = [0u64; 256];
    let mut samples = 0u64;
    for [r, g, b, alpha] in pixels {
        if alpha < 16.0 {
            continue;
        }
        let bucket = rgb_luma(r, g, b).round().clamp(0.0, 255.0) as usize;
        histogram[bucket] += 1;
        samples += 1;
    }
    if samples < 4 {
        return None;
    }
    let mut cumulative = 0u64;
    let mut shadow = 0usize;
    let mut median = 0usize;
    let mut found_shadow = false;
    for (bucket, count) in histogram.iter().enumerate() {
        cumulative += count;
        if !found_shadow && cumulative > samples / 10 {
            shadow = bucket;
            found_shadow = true;
        }
        if cumulative > samples / 2 {
            median = bucket;
            break;
        }
    }
    let shadow = shadow as f32 / 255.0;
    let median = median as f32 / 255.0;
    let (gamma, shadow_range) = if (0.02..0.42).contains(&shadow) && median < 0.82 {
        // Recover underexposed shadows without pushing ordinary midtones
        // toward 0.87 as the old whole-frame gamma curve did.
        (
            // The earlier 0.4 floor produced 2–3× luma gains in normal
            // shadows on older/high-ISO Nikon RAWs. In DSC_8437.NEF that
            // magnified chroma noise and skin detail into false-colour specks.
            // Use a restrained gamma; never force midtones toward 87% white.
            (0.87_f32.ln() / median.max(0.02).ln()).clamp(0.70, 1.0),
            Some((0.22, 0.35)),
        )
    } else if median >= 0.82 && (0.02..0.72).contains(&shadow) {
        // Even a bright wall can make the whole image look fine by its
        // median while the subject sits in dull midtones.
        (
            (0.68_f32.ln() / shadow.ln()).clamp(0.55, 1.0),
            Some((0.42, 0.86)),
        )
    } else if shadow > 0.68 && median > 0.72 && median < 0.98 {
        ((0.60_f32.ln() / median.ln()).clamp(1.0, 2.4), None)
    } else {
        if std::env::var_os("PICASA_TRACE").is_some() {
            eprintln!("PIC_EDIT_AUTO brightness skipped=balanced shadow={shadow:.3} median={median:.3} samples={samples}");
        }
        return None;
    };
    if std::env::var_os("PICASA_TRACE").is_some() {
        eprintln!(
            "PIC_EDIT_AUTO brightness shadow={shadow:.3} median={median:.3} gamma={gamma:.3} shadows_only={} samples={samples}",
            shadow_range.is_some()
        );
    }
    Some(AutoBrightness {
        gamma,
        shadow_range,
    })
}

/// Lift underexposed frames, or just their shadows when the background is
/// already bright. The lower decile finds dark detail and the median decides
/// whether the rest of the frame needs brightening too.
/// `autoBrightened` in `live_gpu` is the shader's copy of the pixel part.
/// Returns what it did.
fn apply_auto_brightness<T: ToneSample>(image: &mut ToneImage<T>) -> Option<AutoBrightness>
where
    Rgba<T>: image::Pixel<Subpixel = T>,
{
    let plan = auto_brightness_of(image)?;
    brighten(image, plan);
    Some(plan)
}

fn auto_brightness_of<T: ToneSample>(image: &ToneImage<T>) -> Option<AutoBrightness>
where
    Rgba<T>: image::Pixel<Subpixel = T>,
{
    let step = auto_brightness_step(image.width(), image.height());
    let sampled = image
        .pixels()
        .step_by(step)
        .map(|pixel| pixel.0.map(|channel| channel.byte_scale()));
    auto_brightness_plan(sampled)
}

fn brighten<T: ToneSample>(image: &mut ToneImage<T>, plan: AutoBrightness)
where
    Rgba<T>: image::Pixel<Subpixel = T>,
{
    let AutoBrightness {
        gamma,
        shadow_range,
    } = plan;
    image.as_mut().par_chunks_mut(4).for_each(|pixel| {
        if pixel[3].byte_scale() < 16.0 {
            return;
        }
        let y = rgb_luma(
            pixel[0].byte_scale(),
            pixel[1].byte_scale(),
            pixel[2].byte_scale(),
        ) / 255.0;
        if y <= 0.0001 {
            return;
        }
        let mapped = y.clamp(0.0, 1.0).powf(gamma);
        let weight = shadow_range
            .map(|(start, end)| 1.0 - smoothstep(start, end, y))
            .unwrap_or(1.0);
        let requested_gain = ((y + (mapped - y) * weight) / y).clamp(0.3, 3.0);
        // A low-luminance histogram can trigger enormous positive boosts
        // on sensor-developed high-ISO RAWs. Bound *only positive* exposure
        // with a smooth shoulder, so the resulting shadow detail stays
        // photographic rather than revealing amplified RGB noise. The
        // negative bright-scene correction is preserved unchanged.
        let gentle_gain = if requested_gain > 1.0 {
            const MAX_SHADOW_LIFT: f32 = 0.60; // asymptotic maximum 1.6x
            1.0 + MAX_SHADOW_LIFT * (1.0 - (-(requested_gain - 1.0) / MAX_SHADOW_LIFT).exp())
        } else {
            requested_gain
        };
        // Keep the existing single-gain chroma/headroom safety rule.
        let gain = auto_brightness_colour_safe_gain(pixel, gentle_gain);
        for channel in &mut pixel[..3] {
            *channel = T::from_byte_scale(channel.byte_scale() * gain);
        }
    });
}

/// A positive Auto Brightness gain can clip an already-near-white red/blue
/// channel even when the pixel's luma suggests a dark shadow. Constrain the
/// positive gain for saturated pixels, preserve a single RGB scalar (hue),
/// and avoid introducing hard clipping in the 8-bit editor intermediate.
fn auto_brightness_colour_safe_gain<T: ToneSample>(pixel: &[T], requested_gain: f32) -> f32 {
    if requested_gain <= 1.0 {
        return requested_gain;
    }
    let max = pixel[0]
        .byte_scale()
        .max(pixel[1].byte_scale())
        .max(pixel[2].byte_scale());
    if max <= 0.0 {
        return requested_gain;
    }
    let min = pixel[0]
        .byte_scale()
        .min(pixel[1].byte_scale())
        .min(pixel[2].byte_scale());
    let chroma = (max - min) / max;
    // The automatic shadow boost remains fully effective for neutral pixels.
    // Very saturated colours get just 10% of the lift, not the aggressive
    // neutral-shadow correction.
    let colour_weight = 1.0 - 0.9 * smoothstep(0.45, 0.85, chroma);
    let lifted = 1.0 + (requested_gain - 1.0) * colour_weight;
    // Preserve existing clipped source channels instead of darkening them.
    lifted.min((253.0 / max).max(1.0))
}

fn rotate_autocrop<T: RenderChannel + 'static>(source: &Channels<T>, angle: f32) -> Channels<T>
where
    image::Rgba<T>: image::Pixel<Subpixel = T>,
{
    if angle.abs() < 0.0001 || source.width() < 2 || source.height() < 2 {
        return source.clone();
    }
    let (output_width, output_height) =
        largest_rotated_rect(source.width() as f32, source.height() as f32, angle);
    let output_width = output_width.floor().max(1.0) as u32;
    let output_height = output_height.floor().max(1.0) as u32;
    let mut output = Channels::<T>::new(output_width, output_height);
    let cos = angle.cos();
    let sin = angle.sin();
    let src_cx = (source.width() as f32 - 1.0) * 0.5;
    let src_cy = (source.height() as f32 - 1.0) * 0.5;
    let dst_cx = (output_width as f32 - 1.0) * 0.5;
    let dst_cy = (output_height as f32 - 1.0) * 0.5;

    let row_bytes = output_width as usize * 4;
    output
        .as_mut()
        .par_chunks_mut(row_bytes)
        .enumerate()
        .for_each(|(y, row)| {
            let y = y as u32;
            for x in 0..output_width {
                let dx = x as f32 - dst_cx;
                let dy = y as f32 - dst_cy;
                let sx = cos * dx + sin * dy + src_cx;
                let sy = -sin * dx + cos * dy + src_cy;
                let pixel = bilinear(source, sx, sy);
                let offset = x as usize * 4;
                row[offset..offset + 4].copy_from_slice(&pixel.0);
            }
        });
    output
}

fn bilinear<T: RenderChannel + 'static>(image: &Channels<T>, x: f32, y: f32) -> Rgba<T>
where
    image::Rgba<T>: image::Pixel<Subpixel = T>,
{
    let max_x = image.width().saturating_sub(1) as f32;
    let max_y = image.height().saturating_sub(1) as f32;
    let x = x.clamp(0.0, max_x);
    let y = y.clamp(0.0, max_y);
    let x0 = x.floor() as u32;
    let y0 = y.floor() as u32;
    let x1 = (x0 + 1).min(image.width() - 1);
    let y1 = (y0 + 1).min(image.height() - 1);
    let tx = x - x0 as f32;
    let ty = y - y0 as f32;
    let p00 = image.get_pixel(x0, y0);
    let p10 = image.get_pixel(x1, y0);
    let p01 = image.get_pixel(x0, y1);
    let p11 = image.get_pixel(x1, y1);
    let mut out = [T::default(); 4];
    for channel in 0..4 {
        let top = p00[channel].to_byte_scale() * (1.0 - tx) + p10[channel].to_byte_scale() * tx;
        let bottom = p01[channel].to_byte_scale() * (1.0 - tx) + p11[channel].to_byte_scale() * tx;
        out[channel] = T::from_byte_scale(top * (1.0 - ty) + bottom * ty);
    }
    Rgba(out)
}

pub(super) fn largest_rotated_rect(width: f32, height: f32, angle: f32) -> (f32, f32) {
    let width = width.abs();
    let height = height.abs();
    if width <= 0.0 || height <= 0.0 {
        return (1.0, 1.0);
    }
    let sin_a = angle.sin().abs();
    let cos_a = angle.cos().abs();
    let width_is_longer = width >= height;
    let side_long = if width_is_longer { width } else { height };
    let side_short = if width_is_longer { height } else { width };
    if side_short <= 2.0 * sin_a * cos_a * side_long || (sin_a - cos_a).abs() < 0.00001 {
        let x = 0.5 * side_short;
        if width_is_longer {
            (x / sin_a.max(0.00001), x / cos_a.max(0.00001))
        } else {
            (x / cos_a.max(0.00001), x / sin_a.max(0.00001))
        }
    } else {
        let cos_2a = cos_a * cos_a - sin_a * sin_a;
        (
            (width * cos_a - height * sin_a) / cos_2a,
            (height * cos_a - width * sin_a) / cos_2a,
        )
    }
}

/// JPEG cannot store an alpha channel. Composite transparent pixels over
/// white rather than discarding their alpha (which makes PNG logos dark).
/// Opaque photo RGB samples remain bit-for-bit unchanged.
fn flatten_jpeg_alpha(image: &RgbaImage) -> image::RgbImage {
    let mut rgb = vec![0u8; image.width() as usize * image.height() as usize * 3];
    rgb.par_chunks_mut(3)
        .zip(image.as_raw().par_chunks(4))
        .for_each(|(out, pixel)| {
            let alpha = u32::from(pixel[3]);
            for channel in 0..3 {
                let foreground = u32::from(pixel[channel]);
                out[channel] = ((foreground * alpha + 255 * (255 - alpha) + 127) / 255) as u8;
            }
        });
    image::RgbImage::from_raw(image.width(), image.height(), rgb)
        .expect("flattened RGB buffer matches the source dimensions")
}

pub fn save_jpeg(image: &RgbaImage, destination: &std::path::Path, quality: u8) -> Result<()> {
    save_jpeg_with_metadata(image, destination, quality, None, None)
}

fn save_jpeg_with_metadata(
    image: &RgbaImage,
    destination: &std::path::Path,
    quality: u8,
    exif: Option<&[u8]>,
    icc: Option<&[u8]>,
) -> Result<()> {
    let rgb = flatten_jpeg_alpha(image);
    // TurboJPEG, which already decodes every JPEG, encodes several times
    // faster than the pure-Rust encoder. Full 4:4:4 chroma, as the
    // previous encoder wrote (measured; its docs say 4:2:2).
    let mut compressor = turbojpeg::Compressor::new()?;
    compressor.set_quality(i32::from(quality.clamp(1, 100)))?;
    compressor.set_subsamp(turbojpeg::Subsamp::None)?;
    let encoded = compressor.compress_to_vec(turbojpeg::Image {
        pixels: rgb.as_raw().as_slice(),
        width: rgb.width() as usize,
        pitch: rgb.width() as usize * 3,
        height: rgb.height() as usize,
        format: turbojpeg::PixelFormat::RGB,
    })?;
    let encoded = insert_jpeg_metadata(encoded, exif, icc)?;
    std::fs::write(destination, encoded)
        .with_context(|| format!("could not write {}", destination.display()))
}

/// Insert EXIF (APP1) and ICC (APP2 chunks) after the JFIF header, in the
/// layout the previous `image` encoder wrote: SOI, APP0, APP1, APP2...
fn insert_jpeg_metadata(
    encoded: Vec<u8>,
    exif: Option<&[u8]>,
    icc: Option<&[u8]>,
) -> Result<Vec<u8>> {
    const MAX_SEGMENT_PAYLOAD: usize = 65533;
    if exif.is_none() && icc.is_none() {
        return Ok(encoded);
    }
    anyhow::ensure!(
        encoded.starts_with(&[0xFF, 0xD8]),
        "JPEG encoder output has no start-of-image marker"
    );
    let mut insert_at = 2;
    if encoded.get(2..4) == Some(&[0xFF, 0xE0]) {
        let length = encoded
            .get(4..6)
            .map(|bytes| usize::from(u16::from_be_bytes([bytes[0], bytes[1]])))
            .context("JPEG encoder output has a truncated JFIF header")?;
        insert_at = 4 + length;
        anyhow::ensure!(
            insert_at <= encoded.len(),
            "JPEG encoder output has a truncated JFIF header"
        );
    }
    let mut segments = Vec::new();
    let mut push_segment = |marker: u8, payload: &[u8]| -> Result<()> {
        anyhow::ensure!(
            payload.len() <= MAX_SEGMENT_PAYLOAD,
            "JPEG metadata segment is too large"
        );
        segments.extend_from_slice(&[0xFF, marker]);
        segments.extend_from_slice(&((payload.len() + 2) as u16).to_be_bytes());
        segments.extend_from_slice(payload);
        Ok(())
    };
    if let Some(exif) = exif.filter(|exif| !exif.is_empty()) {
        let mut payload = b"Exif\0\0".to_vec();
        payload.extend_from_slice(exif);
        push_segment(0xE1, &payload)
            .map_err(|error| anyhow::anyhow!("JPEG EXIF metadata rejected: {error}"))?;
    }
    if let Some(icc) = icc.filter(|icc| !icc.is_empty()) {
        const CHUNK: usize = MAX_SEGMENT_PAYLOAD - 14;
        let count = icc.len().div_ceil(CHUNK);
        anyhow::ensure!(count <= 255, "JPEG ICC profile rejected: profile too large");
        for (index, chunk) in icc.chunks(CHUNK).enumerate() {
            let mut payload = b"ICC_PROFILE\0".to_vec();
            payload.push((index + 1) as u8);
            payload.push(count as u8);
            payload.extend_from_slice(chunk);
            push_segment(0xE2, &payload)?;
        }
    }
    let mut output = Vec::with_capacity(encoded.len() + segments.len());
    output.extend_from_slice(&encoded[..insert_at]);
    output.extend_from_slice(&segments);
    output.extend_from_slice(&encoded[insert_at..]);
    Ok(output)
}

/// Test helper for exports that have no original file metadata.
#[cfg(test)]
pub fn save_export(
    image: &RgbaImage,
    destination: &std::path::Path,
    format: crate::edit::export_batch::ExportFormat,
    quality: u8,
) -> Result<()> {
    save_export_with_metadata(image, destination, format, quality, None)
}

/// Creation date written into the export sRGB profile's header (ICC
/// `dateTimeNumber`: year, month, day, hours, minutes, seconds), so exporting
/// the same photo twice gives byte-identical files.
const EXPORT_PROFILE_DATE: [u16; 6] = [2026, 1, 1, 0, 0, 0];

/// The sRGB ICC profile embedded in exports. lcms2 stamps the current time
/// into the header; replace it with a fixed date. lcms2 leaves the profile
/// ID (an MD5 that would cover the date) zero, meaning "not computed".
fn export_srgb_profile() -> Result<Vec<u8>> {
    let mut icc = lcms2::Profile::new_srgb()
        .icc()
        .map_err(|error| anyhow::anyhow!("could not generate sRGB profile: {error}"))?;
    anyhow::ensure!(icc.len() >= 128, "generated sRGB profile has no ICC header");
    for (index, value) in EXPORT_PROFILE_DATE.iter().enumerate() {
        icc[24 + index * 2..26 + index * 2].copy_from_slice(&value.to_be_bytes());
    }
    Ok(icc)
}

/// Export rendered pixels with rebuilt, orientation-normalized EXIF and an
/// sRGB profile. Never copy a source ICC verbatim: pixels may have been color
/// converted or edited and may no longer be in the source's color space.
pub fn save_export_with_metadata(
    image: &RgbaImage,
    destination: &std::path::Path,
    format: crate::edit::export_batch::ExportFormat,
    quality: u8,
    exif: Option<&[u8]>,
) -> Result<()> {
    use crate::edit::export_batch::ExportFormat;
    use image::ImageEncoder;
    let icc = if exif.is_some() {
        Some(export_srgb_profile()?)
    } else {
        None
    };
    match format {
        ExportFormat::Jpeg => {
            save_jpeg_with_metadata(image, destination, quality, exif, icc.as_deref())
        }
        ExportFormat::Png => {
            let file = std::fs::File::create(destination)
                .with_context(|| format!("could not create {}", destination.display()))?;
            let mut encoder = image::codecs::png::PngEncoder::new(std::io::BufWriter::new(file));
            if let Some(exif) = exif {
                encoder
                    .set_exif_metadata(exif.to_vec())
                    .map_err(|error| anyhow::anyhow!("PNG EXIF rejected: {error}"))?;
            }
            if let Some(icc) = icc {
                encoder
                    .set_icc_profile(icc)
                    .map_err(|error| anyhow::anyhow!("PNG ICC rejected: {error}"))?;
            }
            encoder.write_image(
                image.as_raw(),
                image.width(),
                image.height(),
                image::ExtendedColorType::Rgba8,
            )?;
            Ok(())
        }
        ExportFormat::Webp => {
            let file = std::fs::File::create(destination)
                .with_context(|| format!("could not create {}", destination.display()))?;
            let mut encoder =
                image::codecs::webp::WebPEncoder::new_lossless(std::io::BufWriter::new(file));
            if let Some(exif) = exif {
                encoder
                    .set_exif_metadata(exif.to_vec())
                    .map_err(|error| anyhow::anyhow!("WebP EXIF rejected: {error}"))?;
            }
            if let Some(icc) = icc {
                encoder
                    .set_icc_profile(icc)
                    .map_err(|error| anyhow::anyhow!("WebP ICC rejected: {error}"))?;
            }
            encoder.write_image(
                image.as_raw(),
                image.width(),
                image.height(),
                image::ExtendedColorType::Rgba8,
            )?;
            Ok(())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::edit::filters::FilterPreset;
    use image::DynamicImage;

    #[test]
    fn straighten_reprojects_drawings_between_image_frames() {
        let mut drawings = vec![super::super::model::DrawAnnotation {
            kind: super::super::model::DrawKind::Line,
            points: vec![(0.42, 0.46), (0.58, 0.54)],
            color: 0xff0000ff,
            width: 0.01,
            opacity: 1.0,
            arrow_start: false,
            arrow_end: false,
            filled: false,
            corner: 0.0,
        }];
        let original = drawings.clone();
        remap_drawings_for_straighten(&mut drawings, (1200, 800), CropRect::default(), 0.0, 4.0);
        assert_ne!(drawings[0].points, original[0].points);
        remap_drawings_for_straighten(&mut drawings, (1200, 800), CropRect::default(), 4.0, 0.0);
        for (actual, expected) in drawings[0].points.iter().zip(&original[0].points) {
            assert!(
                (actual.0 - expected.0).abs() < 0.002,
                "x: {actual:?} vs {expected:?}"
            );
            assert!(
                (actual.1 - expected.1).abs() < 0.002,
                "y: {actual:?} vs {expected:?}"
            );
        }
        assert!((drawings[0].width - original[0].width).abs() < 0.0001);
    }

    #[test]
    fn auto_enhance_backlit_foreground_survives_a_bright_median() {
        // A backlit rider with a bright sky and a middle-grey horizon.
        let source = RgbaImage::from_fn(128, 128, |x, y| {
            let level = match y {
                0..=31 => 245,
                32..=95 => 100,
                _ => x as u8 / 3,
            };
            Rgba([level, level, level, 255])
        });
        let recipe = EditRecipe {
            auto_enhance: true,
            ..Default::default()
        };
        let result = apply_recipe(source.clone(), &recipe);
        assert!(result.get_pixel(63, 110)[0] >= 40, "bring out the rider");
        assert_eq!(result.get_pixel(0, 110)[0], 0);
        assert_eq!(result.get_pixel(0, 60)[0], 100);
        assert_eq!(result.get_pixel(0, 10)[0], 245);
        let reopened = EditRecipe::decode(&recipe.encode());
        assert_eq!(result, apply_recipe(source.clone(), &reopened));
        let old = EditRecipe::decode("v=1|autoenhance=1|rawproc=2");
        assert_eq!(apply_recipe(source.clone(), &old), source);
    }

    #[test]
    fn auto_enhance_recovers_a_low_light_scene_without_changing_dimensions() {
        let source = RgbaImage::from_pixel(96, 72, Rgba([28, 31, 34, 255]));
        let mut recipe = EditRecipe::default();
        recipe.auto_enhance = true;
        let enhanced = apply_tone(source.clone(), &recipe);
        assert_eq!(
            (enhanced.width(), enhanced.height()),
            (source.width(), source.height())
        );
        assert!(enhanced.get_pixel(48, 36)[1] >= source.get_pixel(48, 36)[1] + 20);
        assert!(!recipe.auto_color && !recipe.auto_contrast && !recipe.auto_brightness);
    }

    #[test]
    fn auto_enhance_limits_lift_on_a_dim_portrait() {
        let source = RgbaImage::from_fn(128, 128, |x, y| {
            let dx = x as i32 - 64;
            let dy = y as i32 - 60;
            if dx * dx * 2 + dy * dy < 34 * 34 {
                Rgba([88, 59, 47, 255])
            } else {
                Rgba([18, 18, 20, 255])
            }
        });
        let before = *source.get_pixel(64, 60);
        let mut recipe = EditRecipe::default();
        recipe.auto_enhance = true;
        let enhanced = apply_tone(source, &recipe);
        let after = enhanced.get_pixel(64, 60);
        let luma =
            |rgb: &[u8]| 0.2126 * rgb[0] as f32 + 0.7152 * rgb[1] as f32 + 0.0722 * rgb[2] as f32;
        assert!(
            luma(&after.0) > luma(&before.0) * 1.05,
            "Auto Enhance should still recover portrait shadows"
        );
        assert!(
            luma(&after.0) <= luma(&before.0) * 1.25,
            "portrait skin luminance rose from {:.1} to {:.1}",
            luma(&before.0),
            luma(&after.0)
        );
    }

    #[test]
    fn export_refuses_to_silently_omit_a_missing_visible_logo() {
        let mut recipe = EditRecipe::default();
        recipe
            .overlays
            .push(super::super::model::OverlaySpec::new_centered(
                "nonexistent-pic-overlay-unique-test-asset",
            ));
        let error = render_for_export("/unused-original.jpg", 0, &recipe.encode(), 120, 80, 0)
            .unwrap_err()
            .to_string();
        assert!(error.contains("required image overlay asset"), "{error}");

        // A deliberately hidden overlay is not part of the exported recipe.
        recipe.overlays[0].visible = false;
        let hidden_error =
            render_for_export("/unused-original.jpg", 0, &recipe.encode(), 120, 80, 0)
                .unwrap_err()
                .to_string();
        assert!(!hidden_error.contains("required image overlay asset"));
    }

    #[test]
    fn a_non_raw_edit_base_never_takes_the_raw_stage() {
        let path = std::env::temp_dir().join(format!(
            "pic-edit-base-{}-{}.png",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos(),
        ));
        DynamicImage::ImageRgba8(RgbaImage::from_pixel(40, 30, Rgba([90, 120, 150, 255])))
            .save(&path)
            .unwrap();
        // A Scene2 recipe can only reach a JPEG by mistake; its exposure
        // must still act, through the display stages.
        let recipe = EditRecipe {
            exposure: 0.5,
            raw_process: crate::develop::RawProcess::Scene2,
            ..EditRecipe::default()
        };
        let base =
            decode_edit_base(path.to_str().unwrap(), 0, &recipe, u32::MAX, u32::MAX).unwrap();
        std::fs::remove_file(path).ok();
        assert!(!base.raw_stage_applied);
        assert_eq!(base.image.dimensions(), (40, 30));
        assert_eq!(base.display_recipe(&recipe).exposure, 0.5);
    }

    #[test]
    fn library_quarter_turn_export_keeps_full_native_resolution() {
        let path = std::env::temp_dir().join(format!(
            "pic-export-rotation-{}-{}.png",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos(),
        ));
        let source = RgbaImage::from_fn(120, 80, |x, y| {
            Rgba([(x * 2) as u8, (y * 3) as u8, (x ^ y) as u8, 255])
        });
        DynamicImage::ImageRgba8(source.clone())
            .save(&path)
            .unwrap();
        for rotation in [90, 180, 270] {
            let output =
                render_for_export(path.to_str().unwrap(), rotation, "", 120, 80, 0).unwrap();
            let expected = apply_library_rotation(source.clone(), rotation);
            assert_eq!(
                output.dimensions(),
                expected.dimensions(),
                "library rotation {rotation} downsampled the original"
            );
            assert_eq!(
                output, expected,
                "library rotation {rotation} changed decoded source pixels"
            );
        }
        std::fs::remove_file(path).ok();
    }

    #[test]
    fn full_resolution_export_rasterizes_draw_annotations() {
        let path = std::env::temp_dir().join(format!(
            "pic-export-draw-{}-{}.png",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos(),
        ));
        let source = RgbaImage::from_pixel(160, 100, Rgba([20, 30, 40, 255]));
        DynamicImage::ImageRgba8(source.clone())
            .save(&path)
            .unwrap();
        let mut recipe = EditRecipe::default();
        recipe.drawings.push(super::super::model::DrawAnnotation {
            kind: super::super::model::DrawKind::Arrow,
            points: vec![(0.2, 0.5), (0.8, 0.5)],
            color: 0xff0000ff,
            width: 0.025,
            opacity: 1.0,
            arrow_start: false,
            arrow_end: true,
            filled: false,
            corner: 0.0,
        });
        let output =
            render_for_export(path.to_str().unwrap(), 0, &recipe.encode(), 160, 100, 0).unwrap();
        assert_eq!(output.dimensions(), (160, 100));
        assert!(
            output
                .pixels()
                .any(|p| p.0[0] > 220 && p.0[1] < 80 && p.0[2] < 80),
            "the full-resolution export includes the red annotation"
        );
        assert_eq!(
            image::open(&path).unwrap().to_rgba8(),
            source,
            "export leaves the original image unchanged"
        );
        std::fs::remove_file(path).ok();
    }

    #[test]
    fn filled_shapes_paint_their_inside_and_outlines_do_not() {
        let path = std::env::temp_dir().join(format!(
            "pic-export-filled-{}-{}.png",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos(),
        ));
        DynamicImage::ImageRgba8(RgbaImage::from_pixel(160, 100, Rgba([20, 30, 40, 255])))
            .save(&path)
            .unwrap();
        let centre_after = |filled: bool| {
            let mut recipe = EditRecipe::default();
            for (kind, points) in [
                (
                    super::super::model::DrawKind::Triangle,
                    vec![(0.05, 0.1), (0.45, 0.9)],
                ),
                (
                    super::super::model::DrawKind::Hexagon,
                    vec![(0.55, 0.1), (0.95, 0.9)],
                ),
            ] {
                recipe.drawings.push(super::super::model::DrawAnnotation {
                    kind,
                    points,
                    color: 0xff0000ff,
                    width: 0.01,
                    opacity: 1.0,
                    arrow_start: false,
                    arrow_end: false,
                    filled,
                    corner: 0.0,
                });
            }
            let output =
                render_for_export(path.to_str().unwrap(), 0, &recipe.encode(), 160, 100, 0)
                    .unwrap();
            // Triangle centroid sits two thirds down; hexagon centre is mid-box.
            [output.get_pixel(40, 63).0, output.get_pixel(120, 50).0]
        };
        for pixel in centre_after(true) {
            assert!(
                pixel[0] > 220 && pixel[1] < 60,
                "filled shape covers its centre: {pixel:?}"
            );
        }
        for pixel in centre_after(false) {
            assert!(
                pixel[0] < 60,
                "an outline leaves the centre untouched: {pixel:?}"
            );
        }
        std::fs::remove_file(path).ok();
    }

    #[test]
    fn rounded_corners_cut_the_shape_corner_but_keep_its_inside() {
        let path = std::env::temp_dir().join(format!(
            "pic-export-corner-{}-{}.png",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos(),
        ));
        DynamicImage::ImageRgba8(RgbaImage::from_pixel(160, 100, Rgba([20, 30, 40, 255])))
            .save(&path)
            .unwrap();
        let render = |corner: f32| {
            let mut recipe = EditRecipe::default();
            recipe.drawings.push(super::super::model::DrawAnnotation {
                kind: super::super::model::DrawKind::Rectangle,
                points: vec![(0.1, 0.1), (0.9, 0.9)],
                color: 0xff0000ff,
                width: 0.01,
                opacity: 1.0,
                arrow_start: false,
                arrow_end: false,
                filled: true,
                corner,
            });
            render_for_export(path.to_str().unwrap(), 0, &recipe.encode(), 160, 100, 0).unwrap()
        };
        let (sharp, rounded) = (render(0.0), render(0.5));
        assert!(
            sharp.get_pixel(18, 12).0[0] > 220,
            "a sharp corner is painted"
        );
        assert!(
            rounded.get_pixel(18, 12).0[0] < 60,
            "a rounded corner is cut away"
        );
        assert!(
            rounded.get_pixel(80, 50).0[0] > 220,
            "the inside stays filled"
        );
        std::fs::remove_file(path).ok();
    }

    #[test]
    fn jpeg_export_alpha_matte_preserves_opaque_and_flattens_transparency() {
        let pixels = RgbaImage::from_fn(3, 1, |x, _| match x {
            0 => Rgba([12, 34, 56, 255]),
            1 => Rgba([0, 40, 120, 128]),
            _ => Rgba([0, 0, 0, 0]),
        });
        let result = flatten_jpeg_alpha(&pixels);
        assert_eq!(result.get_pixel(0, 0).0, [12, 34, 56]);
        assert_eq!(result.get_pixel(1, 0).0, [127, 147, 187]);
        assert_eq!(result.get_pixel(2, 0).0, [255, 255, 255]);
    }

    #[test]
    fn jpeg_file_export_uses_white_background_for_transparent_pixels() {
        let source = RgbaImage::from_fn(64, 32, |x, _| {
            if x < 32 {
                Rgba([0, 0, 0, 0])
            } else {
                Rgba([35, 140, 230, 255])
            }
        });
        let path = std::env::temp_dir().join(format!(
            "pic-export-jpeg-alpha-{}-{}.jpg",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos(),
        ));
        save_export(
            &source,
            &path,
            crate::edit::export_batch::ExportFormat::Jpeg,
            100,
        )
        .unwrap();
        let decoded = image::open(&path).unwrap().to_rgb8();
        let transparent = decoded.get_pixel(4, 16).0;
        let opaque = decoded.get_pixel(58, 16).0;
        assert!(
            transparent.iter().all(|&channel| channel > 248),
            "JPEG transparency lost matte: {transparent:?}"
        );
        for (actual, expected) in opaque.iter().zip([35u8, 140, 230]) {
            assert!(
                actual.abs_diff(expected) <= 5,
                "JPEG altered fully opaque image: actual={actual} expected={expected}"
            );
        }
        std::fs::remove_file(path).ok();
    }

    /// Calibration for scaled effects: against a full-size render shrunk to
    /// the output size, compare the old shrunk render (effects in output
    /// pixels) and `render_sized`. Prints PSNR and the high-frequency energy
    /// ratio (texture: 1.0 is the reference's sharpening or grain).
    #[test]
    #[ignore = "calibration on a real photo: set PIC_TEST_EDIT_REFERENCE; prints numbers"]
    fn scaled_effects_match_a_full_size_render_shrunk() {
        let Some(path) = std::env::var_os("PIC_TEST_EDIT_REFERENCE") else {
            return;
        };
        let source =
            crate::thumbnail::decode_for_viewer(path.to_str().unwrap(), u32::MAX, u32::MAX)
                .unwrap();
        let fit = |image: RgbaImage, edge: u32| {
            crate::edit::export_batch::fit_max_edge(image, edge).unwrap()
        };
        let as_f32 = |image: &RgbaImage| -> Vec<f32> {
            image
                .pixels()
                .map(|p| rgb_luma(p[0] as f32, p[1] as f32, p[2] as f32))
                .collect()
        };
        let high_frequency = |image: &RgbaImage| -> f64 {
            let (w, h) = (image.width() as usize, image.height() as usize);
            let luma = as_f32(image);
            let mut energy = 0.0f64;
            for y in 1..h - 1 {
                for x in 1..w - 1 {
                    let c = luma[y * w + x];
                    let around = (luma[y * w + x - 1]
                        + luma[y * w + x + 1]
                        + luma[(y - 1) * w + x]
                        + luma[(y + 1) * w + x])
                        / 4.0;
                    energy += f64::from((c - around) * (c - around));
                }
            }
            energy / (w * h) as f64
        };
        let psnr = |a: &RgbaImage, b: &RgbaImage| -> f64 {
            let mse = a
                .as_raw()
                .iter()
                .zip(b.as_raw())
                .map(|(x, y)| {
                    let d = f64::from(*x) - f64::from(*y);
                    d * d
                })
                .sum::<f64>()
                / a.as_raw().len() as f64;
            10.0 * (255.0f64 * 255.0 / mse.max(1e-9)).log10()
        };
        let recipes = [
            ("none", EditRecipe::default()),
            (
                "sharpen",
                EditRecipe {
                    sharpen: 0.8,
                    ..EditRecipe::default()
                },
            ),
            (
                "smooth",
                EditRecipe {
                    smooth: 0.8,
                    ..EditRecipe::default()
                },
            ),
            (
                "grain",
                EditRecipe {
                    grain: 0.6,
                    ..EditRecipe::default()
                },
            ),
            (
                "newspaper",
                EditRecipe {
                    filter: filters::FilterPreset::Newspaper,
                    ..EditRecipe::default()
                },
            ),
            (
                "old_photo",
                EditRecipe {
                    filter: filters::FilterPreset::OldPhoto,
                    ..EditRecipe::default()
                },
            ),
        ];
        for (name, recipe) in recipes {
            let full = apply_recipe(source.clone(), &recipe);
            for edge in [2000, 1000, 500] {
                let reference = fit(full.clone(), edge);
                let old = super::super::overlays::composite_overlays(
                    apply_tone(fit(apply_geometry(source.clone(), &recipe), edge), &recipe),
                    &recipe,
                );
                let size = RenderSize {
                    source_long_edge: 0,
                    max_edge: edge,
                };
                let scaled =
                    render_sized(source.clone(), 0, &recipe, size, &mut NoObserver).unwrap();
                let reference_hf = high_frequency(&reference);
                println!(
                    "CALIBRATE effect={name} edge={edge} old_psnr={:.2} scaled_psnr={:.2} old_hf={:.3} scaled_hf={:.3}",
                    psnr(&reference, &old),
                    psnr(&reference, &scaled),
                    high_frequency(&old) / reference_hf,
                    high_frequency(&scaled) / reference_hf,
                );
            }
        }
    }

    #[test]
    fn export_profile_has_a_fixed_date_and_stays_a_valid_srgb_profile() {
        let icc = export_srgb_profile().unwrap();
        assert_eq!(&icc[24..36], &[7, 234, 0, 1, 0, 1, 0, 0, 0, 0, 0, 0]);
        assert!(
            icc[84..100].iter().all(|&byte| byte == 0),
            "a computed profile ID would cover the date and no longer match"
        );
        assert_eq!(icc, export_srgb_profile().unwrap());
        assert!(lcms2::Profile::new_icc(&icc).is_ok());
    }

    #[test]
    fn a_thumbnail_shows_detail_effects_as_the_full_size_photo_does() {
        // Fine texture on broad shapes, in one brightness per 4-pixel cell.
        let photo = RgbaImage::from_fn(2400, 1600, |x, y| {
            let shape = if (x / 300 + y / 300) % 2 == 0 {
                90
            } else {
                160
            };
            let texture = ((x / 4 * 7 + y / 4 * 13) % 23) as u8;
            Rgba([shape + texture, shape + texture, shape + texture, 255])
        });
        let small = |image: RgbaImage| crate::edit::export_batch::fit_max_edge(image, 300).unwrap();
        let difference = |a: &RgbaImage, b: &RgbaImage| {
            assert_eq!(a.dimensions(), b.dimensions());
            let sum: u64 = a
                .iter()
                .zip(b.iter())
                .map(|(a, b)| u64::from(a.abs_diff(*b)))
                .sum();
            sum as f64 / a.len() as f64
        };
        let path = std::env::temp_dir().join(format!("pic-thumb-size-{}.png", std::process::id()));
        small(photo.clone()).save(&path).unwrap();
        for recipe in [
            EditRecipe {
                sharpen: 1.0,
                ..Default::default()
            },
            EditRecipe {
                grain: 0.5,
                ..Default::default()
            },
        ] {
            let wanted = small(apply_recipe(photo.clone(), &recipe));
            let thumbnail = |long_edge| {
                render_thumbnail(path.to_str().unwrap(), 0, &recipe, long_edge).unwrap()
            };
            let (right, too_strong) = (
                difference(&thumbnail(2400), &wanted),
                difference(&thumbnail(0), &wanted),
            );
            assert!(
                right * 2.0 < too_strong,
                "sharpen {} grain {}: {right:.2} with the photo's size, {too_strong:.2} without",
                recipe.sharpen,
                recipe.grain
            );
        }
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn export_fits_after_geometry_without_changing_its_size() {
        let source = RgbaImage::from_fn(400, 300, |x, y| {
            Rgba([(x % 251) as u8, (y % 241) as u8, 150, 255])
        });
        let tone_only = EditRecipe {
            exposure: 0.3,
            straighten: 2.0,
            crop: CropRect {
                left: 0.1,
                top: 0.05,
                right: 0.95,
                bottom: 0.9,
            },
            ..EditRecipe::default()
        };
        let recipes = [
            tone_only.clone(),
            EditRecipe {
                sharpen: 0.5,
                smooth: 0.5,
                grain: 0.2,
                ..tone_only.clone()
            },
            EditRecipe {
                filter: filters::FilterPreset::Newspaper,
                ..tone_only.clone()
            },
        ];
        for recipe in recipes {
            for rotation in [0, 90] {
                let size = RenderSize {
                    source_long_edge: 0,
                    max_edge: 100,
                };
                let fitted =
                    render_sized(source.clone(), rotation, &recipe, size, &mut NoObserver).unwrap();
                let full_then_fit = crate::edit::export_batch::fit_max_edge(
                    render_decoded(source.clone(), rotation, &recipe, &mut NoObserver).unwrap(),
                    100,
                )
                .unwrap();
                assert_eq!(
                    fitted.dimensions(),
                    full_then_fit.dimensions(),
                    "fitting early must not change the export size"
                );
            }
        }
        let unlimited = render_sized(
            source.clone(),
            0,
            &tone_only,
            RenderSize::FULL,
            &mut NoObserver,
        )
        .unwrap();
        assert_eq!(unlimited, apply_recipe(source, &tone_only));
    }

    #[test]
    fn png_export_retains_transparent_overlay_pixels_exactly() {
        let image = RgbaImage::from_fn(4, 4, |x, y| {
            Rgba([x as u8 * 35, y as u8 * 41, 120, (x * 51 + y * 13) as u8])
        });
        let path = std::env::temp_dir().join(format!(
            "pic-export-alpha-{}-{}.png",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos(),
        ));
        save_export(
            &image,
            &path,
            crate::edit::export_batch::ExportFormat::Png,
            90,
        )
        .unwrap();
        let reread = image::open(&path).unwrap().to_rgba8();
        assert_eq!(reread, image);
        std::fs::remove_file(path).ok();
    }

    #[test]
    fn filter_amount_blends_only_creative_look_not_other_adjustments() {
        let source = RgbaImage::from_fn(24, 24, |x, y| {
            Rgba([(x * 9) as u8, (y * 8) as u8, 118, 196])
        });
        for preset in [
            FilterPreset::Newspaper,
            FilterPreset::OldPhoto,
            FilterPreset::Cinematic,
        ] {
            let mut recipe = EditRecipe::default();
            recipe.filter = preset;
            recipe.exposure = 0.25;
            recipe.filter_amount = 0.0;
            let base = apply_recipe(source.clone(), &recipe);
            recipe.filter_amount = 1.0;
            let full = apply_recipe(source.clone(), &recipe);
            recipe.filter_amount = 0.5;
            let half = apply_recipe(source.clone(), &recipe);
            assert_ne!(base.as_raw(), full.as_raw());
            for ((base, full), mid) in base.pixels().zip(full.pixels()).zip(half.pixels()) {
                for c in 0..3 {
                    let lo = base[c].min(full[c]) as i16;
                    let hi = base[c].max(full[c]) as i16;
                    assert!(
                        (lo - 1..=hi + 1).contains(&(mid[c] as i16)),
                        "{preset:?} midpoint should be between base and full look"
                    );
                }
                assert_eq!(mid[3], 196);
            }
        }
    }

    #[test]
    fn shared_amount_scales_each_quick_fix_without_changing_full_strength() {
        let source = RgbaImage::from_fn(96, 64, |x, _| {
            let level = if x < 20 {
                37
            } else if x < 76 {
                82
            } else {
                181
            };
            Rgba([level + 16, level + 4, level.saturating_sub(7), 213])
        });
        for fix in 0..5 {
            let mut recipe = EditRecipe::default();
            match fix {
                0 => recipe.auto_color = true,
                1 => recipe.auto_contrast = true,
                2 => recipe.auto_brightness = true,
                3 => recipe.auto_enhance = true,
                _ => {
                    recipe.auto_color = true;
                    recipe.auto_contrast = true;
                    recipe.auto_brightness = true;
                    recipe.auto_enhance = true;
                }
            };
            recipe.filter_amount = 0.0;
            let off = apply_tone(source.clone(), &recipe);
            assert_eq!(off, source, "0% should bypass enabled Quick Fixes");
            recipe.filter_amount = 1.0;
            let full = apply_tone(source.clone(), &recipe);
            assert_ne!(full, off, "fixture must exercise quick fix {fix}");
            recipe.filter_amount = 0.5;
            let half = apply_tone(source.clone(), &recipe);
            for ((unadjusted, adjusted), actual) in
                off.pixels().zip(full.pixels()).zip(half.pixels())
            {
                for c in 0..3 {
                    let expected = (unadjusted[c] as f32 + adjusted[c] as f32) * 0.5;
                    assert!(
                        (actual[c] as f32 - expected).abs() <= 0.51,
                        "quick fix {fix} half amount channel {c}: {} vs {expected}",
                        actual[c]
                    );
                }
                assert_eq!(actual[3], 213);
            }
        }
    }

    #[test]
    fn zero_quick_fix_amount_preserves_manual_edits_and_creative_look_independence() {
        let source = RgbaImage::from_pixel(24, 24, Rgba([78, 85, 90, 255]));
        let mut manual = EditRecipe::default();
        manual.exposure = 0.35;
        let manual_only = apply_tone(source.clone(), &manual);

        manual.auto_brightness = true;
        manual.auto_color = true;
        manual.filter_amount = 0.0;
        assert_eq!(
            apply_tone(source.clone(), &manual),
            manual_only,
            "the effect slider must not scale manual exposure"
        );
        manual.filter_amount = 1.0;
        assert_ne!(
            apply_tone(source, &manual),
            manual_only,
            "100% Quick Fixes must still apply with manual exposure"
        );
    }

    #[test]
    fn bw_and_sepia_amount_zero_are_unfiltered_and_half_is_intermediate() {
        let source = RgbaImage::from_pixel(6, 6, Rgba([190, 102, 54, 255]));
        for preset in [FilterPreset::None] {
            for (bw, sepia) in [(true, false), (false, true)] {
                let mut recipe = EditRecipe::default();
                recipe.filter = preset;
                recipe.black_white = bw;
                recipe.sepia = sepia;
                recipe.filter_amount = 0.0;
                assert_eq!(apply_recipe(source.clone(), &recipe), source);
                recipe.filter_amount = 1.0;
                let full = apply_recipe(source.clone(), &recipe);
                recipe.filter_amount = 0.5;
                let half = apply_recipe(source.clone(), &recipe);
                assert_ne!(half, source);
                assert_ne!(half, full);
                assert_eq!(half.get_pixel(0, 0)[3], 255);
            }
        }
    }

    #[test]
    fn crop_reduces_dimensions() {
        let image = RgbaImage::new(100, 80);
        let mut recipe = EditRecipe::default();
        recipe.crop = CropRect {
            left: 0.25,
            top: 0.25,
            right: 0.75,
            bottom: 0.75,
        };
        let output = apply_recipe(image, &recipe);
        assert_eq!(output.dimensions(), (50, 40));
    }

    #[test]
    fn named_filter_is_followed_by_manual_tone_adjustments() {
        let image = RgbaImage::from_pixel(8, 8, Rgba([120, 130, 140, 255]));
        let mut recipe = EditRecipe::default();
        recipe.filter = FilterPreset::Clarendon;
        recipe.exposure = 0.5;

        let output = apply_recipe(image.clone(), &recipe);
        let mut filter_only = image;
        crate::edit::filters::apply_filter(&mut filter_only, FilterPreset::Clarendon);
        let exposure = 2.0_f32.powf(0.5);
        let mut expected = filter_only.clone();
        for pixel in expected.pixels_mut() {
            for channel in 0..3 {
                pixel[channel] = (pixel[channel] as f32 * exposure).clamp(0.0, 255.0).round() as u8;
            }
        }

        assert_ne!(output.as_raw(), filter_only.as_raw());
        assert_eq!(output.as_raw(), expected.as_raw());
    }

    #[test]
    fn cached_geometry_then_tone_matches_full_recipe() {
        let mut source = RgbaImage::new(120, 90);
        for (index, pixel) in source.pixels_mut().enumerate() {
            let value = (index % 251) as u8;
            *pixel = Rgba([value, 255 - value, value / 2, 255]);
        }

        let mut recipe = EditRecipe::default();
        recipe.straighten = 3.0;
        recipe.crop = CropRect {
            left: 0.1,
            top: 0.15,
            right: 0.9,
            bottom: 0.85,
        };
        recipe.exposure = 0.35;
        recipe.contrast = 0.2;
        recipe.saturation = 0.15;

        let full = apply_recipe(source.clone(), &recipe);
        let geometry = apply_geometry(source, &recipe);
        let cached = apply_tone(geometry, &recipe);

        assert_eq!(cached.dimensions(), full.dimensions());
        assert_eq!(cached.as_raw(), full.as_raw());
    }

    #[test]
    fn straightening_autocrops_black_corners() {
        let image = RgbaImage::from_pixel(100, 80, Rgba([200, 200, 200, 255]));
        let mut recipe = EditRecipe::default();
        recipe.straighten = 5.0;
        let output = apply_recipe(image, &recipe);
        assert!(output.width() < 100);
        assert!(output.height() < 80);
        assert!(output.pixels().all(|pixel| pixel[3] == 255));
    }

    #[test]
    fn sepia_is_warm_monochrome_and_bw_plus_sepia_is_equivalent() {
        let source = RgbaImage::from_pixel(2, 2, Rgba([200, 100, 50, 255]));
        let mut combined_recipe = EditRecipe::default();
        combined_recipe.black_white = true;
        combined_recipe.sepia = true;
        let combined = apply_recipe(source.clone(), &combined_recipe);

        let mut bw_recipe = EditRecipe::default();
        bw_recipe.black_white = true;
        let black_white = apply_recipe(source.clone(), &bw_recipe);

        let mut sepia_recipe = EditRecipe::default();
        sepia_recipe.sepia = true;
        let sepia = apply_recipe(source, &sepia_recipe);

        assert_ne!(sepia.as_raw(), black_white.as_raw());
        assert_eq!(combined.as_raw(), sepia.as_raw());
        let pixel = sepia.get_pixel(0, 0);
        assert!(pixel[0] > pixel[1] && pixel[1] > pixel[2]);
    }

    #[test]
    fn positive_contrast_expands_midtones() {
        let mut source = RgbaImage::new(2, 1);
        source.put_pixel(0, 0, Rgba([96, 96, 96, 255]));
        source.put_pixel(1, 0, Rgba([160, 160, 160, 255]));
        let mut recipe = EditRecipe::default();
        recipe.contrast = 0.75;
        let output = apply_recipe(source, &recipe);
        let delta = output.get_pixel(1, 0)[0] as i16 - output.get_pixel(0, 0)[0] as i16;
        assert!(delta > 64);
    }

    #[test]
    fn sepia_preserves_midtone_luminance() {
        let source = RgbaImage::from_pixel(1, 1, Rgba([128, 128, 128, 255]));
        let mut recipe = EditRecipe::default();
        recipe.sepia = true;
        let output = apply_recipe(source, &recipe);
        let pixel = output.get_pixel(0, 0);
        let luma = 0.2126 * pixel[0] as f32 + 0.7152 * pixel[1] as f32 + 0.0722 * pixel[2] as f32;
        assert!((luma - 128.0).abs() < 12.0);
    }

    #[test]
    fn auto_contrast_ignores_single_black_and_white_outliers() {
        let mut source = RgbaImage::new(100, 1);
        source.put_pixel(0, 0, Rgba([0, 0, 0, 255]));
        source.put_pixel(99, 0, Rgba([255, 255, 255, 255]));
        for x in 1..99 {
            let value = if x % 2 == 0 { 100 } else { 120 };
            source.put_pixel(x, 0, Rgba([value, value, value, 255]));
        }
        let mut recipe = EditRecipe::default();
        recipe.auto_contrast = true;
        let output = apply_recipe(source, &recipe);
        let dark = output.get_pixel(2, 0)[0] as i16;
        let light = output.get_pixel(1, 0)[0] as i16;
        assert!(light - dark > 45, "contrast should improve useful range");
        assert!(
            light - dark < 85,
            "auto contrast should not crush a narrow histogram"
        );
    }

    #[test]
    fn auto_contrast_changes_an_already_wide_histogram() {
        let source = RgbaImage::from_fn(256, 1, |x, _| Rgba([x as u8, x as u8, x as u8, 255]));
        let mut recipe = EditRecipe::default();
        recipe.auto_contrast = true;
        let output = apply_recipe(source, &recipe);
        assert!(output.get_pixel(48, 0)[0] < 45);
        assert!(output.get_pixel(208, 0)[0] > 211);
    }

    #[test]
    fn auto_brightness_corrects_dark_and_bright_midtone_scenes() {
        let mut recipe = EditRecipe::default();
        recipe.auto_brightness = true;
        let dark = RgbaImage::from_pixel(24, 24, Rgba([65, 70, 75, 211]));
        let bright = RgbaImage::from_pixel(24, 24, Rgba([190, 195, 200, 211]));
        let corrected_dark = apply_recipe(dark, &recipe).get_pixel(0, 0).0;
        let corrected_bright = apply_recipe(bright, &recipe).get_pixel(0, 0).0;
        // A restrained automatic correction must improve a dim frame
        // without pushing its midtones into a noisy or washed-out look.
        assert!(corrected_dark[1] >= 85 && corrected_dark[1] <= 100);
        assert!(corrected_bright[1] < 160);
        assert_eq!(corrected_dark[3], 211);
        assert_eq!(corrected_bright[3], 211);
    }

    #[test]
    fn auto_brightness_restrains_noisy_low_light_raw_shadows() {
        // Real-photo regression: DSC_8437.NEF's earlier Auto Brightness
        // used gamma 0.4 and boosted shadow details by roughly 2–3x,
        // revealing extreme high-ISO chroma noise on faces and clothing.
        // Build a deterministic lower-decile/median luma distribution
        // matching the photo, without storing private RAW pixels.
        let source = RgbaImage::from_fn(100, 100, |x, _| {
            if x < 12 {
                Rgba([33, 35, 37, 255]) // lower decile ~0.136
            } else if x < 50 {
                Rgba([55, 60, 62, 255])
            } else if x < 88 {
                Rgba([72, 75, 80, 255]) // median ~0.29
            } else {
                Rgba([160, 170, 175, 255])
            }
        });
        let mut recipe = EditRecipe::default();
        recipe.auto_brightness = true;
        let output = apply_recipe(source.clone(), &recipe);
        for x in [5, 25, 65, 95] {
            let original = source.get_pixel(x, 50);
            let corrected = output.get_pixel(x, 50);
            assert!(
                corrected[1] >= original[1],
                "Auto Brightness darkened a shadow"
            );
            assert!(corrected[1] as f32 <= original[1] as f32 * 1.61 + 1.0,
                "Auto Brightness over-amplified a noisy RAW shadow at {x}: {original:?} -> {corrected:?}");
        }
        assert!(
            output.get_pixel(5, 50)[1] > 40,
            "Auto Brightness must still improve shadow detail"
        );
        assert_eq!(
            output.get_pixel(95, 50),
            source.get_pixel(95, 50),
            "well-exposed background should not be brightened"
        );
    }

    #[test]
    fn auto_brightness_protects_bright_red_clothing_and_warm_skin() {
        // Regression: low-luma vivid red was boosted into an 8-bit clip.
        // The independent skin/neutral regions must retain their colour.
        let source = RgbaImage::from_fn(100, 100, |x, _| {
            if x < 12 {
                Rgba([42, 46, 50, 255])
            } else if x < 45 {
                Rgba([235, 18, 30, 255])
            } else if x < 70 {
                Rgba([176, 112, 96, 255])
            } else {
                Rgba([192, 192, 192, 255])
            }
        });
        let mut recipe = EditRecipe::default();
        recipe.auto_brightness = true;
        let result = apply_recipe(source.clone(), &recipe);
        let red = result.get_pixel(22, 45).0;
        let skin = result.get_pixel(54, 45).0;
        let shadow = result.get_pixel(5, 45).0;
        let wall = result.get_pixel(85, 45).0;
        assert!(
            red[0] >= 235 && red[0] <= 253,
            "Auto Brightness clipped vivid clothing: {red:?}"
        );
        assert!(
            red[1] <= 22 && red[2] <= 35,
            "Auto Brightness exaggerated vivid colour: {red:?}"
        );
        assert_eq!(
            skin,
            source.get_pixel(54, 45).0,
            "correctly lit skin should not change"
        );
        assert_eq!(
            wall,
            source.get_pixel(85, 45).0,
            "well-exposed neutral background should remain unchanged"
        );
        assert!(
            shadow[1] > 46,
            "neutral shadow recovery was disabled: {shadow:?}"
        );
        assert_eq!(red[3], 255);
    }

    #[test]
    fn auto_brightness_gain_preserves_neutrals_and_avoids_new_clips() {
        assert!((auto_brightness_colour_safe_gain(&[40u8, 40, 40, 255], 1.6) - 1.6).abs() < 1e-6);
        assert_eq!(
            auto_brightness_colour_safe_gain(&[255u8, 2, 7, 255], 2.5),
            1.0
        );
        assert!(auto_brightness_colour_safe_gain(&[245u8, 7, 9, 255], 2.0) <= 253.0 / 245.0);
        assert_eq!(
            auto_brightness_colour_safe_gain(&[245u8, 7, 9, 255], 0.75),
            0.75
        );
        let warm_skin = auto_brightness_colour_safe_gain(&[200u8, 120, 90, 255], 1.5);
        assert!(
            warm_skin > 1.0 && warm_skin < 1.5,
            "warm skin should get a restrained lift"
        );
    }

    #[test]
    fn auto_brightness_leaves_good_midtone_alone_despite_outliers() {
        let mut recipe = EditRecipe::default();
        recipe.auto_brightness = true;
        let mut source = RgbaImage::from_pixel(101, 1, Rgba([115, 115, 115, 255]));
        source.put_pixel(0, 0, Rgba([0, 0, 0, 255]));
        source.put_pixel(100, 0, Rgba([255, 255, 255, 255]));
        let output = apply_recipe(source.clone(), &recipe);
        assert_eq!(output, source);
    }

    #[test]
    fn auto_brightness_preserves_midtone_while_lifting_deep_shadows() {
        let source = RgbaImage::from_fn(100, 100, |x, _| {
            let level = if x < 12 {
                45
            } else if x < 50 {
                115
            } else if x < 88 {
                160
            } else {
                225
            };
            Rgba([level, level, level, 255])
        });
        let mut recipe = EditRecipe::default();
        recipe.auto_brightness = true;

        let output = apply_recipe(source, &recipe);
        let deep_shadow = output.get_pixel(5, 50)[0];
        let midtone = output.get_pixel(30, 50)[0];
        let upper_midtone = output.get_pixel(70, 50)[0];
        assert!(
            deep_shadow >= 60,
            "deep shadows should recover: {deep_shadow}"
        );
        assert!(
            midtone <= 120,
            "well-exposed midtones rose too far: {midtone}"
        );
        assert_eq!(
            upper_midtone, 160,
            "already-bright midtones should stay stable"
        );
    }

    #[test]
    fn auto_brightness_does_not_overlift_dark_regions_in_bright_scenes() {
        // The supplied meerkat photo has a lower decile near 53 and a median
        // near 166. Its bright surroundings must not make darker detail nearly
        // white when Auto Brightness recovers the shadows.
        let source = RgbaImage::from_fn(100, 100, |x, _| {
            let level = if x < 12 {
                53
            } else if x < 25 {
                82
            } else if x < 65 {
                166
            } else if x < 90 {
                206
            } else {
                230
            };
            Rgba([level, level, level, 255])
        });
        let mut recipe = EditRecipe::default();
        recipe.auto_brightness = true;

        let output = apply_recipe(source, &recipe);
        let dark_detail = output.get_pixel(5, 50)[0];
        assert!(dark_detail > 53, "dark detail should lift: {dark_detail}");
        assert!(
            dark_detail <= 90,
            "dark detail was over-lifted: {dark_detail}"
        );
        assert_eq!(
            output.get_pixel(70, 50)[0],
            206,
            "bright surroundings should stay stable"
        );
    }

    #[test]
    fn auto_brightness_lifts_dark_subject_without_dimming_bright_background() {
        // A portrait against a white wall: the wall owns the median, but the
        // subject needs light. This caught the old global-median gamma curve.
        let source = RgbaImage::from_fn(100, 100, |x, _| {
            if x < 15 {
                Rgba([72, 77, 82, 255])
            } else {
                Rgba([225, 225, 225, 255])
            }
        });
        let mut recipe = EditRecipe::default();
        recipe.auto_brightness = true;
        let output = apply_recipe(source, &recipe);
        assert!(
            output.get_pixel(5, 50)[1] >= 105,
            "dark subject should be lifted"
        );
        assert!(
            output.get_pixel(80, 50)[1] >= 220,
            "white background should stay bright"
        );
    }

    #[test]
    fn auto_brightness_lifts_dim_portrait_without_brightening_the_wall() {
        // The wall owns the median, but it is already well lit. Recover the
        // subject's shadows without applying the same lift to the background.
        let source = RgbaImage::from_fn(100, 100, |x, _| {
            if x < 15 {
                Rgba([60, 65, 70, 255])
            } else {
                Rgba([189, 189, 189, 255])
            }
        });
        let mut recipe = EditRecipe::default();
        recipe.auto_brightness = true;
        let output = apply_recipe(source, &recipe);
        let subject = output.get_pixel(5, 50)[1];
        assert!(
            (85..=110).contains(&subject),
            "dim subject should brighten without a high-ISO noise explosion: {subject}"
        );
        assert_eq!(
            output.get_pixel(80, 50)[1],
            189,
            "well-lit wall should stay stable"
        );
    }

    #[test]
    fn auto_brightness_lifts_midtone_subject_against_white_wall() {
        // The supplied bright-wall portrait has a lower decile near 144 and
        // a median near 225. The old cutoff skipped the entire adjustment.
        let source = RgbaImage::from_fn(100, 100, |x, _| {
            if x < 15 {
                Rgba([139, 144, 149, 255])
            } else {
                Rgba([225, 225, 225, 255])
            }
        });
        let mut recipe = EditRecipe::default();
        recipe.auto_brightness = true;
        let output = apply_recipe(source, &recipe);
        assert!(
            output.get_pixel(5, 50)[1] >= 160,
            "midtone subject should be visibly brighter"
        );
        assert!(
            output.get_pixel(80, 50)[1] >= 220,
            "white wall should stay bright"
        );
    }

    #[test]
    fn fill_shadows_and_highlights_affect_different_tonal_regions() {
        let levels = [30_u8, 74, 145, 224];
        let source = RgbaImage::from_fn(4, 1, |x, _| {
            let y = levels[x as usize];
            Rgba([y, y, y, 255])
        });
        let mut fill = EditRecipe::default();
        fill.fill_light = 0.8;
        let mut shadows = EditRecipe::default();
        shadows.shadows = 0.8;
        let mut highlights = EditRecipe::default();
        highlights.highlights = -0.8;
        let a = apply_recipe(source.clone(), &fill);
        let b = apply_recipe(source.clone(), &shadows);
        let c = apply_recipe(source.clone(), &highlights);
        assert!(a.get_pixel(1, 0)[0] > source.get_pixel(1, 0)[0]);
        assert!(b.get_pixel(0, 0)[0] > source.get_pixel(0, 0)[0]);
        assert_ne!(
            a.as_raw(),
            b.as_raw(),
            "Fill and Shadows must be independent"
        );
        assert!(c.get_pixel(3, 0)[0] < source.get_pixel(3, 0)[0]);
        assert!((c.get_pixel(0, 0)[0] as i16 - 30).abs() <= 2);
    }

    #[test]
    fn negative_highlights_keep_lighter_tones_lighter() {
        // Grey 100 to 255: on a JPEG the old rule turned skin into flat
        // patches, because lighter tones came out darker than their neighbours.
        let ramp = RgbaImage::from_fn(156, 1, |x, _| {
            let y = 100 + x as u8;
            Rgba([y, y, y, 255])
        });
        for (exposure, fill_light) in [-0.5, 0.0, 0.35, 1.0, 2.0]
            .into_iter()
            .flat_map(|exposure| [(exposure, 0.0), (exposure, 1.0)])
        {
            let brightened = EditRecipe {
                exposure,
                fill_light,
                ..Default::default()
            };
            let without = apply_recipe(ramp.clone(), &brightened);
            for highlights in [-0.25, -0.5, -0.75, -1.0] {
                let recipe = EditRecipe {
                    highlights,
                    ..brightened.clone()
                };
                let row: Vec<u8> = apply_recipe(ramp.clone(), &recipe)
                    .pixels()
                    .map(|p| p[0])
                    .collect();
                assert!(
                    row.windows(2).all(|pair| pair[0] <= pair[1]),
                    "exposure {exposure}, fill {fill_light}, highlights {highlights}: {row:?}"
                );
                assert!(
                    row.iter().zip(without.pixels()).all(|(y, p)| *y <= p[0]),
                    "exposure {exposure}, highlights {highlights} brightened a tone"
                );
            }
        }
        // What Exposure pushed past white has tones again.
        let pushed = EditRecipe {
            exposure: 0.35,
            ..Default::default()
        };
        let recovered = EditRecipe {
            highlights: -1.0,
            ..pushed.clone()
        };
        let white = |recipe: &EditRecipe| {
            let image = apply_recipe(ramp.clone(), recipe);
            image.pixels().filter(|p| p[0] == 255).count()
        };
        assert!(white(&pushed) > 50, "{}", white(&pushed));
        assert!(white(&recovered) < 5, "{}", white(&recovered));
    }

    #[test]
    fn whites_and_blacks_move_endpoints_independently() {
        let source = RgbaImage::from_fn(3, 1, |x, _| {
            let value = [0, 128, 255][x as usize];
            Rgba([value, value, value, 255])
        });
        let mut blacks = EditRecipe::default();
        blacks.blacks = 0.8;
        let raised = apply_recipe(source.clone(), &blacks);
        assert!(raised.get_pixel(0, 0)[0] > 35);
        assert_eq!(raised.get_pixel(2, 0)[0], 255);

        let mut whites = EditRecipe::default();
        whites.whites = -0.8;
        let lowered = apply_recipe(source, &whites);
        assert_eq!(lowered.get_pixel(0, 0)[0], 0);
        assert!(lowered.get_pixel(2, 0)[0] < 220);
    }

    #[test]
    fn smooth_reduces_fine_texture_without_blurring_a_strong_edge() {
        let source = RgbaImage::from_fn(16, 16, |x, y| {
            let base = if x < 8 { 80 } else { 200 };
            let noise = if (x + y) % 2 == 0 { 9 } else { -9 };
            let value = (base + noise) as u8;
            Rgba([value, value, value, 173])
        });
        let mut recipe = EditRecipe::default();
        recipe.smooth = 1.0;
        let output = apply_recipe(source.clone(), &recipe);
        let difference_before = source.get_pixel(2, 8)[0].abs_diff(source.get_pixel(3, 8)[0]);
        let difference_after = output.get_pixel(2, 8)[0].abs_diff(output.get_pixel(3, 8)[0]);
        assert!(difference_after * 2 < difference_before);
        assert!(output.get_pixel(8, 8)[0] as i16 - output.get_pixel(7, 8)[0] as i16 > 90);
        assert_eq!(output.get_pixel(7, 8)[3], 173);
    }

    #[test]
    fn vibrance_favours_muted_colours_and_tint_shifts_green_magenta() {
        let source = RgbaImage::from_fn(2, 1, |x, _| {
            if x == 0 {
                Rgba([132, 112, 112, 255])
            } else {
                Rgba([255, 0, 0, 255])
            }
        });
        let mut recipe = EditRecipe::default();
        recipe.vibrance = 1.0;
        let output = apply_recipe(source.clone(), &recipe);
        let muted_before = source.get_pixel(0, 0)[0] - source.get_pixel(0, 0)[1];
        let muted_after = output.get_pixel(0, 0)[0] - output.get_pixel(0, 0)[1];
        assert!(muted_after > muted_before + 10);
        assert_eq!(output.get_pixel(1, 0), source.get_pixel(1, 0));

        let gray = RgbaImage::from_pixel(1, 1, Rgba([128, 128, 128, 255]));
        recipe = EditRecipe::default();
        recipe.tint = 1.0;
        let magenta = apply_recipe(gray.clone(), &recipe).get_pixel(0, 0).0;
        assert!(magenta[0] > magenta[1] && magenta[2] > magenta[1]);
        recipe.tint = -1.0;
        let green = apply_recipe(gray, &recipe).get_pixel(0, 0).0;
        assert!(green[1] > green[0] && green[1] > green[2]);
    }

    #[test]
    fn the_tone_curve_maps_every_channel_after_contrast() {
        let source = RgbaImage::from_pixel(1, 1, Rgba([64, 128, 200, 91]));
        let mut recipe = EditRecipe::default();
        let negative = |recipe: &mut EditRecipe, channel| {
            let curve = recipe.curves.get_mut(channel);
            curve.move_to(0, 0.0, 1.0);
            curve.move_to(1, 1.0, 0.0);
        };
        use super::super::tone_curve::CurveChannel;
        negative(&mut recipe, CurveChannel::All);
        assert_eq!(
            apply_recipe(source.clone(), &recipe).get_pixel(0, 0).0,
            [191, 127, 55, 91],
            "a falling diagonal is a negative"
        );
        let mut contrast = EditRecipe::default();
        contrast.contrast = 0.5;
        let expected = apply_recipe(source.clone(), &contrast).get_pixel(0, 0).0;
        contrast.curves = recipe.curves;
        let actual = apply_recipe(source.clone(), &contrast).get_pixel(0, 0).0;
        for channel in 0..3 {
            assert!(actual[channel].abs_diff(255 - expected[channel]) <= 1);
        }
        let mut green = EditRecipe::default();
        negative(&mut green, CurveChannel::Green);
        assert_eq!(
            apply_recipe(source, &green).get_pixel(0, 0).0,
            [64, 127, 200, 91],
            "a green curve leaves red and blue alone"
        );
    }

    #[test]
    fn vignette_changes_edges_but_preserves_center_and_alpha() {
        let source = RgbaImage::from_pixel(21, 21, Rgba([128, 128, 128, 177]));
        let mut recipe = EditRecipe::default();
        recipe.vignette = 1.0;
        let dark = apply_recipe(source.clone(), &recipe);
        assert_eq!(dark.get_pixel(10, 10).0, [128, 128, 128, 177]);
        assert!(dark.get_pixel(0, 0)[0] < 70);
        assert_eq!(dark.get_pixel(0, 0)[3], 177);
        recipe.vignette = -1.0;
        let light = apply_recipe(source, &recipe);
        assert!(light.get_pixel(0, 0)[0] > 175);
    }

    #[test]
    fn clarity_changes_midtone_edges_without_changing_alpha() {
        let source = RgbaImage::from_fn(96, 96, |x, _| {
            let v = if x < 48 { 80 } else { 162 };
            Rgba([v, v, v, 175])
        });
        let mut stronger = EditRecipe::default();
        stronger.clarity = 1.0;
        let output = apply_recipe(source.clone(), &stronger);
        assert_ne!(output.as_raw(), source.as_raw());
        assert_eq!(output.get_pixel(45, 42)[3], 175);
        assert_eq!(output.get_pixel(70, 42)[0], 162);
        stronger.clarity = -1.0;
        let softened = apply_recipe(source.clone(), &stronger);
        assert_ne!(output.as_raw(), softened.as_raw());
    }

    #[test]
    fn grain_is_deterministic_and_preserves_alpha() {
        let source = RgbaImage::from_pixel(40, 40, Rgba([128, 131, 136, 91]));
        let mut recipe = EditRecipe::default();
        recipe.grain = 0.75;
        let first = apply_recipe(source.clone(), &recipe);
        let second = apply_recipe(source.clone(), &recipe);
        assert_eq!(first.as_raw(), second.as_raw());
        assert_ne!(first.as_raw(), source.as_raw());
        assert!(first.pixels().all(|p| p[3] == 91));
    }

    #[test]
    fn auto_color_uses_neutrals_without_erasing_warm_colours() {
        let cast = RgbaImage::from_pixel(30, 30, Rgba([137, 125, 114, 255]));
        let mut recipe = EditRecipe::default();
        recipe.auto_color = true;
        let p = apply_recipe(cast, &recipe).get_pixel(0, 0).0;
        assert!((p[0] as i16 - p[2] as i16).abs() <= 4);
    }

    #[test]
    fn auto_color_keeps_intentional_warmth() {
        let source = RgbaImage::from_pixel(20, 20, Rgba([160, 120, 90, 255]));
        let mut recipe = EditRecipe::default();
        recipe.auto_color = true;
        let output = apply_recipe(source, &recipe);
        let pixel = output.get_pixel(0, 0);
        assert!(pixel[0] > pixel[1] && pixel[1] > pixel[2]);
    }
}
