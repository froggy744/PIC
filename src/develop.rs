//! RAW development engine (candidate 45, issue #282;
//! `docs/architecture/raw-development-45.md`).
//!
//! Legacy1 preserves the historical Nikon renderer and its integer output.
//! Scene2 develops cached camera RGB into sRGB-encoded float pixels.

mod area_tone;
mod cache;
mod denoise;
mod frame;
mod highlights;
mod legacy;
mod look;
mod pixel;
mod profile;
pub(crate) mod raw_auto;
mod sensor;

pub(crate) use denoise::for_this_processor;

pub use area_tone::AreaTone;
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

/// Develop decoded sensor data using Legacy1’s historical 16→8-bit conversion.
pub fn develop_rgba8(
    raw: &rawler::RawImage,
    size: DevelopSize,
) -> anyhow::Result<image::RgbaImage> {
    let frame = match size {
        DevelopSize::Full => legacy::develop(raw)?,
        DevelopSize::Half => legacy::develop_half(raw)?,
    };
    legacy::legacy_rgba8(frame)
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
    /// RAW noise reduction, 0..=1. It cleans the developed frame itself, so
    /// it chooses the frame ([`CameraImage::noise`]), not a pixel stage.
    pub noise: f32,
    /// Area tone chosen for this photo; `None` renders without that stage.
    pub area: Option<AreaTone>,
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
            area: self.area,
        }
    }
}

/// Who a RAW develop is for (candidate 78). It decides only what the
/// full-resolution caches keep, never the pixels.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DevelopIntent {
    /// The photo on screen (a viewer pane or the editor): its frame is
    /// kept by the bounded cache while one is open (`crate::full_resolution`).
    Foreground,
    /// Export, print, quick save and thumbnails: shares a kept or in-flight
    /// frame but never keeps its own, nor reorders the kept ones, so it
    /// cannot push out the photo on screen.
    Background,
}

/// The developed sensor frame of a RAW file (Scene2 sensor stages) for the
/// photo on screen, from the cache when the file, decoder, stages and size
/// are unchanged. Slider changes reuse it: they never demosaic again.
#[cfg(test)]
pub(crate) fn camera_image(
    path: &std::path::Path,
    cancelled: &dyn Fn() -> bool,
) -> anyhow::Result<std::sync::Arc<sensor::CameraImage>> {
    camera_frame(path, 0.0, DevelopIntent::Foreground, cancelled)
}

/// [`camera_image`] with the noise reduction of `settings`.
pub(crate) fn camera_image_for(
    path: &std::path::Path,
    settings: &Scene2Settings,
    cancelled: &dyn Fn() -> bool,
) -> anyhow::Result<std::sync::Arc<sensor::CameraImage>> {
    camera_frame(path, settings.noise, DevelopIntent::Foreground, cancelled)
}

/// The frame with `noise` reduction for `intent`; with none, colour noise
/// still goes ([`CameraImage::clean_colour`]). The slider's frames are made
/// from the uncleaned one, kept beside them, so moving it does not demosaic
/// again.
fn camera_frame(
    path: &std::path::Path,
    noise: f32,
    intent: DevelopIntent,
    cancelled: &dyn Fn() -> bool,
) -> anyhow::Result<std::sync::Arc<sensor::CameraImage>> {
    let key = cache::DevelopKey::for_file(path, DevelopSize::Full, None)?;
    let develop = || {
        if noise <= 0.0 {
            // Cleaned in place: viewing a photo never holds two frames.
            return sensor_frame(path, cancelled)?.clean_colour(cancelled);
        }
        let uncleaned = || sensor_frame(path, cancelled);
        cache::get_or_develop(key.uncleaned(), intent, uncleaned, cancelled)?
            .cleaned(noise, cancelled)
    };
    cache::get_or_develop(key.with_noise(noise.max(0.0)), intent, develop, cancelled)
}

/// Read and demosaic a RAW file; no noise reduction.
fn sensor_frame(
    path: &std::path::Path,
    cancelled: &dyn Fn() -> bool,
) -> anyhow::Result<sensor::CameraImage> {
    let source = raw_source(path)?;
    let (raw, iso) =
        crate::thumbnail::rawler_decode(&path.to_string_lossy(), "scene2_sensor", || {
            let decoder = rawler::get_decoder(&source)?;
            let params = rawler::decoders::RawDecodeParams::default();
            let raw = decoder.raw_image(&source, &params, false)?;
            // Missing or damaged metadata must not lose the photo.
            let iso = decoder.raw_metadata(&source, &params).ok().and_then(|m| {
                let short = m.exif.iso_speed_ratings.map(u32::from);
                // 65535 means "see the 32-bit value".
                short.filter(|v| *v < 65535).or(m.exif.iso_speed).or(short)
            });
            Ok((raw, iso))
        })?;
    let mut camera = sensor::develop_camera(raw, cancelled)?;
    if let Some(iso) = iso.filter(|iso| *iso > 0) {
        camera.iso = iso as f32;
    }
    Ok(camera)
}

#[cfg(test)]
pub(crate) use pixel::tests::image as test_camera;

#[cfg(test)]
pub(crate) fn test_camera_render_float(
    frame: &CameraImage,
    settings: Scene2Settings,
) -> image::Rgba32FImage {
    let params = pixel::PixelParams::new(frame, &settings.raw_params()).unwrap();
    pixel::render_float(frame, &params, &|| false).unwrap()
}

pub(crate) use look::raw_fragment_shader;
pub(crate) use sensor::CameraImage;

/// What the GPU's RAW pass needs besides the camera pixels.
#[derive(Clone, Copy, Debug)]
pub(crate) struct RawUniforms {
    pub(crate) matrix: [[f32; 3]; 3],
    pub(crate) recovery: f32,
    pub(crate) area: Option<AreaUniforms>,
}

/// The shader's `area_*` uniforms; the map is [`CameraImage::area_map`].
#[derive(Clone, Copy, Debug)]
pub(crate) struct AreaUniforms {
    pub(crate) user_ev: f32,
    pub(crate) gains: [f32; 3],
    pub(crate) finish: [f32; 3],
}

impl CameraImage {
    /// The developed pixels at `places` of this frame (not turned upright).
    pub(crate) fn developed_at(
        &self,
        settings: &Scene2Settings,
        places: &[(u32, u32)],
    ) -> anyhow::Result<Vec<[f32; 4]>> {
        let params = pixel::PixelParams::new(self, &settings.raw_params())?;
        pixel::render_places(self, &params, places)
    }

    pub(crate) fn uniforms(&self, settings: Scene2Settings) -> anyhow::Result<RawUniforms> {
        let params = pixel::PixelParams::new(self, &settings.raw_params())?;
        Ok(RawUniforms {
            matrix: params.matrix,
            recovery: params.look.recovery,
            area: params
                .area
                .filter(|(tone, _)| tone.strength > 0.0)
                .map(|(tone, user_ev)| AreaUniforms {
                    user_ev,
                    gains: tone.gains(),
                    finish: tone.finish(),
                }),
        })
    }
}

/// Files whose developed frames the cache keeps, oldest first (tests).
#[cfg(test)]
pub(crate) fn kept_develop_paths() -> Vec<std::path::PathBuf> {
    cache::kept_paths()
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
    Ok(
        rawler::rawsource::RawSource::new_from_shared_vec(std::sync::Arc::new(bytes))
            .with_path(path),
    )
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
    let header = crate::thumbnail::rawler_decode(&path.to_string_lossy(), "scene2_header", || {
        let decoder = rawler::get_decoder(&source)?;
        Ok(decoder.raw_image(&source, &rawler::decoders::RawDecodeParams::default(), true)?)
    })?;
    Ok(sensor::half_size_long_edge(&header))
}

/// Develop a RAW into sRGB-encoded float pixels, before EXIF orientation.
/// A sensor layout Scene2 cannot develop fails with [`UnsupportedLayout`].
pub fn scene2_float(
    path: &std::path::Path,
    size: DevelopSize,
    settings: &Scene2Settings,
    intent: DevelopIntent,
    cancelled: &(dyn Fn() -> bool + Sync),
) -> anyhow::Result<image::Rgba32FImage> {
    // Half renders from the full-size frame (gate A8), which the editor
    // and 1:1 viewer share through the develop cache.
    let camera = camera_frame(path, settings.noise, intent, cancelled)?;
    let pixel_params = pixel::PixelParams::new(&camera, &settings.raw_params())?;
    match size {
        DevelopSize::Full => pixel::render_float(&camera, &pixel_params, cancelled),
        DevelopSize::Half => pixel::render_float_half(&camera, &pixel_params, cancelled),
    }
}

/// A drag draft: one pixel per `step`×`step` block of a full-size develop
/// of `width`×`height` (not EXIF-oriented).
pub struct Scene2Draft {
    pub image: image::Rgba32FImage,
    pub width: u32,
    pub height: u32,
}

/// A drag draft (owner decision, 45.5): the pixel stages with `settings`
/// on a `step`×`step` grid of the photo's full-size frame. Only a frame
/// that is already developed is used: `None` when there is none, so a drag
/// never demosaics. Nor does it clean noise: a frame with another noise
/// reduction stands in until the drag ends.
pub fn scene2_draft_float(
    path: &std::path::Path,
    settings: &Scene2Settings,
    step: u32,
    cancelled: &(dyn Fn() -> bool + Sync),
) -> anyhow::Result<Option<Scene2Draft>> {
    let key = cache::DevelopKey::for_file(path, DevelopSize::Full, None)?;
    let Some(camera) = cache::cached_near(&key.with_noise(settings.noise)) else {
        return Ok(None);
    };
    let pixel_params = pixel::PixelParams::new(&camera, &settings.raw_params())?;
    let image = pixel::render_float_draft(&camera, &pixel_params, step, cancelled)?;
    Ok(Some(Scene2Draft {
        image,
        width: camera.width,
        height: camera.height,
    }))
}

/// Version of the pixel stages (`pixel`, `look`). Bump on any change to
/// their output, so stored Scene2 thumbnails are developed again.
const PIXEL_STAGES_VERSION: u32 = 1;

/// Everything a stored Scene2 thumbnail depends on besides the file and the
/// RAW settings (candidate 46): decoder, sensor stages and pixel stages.
pub fn scene2_thumbnail_version() -> String {
    format!("{}/{PIXEL_STAGES_VERSION}", cache::version())
}

/// A Scene2 thumbnail (candidate 46): the drag draft's pixel stages, run on
/// block means of the full-size frame, with blocks small enough for at
/// least eight times `long_edge` (not EXIF-oriented). The same frame and stages as
/// the editor, so only the scale differs. `cached_only`: use a frame the
/// editor or viewer already developed, never develop (`None` without one).
pub fn scene2_thumbnail_float(
    path: &std::path::Path,
    settings: &Scene2Settings,
    long_edge: u32,
    cached_only: bool,
    cancelled: &(dyn Fn() -> bool + Sync),
) -> anyhow::Result<Option<image::Rgba32FImage>> {
    let camera = if cached_only {
        let key = cache::DevelopKey::for_file(path, DevelopSize::Full, None)?;
        match cache::cached(&key.with_noise(settings.noise)) {
            Some(camera) => camera,
            None => return Ok(None),
        }
    } else {
        // The background thumbnail worker: never keeps its frame. Noise does
        // not show at the normal size, and removing it takes as long as the
        // rest of the develop, or twice as long with the slider.
        crate::background_compute::run(|| {
            if long_edge > crate::thumbnail::NORMAL_THUMBNAIL_SIZE {
                return camera_frame(path, settings.noise, DevelopIntent::Background, cancelled);
            }
            let key = cache::DevelopKey::for_file(path, DevelopSize::Full, None)?;
            if let Some(cleaned) = cache::cached(&key.with_noise(settings.noise.max(0.0))) {
                return Ok(cleaned);
            }
            let develop = || sensor_frame(path, cancelled);
            cache::get_or_develop(
                key.uncleaned(),
                DevelopIntent::Background,
                develop,
                cancelled,
            )
        })?
    };
    small_float(&camera, settings, long_edge, cancelled).map(Some)
}

/// [`scene2_thumbnail_float`] for reading colours, while editing and for the
/// viewer right after: only from a frame already developed, whatever its noise reduction, which hardly
/// changes a picture this small. Never store it.
pub fn scene2_proxy_float(
    path: &std::path::Path,
    settings: &Scene2Settings,
    long_edge: u32,
) -> anyhow::Result<Option<image::Rgba32FImage>> {
    let key = cache::DevelopKey::for_file(path, DevelopSize::Full, None)?;
    cache::cached_near(&key.with_noise(settings.noise))
        .map(|camera| small_float(&camera, settings, long_edge, &|| false))
        .transpose()
}

fn small_float(
    camera: &CameraImage,
    settings: &Scene2Settings,
    long_edge: u32,
    cancelled: &(dyn Fn() -> bool + Sync),
) -> anyhow::Result<image::Rgba32FImage> {
    let step = (camera.width.max(camera.height) / (8 * long_edge.max(1))).max(1);
    let pixel_params = pixel::PixelParams::new(camera, &settings.raw_params())?;
    crate::background_compute::run(|| {
        pixel::render_float_draft(camera, &pixel_params, step, cancelled)
    })
}

// Existing fixture gates compare the final 8-bit display output.
#[cfg(test)]
pub(crate) fn scene2_rgba8(
    path: &std::path::Path,
    size: DevelopSize,
    settings: &Scene2Settings,
    cancelled: &(dyn Fn() -> bool + Sync),
) -> anyhow::Result<image::RgbaImage> {
    let image = scene2_float(path, size, settings, DevelopIntent::Foreground, cancelled)?;
    Ok(image::DynamicImage::ImageRgba32F(image).into_rgba8())
}

#[cfg(test)]
mod tests {
    #[test]
    #[ignore = "requires PIC_TEST_ISSUE_290 pointing to the affected DNG"]
    fn issue_290_dng_develops_without_decoder_panic() {
        let path = std::env::var("PIC_TEST_ISSUE_290").unwrap();
        super::camera_image(std::path::Path::new(&path), &|| false).unwrap();
    }
    use super::*;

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
            let draft =
                scene2_draft_float(&path, &Scene2Settings::default(), 4, &|| false).unwrap();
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
        let half = scene2_float(
            &path,
            DevelopSize::Half,
            &Scene2Settings::default(),
            DevelopIntent::Foreground,
            &|| false,
        )
        .unwrap();
        assert_eq!(
            half.width(),
            first.width / 2,
            "Half renders from the full frame"
        );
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
        assert!(scene2_draft_float(&path, &settings, 4, &|| false)
            .unwrap()
            .is_none());
        let full = scene2_float(
            &path,
            DevelopSize::Full,
            &settings,
            DevelopIntent::Foreground,
            &|| false,
        )
        .unwrap();
        let draft = scene2_draft_float(&path, &settings, 4, &|| false)
            .unwrap()
            .unwrap();
        std::fs::remove_file(&path).ok();
        assert_eq!((draft.width, draft.height), full.dimensions());
        assert_eq!(draft.image.width(), full.width().div_ceil(4));
        let draft = draft.image;
        let mean = |image: &image::Rgba32FImage| {
            image.pixels().map(|p| f64::from(p[1])).sum::<f64>()
                / f64::from(image.width() * image.height())
        };
        let (full_mean, draft_mean) = (mean(&full), mean(&draft));
        // Block means of linear light go through a nonlinear look, so the
        // draft is a little brighter on average (measured 1.1 levels).
        assert!(
            (full_mean - draft_mean).abs() < 2.0 / 255.0,
            "{full_mean} vs {draft_mean}"
        );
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
        let f = |t: f32| {
            if t > 0.008_856 {
                t.cbrt()
            } else {
                7.787 * t + 16.0 / 116.0
            }
        };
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
            let out = scene2_rgba8(
                &path,
                DevelopSize::Full,
                &Scene2Settings::default(),
                &|| false,
            )
            .unwrap();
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
            let mean_l = out
                .pixels()
                .map(|p| lab([p[0], p[1], p[2]])[0])
                .sum::<f32>()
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
                image::DynamicImage::ImageRgba8(out)
                    .to_rgb8()
                    .save(file)
                    .unwrap();
            }
        }
    }
}
