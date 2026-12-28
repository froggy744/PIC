//! Sensor highlight reconstruction, in the RAW (CFA) domain before demosaic
//! (candidate 45, #282). This rebuilds photosites the sensor clipped; it is
//! not the user's highlight adjustment, which is a scene-linear stage after
//! white balance (`pixel.rs`, Highlights / recovery).
//!
//! A clipped photosite only says "at least this bright". Its value is
//! estimated from the unclipped photosites of the *other* colours around it,
//! times the colour ratio measured where clipped areas meet unclipped ones
//! (a ratio, not an offset, so the hue holds at any brightness in linear
//! light), so a clipped area continues the colour around it. Values are compared
//! after the file's own as-shot white balance (fixed per file), never the
//! user's, so a white-balance change never reruns this stage. Unclipped
//! photosites are never changed, a reconstructed one is never darker than
//! recorded, and a fully clipped area becomes neutral. Values may exceed 1.0
//! (the headroom the user's highlight recovery works with). Works for any
//! colour filter layout through `color_at` (Bayer 2×2, X-Trans 6×6, …).
//! Written for PIC from the idea of "opposed" inpainting; no code copied.

use rayon::prelude::*;

/// Normalised sensor level (rawler scales white to 1.0) at which a
/// photosite counts as clipped.
pub(super) const CLIP_LEVEL: f32 = 0.98;
/// Neighbourhood radius in photosites (a 5×5 window holds every colour of
/// Bayer and X-Trans patterns).
const RADIUS: usize = 2;

/// The part of the sensor that holds the picture (rows, columns); margins
/// such as optical black are never read or changed.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Area {
    pub(super) rows: std::ops::Range<usize>,
    pub(super) cols: std::ops::Range<usize>,
}

/// Rebuild clipped photosites of `area` in place. `color_at(row, col)`
/// gives each photosite's colour plane (0 red, 1 green, 2 blue); `balance`
/// is the as-shot white balance per plane. Returns the number rebuilt.
pub(super) fn reconstruct(
    cfa: &mut [f32],
    width: usize,
    height: usize,
    area: Area,
    color_at: &(dyn Fn(usize, usize) -> usize + Sync),
    balance: [f32; 3],
) -> usize {
    assert_eq!(cfa.len(), width * height, "CFA buffer size");
    assert!(
        area.rows.end <= height && area.cols.end <= width,
        "area inside the sensor"
    );
    let mut clipped = vec![false; cfa.len()];
    let rows_with_clipped: Vec<bool> = clipped
        .par_chunks_mut(width.max(1))
        .zip(cfa.par_chunks(width.max(1)))
        .enumerate()
        .map(|(row, (clipped, levels))| {
            if !area.rows.contains(&row) {
                return false;
            }
            let mut any = false;
            for (clipped, level) in clipped[area.cols.clone()]
                .iter_mut()
                .zip(&levels[area.cols.clone()])
            {
                *clipped = *level >= CLIP_LEVEL;
                any |= *clipped;
            }
            any
        })
        .collect();
    if !rows_with_clipped.contains(&true) {
        return 0;
    }
    // Most photos clip in a few rows only: the others have nothing to do.
    let near_clipped_row = |row: &usize| {
        rows_with_clipped[row.saturating_sub(RADIUS)..(row + RADIUS + 1).min(height)]
            .contains(&true)
    };
    let source: &[f32] = cfa;
    let balanced = |row: usize, col: usize| source[row * width + col] * balance[color_at(row, col)];
    let window = |row: usize, col: usize| {
        (
            row.saturating_sub(RADIUS).max(area.rows.start)..(row + RADIUS + 1).min(area.rows.end),
            col.saturating_sub(RADIUS).max(area.cols.start)..(col + RADIUS + 1).min(area.cols.end),
        )
    };
    // Mean balanced level of the unclipped photosites of each other colour
    // around (row, col), averaged over those colours.
    let opposed = |row: usize, col: usize, colour: usize| -> Option<f32> {
        let (rows, cols) = window(row, col);
        let mut sum = [0.0f32; 3];
        let mut count = [0u32; 3];
        for r in rows {
            for c in cols.clone() {
                let k = color_at(r, c);
                if k != colour && k < 3 && !clipped[r * width + c] {
                    sum[k] += balanced(r, c);
                    count[k] += 1;
                }
            }
        }
        let means: Vec<f32> = (0..3)
            .filter(|k| count[*k] > 0)
            .map(|k| sum[k] / count[k] as f32)
            .collect();
        (!means.is_empty()).then(|| means.iter().sum::<f32>() / means.len() as f32)
    };
    let near_clip = |row: usize, col: usize| {
        let (rows, cols) = window(row, col);
        rows.into_iter()
            .any(|r| cols.clone().any(|c| clipped[r * width + c]))
    };

    // Colour ratio of each plane where unclipped photosites border clipped
    // ones: this colour relative to the other colours there.
    let (ratio_sum, ratio_count) = area
        .rows
        .clone()
        .into_par_iter()
        .filter(near_clipped_row)
        .map(|row| {
            let mut sum = [0.0f64; 3];
            let mut count = [0u64; 3];
            for col in area.cols.clone() {
                let colour = color_at(row, col);
                if colour >= 3 || clipped[row * width + col] || !near_clip(row, col) {
                    continue;
                }
                match opposed(row, col, colour) {
                    Some(others) if others > 1e-4 => {
                        sum[colour] += f64::from(balanced(row, col) / others);
                        count[colour] += 1;
                    }
                    _ => {}
                }
            }
            (sum, count)
        })
        .reduce(
            || ([0.0; 3], [0; 3]),
            |a, b| {
                (
                    std::array::from_fn(|k| a.0[k] + b.0[k]),
                    std::array::from_fn(|k| a.1[k] + b.1[k]),
                )
            },
        );
    let ratio: [f32; 3] = std::array::from_fn(|k| {
        if ratio_count[k] > 0 {
            (ratio_sum[k] / ratio_count[k] as f64) as f32
        } else {
            1.0
        }
    });

    let updates: Vec<(usize, f32)> = area
        .rows
        .clone()
        .into_par_iter()
        .filter(|row| rows_with_clipped[*row])
        .flat_map_iter(|row| {
            let mut updates = Vec::new();
            for col in area.cols.clone() {
                let index = row * width + col;
                let colour = color_at(row, col);
                if !clipped[index] || colour >= 3 {
                    continue;
                }
                let own = balanced(row, col);
                let estimate = match opposed(row, col, colour) {
                    Some(others) => others * ratio[colour],
                    // Every colour clipped here: the brightest balanced
                    // level in the window, the same for every plane, so the
                    // area is neutral.
                    None => {
                        let (rows, cols) = window(row, col);
                        rows.into_iter()
                            .flat_map(|r| cols.clone().map(move |c| (r, c)))
                            .filter(|(r, c)| color_at(*r, *c) < 3)
                            .map(|(r, c)| balanced(r, c))
                            .fold(own, f32::max)
                    }
                };
                let rebuilt = own.max(estimate) / balance[colour];
                if rebuilt.is_finite() {
                    updates.push((index, rebuilt));
                }
            }
            updates
        })
        .collect();
    let rebuilt = updates.len();
    for (index, value) in updates {
        cfa[index] = value;
    }
    rebuilt
}

#[cfg(test)]
mod tests {
    use super::*;

    const BAYER: [[usize; 2]; 2] = [[0, 1], [1, 2]];
    // A Fujifilm X-Trans 6×6 layout (G G R G G B / G G B G G R / B R G R B G …).
    const XTRANS: [[usize; 6]; 6] = [
        [1, 1, 0, 1, 1, 2],
        [1, 1, 2, 1, 1, 0],
        [2, 0, 1, 0, 2, 1],
        [1, 1, 2, 1, 1, 0],
        [1, 1, 0, 1, 1, 2],
        [0, 2, 1, 2, 0, 1],
    ];
    const BALANCE: [f32; 3] = [2.0, 1.0, 1.5];

    fn whole(size: usize) -> Area {
        Area {
            rows: 0..size,
            cols: 0..size,
        }
    }

    #[test]
    fn photosites_outside_the_picture_area_are_left_alone() {
        let size = 24;
        let mut cfa = vec![1.0; size * size];
        let area = Area {
            rows: 4..20,
            cols: 6..18,
        };
        let rebuilt = reconstruct(&mut cfa, size, size, area.clone(), &bayer, BALANCE);
        assert_eq!(rebuilt, 16 * 12);
        for (index, value) in cfa.iter().enumerate() {
            let inside = area.rows.contains(&(index / size)) && area.cols.contains(&(index % size));
            let green = bayer(index / size, index % size) == 1;
            if !inside {
                assert_eq!(*value, 1.0, "margin unchanged");
            } else if green {
                assert!(*value > 1.0, "clipped green inside is rebuilt above white");
            }
        }
    }

    fn bayer(r: usize, c: usize) -> usize {
        BAYER[r % 2][c % 2]
    }
    fn xtrans(r: usize, c: usize) -> usize {
        XTRANS[r % 6][c % 6]
    }

    /// A scene of balanced colour `rgb` × brightness `level(row, col)`,
    /// recorded by a sensor that clips at 1.0.
    fn mosaic(
        size: usize,
        color_at: &dyn Fn(usize, usize) -> usize,
        rgb: [f32; 3],
        level: &dyn Fn(usize, usize) -> f32,
    ) -> Vec<f32> {
        (0..size * size)
            .map(|i| {
                let (r, c) = (i / size, i % size);
                let k = color_at(r, c);
                (rgb[k] * level(r, c) / BALANCE[k]).min(1.0)
            })
            .collect()
    }

    #[test]
    fn unclipped_photosites_are_never_changed() {
        for color_at in [&bayer as &(dyn Fn(usize, usize) -> usize + Sync), &xtrans] {
            let size = 36;
            let mut cfa = mosaic(size, color_at, [0.9, 0.8, 0.6], &|r, c| {
                0.2 + (r + c) as f32 / 30.0
            });
            let before = cfa.clone();
            let rebuilt = reconstruct(&mut cfa, size, size, whole(size), color_at, BALANCE);
            assert!(rebuilt > 0, "the bright corner clips");
            for (after, before) in cfa.iter().zip(&before) {
                if *before < CLIP_LEVEL {
                    assert_eq!(after.to_bits(), before.to_bits());
                } else {
                    assert!(after >= before, "never darker than recorded");
                }
            }
        }
    }

    #[test]
    fn a_fully_clipped_area_becomes_neutral_not_magenta() {
        for color_at in [&bayer as &(dyn Fn(usize, usize) -> usize + Sync), &xtrans] {
            let size = 24;
            let mut cfa = vec![1.0; size * size];
            reconstruct(&mut cfa, size, size, whole(size), color_at, BALANCE);
            let centre: Vec<f32> = (8..14)
                .flat_map(|r| (8..14).map(move |c| (r, c)))
                .map(|(r, c)| cfa[r * size + c] * BALANCE[color_at(r, c)])
                .collect();
            let (lo, hi) = centre
                .iter()
                .fold((f32::MAX, f32::MIN), |(lo, hi), v| (lo.min(*v), hi.max(*v)));
            assert!(
                hi - lo < 1e-6,
                "balanced levels equal (neutral): {lo}..{hi}"
            );
            assert!(lo >= 1.0, "keeps headroom above white");
        }
    }

    #[test]
    fn a_clipped_colour_continues_the_colour_around_it() {
        // A red highlight brightening toward the centre: only red clips
        // (green would need 2.8× and blue more), so the other colours say
        // how bright red really was.
        let rgb = [1.0, 0.35, 0.25];
        let scene = rgb[0] / rgb[1];
        for color_at in [&bayer as &(dyn Fn(usize, usize) -> usize + Sync), &xtrans] {
            let size = 48;
            let level = |r: usize, c: usize| {
                let d = ((r as f32 - 24.0).powi(2) + (c as f32 - 24.0).powi(2)).sqrt();
                2.4 * (1.0 - d / 34.0).max(0.05)
            };
            let mut cfa = mosaic(size, color_at, rgb, &level);
            reconstruct(&mut cfa, size, size, whole(size), color_at, BALANCE);
            let (mut rebuilt, mut plain) = (Vec::new(), Vec::new());
            for r in 0..size {
                for c in 0..size {
                    let red = rgb[0] * level(r, c);
                    if color_at(r, c) == 0 && red / BALANCE[0] >= 1.0 {
                        let green = rgb[1] * level(r, c);
                        rebuilt.push(cfa[r * size + c] * BALANCE[0] / green);
                        plain.push(BALANCE[0] / green);
                    }
                }
            }
            assert!(!rebuilt.is_empty());
            let mean = |v: &[f32]| v.iter().sum::<f32>() / v.len() as f32;
            let (rebuilt, plain) = (mean(&rebuilt), mean(&plain));
            let (rebuilt_error, plain_error) =
                ((rebuilt / scene - 1.0).abs(), (plain / scene - 1.0).abs());
            assert!(
                rebuilt_error < 0.02 && plain_error > 3.0 * rebuilt_error,
                "red/green: scene {scene}, rebuilt {rebuilt}, plain clip {plain}"
            );
        }
    }
}
