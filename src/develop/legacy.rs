//! Legacy1: PIC's Nikon scene renderer as it was before candidate 45
//! (formerly `thumbnail/nef_scene.rs`, "V2", renderer mode 2).
//!
//! Recipes saved before candidate 45 render through this code, so its
//! output must stay byte-identical (gate A1, `scripts/raw-fixtures/`). Do not
//! change its arithmetic. It applies the file's camera colour matrix, WB,
//! scene tone and sRGB encoding in float before the historical 16→8-bit conversion.
//! The embedded JPEG is never read here.
//!
//! No third-party rendering algorithm, LUT, profile, or asset is copied.

use anyhow::{Context, Result};
use image::{DynamicImage, ImageBuffer, Rgb, RgbaImage};
use rawler::imgop::develop::{Intermediate, ProcessingStep, RawDevelop};
use rayon::prelude::*;

use super::frame::DisplayImage;

use super::profile::{sensor_to_scene_matrix, CameraMatrix, CameraProfile};

fn apply_camera_calibration(camera: [f32; 3], wb: [f32; 4], matrix: &CameraMatrix) -> [f32; 3] {
    let corrected = std::array::from_fn::<f32, 3, _>(|channel| camera[channel] * wb[channel]);
    std::array::from_fn(|row| (0..3).map(|col| matrix[row][col] * corrected[col]).sum())
}

fn develop_scene_linear(
    raw: &rawler::RawImage,
    half: bool,
    xyz_to_camera: Result<CameraMatrix>,
) -> Result<rawler::pixarray::Color2D<f32, 3>> {
    // Ask the existing RAW decoder only for its standardized, scaled sensor
    // demosaic and geometric cropping. PIC owns this candidate's camera
    // calibration, keeping >1.0 highlights and signed gamut components until
    // output rolloff.
    let mut steps = RawDevelop::default().steps;
    steps.retain(|step| {
        !matches!(
            step,
            ProcessingStep::WhiteBalance | ProcessingStep::Calibrate | ProcessingStep::SRgb
        )
    });
    let demosaic_started =
        (!half && std::env::var_os("PICASA_TRACE").is_some()).then(std::time::Instant::now);
    let mut camera = if half {
        superpixel_camera(raw)?
    } else {
        let intermediate =
            RawDevelop::new_with(&steps).develop_intermediate_with_owned_rgb_crop(raw)?;
        let Intermediate::ThreeColor(camera) = intermediate else {
            anyhow::bail!("Nikon Bayer demosaic did not return three camera channels");
        };
        camera
    };
    if let Some(started) = demosaic_started {
        eprintln!(
            "PIC_DECODE stage=nef_prepare_demosaic elapsed_ms={:.3}",
            started.elapsed().as_secs_f64() * 1000.0,
        );
    }
    let matrix = xyz_to_camera?;
    let scene_matrix = sensor_to_scene_matrix(&matrix)
        .context("Nikon camera colour matrix is singular or non-neutral")?;
    let wb = if raw.wb_coeffs[..3].iter().all(|v| v.is_finite() && *v > 0.0) {
        raw.wb_coeffs
    } else {
        if std::env::var_os("PICASA_TRACE").is_some() {
            eprintln!("PIC_DECODE stage=nef_scene_wb source=unavailable fallback=unit");
        }
        [1.0; 4]
    };
    camera.data.par_iter_mut().for_each(|pixel| {
        *pixel = develop_pixel(*pixel, wb, &scene_matrix);
    });
    Ok(camera)
}

/// Sensor level (rawler scales the white level to 1.0) where clipping starts
/// to be trusted, and where a photosite is certainly saturated.
const SENSOR_CLIP_START: f32 = 0.90;
const SENSOR_CLIP_FULL: f32 = 0.98;

fn develop_pixel(camera: [f32; 3], wb: [f32; 4], matrix: &CameraMatrix) -> [f32; 3] {
    apply_camera_calibration(clip_saturated_highlights(camera, wb), [1.0; 4], matrix)
}

/// White-balance a sensor pixel without inventing colour in saturated areas.
/// A saturated photosite only says "at least white"; multiplying it by the
/// red and blue WB gains turns a blown sky or wall magenta. Where the
/// brightest channel nears the sensor white level, each balanced channel is
/// capped at the lowest balanced white level, so a fully clipped pixel is
/// neutral white. Pixels below the start level keep their full headroom.
fn clip_saturated_highlights(camera: [f32; 3], wb: [f32; 4]) -> [f32; 3] {
    let balanced = std::array::from_fn::<f32, 3, _>(|channel| camera[channel] * wb[channel]);
    let peak = camera.iter().copied().fold(0.0f32, f32::max);
    if !(peak > SENSOR_CLIP_START) {
        return balanced;
    }
    let ramp =
        ((peak - SENSOR_CLIP_START) / (SENSOR_CLIP_FULL - SENSOR_CLIP_START)).clamp(0.0, 1.0);
    let weight = ramp * ramp * (3.0 - 2.0 * ramp);
    let white = wb[..3].iter().copied().fold(f32::INFINITY, f32::min);
    balanced.map(|value| value + weight * (value.min(white) - value))
}

/// Half-size camera RGB: rawler's scaled sensor values, its superpixel
/// demosaic over the active area, then the default crop at half scale, as
/// rawler's own develop does for a superpixel image.
fn superpixel_camera(raw: &rawler::RawImage) -> Result<rawler::pixarray::Color2D<f32, 3>> {
    use rawler::imgop::sensor::{bayer::superpixel::Superpixel3Channel, Demosaic};
    let config = bayer_config(raw).context("half-size develop needs an RGB Bayer sensor")?;
    let intermediate =
        RawDevelop::new_with(&[ProcessingStep::Rescale]).develop_intermediate(raw)?;
    let Intermediate::Monochrome(pixels) = intermediate else {
        anyhow::bail!("Nikon Bayer sensor did not return one sample per photosite");
    };
    let roi = raw.active_area.unwrap_or(pixels.rect());
    let mut camera = Superpixel3Channel::new().demosaic(&pixels, &config.cfa, &config.colors, roi);
    if let Some(mut crop) = raw.crop_area.or(raw.active_area) {
        if let Some(active_area) = &raw.active_area {
            crop = crop.adapt(active_area);
        }
        crop.scale(0.5);
        if crop.d != camera.dim() {
            camera = camera.crop(crop);
        }
    }
    Ok(camera)
}

const SAMPLE_STRIDE: usize = 64;
const HIGHLIGHT_KNEE: f32 = 0.62;
// A restrained, global photographic look. No scene-specific colour fitting,
// copied profile, imported LUT or embedded-JPEG-derived transformation.
const LUMINANCE_CONTRAST: f32 = 0.38;
const LINEAR_CHROMA_GAIN: f32 = 1.12;
const TARGET_MEDIAN: f32 = 0.23;
const TARGET_P85: f32 = 0.68;

/// Relative scene-referred luminance in the calibrated linear sRGB working
/// space. CIE/sRGB luminance weights are published colourimetry constants.
#[inline]
fn luminance(rgb: [f32; 3]) -> f32 {
    0.2126 * rgb[0].max(0.0) + 0.7152 * rgb[1].max(0.0) + 0.0722 * rgb[2].max(0.0)
}

/// A bounded, scene-derived exposure starting point, not a reproduction of
/// Nikon's opaque Picture Control. Percentiles make a bright jersey or a
/// patch of backlight much less influential than a histogram maximum.
///
/// Calculated from linear camera-calibrated sensor RGB only. We deliberately
/// do not fit a transform or an exposure target to the embedded JPEG.
fn scene_exposure_gain(pixels: &[[f32; 3]]) -> f32 {
    let mut measured: Vec<f32> = pixels
        .iter()
        .step_by(SAMPLE_STRIDE)
        .map(|pixel| luminance(*pixel))
        .filter(|value| value.is_finite() && *value > 0.0001 && *value < 12.0)
        .collect();
    if measured.len() < 32 {
        return 1.0;
    }
    measured.sort_unstable_by(f32::total_cmp);
    let middle = measured[measured.len() / 2].max(0.002);
    let high = measured[(measured.len() * 85) / 100].max(0.02);
    let mid_gain = TARGET_MEDIAN / middle;
    let high_gain = TARGET_P85 / high;
    // Work in photographic (logarithmic) exposure space. Bounding exposure
    // avoids exploding low-light noise or washing out deliberately dark
    // images, even if this rough initial auto exposure guesses badly.
    (mid_gain * high_gain).sqrt().clamp(0.65, 2.7)
}

/// A continuous luminance shoulder. The highlight compression is applied
/// before midtone contrast so input luminances remain ordered and the two
/// transformations affect all colour channels by one shared scalar.
fn tone_luminance(x: f32) -> f32 {
    let x = x.max(0.0);
    let shoulder = if x <= HIGHLIGHT_KNEE {
        x
    } else {
        let range = 1.0 - HIGHLIGHT_KNEE;
        HIGHLIGHT_KNEE + range * (1.0 - (-(x - HIGHLIGHT_KNEE) / range).exp())
    };
    // Symmetric S curve with fixed endpoints. Its derivative is strictly
    // positive throughout [0,1] when contrast is below 1.0.
    shoulder + LUMINANCE_CONTRAST * shoulder * (1.0 - shoulder) * (2.0 * shoulder - 1.0)
}

/// IEC 61966-2-1 display transfer function; encoded only once after all
/// linear tone operations. Returns the encoded value before quantisation;
/// [`super::adapter`] turns it into 16 and then 8 bits.
#[inline]
fn encode_srgb(linear: f32) -> f32 {
    let v = linear.clamp(0.0, 1.0);
    let encoded = if v <= 0.0031308 {
        v * 12.92
    } else {
        1.055 * v.powf(1.0 / 2.4) - 0.055
    };
    encoded
}

/// Tone-map the pixel by luminance, not separately per channel. Scaling all
/// channels equally prevents a channel-specific curve from generating an
/// artificial red/green shift in unclipped skin tones. An additional shared
/// gamut scale prevents one overbright channel from clipping independently.
fn render_pixel(linear: [f32; 3], exposure: f32) -> [f32; 3] {
    if linear.iter().any(|v| !v.is_finite()) {
        return [0.0; 3];
    }
    let source = linear.map(|v| v.max(0.0) * exposure);
    let y = luminance(source);
    if y <= 0.0 {
        return [0.0; 3];
    }
    let tone_scale = tone_luminance(y) / y;
    let mapped = source.map(|v| v * tone_scale);
    // Restore a restrained amount of chroma lost in basic RAW development,
    // using the same scene-linear luminance anchor for all three channels.
    // Neutral grays are unchanged. This is not a per-channel colour cast
    // correction: a later camera-profile evaluation must validate its hues.
    let neutral = luminance(mapped);
    let vivid = mapped.map(|v| (neutral + LINEAR_CHROMA_GAIN * (v - neutral)).max(0.0));
    let brightest = vivid.iter().copied().fold(0.0f32, f32::max);
    let gamut_scale = if brightest > 1.0 {
        1.0 / brightest
    } else {
        1.0
    };
    vivid.map(|v| encode_srgb(v * gamut_scale))
}

/// Develop sensor pixels to full-resolution display pixels, still in float.
pub(super) fn develop(raw: &rawler::RawImage) -> Result<DisplayImage> {
    develop_sized(raw, false)
}

/// Long edge of the half-size develop ([`develop_half`]), or `None` when the
/// sensor is not an RGB Bayer sensor and there is no half-size develop.
pub(super) fn half_size_long_edge(raw: &rawler::RawImage) -> Option<usize> {
    bayer_config(raw)?;
    let area = raw.crop_area.or(raw.active_area);
    let (width, height) = area.map_or((raw.width, raw.height), |area| (area.d.w, area.d.h));
    Some(width.max(height) / 2)
}

/// [`develop`] at half size: each 2×2 Bayer block becomes one pixel (no
/// interpolation), for exports that need no more than half the sensor.
pub(super) fn develop_half(raw: &rawler::RawImage) -> Result<DisplayImage> {
    develop_sized(raw, true)
}

fn bayer_config(raw: &rawler::RawImage) -> Option<&rawler::rawimage::CFAConfig> {
    match &raw.photometric {
        rawler::rawimage::RawPhotometricInterpretation::Cfa(config)
            if config.cfa.is_rgb() && config.sensor == rawler::imgop::sensor::SensorType::Bayer =>
        {
            Some(config)
        }
        _ => None,
    }
}

fn develop_sized(raw: &rawler::RawImage, half: bool) -> Result<DisplayImage> {
    let (xyz_to_camera, a_fraction) =
        CameraProfile::from_raw(raw).legacy1_xyz_to_camera(raw.wb_coeffs);
    if std::env::var_os("PICASA_TRACE").is_some() {
        eprintln!(
            "PIC_DECODE stage=nef_dual_illuminant_calibration selection={} A_weight={:?} source=NEF_metadata",
            if a_fraction.is_some() { "estimated_as_shot" } else { "default_D65" },
            a_fraction,
        );
    }
    // Preserve float values through tone rendering: never convert rawler's
    // calibrated linear pixels to RGB8 or sRGB-encoded RGB16 first.
    let linear = develop_scene_linear(raw, half, xyz_to_camera)?;
    let width = u32::try_from(linear.width).context("RAW image width exceeds u32")?;
    let height = u32::try_from(linear.height).context("RAW image height exceeds u32")?;
    let gain = scene_exposure_gain(&linear.data);

    // Tone in place: the linear buffer becomes the display buffer, so no
    // second full-size float frame is allocated.
    let mut pixels = linear.data;
    pixels.par_iter_mut().for_each(|pixel| {
        *pixel = render_pixel(*pixel, gain);
    });
    if std::env::var_os("PICASA_TRACE").is_some() {
        eprintln!(
            "PIC_DECODE stage=nef_scene_render source=linear_sensor exposure_stops={:.3} output={}x{} bits=16 jpeg_reference=false",
            gain.log2(),
            width,
            height,
        );
    }
    DisplayImage::new(width, height, pixels)
}

/// One sRGB-encoded channel to 16 bits, exactly as the pre-45 Nikon renderer
/// wrote its output.
fn to_u16(encoded: f32) -> u16 {
    (encoded * 65535.0).round().clamp(0.0, 65535.0) as u16
}

/// Legacy1 output: 16-bit sRGB, then the image crate's 16→8-bit conversion,
/// the two steps the viewer and export applied before candidate 45, so the
/// bytes are unchanged (gate A1).
pub(super) fn legacy_rgba8(frame: DisplayImage) -> Result<RgbaImage> {
    let (width, height) = frame.dimensions();
    let pixels = frame.into_pixels();
    pixels
        .len()
        .checked_mul(3)
        .context("RAW pixel count overflow")?;
    let rgb16: Vec<u16> = pixels
        .par_iter()
        .flat_map_iter(|pixel| pixel.map(to_u16))
        .collect();
    drop(pixels);
    let rgb16: ImageBuffer<Rgb<u16>, Vec<u16>> = ImageBuffer::from_raw(width, height, rgb16)
        .context("RAW development returned an invalid pixel buffer")?;
    Ok(DynamicImage::ImageRgb16(rgb16).into_rgba8())
}

#[cfg(test)]
mod tests {
    use super::super::profile::{invert_matrix, multiply_matrix, SRGB_TO_XYZ};
    use super::*;

    /// The former u16 output: the same pixel, quantised as in Legacy1.
    fn render_pixel16(linear: [f32; 3], exposure: f32) -> [u16; 3] {
        render_pixel(linear, exposure).map(to_u16)
    }

    #[test]
    fn owned_rgb_crop_reuses_storage_and_matches_allocating_crop() {
        use rawler::{
            imgop::{Dim2, Point, Rect},
            pixarray::Color2D,
        };

        for area in [
            Rect::new(Point::new(0, 0), Dim2::new(5, 4)),
            Rect::new(Point::new(0, 0), Dim2::new(3, 4)),
            Rect::new(Point::new(1, 1), Dim2::new(3, 2)),
            Rect::new(Point::new(0, 1), Dim2::new(5, 3)),
        ] {
            let pixels = (0..20).map(|value| [value as f32, -0.0, 0.5]).collect();
            let image = Color2D::new_with(pixels, 5, 4);
            let expected = image.crop(area);
            let original_buffer = image.data.as_ptr();

            let actual = image.crop_owned(area);

            assert_eq!(actual.data.as_ptr(), original_buffer);
            assert_eq!(
                (actual.width, actual.height),
                (expected.width, expected.height)
            );
            assert!(actual
                .data
                .iter()
                .zip(&expected.data)
                .all(|(actual, expected)| {
                    actual.map(f32::to_bits) == expected.map(f32::to_bits)
                }));
            assert_eq!(actual.data.len(), expected.data.len());
        }
    }

    #[test]
    #[ignore = "requires PIC_TEST_RAW pointing to a local Nikon NEF"]
    fn owned_nef_crop_matches_allocating_crop_pixel_for_pixel() {
        let path = std::env::var_os("PIC_TEST_RAW").expect("set PIC_TEST_RAW to a local Nikon NEF");
        let source = rawler::rawsource::RawSource::new(std::path::Path::new(&path)).unwrap();
        let raw = rawler::get_decoder(&source)
            .unwrap()
            .raw_image(
                &source,
                &rawler::decoders::RawDecodeParams::default(),
                false,
            )
            .unwrap();
        let mut steps = RawDevelop::default().steps;
        steps.retain(|step| {
            !matches!(
                step,
                ProcessingStep::WhiteBalance | ProcessingStep::Calibrate | ProcessingStep::SRgb
            )
        });
        let developer = RawDevelop::new_with(&steps);
        let Intermediate::ThreeColor(expected) = developer.develop_intermediate(&raw).unwrap()
        else {
            panic!("expected RGB pixels from the reference path");
        };
        let Intermediate::ThreeColor(actual) = developer
            .develop_intermediate_with_owned_rgb_crop(&raw)
            .unwrap()
        else {
            panic!("expected RGB pixels from the owned crop path");
        };
        assert_eq!(
            (actual.width, actual.height),
            (expected.width, expected.height)
        );
        assert_eq!(actual.data.len(), expected.data.len());
        assert!(actual
            .data
            .iter()
            .zip(&expected.data)
            .all(|(actual, expected)| { actual.map(f32::to_bits) == expected.map(f32::to_bits) }));
    }

    #[test]
    fn camera_matrix_roundtrip_preserves_scene_values_above_white() {
        let profile: CameraMatrix = [
            [0.95, -0.20, 0.05],
            [-0.28, 1.21, 0.11],
            [0.03, -0.08, 0.88],
        ];
        let m = sensor_to_scene_matrix(&profile).expect("invertible camera profile");
        let rgb_to_camera = {
            let mut x = multiply_matrix(&profile, &SRGB_TO_XYZ);
            for row in &mut x {
                let sum: f32 = row.iter().sum();
                row.iter_mut().for_each(|v| *v /= sum);
            }
            x
        };
        for scene in [[1.0, 1.0, 1.0], [2.0, 1.0, 0.4], [0.3, 0.2, 0.8]] {
            let camera = std::array::from_fn::<f32, 3, _>(|i| {
                (0..3).map(|j| rgb_to_camera[i][j] * scene[j]).sum()
            });
            let restored = apply_camera_calibration(camera, [1.0; 4], &m);
            for channel in 0..3 {
                assert!((restored[channel] - scene[channel]).abs() < 0.0001);
            }
        }
        let white = apply_camera_calibration([1.0; 3], [1.0; 4], &m);
        assert!(white.iter().all(|v| (*v - 1.0).abs() < 0.0001));
    }

    #[test]
    fn sensor_clipped_highlights_stay_neutral_after_white_balance() {
        // Typical daylight Nikon multipliers: red and blue are boosted, so a
        // pixel clipped on all three photosites would turn magenta.
        let identity: CameraMatrix = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
        let wb = [2.1, 1.0, 1.6, f32::NAN];
        let clipped = develop_pixel([1.0, 1.0, 1.0], wb, &identity);
        assert!(
            (clipped[0] - clipped[1]).abs() < 1e-4 && (clipped[2] - clipped[1]).abs() < 1e-4,
            "a fully clipped sensor pixel must render neutral, got {clipped:?}"
        );
        let unclipped = develop_pixel([0.6, 0.2, 0.1], wb, &identity);
        assert!(
            (unclipped[0] - 1.26).abs() < 1e-4,
            "unclipped colours keep their highlight headroom, got {unclipped:?}"
        );
    }

    #[test]
    fn camera_calibration_does_not_clip_hdr_values() {
        let identity: CameraMatrix = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
        let out = apply_camera_calibration([1.5, 0.25, 0.1], [2.0, 1.0, 1.0, f32::NAN], &identity);
        assert!(
            out[0] > 1.0,
            "highlight headroom must remain until tone mapping"
        );
        assert!((out[0] - 3.0).abs() < 1e-6);
        assert!((out[1] - 0.25).abs() < 1e-6);
        assert!(invert_matrix(&[[0.0; 3]; 3]).is_none());
    }

    #[test]
    fn highlight_shoulder_is_continuous_and_bounded() {
        assert!(tone_luminance(HIGHLIGHT_KNEE) > 0.0);
        assert!(tone_luminance(0.8) > tone_luminance(HIGHLIGHT_KNEE));
        assert!(tone_luminance(2.0) > tone_luminance(1.0));
        assert!(tone_luminance(100.0) <= 1.0);
        assert!(
            (tone_luminance(HIGHLIGHT_KNEE + 0.00001) - tone_luminance(HIGHLIGHT_KNEE - 0.00001))
                .abs()
                < 0.00003
        );
        let levels: Vec<_> = (0..=200)
            .map(|i| tone_luminance(i as f32 / 100.0))
            .collect();
        assert!(
            levels.windows(2).all(|w| w[1] > w[0]),
            "tone contrast must never reverse highlight or shadow order"
        );
    }

    #[test]
    fn neutral_pixels_do_not_acquire_a_colour_cast() {
        for level in [0.0, 0.03, 0.18, 0.7, 1.0, 3.0] {
            let rgb = render_pixel16([level; 3], 2.0);
            assert_eq!(rgb[0], rgb[1]);
            assert_eq!(rgb[1], rgb[2]);
        }
    }

    #[test]
    fn coloured_midtones_preserve_channel_order_and_increase_chroma() {
        let source = [0.16, 0.10, 0.06];
        let rgb16 = render_pixel16(source, 1.0);
        assert!(rgb16[0] > rgb16[1] && rgb16[1] > rgb16[2]);
        let inverse = |v: u16| {
            let v = f32::from(v) / 65535.0;
            if v <= 0.04045 {
                v / 12.92
            } else {
                ((v + 0.055) / 1.055).powf(2.4)
            }
        };
        let actual = rgb16.map(inverse);
        let actual_luma = luminance(actual);
        let before = source[0] / luminance(source);
        let after = actual[0] / actual_luma;
        assert!(
            after > before,
            "fixed global chroma boost should not desaturate warm RGB"
        );
        assert!(actual.iter().all(|value| *value >= 0.0 && *value <= 1.0));
    }

    #[test]
    fn exposure_is_bounded_and_independent_of_camera_jpeg() {
        // With a 64-pixel sampling stride we need at least 2048 pixels
        // to hit the 32-sample robustness threshold.
        let dark = vec![[0.008; 3]; 4096];
        let bright = vec![[0.9; 3]; 4096];
        assert_eq!(scene_exposure_gain(&dark), 2.7);
        assert_eq!(scene_exposure_gain(&bright), 0.65);
        assert_eq!(scene_exposure_gain(&[]), 1.0);
    }

    #[test]
    fn highlights_remain_ordered_without_rgb_overflow() {
        let low = render_pixel16([0.35; 3], 1.0)[0];
        let mid = render_pixel16([0.70; 3], 1.0)[0];
        let high = render_pixel16([1.6; 3], 1.0)[0];
        assert!(low < mid && mid < high, "{low} < {mid} < {high}");
        assert_eq!(render_pixel16([f32::NAN, 0.2, 0.1], 1.0), [0; 3]);
        assert_eq!(render_pixel16([-5.0, 0.0, 0.0], 1.0), [0; 3]);
    }
}
