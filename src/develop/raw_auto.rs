//! Explicit RAW Auto. Only the resulting ordinary slider values are persisted.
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
        assert!(r.highlights < 0. && r.whites < 0.);
        assert!(r.fill_light > 0. && r.shadows < 0.);
        assert!(r.vibrance > 0.);
        assert_eq!(r.display_stage().highlights, 0.);
        assert_eq!(r.display_stage().exposure, 0.);
        assert_eq!((r.temperature, r.tint), (0., 0.));
        assert!(!r.auto_enhance && !r.auto_color && !r.auto_brightness && !r.auto_contrast);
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
        assert!(recipe.highlights < -0.5);
        let scene =
            crate::develop::test_camera_render_float(&frame, recipe.scene2_settings(true).unwrap());
        let result = crate::edit::render::apply_recipe(scene, &recipe.display_stage());
        assert!(result.get_pixel(0, 0)[1] >= 235);
    }

    #[test]
    fn dim_saturated_scene_allows_selective_shadows_without_exposure() {
        let mut frame = ramp(0.025);
        for rgb in &mut frame.pixels {
            rgb[2] *= 0.25;
        }
        let recipe = suggest(&frame).unwrap().unwrap();
        assert_eq!(recipe.exposure, 0.);
        assert_eq!(recipe.fill_light, 0.);
        assert!(recipe.shadows > 0. && recipe.shadows <= 0.13);
    }

    #[test]
    fn raw_auto_exposure() {
        let dark = suggest(&ramp(0.06)).unwrap().unwrap();
        assert!(dark.exposure > 0.0 && dark.exposure <= 2.0);
        assert!(suggest(&ramp(0.85)).unwrap().unwrap().exposure <= 0.);
        assert!(suggest(&ramp(0.)).unwrap().is_none());
        assert!(suggest(&ramp(f32::NAN)).unwrap().is_none());
    }
}

// Meter a bounded grid through the same as-shot profile and anchor as Scene2.
// Raw channel values, including over-range values, survive until render_pixel.
pub(crate) fn suggest(frame: &CameraImage) -> anyhow::Result<Option<EditRecipe>> {
    let base = pixel::PixelParams::new(frame, &pixel::RawParams::default())?;
    let (w, h) = (frame.width as usize, frame.height as usize);
    if w == 0 || h == 0 {
        return Ok(None);
    }
    let mut samples = Vec::new();
    for y in (0..h).step_by(h.div_ceil(96)) {
        for x in (0..w).step_by(w.div_ceil(128)) {
            let rgb = frame.pixels[y * w + x];
            if rgb.iter().all(|v| v.is_finite()) {
                samples.push(rgb);
            }
        }
    }
    if samples.len() < 64 {
        return Ok(None);
    }
    let measure = |params: &pixel::PixelParams| {
        let mut values = Vec::with_capacity(samples.len());
        let mut saturation = 0.;
        for &rgb in &samples {
            let p = params.render_pixel(rgb);
            values.push(super::look::luminance(p));
            let high = p[0].max(p[1]).max(p[2]);
            saturation += (high - p[0].min(p[1]).min(p[2])) / high.max(0.05);
        }
        values.sort_unstable_by(f32::total_cmp);
        let n = values.len();
        (
            values[n / 20],
            values[n / 2],
            values[n * 19 / 20],
            saturation / n as f32,
        )
    };
    let (lo, mid, hi, chroma) = measure(&base);
    if hi - lo < 0.09 || mid < 0.035 || mid > 0.94 {
        return Ok(None);
    }
    // A partial correction preserves low and high key compositions. The
    // exposure slider is a delta in EV on top of the Scene2 anchor.
    // Saturated colours can have low luma even when a channel is near
    // clipping. Reduce positive exposure and shadow lift for those scenes.
    let confidence = ((0.42 - chroma) / 0.14).clamp(0., 1.);
    let exposure = (1.45 * (0.50 / mid).log2()).clamp(-0.75, 0.85 * confidence);
    let mut recipe = EditRecipe {
        exposure,
        ..Default::default()
    };
    let exposed =
        pixel::PixelParams::new(frame, &recipe.scene2_settings(true).unwrap().raw_params())?;
    let (dark, _, bright, _) = measure(&exposed);
    // Keep the white endpoint monotonic and avoid lifting already open blacks.
    let pressure = ((bright - 0.80) / 0.19).clamp(0., 1.);
    recipe.highlights = -0.85 * pressure;
    // Highlights handles sensor recovery. Whites subtracts an equal RGB
    // offset even from pure white. Keep broad whites (shirts, bright sky)
    // luminous when they were already present before exposure correction.
    let white_area = ((hi - 0.90) / 0.08).clamp(0., 1.);
    recipe.whites = -0.66 * pressure;
    // Fill reaches the midtones, Shadows fades earlier. Counterweight
    // their overlap so a backlit subject can gain light without turning
    // deep shadows grey. Keep broad fill off in strongly coloured scenes.
    recipe.fill_light = pressure * confidence * ((0.60 - mid) * 1.35).clamp(0., 0.27);
    // Colourful clothing can veto exposure across a dim group portrait.
    // Allow a smaller, masked lift when the median and toe are both dark.
    // The rendered colour check below still applies to this lift.
    let dim = ((0.34 - mid) / 0.14).clamp(0., 1.);
    let shadow_confidence = confidence.max(0.65 * dim);
    recipe.shadows =
        ((0.145 - dark) * 1.6).clamp(0., 0.20) * shadow_confidence - 0.95 * recipe.fill_light;
    recipe.blacks = ((0.065 - dark) * 0.85).clamp(-0.08, 0.09);
    recipe.contrast = -0.15 * pressure;
    let recovered =
        pixel::PixelParams::new(frame, &recipe.scene2_settings(true).unwrap().raw_params())?;
    let (_, _, _, sat) = measure(&recovered);
    // Preserve as-shot WB. Event lighting and skin are not neutral references.
    recipe.vibrance = ((0.40 - sat) * 2.4).clamp(0., 0.48);
    protect_colour(frame, &samples, &mut recipe, 0.48 * white_area * pressure)?;
    // Use exactly the same precision in the live editor and after reopening.
    let encoded = recipe.encode();
    Ok((!encoded.is_empty()).then(|| EditRecipe::decode(&encoded)))
}

/// Luminance alone misses saturated clothing. Check the actual slider
/// combination on the grid, ignoring neutral whites. Only trade brightness
/// for colour detail if a gentler correction measurably reduces clipping.
fn protect_colour(
    frame: &CameraImage,
    samples: &[[f32; 3]],
    recipe: &mut EditRecipe,
    white_restore: f32,
) -> anyhow::Result<()> {
    let clipped = |r: &EditRecipe| -> anyhow::Result<f32> {
        let params =
            pixel::PixelParams::new(frame, &r.scene2_settings(true).unwrap().raw_params())?;
        let strip = image::Rgba32FImage::from_fn(samples.len() as u32, 1, |x, _| {
            let [r, g, b] = params.render_pixel(samples[x as usize]);
            image::Rgba([r, g, b, 1.])
        });
        let rendered = crate::edit::render::apply_recipe(strip, &r.display_stage());
        let count = rendered
            .pixels()
            .filter(|p| {
                let [r, g, b, _] = p.0;
                r.max(g).max(b) >= 254 && r.min(g).min(b) < 204
            })
            .count();
        Ok(count as f32 / samples.len() as f32)
    };
    let mut risk = clipped(recipe)?;
    // Bright coloured skies can share the same high percentile as white
    // clothing. Allow 0.1 percentage point of sampling variation in
    // colour clipping so isolated pixels cannot veto a broad white area.
    if white_restore > 0. {
        let mut trial = recipe.clone();
        trial.whites += white_restore;
        let restored = clipped(&trial)?;
        if restored <= risk + 0.001 {
            *recipe = trial;
            risk = restored;
        }
    }
    if risk < 0.08 {
        return Ok(());
    }
    let original = recipe.clone();
    for strength in [0.5, 0.] {
        let mut trial = original.clone();
        trial.exposure = original.exposure.min(original.exposure * strength);
        trial.fill_light *= strength;
        trial.shadows *= strength;
        trial.vibrance *= strength;
        let reduced = clipped(&trial)?;
        if reduced + 0.01 < risk {
            *recipe = trial;
            risk = reduced;
            if risk < 0.08 {
                break;
            }
        }
    }
    Ok(())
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
            DevelopIntent::Background,
            &|| false,
        )?;
        let mut recipe = suggest(&camera)?.unwrap_or_default();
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
        recipe.vibrance = 0.;
        capture("tone", &recipe)?;
        capture(
            "ev",
            &EditRecipe {
                exposure: recipe.exposure,
                ..Default::default()
            },
        )?;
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
            let frame = match camera_frame(path, DevelopIntent::Background, &cancelled) {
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

#[test]
#[ignore = "requires PIC_TEST_EDIT_REFERENCE pointing to a supported local RAW"]
fn raw_auto_native_export_matches_editor() -> anyhow::Result<()> {
    use crate::edit::render;
    let path = std::env::var("PIC_TEST_EDIT_REFERENCE")?;
    let _guard = crate::full_resolution::FullResolutionUse::acquire();
    let frame = super::camera_image(std::path::Path::new(&path), &|| false)?;
    let recipe = suggest(&frame)?.expect("fixture must have sufficient contrast");
    drop(frame);
    let base = render::decode_edit_base(&path, 0, &recipe, u32::MAX, u32::MAX)?;
    assert!(base.raw_stage_applied);
    let display = base.display_recipe(&recipe);
    let editor = render::apply_recipe(base.image, &display);
    let (export, source) = render::render_for_export_sourced(&path, 0, &recipe.encode(), 0, 0, 0)?;
    assert!(!source.is_camera_jpeg_fallback());
    assert!(editor == export, "native editor and export pixels differ");
    Ok(())
}
