//! Colour mixer: hue, saturation and luminance for eight ranges of colour.
//!
//! Each range has a centre on the colour wheel. A pixel between two centres
//! takes a smooth blend of both ranges' values, so neighbouring colours never
//! split. Greys have no hue and stay as they are.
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
}

impl MixerColour {
    /// The range that changes `rgb` the most, `None` for a grey.
    pub fn of(rgb: [f32; 3]) -> Option<Self> {
        let c = rgb.map(|value| value.clamp(0.0, 1.0));
        let (low, high) = ends(c);
        let chroma = high - low;
        let grey = (high * GREY_SHARE).clamp(GREY_FLOOR, GREY_CHROMA);
        if chroma < grey {
            return None;
        }
        let (range, t) = range_of(hue_of(c, high, chroma));
        Some(Self::EACH[(range + usize::from(t >= 0.5)) % 8])
    }

    /// What to call a colour that has no range.
    pub fn grey_name(rgb: [f32; 3]) -> &'static str {
        let (low, high) = ends(rgb);
        if high < 0.15 {
            "Black"
        } else if low > 0.9 {
            "White"
        } else {
            "Grey"
        }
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
            ColourMixer([mix; 8]).apply(c)
        };
        [
            [changed(-1.0, 0.0), c, changed(1.0, 0.0)],
            [changed(0.0, -1.0), c, changed(0.0, 1.0)],
            [c.map(|v| v * 0.2), c, c.map(|v| v + (1.0 - v) * 0.8)],
        ]
    }

    /// In storage and uniform order.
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

/// [`MixerColour::of`] calls anything closer to grey than this grey: its hue
/// is mostly noise.
const GREY_CHROMA: f32 = 0.04;
/// In the dark all differences are small, so there it is this share of the
/// strongest channel, down to three levels of 255.
const GREY_SHARE: f32 = 0.15;
const GREY_FLOOR: f32 = 0.0118;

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

/// Hue, saturation and luminance of one range, each `-1..=1`.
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
pub struct ColourMixer([Mix; 8]);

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

    /// `hue,saturation,luminance` of each colour, separated by `;`.
    pub fn encode(&self) -> String {
        let colours = self.0.map(|mix| {
            let [hue, saturation, luminance] = mix.values();
            format!("{hue:.4},{saturation:.4},{luminance:.4}")
        });
        colours.join(";")
    }

    pub fn decode(value: &str) -> Option<Self> {
        let mut colours = value.split(';');
        let mut mixer = Self::default();
        for mix in &mut mixer.0 {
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
        colours.next().is_none().then_some(mixer)
    }

    /// One pixel, `0..=1` per channel (values outside are clipped first).
    pub fn apply(&self, rgb: [f32; 3]) -> [f32; 3] {
        let c = rgb.map(|value| value.clamp(0.0, 1.0));
        let (low, high) = ends(c);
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
        let part = |offset: f32| {
            let at = (hue + offset + 6.0) % 6.0;
            low + chroma * ((at - 3.0).abs() - 1.0).clamp(0.0, 1.0)
        };
        let mut c = [part(0.0), part(4.0), part(2.0)];

        // Saturation: away from grey, only as far as no colour clips, which
        // would change the hue again.
        let y = super::render::rgb_luma(c[0], c[1], c[2]);
        let mut factor = 1.0 + saturation;
        if factor > 1.0 {
            let room = ((1.0 - y) / (high - y).max(0.0001)).min(y / (y - low).max(0.0001));
            factor = factor.min(room.max(1.0));
        }
        c = c.map(|value| y + (value - y) * factor);

        // Luminance: a shared gain, then towards white where that would clip.
        let weight = (chroma / FULL_CHROMA).min(1.0);
        let target = y
            .max(0.0001)
            .powf(2.0_f32.powf(-luminance * weight * LUMINANCE_GAIN));
        let high = c[0].max(c[1]).max(c[2]).max(0.0001);
        let gain = (target / y.max(0.0001)).min((1.0 / high).max(1.0));
        let lit = y * gain;
        let white = ((target - lit) / (1.0 - lit).max(0.0001)).clamp(0.0, 1.0);
        c.map(|value| {
            let value = value * gain;
            value + (1.0 - value) * white
        })
    }

    /// The values of `uMixer`, one vector per colour.
    pub fn uniforms(&self) -> [[f32; 3]; 8] {
        self.0.map(Mix::values)
    }
}

/// [`ColourMixer::apply`] for the GPU tone kernel. Needs `luma`.
pub fn glsl() -> String {
    let centres = CENTRES.map(|centre| format!("{centre:?}")).join(", ");
    format!(
        "const float MIXER_CENTRES[9] = float[9]({centres});\n\
         const float MIXER_HUE_RANGE = {HUE_RANGE:?};\n\
         const float MIXER_LUMINANCE_GAIN = {LUMINANCE_GAIN:?};\n\
         const float MIXER_FULL_CHROMA = {FULL_CHROMA:?};\n{GLSL}"
    )
}

const GLSL: &str = r#"
uniform int uMixerOn;
uniform vec3 uMixer[8];
float luma(vec3 c);
float mixerPart(float hue, float low, float chroma) {
    return low + chroma * clamp(abs(mod(hue + 6.0, 6.0) - 3.0) - 1.0, 0.0, 1.0);
}
vec3 colourMixed(vec3 rgb) {
    if (uMixerOn == 0) return rgb;
    vec3 c = clamp(rgb, 0.0, 1.0);
    float high = max(c.r, max(c.g, c.b));
    float low = min(c.r, min(c.g, c.b));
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
    hue += change.x * MIXER_HUE_RANGE;
    c = vec3(mixerPart(hue, low, chroma),
             mixerPart(hue + 4.0, low, chroma),
             mixerPart(hue + 2.0, low, chroma));
    float y = luma(c);
    float factor = 1.0 + change.y;
    if (factor > 1.0) {
        float room = min((1.0 - y) / max(high - y, 0.0001), y / max(y - low, 0.0001));
        factor = min(factor, max(room, 1.0));
    }
    c = vec3(y) + (c - vec3(y)) * factor;
    float weight = min(chroma / MIXER_FULL_CHROMA, 1.0);
    float target = pow(max(y, 0.0001), pow(2.0, -change.z * weight * MIXER_LUMINANCE_GAIN));
    high = max(max(c.r, max(c.g, c.b)), 0.0001);
    float gain = min(target / max(y, 0.0001), max(1.0 / high, 1.0));
    float lit = y * gain;
    float white = clamp((target - lit) / max(1.0 - lit, 0.0001), 0.0, 1.0);
    c *= gain;
    return c + (vec3(1.0) - c) * white;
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
        assert_eq!(MixerColour::of(SKY), Some(MixerColour::Blue));
        assert_eq!(MixerColour::of(LEAF), Some(MixerColour::Green));
        // Skin, and a red on the magenta side of the wheel's start.
        assert_eq!(MixerColour::of([0.8, 0.6, 0.45]), Some(MixerColour::Orange));
        assert_eq!(MixerColour::of([0.8, 0.1, 0.15]), Some(MixerColour::Red));
        assert_eq!(MixerColour::of([0.5, 0.51, 0.52]), None, "grey");
        // Dark navy, brown and green are colours; dark grey and black are not.
        let dark = |levels: [u8; 3]| MixerColour::of(levels.map(|level| f32::from(level) / 255.0));
        assert_eq!(dark([8, 10, 17]), Some(MixerColour::Blue));
        assert_eq!(dark([20, 14, 11]), Some(MixerColour::Orange));
        assert_eq!(dark([10, 16, 10]), Some(MixerColour::Green));
        assert_eq!(dark([30, 31, 33]), None);
        assert_eq!(dark([2, 3, 4]), None);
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
        let mixer = only(MixerColour::Aqua, 0.12, -0.5, 1.0);
        assert_eq!(ColourMixer::decode(&mixer.encode()), Some(mixer));
        let zero = ["0,0,0"; 8].join(";");
        assert_eq!(ColourMixer::decode(&zero), Some(ColourMixer::default()));
        for bad in [
            "",
            "0,0,0",
            &zero.replacen("0,0", "NaN,0", 1),
            &format!("{zero};0,0,0"),
        ] {
            assert_eq!(ColourMixer::decode(bad), None, "{bad}");
        }
    }
}
