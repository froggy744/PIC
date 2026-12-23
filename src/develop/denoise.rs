//! RAW noise reduction: on the demosaiced camera frame, before white
//! balance, exposure and tone, so noise is removed at the size the sensor
//! made it instead of after an edit has amplified it.
//!
//! A square root makes the noise (mostly shot noise) equally strong in
//! shadows and highlights. Brightness and two colour differences are then
//! split into à trous wavelet bands, and each coefficient is shrunk by how
//! much its neighbourhood rises above the measured noise: a flat wall is
//! cleaned, lashes and hair stay.

use rayon::prelude::*;

/// Keeps the root away from zero, where it would amplify read noise.
const OFFSET: f32 = 0.001;
const BANDS: usize = 5;
/// Side of the tiles the noise is measured in.
const TILE: usize = 32;

/// How many times the measured noise a full slider removes. Colour noise goes
/// first: skin must keep its brightness texture (owner, tuned at 0.40).
const LUMA: f32 = 0.8;
const COLOUR: f32 = 5.0;

/// The colour noise every RAW photo loses without being asked, in the
/// slider's units. It is relative to the noise measured in the photo, so a
/// clean one hardly changes; brightness detail is left alone.
const AUTOMATIC_COLOUR: f32 = 0.3;

/// Reduce the noise of `pixels` by `amount` (0..=1), and their colour noise
/// by at least [`AUTOMATIC_COLOUR`]. `false`: cancelled, and `pixels` are as
/// they were.
pub(super) fn denoise(
    pixels: &mut [[f32; 3]],
    width: usize,
    neutral: [f32; 3],
    amount: f32,
    cancelled: &dyn Fn() -> bool,
) -> bool {
    let colour = amount.max(AUTOMATIC_COLOUR) * COLOUR;
    let height = pixels.len() / width.max(1);
    if width < 2 * TILE || height < 2 * TILE {
        return true;
    }
    let root = |p: &[f32; 3], c: usize| (p[c] / neutral[c] + OFFSET).max(0.0).sqrt();
    let plane = |f: &(dyn Fn([f32; 3]) -> f32 + Sync)| -> Vec<f32> {
        pixels
            .par_iter()
            .map(|p| f([root(p, 0), root(p, 1), root(p, 2)]))
            .collect()
    };
    let mut spare = vec![0.0f32; pixels.len()];
    let mut shrunk = |f: &(dyn Fn([f32; 3]) -> f32 + Sync), strength| {
        shrink(plane(f), &mut spare, width, strength, cancelled)
    };
    let (Some(luma), Some(red), Some(blue)) = (
        shrunk(&|[r, g, b]| (r + 2.0 * g + b) * 0.25, amount * LUMA),
        shrunk(&|[r, g, _]| r - g, colour),
        shrunk(&|[_, g, b]| b - g, colour),
    ) else {
        return false;
    };
    pixels.par_iter_mut().enumerate().for_each(|(i, p)| {
        let g = luma[i] - (red[i] + blue[i]) * 0.25;
        let shown = [g + red[i], g, g + blue[i]];
        for c in 0..3 {
            p[c] = (shown[c].max(0.0).powi(2) - OFFSET) * neutral[c];
        }
    });
    true
}

/// Remove `strength` times the measured noise from every band of `plane`.
/// `spare` is a buffer of the same size: a new one for every band costs more
/// time than the arithmetic.
fn shrink(
    plane: Vec<f32>,
    spare: &mut Vec<f32>,
    width: usize,
    strength: f32,
    cancelled: &dyn Fn() -> bool,
) -> Option<Vec<f32>> {
    if strength <= 0.0 {
        return Some(plane);
    }
    let mut result = vec![0.0f32; plane.len()];
    let mut current = plane;
    for band in 0..BANDS {
        if cancelled() {
            return None;
        }
        separable(
            &current,
            width,
            1 << band,
            &SPLINE,
            |v| v,
            spare,
            |out, row, _| {
                out.copy_from_slice(row);
            },
        );
        // `current` becomes this band's detail, `spare` the coarser rest.
        let noise = split(&mut current, spare, width) * strength;
        // Mean square over 5×5 pixels against the noise.
        separable(
            &current,
            width,
            1,
            &[0.2; 5],
            |d| d * d,
            &mut result,
            |out, energy, d| {
                for ((out, e), d) in out.iter_mut().zip(energy).zip(d) {
                    *out += d * ((e - noise * noise) / e.max(1e-12)).clamp(0.0, 1.0);
                }
            },
        );
        std::mem::swap(&mut current, spare);
    }
    result
        .par_iter_mut()
        .zip(&current)
        .for_each(|(out, rest)| *out += rest);
    // The next plane needs a buffer, not its content.
    *spare = current;
    Some(result)
}

/// Take `coarse` from `plane`, which leaves the detail, and measure its noise
/// level: the quietest tiles hold noise and nothing else.
fn split(plane: &mut [f32], coarse: &[f32], width: usize) -> f32 {
    let mut levels: Vec<f32> = plane
        .par_chunks_mut(width * TILE)
        .zip(coarse.par_chunks(width * TILE))
        .flat_map_iter(|(rows, coarse)| {
            let mut sums = vec![0.0f32; width / TILE];
            for (row, coarse) in rows.chunks_exact_mut(width).zip(coarse.chunks_exact(width)) {
                for (value, coarse) in row.iter_mut().zip(coarse) {
                    *value -= coarse;
                }
                for (sum, tile) in sums.iter_mut().zip(row.chunks_exact(TILE)) {
                    *sum += tile.iter().map(|d| d * d).sum::<f32>();
                }
            }
            // A ragged last row of tiles does not count.
            if rows.len() < width * TILE {
                sums.clear();
            }
            sums.into_iter()
                .map(|sum| (sum / (TILE * TILE) as f32).sqrt())
        })
        .collect();
    let at = levels.len() / 5;
    *levels.select_nth_unstable_by(at, f32::total_cmp).1
}

const SPLINE: [f32; 5] = [1.0 / 16.0, 0.25, 0.375, 0.25, 1.0 / 16.0];

/// Rows one task handles: few enough to stay in the processor's cache.
const ROWS: usize = 32;

/// A 5-tap filter of `map`ped values, down, then across. `write` gets each
/// output row, its filtered values and the row of `plane` it belongs to.
/// Whole rows at a time, so the compiler can use the processor's vector
/// instructions.
fn separable(
    plane: &[f32],
    width: usize,
    step: usize,
    taps: &[f32; 5],
    map: impl Fn(f32) -> f32 + Sync,
    result: &mut [f32],
    write: impl Fn(&mut [f32], &[f32], &[f32]) + Sync,
) {
    let height = plane.len() / width;
    let mirror = |at: isize, length: usize| -> usize {
        let last = length as isize - 1;
        let at = at.abs();
        (if at > last { 2 * last - at } else { at }).clamp(0, last) as usize
    };
    let offset = |tap: usize| (tap as isize - 2) * step as isize;
    let edge = (2 * step).min(width / 2);
    let inner = width - 2 * edge;
    result
        .par_chunks_mut(width * ROWS)
        .enumerate()
        .for_each(|(block, rows)| {
            let mut down = vec![0.0f32; width];
            let mut across = vec![0.0f32; width];
            for (y, out) in rows.chunks_exact_mut(width).enumerate() {
                let y = block * ROWS + y;
                let from: [&[f32]; 5] = std::array::from_fn(|t| {
                    &plane[mirror(y as isize + offset(t), height) * width..][..width]
                });
                weigh(&mut down, from, taps, &map);
                let from: [&[f32]; 5] = std::array::from_fn(|t| {
                    &down[(edge as isize + offset(t)).max(0) as usize..][..inner]
                });
                weigh(&mut across[edge..edge + inner], from, taps, |v| v);
                for x in (0..edge).chain(edge + inner..width) {
                    across[x] = (0..5)
                        .map(|t| taps[t] * down[mirror(x as isize + offset(t), width)])
                        .sum();
                }
                write(out, &across, &plane[y * width..][..width]);
            }
        });
}

fn weigh(out: &mut [f32], from: [&[f32]; 5], taps: &[f32; 5], map: impl Fn(f32) -> f32) {
    let [a, b, c, d, e] = from.map(|row| &row[..out.len()]);
    for i in 0..out.len() {
        out[i] = (map(a[i]) + map(e[i])) * taps[0]
            + (map(b[i]) + map(d[i])) * taps[1]
            + map(c[i]) * taps[2];
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const WIDTH: usize = 256;
    const NEUTRAL: [f32; 3] = [0.5, 1.0, 0.7];

    /// A dark half and a bright half with the same kind of noise on both.
    fn noisy() -> Vec<[f32; 3]> {
        let mut state = 7u32;
        let mut random = move || {
            state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (state >> 8) as f32 / (1 << 24) as f32 - 0.5
        };
        (0..WIDTH * WIDTH)
            .map(|i| {
                let level: f32 = if i % WIDTH < WIDTH / 2 { 0.05 } else { 0.4 };
                NEUTRAL.map(|n| (level + random() * 0.1 * level.sqrt()) * n)
            })
            .collect()
    }

    /// Mean and spread of `value` over columns `x`.
    fn spread(
        pixels: &[[f32; 3]],
        x: std::ops::Range<usize>,
        value: fn(&[f32; 3]) -> f32,
    ) -> (f32, f32) {
        let values: Vec<f32> = pixels
            .chunks(WIDTH)
            .flat_map(|row| row[x.clone()].iter().map(value))
            .collect();
        let mean = values.iter().sum::<f32>() / values.len() as f32;
        let square = values.iter().map(|v| (v - mean).powi(2)).sum::<f32>();
        (mean, (square / values.len() as f32).sqrt())
    }

    #[test]
    fn noise_goes_while_an_edge_and_the_brightness_stay() {
        let before = noisy();
        let mut after = before.clone();
        assert!(denoise(&mut after, WIDTH, NEUTRAL, 0.4, &|| false));
        let green = |p: &[f32; 3]| p[1];
        let colour = |p: &[f32; 3]| p[0] / 0.5 - p[1];
        for side in [8..120, 136..248] {
            let (was, now) = (
                spread(&before, side.clone(), colour).1,
                spread(&after, side.clone(), colour).1,
            );
            assert!(now < was * 0.35, "colour noise {was} -> {now}");
            let (was, now) = (
                spread(&before, side.clone(), green),
                spread(&after, side, green),
            );
            assert!(now.1 < was.1, "noise {} -> {}", was.1, now.1);
            assert!((now.0 / was.0 - 1.0).abs() < 0.02, "{was:?} {now:?}");
        }
        // The step is still one pixel wide.
        let (dark, bright) = (WIDTH / 2 - 1, WIDTH / 2);
        let step = |p: &[[f32; 3]]| {
            spread(p, bright..bright + 1, |p| p[1]).0 - spread(p, dark..dark + 1, |p| p[1]).0
        };
        assert!(step(&after) > 0.9 * step(&before));
    }

    #[test]
    fn a_cancelled_run_leaves_the_pixels_alone() {
        let before = noisy();
        let mut after = before.clone();
        assert!(!denoise(&mut after, WIDTH, NEUTRAL, 0.4, &|| true));
        assert_eq!(after, before);
    }

    #[test]
    fn without_a_setting_only_colour_noise_goes() {
        let before = noisy();
        let mut after = before.clone();
        assert!(denoise(&mut after, WIDTH, NEUTRAL, 0.0, &|| false));
        let difference = |p: &[f32; 3]| p[0] / 0.5 - p[1];
        let (was, now) = (
            spread(&before, 136..248, difference).1,
            spread(&after, 136..248, difference).1,
        );
        assert!(now < was * 0.5, "colour noise {was} -> {now}");
        let brightness = |p: &[f32; 3]| {
            let [r, g, b] = [0, 1, 2].map(|c| (p[c] / NEUTRAL[c] + OFFSET).sqrt());
            (r + 2.0 * g + b) * 0.25
        };
        for (was, now) in before.iter().zip(&after) {
            assert!((brightness(was) - brightness(now)).abs() < 1e-4);
        }
    }
}
