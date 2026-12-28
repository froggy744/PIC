//! Scene2 pixel stages (candidate 45, #282): from the cached camera RGB
//! ([`CameraImage`]) to display pixels. White balance (in camera space),
//! camera profile (→ linear Rec.2020 → linear sRGB) and exposure are linear,
//! so they fold into one matrix per render; then the Scene2 look. Pure per
//! pixel, nothing here demosaics: a slider change reruns only this.
//!
//! The automatic exposure anchor uses the frame's block summary under the
//! *as-shot* white, so it is the same at every develop size and does not
//! move while the user drags white balance.

use anyhow::{Context, Result};
use rayon::prelude::*;

use super::area_tone::{self, AreaTone};
use super::look::{self, LookParams};
use super::profile::{kelvin_tint, white_xy, CameraMatrix};
use super::sensor::CameraImage;

/// White balance of a Scene2 develop.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum WhiteBalance {
    /// The camera's recorded white.
    AsShot,
    /// A colour temperature (K) and tint (Duv × 1000, + = magenta).
    #[cfg_attr(not(test), allow(dead_code))] // absolute white balance: no editor control yet
    Kelvin { kelvin: f32, tint: f32 },
    /// The editor's Temperature and Tint sliders (-1..=1, 0 = as shot):
    /// temperature moves the white by 100 mired per unit (+ = warmer
    /// picture), tint by 25 tint units (+ = magenta), the display sliders'
    /// directions.
    RelativeToAsShot { temperature: f32, tint: f32 },
}

/// Mired per unit of the Temperature slider.
const MIRED_PER_TEMPERATURE: f32 = 100.0;
/// Tint units (Duv × 1000) per unit of the Tint slider.
const TINT_PER_SLIDER: f32 = 25.0;

/// The RAW-stage settings of a Scene2 develop (recipe keys arrive in 45.5).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct RawParams {
    /// Scene-linear exposure in EV on top of the automatic anchor.
    pub(super) exposure_ev: f32,
    pub(super) white_balance: WhiteBalance,
    /// Highlight recovery, 0..=1.
    pub(super) recovery: f32,
    pub(super) area: Option<AreaTone>,
}

impl Default for RawParams {
    fn default() -> Self {
        Self {
            exposure_ev: 0.0,
            white_balance: WhiteBalance::AsShot,
            recovery: 0.0,
            area: None,
        }
    }
}

/// Everything a pixel needs, computed once per render.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct PixelParams {
    /// Camera RGB → exposed scene-linear sRGB (white balance, profile and
    /// exposure folded together).
    pub(super) matrix: CameraMatrix,
    pub(super) look: LookParams,
    /// The area tone and the user exposure already in `matrix`.
    pub(super) area: Option<(AreaTone, f32)>,
}

/// Exposure targets (Legacy1's, so both processes land at similar
/// brightness): scene luminance of the median and 85th percentile.
const TARGET_MEDIAN: f32 = 0.23;
const TARGET_P85: f32 = 0.68;
const ANCHOR_RANGE: (f32, f32) = (0.65, 2.7);

/// Balanced-camera → linear sRGB matrix with white balance folded in:
/// `M · diag(1 / neutral)`.
fn camera_matrix(image: &CameraImage, neutral: [f32; 3]) -> Result<CameraMatrix> {
    let m = image.profile.scene2_camera_to_linear_srgb(neutral)?;
    Ok(std::array::from_fn(|r| {
        std::array::from_fn(|c| m[r][c] / neutral[c])
    }))
}

pub(super) fn apply(m: &CameraMatrix, v: [f32; 3]) -> [f32; 3] {
    std::array::from_fn(|r| m[r][0] * v[0] + m[r][1] * v[1] + m[r][2] * v[2])
}

/// Gain putting the frame's mid-tones and upper tones near the targets,
/// from the block summary under the as-shot white; 1.0 without a summary.
fn exposure_anchor(image: &CameraImage) -> Result<f32> {
    let matrix = camera_matrix(image, image.as_shot_neutral)?;
    let mut measured: Vec<f32> = image
        .summary
        .iter()
        .map(|cell| look::luminance(apply(&matrix, *cell)))
        .filter(|y| y.is_finite() && *y > 0.0001 && *y < 12.0)
        .collect();
    if measured.len() < 32 {
        return Ok(1.0);
    }
    measured.sort_unstable_by(f32::total_cmp);
    let middle = measured[measured.len() / 2].max(0.002);
    let high = measured[(measured.len() * 85) / 100].max(0.02);
    let gain = ((TARGET_MEDIAN / middle) * (TARGET_P85 / high)).sqrt();
    Ok(gain.clamp(ANCHOR_RANGE.0, ANCHOR_RANGE.1))
}

impl PixelParams {
    pub(super) fn new(image: &CameraImage, params: &RawParams) -> Result<Self> {
        let neutral = match params.white_balance {
            WhiteBalance::AsShot => image.as_shot_neutral,
            WhiteBalance::Kelvin { kelvin, tint } => {
                image.profile.neutral_for_white(white_xy(kelvin, tint))?
            }
            WhiteBalance::RelativeToAsShot { temperature, tint }
                if temperature == 0.0 && tint == 0.0 =>
            {
                image.as_shot_neutral
            }
            WhiteBalance::RelativeToAsShot { temperature, tint } => {
                let (kelvin, as_shot_tint) =
                    kelvin_tint(image.profile.white_of_neutral(image.as_shot_neutral)?);
                // A warmer picture means telling the engine the light was
                // bluer (higher white temperature, lower mired); a magenta
                // picture, that it was greener.
                let mired = (1e6 / kelvin - MIRED_PER_TEMPERATURE * temperature.clamp(-1.0, 1.0))
                    .max(1e6 / 25000.0);
                let white = white_xy(
                    1e6 / mired,
                    as_shot_tint - TINT_PER_SLIDER * tint.clamp(-1.0, 1.0),
                );
                image.profile.neutral_for_white(white)?
            }
        };
        let user_ev = params.exposure_ev.clamp(-10.0, 10.0);
        let gain = exposure_anchor(image)? * user_ev.exp2();
        let matrix = camera_matrix(image, neutral)?.map(|row| row.map(|v| v * gain));
        Ok(Self {
            matrix,
            look: LookParams {
                recovery: params.recovery.clamp(0.0, 1.0),
            },
            area: params.area.map(|tone| (tone, user_ev)),
        })
    }

    /// One camera pixel → sRGB-encoded display value (0..=1, f32), without
    /// the area tone (it needs the pixel's place: [`Self::on`]).
    pub(super) fn render_pixel(&self, camera: [f32; 3]) -> [f32; 3] {
        look::render(apply(&self.matrix, camera), &self.look)
    }

    /// The pixel stages for `image`: a camera pixel and its centre in
    /// full-size pixels → sRGB-encoded display value.
    fn on<'a>(
        &'a self,
        image: &'a CameraImage,
    ) -> Result<impl Fn([f32; 3], f32, f32) -> [f32; 3] + Sync + 'a> {
        let area = match &self.area {
            Some((tone, user_ev)) => Some((tone, *user_ev, image.area_map()?)),
            None => None,
        };
        Ok(move |camera, x, y| match area {
            Some((tone, user_ev, map)) => {
                area_tone::shade(camera, self, user_ev, map.at(x, y), tone)
            }
            None => self.render_pixel(camera),
        })
    }
}

/// Fill the final sRGB-encoded float frame directly, with cancellable parallel rows.
fn display_frame(
    width: u32,
    height: u32,
    cancelled: &(dyn Fn() -> bool + Sync),
    pixel_at: impl Fn(usize, usize) -> [f32; 3] + Sync,
) -> Result<image::Rgba32FImage> {
    anyhow::ensure!(
        width > 0 && height > 0,
        "RAW development returned an empty frame"
    );
    let length = (width as usize)
        .checked_mul(height as usize)
        .and_then(|n| n.checked_mul(4))
        .context("RAW pixel count overflow")?;
    let mut channels = vec![0.0; length];
    channels
        .par_chunks_exact_mut(width as usize * 4)
        .enumerate()
        .try_for_each(|(y, row)| -> Result<()> {
            if cancelled() {
                anyhow::bail!("cancelled at develop_pixels");
            }
            for (x, rgba) in row.chunks_exact_mut(4).enumerate() {
                let [r, g, b] = pixel_at(x, y);
                rgba.copy_from_slice(&[r, g, b, 1.0]);
            }
            Ok(())
        })?;
    image::Rgba32FImage::from_raw(width, height, channels)
        .context("RAW development returned an invalid pixel buffer")
}

pub(super) fn render_float(
    image: &CameraImage,
    params: &PixelParams,
    cancelled: &(dyn Fn() -> bool + Sync),
) -> Result<image::Rgba32FImage> {
    let started = std::time::Instant::now();
    let width = image.width as usize;
    let shade = params.on(image)?;
    let rendered = display_frame(image.width, image.height, cancelled, |x, y| {
        shade(image.pixels[y * width + x], x as f32 + 0.5, y as f32 + 0.5)
    })?;
    if std::env::var_os("PICASA_TRACE").is_some() {
        eprintln!(
            "PIC_DECODE stage=develop_pixels output={}x{} elapsed_ms={:.3}",
            image.width,
            image.height,
            started.elapsed().as_secs_f64() * 1000.0
        );
    }
    Ok(rendered)
}

/// The pixels of [`render_float`] at `places` of `image`, without the rest.
pub(super) fn render_places(
    image: &CameraImage,
    params: &PixelParams,
    places: &[(u32, u32)],
) -> Result<Vec<[f32; 4]>> {
    let shade = params.on(image)?;
    Ok(places
        .par_iter()
        .map(|&(x, y)| {
            let camera = image.pixels[y as usize * image.width as usize + x as usize];
            let [r, g, b] = shade(camera, x as f32 + 0.5, y as f32 + 0.5);
            [r, g, b, 1.0]
        })
        .collect())
}

/// Half size (gate A8, 2026-12-06): each output pixel is its 2×2 block of
/// the full-size frame, every photosite rendered through the pixel stages,
/// then averaged in linear light. The stages are not linear (shadow tone,
/// highlight roll-off), so averaging before them darkened noisy shadows
/// and brightened clipped edges against a downscaled full-size develop.
pub(super) fn render_float_half(
    image: &CameraImage,
    params: &PixelParams,
    cancelled: &(dyn Fn() -> bool + Sync),
) -> Result<image::Rgba32FImage> {
    let started = std::time::Instant::now();
    let width = image.width as usize;
    let shade = params.on(image)?;
    let (half_width, half_height) = (image.width / 2, image.height / 2);
    let rendered = display_frame(half_width, half_height, cancelled, |x, y| {
        let mut sum = [0.0; 3];
        for (dx, dy) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
            let (x, y) = (2 * x + dx, 2 * y + dy);
            let shown = shade(image.pixels[y * width + x], x as f32 + 0.5, y as f32 + 0.5);
            for c in 0..3 {
                sum[c] += super::look::decode_srgb(shown[c]);
            }
        }
        sum.map(|v| super::look::encode_srgb(v * 0.25))
    })?;
    if std::env::var_os("PICASA_TRACE").is_some() {
        eprintln!(
            "PIC_DECODE stage=develop_pixels output={half_width}x{half_height} supersampled=2 elapsed_ms={:.3}",
            started.elapsed().as_secs_f64() * 1000.0
        );
    }
    Ok(rendered)
}

/// A drag draft: one pixel per `step`×`step` block, rendered from the
/// block's mean camera pixel, so the pixel stages run on 1/step² of the
/// pixels. Ragged edge blocks count; the caller scales it back up.
pub(super) fn render_float_draft(
    image: &CameraImage,
    params: &PixelParams,
    step: u32,
    cancelled: &(dyn Fn() -> bool + Sync),
) -> Result<image::Rgba32FImage> {
    anyhow::ensure!(step > 0, "draft step must be positive");
    let started = std::time::Instant::now();
    let step = step as usize;
    let (width, height) = (image.width as usize, image.height as usize);
    let shade = params.on(image)?;
    let (blocks_x, blocks_y) = (width.div_ceil(step), height.div_ceil(step));
    let rendered = display_frame(blocks_x as u32, blocks_y as u32, cancelled, |bx, by| {
        let (left, right) = (bx * step, ((bx + 1) * step).min(width));
        let (top, bottom) = (by * step, ((by + 1) * step).min(height));
        let mut sum = [0.0; 3];
        for y in top..bottom {
            for camera in &image.pixels[y * width + left..y * width + right] {
                for c in 0..3 {
                    sum[c] += camera[c];
                }
            }
        }
        let count = ((bottom - top) * (right - left)) as f32;
        shade(
            sum.map(|v| v / count),
            (left + right) as f32 * 0.5,
            (top + bottom) as f32 * 0.5,
        )
    })?;
    if std::env::var_os("PICASA_TRACE").is_some() {
        eprintln!(
            "PIC_DECODE stage=develop_pixels_draft step={step} output={}x{} elapsed_ms={:.3}",
            rendered.width(),
            rendered.height(),
            started.elapsed().as_secs_f64() * 1000.0
        );
    }
    Ok(rendered)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::super::profile::{Calibration, CameraProfile};
    use super::*;
    use rawler::imgop::xyz::Illuminant;

    const D65_CAL: CameraMatrix = [[0.9, -0.2, 0.0], [-0.4, 1.2, 0.2], [-0.1, 0.2, 0.8]];
    const A_CAL: CameraMatrix = [[1.05, -0.15, 0.0], [-0.3, 1.15, 0.15], [-0.1, 0.16, 1.10]];

    pub(crate) fn image(pixels: Vec<[f32; 3]>, as_shot_kelvin: f32) -> CameraImage {
        let profile = CameraProfile::new(
            [(Illuminant::A, A_CAL), (Illuminant::D65, D65_CAL)]
                .into_iter()
                .map(|(illuminant, m)| Calibration {
                    illuminant,
                    xyz_to_camera: Some(m),
                    forward: None,
                })
                .collect(),
        );
        let as_shot_neutral = profile
            .neutral_for_white(white_xy(as_shot_kelvin, 0.0))
            .unwrap();
        CameraImage {
            width: pixels.len() as u32,
            height: 1,
            pixels,
            as_shot_neutral,
            profile,
            reconstructed: 0,
            summary: Vec::new(),
            iso: 100.0,
            noise: 0.0,
            area: Default::default(),
            upload: Default::default(),
        }
    }

    fn spread(rgb: [f32; 3]) -> f32 {
        rgb.iter().fold(0.0f32, |a, v| a.max(*v)) - rgb.iter().fold(1.0f32, |a, v| a.min(*v))
    }

    #[test]
    fn one_ev_doubles_the_scene_linear_values() {
        let photo = image(vec![[0.2, 0.3, 0.1]], 5000.0);
        let base = PixelParams::new(&photo, &RawParams::default()).unwrap();
        let brighter = PixelParams::new(
            &photo,
            &RawParams {
                exposure_ev: 1.0,
                ..RawParams::default()
            },
        )
        .unwrap();
        for (a, b) in base
            .matrix
            .iter()
            .flatten()
            .zip(brighter.matrix.iter().flatten())
        {
            assert_eq!(*b, 2.0 * a);
        }
    }

    #[test]
    fn a_neutral_stays_neutral_under_any_white_balance() {
        for kelvin in [2700.0, 3400.0, 5000.0, 6500.0, 8500.0] {
            let photo = image(Vec::new(), kelvin);
            // Grey objects lit by this light, at three brightnesses.
            let neutral = photo.as_shot_neutral;
            let greys = [0.05, 0.2, 0.6].map(|level| neutral.map(|n| n * level));
            for white_balance in [
                WhiteBalance::AsShot,
                WhiteBalance::Kelvin { kelvin, tint: 0.0 },
            ] {
                let p = PixelParams::new(
                    &photo,
                    &RawParams {
                        white_balance,
                        ..RawParams::default()
                    },
                )
                .unwrap();
                for grey in greys {
                    let out = p.render_pixel(grey);
                    assert!(spread(out) < 2e-4, "{kelvin} K {white_balance:?}: {out:?}");
                }
            }
            // A warmer setting than the light renders the grey warm.
            let warmer = PixelParams::new(
                &photo,
                &RawParams {
                    white_balance: WhiteBalance::Kelvin {
                        kelvin: kelvin * 1.3,
                        tint: 0.0,
                    },
                    ..RawParams::default()
                },
            )
            .unwrap()
            .render_pixel(greys[1]);
            assert!(warmer[0] > warmer[2] + 0.01, "{kelvin} K: {warmer:?}");
        }
    }

    #[test]
    fn white_balance_sliders_move_away_from_as_shot() {
        let photo = image(Vec::new(), 4300.0);
        let grey = photo.as_shot_neutral.map(|n| n * 0.2);
        let render = |temperature: f32, tint: f32| {
            PixelParams::new(
                &photo,
                &RawParams {
                    white_balance: WhiteBalance::RelativeToAsShot { temperature, tint },
                    ..RawParams::default()
                },
            )
            .unwrap()
            .render_pixel(grey)
        };
        let as_shot = PixelParams::new(&photo, &RawParams::default())
            .unwrap()
            .render_pixel(grey);
        assert_eq!(render(0.0, 0.0), as_shot, "centre is as shot");
        let warmer = render(0.5, 0.0);
        assert!(
            warmer[0] > warmer[2] + 0.01,
            "+ temperature is warmer: {warmer:?}"
        );
        let cooler = render(-0.5, 0.0);
        assert!(
            cooler[2] > cooler[0] + 0.01,
            "- temperature is cooler: {cooler:?}"
        );
        let magenta = render(0.0, 0.5);
        assert!(
            magenta[1] + 0.01 < magenta[0] && magenta[1] + 0.01 < magenta[2],
            "+ tint is magenta: {magenta:?}"
        );
    }

    #[test]
    fn a_draft_renders_one_pixel_per_block() {
        let photo = image(Vec::new(), 5000.0);
        let neutral = photo.as_shot_neutral;
        // 9×5: ragged right column and bottom row; every 2×2 block uniform.
        let (width, height) = (9usize, 5usize);
        let pixels: Vec<[f32; 3]> = (0..width * height)
            .map(|i| {
                let (x, y) = (i % width / 2, i / width / 2);
                let level = 0.05 + 0.1 * (x + 3 * y) as f32;
                [
                    neutral[0] * level * 1.2,
                    neutral[1] * level,
                    neutral[2] * level * 0.8,
                ]
            })
            .collect();
        let photo = CameraImage {
            width: width as u32,
            height: height as u32,
            pixels,
            ..photo
        };
        let params = PixelParams::new(&photo, &RawParams::default()).unwrap();
        let full = render_float(&photo, &params, &|| false).unwrap();
        let draft = render_float_draft(&photo, &params, 2, &|| false).unwrap();
        assert_eq!(draft.dimensions(), (5, 3), "ragged blocks count too");
        for (x, y, pixel) in draft.enumerate_pixels() {
            assert_eq!(pixel, full.get_pixel(2 * x, 2 * y), "block {x},{y}");
        }
    }

    #[test]
    fn a_smooth_gradient_has_no_banding_in_eight_bits() {
        let photo = image(Vec::new(), 5000.0);
        let neutral = photo.as_shot_neutral;
        let steps = 8192;
        let pixels: Vec<[f32; 3]> = (0..steps)
            .map(|i| neutral.map(|n| n * 1.6 * i as f32 / steps as f32))
            .collect();
        let photo = CameraImage {
            width: steps as u32,
            pixels,
            ..photo
        };
        let params = PixelParams::new(&photo, &RawParams::default()).unwrap();
        let out = render_float(&photo, &params, &|| false).unwrap();
        let mut distinct: Vec<_> = out.pixels().map(|p| p[1].to_bits()).collect();
        distinct.dedup();
        assert!(distinct.len() > 256, "Scene2 retained sub-byte gradations");
        let bytes = image::DynamicImage::ImageRgba32F(out).into_rgba8();
        let green: Vec<i32> = bytes.pixels().map(|p| i32::from(p[1])).collect();
        assert!(green.windows(2).all(|w| w[1] >= w[0]), "monotonic");
        let largest_mid_step = green
            .windows(2)
            .filter(|w| (25..=230).contains(&w[0]))
            .map(|w| w[1] - w[0])
            .max()
            .unwrap();
        assert!(largest_mid_step <= 1, "mid-tone step {largest_mid_step}");
    }

    #[test]
    fn a_cancelled_render_stops() {
        let photo = image(vec![[0.2; 3]; 64], 5000.0);
        let params = PixelParams::new(&photo, &RawParams::default()).unwrap();
        let error = render_float(&photo, &params, &|| true).err().unwrap();
        assert_eq!(
            crate::thumbnail::RawFailure::classify(&error),
            crate::thumbnail::RawFailure::Cancelled
        );
    }
}
