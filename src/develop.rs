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
mod cache;
mod frame;
mod highlights;
mod legacy;
mod profile;
mod sensor;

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

/// The developed sensor frame of a RAW file (Scene2 sensor stages), from
/// the cache when the file, decoder, stages and size are unchanged. Slider
/// changes reuse it: they never demosaic again.
#[cfg_attr(not(test), allow(dead_code))]
fn camera_image(
    path: &std::path::Path,
    size: DevelopSize,
    cancelled: &dyn Fn() -> bool,
) -> anyhow::Result<std::sync::Arc<sensor::CameraImage>> {
    let key = cache::DevelopKey::for_file(path, size, None)?;
    cache::get_or_develop(key, || {
        let source = rawler::rawsource::RawSource::new(path)?;
        let decoder = rawler::get_decoder(&source)?;
        let raw = decoder.raw_image(&source, &rawler::decoders::RawDecodeParams::default(), false)?;
        sensor::develop_camera(raw, size, cancelled)
    })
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

    /// The second request for the same photo and size is served from the
    /// cache: no decode, no demosaic (what a slider change relies on).
    #[test]
    #[ignore = "requires PIC_RAW_FIXTURES (scripts/raw-fixtures/README.md)"]
    fn a_developed_frame_is_reused_not_demosaiced_again() {
        let fixtures = std::path::PathBuf::from(std::env::var("PIC_RAW_FIXTURES").unwrap());
        let path = fixtures.join("private/DSC_1255.NEF");
        let first = camera_image(&path, DevelopSize::Half, &|| false).unwrap();
        let second = camera_image(&path, DevelopSize::Half, &|| -> bool {
            panic!("a cached frame never runs the sensor stages")
        })
        .unwrap();
        assert!(std::sync::Arc::ptr_eq(&first, &second));
        let full = camera_image(&path, DevelopSize::Full, &|| false).unwrap();
        assert!(!std::sync::Arc::ptr_eq(&first, &full), "another size is another frame");
    }
}
