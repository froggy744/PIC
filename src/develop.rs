//! RAW development engine (candidate 45, issue #282;
//! `docs/architecture/raw-development-45.md`).
//!
//! Turns decoded sensor data into display pixels. Callers use only this
//! file's interface. Today it runs Legacy1, the pre-45 Nikon renderer, byte
//! for byte; Scene2 and the camera-profile, sensor and cache modules arrive
//! in later stages. Engine stages stay in floating point; `adapter` is the
//! only place pixels become integers. The RAW source module
//! (`thumbnail/raw_source.rs`) decides whether the sensor is developed at all.

mod adapter;
mod frame;
mod legacy;
mod profile;

/// How much of the sensor to develop.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DevelopSize {
    /// Every photosite (full demosaic).
    Full,
    /// Each 2×2 Bayer block becomes one pixel; Bayer sensors only.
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

#[cfg(test)]
mod tests {
    /// Gate A4: inside the engine, only `adapter.rs` turns pixels into
    /// integers. Test code is exempt.
    #[test]
    fn only_the_adapter_quantises() {
        let sources = [
            ("develop.rs", include_str!("develop.rs")),
            ("develop/frame.rs", include_str!("develop/frame.rs")),
            ("develop/legacy.rs", include_str!("develop/legacy.rs")),
            ("develop/profile.rs", include_str!("develop/profile.rs")),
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
}
