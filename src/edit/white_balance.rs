//! White balance from a spot that should be grey: which Warmth and Tint make
//! it neutral.
//!
//! A RAW applies these sliders to the sensor data and other photos to the
//! finished colours, so there is no one formula. [`neutralise`] asks the real
//! pipeline what the spot looks like at a few settings and closes in.

/// Close enough: under one level of 255 in the midtones.
const TOLERANCE: f32 = 0.003;
const MAX_STEPS: usize = 6;
/// The slider change that shows how the spot reacts.
const PROBE: f32 = 0.2;

/// Why a spot of this colour says nothing about the light, if so.
pub fn unusable(rgb: [f32; 3]) -> Option<&'static str> {
    if rgb.iter().any(|&level| level > 0.98) {
        // A clipped channel is not what the light was.
        Some("Too bright")
    } else if rgb.iter().any(|&level| level < 0.02) {
        Some("Too dark")
    } else {
        None
    }
}

/// How far from grey, for tests.
#[cfg(test)]
pub fn distance(rgb: [f32; 3]) -> f32 {
    let [warmth, tint] = cast(rgb);
    warmth.abs() + tint.abs()
}

/// How far from grey: red against blue (Warmth), and green against both
/// (Tint).
fn cast(rgb: [f32; 3]) -> [f32; 2] {
    let [r, g, b] = rgb.map(|level| level.max(0.001).ln());
    [r - b, g - (r + b) / 2.0]
}

/// Warmth and Tint, each `-1..=1`, at which the spot is grey, or as near as
/// the sliders reach. `measure` gives the spot's colour at a Warmth and Tint;
/// `None` when it cannot.
pub fn neutralise(mut measure: impl FnMut(f32, f32) -> Option<[f32; 3]>) -> Option<(f32, f32)> {
    let mut spot = |at: [f32; 2]| measure(at[0], at[1]).map(cast);
    let mut at = [0.0f32; 2];
    let mut now = spot(at)?;
    let (warm, tinted) = (spot([PROBE, 0.0])?, spot([0.0, PROBE])?);
    // What one unit of each slider does to the cast.
    let mut slope = [0, 1].map(|i| [(warm[i] - now[i]) / PROBE, (tinted[i] - now[i]) / PROBE]);
    let size = |cast: [f32; 2]| cast[0].abs() + cast[1].abs();
    let mut best = (size(now), at);
    for _ in 0..MAX_STEPS {
        if best.0 < TOLERANCE {
            break;
        }
        let [[a, b], [c, d]] = slope;
        let det = a * d - b * c;
        if det.abs() < 1e-4 || a.abs() < 1e-3 || d.abs() < 1e-3 {
            break;
        }
        let warmth = (at[0] + (b * now[1] - d * now[0]) / det).clamp(-1.0, 1.0);
        // Where one slider stops at its end, the other still does its part.
        let tint = (at[1] - (now[1] + c * (warmth - at[0])) / d).clamp(-1.0, 1.0);
        let warmth = (at[0] - (now[0] + b * (tint - at[1])) / a).clamp(-1.0, 1.0);
        let moved = [warmth - at[0], tint - at[1]];
        let length = moved[0] * moved[0] + moved[1] * moved[1];
        if length < 1e-7 {
            break;
        }
        at = [warmth, tint];
        let next = spot(at)?;
        // Correct the slopes by what this step really did (Broyden).
        for i in 0..2 {
            let expected = slope[i][0] * moved[0] + slope[i][1] * moved[1];
            let miss = (next[i] - now[i] - expected) / length;
            slope[i][0] += miss * moved[0];
            slope[i][1] += miss * moved[1];
        }
        now = next;
        if size(now) < best.0 {
            best = (size(now), at);
        }
    }
    // As the panel shows them.
    let [warmth, tint] = best.1.map(|value| (value * 100.0).round() / 100.0);
    Some((warmth, tint))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A light with this cast, corrected in a curved way like a RAW's.
    fn photo(red: f32, blue: f32) -> impl Fn(f32, f32) -> Option<[f32; 3]> {
        move |warmth, tint| {
            let r = 0.4 * red * (0.45 * warmth + 0.1 * tint).exp();
            let g = 0.4 * (-0.2 * tint + 0.05 * warmth * warmth).exp();
            let b = 0.4 * blue * (-0.5 * warmth + 0.12 * tint).exp();
            Some([r, g, b].map(|v| v.powf(0.8)))
        }
    }

    #[test]
    fn a_cast_is_removed() {
        for (red, blue) in [(1.0, 1.0), (1.2, 0.8), (0.85, 1.15), (1.1, 1.1)] {
            let measure = photo(red, blue);
            let (warmth, tint) = neutralise(&measure).unwrap();
            let [r, g, b] = measure(warmth, tint).unwrap();
            let spread = r.max(g).max(b) - r.min(g).min(b);
            assert!(
                spread < 0.006,
                "{red} {blue}: {warmth} {tint} leaves {spread}"
            );
        }
    }

    #[test]
    fn a_cast_beyond_the_sliders_goes_to_their_end() {
        // Too warm; too green (only Tint ends, Warmth still does its part).
        for (red, blue) in [(4.0, 0.3), (0.35, 0.3), (2.5, 3.0)] {
            let measure = photo(red, blue);
            let (warmth, tint) = neutralise(&measure).unwrap();
            assert!(warmth.abs() == 1.0 || tint.abs() == 1.0, "{warmth} {tint}");
            let left = distance(measure(warmth, tint).unwrap());
            for (dw, dt) in [(0.1, 0.0), (-0.1, 0.0), (0.0, 0.1), (0.0, -0.1)] {
                let (w, t) = (warmth + dw, tint + dt);
                if w.abs() <= 1.0 && t.abs() <= 1.0 {
                    let other = distance(measure(w, t).unwrap());
                    assert!(other > left - 0.01, "{red} {blue}: {w} {t} is nearer");
                }
            }
        }
        assert_eq!(neutralise(|_, _| None), None);
    }

    #[test]
    fn clipped_and_black_spots_are_refused() {
        assert_eq!(unusable([1.0, 0.9, 0.8]), Some("Too bright"));
        assert_eq!(unusable([0.05, 0.03, 0.01]), Some("Too dark"));
        assert_eq!(unusable([0.6, 0.5, 0.4]), None);
    }
}
