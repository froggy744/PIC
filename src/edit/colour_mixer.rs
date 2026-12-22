//! Colour mixer: hue, saturation and luminance for eight ranges of colour, and
//! a tint and luminance for blacks, greys and whites.
//!
//! Each range has a centre on the colour wheel. A pixel between two centres
//! takes a smooth blend of both ranges' values, so neighbouring colours never
//! split. Greys have no hue: only the three neutral ranges change them, less
//! and less as a pixel has more colour of its own.
//!
//! The formula exists twice, as [`ColourMixer::apply`] for the CPU kernel and
//! as [`glsl`] for the GPU one; keep them the same.

/// The ranges, round the colour wheel.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum MixerColour {
    #[default]
    Red,
    Orange,
    Yellow,
    Green,
    Aqua,
    Blue,
    Purple,
    Magenta,
    Black,
    Grey,
    White,
}

impl MixerColour {
    /// The range that changes `rgb` the most.
    pub fn of(rgb: [f32; 3]) -> Self {
        let c = rgb.map(|value| value.clamp(0.0, 1.0));
        let (low, high) = ends(c);
        let chroma = high - low;
        if greyness(high, chroma) > 0.5 {
            let [black, grey, white] = neutral_parts(super::render::rgb_luma(c[0], c[1], c[2]));
            return if black > grey {
                Self::Black
            } else if white > grey {
                Self::White
            } else {
                Self::Grey
            };
        }
        let (range, t) = range_of(hue_of(c, high, chroma));
        Self::EACH[(range + usize::from(t >= 0.5)) % 8]
    }

    /// Black, grey or white: it has a tint instead of a hue and saturation.
    pub fn is_neutral(self) -> bool {
        matches!(self, Self::Black | Self::Grey | Self::White)
    }

    /// Slider tracks for a picked colour, left to right: Hue, Saturation and
    /// Luminance as they change it. A dark or pale colour is shown stronger in
    /// its own hue, or its tracks could not be seen on a dark or light panel.
    pub fn tracks(rgb: [f32; 3]) -> [[[f32; 3]; 3]; 3] {
        let (low, high) = ends(rgb);
        let chroma = (high - low).max(0.0001);
        let level = high.clamp(TRACK_LEVEL.0, TRACK_LEVEL.1);
        let strength = level * (chroma / high.max(0.0001)).max(TRACK_SATURATION);
        let c = rgb.map(|value| level - (high - value) / chroma * strength);
        let changed = |hue: f32, saturation: f32| {
            let mix = Mix {
                hue,
                saturation,
                luminance: 0.0,
            };
            let mut mixer = ColourMixer::default();
            mixer.0[..8].fill(mix);
            mixer.apply(c)
        };
        [
            [changed(-1.0, 0.0), c, changed(1.0, 0.0)],
            [changed(0.0, -1.0), c, changed(0.0, 1.0)],
            [c.map(|v| v * 0.2), c, c.map(|v| v + (1.0 - v) * 0.8)],
        ]
    }

    /// In storage and uniform order, after [`Self::EACH`].
    pub const NEUTRALS: [Self; 3] = [Self::Black, Self::Grey, Self::White];

    /// The colours round the wheel, in storage and uniform order.
    pub const EACH: [Self; 8] = [
        Self::Red,
        Self::Orange,
        Self::Yellow,
        Self::Green,
        Self::Aqua,
        Self::Blue,
        Self::Purple,
        Self::Magenta,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Red => "Red",
            Self::Orange => "Orange",
            Self::Yellow => "Yellow",
            Self::Green => "Green",
            Self::Aqua => "Aqua",
            Self::Blue => "Blue",
            Self::Purple => "Purple",
            Self::Magenta => "Magenta",
            Self::Black => "Black",
            Self::Grey => "Grey",
            Self::White => "White",
        }
    }
}

/// Centres in sixths of the wheel (red 0, yellow 1, green 2, ...), and red
/// again at the end.
const CENTRES: [f32; 9] = [0.0, 0.5, 1.0, 2.0, 3.0, 4.0, 4.667, 5.333, 6.0];
/// Hue at ±1: half a sixth of the wheel, red's distance to orange.
const HUE_RANGE: f32 = 0.5;
/// Luminance at ±1: exponent, as for Shadows and Highlights.
const LUMINANCE_GAIN: f32 = 0.9;
/// Luminance acts fully from this difference between a pixel's strongest and
/// weakest colour, and fades towards grey: near-grey noise has a random hue.
const FULL_CHROMA: f32 = 0.2;

/// The strongest channel of a colour on its slider tracks, from and to.
const TRACK_LEVEL: (f32, f32) = (0.65, 0.85);
/// How far that colour is from grey, at least, as a share of its level.
const TRACK_SATURATION: f32 = 0.45;

/// A pixel is fully neutral up to the first and not at all from the second:
/// the difference between its channels, as a share of the strongest one plus
/// `GREY_FLOOR`, which keeps noise in the dark neutral.
const GREY_EDGES: (f32, f32) = (0.03, 0.12);
const GREY_FLOOR: f32 = 0.2;
/// Luma over which black passes into grey, and grey into white.
const BLACK_EDGES: (f32, f32) = (0.12, 0.40);
const WHITE_EDGES: (f32, f32) = (0.75, 0.95);
/// A tint's distance from grey at full strength, and in the dark at most this
/// many times the luma, so noise stays small.
const TINT_CHROMA: f32 = 0.35;
const TINT_DARK_GAIN: f32 = 4.0;

fn smooth((from, to): (f32, f32), value: f32) -> f32 {
    let t = ((value - from) / (to - from)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// How neutral a pixel is, `0..=1`.
fn greyness(high: f32, chroma: f32) -> f32 {
    1.0 - smooth(GREY_EDGES, chroma / (high + GREY_FLOOR))
}

/// How much a luma belongs to black, grey and white; together 1.
fn neutral_parts(y: f32) -> [f32; 3] {
    let (dark, white) = (smooth(BLACK_EDGES, y), smooth(WHITE_EDGES, y));
    [1.0 - dark, dark - white, white]
}

/// The weakest and the strongest channel.
fn ends([r, g, b]: [f32; 3]) -> (f32, f32) {
    (r.min(g).min(b), r.max(g).max(b))
}

/// Hue in sixths of the wheel, from the strongest and weakest channel.
fn hue_of([r, g, b]: [f32; 3], high: f32, chroma: f32) -> f32 {
    let hue = if high == r {
        (g - b) / chroma
    } else if high == g {
        (b - r) / chroma + 2.0
    } else {
        (r - g) / chroma + 4.0
    };
    if hue < 0.0 {
        hue + 6.0
    } else {
        hue
    }
}

/// The centre at or before `hue`, and how far `hue` is towards the next one.
fn range_of(hue: f32) -> (usize, f32) {
    let mut range = 0;
    while range < 7 && hue >= CENTRES[range + 1] {
        range += 1;
    }
    let t = (hue - CENTRES[range]) / (CENTRES[range + 1] - CENTRES[range]);
    (range, t.clamp(0.0, 1.0))
}

/// Hue, saturation and luminance of one range, each `-1..=1`. In a neutral
/// range, the hue is that of the tint (0 is blue, ±1 the yellow opposite) and
/// the saturation its strength, from 0.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Mix {
    pub hue: f32,
    pub saturation: f32,
    pub luminance: f32,
}

impl Mix {
    fn values(self) -> [f32; 3] {
        [self.hue, self.saturation, self.luminance]
    }

    pub fn is_neutral(self) -> bool {
        self.values()
            .iter()
            .all(|value| value.abs() < super::tone::NEUTRAL_EPSILON)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ColourMixer([Mix; 11]);

impl ColourMixer {
    pub fn get(&self, colour: MixerColour) -> Mix {
        self.0[colour as usize]
    }

    pub fn get_mut(&mut self, colour: MixerColour) -> &mut Mix {
        &mut self.0[colour as usize]
    }

    pub fn is_neutral(&self) -> bool {
        self.0.iter().all(|mix| mix.is_neutral())
    }

    fn is_off(mixes: &[Mix]) -> bool {
        mixes.iter().all(|mix| mix.is_neutral())
    }

    /// `hue,saturation,luminance` of each colour, separated by `;`: the eight
    /// colours and the three neutrals, each `None` when it changes nothing.
    /// Two values, so that versions without neutrals still read the colours.
    pub fn encode(&self) -> [Option<String>; 2] {
        let (colours, neutrals) = self.0.split_at(8);
        [colours, neutrals].map(|mixes| {
            let text = mixes.iter().map(|mix| {
                let [hue, saturation, luminance] = mix.values();
                format!("{hue:.4},{saturation:.4},{luminance:.4}")
            });
            (!Self::is_off(mixes)).then(|| text.collect::<Vec<_>>().join(";"))
        })
    }

    /// Read the first text of [`Self::encode`]. Bad text turns them off.
    pub fn decode_colours(&mut self, value: &str) {
        let mixes: [Mix; 8] = Self::decode(value).unwrap_or_default();
        self.0[..8].copy_from_slice(&mixes);
    }

    /// Read the second text of [`Self::encode`].
    pub fn decode_neutrals(&mut self, value: &str) {
        let mixes: [Mix; 3] = Self::decode(value).unwrap_or_default();
        self.0[8..].copy_from_slice(&mixes);
    }

    fn decode<const N: usize>(value: &str) -> Option<[Mix; N]>
    where
        [Mix; N]: Default,
    {
        let mut colours = value.split(';');
        let mut mixes: [Mix; N] = Default::default();
        for mix in &mut mixes {
            let mut values = colours.next()?.split(',').map(|text| {
                let value: f32 = text.parse().ok()?;
                value.is_finite().then(|| value.clamp(-1.0, 1.0))
            });
            *mix = Mix {
                hue: values.next()??,
                saturation: values.next()??,
                luminance: values.next()??,
            };
            if values.next().is_some() {
                return None;
            }
        }
        colours.next().is_none().then_some(mixes)
    }

    /// One pixel, `0..=1` per channel (values outside are clipped first).
    pub fn apply(&self, rgb: [f32; 3]) -> [f32; 3] {
        let c = rgb.map(|value| value.clamp(0.0, 1.0));
        let (low, high) = ends(c);
        let mixed = self.mix_colours(c, low, high);
        if Self::is_off(&self.0[8..]) {
            return mixed;
        }
        self.mix_neutrals(mixed, greyness(high, high - low))
    }

    fn mix_colours(&self, c: [f32; 3], low: f32, high: f32) -> [f32; 3] {
        let chroma = high - low;
        if chroma < 0.0001 {
            return c;
        }
        let mut hue = hue_of(c, high, chroma);
        let (range, t) = range_of(hue);
        let t = t * t * (3.0 - 2.0 * t);
        let (from, to) = (self.0[range].values(), self.0[(range + 1) % 8].values());
        let [turn, saturation, luminance] =
            std::array::from_fn(|i| from[i] + (to[i] - from[i]) * t);

        // Hue: turn the wheel, keeping the strongest and weakest value.
        hue += turn * HUE_RANGE;
        let mut c = wheel(hue).map(|part| low + chroma * part);

        // Saturation: away from grey, only as far as no colour clips, which
        // would change the hue again.
        let y = super::render::rgb_luma(c[0], c[1], c[2]);
        let mut factor = 1.0 + saturation;
        if factor > 1.0 {
            let room = ((1.0 - y) / (high - y).max(0.0001)).min(y / (y - low).max(0.0001));
            factor = factor.min(room.max(1.0));
        }
        c = c.map(|value| y + (value - y) * factor);
        relit(c, y, luminance * (chroma / FULL_CHROMA).min(1.0))
    }

    /// `grey` is how neutral the pixel was before the colours changed.
    fn mix_neutrals(&self, c: [f32; 3], grey: f32) -> [f32; 3] {
        let y = super::render::rgb_luma(c[0], c[1], c[2]);
        let parts = neutral_parts(y).map(|part| part * grey);
        let ranges = || parts.into_iter().zip(&self.0[8..]);
        let luminance = ranges().map(|(part, mix)| part * mix.luminance).sum();
        let mut c = relit(c, y, luminance);
        // The tint keeps the luma and stops where a channel would clip.
        let y = super::render::rgb_luma(c[0], c[1], c[2]);
        for (part, mix) in ranges() {
            let tint = wheel(4.0 + 3.0 * mix.hue);
            let luma = super::render::rgb_luma(tint[0], tint[1], tint[2]);
            let room = (y / luma)
                .min(y * TINT_DARK_GAIN)
                .min((1.0 - y) / (1.0 - luma))
                .clamp(0.0, TINT_CHROMA);
            let amount = part * mix.saturation.max(0.0) * room;
            for (value, tint) in c.iter_mut().zip(tint) {
                *value += (tint - luma) * amount;
            }
        }
        c.map(|value| value.clamp(0.0, 1.0))
    }

    /// The values of `uMixer`, one vector per colour.
    pub fn uniforms(&self) -> [[f32; 3]; 11] {
        self.0.map(Mix::values)
    }
}

/// The full colour at `hue` sixths of the wheel (below 12, from -6).
fn wheel(hue: f32) -> [f32; 3] {
    [0.0, 4.0, 2.0].map(|offset: f32| {
        let at = (hue + offset + 6.0) % 6.0;
        ((at - 3.0).abs() - 1.0).clamp(0.0, 1.0)
    })
}

/// Luminance of a colour with luma `y`: a shared gain, then towards white
/// where that would clip.
fn relit(c: [f32; 3], y: f32, luminance: f32) -> [f32; 3] {
    let target = y
        .max(0.0001)
        .powf(2.0_f32.powf(-luminance * LUMINANCE_GAIN));
    let high = c[0].max(c[1]).max(c[2]).max(0.0001);
    let gain = (target / y.max(0.0001)).min((1.0 / high).max(1.0));
    let lit = y * gain;
    let white = ((target - lit) / (1.0 - lit).max(0.0001)).clamp(0.0, 1.0);
    c.map(|value| {
        let value = value * gain;
        value + (1.0 - value) * white
    })
}

/// [`ColourMixer::apply`] for the GPU tone kernel. Needs `luma`.
pub fn glsl() -> String {
    let centres = CENTRES.map(|centre| format!("{centre:?}")).join(", ");
    format!(
        "const float MIXER_CENTRES[9] = float[9]({centres});\n\
         const float MIXER_HUE_RANGE = {HUE_RANGE:?};\n\
         const float MIXER_LUMINANCE_GAIN = {LUMINANCE_GAIN:?};\n\
         const float MIXER_FULL_CHROMA = {FULL_CHROMA:?};\n\
         const vec2 MIXER_GREY = vec2({:?}, {:?});\n\
         const float MIXER_GREY_FLOOR = {GREY_FLOOR:?};\n\
         const vec2 MIXER_BLACK = vec2({:?}, {:?});\n\
         const vec2 MIXER_WHITE = vec2({:?}, {:?});\n\
         const float MIXER_TINT_CHROMA = {TINT_CHROMA:?};\n\
         const float MIXER_TINT_DARK_GAIN = {TINT_DARK_GAIN:?};\n{GLSL}",
        GREY_EDGES.0, GREY_EDGES.1, BLACK_EDGES.0, BLACK_EDGES.1, WHITE_EDGES.0, WHITE_EDGES.1
    )
}

const GLSL: &str = r#"
uniform int uMixerOn;
uniform vec3 uMixer[11];
float luma(vec3 c);
vec3 mixerWheel(float hue) {
    vec3 at = mod(vec3(hue) + vec3(6.0, 10.0, 8.0), 6.0);
    return clamp(abs(at - 3.0) - 1.0, 0.0, 1.0);
}
vec3 mixerRelit(vec3 c, float y, float luminance) {
    float target = pow(max(y, 0.0001), pow(2.0, -luminance * MIXER_LUMINANCE_GAIN));
    float high = max(max(c.r, max(c.g, c.b)), 0.0001);
    float gain = min(target / max(y, 0.0001), max(1.0 / high, 1.0));
    float lit = y * gain;
    float white = clamp((target - lit) / max(1.0 - lit, 0.0001), 0.0, 1.0);
    c *= gain;
    return c + (vec3(1.0) - c) * white;
}
vec3 mixerColours(vec3 c, float low, float high) {
    float chroma = high - low;
    if (chroma < 0.0001) return c;
    float hue = high == c.r ? (c.g - c.b) / chroma
              : high == c.g ? (c.b - c.r) / chroma + 2.0
                            : (c.r - c.g) / chroma + 4.0;
    if (hue < 0.0) hue += 6.0;
    int range = 0;
    while (range < 7 && hue >= MIXER_CENTRES[range + 1]) range++;
    float t = clamp((hue - MIXER_CENTRES[range]) /
                    (MIXER_CENTRES[range + 1] - MIXER_CENTRES[range]), 0.0, 1.0);
    t = t * t * (3.0 - 2.0 * t);
    vec3 from = uMixer[range];
    vec3 change = from + (uMixer[(range + 1) % 8] - from) * t;
    c = vec3(low) + chroma * mixerWheel(hue + change.x * MIXER_HUE_RANGE);
    float y = luma(c);
    float factor = 1.0 + change.y;
    if (factor > 1.0) {
        float room = min((1.0 - y) / max(high - y, 0.0001), y / max(y - low, 0.0001));
        factor = min(factor, max(room, 1.0));
    }
    c = vec3(y) + (c - vec3(y)) * factor;
    return mixerRelit(c, y, change.z * min(chroma / MIXER_FULL_CHROMA, 1.0));
}
vec3 mixerNeutrals(vec3 c, float grey) {
    float y = luma(c);
    float dark = smoothstep(MIXER_BLACK.x, MIXER_BLACK.y, y);
    float white = smoothstep(MIXER_WHITE.x, MIXER_WHITE.y, y);
    vec3 parts = vec3(1.0 - dark, dark - white, white) * grey;
    c = mixerRelit(c, y, dot(parts, vec3(uMixer[8].z, uMixer[9].z, uMixer[10].z)));
    y = luma(c);
    for (int i = 0; i < 3; i++) {
        vec3 tint = mixerWheel(4.0 + 3.0 * uMixer[8 + i].x);
        float level = luma(tint);
        float room = clamp(min(min(y / level, y * MIXER_TINT_DARK_GAIN),
                               (1.0 - y) / (1.0 - level)), 0.0, MIXER_TINT_CHROMA);
        c += (tint - vec3(level)) * parts[i] * max(uMixer[8 + i].y, 0.0) * room;
    }
    return clamp(c, 0.0, 1.0);
}
vec3 colourMixed(vec3 rgb) {
    if (uMixerOn == 0) return rgb;
    vec3 c = clamp(rgb, 0.0, 1.0);
    float high = max(c.r, max(c.g, c.b));
    float low = min(c.r, min(c.g, c.b));
    vec3 mixed = mixerColours(c, low, high);
    vec3 off = vec3(0.0);
    if (uMixer[8] == off && uMixer[9] == off && uMixer[10] == off) return mixed;
    float grey = 1.0 - smoothstep(MIXER_GREY.x, MIXER_GREY.y,
                                  (high - low) / (high + MIXER_GREY_FLOOR));
    return mixerNeutrals(mixed, grey);
}
"#;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::edit::render::rgb_luma;

    fn only(colour: MixerColour, hue: f32, saturation: f32, luminance: f32) -> ColourMixer {
        let mut mixer = ColourMixer::default();
        *mixer.get_mut(colour) = Mix {
            hue,
            saturation,
            luminance,
        };
        mixer
    }

    fn close(a: [f32; 3], b: [f32; 3]) -> bool {
        a.iter().zip(b).all(|(a, b)| (a - b).abs() < 0.002)
    }

    const SKY: [f32; 3] = [0.2, 0.2, 0.8];
    const LEAF: [f32; 3] = [0.2, 0.6, 0.2];

    #[test]
    fn a_colour_changes_alone_and_greys_never_do() {
        let blue = only(MixerColour::Blue, 0.0, -1.0, 0.0);
        let grey = blue.apply(SKY);
        assert!(close(grey, [rgb_luma(0.2, 0.2, 0.8); 3]), "{grey:?}");
        assert!(close(blue.apply(LEAF), LEAF));
        for colour in MixerColour::EACH {
            let all = only(colour, 1.0, 1.0, 1.0);
            assert_eq!(all.apply([0.4; 3]), [0.4; 3]);
        }
        assert!(close(ColourMixer::default().apply(SKY), SKY));
    }

    #[test]
    fn a_picked_colour_names_the_range_that_changes_it() {
        assert_eq!(MixerColour::of(SKY), MixerColour::Blue);
        assert_eq!(MixerColour::of(LEAF), MixerColour::Green);
        // Skin, and a red on the magenta side of the wheel's start.
        assert_eq!(MixerColour::of([0.8, 0.6, 0.45]), MixerColour::Orange);
        assert_eq!(MixerColour::of([0.8, 0.1, 0.15]), MixerColour::Red);
        assert_eq!(MixerColour::of([0.5, 0.51, 0.52]), MixerColour::Grey);
        assert_eq!(MixerColour::of([0.97, 0.96, 0.94]), MixerColour::White);
        // Dark navy, brown and green are colours; dark grey and black are not.
        let dark = |levels: [u8; 3]| MixerColour::of(levels.map(|level| f32::from(level) / 255.0));
        assert_eq!(dark([8, 10, 17]), MixerColour::Blue);
        assert_eq!(dark([20, 14, 11]), MixerColour::Orange);
        assert_eq!(dark([10, 16, 10]), MixerColour::Green);
        assert_eq!(dark([30, 31, 33]), MixerColour::Black);
        assert_eq!(dark([2, 3, 4]), MixerColour::Black);
        // Its tracks can be seen, in the same hue, and start from grey.
        let navy = [8.0, 10.0, 17.0].map(|level: f32| level / 255.0);
        let [_, [grey, shown, _], _] = MixerColour::tracks(navy);
        let brighter = TRACK_LEVEL.0 / navy[2];
        assert!(close(shown, navy.map(|value| value * brighter)));
        assert!(ends(grey).1 - ends(grey).0 < 0.002, "{grey:?}");
        let mint = [0.9, 1.0, 0.97];
        let [_, [_, shown, _], _] = MixerColour::tracks(mint);
        assert!(shown[0] < 0.5 && shown[1] < 0.9, "{shown:?}");
        assert_eq!(MixerColour::of(shown), MixerColour::of(mint));
    }

    #[test]
    fn each_slider_does_what_it_says() {
        let orange = only(MixerColour::Red, 1.0, 0.0, 0.0).apply([1.0, 0.0, 0.0]);
        assert!(close(orange, [1.0, 0.5, 0.0]), "red turns to orange");
        let pink = only(MixerColour::Red, -1.0, 0.0, 0.0).apply([1.0, 0.0, 0.0]);
        assert!(close(pink, [1.0, 0.0, 0.5]), "and the other way to pink");
        let vivid = only(MixerColour::Blue, 0.0, 1.0, 0.0).apply(SKY);
        assert!(vivid[2] > SKY[2] && vivid[0] < SKY[0], "{vivid:?}");
        let luma = |c: [f32; 3]| rgb_luma(c[0], c[1], c[2]);
        let light = only(MixerColour::Blue, 0.0, 0.0, 1.0).apply(SKY);
        let dark = only(MixerColour::Blue, 0.0, 0.0, -1.0).apply(SKY);
        assert!(luma(light) > luma(SKY) + 0.1 && luma(dark) < luma(SKY) - 0.1);
        assert!(light[2] > light[0] && dark[2] > dark[0], "still blue");
    }

    #[test]
    fn neutral_ranges_tint_and_light_their_own_tones_only() {
        let luma = |c: [f32; 3]| rgb_luma(c[0], c[1], c[2]);
        let (jacket, wall, shirt) = ([0.08; 3], [0.6; 3], [0.97; 3]);
        // Hue 0 is blue: a black jacket turns navy, as dark as it was.
        let navy = only(MixerColour::Black, 0.0, 1.0, 0.0);
        let dyed = navy.apply(jacket);
        assert!(dyed[2] > dyed[0] + 0.2, "{dyed:?}");
        assert!((luma(dyed) - 0.08).abs() < 0.001, "{dyed:?}");
        let yellow = only(MixerColour::Grey, 1.0, 1.0, 0.0).apply(wall);
        assert!(yellow[0] > yellow[2] + 0.2 && (yellow[0] - yellow[1]).abs() < 0.001);
        for (colour, own) in [
            (MixerColour::Black, jacket),
            (MixerColour::Grey, wall),
            (MixerColour::White, shirt),
        ] {
            assert_eq!(MixerColour::of(own), colour);
            let (light, dark) = (only(colour, 0.0, 0.0, 1.0), only(colour, 0.0, 0.0, -1.0));
            assert!(luma(light.apply(own)) > own[0] + 0.01);
            assert!(luma(dark.apply(own)) < own[0] - 0.01);
            for other in [jacket, wall, shirt, SKY, LEAF, [0.8, 0.6, 0.45]] {
                if other != own {
                    let all = only(colour, 0.5, 1.0, 1.0);
                    assert!(close(all.apply(other), other), "{colour:?} {other:?}");
                }
            }
        }
    }

    /// Walking round the wheel, and from grey to full colour, no two
    /// neighbouring pixels move apart: a gradient stays a gradient.
    #[test]
    fn gradients_stay_smooth_and_in_range() {
        let mut mixer = ColourMixer::default();
        for (i, colour) in MixerColour::EACH.into_iter().enumerate() {
            let sign = if i % 2 == 0 { 1.0 } else { -1.0 };
            *mixer.get_mut(colour) = Mix {
                hue: sign * 0.5,
                saturation: sign,
                luminance: -sign,
            };
        }
        for (colour, hue) in MixerColour::NEUTRALS.into_iter().zip([0.0, 0.6, -0.7]) {
            *mixer.get_mut(colour) = Mix {
                hue,
                saturation: 1.0,
                luminance: 0.4,
            };
        }
        let wheel = |hue: f32, chroma: f32| {
            [0.0, 4.0, 2.0].map(|offset: f32| {
                let at = (hue + offset) % 6.0;
                0.5 + chroma * (((at - 3.0).abs() - 1.0).clamp(0.0, 1.0) - 0.5)
            })
        };
        for (steps, pixel) in [
            (
                6000,
                Box::new(|i: i32| wheel(i as f32 / 1000.0, 0.7)) as Box<dyn Fn(i32) -> [f32; 3]>,
            ),
            (1000, Box::new(|i: i32| wheel(1.5, i as f32 / 1000.0))),
            (1000, Box::new(|i: i32| wheel(4.0, i as f32 / 1000.0))),
            // From near black to white.
            (980, Box::new(|i: i32| [(i + 20) as f32 / 1000.0; 3])),
        ] {
            let mut last = mixer.apply(pixel(0));
            for i in 1..=steps {
                let now = mixer.apply(pixel(i));
                for (a, b) in now.iter().zip(last) {
                    assert!((-0.0001..=1.0001).contains(a), "{now:?}");
                    assert!((a - b).abs() < 0.012, "step {i}: {last:?} {now:?}");
                }
                last = now;
            }
        }
    }

    #[test]
    fn the_stored_form_round_trips_and_bad_text_is_refused() {
        let read = |[colours, neutrals]: [Option<String>; 2]| {
            let mut mixer = ColourMixer::default();
            colours.inspect(|text| mixer.decode_colours(text));
            neutrals.inspect(|text| mixer.decode_neutrals(text));
            mixer
        };
        let aqua = only(MixerColour::Aqua, 0.12, -0.5, 1.0);
        assert!(aqua.encode()[1].is_none(), "as before the neutrals");
        assert_eq!(read(aqua.encode()), aqua);
        let mut both = aqua;
        both.get_mut(MixerColour::White).saturation = 0.3;
        assert_eq!(read(both.encode()), both);
        assert_eq!(ColourMixer::default().encode(), [None, None]);
        let zero = ["0,0,0"; 8].join(";");
        for bad in [
            "",
            "0,0,0",
            &zero.replacen("0,0", "NaN,0", 1),
            &format!("{zero};0,0,0"),
        ] {
            let mut mixer = both;
            mixer.decode_colours(bad);
            assert!(mixer.get(MixerColour::Aqua).is_neutral(), "{bad}");
            assert!(!mixer.get(MixerColour::White).is_neutral(), "{bad}");
        }
    }
}
