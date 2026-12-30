//! Transparent pictures in the gallery: a mid-grey checkerboard behind them.
//!
//! Thumbnails are JPEGs, which hold no transparency. Dropping it shows
//! whatever colour the hidden pixels have, mostly black, so a black logo
//! disappears. Mid-grey keeps black and white artwork readable. Pictures
//! without real transparency keep their exact pixels.

use image::{DynamicImage, RgbImage, RgbaImage};
use rayon::prelude::*;

/// The two greys of the checkerboard.
const GREYS: [u8; 2] = [138, 118];
/// Squares along the picture's long edge, so they look the same at every
/// thumbnail quality.
const SQUARES: u32 = 32;

/// The picture as a thumbnail stores it.
pub(super) fn without_alpha(image: DynamicImage) -> RgbImage {
    if !image.color().has_alpha() {
        return image.into_rgb8();
    }
    let image = image.into_rgba8();
    if super::rgba_fully_opaque(&image) {
        return DynamicImage::ImageRgba8(image).into_rgb8();
    }
    on_checkerboard(&image)
}

fn on_checkerboard(image: &RgbaImage) -> RgbImage {
    let (width, height) = image.dimensions();
    let square = width.max(height).div_ceil(SQUARES).max(1) as usize;
    let row = width as usize;
    let mut pixels = vec![0u8; row * height as usize * 3];
    pixels
        .par_chunks_mut(row * 3)
        .zip(image.as_raw().par_chunks(row * 4))
        .enumerate()
        .for_each(|(y, (to, from))| {
            for (x, (to, from)) in to.chunks_exact_mut(3).zip(from.chunks_exact(4)).enumerate() {
                let grey = u32::from(GREYS[(x / square + y / square) % 2]);
                let alpha = u32::from(from[3]);
                for (to, from) in to.iter_mut().zip(from) {
                    *to = ((u32::from(*from) * alpha + grey * (255 - alpha) + 127) / 255) as u8;
                }
            }
        });
    RgbImage::from_raw(width, height, pixels).expect("RGB buffer matches dimensions")
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{Rgb, Rgba};

    #[test]
    fn only_transparent_parts_show_the_checkerboard() {
        // 64 px long, so squares of 2 px.
        let mut logo = RgbaImage::from_pixel(64, 8, Rgba([0, 0, 0, 0]));
        logo.put_pixel(0, 0, Rgba([0, 0, 0, 255]));
        logo.put_pixel(1, 0, Rgba([255, 255, 255, 255]));
        logo.put_pixel(0, 1, Rgba([255, 255, 255, 128]));
        let shown = without_alpha(DynamicImage::ImageRgba8(logo));
        assert_eq!(shown.get_pixel(0, 0), &Rgb([0; 3]));
        assert_eq!(shown.get_pixel(1, 0), &Rgb([255; 3]));
        assert_eq!(shown.get_pixel(0, 1), &Rgb([197; 3]));
        assert_eq!(shown.get_pixel(1, 1), &Rgb([138; 3]));
        assert_eq!(shown.get_pixel(2, 1), &Rgb([118; 3]));
        assert_eq!(shown.get_pixel(2, 2), &Rgb([138; 3]));
    }

    #[test]
    fn pictures_without_real_transparency_keep_their_exact_pixels() {
        let rgb = RgbImage::from_fn(40, 30, |x, y| Rgb([x as u8 * 6, y as u8 * 8, 77]));
        let opaque = DynamicImage::ImageRgb8(rgb.clone()).into_rgba8();
        assert_eq!(without_alpha(DynamicImage::ImageRgb8(rgb.clone())), rgb);
        assert_eq!(without_alpha(DynamicImage::ImageRgba8(opaque)), rgb);
    }

    /// PIC's own logos, black and white, as PNG and SVG, through the real
    /// thumbnail maker. `PIC_TRANSPARENCY_OUT=<folder>` keeps the pictures.
    #[test]
    fn a_black_and_a_white_logo_both_stay_readable_as_thumbnails() {
        let kept = std::env::var_os("PIC_TRANSPARENCY_OUT").map(std::path::PathBuf::from);
        let folder = kept.clone().unwrap_or_else(|| {
            std::env::temp_dir().join(format!("pic-transparency-{}", std::process::id()))
        });
        for (name, ink) in [
            ("logo-big-PNG-dark.svg", 0u8),
            ("logo-big-SVG.svg", 255),
            ("logo-big-PNG.png", 255),
            ("logo-long-SVG-dark.svg", 0),
            ("logo-long-SVG.svg", 255),
            ("logo-long.PNG.png", 255),
        ] {
            let source = format!("{}/logo/{name}", env!("CARGO_MANIFEST_DIR"));
            let thumbnail = folder.join(format!("{name}.jpg"));
            super::super::create_uncached_with_max(&source, &thumbnail, 320).unwrap();
            let shown = image::open(&thumbnail).unwrap().into_luma8();
            let share = |near: u8| {
                let count = shown
                    .pixels()
                    .filter(|p| p.0[0].abs_diff(near) < 12)
                    .count();
                count as f64 / shown.pixels().len() as f64
            };
            assert!(share(ink) > 0.05, "{name}: the letters are gone");
            assert!(share(128) > 0.3, "{name}: no checkerboard");
        }
        if kept.is_none() {
            let _ = std::fs::remove_dir_all(folder);
        }
    }

    #[test]
    fn opening_a_transparent_photo_replaces_only_its_old_black_thumbnail() {
        let folder =
            std::env::temp_dir().join(format!("pic-transparency-renew-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let photo = |name: &str, alpha: u8| {
            let pixels = RgbaImage::from_pixel(64, 64, Rgba([0, 0, 0, alpha]));
            let source = folder.join(name).to_string_lossy().into_owned();
            pixels.save(&source).unwrap();
            let thumbnail = super::super::cache_path(&source, Some(1), Some(2)).unwrap();
            std::fs::create_dir_all(thumbnail.parent().unwrap()).unwrap();
            RgbImage::new(64, 64).save(&thumbnail).unwrap();
            super::super::renew_transparent_thumbnail(&source, 1, 2, &pixels);
            thumbnail
        };
        let brightness = |path: &std::path::Path| {
            image::open(path).map_or(0, |image| image.into_luma8().get_pixel(3, 3).0[0])
        };
        let opaque = photo("opaque.png", 255);
        assert!(!super::super::priority_upgrade_marked(&opaque));
        let transparent = photo("transparent.png", 0);
        let started = std::time::Instant::now();
        while brightness(&transparent) < 100 && started.elapsed().as_secs() < 10 {
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        let shown = (brightness(&transparent), brightness(&opaque));
        for path in [&opaque, &transparent] {
            let _ = std::fs::remove_file(path);
        }
        let _ = std::fs::remove_dir_all(&folder);
        assert!(shown.0 > 100, "the old black thumbnail is still there");
        assert_eq!(shown.1, 0, "an opaque photo's thumbnail was made again");
    }
}
