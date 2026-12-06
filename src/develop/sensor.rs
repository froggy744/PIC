//! Sensor stages of the RAW development engine (candidate 45, #282):
//! normalise black/white → reconstruct clipped photosites → demosaic →
//! crop. CPU only; the result ([`CameraImage`]) is cached, and every slider
//! works after it, so no slider change ever demosaics again.
//!
//! Supported layouts are checked, not assumed: RGB Bayer (PPG, or a 2×2
//! superpixel at half size) and Fujifilm X-Trans (rawler's X-Trans
//! demosaic; half size averages 2×2 after it). Any other layout is an
//! error, never a panic inside rawler.

use anyhow::{bail, Context, Result};
use rawler::imgop::develop::{Intermediate, ProcessingStep, RawDevelop};
use rawler::imgop::sensor::SensorType;
use rawler::rawimage::{RawImageData, RawPhotometricInterpretation};
use rayon::prelude::*;

use super::highlights;
use super::profile::{neutral_from_wb, CameraProfile};
use super::DevelopSize;

/// Developed sensor data: demosaiced camera RGB (not white-balanced),
/// normalised so the sensor's white is 1.0, clipped photosites rebuilt
/// (values may exceed 1.0). Everything a pixel stage needs comes with it.
pub(super) struct CameraImage {
    pub(super) width: u32,
    pub(super) height: u32,
    pub(super) pixels: Vec<[f32; 3]>,
    /// The camera neutral the photo was taken with (green = 1); the
    /// camera's D65 white when the file records none.
    pub(super) as_shot_neutral: [f32; 3],
    pub(super) profile: CameraProfile,
    /// Photosites rebuilt by highlight reconstruction.
    #[cfg_attr(not(test), allow(dead_code))]
    pub(super) reconstructed: usize,
    /// Mean camera RGB of a fixed grid of blocks, [`SUMMARY_COLUMNS`] wide,
    /// rows in proportion: the same picture at any develop size, so the
    /// automatic exposure does not depend on the size developed.
    pub(super) summary: Vec<[f32; 3]>,
}

pub(super) const SUMMARY_COLUMNS: usize = 96;

/// Block means over a [`SUMMARY_COLUMNS`]-wide grid.
fn summarise(pixels: &[[f32; 3]], width: usize, height: usize) -> Vec<[f32; 3]> {
    if width == 0 || height == 0 {
        return Vec::new();
    }
    let columns = SUMMARY_COLUMNS.min(width);
    let rows = ((columns * height) as f64 / width as f64)
        .round()
        .clamp(1.0, height as f64) as usize;
    (0..rows * columns)
        .into_par_iter()
        .map(|cell| {
            let (row, column) = (cell / columns, cell % columns);
            let (y0, y1) = (row * height / rows, (row + 1) * height / rows);
            let (x0, x1) = (column * width / columns, (column + 1) * width / columns);
            let mut sum = [0.0f64; 3];
            for y in y0..y1 {
                for pixel in &pixels[y * width + x0..y * width + x1] {
                    for k in 0..3 {
                        sum[k] += f64::from(pixel[k]);
                    }
                }
            }
            let count = ((y1 - y0) * (x1 - x0)).max(1) as f64;
            sum.map(|v| (v / count) as f32)
        })
        .collect()
}

impl CameraImage {
    pub(super) fn bytes(&self) -> usize {
        (self.pixels.len() + self.summary.len()) * std::mem::size_of::<[f32; 3]>()
    }
}

fn check(cancelled: &dyn Fn() -> bool, stage: &str) -> Result<()> {
    if cancelled() {
        // The RAW source module classifies "cancelled at …" as Cancelled,
        // which never falls back to the camera JPEG.
        bail!("cancelled at develop_{stage}");
    }
    Ok(())
}

fn trace() -> bool {
    std::env::var_os("PICASA_TRACE").is_some()
}

/// A sensor Scene2 cannot develop (not an RGB Bayer or X-Trans colour
/// filter array): the caller shows the photo the way Legacy1 does.
#[derive(Debug)]
pub struct UnsupportedLayout(String);

impl std::fmt::Display for UnsupportedLayout {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "unsupported sensor layout: {}", self.0)
    }
}

impl std::error::Error for UnsupportedLayout {}

/// Long edge of a half-size develop: half the cropped picture, whatever
/// the layout (superpixel for Bayer, 2×2 averaging otherwise).
pub(super) fn half_size_long_edge(raw: &rawler::RawImage) -> usize {
    let area = raw
        .crop_area
        .or(raw.active_area)
        .map(|rect| (rect.d.w, rect.d.h))
        .unwrap_or((raw.width, raw.height));
    area.0.max(area.1) / 2
}

/// Run the sensor stages on decoded RAW data.
pub(super) fn develop_camera(
    raw: rawler::RawImage,
    size: DevelopSize,
    cancelled: &dyn Fn() -> bool,
) -> Result<CameraImage> {
    let started = std::time::Instant::now();
    check(cancelled, "start")?;
    let RawPhotometricInterpretation::Cfa(config) = &raw.photometric else {
        return Err(UnsupportedLayout("not a colour filter array".into()).into());
    };
    let layout = config.sensor;
    if raw.cpp != 1
        || !config.cfa.is_rgb()
        || !matches!(layout, SensorType::Bayer | SensorType::Xtrans)
    {
        return Err(UnsupportedLayout(format!(
            "{layout:?} with {} colours",
            config.cfa.unique_colors()
        ))
        .into());
    }
    let profile = CameraProfile::from_raw(&raw);
    // Reconstruction compares colours under the file's own (as-shot) white
    // balance: fixed per file, so the user's white balance never reruns
    // this stage, and a blown area comes out neutral as shot. Without one,
    // the camera's D65 white.
    let recorded_neutral = neutral_from_wb(raw.wb_coeffs);
    let as_shot_neutral = recorded_neutral
        .or_else(|| profile.reference_neutral())
        .unwrap_or([1.0; 3]);
    let balance = as_shot_neutral.map(|n| 1.0 / n);

    let config = config.clone();
    let mut scaled = raw;
    scaled.apply_scaling()?;
    check(cancelled, "normalise")?;
    let RawImageData::Float(cfa) = &mut scaled.data else {
        bail!("RAW normalisation did not return float photosites");
    };
    let cfa_pattern = config.cfa.clone();
    // Only the picture area: margins (optical black, unused columns) stay.
    let active = scaled.active_area.unwrap_or(rawler::imgop::Rect::new(
        rawler::imgop::Point::new(0, 0),
        rawler::imgop::Dim2::new(scaled.width, scaled.height),
    ));
    let area = highlights::Area {
        rows: active.p.y..(active.p.y + active.d.h).min(scaled.height),
        cols: active.p.x..(active.p.x + active.d.w).min(scaled.width),
    };
    let reconstructed = highlights::reconstruct(
        cfa,
        scaled.width,
        scaled.height,
        area,
        &|row, col| cfa_pattern.color_at(row, col),
        balance,
    );
    check(cancelled, "highlights")?;

    let demosaic = |raw: &rawler::RawImage| -> Result<rawler::pixarray::Color2D<f32, 3>> {
        let steps = [
            ProcessingStep::Demosaic,
            ProcessingStep::FujiRotate,
            ProcessingStep::CropActiveArea,
            ProcessingStep::CropDefault,
        ];
        match RawDevelop::new_with(&steps).develop_intermediate_with_owned_rgb_crop(raw)? {
            Intermediate::ThreeColor(rgb) => Ok(rgb),
            _ => bail!("demosaic did not return three colours"),
        }
    };
    let camera = match (size, layout) {
        (DevelopSize::Full, _) => demosaic(&scaled)?,
        (DevelopSize::Half, SensorType::Bayer) => superpixel(&scaled, &config)?,
        (DevelopSize::Half, _) => {
            let full = demosaic(&scaled)?;
            check(cancelled, "demosaic")?;
            halve(&full)
        }
    };
    drop(scaled);
    check(cancelled, "demosaic")?;
    let width = u32::try_from(camera.width).context("RAW image width exceeds u32")?;
    let height = u32::try_from(camera.height).context("RAW image height exceeds u32")?;
    if trace() {
        eprintln!(
            "PIC_DECODE stage=develop_sensor layout={layout:?} size={size:?} output={width}x{height} reconstructed={reconstructed} elapsed_ms={:.3}",
            started.elapsed().as_secs_f64() * 1000.0
        );
    }
    let summary = summarise(&camera.data, camera.width, camera.height);
    Ok(CameraImage {
        width,
        height,
        summary,
        pixels: camera.data,
        as_shot_neutral,
        profile,
        reconstructed,
    })
}

/// Half size for Bayer: each 2×2 block becomes one pixel (no interpolation),
/// over the active area, then the default crop at half scale.
fn superpixel(
    scaled: &rawler::RawImage,
    config: &rawler::rawimage::CFAConfig,
) -> Result<rawler::pixarray::Color2D<f32, 3>> {
    use rawler::imgop::sensor::{bayer::superpixel::Superpixel3Channel, Demosaic};
    let RawImageData::Float(data) = &scaled.data else {
        bail!("superpixel develop needs float photosites");
    };
    let pixels = rawler::pixarray::PixF32::new_with(data.clone(), scaled.width, scaled.height);
    let roi = scaled.active_area.unwrap_or(pixels.rect());
    let mut camera = Superpixel3Channel::new().demosaic(&pixels, &config.cfa, &config.colors, roi);
    if let Some(mut crop) = scaled.crop_area.or(scaled.active_area) {
        if let Some(active_area) = &scaled.active_area {
            crop = crop.adapt(active_area);
        }
        crop.scale(0.5);
        if crop.d != camera.dim() {
            camera = camera.crop(crop);
        }
    }
    Ok(camera)
}

/// Average 2×2 blocks of a demosaiced image (half size for layouts without
/// a superpixel develop).
fn halve(full: &rawler::pixarray::Color2D<f32, 3>) -> rawler::pixarray::Color2D<f32, 3> {
    let (width, height) = (full.width / 2, full.height / 2);
    let data = (0..width * height)
        .map(|i| {
            let (x, y) = (2 * (i % width), 2 * (i / width));
            let at = |dx: usize, dy: usize| full.data[(y + dy) * full.width + x + dx];
            let (a, b, c, d) = (at(0, 0), at(1, 0), at(0, 1), at(1, 1));
            std::array::from_fn(|k| (a[k] + b[k] + c[k] + d[k]) * 0.25)
        })
        .collect();
    rawler::pixarray::Color2D::new_with(data, width, height)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn decode(path: &str) -> rawler::RawImage {
        let source = rawler::rawsource::RawSource::new(std::path::Path::new(path)).unwrap();
        rawler::get_decoder(&source)
            .unwrap()
            .raw_image(
                &source,
                &rawler::decoders::RawDecodeParams::default(),
                false,
            )
            .unwrap()
    }

    fn peak_rss_mb() -> u64 {
        std::fs::read_to_string("/proc/self/status")
            .ok()
            .and_then(|s| {
                s.lines()
                    .find(|l| l.starts_with("VmHWM"))
                    .map(str::to_owned)
            })
            .and_then(|l| l.split_whitespace().nth(1)?.parse::<u64>().ok())
            .map_or(0, |kb| kb / 1024)
    }

    /// Every fixture develops through the sensor stages, Bayer and X-Trans,
    /// full and half size, with finite camera RGB and its headroom kept.
    #[test]
    #[ignore = "requires PIC_RAW_FIXTURES (scripts/raw-fixtures/README.md)"]
    fn fixtures_develop_through_the_sensor_stages() {
        let fixtures = std::path::PathBuf::from(std::env::var("PIC_RAW_FIXTURES").unwrap());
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
            let raw = decode(&fixtures.join(name).to_string_lossy());
            for size in [DevelopSize::Full, DevelopSize::Half] {
                let started = std::time::Instant::now();
                let image = develop_camera(raw.clone(), size, &|| false)
                    .unwrap_or_else(|e| panic!("{name}: {e:#}"));
                let finite = image.pixels.iter().flatten().all(|v| v.is_finite());
                let peak = image.pixels.iter().flatten().fold(0.0f32, |a, v| a.max(*v));
                eprintln!(
                    "DEVELOP_SENSOR {name} {size:?} {}x{} {} ms reconstructed={} peak={peak:.3} rss_peak={} MB",
                    image.width,
                    image.height,
                    started.elapsed().as_millis(),
                    image.reconstructed,
                    peak_rss_mb()
                );
                assert!(finite, "{name}: finite camera RGB");
                assert!(
                    image.width > 1000 && image.height > 600,
                    "{name}: sensor size, not a preview"
                );
            }
        }
    }

    #[test]
    #[ignore = "requires PIC_RAW_FIXTURES (scripts/raw-fixtures/README.md)"]
    fn a_cancelled_develop_stops_and_says_cancelled() {
        let fixtures = std::path::PathBuf::from(std::env::var("PIC_RAW_FIXTURES").unwrap());
        let raw = decode(&fixtures.join("private/DSC_1255.NEF").to_string_lossy());
        for stop_after in 0..4 {
            let calls = std::cell::Cell::new(0);
            let cancelled = || {
                calls.set(calls.get() + 1);
                calls.get() > stop_after
            };
            let error = develop_camera(raw.clone(), DevelopSize::Full, &cancelled)
                .err()
                .expect("cancelled");
            let failure = crate::thumbnail::RawFailure::classify(&error);
            assert_eq!(
                failure,
                crate::thumbnail::RawFailure::Cancelled,
                "{error:#}"
            );
            assert!(!failure.falls_back_to_camera_jpeg(true));
        }
    }
}
