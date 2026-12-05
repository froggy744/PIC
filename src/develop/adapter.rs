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

/// One sRGB-encoded channel to 8 bits, rounded: Scene2's only quantisation.
fn to_u8(encoded: f32) -> u8 {
    (encoded * 255.0).round().clamp(0.0, 255.0) as u8
}

/// Rows rendered per band: small enough that a band's f32 scratch is a few
/// MB, large enough to keep threads busy.
const BAND_ROWS: usize = 32;

/// Scene2 output: `fill_band(rows, out)` appends the sRGB-encoded f32 pixels
/// of those rows to `out`; each band is quantised to RGBA8 straight away, so
/// no full-size f32 output frame is ever held. An error (e.g. cancellation)
/// from any band ends the render.
pub(super) fn scene2_rgba8(
    width: u32,
    height: u32,
    fill_band: impl Fn(std::ops::Range<usize>, &mut Vec<[f32; 3]>) -> Result<()> + Sync,
) -> Result<RgbaImage> {
    let (w, h) = (width as usize, height as usize);
    anyhow::ensure!(w > 0 && h > 0, "RAW development returned an empty frame");
    let len = w
        .checked_mul(h)
        .and_then(|n| n.checked_mul(4))
        .context("RAW pixel count overflow")?;
    let mut bytes = vec![0u8; len];
    bytes
        .par_chunks_mut(BAND_ROWS * w * 4)
        .enumerate()
        .try_for_each(|(band, out)| {
            let rows = band * BAND_ROWS..((band + 1) * BAND_ROWS).min(h);
            let mut encoded = Vec::with_capacity(rows.len() * w);
            fill_band(rows, &mut encoded)?;
            anyhow::ensure!(encoded.len() * 4 == out.len(), "band size");
            for (pixel, rgba) in encoded.iter().zip(out.chunks_exact_mut(4)) {
                rgba[..3].copy_from_slice(&pixel.map(to_u8));
                rgba[3] = 255;
            }
            Ok(())
        })?;
    RgbaImage::from_raw(width, height, bytes)
        .context("RAW development returned an invalid pixel buffer")
}
