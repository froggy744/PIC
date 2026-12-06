//! RAW development engine (candidate 45, issue #282;
//! `docs/architecture/raw-development-45.md`).
//!
//! Turns decoded sensor data into display pixels. Callers use only this
//! file's interface. Today it runs Legacy1, the pre-45 Nikon renderer, byte
//! for byte. Scene2's camera profile (`profile`), sensor stages (`sensor`,
//! `highlights`) and developed-frame cache (`cache`) exist; its pixel stages
//! arrive in 45.4 and take over in 45.7. Engine stages stay in floating point; `adapter` is the
//! only place pixels become integers. The RAW source module
//! (`thumbnail/raw_source.rs`) decides whether the sensor is developed at all.

mod adapter;
mod frame;
mod legacy;
mod profile;
mod cache;
mod highlights;
mod look;
mod pixel;
mod sensor;

pub use sensor::UnsupportedLayout;

/// How a RAW photo's sensor data becomes pixels; stored in its recipe
/// (`rawproc`), so an edit always renders with the process it was made with.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum RawProcess {
    /// The pre-45 renderer (Nikon sensor develop; other brands' embedded
    /// preview). Every stored edit without a `rawproc` key.
    Legacy1,
    /// The scene-referred engine (candidate 45).
    Scene2,
}

impl RawProcess {
    /// Process for unedited photos and new edits: Scene2 since 45.7 (owner
    /// decision Q1, switch approved 2026-12-06). Stored edits keep theirs.
    pub const FOR_NEW_EDITS: RawProcess = RawProcess::Scene2;
    /// The newest process: what "Use current RAW processing" switches to.
    pub const CURRENT: RawProcess = RawProcess::Scene2;

    /// The recipe value (`None`: Legacy1 writes no key).
    pub fn key(self) -> Option<&'static str> {
        match self {
            RawProcess::Legacy1 => None,
            RawProcess::Scene2 => Some("2"),
        }
    }

    pub fn from_key(value: &str) -> Option<Self> {
        match value {
            "1" => Some(RawProcess::Legacy1),
            "2" => Some(RawProcess::Scene2),
            _ => None,
        }
    }
}

/// How much of the sensor to develop.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum DevelopSize {
    /// Every photosite (full demosaic).
    Full,
    /// Half the width and height: each 2×2 Bayer block becomes one pixel;
    /// other layouts average 2×2 after demosaic. (Legacy1: Bayer only.)
    Half,
}

/// Long edge of a [`DevelopSize::Half`] develop, or `None` when the sensor
/// has no half-size develop.
pub fn half_size_long_edge(raw: &rawler::RawImage) -> Option<usize> {
    legacy::half_size_long_edge(raw)
}

/// Develop decoded sensor data and quantise it once, for `apply_recipe`.
pub fn develop_rgba8(
    raw: &rawler::RawImage,
    size: DevelopSize,
) -> anyhow::Result<image::RgbaImage> {
    let frame = match size {
        DevelopSize::Full => legacy::develop(raw)?,
        DevelopSize::Half => legacy::develop_half(raw)?,
    };
    adapter::legacy_rgba8(frame)
}

/// The RAW-stage settings of a Scene2 develop, in the editor's slider
/// units (the recipe's `exposure`, `temp`, `tint` and negative
/// `highlights`): all relative to the photo as shot, 0 = as shot.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Scene2Settings {
    /// Scene-linear exposure in EV.
    pub exposure: f32,
    /// -1..=1, + = warmer.
    pub temperature: f32,
    /// -1..=1, + = magenta.
    pub tint: f32,
    /// Highlight recovery, 0..=1.
    pub recovery: f32,
}

impl Scene2Settings {
    fn raw_params(&self) -> pixel::RawParams {
        pixel::RawParams {
            exposure_ev: self.exposure,
            white_balance: pixel::WhiteBalance::RelativeToAsShot {
                temperature: self.temperature,
                tint: self.tint,
            },
            recovery: self.recovery,
        }
    }
}

/// The developed sensor frame of a RAW file (Scene2 sensor stages), from
/// the cache when the file, decoder, stages and size are unchanged. Slider
/// changes reuse it: they never demosaic again.
pub(crate) fn camera_image(
    path: &std::path::Path,
    cancelled: &dyn Fn() -> bool,
) -> anyhow::Result<std::sync::Arc<sensor::CameraImage>> {
    let key = cache::DevelopKey::for_file(path, DevelopSize::Full, None)?;
    cache::get_or_develop(key, || {
        let source = raw_source(path)?;
        let decoder = rawler::get_decoder(&source)?;
        let raw = decoder.raw_image(&source, &rawler::decoders::RawDecodeParams::default(), false)?;
        sensor::develop_camera(raw, cancelled)
    })
}

#[cfg(test)]
pub(crate) use pixel::tests::image as test_camera;

#[cfg(test)]
pub(crate) fn test_camera_render(frame: &CameraImage, settings: Scene2Settings) -> image::RgbaImage {
    let params = pixel::PixelParams::new(frame, &settings.raw_params()).unwrap();
    pixel::render_rgba8(frame, &params, &|| false).unwrap()
}

pub(crate) use sensor::CameraImage;
pub(crate) use look::raw_fragment_shader;

impl CameraImage {
    pub(crate) fn uniforms(&self, settings: Scene2Settings) -> anyhow::Result<([[f32; 3]; 3], f32)> {
        let params = pixel::PixelParams::new(self, &settings.raw_params())?;
        Ok((params.matrix, params.look.recovery))
    }
}

/// Take every developed frame out of the cache (the last viewer pane or
/// editor closed; see `crate::full_resolution`).
pub fn release_cached_frames() -> crate::full_resolution::Released {
    cache::release_all()
}

/// A RAW file for rawler: a local path is mapped; a remote reference
/// (`smb://`, `nfs://`, other GIO URIs) is read whole through `source`.
fn raw_source(path: &std::path::Path) -> anyhow::Result<rawler::rawsource::RawSource> {
    let reference = path.to_string_lossy();
    if !reference.contains("://") {
        return Ok(rawler::rawsource::RawSource::new(path)?);
    }
    let bytes = crate::source::read(&reference)?;
    Ok(rawler::rawsource::RawSource::new_from_shared_vec(std::sync::Arc::new(bytes)).with_path(path))
}

/// Long edge of a Scene2 [`DevelopSize::Half`] develop (any sensor layout:
/// half the cropped picture), from a local file's headers only. A remote
/// file is an error: its headers would cost a whole read.
pub fn scene2_half_size_long_edge(path: &std::path::Path) -> anyhow::Result<usize> {
    anyhow::ensure!(
        !path.to_string_lossy().contains("://"),
        "remote RAW: no header-only read"
    );
    let source = rawler::rawsource::RawSource::new(path)?;
    let decoder = rawler::get_decoder(&source)?;
    let header = decoder.raw_image(&source, &rawler::decoders::RawDecodeParams::default(), true)?;
    Ok(sensor::half_size_long_edge(&header))
}

/// A Scene2 develop of a RAW file to RGBA8 (not yet EXIF-oriented): cached
/// sensor stages, then the pixel stages with `settings`, then the adapter.
/// A sensor layout Scene2 cannot develop fails with [`UnsupportedLayout`].
pub fn scene2_rgba8(
    path: &std::path::Path,
    size: DevelopSize,
    settings: &Scene2Settings,
    cancelled: &(dyn Fn() -> bool + Sync),
) -> anyhow::Result<image::RgbaImage> {
    // Half renders from the full-size frame (gate A8), which the editor
    // and 1:1 viewer share through the develop cache.
    let camera = camera_image(path, cancelled)?;
    let pixel_params = pixel::PixelParams::new(&camera, &settings.raw_params())?;
    match size {
        DevelopSize::Full => pixel::render_rgba8(&camera, &pixel_params, cancelled),
        DevelopSize::Half => pixel::render_rgba8_half(&camera, &pixel_params, cancelled),
    }
}

/// A drag draft: one pixel per `step`×`step` block of a full-size develop
/// of `width`×`height` (not EXIF-oriented).
pub struct Scene2Draft {
    pub image: image::RgbaImage,
    pub width: u32,
    pub height: u32,
}

/// A drag draft (owner decision, 45.5): the pixel stages with `settings`
/// on a `step`×`step` grid of the photo's full-size frame. Only a frame
/// that is already developed is used: `None` when there is none, so a drag
/// never demosaics.
pub fn scene2_draft_rgba8(
    path: &std::path::Path,
    settings: &Scene2Settings,
    step: u32,
    cancelled: &(dyn Fn() -> bool + Sync),
) -> anyhow::Result<Option<Scene2Draft>> {
    let key = cache::DevelopKey::for_file(path, DevelopSize::Full, None)?;
    let Some(camera) = cache::cached(&key) else {
        return Ok(None);
    };
    let pixel_params = pixel::PixelParams::new(&camera, &settings.raw_params())?;
    let image = pixel::render_rgba8_draft(&camera, &pixel_params, step, cancelled)?;
    Ok(Some(Scene2Draft {
        image,
        width: camera.width,
        height: camera.height,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Gate A4: inside the engine, only `adapter.rs` turns pixels into
    /// integers. Test code is exempt.
    #[test]
    fn only_the_adapter_quantises() {
        let sources = [
            ("develop.rs", include_str!("develop.rs")),
            ("develop/frame.rs", include_str!("develop/frame.rs")),
            ("develop/legacy.rs", include_str!("develop/legacy.rs")),
            ("develop/profile.rs", include_str!("develop/profile.rs")),
            ("develop/highlights.rs", include_str!("develop/highlights.rs")),
            ("develop/sensor.rs", include_str!("develop/sensor.rs")),
            ("develop/cache.rs", include_str!("develop/cache.rs")),
            ("develop/look.rs", include_str!("develop/look.rs")),
            ("develop/pixel.rs", include_str!("develop/pixel.rs")),
        ];
        let forbidden = [
            "as u8",
            "as u16",
            "Rgb16",
            "Rgba8",
            "to_rgba8",
            "into_rgba8",
            "u16>",
            "u8>",
        ];
        for (name, source) in sources {
            let production = source.split("#[cfg(test)]").next().unwrap();
            for token in forbidden {
                if name == "develop.rs" && token == "Rgba8" {
                    // The interface names the adapter's output type.
                    continue;
                }
                assert!(
                    !production.contains(token),
                    "{name} quantises (`{token}`) outside adapter.rs"
                );
            }
        }
    }

    /// The second request for the same photo is served from the cache, at
    /// either output size: no decode, no demosaic (what a slider change
    /// and a half-size export after the editor rely on).
    /// 45.8: every camera the owner shoots keeps its developed frame, up
    /// to 45 MP: a second render and a drag draft never demosaic again.
    #[test]
    #[ignore = "requires PIC_RAW_FIXTURES (scripts/raw-fixtures/README.md)"]
    fn a_36_and_45_megapixel_frame_is_kept_for_edits_and_drafts() {
        // The editor is open: developed frames are kept (`crate::full_resolution`).
        let _editor = crate::full_resolution::FullResolutionUse::acquire();
        let fixtures = std::path::PathBuf::from(std::env::var("PIC_RAW_FIXTURES").unwrap());
        for name in ["Nikon_D800.NEF", "Nikon_D850.NEF"] {
            let path = fixtures.join(name);
            let first = camera_image(&path, &|| false).unwrap();
            let second = camera_image(&path, &|| -> bool {
                panic!("{name}: a kept frame never runs the sensor stages")
            })
            .unwrap();
            assert!(std::sync::Arc::ptr_eq(&first, &second), "{name}");
            let draft = scene2_draft_rgba8(&path, &Scene2Settings::default(), 4, &|| false).unwrap();
            assert!(draft.is_some(), "{name}: a drag draft has its frame");
        }
    }

    #[test]
    #[ignore = "requires PIC_RAW_FIXTURES (scripts/raw-fixtures/README.md)"]
    fn a_developed_frame_is_reused_not_demosaiced_again() {
        // The editor is open: developed frames are kept (`crate::full_resolution`).
        let _editor = crate::full_resolution::FullResolutionUse::acquire();
        let fixtures = std::path::PathBuf::from(std::env::var("PIC_RAW_FIXTURES").unwrap());
        let path = fixtures.join("private/DSC_1255.NEF");
        let first = camera_image(&path, &|| false).unwrap();
        let second = camera_image(&path, &|| -> bool {
            panic!("a cached frame never runs the sensor stages")
        })
        .unwrap();
        assert!(std::sync::Arc::ptr_eq(&first, &second));
        let half = scene2_rgba8(&path, DevelopSize::Half, &Scene2Settings::default(), &|| false).unwrap();
        assert_eq!(half.width(), first.width / 2, "Half renders from the full frame");
    }

    /// A drag draft only ever uses a frame already developed at full size:
    /// before one exists it says so instead of demosaicing (gate A5).
    #[test]
    #[ignore = "requires PIC_RAW_FIXTURES (scripts/raw-fixtures/README.md)"]
    fn a_draft_uses_the_developed_frame_and_never_develops() {
        // The editor is open: developed frames are kept (`crate::full_resolution`).
        let _editor = crate::full_resolution::FullResolutionUse::acquire();
        let fixtures = std::path::PathBuf::from(std::env::var("PIC_RAW_FIXTURES").unwrap());
        // A private copy: no other test can have developed this path.
        let path = std::env::temp_dir().join(format!("pic-draft-{}.NEF", std::process::id()));
        std::fs::copy(fixtures.join("private/DSC_1284.NEF"), &path).unwrap();
        let settings = Scene2Settings {
            exposure: 0.7,
            ..Scene2Settings::default()
        };
        assert!(scene2_draft_rgba8(&path, &settings, 4, &|| false).unwrap().is_none());
        let full = scene2_rgba8(&path, DevelopSize::Full, &settings, &|| false).unwrap();
        let draft = scene2_draft_rgba8(&path, &settings, 4, &|| false).unwrap().unwrap();
        std::fs::remove_file(&path).ok();
        assert_eq!((draft.width, draft.height), full.dimensions());
        assert_eq!(draft.image.width(), full.width().div_ceil(4));
        let draft = draft.image;
        let mean = |image: &image::RgbaImage| {
            image.pixels().map(|p| f64::from(p[1])).sum::<f64>() / f64::from(image.width() * image.height())
        };
        let (full_mean, draft_mean) = (mean(&full), mean(&draft));
        // Block means of linear light go through a nonlinear look, so the
        // draft is a little brighter on average (measured 1.1 levels).
        assert!((full_mean - draft_mean).abs() < 2.0, "{full_mean} vs {draft_mean}");
    }

    /// CIE L*a*b* (D65) of an 8-bit sRGB pixel.
    fn lab(rgb: [u8; 3]) -> [f32; 3] {
        let linear = rgb.map(|v| {
            let v = f32::from(v) / 255.0;
            if v <= 0.04045 {
                v / 12.92
            } else {
                ((v + 0.055) / 1.055).powf(2.4)
            }
        });
        let m = [
            [0.412_456_4, 0.357_576_1, 0.180_437_5],
            [0.212_672_9, 0.715_152_2, 0.072_175_0],
            [0.019_333_9, 0.119_192_0, 0.950_304_1],
        ];
        let white = [0.950_47, 1.0, 1.088_83];
        let f = |t: f32| if t > 0.008_856 { t.cbrt() } else { 7.787 * t + 16.0 / 116.0 };
        let xyz: [f32; 3] = std::array::from_fn(|r| {
            (m[r][0] * linear[0] + m[r][1] * linear[1] + m[r][2] * linear[2]) / white[r]
        });
        let (fx, fy, fz) = (f(xyz[0]), f(xyz[1]), f(xyz[2]));
        [116.0 * fy - 16.0, 500.0 * (fx - fy), 200.0 * (fy - fz)]
    }

    /// Gate A6 on real photos, and every fixture through Scene2 (full size,
    /// as shot). `PIC_DEVELOP_SAVE=dir` writes the renders for a visual check.
    #[test]
    #[ignore = "requires PIC_RAW_FIXTURES (scripts/raw-fixtures/README.md)"]
    fn scene2_develops_every_fixture_and_blown_areas_stay_neutral() {
        let fixtures = std::path::PathBuf::from(std::env::var("PIC_RAW_FIXTURES").unwrap());
        let save = std::env::var_os("PIC_DEVELOP_SAVE").map(std::path::PathBuf::from);
        for name in [
            "private/DSC_1255.NEF",
            "private/DSC_1284.NEF",
            "Canon_EOS_6D.CR2",
            "Canon_EOS_RP.CR3",
            "Sony_ILCE-7M3.ARW",
            "Fujifilm_X-T3.RAF",
            "Ricoh_GR_III.DNG",
            "Panasonic_DC-G9.RW2",
        ] {
            let path = fixtures.join(name);
            let started = std::time::Instant::now();
            let camera = camera_image(&path, &|| false).unwrap();
            let developed = started.elapsed();
            let started = std::time::Instant::now();
            // Served from the cache: only the pixel stages run. Full size,
            // so each output pixel is its camera pixel.
            let out = scene2_rgba8(&path, DevelopSize::Full, &Scene2Settings::default(), &|| false).unwrap();
            let rendered = started.elapsed();
            // Fully clipped: every camera channel at the sensor's white.
            let mut chroma: Vec<f32> = camera
                .pixels
                .iter()
                .zip(out.pixels())
                .filter(|(c, _)| c.iter().all(|v| *v >= 0.98))
                .map(|(_, p)| {
                    let [_, a, b] = lab([p[0], p[1], p[2]]);
                    a.abs().max(b.abs())
                })
                .collect();
            chroma.sort_unstable_by(f32::total_cmp);
            let p95 = chroma.get(chroma.len() * 95 / 100).copied().unwrap_or(0.0);
            let mean_l = out.pixels().map(|p| lab([p[0], p[1], p[2]])[0]).sum::<f32>()
                / (out.width() * out.height()) as f32;
            eprintln!(
                "SCENE2 {name} {}x{} sensor {} ms pixels {} ms mean_L {mean_l:.1} clipped {} p95|a*,b*| {p95:.2} max {:.2}",
                out.width(),
                out.height(),
                developed.as_millis(),
                rendered.as_millis(),
                chroma.len(),
                chroma.last().copied().unwrap_or(0.0)
            );
            assert!(p95 < 3.0, "{name}: blown areas tinted (p95 {p95})");
            if let Some(dir) = &save {
                let file = dir.join(format!("{}.jpg", name.replace('/', "_")));
                image::DynamicImage::ImageRgba8(out).to_rgb8().save(file).unwrap();
            }
        }
    }
}
