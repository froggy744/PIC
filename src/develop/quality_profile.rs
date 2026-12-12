//! Test-only RAW calibration and clipped-photosite provenance trace.

use std::io::{BufWriter, Write};
use std::path::Path;

use image::{DynamicImage, ImageBuffer, Rgba};
use rawler::imgop::develop::{Intermediate, ProcessingStep, RawDevelop};
use rawler::imgop::xyz::Illuminant;
use rawler::rawimage::{RawImageData, RawPhotometricInterpretation};
use serde_json::json;

use super::super::{highlights, pixel, profile, sensor, Scene2Settings};
use super::luminance;

type Matrix = [[f32; 3]; 3];

fn apply(matrix: Matrix, v: [f32; 3]) -> [f32; 3] {
    matrix.map(|m| m[0] * v[0] + m[1] * v[1] + m[2] * v[2])
}

fn sample_coordinate(pixel: u32, source: u32, output: u32) -> usize {
    ((2 * pixel + 1) * source / (2 * output)) as usize
}

fn write_sample_grid(
    path: &Path,
    source: &[[f32; 3]],
    sensor_dims: (u32, u32),
    output_dims: (u32, u32),
    orientation: u16,
) {
    let (sw, sh) = sensor_dims;
    let (ow, oh) = output_dims;
    let grid = ImageBuffer::from_fn(ow, oh, |x, y| {
        let cx = sample_coordinate(x, sw, ow);
        let cy = sample_coordinate(y, sh, oh);
        let [r, g, b] = source[cy * sw as usize + cx];
        Rgba([r, g, b, 1.0])
    });
    let image = crate::thumbnail::apply_orientation(DynamicImage::ImageRgba32F(grid), orientation)
        .into_rgba32f();
    let mut out = BufWriter::new(std::fs::File::create(path).unwrap());
    out.write_all(&image.width().to_le_bytes()).unwrap();
    out.write_all(&image.height().to_le_bytes()).unwrap();
    for pixel in image.as_raw().chunks_exact(4) {
        for c in &pixel[..3] {
            out.write_all(&c.to_le_bytes()).unwrap();
        }
    }
    out.flush().unwrap();
}

fn endpoint(raw: &rawler::RawImage, illuminant: Illuminant, neutral: [f32; 3]) -> Option<Matrix> {
    let data = raw.color_matrix.get(&illuminant)?;
    let calibration = profile::Calibration {
        illuminant,
        xyz_to_camera: Some(std::array::from_fn(|r| {
            std::array::from_fn(|c| data[r * 3 + c])
        })),
        forward: None,
    };
    profile::CameraProfile::new(vec![calibration])
        .scene2_camera_to_linear_srgb(neutral)
        .ok()
}

#[test]
#[ignore = "requires PIC_RAW_BASELINE_INPUT and PIC_RAW_BASELINE_OUTPUT"]
fn raw_profile_stage15_capture() {
    let input = std::env::var("PIC_RAW_BASELINE_INPUT").unwrap();
    let output = std::env::var("PIC_RAW_BASELINE_OUTPUT").unwrap();
    let path = Path::new(&input);
    let root = Path::new(&output);
    let name = path.file_stem().unwrap().to_string_lossy();
    let mut raw = rawler::decode_file(path).unwrap();
    let camera = sensor::develop_camera(raw.clone(), &|| false).unwrap();
    let (sw, sh) = (camera.width, camera.height);
    let (ow, oh) = (sw * 1800 / sw.max(sh), sh * 1800 / sw.max(sh));
    let orientation = crate::thumbnail::exif_orientation(&input);
    let neutral = camera.as_shot_neutral;
    let profile_matrix = camera
        .profile
        .scene2_camera_to_linear_srgb(neutral)
        .unwrap();
    let working_matrix = camera.profile.scene2_camera_to_working(neutral).unwrap();
    let unexposed = profile_matrix.map(|row| std::array::from_fn(|c| row[c] / neutral[c]));
    let params = pixel::PixelParams::new(&camera, &Scene2Settings::default().raw_params()).unwrap();
    let gain = luminance(apply(params.matrix, neutral)) / luminance(apply(unexposed, neutral));
    let white = camera.profile.white_of_neutral(neutral).unwrap();
    let (cct, tint) = profile::kelvin_tint(white);
    let safe_wb = raw.wb_coeffs.map(|v| v.is_finite().then_some(v));
    let matrices: std::collections::BTreeMap<_, _> = raw
        .color_matrix
        .iter()
        .map(|(k, v)| (format!("{k:?}"), v.clone()))
        .collect();
    let decoder_table_matches = raw.color_matrix == raw.camera.color_matrix;
    let endpoints = [
        endpoint(&raw, Illuminant::A, neutral),
        endpoint(&raw, Illuminant::D65, neutral),
    ];
    let daylight = camera.profile.neutral_for_white([0.3127, 0.3290]).unwrap();
    let tungsten = camera
        .profile
        .neutral_for_white([0.44757, 0.40745])
        .unwrap();
    let work_neutral = apply(working_matrix, [1.0; 3]);
    let linear_neutral = apply(profile_matrix, [1.0; 3]);
    assert!(work_neutral.iter().all(|v| (*v - 1.0).abs() < 2e-5));
    let expected_srgb = [0.999_841, 1.000_023, 1.000_240];
    assert!(linear_neutral
        .iter()
        .zip(expected_srgb)
        .all(|(v, expected)| (*v - expected).abs() < 2e-5));

    let RawPhotometricInterpretation::Cfa(config) = &raw.photometric else {
        panic!("fixture is not CFA");
    };
    let cfa = config.cfa.clone();
    let active = raw.active_area.unwrap_or(rawler::imgop::Rect::new(
        rawler::imgop::Point::new(0, 0),
        rawler::imgop::Dim2::new(raw.width, raw.height),
    ));
    let crop = raw.crop_area.unwrap_or(active);
    let black = format!("{:?}", raw.blacklevel);
    let white_level = format!("{:?}", raw.whitelevel);
    let layout = format!("{:?}", config.sensor);
    let raw_width = raw.width;
    let raw_height = raw.height;
    raw.apply_scaling().unwrap();
    let RawImageData::Float(normalized) = &raw.data else {
        panic!("fixture scaling did not return floats");
    };
    let mut counts = [0usize; 3];
    let mut at_white = [0usize; 3];
    for y in active.p.y..(active.p.y + active.d.h).min(raw_height) {
        for x in active.p.x..(active.p.x + active.d.w).min(raw_width) {
            let channel = cfa.color_at(y, x);
            let value = normalized[y * raw_width + x];
            counts[channel] += usize::from(value >= highlights::CLIP_LEVEL);
            at_white[channel] += usize::from(value >= 1.0 - 1e-6);
        }
    }

    // Same rawler operations and owned crop as Scene2, except that the
    // CFA buffer deliberately bypasses PIC's highlight reconstruction.
    let demosaic = RawDevelop::new_with(&[
        ProcessingStep::Demosaic,
        ProcessingStep::FujiRotate,
        ProcessingStep::CropActiveArea,
        ProcessingStep::CropDefault,
    ]);
    let Intermediate::ThreeColor(without) = demosaic
        .develop_intermediate_with_owned_rgb_crop(&raw)
        .unwrap()
    else {
        panic!("fixture did not demosaic to RGB");
    };
    assert_eq!((sw as usize, sh as usize), (without.width, without.height));
    write_sample_grid(
        &root.join(format!("{name}-camera-stock.rgbf32")),
        &camera.pixels,
        (sw, sh),
        (ow, oh),
        orientation,
    );
    write_sample_grid(
        &root.join(format!("{name}-camera-no-rebuild.rgbf32")),
        &without.data,
        (sw, sh),
        (ow, oh),
        orientation,
    );
    drop(without);

    // Only the upright Nikon Z 5 has a traced sensor-coordinate grid.
    // The Bayer active/default ROI mapping is asserted before using it.
    if name == "DSC_6794" {
        synthetic_cfa(root, neutral);
        assert_eq!(orientation, 1);
        assert_eq!(layout, "Bayer");
        assert_eq!((crop.d.w, crop.d.h), (sw as usize, sh as usize));
        let mut rebuilt_data = normalized.clone();
        let balance = neutral.map(|v| 1.0 / v);
        let rebuilt = highlights::reconstruct(
            &mut rebuilt_data,
            raw_width,
            raw_height,
            highlights::Area {
                rows: active.p.y..(active.p.y + active.d.h).min(raw_height),
                cols: active.p.x..(active.p.x + active.d.w).min(raw_width),
            },
            &|y, x| cfa.color_at(y, x),
            balance,
        );
        assert_eq!(rebuilt, camera.reconstructed);
        let mut out =
            BufWriter::new(std::fs::File::create(root.join(format!("{name}-cfa.csv"))).unwrap());
        writeln!(out, "grid_x,grid_y,sensor_x,sensor_y,sites_r,sites_g,sites_b,near_white_r,near_white_g,near_white_b,at_white_r,at_white_g,at_white_b,changed_r,changed_g,changed_b,pre_mean_r,pre_mean_g,pre_mean_b,post_mean_r,post_mean_g,post_mean_b").unwrap();
        for gy in (0..oh).step_by(4) {
            for gx in (0..ow).step_by(4) {
                let cy = crop.p.y + sample_coordinate(gy, sh, oh);
                let cx = crop.p.x + sample_coordinate(gx, sw, ow);
                let mut total = [0; 3];
                let mut near = [0; 3];
                let mut clipped = [0; 3];
                let mut changed = [0; 3];
                let mut pre = [0.0f32; 3];
                let mut post = [0.0f32; 3];
                for y in cy.saturating_sub(2).max(active.p.y)
                    ..(cy + 3).min((active.p.y + active.d.h).min(raw_height))
                {
                    for x in cx.saturating_sub(2).max(active.p.x)
                        ..(cx + 3).min((active.p.x + active.d.w).min(raw_width))
                    {
                        let k = cfa.color_at(y, x);
                        let at = y * raw_width + x;
                        let a = normalized[at];
                        let b = rebuilt_data[at];
                        total[k] += 1;
                        near[k] += usize::from(a >= highlights::CLIP_LEVEL);
                        clipped[k] += usize::from(a >= 1.0 - 1e-6);
                        changed[k] += usize::from((a - b).abs() > 1e-6);
                        pre[k] += a;
                        post[k] += b;
                    }
                }
                write!(out, "{gx},{gy},{cx},{cy}").unwrap();
                for i in total.into_iter().chain(near).chain(clipped).chain(changed) {
                    write!(out, ",{i}").unwrap();
                }
                for row in [pre, post] {
                    for (sum, n) in row.into_iter().zip(total) {
                        write!(out, ",{}", sum / n.max(1) as f32).unwrap();
                    }
                }
                writeln!(out).unwrap();
            }
        }
        out.flush().unwrap();
    }
    let report = json!({
        "raw_model": raw.model, "normalized_layout": layout,
        "raw_dimensions": [raw_width, raw_height], "native_dimensions": [sw, sh],
        "orientation": orientation, "sensor_clip_threshold": highlights::CLIP_LEVEL,
        "near_white_cfa_counts": counts, "at_or_above_white_cfa_counts": at_white,
        "reconstructed_sites": camera.reconstructed,
        "active_area": [active.p.x, active.p.y, active.d.w, active.d.h],
        "default_crop": [crop.p.x, crop.p.y, crop.d.w, crop.d.h],
        "raw_white_level": white_level, "raw_black_level": black,
        "decoder_wb": safe_wb, "as_shot_neutral": neutral,
        "wb_valid": profile::neutral_from_wb(raw.wb_coeffs).is_some(),
        "inferred_white_xy": white, "inferred_kelvin": cct, "inferred_tint": tint,
        "matrix_matches_decoder_camera_table": decoder_table_matches, "xyz_to_camera": matrices,
        "balanced_to_rec2020": working_matrix, "balanced_to_srgb": profile_matrix,
        "balanced_to_srgb_endpoint_A_D65": endpoints,
        "unexposed_camera_to_srgb": unexposed, "exposed_camera_to_srgb": params.matrix,
        "neutral_for_D65": daylight, "neutral_for_illuminant_A": tungsten,
        "working_neutral_result": work_neutral, "srgb_neutral_result": linear_neutral,
        "gain": gain,
    });
    std::fs::write(
        root.join(format!("{name}-profile.json")),
        serde_json::to_vec_pretty(&report).unwrap(),
    )
    .unwrap();
}

fn synthetic_cfa(root: &Path, neutral: [f32; 3]) {
    let levels = [0.25, 0.5, 0.8, 0.96, 1.03, 1.18, 1.35, 1.65, 2.1, 3.0];
    let stimuli = [
        ("neutral", [1.0, 1.0, 1.0]),
        ("orange", [1.0, 0.45, 0.12]),
        ("green", [0.2, 1.0, 0.19]),
        ("blue", [0.15, 0.28, 1.0]),
        ("magenta", [1.0, 0.2, 0.86]),
    ];
    let height = 20;
    let stride = 16;
    let width = levels.len() * stride;
    let color_at = |y: usize, x: usize| [[0, 1], [1, 2]][y % 2][x % 2];
    let mut out = BufWriter::new(std::fs::File::create(root.join("synthetic-cfa.csv")).unwrap());
    writeln!(out, "gradient,level,input_r,input_g,input_b,recorded_r,recorded_g,recorded_b,rebuild_r,rebuild_g,rebuild_b,clipped_r,clipped_g,clipped_b").unwrap();
    for (label, rgb) in stimuli {
        let input = |y: usize, x: usize| {
            let k = color_at(y, x);
            levels[x / stride] * neutral[k] * rgb[k]
        };
        let recorded: Vec<_> = (0..height * width)
            .map(|i| input(i / width, i % width).min(1.0))
            .collect();
        let mut recovered = recorded.clone();
        highlights::reconstruct(
            &mut recovered,
            width,
            height,
            highlights::Area {
                rows: 0..height,
                cols: 0..width,
            },
            &color_at,
            neutral.map(|v| 1.0 / v),
        );
        for (idx, level) in levels.into_iter().enumerate() {
            let mut count = [0; 3];
            let mut clipped = [0; 3];
            let mut pre = [0.0; 3];
            let mut post = [0.0; 3];
            for y in 8..12 {
                for x in idx * stride + 6..idx * stride + 10 {
                    let k = color_at(y, x);
                    let i = y * width + x;
                    count[k] += 1;
                    clipped[k] += usize::from(recorded[i] >= highlights::CLIP_LEVEL);
                    pre[k] += recorded[i];
                    post[k] += recovered[i];
                }
            }
            write!(out, "{label},{level}").unwrap();
            for v in rgb.map(|v| level * v) {
                write!(out, ",{v}").unwrap();
            }
            for row in [pre, post] {
                for k in 0..3 {
                    write!(out, ",{}", row[k] / count[k] as f32 / neutral[k]).unwrap();
                }
            }
            for v in clipped {
                write!(out, ",{v}").unwrap();
            }
            writeln!(out).unwrap();
        }
    }
    out.flush().unwrap();
}
