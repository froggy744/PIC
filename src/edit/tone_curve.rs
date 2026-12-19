//! Tone curves: the photographer's own mapping from input to output level
//! (#307). Each colour has its own curve, and a shared one then acts on all
//! three alike; both after the Contrast slider and before the B&W/Sepia look.
//!
//! This module owns the points, their ordering rules, the interpolation and
//! the stored form. The CPU tone kernel evaluates [`CurveKernel::apply`]; the
//! GPU kernel gets the same nodes as uniforms and evaluates the same formula
//! ([`GLSL`]), so neither side needs a lookup table that could round
//! differently.

/// Most points a curve can hold, both ends included. Also the size of the
/// shader's uniform array.
pub const MAX_POINTS: usize = 10;
/// Neighbouring points stay at least this far apart, so every segment has a
/// finite slope.
pub const MIN_GAP: f32 = 0.02;
const EPSILON: f32 = 0.0001;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct CurvePoint {
    pub x: f32,
    pub y: f32,
}

/// Points sorted by `x`, each in `0..=1`, at least two. The first and last
/// are the ends: they move but cannot be removed, and the curve is level
/// outside them.
#[derive(Clone, Copy, Debug)]
pub struct ToneCurve {
    points: [CurvePoint; MAX_POINTS],
    len: usize,
}

impl PartialEq for ToneCurve {
    fn eq(&self, other: &Self) -> bool {
        self.points() == other.points()
    }
}

impl Default for ToneCurve {
    fn default() -> Self {
        let mut points = [CurvePoint::default(); MAX_POINTS];
        points[1] = CurvePoint { x: 1.0, y: 1.0 };
        Self { points, len: 2 }
    }
}

/// Values are kept as they are stored (four decimals), so a reopened photo
/// renders exactly as it was edited.
fn stored(value: f32) -> f32 {
    (value.clamp(0.0, 1.0) * 10_000.0).round() / 10_000.0
}

impl ToneCurve {
    pub fn points(&self) -> &[CurvePoint] {
        &self.points[..self.len]
    }

    /// The curve changes no pixel: every point lies on the diagonal and the
    /// ends reach black and white.
    pub fn is_identity(&self) -> bool {
        let points = self.points();
        points.iter().all(|p| (p.x - p.y).abs() < EPSILON)
            && points[0].x < EPSILON
            && points[points.len() - 1].x > 1.0 - EPSILON
    }

    /// The level the curve gives `x`.
    pub fn eval(&self, x: f32) -> f32 {
        self.nodes().eval(x)
    }

    /// Add a point on the curve at `x`, so adding alone hardly changes the
    /// photo. Returns its index; `None` when the curve is full or `x` is too
    /// close to another point.
    pub fn insert(&mut self, x: f32) -> Option<usize> {
        let x = stored(x);
        if self.len == MAX_POINTS || self.points().iter().any(|p| (p.x - x).abs() < MIN_GAP) {
            return None;
        }
        let y = stored(self.eval(x));
        let index = self.points().partition_point(|p| p.x < x);
        self.points.copy_within(index..self.len, index + 1);
        self.points[index] = CurvePoint { x, y };
        self.len += 1;
        Some(index)
    }

    /// Move a point, kept between its neighbours. An index the curve no
    /// longer has (Undo during a drag) is ignored.
    pub fn move_to(&mut self, index: usize, x: f32, y: f32) {
        if index >= self.len {
            return;
        }
        let low = if index == 0 {
            0.0
        } else {
            self.points[index - 1].x + MIN_GAP
        };
        let high = if index + 1 == self.len {
            1.0
        } else {
            self.points[index + 1].x - MIN_GAP
        };
        self.points[index] = CurvePoint {
            x: stored(x.min(high).max(low)),
            y: stored(y),
        };
    }

    /// Remove a point; an end goes back to its own corner instead.
    pub fn remove(&mut self, index: usize) {
        if index >= self.len {
            return;
        }
        if index == 0 {
            self.points[0] = CurvePoint { x: 0.0, y: 0.0 };
        } else if index + 1 == self.len {
            self.points[index] = CurvePoint { x: 1.0, y: 1.0 };
        } else {
            self.points.copy_within(index + 1..self.len, index);
            self.len -= 1;
        }
    }

    /// `x,y;x,y;…`, for the stored recipe.
    pub fn encode(&self) -> String {
        self.points()
            .iter()
            .map(|p| format!("{:.4},{:.4}", p.x, p.y))
            .collect::<Vec<_>>()
            .join(";")
    }

    /// The inverse of [`Self::encode`]; `None` for anything that breaks the
    /// rules above.
    pub fn decode(value: &str) -> Option<Self> {
        let mut curve = Self::default();
        curve.len = 0;
        for part in value.split(';') {
            let (x, y) = part.split_once(',')?;
            let (x, y) = (x.parse::<f32>().ok()?, y.parse::<f32>().ok()?);
            if curve.len == MAX_POINTS || !x.is_finite() || !y.is_finite() {
                return None;
            }
            let point = CurvePoint {
                x: stored(x),
                y: stored(y),
            };
            // Half a gap: stored values are rounded.
            if curve
                .points()
                .last()
                .is_some_and(|last| point.x - last.x < MIN_GAP * 0.5)
            {
                return None;
            }
            curve.points[curve.len] = point;
            curve.len += 1;
        }
        (curve.len >= 2).then_some(curve)
    }

    /// The points with the slope at each, ready to evaluate. The slopes are
    /// the monotone cubic ones (Fritsch-Butland): between two points the
    /// curve never goes above or below them, so it cannot ring or clip.
    pub fn nodes(&self) -> CurveNodes {
        let points = self.points();
        let last = points.len() - 1;
        let gap = |i: usize| points[i + 1].x - points[i].x;
        let rise = |i: usize| (points[i + 1].y - points[i].y) / gap(i);
        // One-sided three-point slope at an end, limited to stay monotone.
        let end = |near: usize, next: usize| {
            let (h0, h1, d0, d1) = (gap(near), gap(next), rise(near), rise(next));
            let slope = ((2.0 * h0 + h1) * d0 - h0 * d1) / (h0 + h1);
            if slope * d0 <= 0.0 {
                0.0
            } else if d0 * d1 <= 0.0 && slope.abs() > 3.0 * d0.abs() {
                3.0 * d0
            } else {
                slope
            }
        };
        let mut nodes = [[0.0; 3]; MAX_POINTS];
        for (i, point) in points.iter().enumerate() {
            let slope = if last == 1 {
                rise(0)
            } else if i == 0 {
                end(0, 1)
            } else if i == last {
                end(last - 1, last - 2)
            } else {
                let (before, after) = (rise(i - 1), rise(i));
                if before * after <= 0.0 {
                    0.0
                } else {
                    let w1 = 2.0 * gap(i) + gap(i - 1);
                    let w2 = gap(i) + 2.0 * gap(i - 1);
                    (w1 + w2) / (w1 / before + w2 / after)
                }
            };
            nodes[i] = [point.x, point.y, slope];
        }
        CurveNodes {
            nodes,
            len: self.len,
        }
    }
}

/// A curve prepared for per-pixel use: `[x, y, slope]` per point.
#[derive(Clone, Copy, Debug)]
pub struct CurveNodes {
    nodes: [[f32; 3]; MAX_POINTS],
    len: usize,
}

impl CurveNodes {
    pub fn as_slice(&self) -> &[[f32; 3]] {
        &self.nodes[..self.len]
    }

    /// Keep [`GLSL`]'s `toneCurve` the same formula.
    pub fn eval(&self, value: f32) -> f32 {
        let x = value.clamp(0.0, 1.0);
        let nodes = self.as_slice();
        if x <= nodes[0][0] {
            return nodes[0][1];
        }
        for pair in nodes.windows(2) {
            let ([x0, y0, m0], [x1, y1, m1]) = (pair[0], pair[1]);
            if x <= x1 {
                let h = x1 - x0;
                let t = (x - x0) / h;
                let s = 1.0 - t;
                let y = s * s * ((1.0 + 2.0 * t) * y0 + t * h * m0)
                    + t * t * ((3.0 - 2.0 * t) * y1 - s * h * m1);
                return y.clamp(0.0, 1.0);
            }
        }
        nodes[nodes.len() - 1][1]
    }
}

/// Which colours a curve acts on.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CurveChannel {
    #[default]
    All,
    Red,
    Green,
    Blue,
}

impl CurveChannel {
    /// In storage and uniform order.
    pub const EACH: [Self; 4] = [Self::All, Self::Red, Self::Green, Self::Blue];

    /// The recipe key its curve is stored under.
    pub fn key(self) -> &'static str {
        match self {
            Self::All => "curve",
            Self::Red => "curver",
            Self::Green => "curveg",
            Self::Blue => "curveb",
        }
    }
}

/// A recipe's four curves.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ToneCurves([ToneCurve; 4]);

impl ToneCurves {
    pub fn get(&self, channel: CurveChannel) -> &ToneCurve {
        &self.0[channel as usize]
    }

    pub fn get_mut(&mut self, channel: CurveChannel) -> &mut ToneCurve {
        &mut self.0[channel as usize]
    }

    pub fn is_identity(&self) -> bool {
        self.0.iter().all(ToneCurve::is_identity)
    }

    /// Ready to render; `None` when no curve changes anything.
    pub fn kernel(&self) -> Option<CurveKernel> {
        (!self.is_identity()).then(|| {
            CurveKernel(
                self.0
                    .map(|curve| (!curve.is_identity()).then(|| curve.nodes())),
            )
        })
    }
}

/// The curves that change something, in [`CurveChannel::EACH`] order.
#[derive(Clone, Copy, Debug)]
pub struct CurveKernel([Option<CurveNodes>; 4]);

impl CurveKernel {
    /// Each colour through its own curve, then through the shared one. Keep
    /// [`GLSL`]'s `toneCurves` the same.
    pub fn apply(&self, rgb: [f32; 3]) -> [f32; 3] {
        let [all, colours @ ..] = &self.0;
        let through = |curve: &Option<CurveNodes>, value| match curve {
            Some(curve) => curve.eval(value),
            None => value,
        };
        std::array::from_fn(|i| through(all, through(&colours[i], rgb[i])))
    }

    /// Uniform values: the points in use per curve (0: no curve), and
    /// [`MAX_POINTS`] nodes for each.
    pub fn uniforms(&self) -> ([i32; 4], [[f32; 3]; 4 * MAX_POINTS]) {
        let mut counts = [0; 4];
        let mut nodes = [[0.0; 3]; 4 * MAX_POINTS];
        for (i, curve) in self.0.iter().enumerate() {
            if let Some(curve) = curve {
                counts[i] = curve.len as i32;
                nodes[i * MAX_POINTS..][..MAX_POINTS].copy_from_slice(&curve.nodes);
            }
        }
        (counts, nodes)
    }
}

/// [`CurveKernel::apply`] for the GPU tone kernel. Needs `TONE_CURVE_MAX`.
pub const GLSL: &str = r#"
uniform int uCurveCount[4];
uniform vec3 uCurve[4 * TONE_CURVE_MAX];
float toneCurve(int curve, float value) {
    int count = uCurveCount[curve];
    if (count == 0) return value;
    int first = curve * TONE_CURVE_MAX;
    float x = clamp(value, 0.0, 1.0);
    if (x <= uCurve[first].x) return uCurve[first].y;
    for (int i = first + 1; i < first + count; i++) {
        vec3 a = uCurve[i - 1];
        vec3 b = uCurve[i];
        if (x <= b.x) {
            float h = b.x - a.x;
            float t = (x - a.x) / h;
            float s = 1.0 - t;
            float y = s * s * ((1.0 + 2.0 * t) * a.y + t * h * a.z)
                    + t * t * ((3.0 - 2.0 * t) * b.y - s * h * b.z);
            return clamp(y, 0.0, 1.0);
        }
    }
    return uCurve[first + count - 1].y;
}
vec3 toneCurves(vec3 c) {
    return vec3(toneCurve(0, toneCurve(1, c.r)),
                toneCurve(0, toneCurve(2, c.g)),
                toneCurve(0, toneCurve(3, c.b)));
}
"#;

#[cfg(test)]
mod tests {
    use super::*;

    fn curve(points: &[(f32, f32)]) -> ToneCurve {
        let text: Vec<String> = points.iter().map(|(x, y)| format!("{x},{y}")).collect();
        ToneCurve::decode(&text.join(";")).expect("valid test curve")
    }

    #[test]
    fn points_on_the_diagonal_change_nothing() {
        let mut curve = ToneCurve::default();
        assert!(curve.is_identity());
        curve.insert(0.3).unwrap();
        curve.insert(0.7).unwrap();
        assert!(curve.is_identity());
        for step in 0..=255 {
            let x = step as f32 / 255.0;
            assert!((curve.eval(x) - x).abs() < 1e-5, "{x}");
        }
        curve.move_to(0, 0.1, 0.1);
        assert!(!curve.is_identity(), "a moved black point clips shadows");
    }

    #[test]
    fn the_curve_meets_its_points_and_never_overshoots_between_them() {
        let points = [(0.1, 0.0), (0.3, 0.05), (0.35, 0.8), (0.6, 0.8), (0.9, 1.0)];
        let curve = curve(&points);
        for (x, y) in points {
            assert!((curve.eval(x) - y).abs() < 1e-5);
        }
        assert_eq!((curve.eval(0.0), curve.eval(1.0)), (0.0, 1.0));
        let mut last = 0.0;
        for step in 0..=1000 {
            let y = curve.eval(step as f32 / 1000.0);
            assert!(y >= last - 1e-5, "rising points give a rising curve");
            last = y;
        }
    }

    #[test]
    fn a_moved_point_stays_between_its_neighbours() {
        let mut curve = ToneCurve::default();
        let first = curve.insert(0.3).unwrap();
        let second = curve.insert(0.6).unwrap();
        curve.move_to(first, 0.9, 2.0);
        let points = curve.points();
        assert!((points[first].x - (points[second].x - MIN_GAP)).abs() < 1e-3);
        assert_eq!(points[first].y, 1.0);
        curve.move_to(9, 0.5, 0.5); // gone after an Undo
        assert_eq!(curve.points().len(), 4);
    }

    #[test]
    fn ends_return_to_their_corner_and_inner_points_go() {
        let mut curve = curve(&[(0.2, 0.1), (0.5, 0.7), (0.8, 0.9)]);
        curve.remove(1);
        assert_eq!(curve.points().len(), 2);
        curve.remove(0);
        curve.remove(1);
        assert_eq!(curve, ToneCurve::default());
    }

    #[test]
    fn a_full_curve_or_a_crowded_spot_takes_no_point() {
        let mut curve = ToneCurve::default();
        assert_eq!(curve.insert(0.01), None);
        for i in 1..=8 {
            assert!(curve.insert(i as f32 / 10.0).is_some());
        }
        assert_eq!(curve.insert(0.95), None);
    }

    #[test]
    fn the_stored_form_round_trips_and_bad_text_is_refused() {
        let mut edited = ToneCurve::default();
        edited.insert(1.0 / 3.0).unwrap();
        edited.move_to(1, 1.0 / 3.0, 0.123_456);
        assert_eq!(ToneCurve::decode(&edited.encode()), Some(edited));
        for bad in ["", "0,0", "0,0;x,1", "0.5,0;0.5,1", "1,1;0,0", "0,0;NaN,1"] {
            assert_eq!(ToneCurve::decode(bad), None, "{bad}");
        }
    }
}
