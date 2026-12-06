//! Storage conventions for the shared display-referred tone pipeline.
//! Existing filters use both unit RGB and 0–255 photographic thresholds.
//! The float backend preserves fractional values in either convention.

use super::{apply_tone_scaled, EditRecipe};
use image::{ImageBuffer, Rgba, Rgba32FImage};

pub(crate) type ToneImage<T> = ImageBuffer<Rgba<T>, Vec<T>>;

pub(crate) trait ToneSample: image::Primitive + Send + Sync + 'static {
    fn byte_scale(self) -> f32;
    fn from_byte_scale(value: f32) -> Self;
    fn unit(self) -> f32;
    fn from_unit(value: f32) -> Self;
}

impl ToneSample for u8 {
    fn byte_scale(self) -> f32 {
        self as f32
    }
    fn from_byte_scale(value: f32) -> Self {
        value.round() as u8
    }
    fn unit(self) -> f32 {
        self as f32 / 255.0
    }
    fn from_unit(value: f32) -> Self {
        (value.clamp(0.0, 1.0) * 255.0).round() as u8
    }
}

// Every stage hands the next a display value in 0..=1, as the byte path
// (by its type) and the GPU (`stageRgb`, after every stage) do: a sharpening
// overshoot above white is not light, and keeping it would let a later stage
// (vignette, filter blend) pull a halo back into view that preview never
// showed. Only the fraction between byte codes is kept; NaN becomes 0 as the
// byte cast does.
pub(crate) fn display_range(value: f32) -> f32 {
    value.max(0.0).min(1.0)
}

impl ToneSample for f32 {
    fn byte_scale(self) -> f32 {
        self * 255.0
    }
    fn from_byte_scale(value: f32) -> Self {
        display_range(value / 255.0)
    }
    fn unit(self) -> f32 {
        self
    }
    fn from_unit(value: f32) -> Self {
        display_range(value)
    }
}

pub(crate) fn apply_float_tone_scaled(
    image: Rgba32FImage,
    recipe: &EditRecipe,
    scale: f32,
    cancelled: impl Fn() -> bool,
) -> Option<Rgba32FImage> {
    apply_tone_scaled(image, recipe, scale, cancelled)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The float path keeps fractions, not range: on a byte-exact source it
    /// lands within quantisation of the byte path, which every stage clamps.
    /// Sharpen overshoot pulled back by vignette or a filter blend was up to
    /// 101 levels apart before stage outputs were held to 0..=1.
    #[test]
    fn float_stages_follow_the_byte_path_within_quantisation() {
        // Byte-exact source with hard edges near white and black.
        let bytes = image::RgbaImage::from_fn(96, 64, |x, y| {
            let v = if (x / 6 + y / 6) % 2 == 0 { 252 } else { 6 };
            image::Rgba([v, (v as u32 * 9 / 10) as u8, v.saturating_sub(3), 255])
        });
        let float = image::DynamicImage::ImageRgba8(bytes.clone()).into_rgba32f();
        let cases: Vec<(&str, EditRecipe)> = vec![
            (
                "sharpen+vignette",
                EditRecipe {
                    sharpen: 1.0,
                    vignette: 0.6,
                    ..Default::default()
                },
            ),
            (
                "sharpen+clarity",
                EditRecipe {
                    sharpen: 1.0,
                    clarity: 0.8,
                    ..Default::default()
                },
            ),
            (
                "clarity+exposure",
                EditRecipe {
                    clarity: 1.0,
                    exposure: -0.5,
                    ..Default::default()
                },
            ),
            (
                "exposure+sharpen+smooth",
                EditRecipe {
                    exposure: 0.6,
                    sharpen: 1.0,
                    smooth: 0.5,
                    ..Default::default()
                },
            ),
            (
                "filter+sharpen",
                EditRecipe {
                    filter: crate::edit::filters::FilterPreset::Clarendon,
                    filter_amount: 0.7,
                    sharpen: 1.0,
                    vignette: 0.4,
                    ..Default::default()
                },
            ),
            (
                "shadows+highlights+sharpen",
                EditRecipe {
                    shadows: 0.8,
                    highlights: -0.8,
                    sharpen: 1.0,
                    ..Default::default()
                },
            ),
        ];
        for (name, recipe) in cases {
            let b = apply_tone_scaled(bytes.clone(), &recipe, 1.0, || false).unwrap();
            let f = apply_float_tone_scaled(float.clone(), &recipe, 1.0, || false).unwrap();
            let out_of_range = f
                .as_raw()
                .iter()
                .filter(|v| !(0.0..=1.0).contains(*v))
                .count();
            let diffs: Vec<f32> = b
                .as_raw()
                .iter()
                .zip(f.as_raw())
                .map(|(b, f)| (*b as f32 - f.clamp(0.0, 1.0) * 255.0).abs())
                .collect();
            let max = diffs.iter().cloned().fold(0.0, f32::max);
            let mean = diffs.iter().sum::<f32>() / diffs.len() as f32;
            assert_eq!(out_of_range, 0, "{name}");
            assert!(
                mean < 0.5 && max < 3.0,
                "{name}: mean {mean:.3}, max {max:.2} levels"
            );
        }
    }

    #[test]
    fn sub_byte_gradient_survives_manual_filter_and_detail_stages() {
        let source = Rgba32FImage::from_fn(128, 8, |x, _| {
            let gray = 0.24 + x as f32 / 65535.0;
            Rgba([gray, gray, gray, 0.813])
        });
        let recipe = EditRecipe {
            filter: crate::edit::filters::FilterPreset::Clarendon,
            filter_amount: 0.4,
            exposure: 0.25,
            smooth: 0.25,
            sharpen: 0.3,
            ..Default::default()
        };
        let out = apply_float_tone_scaled(source, &recipe, 1.0, || false).unwrap();
        assert!(
            out.as_raw().iter().any(|value| {
                let byte_position = value * 255.0;
                (byte_position - byte_position.round()).abs() > 0.001
            }),
            "float tone should preserve values between adjacent 8-bit codes"
        );
        assert!(out.as_raw().iter().all(|value| value.is_finite()));
    }
}
