use super::model::CollageProject;
use super::tile_plan::{trace_enabled as collage_trace_enabled, OutlineInk, TileFrame, TilePlan};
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
    if collage_trace_enabled() {
        eprintln!(
                "PIC_COLLAGE_TRACE export_tile id={} canvas={}x{} slot=({},{},{}x{}) visible=({},{},{}x{}) center=({:.2},{:.2}) radius={:.1} stroke={} color={:?} rotate={:.2} layout={:?} contain={}",
                item.photo.id,
                width, height,
                geometry.slot_x, geometry.slot_y, geometry.slot_w, geometry.slot_h,
                geometry.x, geometry.y, geometry.w, geometry.h,
                geometry.x as f64 + geometry.w as f64 / 2.0,
                geometry.y as f64 + geometry.h as f64 / 2.0,
                plan.radius,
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
    // The outline lies inside the frame's edge, so it never spills into the
    // neighbouring photo. Fit frames the fitted photo itself; the canvas
    // shows in the rest of its tile.
    let mut image = place_photo(
        source.into_rgba8(),
        (framed.2, framed.3),
        plan.photo_inset(),
        background,
    );
    draw_frame(
        &mut image,
        &plan.frame(framed.2, framed.3),
        project.border.rgb().unwrap_or_default(),
        project.border_opacity,
        project.background.rgb(),
    );
    let (x, y) = (geometry.x + framed.0 as i64, geometry.y + framed.1 as i64);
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

/// Cut a placed photo to its frame: round corners, the outline in `color`,
/// and the clear gap inside it. Outside the frame and in the gap the image
/// becomes transparent, so the canvas shows there. Below full `opacity` the
/// outline shows `under`, the collage background. Every edge is smoothed once.
pub(super) fn draw_frame(
    image: &mut RgbaImage,
    frame: &TileFrame,
    color: [u8; 3],
    opacity: f32,
    under: [u8; 3],
) {
    let photo = frame.photo();
    // Touching the outline, the photo ends where the outline begins.
    let soft = frame.stroke > 0 && frame.gap == 0;
    let ink = OutlineInk::new(color, opacity, under);
    let (width, height) = image.dimensions();
    // Further in than this there is only photo.
    let rim = frame.radius.ceil().max((frame.stroke + frame.gap) as f32) as u32 + 1;
    for y in 0..height {
        let middle = y >= rim && y + rim < height;
        let mut x = 0;
        while x < width {
            if middle && x >= rim && x + rim < width {
                x = width - rim;
            }
            let pixel = &mut image.get_pixel_mut(x, y).0;
            let coverage = frame.outline(x, y);
            let outline = ink.strength(coverage);
            // What the outline leaves is shared by the photo and the canvas.
            let left = (1.0 - outline) / (1.0 - coverage).max(f32::EPSILON);
            let own = photo.coverage(x, y, soft) * left.min(256.0) * pixel[3] as f32 / 255.0;
            let own = own.min(1.0 - outline);
            let covered = outline + own;
            if covered > 0.0 {
                for channel in 0..3 {
                    let mixed = ink.color[channel] * outline + pixel[channel] as f32 * own;
                    pixel[channel] = (mixed / covered).round() as u8;
                }
            }
            pixel[3] = (covered * 255.0).round() as u8;
            x += 1;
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

#[cfg(test)]
mod tests {
    use super::*;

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
            let (tile_x, tile_y, tile) =
                render_tile(&project, &project.items[0], 480, 320, background).unwrap();
            let (x, y, framed_w, framed_h) = plan.content_rect(900, 600);
            assert_eq!(tile.dimensions(), (framed_w, framed_h));
            assert_eq!(
                (tile_x, tile_y),
                (plan.geometry.x + x as i64, plan.geometry.y + y as i64)
            );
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
                image::imageops::crop_imm(&tile, inset, inset, place.0, place.1).to_image();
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
        let frame = TileFrame::new(74, 54, 0.0, 3, 4);
        draw_frame(&mut tile, &frame, [0, 0, 0], 1.0, [30, 40, 50]);
        for (x, y) in [(7, 27), (66, 27), (37, 7), (37, 46)] {
            assert_eq!(tile.get_pixel(x, y).0, [255, 0, 0, 255], "{x},{y}");
        }
        assert_eq!(tile.get_pixel(37, 1).0, [0, 0, 0, 255]);
        assert_eq!(tile.get_pixel(37, 5).0[3], 0);
        // Without a gap the photo starts right after the outline.
        let mut tile = place_photo(source, (66, 46), 3, background);
        let frame = TileFrame::new(66, 46, 0.0, 3, 0);
        draw_frame(&mut tile, &frame, [0, 0, 0], 1.0, [30, 40, 50]);
        for (x, y) in [(3, 23), (62, 23), (33, 3), (33, 42)] {
            assert_eq!(tile.get_pixel(x, y).0, [255, 0, 0, 255], "{x},{y}");
        }
        assert_eq!(tile.get_pixel(33, 2).0, [0, 0, 0, 255]);
    }

    #[test]
    fn a_half_opaque_border_shows_the_canvas() {
        let mut tile = RgbaImage::from_pixel(80, 60, image::Rgba([0, 0, 200, 255]));
        let frame = TileFrame::new(80, 60, 0.0, 3, 0);
        draw_frame(&mut tile, &frame, [255, 255, 255], 0.5, [0, 0, 0]);
        assert_eq!(tile.get_pixel(40, 1).0, [128, 128, 128, 255]);
        assert_eq!(tile.get_pixel(40, 30).0, [0, 0, 200, 255]);
    }

    #[test]
    fn a_wide_photo_gets_quarter_circles_with_the_outline_round_the_same_centre() {
        let mut tile = RgbaImage::from_pixel(120, 60, image::Rgba([200, 100, 50, 255]));
        let frame = TileFrame::new(120, 60, 20.0, 6, 0);
        draw_frame(&mut tile, &frame, [0, 0, 0], 1.0, [255, 255, 255]);
        // Along the diagonal from the corner's centre (20, 20).
        let at = |distance: f32| {
            let step = (20.0 - distance / 2f32.sqrt()) as u32;
            tile.get_pixel(step, step).0
        };
        assert_eq!(at(22.0)[3], 0, "outside the corner");
        assert_eq!(at(17.0), [0, 0, 0, 255], "the outline");
        assert_eq!(at(12.0), [200, 100, 50, 255], "the photo");
        // The corner starts as far in along the top as down the side.
        for i in 0..30 {
            assert_eq!(tile.get_pixel(i, 0), tile.get_pixel(0, i), "{i}");
        }
    }

    #[test]
    fn full_rounding_of_a_square_is_a_circle() {
        let mut tile = RgbaImage::from_pixel(80, 80, image::Rgba([200, 100, 50, 255]));
        let frame = TileFrame::new(80, 80, 40.0, 0, 0);
        draw_frame(&mut tile, &frame, [0, 0, 0], 1.0, [0, 0, 0]);
        let area = tile.pixels().map(|p| p.0[3] as f32 / 255.0).sum::<f32>();
        assert!((area - std::f32::consts::PI * 1600.0).abs() < 5.0, "{area}");
        assert_eq!(tile.get_pixel(40, 1).0, [200, 100, 50, 255]);
    }

    /// A one pixel outline gives nearly the same light all along its corner
    /// as on its straight sides, on a light and on a dark background, and the
    /// sides stay crisp.
    #[test]
    fn a_thin_outline_is_even_round_the_corner_and_crisp_on_the_sides() {
        for (line, under) in [(0u8, 255u8), (255, 0)] {
            let mut tile = RgbaImage::from_pixel(300, 300, image::Rgba([under, under, under, 255]));
            let frame = TileFrame::new(300, 300, 73.6, 1, 0);
            draw_frame(&mut tile, &frame, [line; 3], 1.0, [under; 3]);
            let light = |x: i32, y: i32| {
                let Some(pixel) = tile.get_pixel_checked(x as u32, y as u32) else {
                    return 0.0;
                };
                let alpha = pixel.0[3] as f32 / 255.0;
                let value = pixel.0[0] as f32 * alpha + under as f32 * (1.0 - alpha);
                ((value / 255.0).powf(2.2) - (under as f32 / 255.0).powf(2.2)).abs()
            };
            // The line's light in a spot as small as the eye sees.
            let weight = |px: f32, py: f32| {
                let (mut sum, mut all) = (0.0, 0.0);
                for y in py as i32 - 4..=py as i32 + 4 {
                    for x in px as i32 - 4..=px as i32 + 4 {
                        let far = (x as f32 + 0.5 - px).powi(2) + (y as f32 + 0.5 - py).powi(2);
                        let near = (-far / (2.0 * 0.8 * 0.8)).exp();
                        sum += light(x, y) * near;
                        all += near;
                    }
                }
                sum / all
            };
            let side = weight(150.5, 0.5);
            for degrees in 5..=85 {
                let (sin, cos) = (degrees as f32).to_radians().sin_cos();
                let corner = weight(73.6 - 73.1 * cos, 73.6 - 73.1 * sin) / side;
                assert!(
                    (0.65..1.35).contains(&corner),
                    "{line} on {under} at {degrees}: {corner:.2} of the side's weight"
                );
            }
            assert_eq!(tile.get_pixel(150, 0).0, [line, line, line, 255]);
            assert_eq!(tile.get_pixel(150, 1).0, [under, under, under, 255]);
        }
    }
}
