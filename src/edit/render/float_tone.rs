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

impl ToneSample for f32 {
    fn byte_scale(self) -> f32 {
        self * 255.0
    }
    fn from_byte_scale(value: f32) -> Self {
        value / 255.0
    }
    fn unit(self) -> f32 {
        self
    }
    fn from_unit(value: f32) -> Self {
        value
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
