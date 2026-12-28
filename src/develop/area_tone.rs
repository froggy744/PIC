//! Area tone and colour (RAW Auto, owner request 2026-12-21): Shadows and
//! Highlights that act on how bright an *area* is, not each pixel, plus the
//! colour step that keeps vivid orange orange.
//!
//! [`AreaMap`] is the photo's area brightness: one small map per developed
//! frame, built from the whole frame under the as-shot white and the
//! automatic anchor. Every output size samples the same map, so thumbnail,
//! viewer, print and export agree, and no slider rebuilds it.
//! [`AreaTone`] is what a recipe stores: the values chosen for one photo.
//! [`shade`] renders one pixel from both.

use rayon::prelude::*;

use super::look::{self, clamp, decode_srgb, encode_srgb, look, luminance, max, pick, rgb, Rgb};
use super::pixel::{apply, PixelParams, RawParams};
use super::sensor::CameraImage;

/// The chosen area tone of one photo, in EV unless noted. Stored in the
/// recipe only when used.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AreaTone {
    /// How much of the whole effect shows, 0..=1.
    pub strength: f32,
    pub exposure: f32,
    /// Lift of dark areas.
    pub shadows: f32,
    /// Pull of bright areas.
    pub highlights: f32,
    /// Display level mapped to black after the lift.
    pub black: f32,
    /// Local detail gain (lower at high ISO, where detail is noise).
    pub detail: f32,
}

/// Version of the stored values' meaning. Another version is not rendered.
const KEY_VERSION: &str = "1";

impl AreaTone {
    pub fn encode(&self) -> String {
        format!(
            "{KEY_VERSION},{:.4},{:.4},{:.4},{:.4},{:.4},{:.4}",
            self.strength, self.exposure, self.shadows, self.highlights, self.black, self.detail
        )
    }

    /// `None` for a damaged value or a newer version.
    pub fn decode(value: &str) -> Option<Self> {
        let values = value
            .strip_prefix(KEY_VERSION)?
            .strip_prefix(',')?
            .split(',')
            .map(|v| v.parse::<f32>().ok().filter(|v| v.is_finite()))
            .collect::<Option<Vec<_>>>()?;
        let [strength, exposure, shadows, highlights, black, detail] = values[..] else {
            return None;
        };
        Some(Self {
            strength: strength.clamp(0.0, 1.0),
            exposure: exposure.clamp(-2.0, 2.0),
            shadows: shadows.clamp(0.0, 3.0),
            highlights: highlights.clamp(0.0, 3.0),
            black: black.clamp(0.0, 0.2),
            detail: detail.clamp(0.0, 1.0),
        })
    }

    pub(crate) fn values(&self) -> [f32; 6] {
        [
            self.strength,
            self.exposure,
            self.shadows,
            self.highlights,
            self.black,
            self.detail,
        ]
    }

    /// Choose the values for a photo from its area map. A high ISO limits
    /// the lift: dark areas are mostly noise there.
    pub(super) fn suggest(frame: &CameraImage) -> anyhow::Result<Self> {
        let map = frame.area_map()?;
        let mut sorted: Vec<f32> = map.cells.iter().map(|cell| cell[0]).collect();
        anyhow::ensure!(!sorted.is_empty(), "empty RAW frame");
        sorted.sort_unstable_by(f32::total_cmp);
        let at = |p: f32| sorted[((sorted.len() - 1) as f32 * p).round() as usize];
        let noisy = fade(640f32.log2(), 8000f32.log2(), frame.iso.max(50.0).log2());
        let mut exposure = (0.75 * (0.30f32.log2() - at(0.50))).clamp(-0.5, 1.1);
        if exposure > 0.0 {
            exposure *= 1.0 - 0.35 * noisy;
        }
        let (dark, bright) = (at(0.08) + exposure, at(0.96) + exposure);
        // A well exposed photo keeps its black clothes black.
        let shadows = ((-2.2 - dark) * 0.55)
            .clamp(0.0, 1.5)
            .min(0.7 + 0.8 * fade(0.0, 0.6, exposure))
            * (1.0 - 0.6 * noisy);
        // Raised exposure must not wash out lit faces.
        let highlights = ((bright + 1.1) * 0.75).clamp(0.0, 1.7).max(0.9 * exposure);
        let mut tone = Self {
            strength: 1.0,
            exposure,
            shadows,
            highlights,
            black: 0.0,
            detail: 0.12 * (1.0 - noisy),
        };
        tone.black = (tone.darkest(frame, map)? - 0.02).clamp(0.0, 0.06);
        Ok(tone)
    }

    /// Display luminance only the darkest 0.5 % of the photo is below.
    fn darkest(&self, frame: &CameraImage, map: &AreaMap) -> anyhow::Result<f32> {
        let params = PixelParams::new(frame, &RawParams::default())?;
        let (width, height) = (frame.width as usize, frame.height as usize);
        let mut levels: Vec<f32> = (0..height.div_ceil(8))
            .into_par_iter()
            .flat_map_iter(|row| {
                let params = &params;
                (0..width.div_ceil(8)).map(move |column| {
                    let (x, y) = (column * 8, row * 8);
                    // 2×2 means: noise must not set the black point.
                    let camera = mean(frame, (x, x + 2), (y, y + 2));
                    let [base, clipped] = map.at(x as f32 + 1.0, y as f32 + 1.0);
                    let scene = keep_clipped_neutral(apply(&params.matrix, camera), clipped, 0.0);
                    luminance(toned(
                        scene,
                        [base, clipped, 0.0],
                        self.gains(),
                        self.finish(),
                        params.look.recovery,
                    ))
                })
            })
            .collect();
        let index = levels.len() / 200;
        Ok(*levels.select_nth_unstable_by(index, f32::total_cmp).1)
    }
}

/// Mean camera pixel of a block, cut off at the frame's edge.
fn mean(frame: &CameraImage, (x0, x1): (usize, usize), (y0, y1): (usize, usize)) -> Rgb {
    let width = frame.width as usize;
    let (x1, y1) = (x1.min(width), y1.min(frame.height as usize));
    let mut sum = [0.0f32; 3];
    for y in y0..y1 {
        for pixel in &frame.pixels[y * width + x0..y * width + x1] {
            sum = std::array::from_fn(|c| sum[c] + pixel[c]);
        }
    }
    sum.map(|v| v / ((x1 - x0) * (y1 - y0)) as f32)
}

/// Long edge of the map. Fixed, so the areas are the same share of the
/// picture for every camera and output size.
const MAP_LONG_EDGE: usize = 752;
/// Scene luminance below this counts as this dark (log2).
const FLOOR: f32 = -12.0;
/// Guided filter radii as a share of the long edge, and its edge threshold.
const RADII: [f32; 2] = [0.045, 0.012];
const EDGE: f32 = 0.35;
/// Camera green from here up is at the sensor's white (1.0).
const CLIPPED_GREEN: f32 = 0.97;

/// Area brightness of one photo: log2 scene luminance with large areas
/// evened out and the edges between them kept, and where the sensor clipped.
pub(crate) struct AreaMap {
    pub(crate) width: usize,
    pub(crate) height: usize,
    /// Area brightness, and 0..=1 for clipped sensor green in or next to the
    /// cell. Kept here because one pixel of a small output is a mean that
    /// hides its clipped photosites.
    pub(crate) cells: Vec<[f32; 2]>,
    /// Map cells per full-size pixel.
    pub(crate) scale: (f32, f32),
}

impl AreaMap {
    pub(super) fn build(frame: &CameraImage) -> anyhow::Result<Self> {
        let matrix = PixelParams::new(frame, &RawParams::default())?.matrix;
        let (fw, fh) = (frame.width as usize, frame.height as usize);
        anyhow::ensure!(fw > 0 && fh > 0, "empty RAW frame");
        let shrink = (MAP_LONG_EDGE as f64 / fw.max(fh) as f64).min(1.0);
        let size = |full: usize| ((full as f64 * shrink).round() as usize).clamp(1, full);
        let (width, height) = (size(fw), size(fh));
        let (light, clipped): (Vec<f32>, Vec<f32>) = (0..width * height)
            .into_par_iter()
            .map(|cell| {
                let (row, column) = (cell / width, cell % width);
                let (y0, y1) = (row * fh / height, (row + 1) * fh / height);
                let (x0, x1) = (column * fw / width, (column + 1) * fw / width);
                // log2 of 2×2 means: single noisy photosites count less.
                let (mut sum, mut count) = (0.0f32, 0.0f32);
                let mut brightest_green = 0.0f32;
                for y in (y0..y1).step_by(2) {
                    for x in (x0..x1).step_by(2) {
                        let (mut camera, mut n) = ([0.0f32; 3], 0.0f32);
                        for yy in y..(y + 2).min(y1) {
                            for pixel in &frame.pixels[yy * fw + x..yy * fw + (x + 2).min(x1)] {
                                camera = std::array::from_fn(|c| camera[c] + pixel[c]);
                                brightest_green = brightest_green.max(pixel[1]);
                                n += 1.0;
                            }
                        }
                        sum += log_light(apply(&matrix, camera.map(|v| v / n)));
                        count += 1.0;
                    }
                }
                let clipped = brightest_green >= CLIPPED_GREEN;
                (sum / count, f32::from(u8::from(clipped)))
            })
            .unzip();
        let long = width.max(height) as f32;
        let [wide, fine] = RADII.map(|r| guided(&light, width, height, (long * r) as usize));
        Ok(Self {
            cells: wide
                .iter()
                .zip(&fine)
                .zip(box_blur(&clipped, width, height, 1))
                .map(|((a, b), near)| [0.5 * (a + b), (4.0 * near).min(1.0)])
                .collect(),
            scale: (width as f32 / fw as f32, height as f32 / fh as f32),
            width,
            height,
        })
    }

    /// The map at a full-size position (pixel centres at .5).
    pub(super) fn at(&self, x: f32, y: f32) -> [f32; 2] {
        let along = |position: f32, cells: usize| {
            let p = (position - 0.5).clamp(0.0, (cells - 1) as f32);
            let first = p as usize;
            (first, (first + 1).min(cells - 1), p - first as f32)
        };
        let (x0, x1, fx) = along(x * self.scale.0, self.width);
        let (y0, y1, fy) = along(y * self.scale.1, self.height);
        let between = |a: [f32; 2], b: [f32; 2], t: f32| [0, 1].map(|k| a[k] + (b[k] - a[k]) * t);
        let row = |y: usize| {
            let start = y * self.width;
            between(self.cells[start + x0], self.cells[start + x1], fx)
        };
        between(row(y0), row(y1), fy)
    }
}

/// Edge-keeping blur of a plane by itself (He et al.'s guided filter).
fn guided(plane: &[f32], width: usize, height: usize, radius: usize) -> Vec<f32> {
    let blur = |p: &[f32]| box_blur(p, width, height, radius.max(1));
    let squares: Vec<f32> = plane.iter().map(|v| v * v).collect();
    let (mean, square_mean) = (blur(plane), blur(&squares));
    let (slope, offset): (Vec<f32>, Vec<f32>) = mean
        .iter()
        .zip(&square_mean)
        .map(|(&m, &s)| {
            let variance = (s - m * m).max(0.0);
            let slope = variance / (variance + EDGE);
            (slope, m - slope * m)
        })
        .unzip();
    let (slope, offset) = (blur(&slope), blur(&offset));
    plane
        .iter()
        .zip(slope.iter().zip(&offset))
        .map(|(v, (a, b))| a * v + b)
        .collect()
}

/// Mean over a (2r+1)² window, mirrored at the borders.
fn box_blur(plane: &[f32], width: usize, height: usize, radius: usize) -> Vec<f32> {
    let line = |source: &[f32], out: &mut [f32]| {
        let n = source.len() as isize;
        let r = radius as isize;
        let mirrored = |i: isize| {
            let i = i.rem_euclid(2 * n);
            f64::from(source[(if i < n { i } else { 2 * n - 1 - i }) as usize])
        };
        let mut sum: f64 = (-r..=r).map(mirrored).sum();
        for (i, o) in out.iter_mut().enumerate() {
            *o = (sum / (2 * r + 1) as f64) as f32;
            let i = i as isize;
            sum += mirrored(i + r + 1) - mirrored(i - r);
        }
    };
    // Blur the rows of `source`, written out as columns.
    let pass = |source: &[f32], w: usize, h: usize| {
        let mut rows = vec![0.0f32; source.len()];
        rows.par_chunks_mut(w)
            .zip(source.par_chunks(w))
            .for_each(|(out, row)| line(row, out));
        let mut turned = vec![0.0f32; source.len()];
        turned.par_chunks_mut(h).enumerate().for_each(|(x, out)| {
            for (y, o) in out.iter_mut().enumerate() {
                *o = rows[y * w + x];
            }
        });
        turned
    };
    pass(&pass(plane, width, height), height, width)
}

/// A pixel's place in the photo and the chosen tone, packed for the shared
/// functions: `place` = area brightness, clipped share, user exposure (EV);
/// `gains` = exposure, shadows, highlights; `finish` = strength, black,
/// detail.
impl AreaTone {
    pub(super) fn gains(&self) -> Rgb {
        [self.exposure, self.shadows, self.highlights]
    }

    pub(super) fn finish(&self) -> Rgb {
        [self.strength, self.black, self.detail]
    }
}

/// One camera pixel → sRGB-encoded display value. `user_ev` is the exposure
/// the matrix holds on top of the automatic anchor: the area masks do not
/// move with the Exposure slider.
pub(super) fn shade(
    camera: Rgb,
    params: &PixelParams,
    user_ev: f32,
    [base, clipped]: [f32; 2],
    tone: &AreaTone,
) -> Rgb {
    let scene = apply(&params.matrix, camera);
    if tone.strength <= 0.0 {
        return look::render(scene, &params.look);
    }
    shade_area(
        scene,
        [base, clipped, user_ev],
        tone.gains(),
        tone.finish(),
        params.look.recovery,
    )
}

/// Hue (OKLab degrees) → hue shift, chroma gain, lightness gain.
const COLOUR: [[f32; 4]; 15] = [
    [0.0, 2.0, 1.00, 1.03],
    [28.0, 3.0, 1.05, 1.06],
    [50.0, 2.0, 1.10, 1.04],
    [72.0, 0.0, 1.14, 1.03],
    [92.0, 0.0, 1.25, 1.04],
    [110.0, 2.0, 1.25, 1.03],
    [128.0, 3.0, 1.22, 1.01],
    [150.0, 2.0, 1.20, 1.00],
    [190.0, 0.0, 1.20, 1.00],
    [212.0, -2.0, 1.20, 0.99],
    [232.0, -5.0, 1.16, 0.97],
    [245.0, -5.0, 1.12, 0.95],
    [262.0, -1.0, 1.03, 0.98],
    [290.0, 0.0, 1.05, 1.00],
    [330.0, 0.0, 1.03, 1.00],
];

fn colour_at(hue: f32) -> Rgb {
    let next = COLOUR
        .iter()
        .position(|row| row[0] > hue)
        .unwrap_or(COLOUR.len());
    let from = COLOUR[next - 1];
    let mut to = COLOUR[next % COLOUR.len()];
    if next == COLOUR.len() {
        to[0] += 360.0;
    }
    let t = (hue - from[0]) / (to[0] - from[0]);
    std::array::from_fn(|k| from[k + 1] + (to[k + 1] - from[k + 1]) * t)
}

// Language glue, as in `look`: what GLSL has built in.
fn log2(v: f32) -> f32 {
    v.log2()
}
fn exp2(v: f32) -> f32 {
    v.exp2()
}
fn min(a: f32, b: f32) -> f32 {
    a.min(b)
}
fn abs(v: f32) -> f32 {
    v.abs()
}
fn sqrt(v: f32) -> f32 {
    v.sqrt()
}
fn cos(v: f32) -> f32 {
    v.cos()
}
fn sin(v: f32) -> f32 {
    v.sin()
}
fn mix(a: Rgb, b: Rgb, t: f32) -> Rgb {
    std::array::from_fn(|c| a[c] + (b[c] - a[c]) * t)
}
fn cube_root(v: f32) -> f32 {
    v.cbrt()
}
fn wrap(v: f32, period: f32) -> f32 {
    // Nearly every value is less than a turn away: the same bits, without
    // the slow remainder.
    if v >= 0.0 && v < period {
        v
    } else {
        v.rem_euclid(period)
    }
}
fn angle(y: f32, x: f32) -> f32 {
    y.atan2(x)
}

/// The area functions as GLSL, after the look's (`look::raw_fragment_shader`).
pub(super) fn glsl() -> String {
    let rows: Vec<String> = COLOUR
        .iter()
        .map(|[h, shift, chroma, light]| format!("vec4({h:?},{shift:?},{chroma:?},{light:?})"))
        .collect();
    let count = COLOUR.len();
    let glue = format!(
        "const vec4 COLOUR[{count}] = vec4[{count}]({});
vec3 colour_at(float hue) {{
    int i = 0;
    for (int k = 1; k < {count}; k++) if (COLOUR[k].x <= hue) i = k;
    vec4 a = COLOUR[i];
    vec4 b = COLOUR[(i + 1) % {count}];
    if (i == {count} - 1) b.x += 360.0;
    return mix(a.yzw, b.yzw, (hue - a.x) / (b.x - a.x));
}}
float cube_root(float v) {{ return pow(v, 1.0 / 3.0); }}
float wrap(float v, float period) {{ return mod(v, period); }}
float angle(float y, float x) {{ return atan(y, x); }}
",
        rows.join(", ")
    );
    look::to_glsl(
        &glue,
        &[("FLOOR", FLOOR), ("DEGREE", DEGREE)],
        SHARED_FUNCTIONS,
    )
}

/// One degree in radians.
const DEGREE: f32 = std::f32::consts::PI / 180.0;

look::shared_with_glsl! {
    fn fade(low: f32, high: f32, v: f32) -> f32 {
        let t: f32 = clamp((v - low) / (high - low), 0.0, 1.0);
        return t * t * (3.0 - 2.0 * t);
    }

    fn log_light(scene: Rgb) -> f32 {
        return log2(max(luminance(scene), exp2(FLOOR)));
    }

    /// Where the sensor's green is clipped, white balance leaves red and
    /// blue too strong: a pink highlight. There (`clipped`, from the map) a
    /// bright pixel whose green is lowest is pulled to neutral; pink
    /// subjects are not.
    fn keep_clipped_neutral(scene: Rgb, clipped: f32, user_ev: f32) -> Rgb {
        let low: f32 = min(scene[0], scene[2]);
        let bright: f32 = fade(0.6, 1.1, low * exp2(-user_ev));
        let pink: f32 = clipped * bright * fade(0.0, 0.04, (low - scene[1]) / max(low, 0.000001));
        let light: f32 = max(luminance(scene), low);
        return mix(scene, rgb(light, light, light), pink);
    }

    /// The area tone, the Scene2 look, the black point and a vibrance that
    /// leaves warm and already vivid colours alone.
    fn toned(scene: Rgb, place: Rgb, gains: Rgb, finish: Rgb, recovery: f32) -> Rgb {
        let strength: f32 = finish[0];
        let area: f32 = place[0] + gains[0];
        let lift: f32 = gains[1] * (1.0 - fade(-4.6, -2.0, area)) * fade(-9.5, -5.5, area);
        let pull: f32 = gains[2] * fade(-2.0, 1.3, area);
        let detail: f32 = finish[2]
            * (log_light(scene) - place[2] - place[0])
            * fade(-6.0, -4.0, area)
            * (1.0 - fade(-1.5, 0.5, area));
        let gain: f32 = exp2(strength * (gains[0] + lift - pull + detail));
        let lit: Rgb = look(
            rgb(scene[0] * gain, scene[1] * gain, scene[2] * gain),
            min(recovery + 0.25 * strength, 1.0),
        );
        let black: f32 = finish[1] * strength;
        let shown: Rgb = rgb(
            clamp((lit[0] - black) / (1.0 - black), 0.0, 1.0),
            clamp((lit[1] - black) / (1.0 - black), 0.0, 1.0),
            clamp((lit[2] - black) / (1.0 - black), 0.0, 1.0),
        );
        let high: f32 = max(max(shown[0], shown[1]), shown[2]);
        let low: f32 = min(min(shown[0], shown[1]), shown[2]);
        let saturation: f32 = (high - low) / max(high, 0.05);
        let warm: f32 = pick(shown[0] >= shown[1], fade(0.0, 0.10, shown[0] - shown[2]), 0.0);
        let vibrance: f32 = 1.0 + strength * 0.30 * (1.0 - saturation) * (1.0 - 0.8 * warm);
        let y: f32 = luminance(shown);
        return rgb(
            clamp(y + (shown[0] - y) * vibrance, 0.0, 1.0),
            clamp(y + (shown[1] - y) * vibrance, 0.0, 1.0),
            clamp(y + (shown[2] - y) * vibrance, 0.0, 1.0),
        );
    }

    /// Signed difference of two hues, -180..180.
    fn turn(degrees: f32) -> f32 {
        return wrap(degrees + 180.0, 360.0) - 180.0;
    }

    /// Linear sRGB → OKLab lightness, chroma, hue in degrees (Ottosson 2020).
    fn to_lch(c: Rgb) -> Rgb {
        let p: f32 = cube_root(max(0.41222147 * c[0] + 0.53633254 * c[1] + 0.051445993 * c[2], 0.0));
        let q: f32 = cube_root(max(0.2119035 * c[0] + 0.6806995 * c[1] + 0.10739696 * c[2], 0.0));
        let r: f32 = cube_root(max(0.08830246 * c[0] + 0.28171884 * c[1] + 0.6299787 * c[2], 0.0));
        let l: f32 = 0.21045426 * p + 0.7936178 * q - 0.004072047 * r;
        let a: f32 = 1.9779985 * p - 2.4285922 * q + 0.4505937 * r;
        let b: f32 = 0.025904037 * p + 0.78277177 * q - 0.80867577 * r;
        return rgb(l, sqrt(a * a + b * b), wrap(angle(b, a) / DEGREE, 360.0));
    }

    /// OKLab → linear sRGB.
    fn from_lab(l: f32, a: f32, b: f32) -> Rgb {
        let p: f32 = l + 0.39633778 * a + 0.21580376 * b;
        let q: f32 = l - 0.105561346 * a - 0.06385417 * b;
        let r: f32 = l - 0.08948418 * a - 1.2914855 * b;
        let x: f32 = p * p * p;
        let y: f32 = q * q * q;
        let z: f32 = r * r * r;
        return rgb(
            4.0767417 * x - 3.3077116 * y + 0.23096994 * z,
            -1.268438 * x + 2.6097574 * y - 0.3413194 * z,
            -0.0041960863 * x - 0.7034186 * y + 1.7076147 * z,
        );
    }

    /// `share`, raised by `step` when that much of the chroma fits sRGB.
    /// `along` and `up`: the cosine and sine of the hue.
    fn widen(share: f32, step: f32, l: f32, c: f32, along: f32, up: f32) -> f32 {
        let tried: f32 = c * (share + step);
        let v: Rgb = from_lab(l, tried * along, tried * up);
        let low: f32 = min(min(v[0], v[1]), v[2]);
        let high: f32 = max(max(v[0], v[1]), v[2]);
        return pick(low >= -0.002 && high <= 1.002, share + step, share);
    }

    /// Linear sRGB of an OKLCh colour, less colourful until it fits sRGB:
    /// lightness and hue hold. Eleven halvings: with fewer, CPU and GPU
    /// rounding end on visibly different dark channels.
    fn in_gamut(l: f32, c: f32, h: f32) -> Rgb {
        let along: f32 = cos(h * DEGREE);
        let up: f32 = sin(h * DEGREE);
        if (widen(0.0, 1.0, l, c, along, up) > 0.5) {
            return from_lab(l, c * along, c * up);
        }
        let a: f32 = widen(0.0, 0.5, l, c, along, up);
        let b: f32 = widen(a, 0.25, l, c, along, up);
        let d: f32 = widen(b, 0.125, l, c, along, up);
        let e: f32 = widen(d, 0.0625, l, c, along, up);
        let f: f32 = widen(e, 0.03125, l, c, along, up);
        let g: f32 = widen(f, 0.015625, l, c, along, up);
        let i: f32 = widen(g, 0.0078125, l, c, along, up);
        let j: f32 = widen(i, 0.00390625, l, c, along, up);
        let k: f32 = widen(j, 0.001953125, l, c, along, up);
        let m: f32 = widen(k, 0.0009765625, l, c, along, up);
        let n: f32 = widen(m, 0.00048828125, l, c, along, up);
        let kept: f32 = c * n;
        return from_lab(l, kept * along, kept * up);
    }

    /// The look bends vivid warm hues towards red: give them the camera's
    /// hue back, then shift hue, chroma and lightness by [`COLOUR`].
    fn colour(scene: Rgb, shown: Rgb, strength: f32) -> Rgb {
        let from: Rgb = to_lch(rgb(decode_srgb(shown[0]), decode_srgb(shown[1]), decode_srgb(shown[2])));
        let l: f32 = from[0];
        let c: f32 = from[1];
        let camera: Rgb = to_lch(rgb(max(scene[0], 0.0), max(scene[1], 0.0), max(scene[2], 0.0)));
        let bent: f32 = turn(camera[2] - from[2]);
        let vivid: f32 = pick(
            abs(bent) < 25.0,
            fade(0.08, 0.16, c) * (1.0 - fade(70.0, 110.0, abs(turn(from[2] - 30.0)))),
            0.0,
        );
        let h: f32 = wrap(from[2] + bent * vivid * strength, 360.0);
        let change: Rgb = colour_at(h);
        let weight: f32 = fade(0.015, 0.06, c) * fade(0.18, 0.35, l) * strength;
        // Soft warm colours are skin: change them little.
        let warm: f32 = 1.0 - fade(78.0, 92.0, abs(wrap(h + 20.0, 360.0) - 20.0));
        let skin: f32 = warm * (1.0 - fade(0.11, 0.17, c));
        // Vivid greens need no more; a recovered hazy sky stays soft.
        let green: f32 = fade(0.09, 0.16, c) * fade(85.0, 100.0, h) * (1.0 - fade(165.0, 185.0, h));
        let chroma: f32 = (change[1] - 1.0) * (1.0 - 0.6 * skin) * (1.0 - green) * weight;
        let sky: f32 = fade(195.0, 215.0, h) * (1.0 - fade(265.0, 285.0, h));
        let pale: f32 = 0.38 * strength * fade(0.70, 0.82, l) * sky;
        let light: f32 = l * (1.0 + (change[2] - 1.0) * weight * (1.0 - fade(0.90, 0.99, l)));
        let fitted: Rgb = in_gamut(
            min(light, 1.0),
            c * (1.0 + chroma) * (1.0 - pale),
            h + change[0] * (1.0 - 0.8 * skin) * weight,
        );
        let encoded: Rgb = rgb(encode_srgb(fitted[0]), encode_srgb(fitted[1]), encode_srgb(fitted[2]));
        // A grey has no hue to shift.
        return mix(shown, encoded, pick(c < 0.00001, 0.0, 1.0));
    }

    /// Scene-linear sRGB → display value with the area tone.
    fn shade_area(scene: Rgb, place: Rgb, gains: Rgb, finish: Rgb, recovery: f32) -> Rgb {
        let kept: Rgb = mix(scene, keep_clipped_neutral(scene, place[1], place[2]), finish[0]);
        return colour(kept, toned(kept, place, gains, finish, recovery), finish[0]);
    }
}

#[cfg(test)]
mod tests {
    use super::super::pixel::{render_float, render_float_draft, render_float_half};
    use super::*;

    const TONE: AreaTone = AreaTone {
        strength: 1.0,
        exposure: 0.0,
        shadows: 1.5,
        highlights: 1.2,
        black: 0.0,
        detail: 0.12,
    };

    /// Grey left half at `dark`, right half at `bright`, times the neutral.
    fn halves(dark: f32, bright: f32) -> CameraImage {
        let (width, height) = (400, 200);
        let mut frame = crate::develop::test_camera(Vec::new(), 5500.0);
        frame.pixels = (0..width * height)
            .map(|i| {
                let level = if i % width < width / 2 { dark } else { bright };
                frame.as_shot_neutral.map(|n| n * level)
            })
            .collect();
        (frame.width, frame.height) = (width as u32, height as u32);
        frame
    }

    fn params(frame: &CameraImage, area: Option<AreaTone>) -> PixelParams {
        let raw = RawParams {
            area,
            ..Default::default()
        };
        PixelParams::new(frame, &raw).unwrap()
    }

    fn render(frame: &CameraImage, area: Option<AreaTone>) -> image::Rgba32FImage {
        render_float(frame, &params(frame, area), &|| false).unwrap()
    }

    #[test]
    fn dark_areas_open_bright_areas_come_down_and_greys_stay_grey() {
        let frame = halves(0.03, 1.2);
        let (plain, toned) = (render(&frame, None), render(&frame, Some(TONE)));
        for (x, brighter) in [(50, true), (350, false)] {
            let (before, after) = (plain.get_pixel(x, 100), toned.get_pixel(x, 100));
            assert_eq!(
                after[1] > before[1] + 0.02,
                brighter,
                "{before:?} {after:?}"
            );
            assert_eq!(
                after[1] < before[1] - 0.02,
                !brighter,
                "{before:?} {after:?}"
            );
            assert!((after[0] - after[2]).abs() < 0.01, "{after:?}");
        }
    }

    /// The same small dark thing is lifted in a dark area and left alone in
    /// a bright one: the area decides, not the pixel.
    #[test]
    fn the_area_decides_the_lift() {
        let mut frame = halves(0.03, 1.0);
        let dark = frame.pixels[100 * 400 + 50];
        frame.pixels[100 * 400 + 350] = dark;
        let toned = render(&frame, Some(TONE));
        assert!(toned.get_pixel(50, 100)[1] > toned.get_pixel(350, 100)[1] + 0.05);
    }

    #[test]
    fn no_strength_is_the_plain_picture_to_the_bit() {
        let frame = halves(0.03, 1.2);
        let off = AreaTone {
            strength: 0.0,
            ..TONE
        };
        assert_eq!(render(&frame, Some(off)), render(&frame, None));
    }

    /// Thumbnail, viewer and export sizes sample one map at the same place.
    #[test]
    fn every_output_size_shows_the_same_tones() {
        let frame = halves(0.03, 1.2);
        let params = params(&frame, Some(TONE));
        let full = render_float(&frame, &params, &|| false).unwrap();
        let half = render_float_half(&frame, &params, &|| false).unwrap();
        let draft = render_float_draft(&frame, &params, 8, &|| false).unwrap();
        for x in [4u32, 60, 180, 220, 300, 396] {
            let want = full.get_pixel(x, 100)[1];
            for (name, got) in [
                ("half", half.get_pixel(x / 2, 50)[1]),
                ("draft", draft.get_pixel(x / 8, 12)[1]),
            ] {
                assert!((got - want).abs() < 0.004, "{name} at {x}: {got} {want}");
            }
        }
    }

    /// Sun glitter: single clipped photosites between darker ones. The pink
    /// they leave must go at every output size, and a pink subject stay.
    #[test]
    fn clipped_glitter_turns_neutral_and_a_pink_subject_does_not() {
        let glitter = |green: f32| {
            let mut frame = halves(0.3, 0.3);
            let pink = [0.95, 0.75, 1.0].map(|v| v * green);
            for (i, pixel) in frame.pixels.iter_mut().enumerate() {
                let clipped = i % 4 == 0;
                *pixel = std::array::from_fn(|c| {
                    let level = if clipped { 1.0 / 0.75 } else { 1.0 };
                    frame.as_shot_neutral[c] / frame.as_shot_neutral[1] * pink[c] * level
                });
            }
            let toned = params(&frame, Some(TONE));
            let shown = render_float_draft(&frame, &toned, 4, &|| false).unwrap();
            let [r, g, b, _] = shown.get_pixel(50, 25).0;
            r.min(b) - g
        };
        let (clipped, unclipped) = (glitter(1.6), glitter(0.9));
        assert!(clipped < 0.01, "clipped highlight: {clipped}");
        assert!(unclipped > 0.03, "pink subject: {unclipped}");
    }

    #[test]
    fn oklab_round_trips() {
        for rgb in [[0.8, 0.2, 0.05], [0.1, 0.3, 0.9], [0.4, 0.4, 0.4]] {
            let [l, c, h] = to_lch(rgb);
            let back = from_lab(l, c * cos(h * DEGREE), c * sin(h * DEGREE));
            assert!(rgb.iter().zip(back).all(|(a, b)| (a - b).abs() < 1e-3));
        }
    }
}
