//! Detail stages: the adjustments that read a pixel's neighbours in the
//! finished tone, after Clarity and before Sharpen. [`stages`] is the one
//! place that says which of them run and in what order; the CPU kernel
//! (`render::apply_tone_scaled`) and the GPU one (`live_gpu`) both follow it.
//!
//! Colour noise reduction lives here too, as [`reduce_colour_noise`] and the
//! same formula in [`glsl`].

use image::Rgba;
use rayon::prelude::*;

use super::adjustments::Values;
use super::render::{rgb_luma, ToneImage, ToneSample};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DetailStage {
    /// Before Smooth, which would spread the speckles first.
    ColourNoise,
    Smooth,
    /// After both noise stages, so that it does not strengthen noise.
    Texture,
}

impl DetailStage {
    /// The shader's `uStagePass` that draws it (1 and 3 are the passes
    /// before and after the detail stages).
    pub fn shader_pass(self) -> i32 {
        match self {
            Self::Smooth => 2,
            Self::ColourNoise => 4,
            Self::Texture => 5,
        }
    }
}

/// The stages that change something, in the order they run.
pub fn stages(values: &Values) -> Vec<DetailStage> {
    [
        (DetailStage::ColourNoise, values.colour_noise),
        (DetailStage::Smooth, values.smooth),
        (DetailStage::Texture, values.texture),
    ]
    .into_iter()
    .filter_map(|(stage, amount)| (amount.abs() > 0.001).then_some(stage))
    .collect()
}

/// The window reaches this many source pixels each way, reading every
/// [`STEP`]th: colour speckles are several pixels wide.
const RADIUS: i32 = 6;
const STEP: i32 = 2;
/// Squared source distance at which a neighbour counts half.
const HALF_DISTANCE: f32 = 18.0;
/// Differences, in levels, at which a neighbour counts half: beyond these it
/// is another object, whose colour must not bleed in.
const LUMA_EDGE: f32 = 32.0;
const COLOUR_EDGE: f32 = 40.0;

/// Average the colour around each pixel and keep its brightness. `scale` is
/// output pixels per source pixel, at most 1.
pub(super) fn reduce_colour_noise<T: ToneSample>(image: &mut ToneImage<T>, amount: f32, scale: f32)
where
    Rgba<T>: image::Pixel<Subpixel = T>,
{
    // A shrunk photo has the speckles averaged already, and a window that
    // spans as many fewer pixels.
    let radius = (RADIUS as f32 * scale).floor() as i32;
    if radius == 0 {
        return;
    }
    let step = if scale >= 1.0 { STEP } else { 1 };
    let half_distance = HALF_DISTANCE * scale * scale;
    let strength = 1.0 - (1.0 - amount).powi(2);
    let (width, height) = (image.width() as i32, image.height() as i32);
    let source = image.as_raw().clone();
    let bytes = |at: usize| {
        [
            source[at].byte_scale(),
            source[at + 1].byte_scale(),
            source[at + 2].byte_scale(),
        ]
    };
    let split = |[r, g, b]: [f32; 3]| {
        let luma = rgb_luma(r, g, b);
        (luma, [r - luma, g - luma, b - luma])
    };
    let row_length = width as usize * 4;
    image
        .as_mut()
        .par_chunks_mut(row_length)
        .enumerate()
        .for_each(|(y, row)| {
            for (x, pixel) in row.chunks_exact_mut(4).enumerate() {
                if pixel[3].byte_scale() < 16.0 {
                    continue;
                }
                let (luma, colour) = split(bytes(y * row_length + x * 4));
                let mut sum = colour;
                let mut total = 1.0_f32;
                for dy in (-radius..=radius).step_by(step as usize) {
                    for dx in (-radius..=radius).step_by(step as usize) {
                        let (nx, ny) = (x as i32 + dx, y as i32 + dy);
                        if (dx == 0 && dy == 0) || nx < 0 || ny < 0 || nx >= width || ny >= height {
                            continue;
                        }
                        let at = ny as usize * row_length + nx as usize * 4;
                        if source[at + 3].byte_scale() < 16.0 {
                            continue;
                        }
                        let (other_luma, other) = split(bytes(at));
                        let across = (other_luma - luma).abs() / LUMA_EDGE;
                        let apart = (0..3)
                            .fold(0.0_f32, |apart, i| apart.max((other[i] - colour[i]).abs()))
                            / COLOUR_EDGE;
                        let weight = 1.0
                            / ((1.0 + across * across * across * across)
                                * (1.0 + apart * apart * apart * apart)
                                * (1.0 + (dx * dx + dy * dy) as f32 / half_distance));
                        for i in 0..3 {
                            sum[i] += other[i] * weight;
                        }
                        total += weight;
                    }
                }
                for i in 0..3 {
                    let even = sum[i] / total;
                    let value = luma + colour[i] + (even - colour[i]) * strength;
                    pixel[i] = T::from_byte_scale(value.clamp(0.0, 255.0));
                }
            }
        });
}

/// Texture works on detail between two sizes: finer than the wide average
/// (this many source pixels each way, reading every [`TEXTURE_STEP`]th) and
/// coarser than the pixel and its eight neighbours, which is mostly noise.
const TEXTURE_RADIUS: i32 = 9;
const TEXTURE_STEP: i32 = 3;
const TEXTURE_WIDE: f32 = 4.5;
const TEXTURE_FINE: f32 = 0.85;
/// A brightness difference, in levels, at which a neighbour counts half. A
/// hard edge is not texture, and strengthening it would draw a halo.
const TEXTURE_EDGE: f32 = 40.0;
/// At +1 the detail is this many times stronger again; at -1 it is gone.
const TEXTURE_GAIN: f32 = 1.5;

/// Strengthen (`amount` above 0) or soften medium-sized detail in brightness;
/// the colour follows. `scale` is output pixels per source pixel, at most 1.
pub(super) fn apply_texture<T: ToneSample>(image: &mut ToneImage<T>, amount: f32, scale: f32)
where
    Rgba<T>: image::Pixel<Subpixel = T>,
{
    let radius = (TEXTURE_RADIUS as f32 * scale).floor() as i32;
    if radius == 0 {
        return;
    }
    let step = ((TEXTURE_STEP as f32 * scale).round() as i32).max(1);
    let falloff = |sigma: f32| 1.0 / (2.0 * sigma * sigma * scale * scale);
    let (wide_falloff, fine_falloff) = (falloff(TEXTURE_WIDE), falloff(TEXTURE_FINE));
    let strength = if amount > 0.0 {
        amount * TEXTURE_GAIN
    } else {
        amount
    };
    let (width, height) = (image.width() as i32, image.height() as i32);
    // Brightness in levels; below 0 where the photo is transparent.
    let luma: Vec<f32> = image
        .as_raw()
        .par_chunks_exact(4)
        .map(|p| {
            if p[3].byte_scale() < 16.0 {
                -1.0
            } else {
                rgb_luma(p[0].byte_scale(), p[1].byte_scale(), p[2].byte_scale())
            }
        })
        .collect();
    let average = |x: i32, y: i32, radius: i32, step: i32, falloff: f32| {
        let centre = luma[(y * width + x) as usize];
        let (mut sum, mut total) = (centre, 1.0_f32);
        for dy in (-radius..=radius).step_by(step as usize) {
            for dx in (-radius..=radius).step_by(step as usize) {
                let (nx, ny) = (x + dx, y + dy);
                if (dx == 0 && dy == 0) || nx < 0 || ny < 0 || nx >= width || ny >= height {
                    continue;
                }
                let other = luma[(ny * width + nx) as usize];
                if other < 0.0 {
                    continue;
                }
                let across = (other - centre).abs() / TEXTURE_EDGE;
                let weight = (-((dx * dx + dy * dy) as f32) * falloff).exp()
                    / (1.0 + across * across * across * across);
                sum += other * weight;
                total += weight;
            }
        }
        sum / total
    };
    image
        .as_mut()
        .par_chunks_mut(width as usize * 4)
        .enumerate()
        .for_each(|(y, row)| {
            for (x, pixel) in row.chunks_exact_mut(4).enumerate() {
                let (x, y) = (x as i32, y as i32);
                let centre = luma[(y * width + x) as usize];
                if centre < 0.0 {
                    continue;
                }
                let detail =
                    average(x, y, 1, 1, fine_falloff) - average(x, y, radius, step, wide_falloff);
                let target = (centre + detail * strength).clamp(0.0, 255.0);
                let gain = (target / centre.max(2.55)).clamp(0.25, 3.0);
                for channel in &mut pixel[..3] {
                    let value = channel.byte_scale() * gain;
                    *channel = T::from_byte_scale(value.clamp(0.0, 255.0));
                }
            }
        });
}

/// [`reduce_colour_noise`] and [`apply_texture`] at full size, over the photo in `uStageSource`.
/// Needs `luma`, `stageBytes` and the shared uniforms.
pub fn glsl() -> String {
    format!(
        "const int COLOUR_NOISE_STEPS = {};\n\
         const int COLOUR_NOISE_STEP = {STEP};\n\
         const float COLOUR_NOISE_HALF_DISTANCE = {HALF_DISTANCE:?};\n\
         const float COLOUR_NOISE_LUMA_EDGE = {LUMA_EDGE:?};\n\
         const float COLOUR_NOISE_COLOUR_EDGE = {COLOUR_EDGE:?};\n\
         const int TEXTURE_STEPS = {};\n\
         const int TEXTURE_STEP = {TEXTURE_STEP};\n\
         const float TEXTURE_WIDE_FALLOFF = {:?};\n\
         const float TEXTURE_FINE_FALLOFF = {:?};\n\
         const float TEXTURE_EDGE = {TEXTURE_EDGE:?};\n\
         const float TEXTURE_GAIN = {TEXTURE_GAIN:?};\n{GLSL}",
        RADIUS / STEP,
        TEXTURE_RADIUS / TEXTURE_STEP,
        1.0 / (2.0 * TEXTURE_WIDE * TEXTURE_WIDE),
        1.0 / (2.0 * TEXTURE_FINE * TEXTURE_FINE),
    )
}

const GLSL: &str = r#"
vec4 colourNoiseReduced(ivec2 coord) {
    vec4 px = texelFetch(uStageSource, coord, 0);
    if (px.a < 16.0/255.0) return px;
    ivec2 size = ivec2(uOutputSize);
    vec3 bytes = stageBytes(px.rgb * 255.0);
    float y = luma(bytes);
    vec3 colour = bytes - vec3(y);
    vec3 sum = colour;
    float total = 1.0;
    for (int j = -COLOUR_NOISE_STEPS; j <= COLOUR_NOISE_STEPS; ++j) {
        for (int i = -COLOUR_NOISE_STEPS; i <= COLOUR_NOISE_STEPS; ++i) {
            ivec2 d = ivec2(i, j) * COLOUR_NOISE_STEP;
            ivec2 at = coord + d;
            if ((i == 0 && j == 0) || at.x < 0 || at.y < 0 || at.x >= size.x || at.y >= size.y)
                continue;
            vec4 other = texelFetch(uStageSource, at, 0);
            if (other.a < 16.0/255.0) continue;
            vec3 otherBytes = stageBytes(other.rgb * 255.0);
            float otherY = luma(otherBytes);
            vec3 otherColour = otherBytes - vec3(otherY);
            float across = abs(otherY - y) / COLOUR_NOISE_LUMA_EDGE;
            vec3 gap = abs(otherColour - colour);
            float apart = max(gap.r, max(gap.g, gap.b)) / COLOUR_NOISE_COLOUR_EDGE;
            float weight = 1.0 / ((1.0 + across * across * across * across)
                                * (1.0 + apart * apart * apart * apart)
                                * (1.0 + float(d.x * d.x + d.y * d.y) / COLOUR_NOISE_HALF_DISTANCE));
            sum += otherColour * weight;
            total += weight;
        }
    }
    float strength = 1.0 - (1.0 - uColourNoise) * (1.0 - uColourNoise);
    vec3 result = vec3(y) + colour + (sum / total - colour) * strength;
    return vec4(stageBytes(clamp(result, 0.0, 255.0)) / 255.0, px.a);
}
float textureAverage(ivec2 coord, float centre, int steps, int stride, float falloff) {
    ivec2 size = ivec2(uOutputSize);
    float sum = centre;
    float total = 1.0;
    for (int j = -steps; j <= steps; ++j) {
        for (int i = -steps; i <= steps; ++i) {
            ivec2 d = ivec2(i, j) * stride;
            ivec2 at = coord + d;
            if ((i == 0 && j == 0) || at.x < 0 || at.y < 0 || at.x >= size.x || at.y >= size.y)
                continue;
            vec4 other = texelFetch(uStageSource, at, 0);
            if (other.a < 16.0/255.0) continue;
            float y = luma(stageBytes(other.rgb * 255.0));
            float across = abs(y - centre) / TEXTURE_EDGE;
            float weight = exp(-float(d.x * d.x + d.y * d.y) * falloff)
                         / (1.0 + across * across * across * across);
            sum += y * weight;
            total += weight;
        }
    }
    return sum / total;
}
vec4 textured(ivec2 coord) {
    vec4 px = texelFetch(uStageSource, coord, 0);
    if (px.a < 16.0/255.0) return px;
    vec3 bytes = stageBytes(px.rgb * 255.0);
    float centre = luma(bytes);
    float detail = textureAverage(coord, centre, 1, 1, TEXTURE_FINE_FALLOFF)
                 - textureAverage(coord, centre, TEXTURE_STEPS, TEXTURE_STEP, TEXTURE_WIDE_FALLOFF);
    float strength = uTexture > 0.0 ? uTexture * TEXTURE_GAIN : uTexture;
    float target = clamp(centre + detail * strength, 0.0, 255.0);
    float gain = clamp(target / max(centre, 2.55), 0.25, 3.0);
    return vec4(stageBytes(clamp(bytes * gain, 0.0, 255.0)) / 255.0, px.a);
}
"#;

#[cfg(test)]
mod tests {
    use super::*;
    use image::RgbaImage;

    /// Mean difference between red and blue around a grey, and the spread of
    /// brightness, over the inside of an area.
    fn speckle(image: &RgbaImage, from: u32, to: u32) -> f32 {
        let mut sum = 0.0;
        for y in 8..image.height() - 8 {
            for x in from..to {
                let p = image.get_pixel(x, y);
                sum += (p[0] as f32 - p[2] as f32).abs();
            }
        }
        sum / ((to - from) * (image.height() - 16)) as f32
    }

    #[test]
    fn colour_speckles_go_while_brightness_and_colour_edges_stay() {
        // Left: grey with coloured speckles two pixels wide. Right: plain red.
        let noisy = RgbaImage::from_fn(96, 64, |x, y| {
            if x >= 48 {
                return Rgba([190, 40, 40, 255]);
            }
            let hash = ((x / 2) * 7919 + (y / 2) * 104_729) ^ 0x5bd1;
            let shift = (hash.wrapping_mul(2_654_435_761) >> 24) as i32 % 31 - 15;
            Rgba([(110 + shift) as u8, 110, (110 - shift) as u8, 255])
        });
        let mut clean = noisy.clone();
        reduce_colour_noise(&mut clean, 1.0, 1.0);
        let (before, after) = (speckle(&noisy, 8, 40), speckle(&clean, 8, 40));
        assert!(after < before * 0.35, "{before} to {after}");
        for (a, b) in noisy.pixels().zip(clean.pixels()) {
            let luma = |p: &Rgba<u8>| rgb_luma(p[0] as f32, p[1] as f32, p[2] as f32);
            assert!((luma(a) - luma(b)).abs() <= 1.0, "{a:?} {b:?}");
        }
        for y in 0..64 {
            let edge = clean.get_pixel(48, y);
            assert!(edge[0] >= 185 && edge[1] <= 45, "red stays red: {edge:?}");
            let grey = clean.get_pixel(47, y);
            assert!(grey[0].abs_diff(grey[1]) < 18, "no red bleeds: {grey:?}");
        }
        let mut small = noisy.clone();
        reduce_colour_noise(&mut small, 1.0, 0.1);
        assert_eq!(small, noisy, "nothing left to average at a tenth");
    }

    /// Texture acts on waves of a dozen pixels, and leaves single-pixel noise,
    /// flat areas and the level beside a hard edge nearly alone.
    #[test]
    fn texture_moves_medium_detail_and_draws_no_halo() {
        let grey = |value: f32| Rgba([value as u8, value as u8, value as u8, 255]);
        let swing = |image: &RgbaImage| {
            let row = (24..72).map(|x| image.get_pixel(x, 32)[0]);
            f32::from(row.clone().max().unwrap() - row.min().unwrap())
        };
        let with = |image: &RgbaImage, amount: f32| {
            let mut image = image.clone();
            apply_texture(&mut image, amount, 1.0);
            image
        };
        let waves = RgbaImage::from_fn(96, 64, |x, _| {
            grey(120.0 + 12.0 * (x as f32 * std::f32::consts::TAU / 12.0).sin())
        });
        let before = swing(&waves);
        assert!(swing(&with(&waves, 1.0)) > before * 1.6);
        assert!(swing(&with(&waves, -1.0)) < before * 0.5);

        let noise = RgbaImage::from_fn(96, 64, |x, y| grey(116.0 + 8.0 * ((x + y) % 2) as f32));
        assert!(swing(&with(&noise, 1.0)) <= swing(&noise) + 6.0);

        let edge = RgbaImage::from_fn(96, 64, |x, _| grey(if x < 48 { 40.0 } else { 220.0 }));
        for (a, b) in with(&edge, 1.0).pixels().zip(edge.pixels()) {
            assert!(a[0].abs_diff(b[0]) <= 2, "halo: {a:?} for {b:?}");
        }
    }

    #[test]
    fn stages_run_only_when_on_and_colour_noise_first() {
        assert_eq!(stages(&Values::default()), []);
        let both = Values {
            smooth: 0.2,
            colour_noise: 0.2,
            ..Values::default()
        };
        assert_eq!(
            stages(&both),
            [DetailStage::ColourNoise, DetailStage::Smooth]
        );
    }
}
