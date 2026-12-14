use super::model::CollageProject;
use super::tile_plan::{border_band, gap_band, trace_enabled as collage_trace_enabled, TilePlan};
use anyhow::{Context, Result};
use image::{DynamicImage, ImageEncoder, RgbaImage};
use std::fs::File;
use std::io::{BufWriter, Write};
use std::path::Path;

#[derive(Clone, Copy, Debug)]
pub enum ExportFormat {
    Jpeg,
    Png,
}

#[derive(Clone, Copy, Debug)]
pub struct ExportOptions {
    /// Long-edge pixel cap; the collage aspect decides which side binds.
    pub max_edge: u32,
    pub format: ExportFormat,
    /// JPEG-only quality (60-100), ignored for PNG.
    pub jpeg_quality: u8,
}

/// Render the collage to `destination`. `done` counts finished photos, for
/// a progress display (the export has `project.items.len()` of them).
pub fn export(
    project: &CollageProject,
    destination: &Path,
    options: &ExportOptions,
    done: &std::sync::atomic::AtomicUsize,
) -> Result<()> {
    let offline = project
        .items
        .iter()
        .filter(|item| !crate::source::file_available(&item.photo.path))
        .map(|item| item.photo.filename.as_str())
        .collect::<Vec<_>>();
    if !offline.is_empty() {
        let files = offline
            .iter()
            .map(|filename| format!("• {filename}"))
            .collect::<Vec<_>>()
            .join("\n");
        return Err(anyhow::anyhow!(
            "Cannot export collage because these original files are offline:\n{files}"
        ));
    }

    // The long edge is capped by the requested preset; the collage aspect
    // decides which dimension binds.
    let ratio = project.effective_aspect_ratio();
    let (width, height) = if ratio >= 1.0 {
        (
            options.max_edge,
            (options.max_edge as f32 / ratio).round() as u32,
        )
    } else {
        (
            (options.max_edge as f32 * ratio).round() as u32,
            options.max_edge,
        )
    };
    let width = width.max(1);
    let height = height.max(1);
    let [red, green, blue] = project.background.rgb();
    let background = image::Rgba([red, green, blue, 255]);
    let mut canvas = RgbaImage::from_pixel(width, height, background);
    let mut items = project.items.iter().collect::<Vec<_>>();
    items.sort_by_key(|item| item.z);
    // Tiles render a few at a time on plain threads (each decodes and
    // develops one original, itself using the global rayon pool; more at
    // once only adds memory), then composite in stacking order.
    let next = std::sync::atomic::AtomicUsize::new(0);
    let slots = std::sync::Mutex::new((0..items.len()).map(|_| None).collect::<Vec<_>>());
    std::thread::scope(|scope| {
        for _ in 0..EXPORT_WORKERS.min(items.len()) {
            scope.spawn(|| loop {
                let index = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                let Some(item) = items.get(index) else {
                    break;
                };
                let tile = render_tile(project, item, width, height, background);
                done.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                let failed = tile.is_err();
                slots.lock().expect("collage export slots")[index] = Some(tile);
                if failed {
                    // Stop taking work; the error is reported below.
                    next.store(items.len(), std::sync::atomic::Ordering::Relaxed);
                    break;
                }
            });
        }
    });
    let tiles = slots
        .into_inner()
        .expect("collage export slots")
        .into_iter()
        .flatten()
        .collect::<Result<Vec<_>>>()?;
    for (x, y, image) in tiles {
        image::imageops::overlay(&mut canvas, &image, x, y);
    }
    let parent = destination
        .parent()
        .filter(|path| path.as_os_str().len() > 0)
        .unwrap_or_else(|| Path::new("."));
    if !parent.is_dir() {
        let error = anyhow::anyhow!("parent directory does not exist: {}", parent.display());
        return Err(error);
    }

    let file = match File::create(destination) {
        Ok(file) => file,
        Err(error) => {
            return Err(error).with_context(|| {
                format!("could not create collage file at {}", destination.display())
            });
        }
    };
    let mut writer = BufWriter::new(file);
    let encode_result = match options.format {
        ExportFormat::Jpeg => {
            let rgb = DynamicImage::ImageRgba8(canvas).to_rgb8();
            let encoder = image::codecs::jpeg::JpegEncoder::new_with_quality(
                &mut writer,
                options.jpeg_quality.clamp(60, 100),
            );
            encoder.write_image(&rgb, width, height, image::ExtendedColorType::Rgb8)
        }
        ExportFormat::Png => {
            let rgba = DynamicImage::ImageRgba8(canvas).into_rgba8();
            let encoder = image::codecs::png::PngEncoder::new(&mut writer);
            encoder.write_image(
                rgba.as_raw(),
                width,
                height,
                image::ExtendedColorType::Rgba8,
            )
        }
    };
    if let Err(error) = encode_result {
        return Err(error).context("could not encode collage");
    }
    if let Err(error) = writer.flush() {
        return Err(error)
            .with_context(|| format!("could not flush collage at {}", destination.display()));
    }
    Ok(())
}

/// Originals decoded at once during a collage export.
const EXPORT_WORKERS: usize = 3;

/// One photo's finished tile bitmap and where it goes on the canvas.
fn render_tile(
    project: &CollageProject,
    item: &super::model::CollageItem,
    width: u32,
    height: u32,
    background: image::Rgba<u8>,
) -> Result<(i64, i64, RgbaImage)> {
    // The same plan the preview draws: fit, corners, outline, rotation.
    let plan = TilePlan::of(project, item, width, height);
    let geometry = plan.geometry;
    let fraction = plan.radius;
    let (target_width, target_height) = if plan.turned_sideways() {
        (geometry.h, geometry.w)
    } else {
        (geometry.w, geometry.h)
    };
    if collage_trace_enabled() {
        eprintln!(
                "PIC_COLLAGE_TRACE export_tile id={} canvas={}x{} slot=({},{},{}x{}) visible=({},{},{}x{}) center=({:.2},{:.2}) shape={:.3} stroke={} color={:?} rotate={:.2} layout={:?} contain={}",
                item.photo.id,
                width, height,
                geometry.slot_x, geometry.slot_y, geometry.slot_w, geometry.slot_h,
                geometry.x, geometry.y, geometry.w, geometry.h,
                geometry.x as f64 + geometry.w as f64 / 2.0,
                geometry.y as f64 + geometry.h as f64 / 2.0,
                fraction,
                plan.stroke,
                project.border, item.rotation,
                project.layout,
                plan.contain,
            );
    }
    let recipe = crate::edit::EditRecipe::decode(&item.photo.edit_recipe);
    // A Scene2 RAW is developed with its RAW stage; the display stages
    // below then get the recipe without it.
    let base = match crate::edit::render::decode_edit_base(
        &item.photo.path,
        item.photo.library_rotation,
        &recipe,
        target_width.max(1),
        target_height.max(1),
    ) {
        Ok(base) => base,
        Err(error) => {
            return Err(error).with_context(|| {
                format!(
                    "could not decode original {} for collage export",
                    item.photo.filename
                )
            });
        }
    };
    // decode_edit_base has applied source EXIF orientation and the
    // database rotation (PIC presentation metadata), once, before the
    // collage's own placement rotation.
    let recipe = base.display_recipe(&recipe);
    let source = base.image;
    let decoded_size = source.dimensions();
    let size = crate::edit::render::RenderSize {
        source_long_edge: crate::thumbnail::source_long_edge(&item.photo.path).unwrap_or(0),
        max_edge: 0,
    };
    let source = DynamicImage::ImageRgba8(
        crate::edit::render::render_sized(
            source,
            0,
            &recipe,
            size,
            &mut crate::edit::render::NoObserver,
        )
        .expect("a render nobody cancels always completes"),
    );
    // The photo turns inside its own tile, before it is fitted or cropped.
    let source = match plan.quarter_turns {
        1 => source.rotate90(),
        2 => source.rotate180(),
        3 => source.rotate270(),
        _ => source,
    };
    let contain = plan.contain;
    if collage_trace_enabled() {
        eprintln!(
                "PIC_COLLAGE_TRACE export_content id={} decoded={}x{} edited={}x{} target={}x{} contain={} library_rotation={}",
                item.photo.id, decoded_size.0, decoded_size.1, source.width(), source.height(),
                target_width, target_height, contain, item.photo.library_rotation
            );
    }
    // The outline is drawn inside the photo's clipped edge, so it never
    // spills into the neighbouring collage photo or changes tile placement.
    // Fit frames the fitted photo itself, not the letterboxed tile around it.
    let frame_photo = |image: &mut RgbaImage| {
        if let Some(color) = project.border.rgb() {
            // The gap is cut out of the photo first: it is transparent, so the
            // collage background shows between the outline and the photo.
            clear_photo_gap(image, fraction, plan.stroke, plan.gap);
            // A see-through outline shows the canvas when a gap detaches it
            // from the photo, else the photo's own edge.
            let under = (plan.gap > 0).then_some(project.background.rgb());
            draw_photo_border(
                image,
                fraction,
                color,
                plan.stroke,
                project.border_opacity,
                under,
            );
        }
    };
    // Contain builds a complete background-backed tile before rounding.
    // The alpha mask therefore affects the letterbox as well as the photo.
    let mut image = if contain {
        let rect = plan.content_rect(source.width(), source.height());
        fit_inside_tile(
            source,
            geometry.w,
            geometry.h,
            rect,
            background,
            project.round_corners.then_some(fraction),
            frame_photo,
        )
    } else {
        cover(source, geometry.w, geometry.h)
    };
    if project.round_corners {
        round_corners(&mut image, fraction);
    }
    if !contain {
        frame_photo(&mut image);
    }
    let (x, y) = (geometry.x, geometry.y);
    if collage_trace_enabled() {
        eprintln!(
            "PIC_COLLAGE_TRACE export_composite id={} bitmap={}x{} dest=({},{}) turns={}",
            item.photo.id,
            image.width(),
            image.height(),
            x,
            y,
            plan.quarter_turns,
        );
    }
    Ok((x, y, image))
}

/// Match the GTK percentage-based rounding after the visible tile has been
/// made square at full radius. The 2x2 samples soften the cutout edge.
pub(super) fn round_corners(image: &mut RgbaImage, radius_ratio: f32) {
    let fraction = radius_ratio.clamp(0.0, 0.5);
    if fraction <= 0.0 {
        return;
    }
    let width = image.width() as f32;
    let height = image.height() as f32;
    let radius_x = width * fraction;
    let radius_y = height * fraction;
    for y in 0..image.height() {
        let middle_y = y as f32 + 0.5;
        let center_y = if middle_y < radius_y {
            radius_y
        } else if middle_y > height - radius_y {
            height - radius_y
        } else {
            continue;
        };
        for x in 0..image.width() {
            let middle_x = x as f32 + 0.5;
            let center_x = if middle_x < radius_x {
                radius_x
            } else if middle_x > width - radius_x {
                width - radius_x
            } else {
                continue;
            };
            let mut inside = 0u16;
            for offset_y in [0.25f32, 0.75] {
                for offset_x in [0.25f32, 0.75] {
                    let dx = (x as f32 + offset_x - center_x) / radius_x;
                    let dy = (y as f32 + offset_y - center_y) / radius_y;
                    if dx * dx + dy * dy <= 1.0 {
                        inside += 1;
                    }
                }
            }
            if inside < 4 {
                let pixel = image.get_pixel_mut(x, y);
                pixel.0[3] = ((pixel.0[3] as u16 * inside + 2) / 4) as u8;
            }
        }
    }
}

/// Draw an inset photo outline that follows straight, rounded and circular
/// edges. Use the same normalized radius as the GTK preview. The existing
/// alpha mask (if rounded) is preserved, including anti-aliased corner pixels.
/// At `opacity` below 1 the outline shows `under` (or, for None, the pixel's
/// own colour) through it.
pub(super) fn draw_photo_border(
    image: &mut RgbaImage,
    radius_ratio: f32,
    color: [u8; 3],
    thickness: u32,
    opacity: f32,
    under: Option<[u8; 3]>,
) {
    let opacity = opacity.clamp(0.0, 1.0);
    let width = image.width();
    let height = image.height();
    let Some(band) = border_band(width, height, radius_ratio, thickness) else {
        return;
    };
    let left = band.inset;
    let top = band.inset;
    let right = width as f32 - left;
    let bottom = height as f32 - top;
    let radius_x = band.inner_rx;
    let radius_y = band.inner_ry;
    for y in 0..height {
        for x in 0..width {
            if image.get_pixel(x, y).0[3] == 0 {
                continue;
            }
            let mut interior_samples = 0u16;
            for offset_y in [0.25f32, 0.75] {
                for offset_x in [0.25f32, 0.75] {
                    let px = x as f32 + offset_x;
                    let py = y as f32 + offset_y;
                    if px < left || px > right || py < top || py > bottom {
                        continue;
                    }
                    let in_inner = if radius_x <= 0.0 || radius_y <= 0.0 {
                        true
                    } else {
                        let center_x = px.clamp(left + radius_x, right - radius_x);
                        let center_y = py.clamp(top + radius_y, bottom - radius_y);
                        let dx = (px - center_x) / radius_x;
                        let dy = (py - center_y) / radius_y;
                        dx * dx + dy * dy <= 1.0
                    };
                    if in_inner {
                        interior_samples += 1;
                    }
                }
            }
            if interior_samples == 4 {
                continue;
            }
            let coverage = (4 - interior_samples) as f32 / 4.0;
            let pixel = image.get_pixel_mut(x, y);
            for (channel, outline_color) in color.into_iter().enumerate() {
                let own = pixel.0[channel] as f32;
                let behind = under.map_or(own, |under| under[channel] as f32);
                let outline = behind * (1.0 - opacity) + outline_color as f32 * opacity;
                pixel.0[channel] = (own * (1.0 - coverage) + outline * coverage).round() as u8;
            }
        }
    }
}

/// Make the gap ring (between the outline's inner edge and the photo)
/// transparent, with the same 2x2 sampling as the outline.
pub(super) fn clear_photo_gap(image: &mut RgbaImage, radius_ratio: f32, stroke: u32, gap: u32) {
    let (width, height) = (image.width(), image.height());
    let Some(band) = gap_band(width, height, radius_ratio, stroke, gap) else {
        return;
    };
    let (w, h) = (width as f32, height as f32);
    let inside = |px: f32, py: f32, inset: f32, rx: f32, ry: f32| {
        let (left, top, right, bottom) = (inset, inset, w - inset, h - inset);
        if px < left || px > right || py < top || py > bottom {
            return false;
        }
        if rx <= 0.0 || ry <= 0.0 {
            return true;
        }
        let dx = (px - px.clamp(left + rx, right - rx)) / rx;
        let dy = (py - py.clamp(top + ry, bottom - ry)) / ry;
        dx * dx + dy * dy <= 1.0
    };
    for y in 0..height {
        for x in 0..width {
            let mut gap_samples = 0u16;
            for offset_y in [0.25f32, 0.75] {
                for offset_x in [0.25f32, 0.75] {
                    let (px, py) = (x as f32 + offset_x, y as f32 + offset_y);
                    if inside(px, py, band.outer_inset, band.outer_rx, band.outer_ry)
                        && !inside(px, py, band.inner_inset, band.inner_rx, band.inner_ry)
                    {
                        gap_samples += 1;
                    }
                }
            }
            if gap_samples > 0 {
                let pixel = image.get_pixel_mut(x, y);
                pixel.0[3] = ((pixel.0[3] as u16 * (4 - gap_samples) + 2) / 4) as u8;
            }
        }
    }
}

fn cover(source: DynamicImage, width: u32, height: u32) -> RgbaImage {
    let width = width.max(1);
    let height = height.max(1);
    let source_ratio = source.width() as f32 / source.height().max(1) as f32;
    let target_ratio = width as f32 / height as f32;
    let image = if source_ratio > target_ratio {
        let crop_width = (source.height() as f32 * target_ratio) as u32;
        let left = source.width().saturating_sub(crop_width) / 2;
        source.crop_imm(left, 0, crop_width.max(1), source.height())
    } else {
        let crop_height = (source.width() as f32 / target_ratio) as u32;
        let top = source.height().saturating_sub(crop_height) / 2;
        source.crop_imm(0, top, source.width(), crop_height.max(1))
    };
    image
        .resize_to_fill(width, height, image::imageops::FilterType::Lanczos3)
        .to_rgba8()
}

fn fit_inside_tile(
    source: DynamicImage,
    width: u32,
    height: u32,
    (x, y, fitted_width, fitted_height): (u32, u32, u32, u32),
    background: image::Rgba<u8>,
    photo_corner_radius: Option<f32>,
    frame_photo: impl FnOnce(&mut RgbaImage),
) -> RgbaImage {
    let width = width.max(1);
    let height = height.max(1);
    let image = source.resize_exact(
        fitted_width,
        fitted_height,
        image::imageops::FilterType::Lanczos3,
    );
    let mut image = image.to_rgba8();
    // Mask the visible fitted photo before it is placed in the full tile.
    // This radius is deliberately based on the photo, not the tile.
    if let Some(corner_radius) = photo_corner_radius {
        round_corners(&mut image, corner_radius);
    }
    frame_photo(&mut image);
    let mut output = RgbaImage::from_pixel(width, height, background);
    image::imageops::overlay(&mut output, &image, x as i64, y as i64);
    output
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn border_none_is_unchanged_and_square_outline_stays_inside() {
        let original = RgbaImage::from_pixel(80, 60, image::Rgba([10, 20, 30, 255]));
        let mut bordered = original.clone();
        draw_photo_border(&mut bordered, 0.0, [255, 255, 255], 3, 1.0, None);
        assert_eq!(bordered.get_pixel(0, 25).0, [255, 255, 255, 255]);
        assert_eq!(bordered.get_pixel(40, 30).0, [10, 20, 30, 255]);
        assert_eq!(bordered.get_pixel(40, 1).0, [255, 255, 255, 255]);
        assert_eq!(original.get_pixel(0, 25).0, [10, 20, 30, 255]);
    }

    #[test]
    fn the_gap_between_outline_and_photo_is_transparent() {
        let mut tile = RgbaImage::from_pixel(80, 60, image::Rgba([10, 20, 30, 255]));
        clear_photo_gap(&mut tile, 0.0, 3, 4);
        draw_photo_border(&mut tile, 0.0, [255, 255, 255], 3, 1.0, None);
        // Outline, then the clear gap, then the untouched photo.
        assert_eq!(tile.get_pixel(40, 1).0, [255, 255, 255, 255]);
        assert_eq!(tile.get_pixel(40, 4).0[3], 0);
        assert_eq!(tile.get_pixel(5, 30).0[3], 0);
        assert_eq!(tile.get_pixel(40, 8).0, [10, 20, 30, 255]);
        // No gap leaves the photo as it was.
        let mut plain = RgbaImage::from_pixel(80, 60, image::Rgba([10, 20, 30, 255]));
        clear_photo_gap(&mut plain, 0.0, 3, 0);
        assert!(plain.pixels().all(|p| p.0[3] == 255));
    }

    #[test]
    fn a_half_opaque_border_shows_the_photo_or_with_a_gap_the_canvas() {
        let mut tile = RgbaImage::from_pixel(80, 60, image::Rgba([0, 0, 200, 255]));
        draw_photo_border(&mut tile, 0.0, [255, 255, 255], 3, 0.5, None);
        assert_eq!(tile.get_pixel(40, 1).0, [128, 128, 228, 255]);
        let mut tile = RgbaImage::from_pixel(80, 60, image::Rgba([0, 0, 200, 255]));
        draw_photo_border(&mut tile, 0.0, [255, 255, 255], 3, 0.5, Some([0, 0, 0]));
        assert_eq!(tile.get_pixel(40, 1).0, [128, 128, 128, 255]);
        assert_eq!(tile.get_pixel(40, 30).0, [0, 0, 200, 255]);
    }

    #[test]
    fn black_circle_border_tracks_alpha_and_preserves_centre() {
        let mut tile = RgbaImage::from_pixel(80, 80, image::Rgba([200, 100, 50, 255]));
        round_corners(&mut tile, 0.5);
        draw_photo_border(&mut tile, 0.5, [0, 0, 0], 4, 1.0, None);
        assert_eq!(tile.get_pixel(0, 0).0[3], 0);
        assert_eq!(tile.get_pixel(40, 1).0, [0, 0, 0, 255]);
        assert_eq!(tile.get_pixel(40, 40).0, [200, 100, 50, 255]);
    }

    #[test]
    fn grey_outline_on_rounded_tile_has_no_square_corners() {
        let mut tile = RgbaImage::from_pixel(80, 80, image::Rgba([255, 10, 10, 255]));
        round_corners(&mut tile, 0.5);
        draw_photo_border(&mut tile, 0.5, [136, 136, 136], 3, 1.0, None);
        assert_eq!(tile.get_pixel(0, 0).0[3], 0);
        assert_eq!(tile.get_pixel(40, 1).0, [136, 136, 136, 255]);
        assert_eq!(tile.get_pixel(40, 40).0, [255, 10, 10, 255]);
    }

    #[test]
    fn full_radius_masks_square_tiles_as_circles() {
        let mut tile = RgbaImage::from_pixel(80, 80, image::Rgba([200, 100, 50, 255]));
        round_corners(&mut tile, 0.5);
        assert_eq!(tile.get_pixel(0, 0).0[3], 0);
        assert_eq!(tile.get_pixel(79, 79).0[3], 0);
        assert_eq!(tile.get_pixel(40, 40).0[3], 255);
        assert_eq!(tile.get_pixel(40, 1).0[3], 255);
        assert_eq!(tile.get_pixel(8, 8).0[3], 0);
    }

    #[test]
    fn full_rounding_rectangular_slot_produces_a_circle_not_an_oval() {
        let (offset_x, offset_y, width, height) =
            super::super::model::rounded_tile_bounds(80, 40, 0.5);
        assert_eq!((offset_x, offset_y, width, height), (20, 0, 40, 40));
        let mut tile = RgbaImage::from_pixel(width, height, image::Rgba([200, 100, 50, 255]));
        round_corners(&mut tile, 0.5);
        assert_eq!(tile.get_pixel(0, 0).0[3], 0);
        assert_eq!(tile.get_pixel(39, 39).0[3], 0);
        assert_eq!(tile.get_pixel(20, 20).0[3], 255);
        assert_eq!(tile.get_pixel(1, 20).0[3], 255);
        assert_eq!(tile.get_pixel(10, 0).0[3], 0);
    }

    #[test]
    fn contain_rounds_the_complete_background_backed_tile() {
        let source = DynamicImage::ImageRgba8(RgbaImage::from_pixel(
            80,
            20,
            image::Rgba([220, 20, 20, 255]),
        ));
        let background = image::Rgba([30, 40, 50, 255]);
        let rect = super::super::model::fit_content_rect(80, 20, 40, 40);
        let mut tile = fit_inside_tile(source, 40, 40, rect, background, Some(0.2), |_| {});

        // Before masking, the letterbox is part of the opaque tile.
        assert_eq!(*tile.get_pixel(20, 0), background);
        round_corners(&mut tile, 0.2);

        // The mask removes complete-tile corners, while the letterbox remains
        // visible along the straight edge of the rounded tile.
        assert_eq!(tile.get_pixel(0, 0).0[3], 0);
        assert_eq!(*tile.get_pixel(20, 0), background);
    }

    #[test]
    fn fit_frames_the_fitted_photo_not_the_letterboxed_tile() {
        let source = DynamicImage::ImageRgba8(RgbaImage::from_pixel(
            80,
            20,
            image::Rgba([220, 20, 20, 255]),
        ));
        let background = image::Rgba([30, 40, 50, 255]);
        let rect = super::super::model::fit_content_rect(80, 20, 40, 40);
        let tile = fit_inside_tile(source, 40, 40, rect, background, None, |photo| {
            draw_photo_border(photo, 0.0, [255, 255, 255], 2, 1.0, None)
        });
        // The 40x10 photo sits at y=15..25: the outline runs along its edge,
        // while the letterbox above and below stays plain background.
        assert_eq!(*tile.get_pixel(20, 0), background);
        assert_eq!(*tile.get_pixel(20, 14), background);
        assert_eq!(tile.get_pixel(20, 15).0, [255, 255, 255, 255]);
        assert_eq!(tile.get_pixel(20, 24).0, [255, 255, 255, 255]);
        assert_eq!(tile.get_pixel(20, 20).0, [220, 20, 20, 255]);
        assert_eq!(*tile.get_pixel(20, 39), background);
    }

    #[test]
    fn contain_rounds_the_fitted_photo_independently() {
        let source = DynamicImage::ImageRgba8(RgbaImage::from_pixel(
            80,
            20,
            image::Rgba([220, 20, 20, 255]),
        ));
        let background = image::Rgba([30, 40, 50, 255]);
        let rect = super::super::model::fit_content_rect(80, 20, 40, 40);
        let tile = fit_inside_tile(source, 40, 40, rect, background, Some(0.4), |_| {});

        // The fitted 40x10 photo starts at y=15. Its own corner is masked,
        // while the adjacent letterbox remains opaque tile background.
        assert_eq!(*tile.get_pixel(0, 15), background);
        assert_eq!(*tile.get_pixel(20, 0), background);
    }
}
