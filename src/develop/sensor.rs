//! Sensor stages of the RAW development engine (candidate 45, #282):
//! normalise black/white → reconstruct clipped photosites → demosaic →
//! crop. CPU only; the result ([`CameraImage`]) is cached, and every slider
//! works after it, so no slider change ever demosaics again.
//!
//! Supported layouts are checked, not assumed: RGB Bayer (PPG) and Fujifilm
//! X-Trans (rawler's X-Trans demosaic), always at full size (gate A8). Any other layout is an
//! error, never a panic inside rawler.

use anyhow::{bail, Context, Result};
use rawler::imgop::develop::{Intermediate, ProcessingStep, RawDevelop};
use rawler::imgop::sensor::SensorType;
use rawler::rawimage::{RawImageData, RawPhotometricInterpretation};
use half::{f16, slice::HalfFloatSliceExt};
use rayon::prelude::*;

use super::area_tone::AreaMap;
use super::highlights;
use super::profile::{neutral_from_wb, CameraProfile};

/// Developed sensor data: demosaiced camera RGB (not white-balanced),
/// normalised so the sensor's white is 1.0, clipped photosites rebuilt
/// (values may exceed 1.0). Everything a pixel stage needs comes with it.
pub(crate) struct CameraImage {
    pub(crate) width: u32,
    pub(crate) height: u32,
    pub(crate) pixels: Vec<[f32; 3]>,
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
    /// ISO the photo was taken at; [`BASE_ISO`] when the file has none.
    pub(super) iso: f32,
    /// The RAW noise reduction in `pixels`; 0 = none beyond the automatic
    /// colour noise reduction ([`CameraImage::clean_colour`]).
    pub(crate) noise: f32,
    /// Built on first use ([`CameraImage::area_map`]).
    pub(super) area: std::sync::OnceLock<AreaMap>,
    /// `pixels` as the graphics card stores them, made ahead for its next
    /// upload ([`CameraImage::prepare_upload`]).
    pub(super) upload: std::sync::Mutex<Option<Vec<[f16; 4]>>>,
}

pub(super) const BASE_ISO: f32 = 100.0;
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
    /// The photo's area brightness, built once per frame. Built outside the
    /// lock: a Rayon worker waiting for it could deadlock the build, so two
    /// first users may both build the same map.
    pub(crate) fn area_map(&self) -> Result<&AreaMap> {
        if self.area.get().is_none() {
            let _ = self.area.set(AreaMap::build(self)?);
        }
        self.area.get().context("area map")
    }

    /// Convert the pixels for the graphics card off the GTK thread. Handed
    /// the floats, the driver converts them itself, on one core, while the
    /// window stands still (~0.3 s for 24 MP).
    pub(crate) fn prepare_upload(&self) {
        let mut upload = self.upload.lock().unwrap_or_else(|e| e.into_inner());
        if upload.is_none() {
            *upload = Some(self.half_pixels());
        }
    }

    /// The pixels for one upload, RGBA; converted now if not prepared.
    pub(crate) fn take_upload(&self) -> Vec<[f16; 4]> {
        let prepared = self.upload.lock().unwrap_or_else(|e| e.into_inner()).take();
        prepared.unwrap_or_else(|| self.half_pixels())
    }

    fn half_pixels(&self) -> Vec<[f16; 4]> {
        const CHUNK: usize = 1024;
        let mut half = vec![[f16::ONE; 4]; self.pixels.len()];
        half.par_chunks_mut(CHUNK)
            .zip(self.pixels.par_chunks(CHUNK))
            .for_each(|(out, pixels)| {
                let mut rgba = [[1.0f32; 4]; CHUNK];
                for (rgba, pixel) in rgba.iter_mut().zip(pixels) {
                    rgba[..3].copy_from_slice(pixel);
                }
                out.as_flattened_mut()
                    .convert_from_f32_slice(rgba[..pixels.len()].as_flattened());
            });
        half
    }

    /// This frame with its noise reduced by `noise` (0..=1).
    pub(super) fn cleaned(&self, noise: f32, cancelled: &dyn Fn() -> bool) -> Result<Self> {
        let started = std::time::Instant::now();
        let mut pixels = self.pixels.clone();
        let width = self.width as usize;
        if !super::denoise::denoise(&mut pixels, width, self.as_shot_neutral, noise, cancelled) {
            bail!("cancelled at develop_denoise");
        }
        if trace() {
            eprintln!(
                "PIC_DECODE stage=develop_denoise noise={noise} elapsed_ms={:.3}",
                started.elapsed().as_secs_f64() * 1000.0
            );
        }
        Ok(Self {
            width: self.width,
            height: self.height,
            pixels,
            as_shot_neutral: self.as_shot_neutral,
            profile: self.profile.clone(),
            reconstructed: self.reconstructed,
            // Means of large blocks, which noise does not change.
            summary: self.summary.clone(),
            iso: self.iso,
            noise,
            area: Default::default(),
            upload: Default::default(),
        })
    }

    /// This frame without its colour noise: what a photo with no
    /// RAW noise reduction of its own shows.
    pub(super) fn clean_colour(mut self, cancelled: &dyn Fn() -> bool) -> Result<Self> {
        let started = std::time::Instant::now();
        let (width, neutral) = (self.width as usize, self.as_shot_neutral);
        if !super::denoise::denoise(&mut self.pixels, width, neutral, 0.0, cancelled) {
            bail!("cancelled at develop_colour_noise");
        }
        if trace() {
            eprintln!(
                "PIC_DECODE stage=develop_colour_noise elapsed_ms={:.3}",
                started.elapsed().as_secs_f64() * 1000.0
            );
        }
        Ok(self)
    }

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
/// the layout (2×2 averaging of the full demosaic).
pub(super) fn half_size_long_edge(raw: &rawler::RawImage) -> usize {
    let area = raw
        .crop_area
        .or(raw.active_area)
        .map(|rect| (rect.d.w, rect.d.h))
        .unwrap_or((raw.width, raw.height));
    area.0.max(area.1) / 2
}

/// Run the sensor stages on decoded RAW data, at full size. A half-size
/// output renders 2×2 blocks of this frame (`pixel::render_float_half`).
pub(super) fn develop_camera(
    raw: rawler::RawImage,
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
    // Always full size (gate A8, 2026-12-06): a half-size sensor develop
    // (a Bayer superpixel, or 2×2 averages before the nonlinear pixel
    // stages) did not match the full-size develop scaled down.
    let camera = demosaic(&scaled)?;
    drop(scaled);
    check(cancelled, "demosaic")?;
    let width = u32::try_from(camera.width).context("RAW image width exceeds u32")?;
    let height = u32::try_from(camera.height).context("RAW image height exceeds u32")?;
    if trace() {
        eprintln!(
            "PIC_DECODE stage=develop_sensor layout={layout:?} output={width}x{height} reconstructed={reconstructed} elapsed_ms={:.3}",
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
        iso: BASE_ISO,
        noise: 0.0,
        area: Default::default(),
        upload: Default::default(),
    })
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
    /// with finite camera RGB and its headroom kept.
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
            {
                let started = std::time::Instant::now();
                let image = develop_camera(raw.clone(), &|| false)
                    .unwrap_or_else(|e| panic!("{name}: {e:#}"));
                let finite = image.pixels.iter().flatten().all(|v| v.is_finite());
                let peak = image.pixels.iter().flatten().fold(0.0f32, |a, v| a.max(*v));
                eprintln!(
                    "DEVELOP_SENSOR {name} {}x{} {} ms reconstructed={} peak={peak:.3} rss_peak={} MB",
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
            let error = develop_camera(raw.clone(), &cancelled)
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
