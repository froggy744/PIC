//! The RAW development engine's one 8-bit boundary (candidate 45, #282).
//!
//! Everything before this file is floating point; `apply_recipe` still takes
//! RGBA8, so engine output is quantised here and nowhere else (a guard test
//! in `develop.rs` checks this). Candidate 47 deletes this file once
//! `apply_recipe` takes float frames.

use anyhow::{Context, Result};
use image::{DynamicImage, ImageBuffer, Rgb, RgbaImage};
use rayon::prelude::*;

use super::frame::DisplayImage;

/// One sRGB-encoded channel to 16 bits, exactly as the pre-45 Nikon renderer
/// wrote its output.
pub(super) fn to_u16(encoded: f32) -> u16 {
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
