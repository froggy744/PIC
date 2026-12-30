//! What Auto Brightness and Auto Enhance find in a photo, from the pixels
//! they look at alone: a few hundred thousand of 24 million. The result is
//! the one [`super::apply_tone_scaled`] gets from the whole frame, so the
//! graphics card can draw an edit with automatic corrections at once.
use super::*;

/// Whether [`measure_auto`] can answer for `recipe`: every stage before the
/// automatic corrections must work on one pixel at a time.
pub(in crate::edit) fn can_measure(recipe: &EditRecipe) -> bool {
    recipe.straighten.abs() < 0.01
        && recipe.perspective.is_neutral()
        && (recipe.filter_amount <= 0.0 || filters::works_per_pixel(recipe.filter))
}

/// `size` is the photo's after its library rotation, before the crop. `read`
/// returns the pixels at the places it is given. [`can_measure`] must hold.
pub(in crate::edit) fn measure_auto<T: ToneSample>(
    size: (u32, u32),
    recipe: &EditRecipe,
    read: impl Fn(&[(u32, u32)]) -> Result<Vec<[T; 4]>>,
) -> Result<AutoFindings>
where
    Rgba<T>: image::Pixel<Subpixel = T>,
{
    let mut findings = AutoFindings::default();
    let amount = recipe.filter_amount.clamp(0.0, 1.0);
    if amount <= 0.0 {
        return Ok(findings);
    }
    let (left, top, width, height) = if recipe.crop.is_full() {
        (0, 0, size.0, size.1)
    } else {
        crop_bounds(size.0, size.1, recipe.crop)
    };
    // One row holding the pixels at `places` of the cropped photo, filtered.
    let row = |places: Vec<(u32, u32)>| -> Result<ToneImage<T>> {
        let uncropped: Vec<_> = places.iter().map(|(x, y)| (x + left, y + top)).collect();
        let pixels = read(&uncropped)?;
        let mut image = ToneImage::from_raw(places.len() as u32, 1, pixels.into_flattened())
            .context("one pixel per place")?;
        if recipe.filter != filters::FilterPreset::None {
            let unfiltered = (amount < 1.0).then(|| image.clone());
            filters::apply_filter_at(&mut image, recipe.filter, (width, height), &places);
            if let Some(unfiltered) = unfiltered {
                blend_filter_amount(&mut image, &unfiltered, amount);
            }
        }
        Ok(image)
    };
    // Every `step`th pixel, row after row. Reading such a row again takes all
    // of it: it is too short for a second step.
    let every = |step: usize| {
        (0..width as usize * height as usize)
            .step_by(step)
            .map(|i| ((i % width as usize) as u32, (i / width as usize) as u32))
            .collect::<Vec<_>>()
    };
    let grid = super::super::auto_develop::sample_steps(width as usize, height as usize);
    let across = (width as usize).div_ceil(grid.0);

    let mut colour = match recipe.auto_color {
        true => Some(row(every(auto_color_step(width, height)))?),
        false => None,
    };
    let mut tones = match recipe.auto_contrast || recipe.auto_brightness {
        true => Some(row(every(auto_brightness_step(width, height)))?),
        false => None,
    };
    let mut scene = match recipe.auto_enhance {
        true => Some(row((0..height)
            .step_by(grid.1)
            .flat_map(|y| (0..width).step_by(grid.0).map(move |x| (x, y)))
            .collect())?),
        false => None,
    };
    if let Some(gains) = colour.take().and_then(|image| auto_color_gains(&image)) {
        for image in [&mut tones, &mut scene].into_iter().flatten() {
            balance_colour(image, gains);
        }
    }
    if recipe.auto_contrast {
        if let Some(plan) = tones.as_ref().and_then(auto_contrast_plan) {
            for image in [&mut tones, &mut scene].into_iter().flatten() {
                stretch_contrast(image, plan);
            }
        }
    }
    if recipe.auto_brightness {
        findings.brightness = tones.as_ref().and_then(auto_brightness_of);
        if let (Some(plan), Some(image)) = (findings.brightness, &mut scene) {
            brighten(image, plan);
        }
    }
    if let Some(image) = scene {
        let pixels = image.as_raw();
        findings.enhance = super::super::auto_develop::enhance_plan(
            (width as usize, height as usize),
            |x, y| {
                let at = (y / grid.1 * across + x / grid.0) * 4;
                [0, 1, 2, 3].map(|channel| pixels[at + channel].byte_scale())
            },
            recipe.legacy_auto_enhance,
        );
    }
    Ok(findings)
}

/// Size of a `size` picture turned by its EXIF `orientation`, then by the
/// library `rotation` in degrees.
pub(in crate::edit) fn turned_size(
    (width, height): (u32, u32),
    orientation: u16,
    rotation: i32,
) -> (u32, u32) {
    if (5..=8).contains(&orientation) != (rotation.rem_euclid(180) == 90) {
        (height, width)
    } else {
        (width, height)
    }
}

/// Where a pixel of the picture turned as in [`turned_size`] comes from.
pub(in crate::edit) fn unturned(
    size: (u32, u32),
    orientation: u16,
    rotation: i32,
    (x, y): (u32, u32),
) -> (u32, u32) {
    let back = |(width, height): (u32, u32), degrees: i32, (x, y): (u32, u32)| match degrees {
        90 => (y, height - 1 - x),
        180 => (width - 1 - x, height - 1 - y),
        270 => (width - 1 - y, x),
        _ => (x, y),
    };
    let upright = turned_size(size, orientation, 0);
    let (x, y) = back(upright, rotation.rem_euclid(360), (x, y));
    let degrees = match orientation {
        3 => 180,
        6 | 7 => 90,
        5 | 8 => 270,
        _ => 0,
    };
    let (x, y) = back(size, degrees, (x, y));
    match orientation {
        2 | 5 | 7 => (size.0 - 1 - x, y),
        4 => (x, size.1 - 1 - y),
        _ => (x, y),
    }
}

#[cfg(test)]
mod tests {
    use super::super::super::filters::FilterPreset;
    use super::*;

    /// A backlit scene with skin, a colour cast and a gradient, so that every
    /// correction has something to do.
    fn scene(width: u32, height: u32) -> image::Rgba32FImage {
        image::Rgba32FImage::from_fn(width, height, |x, y| {
            let (u, v) = (x as f32 / width as f32, y as f32 / height as f32);
            let ripple = ((x * 7 + y * 13) % 29) as f32 / 290.0;
            Rgba(if v < 0.45 {
                [0.80 + ripple, 0.84 + ripple, 0.95, 1.0]
            } else if u < 0.2 {
                [0.62 + ripple, 0.45 + ripple, 0.36 + ripple, 1.0]
            } else {
                let dark = 0.04 + 0.25 * u + ripple;
                [dark * 1.05, dark, dark * 0.9, 1.0]
            })
        })
    }

    fn assert_as_the_whole_frame<T: ToneSample>(image: &ToneImage<T>, recipe: &EditRecipe)
    where
        Rgba<T>: image::Pixel<Subpixel = T>,
        T: RenderChannel,
    {
        let mut whole = AutoFindings::default();
        apply_tone_measured(
            apply_geometry(image.clone(), recipe),
            recipe,
            1.0,
            || false,
            &mut whole,
        );
        assert!(can_measure(recipe));
        let read = |places: &[(u32, u32)]| {
            Ok(places
                .iter()
                .map(|(x, y)| image.get_pixel(*x, *y).0)
                .collect())
        };
        let found = measure_auto(image.dimensions(), recipe, read).unwrap();
        assert_eq!(found, whole, "{:?}", recipe.filter);
    }

    #[test]
    fn a_few_pixels_tell_what_the_whole_frame_does() {
        // Both steps above one, and neither divides the size.
        let float = scene(811, 1013);
        let bytes = image::DynamicImage::ImageRgba32F(float.clone()).into_rgba8();
        let filters = FilterPreset::ALL
            .iter()
            .filter(|filter| filters::works_per_pixel(**filter));
        // Every filter whole with some of the corrections, and in part, on a
        // cropped photo, with all of them.
        for (index, &filter) in filters.enumerate() {
            let recipe = |bits: u8| EditRecipe {
                filter,
                auto_color: bits & 1 != 0,
                auto_contrast: bits & 2 != 0,
                auto_brightness: bits & 4 != 0,
                auto_enhance: bits & 8 != 0,
                ..EditRecipe::default()
            };
            assert_as_the_whole_frame(&bytes, &recipe([0b1000, 0b0100, 0b1100][index % 3]));
            let mut partial = recipe(0b1111);
            partial.filter_amount = 0.6;
            partial.crop.left = 0.13;
            assert_as_the_whole_frame(&float, &partial);
        }
    }

    #[test]
    fn a_place_in_the_turned_picture_is_found_in_the_file() {
        let image = image::Rgba32FImage::from_fn(5, 3, |x, y| Rgba([x as f32, y as f32, 0.0, 1.0]));
        for orientation in 1..=8 {
            for rotation in [0, 90, 180, 270] {
                let turned = apply_library_rotation(
                    crate::thumbnail::apply_orientation(image.clone().into(), orientation)
                        .into_rgba32f(),
                    rotation,
                );
                let size = turned_size((5, 3), orientation, rotation);
                assert_eq!(size, turned.dimensions(), "{orientation} {rotation}");
                for (x, y, pixel) in turned.enumerate_pixels() {
                    let (from_x, from_y) = unturned((5, 3), orientation, rotation, (x, y));
                    assert_eq!(
                        [from_x as f32, from_y as f32],
                        pixel.0[..2],
                        "{orientation} {rotation}"
                    );
                }
            }
        }
    }
}
