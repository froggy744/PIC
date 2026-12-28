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
    // Brightness and two colour differences. Brightness is only filtered when
    // the slider asks for it.
    let split = |p: &[f32; 3]| {
        let [r, g, b] = [0, 1, 2].map(|c| (p[c] / neutral[c] + OFFSET).max(0.0).sqrt());
        [(r + 2.0 * g + b) * 0.25, r - g, b - g]
    };
    let mut red = vec![0.0f32; pixels.len()];
    let mut blue = vec![0.0f32; pixels.len()];
    red.par_chunks_mut(width)
        .zip(blue.par_chunks_mut(width))
        .zip(pixels.par_chunks(width))
        .for_each(|((red, blue), row)| {
            for ((red, blue), p) in red.iter_mut().zip(blue).zip(row) {
                [_, *red, *blue] = split(p);
            }
        });
    let mut spare = [(); 2].map(|_| vec![0.0f32; pixels.len()]);
    let mut shrunk = |plane, strength| shrink(plane, &mut spare, width, strength, cancelled);
    let (Some(red), Some(blue)) = (shrunk(red, colour), shrunk(blue, colour)) else {
        return false;
    };
    let luma = if amount > 0.0 {
        let plane = pixels.par_iter().map(|p| split(p)[0]).collect();
        let Some(luma) = shrunk(plane, amount * LUMA) else {
            return false;
        };
        Some(luma)
    } else {
        None
    };
    pixels.par_iter_mut().enumerate().for_each(|(i, p)| {
        let luma = luma.as_ref().map_or_else(|| split(p)[0], |luma| luma[i]);
        let g = luma - (red[i] + blue[i]) * 0.25;
        let shown = [g + red[i], g, g + blue[i]];
        for c in 0..3 {
            p[c] = (shown[c].max(0.0).powi(2) - OFFSET) * neutral[c];
        }
    });
    true
}

/// Remove `strength` times the measured noise from every band of `plane`.
/// `spare` are buffers of the same size, whatever they hold: a new one for
/// every band costs more time than the arithmetic. So do trips through memory,
/// which is why a band (`current` less the coarser `rest`) is never stored.
fn shrink(
    plane: Vec<f32>,
    spare: &mut [Vec<f32>; 2],
    width: usize,
    strength: f32,
    cancelled: &dyn Fn() -> bool,
) -> Option<Vec<f32>> {
    let [mut rest, mut result] = std::mem::take(spare);
    let mut current = plane;
    for band in 0..BANDS {
        if cancelled() {
            return None;
        }
        let levels: Vec<f32> = rest
            .par_chunks_mut(width * ROWS)
            .enumerate()
            .flat_map_iter(|(block, rows)| coarser(&current, width, 1 << band, block, rows))
            .collect();
        let noise = quietest(levels) * strength;
        result
            .par_chunks_mut(width * ROWS)
            .enumerate()
            .for_each(|(block, rows)| {
                if band == 0 {
                    rows.fill(0.0);
                }
                let last = band + 1 == BANDS;
                add_shrunk(&current, &rest, width, noise, last, block, rows)
            });
        std::mem::swap(&mut current, &mut rest);
    }
    *spare = [current, rest];
    Some(result)
}

/// The noise level of a band: the quietest tiles hold noise and nothing else.
fn quietest(mut levels: Vec<f32>) -> f32 {
    let at = levels.len() / 5;
    *levels.select_nth_unstable_by(at, f32::total_cmp).1
}

const SPLINE: [f32; 5] = [1.0 / 16.0, 0.25, 0.375, 0.25, 1.0 / 16.0];

/// Rows one task handles: few enough to stay in the processor's cache, and
/// one row of tiles.
const ROWS: usize = TILE;

/// Give `$name` a version for processors with AVX2, chosen while running. The
/// results are the same to the bit: only the width of a step differs.
macro_rules! for_this_processor {
    ($(#[$doc:meta])* fn $name:ident / $body:ident($($arg:ident: $kind:ty),*) $(-> $out:ty)?) => {
        $(#[$doc])*
        fn $name($($arg: $kind),*) $(-> $out)? {
            #[cfg(target_arch = "x86_64")]
            {
                #[target_feature(enable = "avx2")]
                unsafe fn wide($($arg: $kind),*) $(-> $out)? {
                    $body($($arg),*)
                }
                if std::arch::is_x86_feature_detected!("avx2") {
                    // SAFETY: the processor has AVX2.
                    return unsafe { wide($($arg),*) };
                }
            }
            $body($($arg),*)
        }
    };
}

pub(crate) use for_this_processor;

for_this_processor! {
    /// Blur `plane` with holes of `step` into `rows`, the `block`th task of
    /// the result, and return the level of what that takes away in each tile.
    /// None for a ragged last row of tiles.
    fn coarser / coarser_in(plane: &[f32], width: usize, step: usize, block: usize, rows: &mut [f32]) -> Vec<f32>
}

#[inline(always)]
fn coarser_in(
    plane: &[f32],
    width: usize,
    step: usize,
    block: usize,
    rows: &mut [f32],
) -> Vec<f32> {
    let height = plane.len() / width;
    let whole = rows.len() == width * TILE;
    let mut down = vec![0.0f32; width];
    let mut sums = vec![0.0f32; if whole { width / TILE } else { 0 }];
    for (y, out) in rows.chunks_exact_mut(width).enumerate() {
        let y = block * ROWS + y;
        let from: [&[f32]; 5] =
            std::array::from_fn(|t| &plane[mirror(y, t, step, height) * width..][..width]);
        weigh(&mut down, from, &SPLINE);
        blur_across(out, &down, step, &SPLINE);
        let here = &plane[y * width..][..width];
        for ((sum, fine), coarse) in sums
            .iter_mut()
            .zip(here.chunks_exact(TILE))
            .zip(out.chunks_exact(TILE))
        {
            let square = |(fine, coarse): (&f32, &f32)| (fine - coarse) * (fine - coarse);
            *sum += fine.iter().zip(coarse).map(square).sum::<f32>();
        }
    }
    for sum in &mut sums {
        *sum = (*sum / (TILE * TILE) as f32).sqrt();
    }
    sums
}

for_this_processor! {
    /// Add the band `plane - coarse` to `rows`, the `block`th task of the
    /// result, each value shrunk by how little the mean square of the 5×5
    /// pixels around it rises above `noise`; after the `last` band `coarse` too.
    fn add_shrunk / add_shrunk_in(plane: &[f32], coarse: &[f32], width: usize, noise: f32, last: bool, block: usize, rows: &mut [f32])
}

#[inline(always)]
fn add_shrunk_in(
    plane: &[f32],
    coarse: &[f32],
    width: usize,
    noise: f32,
    last: bool,
    block: usize,
    rows: &mut [f32],
) {
    let height = plane.len() / width;
    let row_of = |plane: &'_ [f32], y: usize| -> std::ops::Range<usize> {
        debug_assert!(y < plane.len() / width);
        y * width..(y + 1) * width
    };
    // The squares of the last five rows: each is needed five times.
    let mut squares: [(usize, Vec<f32>); 5] =
        std::array::from_fn(|_| (usize::MAX, vec![0.0f32; width]));
    let mut down = vec![0.0f32; width];
    let mut energy = vec![0.0f32; width];
    for (y, out) in rows.chunks_exact_mut(width).enumerate() {
        let y = block * ROWS + y;
        let needed: [usize; 5] = std::array::from_fn(|t| mirror(y, t, 1, height));
        for at in needed {
            let (held, square) = &mut squares[at % 5];
            if *held != at {
                *held = at;
                let (fine, coarse) = (&plane[row_of(plane, at)], &coarse[row_of(coarse, at)]);
                for ((square, fine), coarse) in square.iter_mut().zip(fine).zip(coarse) {
                    *square = (fine - coarse) * (fine - coarse);
                }
            }
        }
        weigh(
            &mut down,
            needed.map(|at| &squares[at % 5].1[..]),
            &[0.2; 5],
        );
        blur_across(&mut energy, &down, 1, &[0.2; 5]);
        let (fine, coarse) = (&plane[row_of(plane, y)], &coarse[row_of(coarse, y)]);
        for (((out, e), fine), coarse) in out.iter_mut().zip(&energy).zip(fine).zip(coarse) {
            let d = fine - coarse;
            *out += d * ((e - noise * noise) / e.max(1e-12)).clamp(0.0, 1.0);
        }
        if last {
            for (out, coarse) in out.iter_mut().zip(coarse) {
                *out += coarse;
            }
        }
    }
}

/// The line `tap` of a 5-tap filter with holes of `step` reads at `at`:
/// beyond the edge, the picture is mirrored.
#[inline(always)]
fn mirror(at: usize, tap: usize, step: usize, length: usize) -> usize {
    let last = length as isize - 1;
    let at = (at as isize + (tap as isize - 2) * step as isize).abs();
    (if at > last { 2 * last - at } else { at }).clamp(0, last) as usize
}

/// A 5-tap filter along one row. Whole rows at a time, so the compiler can
/// use the processor's vector instructions.
#[inline(always)]
fn blur_across(out: &mut [f32], row: &[f32], step: usize, taps: &[f32; 5]) {
    let width = row.len();
    let edge = (2 * step).min(width / 2);
    let inner = width - 2 * edge;
    // `edge` is `2 * step` in the widths `denoise` takes.
    let from: [&[f32]; 5] = std::array::from_fn(|t| &row[t * step..][..inner]);
    weigh(&mut out[edge..edge + inner], from, taps);
    for x in (0..edge).chain(edge + inner..width) {
        out[x] = (0..5)
            .map(|t| taps[t] * row[mirror(x, t, step, width)])
            .sum();
    }
}

#[inline(always)]
fn weigh(out: &mut [f32], from: [&[f32]; 5], taps: &[f32; 5]) {
    let [a, b, c, d, e] = from.map(|row| &row[..out.len()]);
    for i in 0..out.len() {
        out[i] = (a[i] + e[i]) * taps[0] + (b[i] + d[i]) * taps[1] + c[i] * taps[2];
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
