//! Colour grading: a tint for the shadows, the midtones and the highlights,
//! chosen as one shape on the colour wheel so that the three go together.
//!
//! A tint changes the colour of a tone, never its brightness. It acts on every
//! pixel of that tone, also a coloured one; the mixer's blacks, greys and
//! whites change only what has no colour of its own.
//!
//! The formula exists twice, as [`Kernel::apply`] for the CPU kernel and as
//! [`glsl`] for the GPU one; keep them the same.

use super::render::rgb_luma;
use super::tone::NEUTRAL_EPSILON;

/// How the three tints lie on the wheel.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Harmony {
    /// "Near": neighbouring colours.
    Analogous,
    /// "Split": the shadows opposite the midtones and highlights.
    SplitComplementary,
    /// "One": one colour, strongest in the highlights.
    Single,
    /// "Triad": evenly spread.
    Triad,
    /// Every tint by itself.
    Free,
}

impl Harmony {
    pub const EACH: [Self; 5] = [
        Self::Analogous,
        Self::SplitComplementary,
        Self::Single,
        Self::Triad,
        Self::Free,
    ];

    fn key(self) -> &'static str {
        match self {
            Self::Analogous => "3",
            Self::SplitComplementary => "y",
            Self::Single => "line",
            Self::Triad => "tri",
            Self::Free => "free",
        }
    }

    /// Degrees from the midtones' colour and share of the strength, for the
    /// shadows, midtones and highlights. The strongest share is 1.
    fn shape(self) -> Option<[(f32, f32); 3]> {
        match self {
            Self::Analogous => Some([(-25.0, 1.0), (0.0, 1.0), (25.0, 1.0)]),
            Self::SplitComplementary => Some([(-165.0, 1.0), (0.0, 0.7), (30.0, 0.8)]),
            Self::Single => Some([(0.0, 0.3), (0.0, 0.62), (0.0, 1.0)]),
            Self::Triad => Some([(-120.0, 1.0), (0.0, 0.67), (120.0, 0.78)]),
            Self::Free => None,
        }
    }

    /// The shape's tints with the midtones at `hue`; `None` for [`Self::Free`].
    pub fn tints(self, hue: f32) -> Option<[Tint; 3]> {
        self.shape().map(|shape| {
            shape.map(|(turn, amount)| Tint {
                hue: (hue + turn).rem_euclid(360.0),
                amount,
            })
        })
    }
}

/// A place on the wheel: `hue` in degrees (red 0, yellow 60, green 120), and
/// `amount` from the centre (0) to the rim (1).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Tint {
    pub hue: f32,
    pub amount: f32,
}

impl Tint {
    /// Right and up from the centre.
    pub fn place(self) -> [f32; 2] {
        let (sin, cos) = self.hue.to_radians().sin_cos();
        [cos * self.amount, sin * self.amount]
    }

    pub fn at([x, y]: [f32; 2]) -> Self {
        Self {
            hue: y.atan2(x).to_degrees().rem_euclid(360.0),
            amount: x.hypot(y).min(1.0),
        }
    }
}

/// Skin: where a grade starts when none is chosen yet.
const FIRST_HUE: f32 = 28.0;
/// The strength of a shape chosen while there is none.
const FIRST_STRENGTH: f32 = 0.25;
/// Nearer to the centre than this, a direction is chance: the hue stays.
const CENTRE: f32 = 0.004;

#[derive(Clone, Copy, Debug)]
pub struct ColourGrading {
    harmony: Harmony,
    /// Shadows, midtones and highlights at full strength.
    tints: [Tint; 3],
    /// `0..=1`, a share of every tint.
    pub strength: f32,
    /// `-1..=1`: more of the photo counts as shadows, or as highlights.
    pub balance: f32,
}

impl Default for ColourGrading {
    fn default() -> Self {
        let harmony = Harmony::SplitComplementary;
        Self {
            harmony,
            tints: harmony.tints(FIRST_HUE).expect("a shape"),
            strength: 0.0,
            balance: 0.0,
        }
    }
}

/// Two grades that change nothing are the same edit, whatever their shape.
impl PartialEq for ColourGrading {
    fn eq(&self, other: &Self) -> bool {
        let values = |grade: &Self| (grade.harmony, grade.tints, grade.strength, grade.balance);
        (self.is_neutral() && other.is_neutral()) || values(self) == values(other)
    }
}

impl ColourGrading {
    /// Three tints by themselves, as they are.
    pub fn free(tints: [Tint; 3], balance: f32) -> Self {
        let mut grade = Self {
            harmony: Harmony::Free,
            balance: balance.clamp(-1.0, 1.0),
            ..Self::default()
        };
        grade.set_free(tints);
        grade
    }

    pub fn is_neutral(&self) -> bool {
        self.shown()
            .iter()
            .all(|tint| tint.amount < NEUTRAL_EPSILON)
    }

    pub fn harmony(&self) -> Harmony {
        self.harmony
    }

    /// The tints as they act: shadows, midtones, highlights.
    pub fn shown(&self) -> [Tint; 3] {
        self.tints.map(|tint| Tint {
            amount: tint.amount * self.strength,
            ..tint
        })
    }

    /// Choose a shape. Each, `Free` too, starts afresh with its own colours:
    /// nothing of the one before it is left.
    pub fn choose(&mut self, harmony: Harmony) {
        let fresh = Self::default();
        *self = Self {
            harmony,
            tints: harmony.tints(FIRST_HUE).unwrap_or(fresh.tints),
            strength: FIRST_STRENGTH,
            ..fresh
        };
    }

    /// [`Self::choose`], or no grading when the shape is already on.
    pub fn toggle(&mut self, harmony: Harmony) {
        if !self.is_neutral() && self.harmony == harmony {
            *self = Self::default();
        } else {
            self.choose(harmony);
        }
    }

    /// Drag tint `index` to a place on the wheel ([`Tint::place`]): a shape
    /// turns and grows as a whole, a free tint moves alone.
    pub fn drag(&mut self, index: usize, place: [f32; 2]) {
        let mut tint = Tint::at(place);
        if tint.amount < CENTRE {
            tint.hue = self.tints[index].hue;
        }
        match self.harmony.shape() {
            Some(shape) => {
                let (turn, share) = shape[index];
                self.tints = self.harmony.tints(tint.hue - turn).expect("a shape");
                self.strength = (tint.amount / share).min(1.0);
            }
            None => {
                let mut tints = self.shown();
                tints[index] = tint;
                self.set_free(tints);
            }
        }
    }

    /// The strongest tint is the strength, so the slider always scales all.
    fn set_free(&mut self, tints: [Tint; 3]) {
        self.strength = tints.iter().fold(0.0, |most, tint| tint.amount.max(most));
        let whole = self.strength.max(NEUTRAL_EPSILON);
        self.tints = tints.map(|tint| Tint {
            amount: tint.amount / whole,
            ..tint
        });
    }

    /// `shape;strength;balance;hue,amount;hue,amount;hue,amount`, or `None`
    /// when it changes nothing.
    pub fn encode(&self) -> Option<String> {
        let tints = self
            .tints
            .map(|tint| format!("{:.2},{:.4}", tint.hue, tint.amount));
        (!self.is_neutral()).then(|| {
            format!(
                "{};{:.4};{:.4};{}",
                self.harmony.key(),
                self.strength,
                self.balance,
                tints.join(";")
            )
        })
    }

    /// Read [`Self::encode`]. Bad text is no grading.
    pub fn decode(text: &str) -> Self {
        Self::read(text).unwrap_or_default()
    }

    fn read(text: &str) -> Option<Self> {
        let number = |text: &str| text.parse::<f32>().ok().filter(|value| value.is_finite());
        let mut parts = text.split(';');
        let key = parts.next()?;
        let harmony = Harmony::EACH.into_iter().find(|h| h.key() == key)?;
        let strength = number(parts.next()?)?.clamp(0.0, 1.0);
        let balance = number(parts.next()?)?.clamp(-1.0, 1.0);
        let mut tints = [Tint::default(); 3];
        for tint in &mut tints {
            let (hue, amount) = parts.next()?.split_once(',')?;
            *tint = Tint {
                hue: number(hue)?.rem_euclid(360.0),
                amount: number(amount)?.clamp(0.0, 1.0),
            };
        }
        parts.next().is_none().then_some(Self {
            harmony,
            tints,
            strength,
            balance,
        })
    }

    /// What the pixel kernels need; `None` when it changes nothing.
    pub fn kernel(&self) -> Option<Kernel> {
        (!self.is_neutral()).then(|| Kernel {
            tints: self.shown().map(|tint| {
                let colour = full_colour(tint.hue);
                let luma = rgb_luma(colour[0], colour[1], colour[2]);
                colour.map(|value| (value - luma) * tint.amount * CHROMA)
            }),
            balance: 2.0_f32.powf(-self.balance),
        })
    }
}

/// A tint's distance from grey at the rim of the wheel.
const CHROMA: f32 = 0.42;
/// Luma over which the shadows end and the highlights begin.
const SHADOW_EDGES: (f32, f32) = (0.10, 0.60);
const HIGHLIGHT_EDGES: (f32, f32) = (0.35, 0.90);
/// Black stays black and white stays white: a tint is whole only this far, as
/// `1 / END_GAIN`, from either.
const END_GAIN: f32 = 5.0;

/// The full colour of a hue in degrees.
pub fn full_colour(hue: f32) -> [f32; 3] {
    [0.0, 4.0, 2.0].map(|offset: f32| {
        let at = (hue / 60.0 + offset).rem_euclid(6.0);
        ((at - 3.0).abs() - 1.0).clamp(0.0, 1.0)
    })
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Kernel {
    /// Added to the shadows, midtones and highlights; each has luma 0.
    pub tints: [[f32; 3]; 3],
    /// Exponent of the luma that decides which tone a pixel is.
    pub balance: f32,
}

impl Kernel {
    /// One pixel, `0..=1` per channel (values outside are clipped first).
    pub fn apply(&self, rgb: [f32; 3]) -> [f32; 3] {
        let c = rgb.map(|value| value.clamp(0.0, 1.0));
        let y = rgb_luma(c[0], c[1], c[2]);
        let parts = tones(y.powf(self.balance));
        let room = (y * END_GAIN).min((1.0 - y) * END_GAIN).clamp(0.0, 1.0);
        let c: [f32; 3] = std::array::from_fn(|i| {
            let tint: f32 = (0..3).map(|tone| self.tints[tone][i] * parts[tone]).sum();
            c[i] + tint * room
        });
        // Where a channel would clip, the pixel gives up some colour instead
        // of changing its brightness.
        let high = c[0].max(c[1]).max(c[2]);
        let low = c[0].min(c[1]).min(c[2]);
        let fits = ((1.0 - y) / (high - y).max(0.0001))
            .min(y / (y - low).max(0.0001))
            .clamp(0.0, 1.0);
        c.map(|value| (y + (value - y) * fits).clamp(0.0, 1.0))
    }
}

/// How much a tone belongs to the shadows, midtones and highlights; together 1.
fn tones(y: f32) -> [f32; 3] {
    let smooth = |(from, to): (f32, f32)| {
        let t = ((y - from) / (to - from)).clamp(0.0, 1.0);
        t * t * (3.0 - 2.0 * t)
    };
    let (shadows, highlights) = (1.0 - smooth(SHADOW_EDGES), smooth(HIGHLIGHT_EDGES));
    [shadows, 1.0 - shadows - highlights, highlights]
}

/// [`Kernel::apply`] for the GPU tone kernel. Needs `luma`.
pub fn glsl() -> String {
    format!(
        "const vec2 GRADE_SHADOWS = vec2({:?}, {:?});\n\
         const vec2 GRADE_HIGHLIGHTS = vec2({:?}, {:?});\n\
         const float GRADE_END_GAIN = {END_GAIN:?};\n{GLSL}",
        SHADOW_EDGES.0, SHADOW_EDGES.1, HIGHLIGHT_EDGES.0, HIGHLIGHT_EDGES.1
    )
}

const GLSL: &str = r#"
uniform int uGradeOn;
uniform vec3 uGradeTints[3];
uniform float uGradeBalance;
float luma(vec3 c);
vec3 colourGraded(vec3 rgb) {
    if (uGradeOn == 0) return rgb;
    vec3 c = clamp(rgb, 0.0, 1.0);
    float y = luma(c);
    float tone = pow(y, uGradeBalance);
    float shadows = 1.0 - smoothstep(GRADE_SHADOWS.x, GRADE_SHADOWS.y, tone);
    float highlights = smoothstep(GRADE_HIGHLIGHTS.x, GRADE_HIGHLIGHTS.y, tone);
    float room = clamp(min(y * GRADE_END_GAIN, (1.0 - y) * GRADE_END_GAIN), 0.0, 1.0);
    c += (uGradeTints[0] * shadows + uGradeTints[1] * (1.0 - shadows - highlights)
          + uGradeTints[2] * highlights) * room;
    float high = max(c.r, max(c.g, c.b));
    float low = min(c.r, min(c.g, c.b));
    float fits = clamp(min((1.0 - y) / max(high - y, 0.0001),
                           y / max(y - low, 0.0001)), 0.0, 1.0);
    return clamp(vec3(y) + (c - vec3(y)) * fits, 0.0, 1.0);
}
"#;

#[cfg(test)]
mod tests {
    use super::*;

    fn luma(c: [f32; 3]) -> f32 {
        rgb_luma(c[0], c[1], c[2])
    }

    #[test]
    fn a_grade_colours_each_tone_and_never_its_brightness() {
        // Shadows blue, midtones red, highlights yellow.
        let tints = [240.0, 0.0, 60.0].map(|hue| Tint { hue, amount: 1.0 });
        let kernel = ColourGrading::free(tints, 0.0).kernel().unwrap();
        let [r, g, b] = kernel.apply([0.1; 3]);
        assert!(b > r && r >= g, "shadows are blue: {r} {g} {b}");
        let [r, g, b] = kernel.apply([0.45; 3]);
        assert!(r > g && r > b, "midtones are red: {r} {g} {b}");
        let [r, g, b] = kernel.apply([0.85; 3]);
        assert!(r > b && g > b, "highlights are yellow: {r} {g} {b}");
        assert_eq!(kernel.apply([0.0; 3]), [0.0; 3]);
        assert_eq!(kernel.apply([1.0; 3]), [1.0; 3]);
        // Skin, a strong dress and a ramp, at every balance.
        for balance in [-1.0, 0.0, 1.0] {
            let kernel = ColourGrading::free(tints, balance).kernel().unwrap();
            for level in 0..=20 {
                for colour in [[1.0; 3], [1.0, 0.72, 0.6], [0.6, 0.0, 0.7]] {
                    let before = colour.map(|value| value * level as f32 / 20.0);
                    let after = kernel.apply(before);
                    assert!((luma(after) - luma(before)).abs() < 0.001, "{before:?}");
                }
            }
        }
    }

    #[test]
    fn a_shape_turns_and_grows_as_a_whole_and_free_tints_move_alone() {
        let mut grade = ColourGrading::default();
        assert!(grade.is_neutral());
        grade.choose(Harmony::Triad);
        assert!(!grade.is_neutral(), "choosing a shape shows it");
        // The shadows to the top, half way out.
        grade.drag(0, [0.0, 0.5]);
        let hues = grade.shown().map(|tint| tint.hue.round());
        assert_eq!(hues, [90.0, 210.0, 330.0]);
        assert!((grade.strength - 0.5).abs() < 0.001);
        // Through the centre: the direction there is chance.
        grade.drag(0, [0.0, 0.0]);
        assert!(grade.is_neutral());
        grade.drag(0, [0.0, 0.5]);
        assert_eq!(grade.shown().map(|tint| tint.hue.round()), hues);

        grade.choose(Harmony::Free);
        let before = grade.shown();
        grade.drag(2, [0.8, 0.0]);
        let after = grade.shown();
        for i in 0..2 {
            assert!((after[i].amount - before[i].amount).abs() < 0.001);
            assert_eq!(after[i].hue, before[i].hue);
        }
        assert!((after[2].amount - 0.8).abs() < 0.001 && after[2].hue == 0.0);
        assert!((grade.strength - 0.8).abs() < 0.001);

        // Whatever was changed before, a shape always starts the same.
        for harmony in Harmony::EACH {
            let mut fresh = ColourGrading::default();
            fresh.choose(harmony);
            let mut next = grade;
            next.balance = 0.5;
            next.choose(harmony);
            assert_eq!(next, fresh);
        }
    }

    #[test]
    fn a_grade_is_stored_only_when_on_and_bad_text_is_none() {
        assert_eq!(ColourGrading::default().encode(), None);
        for harmony in Harmony::EACH {
            let mut grade = ColourGrading::default();
            grade.choose(harmony);
            grade.balance = -0.25;
            assert_eq!(ColourGrading::decode(&grade.encode().unwrap()), grade);
        }
        for text in [
            "",
            "y",
            "y;0.5;0;1,1;2,1",
            "y;NaN;0;1,1;2,1;3,1",
            "z;1;0;1,1;2,1;3,1",
        ] {
            assert!(ColourGrading::decode(text).is_neutral(), "{text}");
        }
    }
}
