//! White balance from something that should be grey: which Warmth and Tint
//! make it neutral. Pick has the user click it; Auto ([`automatic`]) looks for
//! it in the photo.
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

/// What Auto finds.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Automatic {
    /// Warmth and Tint.
    Found(f32, f32),
    /// Nothing in the photo is grey enough to go by.
    NothingGrey,
}

/// Warmth and Tint from the parts of the photo that are grey in its light.
/// `render` gives the photo at a Warmth and Tint; `None` when it cannot.
pub fn automatic(
    mut render: impl FnMut(f32, f32) -> Option<image::RgbaImage>,
) -> Option<Automatic> {
    let photo = render(0.0, 0.0)?;
    let Some(greys) = Greys::of(&photo) else {
        return Some(Automatic::NothingGrey);
    };
    let (warmth, tint) = neutralise(|warmth, tint| match (warmth, tint) {
        (0.0, 0.0) => Some(greys.colour(&photo)),
        _ => Some(greys.colour(&render(warmth, tint)?)),
    })?;
    Some(Automatic::Found(warmth, tint))
}

/// The pixels that are grey in the photo's light, each with how much it
/// counts.
///
/// Greys gather round one [`cast`], whatever the light. So do sand, sky and
/// blossom, and those are the photo's own colours. What tells them apart is
/// how likely such a light is, and that a few greys near neutral say more
/// than many pixels far from it. The numbers come from real portraits,
/// parties, sport and landscapes (2026-12-30), some with a cast added.
struct Greys(Vec<(usize, f32)>);

impl Greys {
    /// How far the casts of greys in one light lie apart.
    const SPREAD: f32 = 0.035;
    /// Lights as far off as this are unlikely. Lamps are warm and some are
    /// green; much blue is sky or sea, and pink is hardly ever a light.
    const WARM: f32 = 0.25;
    const COLD: f32 = 0.18;
    const GREEN: f32 = 0.10;
    const PINK: f32 = 0.025;
    /// With this share of the photo, more pixels hardly make it surer.
    const SURE: f32 = 0.01;
    /// With less than this share there is nothing to go by.
    const ENOUGH: f32 = 0.02;
    /// The middle of the gathering must be a likely light too, compared with
    /// where it was found: otherwise that was the edge of a coloured thing.
    const SAME: f32 = 0.2;

    /// The casts looked at, in steps of `STEP`: up to `REACH` each way.
    const STEP: f32 = 0.01;
    const REACH: [i32; 2] = [100, 40];

    fn of(image: &image::RgbaImage) -> Option<Self> {
        let casts: Vec<(usize, [f32; 2])> = image
            .pixels()
            .enumerate()
            .filter(|(_, pixel)| pixel[3] >= 16)
            .filter_map(|(index, pixel)| {
                let [r, g, b, _] = pixel.0.map(|level| f32::from(level) / 255.0);
                let luma = 0.2126 * r + 0.7152 * g + 0.0722 * b;
                let usable = (0.08..0.93).contains(&luma) && unusable([r, g, b]).is_none();
                usable.then(|| (index, cast([r, g, b])))
            })
            .collect();
        let shares = Self::shares(&casts, image.pixels().len());
        let [columns, rows] = Self::REACH.map(|reach| 2 * reach + 1);
        let score = |column: i32, row: i32| {
            let share = shares[(column * rows + row) as usize];
            let [warm, green] = [column - Self::REACH[0], row - Self::REACH[1]]
                .map(|steps| steps as f32 * Self::STEP);
            let warm = warm / if warm < 0.0 { Self::COLD } else { Self::WARM };
            let green = green / if green < 0.0 { Self::PINK } else { Self::GREEN };
            share / (share + Self::SURE) * (-(warm * warm + green * green) / 2.0).exp()
        };
        let (found, best) = (0..columns)
            .flat_map(|column| (0..rows).map(move |row| (column, row)))
            .map(|at| (at, score(at.0, at.1)))
            .max_by(|(_, a), (_, b)| a.total_cmp(b))?;
        if shares[(found.0 * rows + found.1) as usize] < Self::ENOUGH {
            return None;
        }

        // From there to the middle of the gathering.
        let mut middle = [found.0 - Self::REACH[0], found.1 - Self::REACH[1]]
            .map(|steps| steps as f32 * Self::STEP);
        let near = |cast: [f32; 2], middle: [f32; 2]| {
            let off = [0, 1].map(|i| (cast[i] - middle[i]) / Self::SPREAD);
            (-(off[0] * off[0] + off[1] * off[1]) / 2.0).exp()
        };
        for _ in 0..5 {
            let (mut sum, mut weights) = ([0.0f64; 2], 0.0f64);
            for &(_, cast) in &casts {
                let weight = f64::from(near(cast, middle));
                sum = [0, 1].map(|i| sum[i] + weight * f64::from(cast[i]));
                weights += weight;
            }
            middle = sum.map(|sum| (sum / weights) as f32);
        }
        let [column, row] = [0, 1].map(|i| {
            let steps = (middle[i] / Self::STEP).round() as i32 + Self::REACH[i];
            steps.clamp(0, 2 * Self::REACH[i])
        });
        if score(column, row) < Self::SAME * best {
            return None;
        }
        let weighed = casts.into_iter().map(|(at, cast)| (at, near(cast, middle)));
        Some(Self(weighed.filter(|&(_, weight)| weight > 0.01).collect()))
    }

    /// For each cast, the share of the photo gathered round it.
    fn shares(casts: &[(usize, [f32; 2])], pixels: usize) -> Vec<f32> {
        let [columns, rows] = Self::REACH.map(|reach| (2 * reach + 1) as usize);
        let mut shares = vec![0.0f32; columns * rows];
        for (_, cast) in casts {
            let [column, row] =
                [0, 1].map(|i| (cast[i] / Self::STEP).round() as i32 + Self::REACH[i]);
            if (0..columns as i32).contains(&column) && (0..rows as i32).contains(&row) {
                shares[column as usize * rows + row as usize] += 1.0 / pixels.max(1) as f32;
            }
        }
        // Spread out in one direction, then in the other.
        let reach = (4.0 * Self::SPREAD / Self::STEP) as usize;
        let weights: Vec<f32> = (0..=reach)
            .map(|steps| {
                let off = steps as f32 * Self::STEP / Self::SPREAD;
                (-off * off / 2.0).exp()
            })
            .collect();
        for (stride, length) in [(rows, columns), (1, rows)] {
            let source = shares.clone();
            for (index, share) in shares.iter_mut().enumerate() {
                let at = index / stride % length;
                let (first, last) = (at.saturating_sub(reach), (at + reach).min(length - 1));
                *share = (first..=last)
                    .map(|other| {
                        source[index + other * stride - at * stride] * weights[at.abs_diff(other)]
                    })
                    .sum();
            }
        }
        shares
    }

    /// Their colour in `image`, the same photo in another balance.
    fn colour(&self, image: &image::RgbaImage) -> [f32; 3] {
        let (mut sum, mut weights) = ([0.0f64; 3], 0.0f64);
        for &(index, weight) in &self.0 {
            let pixel = &image.as_raw()[index * 4..index * 4 + 3];
            for (sum, &level) in sum.iter_mut().zip(pixel) {
                *sum += f64::from(level) * f64::from(weight);
            }
            weights += f64::from(weight);
        }
        sum.map(|sum| (sum / (weights * 255.0)) as f32)
    }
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

    /// A photo with these colours, each on its share (in hundredths).
    fn patches(patches: &[([f32; 3], usize)]) -> image::RgbaImage {
        let colours: Vec<_> = patches
            .iter()
            .flat_map(|&(colour, share)| std::iter::repeat_n(colour, share))
            .collect();
        assert_eq!(colours.len(), 100);
        image::RgbaImage::from_fn(100, 100, |x, _| {
            let [r, g, b] = colours[x as usize].map(|level| (level * 255.0).round() as u8);
            image::Rgba([r, g, b, 255])
        })
    }

    /// Auto on `colours` in a light, and what it makes of a grey there.
    fn auto(colours: &[([f32; 3], usize)], light: [f32; 3]) -> (Automatic, [f32; 3]) {
        let shown = |colour: [f32; 3], warmth: f32, tint: f32| {
            let gains = [
                0.5 * warmth + 0.1 * tint,
                -0.2 * tint,
                0.1 * tint - 0.5 * warmth,
            ];
            [0, 1, 2].map(|i| (colour[i] * light[i] * gains[i].exp()).min(1.0))
        };
        let found = automatic(|warmth, tint| {
            let lit = colours
                .iter()
                .map(|&(c, share)| (shown(c, warmth, tint), share));
            Some(patches(&lit.collect::<Vec<_>>()))
        })
        .unwrap();
        let grey = match found {
            Automatic::Found(warmth, tint) => shown([0.5; 3], warmth, tint),
            Automatic::NothingGrey => shown([0.5; 3], 0.0, 0.0),
        };
        (found, grey)
    }

    const GRASS: [f32; 3] = [0.25, 0.45, 0.12];
    const SKIN: [f32; 3] = [0.75, 0.52, 0.40];
    const SHIRT: [f32; 3] = [0.8; 3];
    const SHADE: [f32; 3] = [0.3; 3];

    #[test]
    fn auto_removes_the_light_and_keeps_the_colours() {
        let scene = [(GRASS, 40), (SKIN, 30), (SHIRT, 20), (SHADE, 10)];
        for light in [
            [1.0; 3],
            [1.1, 1.0, 0.8],
            [1.12, 0.95, 0.62],
            [0.88, 1.0, 0.85],
        ] {
            let (found, grey) = auto(&scene, light);
            assert!(
                distance(grey) < 0.03,
                "{light:?}: {found:?} makes grey {grey:?}"
            );
        }
    }

    /// A few true greys say more than a lot of pale colour.
    #[test]
    fn auto_does_not_take_a_pale_colour_for_grey() {
        let wall = [0.62, 0.50, 0.44];
        let (found, grey) = auto(&[(wall, 80), (SKIN, 10), (SHADE, 10)], [1.0; 3]);
        assert!(distance(grey) < 0.03, "{found:?}");
    }

    #[test]
    fn auto_leaves_a_photo_without_greys_alone() {
        let blossom = [0.86, 0.68, 0.70];
        let sky = [0.35, 0.55, 0.85];
        for colours in [
            vec![(GRASS, 100)],
            vec![(blossom, 60), (GRASS, 40)],
            vec![(sky, 70), (GRASS, 29), (SHADE, 1)],
            vec![([0.01; 3], 50), ([1.0; 3], 50)],
        ] {
            assert_eq!(
                auto(&colours, [1.0; 3]).0,
                Automatic::NothingGrey,
                "{colours:?}"
            );
        }
    }
}
