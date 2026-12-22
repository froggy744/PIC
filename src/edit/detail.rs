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
}

impl DetailStage {
    /// The shader's `uStagePass` that draws it (1 and 3 are the passes
    /// before and after the detail stages).
    pub fn shader_pass(self) -> i32 {
        match self {
            Self::Smooth => 2,
            Self::ColourNoise => 4,
        }
    }
}

/// The stages that change something, in the order they run.
pub fn stages(values: &Values) -> Vec<DetailStage> {
    [
        (DetailStage::ColourNoise, values.colour_noise),
        (DetailStage::Smooth, values.smooth),
    ]
    .into_iter()
    .filter_map(|(stage, amount)| (amount > 0.001).then_some(stage))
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

/// [`reduce_colour_noise`] at full size, over the photo in `uStageSource`.
/// Needs `luma`, `stageBytes` and the shared uniforms.
pub fn glsl() -> String {
    format!(
        "const int COLOUR_NOISE_STEPS = {};\n\
         const int COLOUR_NOISE_STEP = {STEP};\n\
         const float COLOUR_NOISE_HALF_DISTANCE = {HALF_DISTANCE:?};\n\
         const float COLOUR_NOISE_LUMA_EDGE = {LUMA_EDGE:?};\n\
         const float COLOUR_NOISE_COLOUR_EDGE = {COLOUR_EDGE:?};\n{GLSL}",
        RADIUS / STEP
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
