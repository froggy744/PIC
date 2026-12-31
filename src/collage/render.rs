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
    let canvas = compose(project, options.max_edge, done)?;
    let (width, height) = canvas.dimensions();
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

/// An export's size in pixels. The long edge is capped by the requested
/// preset; the collage aspect decides which side that is.
pub(super) fn canvas_size(project: &CollageProject, max_edge: u32) -> (u32, u32) {
    let ratio = project.effective_aspect_ratio();
    let (width, height) = if ratio >= 1.0 {
        (max_edge, (max_edge as f32 / ratio).round() as u32)
    } else {
        ((max_edge as f32 * ratio).round() as u32, max_edge)
    };
    (width.max(1), height.max(1))
}

/// The finished collage's pixels, `max_edge` on its long side: what
/// [`export`] writes.
pub(super) fn compose(
    project: &CollageProject,
    max_edge: u32,
    done: &std::sync::atomic::AtomicUsize,
) -> Result<RgbaImage> {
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

    let (width, height) = canvas_size(project, max_edge);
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
    Ok(canvas)
}

/// Originals decoded at once during a collage export.
const EXPORT_WORKERS: usize = 3;

/// A photo with its edit at the exact size its tile shows it, made by one
/// reduction, before the tile turns or crops it. The export draws it, and so does the canvas at 1:1.
pub(super) fn tile_photo(
    photo: &super::model::CollagePhoto,
    plan: &TilePlan,
) -> Result<DynamicImage> {
    let recipe = crate::edit::EditRecipe::decode(&photo.edit_recipe);
    let decode_edge = decode_edge(plan, photo, &recipe);
    // A Scene2 RAW is developed with its RAW stage; the display stages
    // below then get the recipe without it.
    let base = match crate::edit::render::decode_edit_base(
        &photo.path,
        photo.library_rotation,
        &recipe,
        decode_edge,
        decode_edge,
    ) {
        Ok(base) => base,
        Err(error) => {
            return Err(error).with_context(|| {
                format!(
                    "could not decode original {} for collage export",
                    photo.filename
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
    // The one reduction to the tile's size, as a photo export makes it.
    let (edited_width, edited_height) =
        crate::edit::render::estimated_output_dimensions(decoded_size.0, decoded_size.1, &recipe);
    let (photo_width, photo_height) = plan.photo_size(edited_width, edited_height);
    let size = crate::edit::render::RenderSize {
        source_long_edge: crate::thumbnail::source_long_edge(&photo.path).unwrap_or(0),
        max_edge: photo_width.max(photo_height),
    };
    let edited = DynamicImage::ImageRgba8(
        crate::edit::render::render_sized(
            source,
            0,
            &recipe,
            size,
            &mut crate::edit::render::NoObserver,
        )
        .expect("a render nobody cancels always completes"),
    );
    if collage_trace_enabled() {
        eprintln!(
            "PIC_COLLAGE_TRACE export_content id={} decoded={}x{} edited={}x{} target={}x{} contain={} library_rotation={}",
            photo.id, decoded_size.0, decoded_size.1, edited.width(), edited.height(),
            photo_width, photo_height, plan.contain, photo.library_rotation
        );
    }
    // Exact to the pixel, and a photo smaller than its place is enlarged.
    let (width, height) = plan.photo_size(edited.width(), edited.height());
    let (width, height) = if plan.turned_sideways() {
        (height, width)
    } else {
        (width, height)
    };
    if (edited.width(), edited.height()) == (width, height) {
        return Ok(edited);
    }
    Ok(edited.resize_exact(width, height, image::imageops::FilterType::Lanczos3))
}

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
    let source = tile_photo(&item.photo, &plan)?;
    // The plan asks for the photo's shape before the tile turns it.
    let framed = plan.content_rect(source.width(), source.height());
    // The photo turns inside its own tile, before it is fitted or cropped.
    let source = match plan.quarter_turns {
        1 => source.rotate90(),
        2 => source.rotate180(),
        3 => source.rotate270(),
        _ => source,
    };
    // The outline is drawn inside its frame's edge, so it never spills into
    // the neighbouring collage photo or changes tile placement. Fit frames the fitted photo itself, not the letterboxed tile around it.
    let frame_photo = |image: &mut RgbaImage| {
        if let Some(color) = project.border.rgb() {
            // The photo already stands inside the gap. Clearing the ring lets
            // the collage background through and rounds the photo's corners.
            clear_photo_gap(image, fraction, plan.stroke, plan.gap);
            draw_photo_border(
                image,
                fraction,
                color,
                plan.stroke,
                project.border_opacity,
                project.background.rgb(),
            );
        }
    };
    // Contain builds a complete background-backed tile before rounding.
    // The alpha mask therefore affects the letterbox as well as the photo.
    let mut image = place_photo(
        source.into_rgba8(),
        (framed.2, framed.3),
        plan.photo_inset(),
        background,
    );
    if plan.contain {
        image = fit_inside_tile(
            image,
            geometry.w,
            geometry.h,
            (framed.0, framed.1),
            background,
            project.round_corners.then_some(fraction),
            frame_photo,
        );
    }
    if project.round_corners {
        round_corners(&mut image, fraction);
    }
    if !plan.contain {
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
/// The photo stands inside it, so below full `opacity` it shows `under`, the
/// collage background.
pub(super) fn draw_photo_border(
    image: &mut RgbaImage,
    radius_ratio: f32,
    color: [u8; 3],
    thickness: u32,
    opacity: f32,
    under: [u8; 3],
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
                let behind = under[channel] as f32;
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

/// How large to decode a photo so its tile is made by one reduction: at
/// least the pixels its place needs after the edit's crop, with room so a
/// decoder's own quick resize cannot soften the result.
fn decode_edge(
    plan: &TilePlan,
    photo: &super::model::CollagePhoto,
    recipe: &crate::edit::EditRecipe,
) -> u32 {
    let aspect = (photo.aspect_ratio.max(0.01) * 1_000_000.0).round() as u32;
    let (width, height) = plan.photo_size(aspect, 1_000_000);
    let (width, height) = if plan.turned_sideways() {
        (height as f32, width as f32)
    } else {
        (width as f32, height as f32)
    };
    let crop = recipe.crop.normalized();
    let whole_width = width / (crop.right - crop.left).max(0.01);
    let whole_height = height / (crop.bottom - crop.top).max(0.01);
    // Straightening and perspective cut into the photo as well.
    let (left_width, left_height) = crate::edit::render::estimated_output_dimensions(
        whole_width.ceil() as u32,
        whole_height.ceil() as u32,
        recipe,
    );
    let grow = (width / left_width as f32)
        .max(height / left_height as f32)
        .max(1.0);
    let needed = (whole_width.max(whole_height) * grow).ceil() as u32;
    let path = Path::new(&photo.path);
    let is_raw = crate::image_format::uses(path, crate::image_format::DecoderKind::Raw);
    if recipe.scene2_settings(is_raw).is_some() {
        // A develop comes in two sizes: take the one that is enough, as it is.
        return match crate::develop::scene2_half_size_long_edge(path) {
            Ok(half) if half as u64 >= u64::from(needed) => half as u32,
            _ => u32::MAX,
        };
    }
    // A photo not much larger than that is decoded whole: a small first
    // reduction (2800 to 2784) only softens it.
    let enough = needed.saturating_mul(3);
    if !is_raw && photo.source_long_edge <= enough.saturating_mul(2) {
        u32::MAX
    } else {
        enough
    }
}

/// The photo centred in a `width`×`height` frame, `inset` from its edges; the
/// frame's place crops what is larger. The rim around it is background, for
/// the outline and the gap.
fn place_photo(
    photo: RgbaImage,
    (width, height): (u32, u32),
    inset: u32,
    background: image::Rgba<u8>,
) -> RgbaImage {
    let (place_w, place_h) = (width - 2 * inset, height - 2 * inset);
    let photo = if photo.dimensions() == (place_w, place_h) {
        photo
    } else {
        let left = photo.width().saturating_sub(place_w) / 2;
        let top = photo.height().saturating_sub(place_h) / 2;
        image::imageops::crop_imm(&photo, left, top, place_w, place_h).to_image()
    };
    if inset == 0 {
        return photo;
    }
    let mut framed = RgbaImage::from_pixel(width, height, background);
    image::imageops::overlay(&mut framed, &photo, inset as i64, inset as i64);
    framed
}

fn fit_inside_tile(
    mut image: RgbaImage,
    width: u32,
    height: u32,
    (x, y): (u32, u32),
    background: image::Rgba<u8>,
    photo_corner_radius: Option<f32>,
    frame_photo: impl FnOnce(&mut RgbaImage),
) -> RgbaImage {
    let width = width.max(1);
    let height = height.max(1);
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

    fn fitted(source: DynamicImage, rect: (u32, u32, u32, u32)) -> RgbaImage {
        source
            .resize_exact(rect.2, rect.3, image::imageops::FilterType::Lanczos3)
            .into_rgba8()
    }

    #[test]
    fn border_none_is_unchanged_and_square_outline_stays_inside() {
        let original = RgbaImage::from_pixel(80, 60, image::Rgba([10, 20, 30, 255]));
        let mut bordered = original.clone();
        draw_photo_border(&mut bordered, 0.0, [255, 255, 255], 3, 1.0, [0, 0, 0]);
        assert_eq!(bordered.get_pixel(0, 25).0, [255, 255, 255, 255]);
        assert_eq!(bordered.get_pixel(40, 30).0, [10, 20, 30, 255]);
        assert_eq!(bordered.get_pixel(40, 1).0, [255, 255, 255, 255]);
        assert_eq!(original.get_pixel(0, 25).0, [10, 20, 30, 255]);
    }

    #[test]
    fn the_gap_between_outline_and_photo_is_transparent() {
        let mut tile = RgbaImage::from_pixel(80, 60, image::Rgba([10, 20, 30, 255]));
        clear_photo_gap(&mut tile, 0.0, 3, 4);
        draw_photo_border(&mut tile, 0.0, [255, 255, 255], 3, 1.0, [0, 0, 0]);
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
    fn an_exported_photo_is_shrunk_once_and_turns_undistorted() {
        let directory = std::env::temp_dir().join(format!("pic-tile-{}", std::process::id()));
        std::fs::create_dir_all(&directory).unwrap();
        let path = directory.join("lines.png");
        // Lettering-like detail: slanted strokes a few pixels wide.
        let photo = RgbaImage::from_fn(900, 600, |x, y| {
            let dark = (x + y / 3) % 11 < 4 || y % 17 < 3;
            let v = if dark { 20 } else { 240 };
            image::Rgba([v, v, v, 255])
        });
        photo.save(&path).unwrap();
        let connection = rusqlite::Connection::open_in_memory().unwrap();
        connection.execute_batch(crate::db::SCHEMA).unwrap();
        connection
            .execute(
                "INSERT INTO photos(id,path,width,height) VALUES (1,?1,900,600)",
                [path.to_string_lossy()],
            )
            .unwrap();
        let record = crate::db::photo(&connection, 1).unwrap().unwrap();
        let mut project =
            CollageProject::new(vec![crate::photo_object::PhotoObject::from_photo(&record)]);
        project.border = super::super::model::PhotoBorder::Black;
        project.border_gap = 0.02;
        let background = image::Rgba([255, 255, 255, 255]);
        for (fit, rotation) in [(true, 0.0), (true, 90.0), (false, 0.0), (false, 90.0)] {
            project.keep_photo_aspect = fit;
            project.items[0].rotation = rotation;
            let plan = TilePlan::of(&project, &project.items[0], 480, 320);
            let (_, _, tile) =
                render_tile(&project, &project.items[0], 480, 320, background).unwrap();
            let (x, y, framed_w, framed_h) = plan.content_rect(900, 600);
            let (w, h) = plan.photo_size(900, 600);
            let inset = plan.photo_inset();
            let once = crate::edit::export_batch::fit_max_edge(photo.clone(), w.max(h)).unwrap();
            let once = match plan.quarter_turns {
                1 => image::imageops::rotate90(&once),
                _ => once,
            };
            assert_eq!(once.dimensions(), (w, h), "fit={fit} rotation={rotation}");
            let place = (framed_w - 2 * inset, framed_h - 2 * inset);
            let (left, top) = ((w - place.0) / 2, (h - place.1) / 2);
            let expected = image::imageops::crop_imm(&once, left, top, place.0, place.1).to_image();
            let placed =
                image::imageops::crop_imm(&tile, x + inset, y + inset, place.0, place.1).to_image();
            assert!(placed == expected, "fit={fit} rotation={rotation}");
        }
        std::fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn the_outline_and_the_gap_leave_the_photo_whole() {
        // A green photo whose outermost pixels are red.
        let source = RgbaImage::from_fn(60, 40, |x, y| {
            let rim = x == 0 || y == 0 || x == 59 || y == 39;
            image::Rgba(if rim {
                [255, 0, 0, 255]
            } else {
                [0, 200, 0, 255]
            })
        });
        let background = image::Rgba([30, 40, 50, 255]);
        let mut tile = place_photo(source.clone(), (74, 54), 7, background);
        clear_photo_gap(&mut tile, 0.0, 3, 4);
        draw_photo_border(&mut tile, 0.0, [0, 0, 0], 3, 1.0, [30, 40, 50]);
        for (x, y) in [(7, 27), (66, 27), (37, 7), (37, 46)] {
            assert_eq!(tile.get_pixel(x, y).0, [255, 0, 0, 255], "{x},{y}");
        }
        assert_eq!(tile.get_pixel(37, 1).0, [0, 0, 0, 255]);
        assert_eq!(tile.get_pixel(37, 5).0[3], 0);
        // Without a gap the photo starts right after the outline.
        let mut tile = place_photo(source, (66, 46), 3, background);
        draw_photo_border(&mut tile, 0.0, [0, 0, 0], 3, 1.0, [30, 40, 50]);
        for (x, y) in [(3, 23), (62, 23), (33, 3), (33, 42)] {
            assert_eq!(tile.get_pixel(x, y).0, [255, 0, 0, 255], "{x},{y}");
        }
        assert_eq!(tile.get_pixel(33, 2).0, [0, 0, 0, 255]);
    }

    #[test]
    fn a_half_opaque_border_shows_the_canvas() {
        let mut tile = RgbaImage::from_pixel(80, 60, image::Rgba([0, 0, 200, 255]));
        draw_photo_border(&mut tile, 0.0, [255, 255, 255], 3, 0.5, [0, 0, 0]);
        assert_eq!(tile.get_pixel(40, 1).0, [128, 128, 128, 255]);
        assert_eq!(tile.get_pixel(40, 30).0, [0, 0, 200, 255]);
    }

    #[test]
    fn black_circle_border_tracks_alpha_and_preserves_centre() {
        let mut tile = RgbaImage::from_pixel(80, 80, image::Rgba([200, 100, 50, 255]));
        round_corners(&mut tile, 0.5);
        draw_photo_border(&mut tile, 0.5, [0, 0, 0], 4, 1.0, [0, 0, 0]);
        assert_eq!(tile.get_pixel(0, 0).0[3], 0);
        assert_eq!(tile.get_pixel(40, 1).0, [0, 0, 0, 255]);
        assert_eq!(tile.get_pixel(40, 40).0, [200, 100, 50, 255]);
    }

    #[test]
    fn grey_outline_on_rounded_tile_has_no_square_corners() {
        let mut tile = RgbaImage::from_pixel(80, 80, image::Rgba([255, 10, 10, 255]));
        round_corners(&mut tile, 0.5);
        draw_photo_border(&mut tile, 0.5, [136, 136, 136], 3, 1.0, [0, 0, 0]);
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
        let mut tile = fit_inside_tile(
            fitted(source, rect),
            40,
            40,
            (rect.0, rect.1),
            background,
            Some(0.2),
            |_| {},
        );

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
        let tile = fit_inside_tile(
            fitted(source, rect),
            40,
            40,
            (rect.0, rect.1),
            background,
            None,
            |photo| draw_photo_border(photo, 0.0, [255, 255, 255], 2, 1.0, [0, 0, 0]),
        );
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
        let tile = fit_inside_tile(
            fitted(source, rect),
            40,
            40,
            (rect.0, rect.1),
            background,
            Some(0.4),
            |_| {},
        );

        // The fitted 40x10 photo starts at y=15. Its own corner is masked,
        // while the adjacent letterbox remains opaque tile background.
        assert_eq!(*tile.get_pixel(0, 15), background);
        assert_eq!(*tile.get_pixel(20, 0), background);
    }
}
