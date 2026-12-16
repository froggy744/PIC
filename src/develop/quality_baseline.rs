//! Opt-in, test-only measurements. No alternate look is reachable by the app.

use std::{path::Path, time::Instant};

use image::{DynamicImage, ImageBuffer, Rgb as ImageRgb};
use rawler::imgop::xyz::Illuminant;
use rayon::prelude::*;

use super::super::{camera_image, pixel, profile, scene2_draft_float, Scene2Settings};
use super::*;

type Matrix = [[f32; 3]; 3];

fn apply(matrix: Matrix, pixel: Rgb) -> Rgb {
    matrix.map(|m| m[0] * pixel[0] + m[1] * pixel[1] + m[2] * pixel[2])
}

/// Keep the Scene2 look stages in their current order and replace one stage.
/// The stock image calls the production look directly.
fn isolate(scene: Rgb, common_compression: bool, linear_base_tone: bool) -> Rgb {
    let y = luminance(scene);
    let vivid = scene.map(|c| y + CHROMA_GAIN * (c - y));
    let peak = vivid.into_iter().fold(f32::NEG_INFINITY, f32::max);
    if !peak.is_finite() || peak <= 0.0 {
        return [0.0; 3];
    }
    let inside = if common_compression {
        let d = (peak - vivid.into_iter().fold(f32::INFINITY, f32::min)) / peak;
        let scale = if d > 0.0 {
            compress_distance(d) / d
        } else {
            1.0
        };
        vivid.map(|c| (peak - (peak - c) * scale).max(0.0))
    } else {
        vivid.map(|c| compress_channel(c, peak).max(0.0))
    };
    let y = luminance(inside);
    if y <= 0.0 || !y.is_finite() {
        return [0.0; 3];
    }
    let toned = if linear_base_tone {
        y.min(1.0)
    } else {
        tone(y, KNEE)
    };
    let t = ((toned - WHITE_ROLL_START) / (1.0 - WHITE_ROLL_START)).clamp(0.0, 1.0);
    let roll = t * t * (3.0 - 2.0 * t);
    let rolled = inside.map(|c| {
        let c = c * (toned / y);
        c + roll * (toned - c)
    });
    let fit = rolled.into_iter().fold(1.0f32, f32::max);
    rolled.map(|c| encode_srgb(c / fit))
}

fn rss_kib() -> u64 {
    std::fs::read_to_string("/proc/self/status")
        .unwrap()
        .lines()
        .find_map(|line| line.strip_prefix("VmRSS:"))
        .unwrap()
        .split_whitespace()
        .next()
        .unwrap()
        .parse()
        .unwrap()
}

#[test]
#[ignore = "requires PIC_RAW_BASELINE_INPUT and PIC_RAW_BASELINE_OUTPUT"]
fn raw_color_tone_stage11() {
    let input = std::env::var("PIC_RAW_BASELINE_INPUT").unwrap();
    let output = std::env::var("PIC_RAW_BASELINE_OUTPUT").unwrap();
    let path = Path::new(&input);
    let file_name = path.file_stem().unwrap().to_string_lossy();
    let _viewer_use = crate::full_resolution::FullResolutionUse::acquire();
    let base_rss = rss_kib();
    let start = Instant::now();
    let camera = camera_image(path, &|| false).unwrap();
    let sensor_ms = start.elapsed().as_secs_f64() * 1000.0;
    let params = pixel::PixelParams::new(&camera, &Scene2Settings::default().raw_params()).unwrap();
    let float = pixel::render_float(&camera, &params, &|| false).unwrap();
    let developed_ms = start.elapsed().as_secs_f64() * 1000.0;
    let native_rss = rss_kib();

    let orientation = crate::thumbnail::exif_orientation(&input);
    let bytes = std::fs::read(path).unwrap();
    let (w, h) = crate::thumbnail::dimensions(&input, &bytes).unwrap();
    drop(bytes);
    drop(float);
    let (stock, provenance) = crate::edit::render::render_for_export_sourced(
        &input,
        0,
        "v=1|rawproc=2",
        i64::from(w),
        i64::from(h),
        2400,
    )
    .unwrap();
    assert!(!provenance.is_camera_jpeg_fallback());
    stock
        .save(Path::new(&output).join(format!("{file_name}-pic.png")))
        .unwrap();

    let mut drafts_ms = Vec::new();
    let mut native_ms = Vec::new();
    for ev in [0.15, 0.45, 0.9, -0.15, -0.45, -0.9, 0.0] {
        let settings = Scene2Settings {
            exposure: ev,
            ..Scene2Settings::default()
        };
        let start = Instant::now();
        let draft = scene2_draft_float(path, &settings, 4, &|| false)
            .unwrap()
            .unwrap();
        drafts_ms.push(start.elapsed().as_secs_f64() * 1000.0);
        drop(draft);
        let start = Instant::now();
        let changed = pixel::PixelParams::new(&camera, &settings.raw_params()).unwrap();
        let frame = pixel::render_float(&camera, &changed, &|| false).unwrap();
        native_ms.push(start.elapsed().as_secs_f64() * 1000.0);
        drop(frame);
    }

    let neutral = camera.as_shot_neutral;
    let matrix = camera
        .profile
        .scene2_camera_to_linear_srgb(neutral)
        .unwrap();
    let matrix = matrix.map(|row| std::array::from_fn(|c| row[c] / neutral[c]));
    let anchor = luminance(apply(params.matrix, neutral)) / luminance(apply(matrix, neutral));
    let daylight = camera.profile.neutral_for_white([0.3127, 0.3290]).unwrap();
    let fixed_wb = params
        .matrix
        .map(|row| std::array::from_fn(|c| row[c] * neutral[c] / daylight[c]));
    let raw = rawler::decode_file(path).unwrap();
    let d65_only = raw.color_matrix.get(&Illuminant::D65).and_then(|d65| {
        let xyz_to_camera = std::array::from_fn(|r| std::array::from_fn(|c| d65[r * 3 + c]));
        let profile = profile::CameraProfile::new(vec![profile::Calibration {
            illuminant: Illuminant::D65,
            xyz_to_camera: Some(xyz_to_camera),
            forward: None,
        }]);
        let alternate = profile.scene2_camera_to_linear_srgb(neutral).ok()?;
        Some(alternate.map(|row| std::array::from_fn(|c| row[c] * anchor / neutral[c])))
    });
    drop(raw);

    let width = camera.width * 1800 / camera.width.max(camera.height);
    let height = camera.height * 1800 / camera.width.max(camera.height);
    for name in [
        "sampled-stock",
        "fixed-d65-profile",
        "fixed-daylight-wb",
        "unit-exposure",
        "common-gamut",
        "linear-base-tone",
    ] {
        if name == "fixed-d65-profile" && d65_only.is_none() {
            continue;
        }
        let mut out = vec![0u8; (width * height * 3) as usize];
        out.par_chunks_exact_mut((width * 3) as usize)
            .enumerate()
            .for_each(|(y, row)| {
                let cy = (2 * y as u32 + 1) * camera.height / (2 * height);
                for (x, rgb) in row.chunks_exact_mut(3).enumerate() {
                    let cx = (2 * x as u32 + 1) * camera.width / (2 * width);
                    let raw = camera.pixels[(cy * camera.width + cx) as usize];
                    let current = || apply(params.matrix, raw);
                    let result = match name {
                        "fixed-d65-profile" => render(apply(d65_only.unwrap(), raw), &params.look),
                        "fixed-daylight-wb" => render(apply(fixed_wb, raw), &params.look),
                        "unit-exposure" => render(apply(matrix, raw), &params.look),
                        "common-gamut" => isolate(current(), true, false),
                        "linear-base-tone" => isolate(current(), false, true),
                        _ => params.render_pixel(raw),
                    };
                    for (o, c) in rgb.iter_mut().zip(result) {
                        *o = (c * 255.0).round() as u8;
                    }
                }
            });
        let image = ImageBuffer::<ImageRgb<u8>, _>::from_raw(width, height, out).unwrap();
        crate::thumbnail::apply_orientation(DynamicImage::ImageRgb8(image), orientation)
            .save(Path::new(&output).join(format!("{file_name}-{name}.png")))
            .unwrap();
    }
    println!("BASELINE {file_name} {}x{} sensor_ms={sensor_ms:.2} native_develop_ms={developed_ms:.2} rss_start_kib={base_rss} rss_native_kib={native_rss} anchor={anchor:.4} native_ms={native_ms:?} draft_ms={drafts_ms:?}", camera.width, camera.height);
}

/// Save pre-look, exposed linear sRGB on the Stage 1.1 sampling grid.
#[test]
#[ignore = "requires PIC_RAW_BASELINE_INPUT and PIC_RAW_BASELINE_OUTPUT"]
fn raw_gamut_stage12_input() {
    let input = std::env::var("PIC_RAW_BASELINE_INPUT").unwrap();
    let output = std::env::var("PIC_RAW_BASELINE_OUTPUT").unwrap();
    let path = Path::new(&input);
    let camera = camera_image(path, &|| false).unwrap();
    let params = pixel::PixelParams::new(&camera, &Scene2Settings::default().raw_params()).unwrap();
    dump_exposure_grid(&input, Path::new(&output), &camera, params.matrix);
}

fn dump_exposure_grid(
    input: &str,
    output: &Path,
    camera: &super::super::CameraImage,
    matrix: Matrix,
) {
    use std::io::{BufWriter, Write};

    let name = Path::new(input).file_stem().unwrap().to_string_lossy();
    let width = camera.width * 1800 / camera.width.max(camera.height);
    let height = camera.height * 1800 / camera.width.max(camera.height);
    let image = ImageBuffer::from_fn(width, height, |x, y| {
        let cx = (2 * x + 1) * camera.width / (2 * width);
        let cy = (2 * y + 1) * camera.height / (2 * height);
        let source = camera.pixels[(cy * camera.width + cx) as usize];
        let [r, g, b] = apply(matrix, source);
        image::Rgba([r, g, b, 1.0])
    });
    let orientation = crate::thumbnail::exif_orientation(input);
    let image = crate::thumbnail::apply_orientation(DynamicImage::ImageRgba32F(image), orientation)
        .into_rgba32f();
    let target = output.join(format!("{name}.rgbf32"));
    let mut file = BufWriter::new(std::fs::File::create(target).unwrap());
    file.write_all(&image.width().to_le_bytes()).unwrap();
    file.write_all(&image.height().to_le_bytes()).unwrap();
    for pixel in image.as_raw().chunks_exact(4) {
        for channel in &pixel[..3] {
            file.write_all(&channel.to_le_bytes()).unwrap();
        }
    }
    file.flush().unwrap();
}

/// Capture the unexposed summary and sampled pixels without changing the renderer.
#[test]
#[ignore = "requires PIC_RAW_BASELINE_INPUT and PIC_RAW_BASELINE_OUTPUT"]
fn raw_exposure_stage13_input() {
    use std::io::{BufWriter, Write};

    let input = std::env::var("PIC_RAW_BASELINE_INPUT").unwrap();
    let output = std::env::var("PIC_RAW_BASELINE_OUTPUT").unwrap();
    let root = Path::new(&output);
    let path = Path::new(&input);
    let name = path.file_stem().unwrap().to_string_lossy();
    let start = Instant::now();
    let camera = camera_image(path, &|| false).unwrap();
    let sensor_ms = start.elapsed().as_secs_f64() * 1_000.0;
    let settings = Scene2Settings::default().raw_params();
    let params = pixel::PixelParams::new(&camera, &settings).unwrap();
    let neutral = camera.as_shot_neutral;
    let matrix = camera
        .profile
        .scene2_camera_to_linear_srgb(neutral)
        .unwrap();
    let matrix = matrix.map(|row| std::array::from_fn(|c| row[c] / neutral[c]));
    let gain = luminance(apply(params.matrix, neutral)) / luminance(apply(matrix, neutral));

    let destination = root.join(format!("{name}.summary.csv"));
    let mut summary = BufWriter::new(std::fs::File::create(destination).unwrap());
    for cell in &camera.summary {
        let [r, g, b] = apply(matrix, *cell);
        writeln!(summary, "{r},{g},{b}").unwrap();
    }
    summary.flush().unwrap();

    let start = Instant::now();
    for _ in 0..31 {
        std::hint::black_box(pixel::PixelParams::new(&camera, &settings).unwrap());
    }
    let prepare_us = start.elapsed().as_secs_f64() * 1e6 / 31.0;
    dump_exposure_grid(&input, root, &camera, matrix);
    println!(
        "EXPOSURE {name} gain={gain:.8} neutral={neutral:?} sensor_ms={sensor_ms:.3}          prepare_us={prepare_us:.3} rebuilt={} rss_kib={}",
        camera.reconstructed,
        rss_kib()
    );
}

/// Stage 1.6: write one native-resolution crop of unexposed linear sRGB, the
/// same pixels as `raw_exposure_stage13_input` before its 1,800-pixel sampling.
/// `PIC_RAW_NATIVE_CROP` holds x0,y0,x1,y1 as fractions of the upright frame.
#[test]
#[ignore = "requires PIC_RAW_BASELINE_INPUT, PIC_RAW_BASELINE_OUTPUT and PIC_RAW_NATIVE_CROP"]
fn raw_combined_stage16_native_crop() {
    use std::io::{BufWriter, Write};

    let input = std::env::var("PIC_RAW_BASELINE_INPUT").unwrap();
    let output = std::env::var("PIC_RAW_BASELINE_OUTPUT").unwrap();
    let crop: Vec<f64> = std::env::var("PIC_RAW_NATIVE_CROP")
        .unwrap()
        .split(',')
        .map(|v| v.trim().parse().unwrap())
        .collect();
    assert_eq!(crop.len(), 4);
    let path = Path::new(&input);
    let name = path.file_stem().unwrap().to_string_lossy();
    let camera = camera_image(path, &|| false).unwrap();
    let neutral = camera.as_shot_neutral;
    let matrix = camera
        .profile
        .scene2_camera_to_linear_srgb(neutral)
        .unwrap();
    let matrix = matrix.map(|row| std::array::from_fn(|c| row[c] / neutral[c]));
    let image = ImageBuffer::from_fn(camera.width, camera.height, |x, y| {
        let [r, g, b] = apply(matrix, camera.pixels[(y * camera.width + x) as usize]);
        image::Rgba([r, g, b, 1.0])
    });
    let orientation = crate::thumbnail::exif_orientation(&input);
    let image = crate::thumbnail::apply_orientation(DynamicImage::ImageRgba32F(image), orientation);
    let (w, h) = (image.width() as f64, image.height() as f64);
    let (x0, y0) = ((crop[0] * w) as u32, (crop[1] * h) as u32);
    let (x1, y1) = ((crop[2] * w) as u32, (crop[3] * h) as u32);
    let image = image.crop_imm(x0, y0, x1 - x0, y1 - y0).into_rgba32f();
    let target = Path::new(&output).join(format!("{name}-native.rgbf32"));
    let mut file = BufWriter::new(std::fs::File::create(target).unwrap());
    file.write_all(&image.width().to_le_bytes()).unwrap();
    file.write_all(&image.height().to_le_bytes()).unwrap();
    for pixel in image.as_raw().chunks_exact(4) {
        for channel in &pixel[..3] {
            file.write_all(&channel.to_le_bytes()).unwrap();
        }
    }
    file.flush().unwrap();
    println!("NATIVE {name} frame={w}x{h} crop={x0},{y0},{x1},{y1}");
}

/// One local RAW path per line. Preserve manifest order even for unsupported files.
#[test]
#[ignore = "private RAW Auto baseline, see scripts/raw-fixtures/RAW-AUTO.md"]
fn raw_auto_event_baseline() -> anyhow::Result<()> {
    use crate::develop::{DevelopIntent, DevelopSize};
    use crate::edit::{model::EditRecipe, render};

    let input = std::fs::read_to_string(std::env::var("PIC_RAW_BASELINE_INPUT")?)?;
    let output = std::path::PathBuf::from(std::env::var_os("PIC_RAW_BASELINE_OUTPUT").unwrap());
    std::fs::create_dir(&output)?;
    let _guard = crate::full_resolution::FullResolutionUse::acquire();
    let mut status = String::new();
    for (index, path) in input.lines().enumerate() {
        let id = index + 1;
        let recipe = EditRecipe::default();
        let sensor = crate::thumbnail::decode_scene2_float(
            path,
            &recipe.scene2_settings(true).unwrap(),
            DevelopSize::Half,
            DevelopIntent::Background,
            &|| false,
        )?;
        let mut auto = recipe.clone();
        auto.auto_enhance = true;
        let (source, enhanced) = if let Some(frame) = sensor {
            let frame = render::RenderFrame::Float(frame);
            let plain = render::apply_recipe(frame.clone(), &recipe.display_stage());
            plain.save(output.join(format!("{id}-scene2.png")))?;
            ("sensor", render::apply_recipe(frame, &auto.display_stage()))
        } else {
            let (image, provenance) =
                render::render_for_export_sourced(path, 0, &auto.encode(), 0, 0, 0)?;
            anyhow::ensure!(
                provenance.is_camera_jpeg_fallback(),
                "unexpected source {id}"
            );
            ("fallback", image)
        };
        enhanced.save(output.join(format!("{id}-auto.png")))?;
        status.push_str(&format!("{id},{source}\n"));
        std::fs::write(output.join("sources.csv"), &status)?;
    }
    Ok(())
}
