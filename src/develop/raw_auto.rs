//! Explicit RAW Auto: chooses the photo's area tone (`area_tone`). Every
//! ordinary slider stays at zero for the user; only the values are persisted.
use super::{pixel, sensor::CameraImage};
use crate::edit::model::EditRecipe;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn raw_auto_rechecks_the_original_when_delivering_a_result() {
        use crate::develop::{cache::DevelopKey, DevelopSize};
        let path = std::env::temp_dir().join(format!("pic-auto-{}.nef", std::process::id()));
        let file = std::fs::File::create_new(&path).unwrap();
        let before = DevelopKey::for_file(&path, DevelopSize::Full, None).unwrap();
        let context = glib::MainContext::new();
        let result = || {
            context
                .block_on(deliver(
                    path.to_string_lossy().into_owned(),
                    before.clone(),
                    Box::default(),
                ))
                .unwrap()
        };
        assert!(matches!(result(), Outcome::Ready(_)));
        file.set_len(1024).unwrap();
        assert!(matches!(result(), Outcome::Skip(_)));
        std::fs::remove_file(&path).unwrap();
        assert!(matches!(result(), Outcome::Skip(_)));
    }

    fn ramp(level: f32) -> CameraImage {
        let mut frame = crate::develop::test_camera(vec![[0.; 3]; 4096], 5500.);
        for (i, rgb) in frame.pixels.iter_mut().enumerate() {
            *rgb = frame
                .as_shot_neutral
                .map(|x| x * level * (0.25 + (i % 97) as f32 / 64.));
        }
        frame.width = 64;
        frame.height = 64;
        frame
    }

    #[test]
    fn raw_auto_recipe_roundtrip_and_undo() {
        let mut frame = ramp(0.13);
        for pixel in frame.pixels.iter_mut().step_by(8) {
            *pixel = [2.; 3];
        }
        let r = suggest(&frame).unwrap().unwrap();
        assert_eq!(r, suggest(&frame).unwrap().unwrap());
        assert_eq!(r.area_tone.unwrap().strength, 1.);
        // Every slider and Quick Fix is left for the user.
        let untouched = EditRecipe {
            area_tone: None,
            ..r.clone()
        };
        assert_eq!(untouched, EditRecipe::default());
        assert_eq!(EditRecipe::decode(&r.encode()), r);
        let mut session = crate::edit::model::EditSession::for_photo("", true);
        session.replace(r.clone());
        assert!(session.undo());
        assert!(session.recipe.is_default());
        assert!(!session.undo());
        assert!(session.redo());
        assert_eq!(session.recipe, r);
    }

    #[test]
    fn broad_whites_remain_luminous_after_recovery() {
        let mut frame = ramp(0.13);
        for pixel in frame.pixels.iter_mut().step_by(8) {
            *pixel = frame.as_shot_neutral.map(|v| 4.0 * v);
        }
        let recipe = suggest(&frame).unwrap().unwrap();
        assert!(recipe.area_tone.unwrap().highlights > 0.5);
        let scene =
            crate::develop::test_camera_render_float(&frame, recipe.scene2_settings(true).unwrap());
        let result = crate::edit::render::apply_recipe(scene, &recipe.display_stage());
        assert!(result.get_pixel(0, 0)[1] >= 235);
    }

    #[test]
    fn a_high_iso_photo_is_lifted_less() {
        let mut frame = ramp(0.06);
        let clean = suggest(&frame).unwrap().unwrap().area_tone.unwrap();
        frame.iso = 12800.;
        let noisy = suggest(&frame).unwrap().unwrap().area_tone.unwrap();
        assert!(noisy.exposure < clean.exposure && noisy.shadows < clean.shadows);
        assert_eq!(noisy.detail, 0.);
    }

    #[test]
    fn raw_auto_exposure() {
        let exposure = |level| {
            let recipe = suggest(&ramp(level)).unwrap().unwrap();
            recipe.area_tone.unwrap().exposure
        };
        assert!(exposure(0.06) > 0.);
        assert!(exposure(0.85) <= 0.);
        assert!(suggest(&ramp(0.)).unwrap().is_none());
        assert!(suggest(&ramp(f32::NAN)).unwrap().is_none());
    }
}

/// The RAW Auto edit for a photo, or `None` when there is too little tonal
/// range to judge (a blank, black or fully white frame).
pub(crate) fn suggest(frame: &CameraImage) -> anyhow::Result<Option<EditRecipe>> {
    let base = pixel::PixelParams::new(frame, &pixel::RawParams::default())?;
    let (w, h) = (frame.width as usize, frame.height as usize);
    if w == 0 || h == 0 {
        return Ok(None);
    }
    let mut shown = Vec::new();
    for y in (0..h).step_by(h.div_ceil(96)) {
        for x in (0..w).step_by(w.div_ceil(128)) {
            let rgb = frame.pixels[y * w + x];
            if rgb.iter().all(|v| v.is_finite()) {
                shown.push(super::look::luminance(base.render_pixel(rgb)));
            }
        }
    }
    if shown.len() < 64 {
        return Ok(None);
    }
    shown.sort_unstable_by(f32::total_cmp);
    let n = shown.len();
    let (low, middle, high) = (shown[n / 20], shown[n / 2], shown[n * 19 / 20]);
    if high - low < 0.09 || !(0.035..=0.94).contains(&middle) {
        return Ok(None);
    }
    let recipe = EditRecipe {
        area_tone: Some(super::AreaTone::suggest(frame)?),
        ..Default::default()
    };
    // Use exactly the same precision in the live editor and after reopening.
    Ok(Some(EditRecipe::decode(&recipe.encode())))
}

#[test]
#[ignore = "real RAW Auto pairs, see scripts/raw-fixtures/RAW-AUTO.md"]
fn raw_auto_comparison() -> anyhow::Result<()> {
    use super::{camera_frame, DevelopIntent};
    use crate::edit::render::{apply_recipe, RenderFrame};
    let input = std::fs::read_to_string(std::env::var("PIC_RAW_BASELINE_INPUT")?)?;
    let output = std::path::PathBuf::from(std::env::var("PIC_RAW_BASELINE_OUTPUT")?);
    std::fs::create_dir(&output)?;
    let _guard = crate::full_resolution::FullResolutionUse::acquire();
    for (index, path) in input.lines().enumerate() {
        let id = index + 1;
        let camera = camera_frame(
            std::path::Path::new(path),
            0.0,
            DevelopIntent::Background,
            &|| false,
        )?;
        let started = std::time::Instant::now();
        let recipe = suggest(&camera)?.unwrap_or_default();
        let suggest_ms = started.elapsed().as_millis();
        std::fs::write(output.join(format!("{id}.txt")), recipe.encode())?;
        let capture = |label: &str, r: &EditRecipe| -> anyhow::Result<()> {
            let params =
                pixel::PixelParams::new(&camera, &r.scene2_settings(true).unwrap().raw_params())?;
            let frame = pixel::render_float_draft(&camera, &params, 4, &|| false)?;
            let image = apply_recipe(RenderFrame::Float(frame), &r.display_stage());
            crate::thumbnail::apply_orientation(
                image::DynamicImage::ImageRgba8(image),
                crate::thumbnail::exif_orientation(path),
            )
            .save(output.join(format!("{id}-{label}.png")))?;
            Ok(())
        };
        if let Ok(saved) = std::env::var("PIC_TEST_EDIT_RECIPE") {
            let saved = EditRecipe::decode(&saved);
            anyhow::ensure!(saved.scene2_settings(true).is_some(), "expected Scene2");
            capture("saved", &saved)?;
        }
        capture("candidate", &recipe)?;
        let full = |area| -> anyhow::Result<u128> {
            let raw = pixel::RawParams {
                area,
                ..Default::default()
            };
            let params = pixel::PixelParams::new(&camera, &raw)?;
            let started = std::time::Instant::now();
            pixel::render_float(&camera, &params, &|| false)?;
            Ok(started.elapsed().as_millis())
        };
        eprintln!(
            "RAW_AUTO {id} {} suggest_ms={suggest_ms} full_ms={} plain_full_ms={}",
            recipe.encode(),
            full(recipe.area_tone)?,
            full(None)?
        );
        capture("scene2", &EditRecipe::default())?;
        capture(
            "auto",
            &EditRecipe {
                auto_enhance: true,
                ..Default::default()
            },
        )?;
    }
    Ok(())
}

/// No JPEG fallback. The editor and selection command await the same worker.
/// A skip is distinct from an I/O or decoder failure in the activity report.
pub(crate) enum Outcome<T = Box<EditRecipe>> {
    Ready(T),
    Skip(&'static str),
}

pub(crate) async fn analyze(
    path: String,
    stop: std::sync::Arc<std::sync::atomic::AtomicBool>,
) -> anyhow::Result<Outcome> {
    let original = path.clone();
    let pending = gio::spawn_blocking(move || {
        crate::background_compute::run(|| {
            use super::{cache::DevelopKey, camera_frame, DevelopIntent, DevelopSize};
            let cancelled = || stop.load(std::sync::atomic::Ordering::Relaxed);
            if cancelled() {
                return Ok(Outcome::Skip("Cancelled"));
            }
            if !crate::image_format::uses(&path, crate::image_format::DecoderKind::Raw) {
                return Ok(Outcome::Skip("Not a RAW photo"));
            }
            if !crate::source::file_available(&path) {
                return Ok(Outcome::Skip("Original unavailable"));
            }
            let path = std::path::Path::new(&path);
            let before = DevelopKey::for_file(path, DevelopSize::Full, None)?;
            let frame = match camera_frame(path, 0.0, DevelopIntent::Background, &cancelled) {
                Ok(frame) => frame,
                Err(e)
                    if e.is::<super::UnsupportedLayout>()
                        || crate::thumbnail::RawFailure::classify(&e)
                            .falls_back_to_camera_jpeg(true) =>
                {
                    return Ok(Outcome::Skip("RAW sensor data unsupported"))
                }
                Err(e) => return Err(e),
            };
            let recipe = suggest(&frame)?;
            if cancelled() {
                return Ok(Outcome::Skip("Cancelled"));
            }
            Ok::<_, anyhow::Error>(match recipe {
                Some(r) => Outcome::Ready((before, Box::new(r))),
                None => Outcome::Skip("Insufficient tonal range"),
            })
        })
    })
    .await
    .map_err(|_| anyhow::anyhow!("RAW Auto worker stopped"))??;
    match pending {
        Outcome::Skip(reason) => Ok(Outcome::Skip(reason)),
        Outcome::Ready((before, recipe)) => deliver(original, before, recipe).await,
    }
}

// Check after the analysis result has crossed the GTK queue. A local stat
// needs no further yield before the caller applies the recipe. URI metadata
// can involve a network round trip and must stay off the GTK thread.
async fn deliver(
    path: String,
    before: super::cache::DevelopKey,
    recipe: Box<EditRecipe>,
) -> anyhow::Result<Outcome> {
    let remote = path.contains("://");
    let check = move || {
        super::cache::DevelopKey::for_file(
            std::path::Path::new(&path),
            super::DevelopSize::Full,
            None,
        )
    };
    let current = if remote {
        gio::spawn_blocking(check)
            .await
            .map_err(|_| anyhow::anyhow!("RAW Auto version check stopped"))?
    } else {
        check()
    };
    Ok(if current.is_ok_and(|key| key == before) {
        Outcome::Ready(recipe)
    } else {
        Outcome::Skip("Original changed or unavailable")
    })
}

/// `PIC_TEST_EDIT_REFERENCE`: a RAW.
#[test]
#[ignore = "requires a real RAW"]
fn filter_tiles_look_like_the_full_develop() -> anyhow::Result<()> {
    use crate::edit::render;
    let path = std::env::var("PIC_TEST_EDIT_REFERENCE")?;
    let _guard = crate::full_resolution::FullResolutionUse::acquire();
    let recipe = crate::edit::EditRecipe {
        exposure: 0.2,
        highlights: -0.7,
        raw_noise: 0.35,
        ..Default::default()
    };
    let full = render::decode_edit_base(&path, 0, &recipe, 336, 224)?;
    let started = std::time::Instant::now();
    let tile = render::decode_tile_base(&path, 0, &recipe, 336, 224)?;
    eprintln!("tile base in {:?}", started.elapsed());
    assert!(tile.raw_stage_applied && full.raw_stage_applied);
    let show = |base: render::EditBase| render::apply_recipe(base.image, &Default::default());
    let (full, tile) = (show(full), show(tile));
    assert_eq!(full.dimensions(), tile.dimensions());
    let sum: u64 = full
        .iter()
        .zip(tile.iter())
        .map(|(a, b)| u64::from(a.abs_diff(*b)))
        .sum();
    let mean = sum as f64 / full.len() as f64;
    eprintln!("mean difference {mean:.2} levels");
    assert!(mean < 2.0, "{mean}");
    Ok(())
}

#[test]
#[ignore = "requires PIC_TEST_EDIT_REFERENCE pointing to a supported local RAW"]
fn raw_auto_native_export_matches_editor() -> anyhow::Result<()> {
    use crate::edit::render;
    let path = std::env::var("PIC_TEST_EDIT_REFERENCE")?;
    let _guard = crate::full_resolution::FullResolutionUse::acquire();
    let frame = super::camera_image(std::path::Path::new(&path), &|| false)?;
    let mut recipe = suggest(&frame)?.expect("fixture must have sufficient contrast");
    drop(frame);
    let noisy = render::decode_edit_base(&path, 0, &recipe, u32::MAX, u32::MAX)?;
    recipe.raw_noise = 0.4;
    let base = render::decode_edit_base(&path, 0, &recipe, u32::MAX, u32::MAX)?;
    assert!(base.raw_stage_applied);
    let display = base.display_recipe(&recipe);
    let editor = render::apply_recipe(base.image, &display);
    let noisy = render::apply_recipe(noisy.image, &display);
    assert!(editor != noisy, "the noise reduction is in the pixels");
    let (export, source) = render::render_for_export_sourced(&path, 0, &recipe.encode(), 0, 0, 0)?;
    assert!(!source.is_camera_jpeg_fallback());
    assert!(editor == export, "native editor and export pixels differ");
    Ok(())
}
