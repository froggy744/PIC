//! The Scene2 look: scene-linear light → display-referred, sRGB-encoded f32
//! (candidate 45, #282). Legacy1's look stays in `legacy.rs` unchanged.
//!
//! Per pixel, in order: restrained chroma (the same 1.12 as Legacy1, so the
//! two processes look alike), gamut compression of out-of-sRGB colours
//! toward their achromatic value, a luminance shoulder whose knee the user's
//! highlight recovery lowers (more headroom above 1.0 brought into range),
//! a mid-tone S curve, highlights that roll to white, and the sRGB transfer
//! function. One scalar per pixel scales all three channels in the tone
//! steps, so hues hold; nothing clips before the final encode.
//!
//! Pure functions of `(pixel, LookParams)` with constants here, so candidate
//! 47 can run the same look on the GPU.

/// Shoulder knee in display-linear luminance with no recovery (Legacy1's).
const KNEE: f32 = 0.62;
/// Full recovery halves the knee.
const RECOVERY_KNEE_SHIFT: f32 = 0.5;
/// Mid-tone S-curve strength (Legacy1's).
const CONTRAST: f32 = 0.38;
/// Chroma gain around luminance (Legacy1's).
const CHROMA_GAIN: f32 = 1.12;
/// Tone-mapped luminance where highlights start rolling to white.
const WHITE_ROLL_START: f32 = 0.82;
/// Gamut compression: distances (from the achromatic value, 1 = on the
/// sRGB gamut edge) beyond the threshold are compressed so `LIMIT` lands
/// on the edge; Rec.2020's green primary is at ≈ 1.52 in sRGB.
const GAMUT_THRESHOLD: f32 = 0.8;
const GAMUT_LIMIT: f32 = 1.6;
const GAMUT_POWER: f32 = 1.2;

/// Rec.709/sRGB luminance weights (IEC 61966-2-1).
pub(super) fn luminance(rgb: [f32; 3]) -> f32 {
    0.2126 * rgb[0] + 0.7152 * rgb[1] + 0.0722 * rgb[2]
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct LookParams {
    /// User highlight recovery, 0..=1.
    pub(super) recovery: f32,
}

impl LookParams {
    fn knee(&self) -> f32 {
        KNEE * (1.0 - RECOVERY_KNEE_SHIFT * self.recovery.clamp(0.0, 1.0))
    }
}

/// Per-channel distance compression toward the achromatic value: the
/// published "parametric reference gamut compression" curve (written for
/// PIC from the formula, no code copied). Smooth, monotonic, identity
/// below the threshold.
fn compress_distance(distance: f32) -> f32 {
    if distance < GAMUT_THRESHOLD {
        return distance;
    }
    let span = GAMUT_LIMIT - GAMUT_THRESHOLD;
    let scale =
        span / (((1.0 - GAMUT_THRESHOLD) / span).powf(-GAMUT_POWER) - 1.0).powf(1.0 / GAMUT_POWER);
    let x = (distance - GAMUT_THRESHOLD) / scale;
    GAMUT_THRESHOLD + scale * x / (1.0 + x.powf(GAMUT_POWER)).powf(1.0 / GAMUT_POWER)
}

fn compress_gamut(rgb: [f32; 3]) -> [f32; 3] {
    let achromatic = rgb[0].max(rgb[1]).max(rgb[2]);
    if achromatic <= 0.0 {
        return [0.0; 3];
    }
    rgb.map(|c| achromatic - compress_distance((achromatic - c) / achromatic) * achromatic)
}

/// Shoulder (C1 at the knee, approaching 1.0) then the S curve.
fn tone(y: f32, knee: f32) -> f32 {
    let shoulder = if y <= knee {
        y
    } else {
        let range = 1.0 - knee;
        knee + range * (1.0 - (-(y - knee) / range).exp())
    };
    shoulder + CONTRAST * shoulder * (1.0 - shoulder) * (2.0 * shoulder - 1.0)
}

/// Inverse of [`encode_srgb`].
pub(super) fn decode_srgb(encoded: f32) -> f32 {
    if encoded <= 0.040_45 {
        encoded / 12.92
    } else {
        ((encoded + 0.055) / 1.055).powf(2.4)
    }
}

/// IEC 61966-2-1 transfer function.
pub(super) fn encode_srgb(linear: f32) -> f32 {
    let v = linear.clamp(0.0, 1.0);
    if v <= 0.003_130_8 {
        v * 12.92
    } else {
        1.055 * v.powf(1.0 / 2.4) - 0.055
    }
}

/// Scene-linear sRGB (after white balance, profile and exposure; may be
/// negative or above 1.0) → sRGB-encoded display value in 0..=1.
pub(super) fn render(scene: [f32; 3], params: &LookParams) -> [f32; 3] {
    if scene.iter().any(|v| !v.is_finite()) {
        return [0.0; 3];
    }
    let y = luminance(scene);
    let vivid = scene.map(|v| y + CHROMA_GAIN * (v - y));
    let inside = compress_gamut(vivid).map(|v| v.max(0.0));
    let y = luminance(inside);
    if y <= 0.0 {
        return [0.0; 3];
    }
    let toned_y = tone(y, params.knee());
    let toned = inside.map(|v| v * (toned_y / y));
    let t = ((toned_y - WHITE_ROLL_START) / (1.0 - WHITE_ROLL_START)).clamp(0.0, 1.0);
    let to_white = t * t * (3.0 - 2.0 * t);
    let rolled = toned.map(|v| v + to_white * (toned_y - v));
    let brightest = rolled[0].max(rolled[1]).max(rolled[2]);
    let fit = if brightest > 1.0 {
        1.0 / brightest
    } else {
        1.0
    };
    rolled.map(|v| encode_srgb(v * fit))
}

pub(crate) fn raw_fragment_shader() -> String {
    format!("#version 150\nconst float knee={KNEE}, shift={RECOVERY_KNEE_SHIFT}, contrast={CONTRAST}, chroma={CHROMA_GAIN}, roll={WHITE_ROLL_START}, threshold={GAMUT_THRESHOLD}, limit={GAMUT_LIMIT}, power={GAMUT_POWER};\n{}", include_str!("scene2.frag"))
}

#[cfg(test)]
mod tests {
    use super::*;

    const NONE: LookParams = LookParams { recovery: 0.0 };

    #[test]
    fn scene_values_above_one_still_reach_the_look() {
        let outputs: Vec<f32> = [0.9f32, 1.2, 1.5, 2.0, 3.0, 4.0]
            .iter()
            .map(|y| render([*y; 3], &NONE)[1])
            .collect();
        assert!(outputs.windows(2).all(|w| w[1] > w[0]), "{outputs:?}");
    }

    #[test]
    fn recovery_separates_bright_highlights() {
        let full = LookParams { recovery: 1.0 };
        let gap = |p: &LookParams| render([4.0; 3], p)[1] - render([2.0; 3], p)[1];
        assert!(
            gap(&full) > 4.0 * gap(&NONE),
            "{} vs {}",
            gap(&full),
            gap(&NONE)
        );
        // Mid-tones below the lowered knee are unchanged.
        assert_eq!(render([0.1; 3], &full), render([0.1; 3], &NONE));
    }

    #[test]
    fn gamut_compression_brings_rec2020_primaries_inside_smoothly() {
        // Rec.2020 primaries in linear sRGB (published matrices).
        for primary in [
            [1.6605, -0.1246, -0.0182],
            [-0.5876, 1.1329, -0.1006],
            [-0.0728, -0.0083, 1.1187],
        ] {
            let inside = compress_gamut(primary);
            assert!(
                inside.iter().all(|v| *v >= -1e-4),
                "{primary:?} → {inside:?}"
            );
        }
        // In-gamut colours below the threshold are untouched.
        assert_eq!(compress_gamut([0.5, 0.4, 0.3]), [0.5, 0.4, 0.3]);
        let curve: Vec<f32> = (0..400)
            .map(|i| compress_distance(i as f32 / 100.0))
            .collect();
        assert!(curve.windows(2).all(|w| w[1] >= w[0]), "monotonic");
        assert!((compress_distance(GAMUT_LIMIT) - 1.0).abs() < 1e-5);
    }

    #[test]
    fn very_bright_colours_roll_to_white() {
        let out = render([12.0, 6.0, 3.0], &NONE);
        let spread =
            out.iter().fold(0.0f32, |a, v| a.max(*v)) - out.iter().fold(1.0f32, |a, v| a.min(*v));
        assert!(spread < 0.01, "{out:?}");
        let mid = render([0.20, 0.10, 0.05], &NONE);
        assert!(
            mid[0] - mid[2] > 0.2,
            "mid-tone colour keeps its saturation: {mid:?}"
        );
    }
}
