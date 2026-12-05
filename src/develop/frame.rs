//! Float frames that travel through the RAW development engine. No integer
//! pixel type lives here: only [`super::adapter`] quantises.

use anyhow::{ensure, Result};

/// Display-referred RGB, sRGB-encoded, before quantisation (nominally
/// 0..=1). The engine's output; [`super::adapter`] turns it into 8 bits
/// until candidate 47 lets `apply_recipe` take it directly.
pub(super) struct DisplayImage {
    width: u32,
    height: u32,
    pixels: Vec<[f32; 3]>,
}

impl DisplayImage {
    pub(super) fn new(width: u32, height: u32, pixels: Vec<[f32; 3]>) -> Result<Self> {
        ensure!(
            pixels.len() == width as usize * height as usize,
            "display frame {width}x{height} has {} pixels",
            pixels.len()
        );
        Ok(Self {
            width,
            height,
            pixels,
        })
    }

    pub(super) fn dimensions(&self) -> (u32, u32) {
        (self.width, self.height)
    }

    pub(super) fn into_pixels(self) -> Vec<[f32; 3]> {
        self.pixels
    }
}
