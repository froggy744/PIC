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
//! One source of truth for CPU and GPU (candidate 47): the look is written
//! once, inside [`shared_with_glsl!`], in a small subset of Rust that reads
//! as GLSL too (typed `let`, `return`, `pick` or `if (…) { return … }`, free
//! functions instead of methods). The macro compiles it as Rust and keeps
//! its text, which [`raw_fragment_shader`] turns into the GPU's shader. Only
//! the language glue below (`pick`, `max`, …) exists twice.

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

/// The constants the shared functions read, declared again for GLSL.
const SHARED_CONSTANTS: [(&str, f32); 8] = [
    ("KNEE", KNEE),
    ("RECOVERY_KNEE_SHIFT", RECOVERY_KNEE_SHIFT),
    ("CONTRAST", CONTRAST),
    ("CHROMA_GAIN", CHROMA_GAIN),
    ("WHITE_ROLL_START", WHITE_ROLL_START),
    ("GAMUT_THRESHOLD", GAMUT_THRESHOLD),
    ("GAMUT_LIMIT", GAMUT_LIMIT),
    ("GAMUT_POWER", GAMUT_POWER),
];

pub(super) type Rgb = [f32; 3];

// Language glue: the Rust side of what GLSL has built in (or gets from
// `GLSL_GLUE`). Plain f32 operations, so the CPU look keeps its exact bits.
pub(super) fn pick(condition: bool, then: f32, otherwise: f32) -> f32 {
    if condition {
        then
    } else {
        otherwise
    }
}
pub(super) fn max(a: f32, b: f32) -> f32 {
    a.max(b)
}
pub(super) fn clamp(v: f32, low: f32, high: f32) -> f32 {
    v.clamp(low, high)
}
pub(super) fn pow(base: f32, exponent: f32) -> f32 {
    base.powf(exponent)
}
pub(super) fn exp(v: f32) -> f32 {
    v.exp()
}
pub(super) fn finite(v: f32) -> bool {
    v.is_finite()
}
pub(super) fn rgb(r: f32, g: f32, b: f32) -> Rgb {
    [r, g, b]
}

const GLSL_GLUE: &str = "\
float pick(bool condition, float then, float otherwise) { return condition ? then : otherwise; }
bool finite(float v) { return !(isnan(v) || isinf(v)); }
vec3 rgb(float r, float g, float b) { return vec3(r, g, b); }
";

/// Defines the functions for Rust and records their text for GLSL. Every
/// parameter, return value and `let` names its type (`f32`, `bool`, `Rgb`).
macro_rules! shared_with_glsl {
    ($(
        $(#[$meta:meta])*
        $vis:vis fn $name:ident($($arg:ident: $ty:ident),*) -> $ret:ident $body:block
    )*) => {
        $(
            $(#[$meta])*
            // GLSL wants the brackets of `if (…)`. An early return, unlike
            // `pick`, skips the work of the other branch.
            #[allow(clippy::needless_return, unused_parens)]
            $vis fn $name($($arg: $ty),*) -> $ret $body
        )*

        /// `(return type, name, parameters, body)` of each shared function.
        const SHARED_FUNCTIONS: super::look::SharedFunctions = &[$(
            (
                stringify!($ret),
                stringify!($name),
                &[$((stringify!($arg), stringify!($ty))),*],
                stringify!($body),
            )
        ),*];
    };
}

pub(super) use shared_with_glsl;

pub(super) type SharedFunctions = &'static [(
    &'static str,
    &'static str,
    &'static [(&'static str, &'static str)],
    &'static str,
)];

shared_with_glsl! {
    /// Rec.709/sRGB luminance weights (IEC 61966-2-1).
    pub(super) fn luminance(c: Rgb) -> f32 {
        return 0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2];
    }

    /// Per-channel distance compression toward the achromatic value: the
    /// published "parametric reference gamut compression" curve (written for
    /// PIC from the formula, no code copied). Smooth, monotonic, identity
    /// below the threshold.
    fn compress_distance(d: f32) -> f32 {
        let span: f32 = GAMUT_LIMIT - GAMUT_THRESHOLD;
        let scale: f32 =
            span / pow(pow((1.0 - GAMUT_THRESHOLD) / span, -GAMUT_POWER) - 1.0, 1.0 / GAMUT_POWER);
        let x: f32 = (d - GAMUT_THRESHOLD) / scale;
        if (d < GAMUT_THRESHOLD) {
            return d;
        }
        return GAMUT_THRESHOLD + scale * x / pow(1.0 + pow(x, GAMUT_POWER), 1.0 / GAMUT_POWER);
    }

    /// One channel pulled toward the achromatic value (the brightest channel).
    fn compress_channel(c: f32, achromatic: f32) -> f32 {
        return achromatic - compress_distance((achromatic - c) / achromatic) * achromatic;
    }

    /// Shoulder (C1 at the knee, approaching 1.0) then the S curve.
    fn tone(y: f32, knee: f32) -> f32 {
        let range: f32 = 1.0 - knee;
        let shoulder: f32 = pick(y <= knee, y, knee + range * (1.0 - exp(-(y - knee) / range)));
        return shoulder + CONTRAST * shoulder * (1.0 - shoulder) * (2.0 * shoulder - 1.0);
    }

    /// IEC 61966-2-1 transfer function.
    pub(super) fn encode_srgb(linear: f32) -> f32 {
        let v: f32 = clamp(linear, 0.0, 1.0);
        if (v <= 0.0031308) {
            return v * 12.92;
        }
        return 1.055 * pow(v, 1.0 / 2.4) - 0.055;
    }

    /// Inverse of [`encode_srgb`].
    pub(super) fn decode_srgb(encoded: f32) -> f32 {
        if (encoded <= 0.04045) {
            return encoded / 12.92;
        }
        return pow((encoded + 0.055) / 1.055, 2.4);
    }

    /// Scene-linear sRGB (after white balance, profile and exposure; may be
    /// negative or above 1.0) → sRGB-encoded display value in 0..=1. Black
    /// for non-finite input or no light.
    pub(super) fn look(scene: Rgb, recovery: f32) -> Rgb {
        let lit: bool = finite(scene[0]) && finite(scene[1]) && finite(scene[2]);
        let y: f32 = luminance(scene);
        let vivid: Rgb = rgb(
            y + CHROMA_GAIN * (scene[0] - y),
            y + CHROMA_GAIN * (scene[1] - y),
            y + CHROMA_GAIN * (scene[2] - y),
        );
        let achromatic: f32 = max(max(vivid[0], vivid[1]), vivid[2]);
        let inside: Rgb = rgb(
            max(compress_channel(vivid[0], achromatic), 0.0),
            max(compress_channel(vivid[1], achromatic), 0.0),
            max(compress_channel(vivid[2], achromatic), 0.0),
        );
        let inside_y: f32 = luminance(inside);
        let knee: f32 = KNEE * (1.0 - RECOVERY_KNEE_SHIFT * clamp(recovery, 0.0, 1.0));
        let toned_y: f32 = tone(inside_y, knee);
        let gain: f32 = toned_y / inside_y;
        let t: f32 = clamp((toned_y - WHITE_ROLL_START) / (1.0 - WHITE_ROLL_START), 0.0, 1.0);
        let to_white: f32 = t * t * (3.0 - 2.0 * t);
        let rolled: Rgb = rgb(
            inside[0] * gain + to_white * (toned_y - inside[0] * gain),
            inside[1] * gain + to_white * (toned_y - inside[1] * gain),
            inside[2] * gain + to_white * (toned_y - inside[2] * gain),
        );
        let brightest: f32 = max(max(rolled[0], rolled[1]), rolled[2]);
        let fit: f32 = pick(brightest > 1.0, 1.0 / brightest, 1.0);
        let shown: bool = lit && achromatic > 0.0 && inside_y > 0.0;
        return rgb(
            pick(shown, encode_srgb(rolled[0] * fit), 0.0),
            pick(shown, encode_srgb(rolled[1] * fit), 0.0),
            pick(shown, encode_srgb(rolled[2] * fit), 0.0),
        );
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct LookParams {
    /// User highlight recovery, 0..=1.
    pub(super) recovery: f32,
}

pub(super) fn render(scene: [f32; 3], params: &LookParams) -> [f32; 3] {
    look(scene, params.recovery)
}

/// Shared functions as GLSL: `let x: T = e;` becomes `T' x = e;` with
/// `f32` → `float`, `Rgb` → `vec3`; everything else is already valid GLSL.
/// GLSL wants a function written before its first use.
pub(super) fn to_glsl(glue: &str, constants: &[(&str, f32)], functions: SharedFunctions) -> String {
    let glsl_type = |rust: &str| match rust {
        "f32" => "float",
        "Rgb" => "vec3",
        "bool" => "bool",
        other => panic!("shared look type {other} has no GLSL spelling"),
    };
    let mut source = String::from(glue);
    for (name, value) in constants {
        source += &format!("const float {name} = {value:?};\n");
    }
    for (ret, name, args, body) in functions {
        let args: Vec<String> = args
            .iter()
            .map(|(arg, ty)| format!("{} {arg}", glsl_type(ty)))
            .collect();
        source += &format!("{} {name}({}) ", glsl_type(ret), args.join(", "));
        let mut rest = *body;
        while let Some(at) = find_let(rest) {
            source += &rest[..at];
            let after = &rest[at + "let".len()..];
            let colon = after.find(':').expect("shared `let` names its type");
            let equals = after.find('=').expect("shared `let` has a value");
            let name = after[..colon].trim();
            let ty = after[colon + 1..equals].trim();
            source += &format!("{} {name} ", glsl_type(ty));
            rest = &after[equals..];
        }
        source += rest;
        source.push('\n');
    }
    // Rust allows a trailing comma in a call; GLSL does not.
    let mut glsl = String::with_capacity(source.len());
    for (at, c) in source.char_indices() {
        if c != ',' || !source[at + 1..].trim_start().starts_with(')') {
            glsl.push(c);
        }
    }
    glsl
}

/// Byte offset of the next `let` keyword (not part of a longer word).
fn find_let(text: &str) -> Option<usize> {
    let word = |c: Option<char>| c.is_some_and(|c| c.is_alphanumeric() || c == '_');
    let mut from = 0;
    while let Some(found) = text[from..].find("let") {
        let at = from + found;
        if !word(text[..at].chars().next_back()) && !word(text[at + 3..].chars().next()) {
            return Some(at);
        }
        from = at + 3;
    }
    None
}

pub(crate) fn raw_fragment_shader() -> String {
    format!(
        "#version 150\n{}{}{}",
        to_glsl(GLSL_GLUE, &SHARED_CONSTANTS, SHARED_FUNCTIONS),
        super::area_tone::glsl(),
        include_str!("scene2.frag")
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    const NONE: LookParams = LookParams { recovery: 0.0 };

    fn compress_gamut(rgb: [f32; 3]) -> [f32; 3] {
        let achromatic = rgb[0].max(rgb[1]).max(rgb[2]);
        rgb.map(|c| compress_channel(c, achromatic))
    }

    #[test]
    fn the_shader_carries_the_shared_look_as_glsl() {
        let shader = raw_fragment_shader();
        for needle in [
            "const float GAMUT_POWER = 1.2;",
            "float compress_distance(float d) {",
            "vec3 look(vec3 scene, float recovery) {",
            "float span =",
            "vec3 vivid =",
            "bool shown =",
        ] {
            assert!(shader.contains(needle), "{needle} missing:\n{shader}");
        }
        assert!(find_let(&shader).is_none(), "untranslated let:\n{shader}");
        assert!(
            !shader.contains("f32") && !shader.contains("Rgb"),
            "{shader}"
        );
        let compact: String = shader.split_whitespace().collect();
        assert!(!compact.contains(",)"), "trailing comma:\n{shader}");
    }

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

#[cfg(test)]
#[path = "quality_baseline.rs"]
mod quality_baseline;

#[cfg(test)]
#[path = "quality_profile.rs"]
mod quality_profile;
