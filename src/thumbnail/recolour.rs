//! Fit's picture of an edited RAW: the camera JPEG, sharp and quick to
//! decode, in the colours of the photo's small stored develop.
//!
//! Developing takes seconds and scrolling waits for the photo, while the
//! RAW sliders applied to the camera JPEG blow it out. So the small develop
//! says what each colour becomes: one colour matrix for every part of the
//! picture and brightness level, blended between neighbours. Only colours
//! change, so the JPEG's detail stays and edges get no halos.

use image::{Rgb, RgbImage, RgbaImage};
use rayon::prelude::*;

/// Parts across, down, and brightness levels.
const GRID: [usize; 3] = [12, 12, 8];
const CELLS: usize = GRID[0] * GRID[1] * GRID[2];
/// How strongly a cell with few pixels follows its whole brightness level,
/// in pixels.
const PRIOR: f64 = 0.3;

/// Red, green and blue (columns) from red, green, blue and one (rows).
type Matrix = [[f64; 3]; 4];
const ZERO: Matrix = [[0.0; 3]; 4];

/// The least-squares sums of one cell.
#[derive(Clone, Copy)]
struct Sums {
    a: [[f64; 4]; 4],
    b: Matrix,
}

impl Sums {
    const ZERO: Self = Self {
        a: [[0.0; 4]; 4],
        b: ZERO,
    };

    fn add(&mut self, other: &Self) {
        for row in 0..4 {
            for column in 0..4 {
                self.a[row][column] += other.a[row][column];
            }
            for column in 0..3 {
                self.b[row][column] += other.b[row][column];
            }
        }
    }

    /// The matrix that fits these sums, drawn to `prior` with `weight`.
    fn solve(&self, prior: &Matrix, weight: f64) -> Matrix {
        let (mut a, mut b) = (self.a, self.b);
        for row in 0..4 {
            a[row][row] += weight;
            for column in 0..3 {
                b[row][column] += weight * prior[row][column];
            }
        }
        // Positive definite with a weight, so no pivoting is needed.
        for pivot in 0..4 {
            for row in 0..4 {
                if row == pivot {
                    continue;
                }
                let factor = a[row][pivot] / a[pivot][pivot];
                for column in pivot..4 {
                    a[row][column] -= factor * a[pivot][column];
                }
                for column in 0..3 {
                    b[row][column] -= factor * b[pivot][column];
                }
            }
        }
        let mut solved = ZERO;
        for row in 0..4 {
            for column in 0..3 {
                solved[row][column] = b[row][column] / a[row][row];
            }
        }
        solved
    }
}

/// The two cells beside `position` (0 to 1) on an axis, and the share of
/// the second.
fn beside(position: f64, cells: usize) -> (usize, f64) {
    let place = position.clamp(0.0, 1.0) * (cells - 1) as f64;
    let first = (place as usize).min(cells - 2);
    (first, place - first as f64)
}

fn luma([r, g, b]: [f64; 3]) -> f64 {
    0.299 * r + 0.587 * g + 0.114 * b
}

/// The eight cells around a pixel and their shares.
fn around(x: f64, y: f64, colour: [f64; 3]) -> [(usize, f64); 8] {
    let (column, right) = beside(x, GRID[0]);
    let (row, down) = beside(y, GRID[1]);
    let (level, up) = beside(luma(colour), GRID[2]);
    std::array::from_fn(|corner| {
        let (i, j, k) = (corner & 1, corner >> 1 & 1, corner >> 2);
        let share = |second: usize, part: f64| if second == 1 { part } else { 1.0 - part };
        (
            ((row + j) * GRID[0] + column + i) * GRID[2] + level + k,
            share(i, right) * share(j, down) * share(k, up),
        )
    })
}

fn unit(pixel: &[u8]) -> [f64; 3] {
    std::array::from_fn(|channel| f64::from(pixel[channel]) / 255.0)
}

fn fit(camera: &RgbImage, develop: &RgbImage) -> Vec<Matrix> {
    let (width, height) = (f64::from(camera.width()), f64::from(camera.height()));
    let mut cells = vec![Sums::ZERO; CELLS];
    for ((x, y, Rgb(from)), Rgb(to)) in camera.enumerate_pixels().zip(develop.pixels()) {
        let (from, to) = (unit(from), unit(to));
        let input = [from[0], from[1], from[2], 1.0];
        let (x, y) = ((f64::from(x) + 0.5) / width, (f64::from(y) + 0.5) / height);
        for (cell, share) in around(x, y, from) {
            let sums = &mut cells[cell];
            for row in 0..4 {
                let weighted = share * input[row];
                for column in 0..4 {
                    sums.a[row][column] += weighted * input[column];
                }
                for column in 0..3 {
                    sums.b[row][column] += weighted * to[column];
                }
            }
        }
    }
    let mut levels = [Sums::ZERO; GRID[2]];
    let mut whole = Sums::ZERO;
    for (index, sums) in cells.iter().enumerate() {
        levels[index % GRID[2]].add(sums);
        whole.add(sums);
    }
    let whole = whole.solve(&ZERO, 1e-3);
    let levels = levels.map(|sums| sums.solve(&whole, 1.0));
    cells
        .iter()
        .enumerate()
        .map(|(index, sums)| sums.solve(&levels[index % GRID[2]], PRIOR))
        .collect()
}

/// What the matrices make of the colour `from` at a place in the picture.
fn look_up(matrices: &[Matrix], x: f64, y: f64, from: [f64; 3]) -> [f64; 3] {
    let mut to = [0.0; 3];
    for (cell, share) in around(x, y, from) {
        let matrix = &matrices[cell];
        for (channel, value) in to.iter_mut().enumerate() {
            *value += share
                * (from[0] * matrix[0][channel]
                    + from[1] * matrix[1][channel]
                    + from[2] * matrix[2][channel]
                    + matrix[3][channel]);
        }
    }
    to
}

/// The hue and saturation the matrices still get wrong, softened: a small
/// patch, such as lips in a face, shares its matrix with what surrounds it.
/// Without brightness, which would draw halos along edges.
struct Leftover {
    width: usize,
    height: usize,
    pixels: Vec<[f64; 3]>,
}

impl Leftover {
    fn new(matrices: &[Matrix], camera: &RgbImage, develop: &RgbImage) -> Self {
        let (width, height) = (camera.width() as usize, camera.height() as usize);
        let missing: Vec<[f64; 3]> = camera
            .enumerate_pixels()
            .zip(develop.pixels())
            .map(|((x, y, from), wanted)| {
                let x = (f64::from(x) + 0.5) / width as f64;
                let y = (f64::from(y) + 0.5) / height as f64;
                let got = look_up(matrices, x, y, unit(&from.0));
                let wanted = unit(&wanted.0);
                let missing: [f64; 3] = std::array::from_fn(|c| wanted[c] - got[c].clamp(0.0, 1.0));
                let brightness = luma(missing);
                missing.map(|value| value - brightness)
            })
            .collect();
        let mut pixels = vec![[0.0; 3]; missing.len()];
        for y in 0..height {
            for x in 0..width {
                for (down, part) in [(0, 0.25), (1, 0.5), (2, 0.25)] {
                    let row = (y + down).saturating_sub(1).min(height - 1);
                    for (right, share) in [(0, 0.25), (1, 0.5), (2, 0.25)] {
                        let column = (x + right).saturating_sub(1).min(width - 1);
                        for channel in 0..3 {
                            pixels[y * width + x][channel] +=
                                part * share * missing[row * width + column][channel];
                        }
                    }
                }
            }
        }
        Self {
            width,
            height,
            pixels,
        }
    }

    fn at(&self, x: f64, y: f64) -> [f64; 3] {
        let place = |position: f64, count: usize| {
            let place = (position * count as f64 - 0.5).clamp(0.0, (count - 1) as f64);
            let first = place as usize;
            (first, (first + 1).min(count - 1), place - first as f64)
        };
        let (left, right, across) = place(x, self.width);
        let (top, bottom, down) = place(y, self.height);
        let pixel = |x: usize, y: usize| &self.pixels[y * self.width + x];
        std::array::from_fn(|c| {
            (pixel(left, top)[c] * (1.0 - across) + pixel(right, top)[c] * across) * (1.0 - down)
                + (pixel(left, bottom)[c] * (1.0 - across) + pixel(right, bottom)[c] * across)
                    * down
        })
    }
}

/// `camera` in the colours of `develop`, a small picture of the same photo.
/// `None` when the two do not show the same area.
pub(super) fn recolour(mut camera: RgbaImage, develop: &RgbImage) -> Option<RgbaImage> {
    let (width, height) = camera.dimensions();
    let (small_width, small_height) = develop.dimensions();
    if width == 0 || height == 0 || small_width == 0 || small_height == 0 {
        return None;
    }
    let aspect = |width: u32, height: u32| f64::from(width) / f64::from(height);
    if (aspect(width, height) / aspect(small_width, small_height) - 1.0).abs() > 0.02 {
        return None;
    }
    let small = image::imageops::thumbnail(&camera, small_width, small_height);
    let small = image::DynamicImage::ImageRgba8(small).into_rgb8();
    let matrices = fit(&small, develop);
    let leftover = Leftover::new(&matrices, &small, develop);
    camera
        .par_chunks_exact_mut(width as usize * 4)
        .enumerate()
        .for_each(|(y, line)| {
            let y = (y as f64 + 0.5) / f64::from(height);
            for (x, pixel) in line.chunks_exact_mut(4).enumerate() {
                let x = (x as f64 + 0.5) / f64::from(width);
                let to = look_up(&matrices, x, y, unit(pixel));
                let leftover = leftover.at(x, y);
                for channel in 0..3 {
                    let value = to[channel] + leftover[channel];
                    pixel[channel] = (value * 255.0).round().clamp(0.0, 255.0) as u8;
                }
            }
        });
    Some(camera)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Darker towards the right and warmer, as an area tone and a white
    /// balance would make it.
    fn edited(x: f64, [r, g, b]: [f64; 3]) -> [f64; 3] {
        let gain = 0.9 - 0.4 * x;
        [r.powf(1.2) * gain, g * gain, b * gain * 0.8]
    }

    #[test]
    fn the_camera_jpeg_gets_the_develops_colours_and_keeps_its_detail() {
        let (width, height) = (960, 640);
        let camera = RgbaImage::from_fn(width, height, |x, y| {
            // Stripes finer than one pixel of the small develop.
            let stripe = if x % 2 == 0 { 20 } else { 0 };
            image::Rgba([
                (40 + x * 160 / width + stripe) as u8,
                (40 + y * 160 / height + stripe) as u8,
                (180 - x * 120 / width + stripe) as u8,
                255,
            ])
        });
        let expected = RgbImage::from_fn(width, height, |x, y| {
            let to = edited(
                (f64::from(x) + 0.5) / f64::from(width),
                unit(&camera.get_pixel(x, y).0),
            );
            Rgb(to.map(|value| (value * 255.0).round() as u8))
        });
        let develop = image::imageops::thumbnail(&expected, 320, 213);
        let result = recolour(camera, &develop).unwrap();
        let worst = result
            .pixels()
            .zip(expected.pixels())
            .flat_map(|(a, b)| (0..3).map(move |c| a.0[c].abs_diff(b.0[c])))
            .max()
            .unwrap();
        assert!(worst <= 6, "worst difference {worst}");
    }

    #[test]
    fn a_small_patch_gets_its_own_colour() {
        let lips = |x: u32, y: u32| (460..520).contains(&x) && (300..330).contains(&y);
        let picture = |skin: [u8; 3], patch: [u8; 3]| {
            RgbImage::from_fn(960, 640, |x, y| {
                let shade = (x / 48 + y / 40) as u8;
                let colour = if lips(x, y) { patch } else { skin };
                Rgb(colour.map(|value| value - shade))
            })
        };
        // Skin turns more orange; the lips, about as bright, hardly change.
        let camera = picture([210, 160, 140], [200, 120, 130]);
        let expected = picture([220, 160, 110], [200, 122, 128]);
        let develop = image::imageops::thumbnail(&expected, 320, 213);
        let camera = image::DynamicImage::ImageRgb8(camera).into_rgba8();
        let result = recolour(camera, &develop).unwrap();
        let (got, wanted) = (result.get_pixel(490, 315), expected.get_pixel(490, 315));
        for channel in 0..3 {
            let off = got.0[channel].abs_diff(wanted.0[channel]);
            assert!(off <= 6, "{got:?} instead of {wanted:?}");
        }
    }

    #[test]
    fn a_develop_of_another_shape_is_not_used() {
        assert!(recolour(RgbaImage::new(300, 200), &RgbImage::new(160, 90)).is_none());
    }
}
