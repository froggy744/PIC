//! Camera profiles: how a camera's RGB relates to colour (candidate 45, #282).
//!
//! A [`CameraProfile`] holds every calibration the file carries (each an
//! illuminant with its XYZ→camera matrix, and a slot for a DNG forward
//! matrix, which rawler does not expose yet), so profiles are not limited to
//! two illuminants or to Nikon. Two consumers:
//! - Legacy1 asks for its pre-45 matrix ([`CameraProfile::legacy1_xyz_to_camera`],
//!   [`sensor_to_scene_matrix`]); that arithmetic is unchanged (gate A1).
//! - Scene2 asks for [`CameraProfile::scene2_camera_to_working`]: white
//!   balance in camera space first (the camera neutral becomes 1,1,1), then
//!   the calibration interpolated at the scene white (in mireds between the
//!   bracketing illuminants), Bradford adaptation to D65, and linear
//!   Rec.2020. Never WB after the matrix.
//!
//! Formulas are from published colourimetry (CIE, IEC 61966-2-1, ITU-R
//! BT.2020, the DNG specification's interpolation scheme); no code copied.

use anyhow::{Context, Result};
use rawler::imgop::chromatic_adaption::adapt_bradford;
use rawler::imgop::xyz::{Illuminant, CIE_1931_TRISTIMULUS_A, CIE_1931_TRISTIMULUS_D65};

pub(super) type CameraMatrix = [[f32; 3]; 3];

pub(super) fn matrix_from_flat(values: &[f32]) -> Option<CameraMatrix> {
    let values: &[f32; 9] = values.try_into().ok()?;
    let result = std::array::from_fn(|row| std::array::from_fn(|column| values[row * 3 + column]));
    values.iter().all(|v| v.is_finite()).then_some(result)
}

fn sensor_white_ratio(matrix: &CameraMatrix, white_xyz: [f32; 3]) -> Option<[f32; 2]> {
    let sensor_response = std::array::from_fn::<f32, 3, _>(|row| {
        (0..3)
            .map(|column| matrix[row][column] * white_xyz[column])
            .sum()
    });
    let [red, green, blue] = sensor_response;
    (red > 0.0 && green > 0.0 && blue > 0.0).then_some([red / green, blue / green])
}

/// Use recorded *as-shot* camera-neutral response as a rough estimator of
/// where the scene lies between the two camera calibration illuminants.
/// Endpoints come from the NEF's own colour matrices and published CIE white
/// tristimulus values. No known photo pixels or camera JPEG are involved.
///
/// This interpolation is a guarded engineering candidate, not a claim to
/// exactly reproduce Adobe DNG dual-illuminant colour calibration.
fn illuminant_a_fraction(wb: [f32; 4], a: &CameraMatrix, d65: &CameraMatrix) -> Option<f32> {
    if wb[..3].iter().any(|v| !v.is_finite() || *v <= 0.0) {
        return None;
    }
    let a_response = sensor_white_ratio(a, CIE_1931_TRISTIMULUS_A)?;
    let d_response = sensor_white_ratio(d65, CIE_1931_TRISTIMULUS_D65)?;
    let target = [wb[1] / wb[0], wb[1] / wb[2]];
    if target.iter().any(|v| !v.is_finite() || *v <= 0.0) {
        return None;
    }
    let x = a_response.map(f32::ln);
    let y = d_response.map(f32::ln);
    let t = target.map(f32::ln);
    let direction = [x[0] - y[0], x[1] - y[1]];
    let denom = direction[0] * direction[0] + direction[1] * direction[1];
    if denom < 1e-5 || !denom.is_finite() {
        return None;
    }
    let projection = ((t[0] - y[0]) * direction[0] + (t[1] - y[1]) * direction[1]) / denom;
    projection.is_finite().then_some(projection.clamp(0.0, 1.0))
}

// Published IEC sRGB primary transformation into CIE XYZ with D65 white.
// The inverse of the camera's XYZ->sensor profile is the physical basis for
// transforming neutralized camera RGB back into a display colour space.
pub(super) const SRGB_TO_XYZ: CameraMatrix = [
    [0.4124564, 0.3575761, 0.1804375],
    [0.2126729, 0.7151522, 0.0721750],
    [0.0193339, 0.1191920, 0.9503041],
];

pub(super) fn multiply_matrix(left: &CameraMatrix, right: &CameraMatrix) -> CameraMatrix {
    std::array::from_fn(|row| {
        std::array::from_fn(|column| (0..3).map(|k| left[row][k] * right[k][column]).sum())
    })
}

pub(super) fn invert_matrix(m: &CameraMatrix) -> Option<CameraMatrix> {
    // Cofactors for a real 3x3 linear transform. All terms are evaluated
    // directly here, independently of any external RAW renderer.
    let a = m[0][0];
    let b = m[0][1];
    let c = m[0][2];
    let d = m[1][0];
    let e = m[1][1];
    let f = m[1][2];
    let g = m[2][0];
    let h = m[2][1];
    let i = m[2][2];
    let a11 = e * i - f * h;
    let a12 = c * h - b * i;
    let a13 = b * f - c * e;
    let a21 = f * g - d * i;
    let a22 = a * i - c * g;
    let a23 = c * d - a * f;
    let a31 = d * h - e * g;
    let a32 = b * g - a * h;
    let a33 = a * e - b * d;
    let det = a * a11 + b * a21 + c * a31;
    if !det.is_finite() || det.abs() < 1e-7 {
        return None;
    }
    let adj = [[a11, a12, a13], [a21, a22, a23], [a31, a32, a33]];
    let inverse = adj.map(|row| row.map(|value| value / det));
    inverse
        .iter()
        .flatten()
        .all(|v| v.is_finite())
        .then_some(inverse)
}

/// Return a matrix that maps white-balanced sensor channels to scene-linear
/// sRGB. Normalize each camera response to a unit D65 neutral first, so
/// equal neutralized camera signals yield equal linear display channels.
///
/// Unlike the existing renderer this matrix never clips the sensor values;
/// highlight rolloff happens later and all steps use floating-point buffers.
pub(super) fn sensor_to_scene_matrix(xyz_to_camera: &CameraMatrix) -> Option<CameraMatrix> {
    let mut rgb_to_camera = multiply_matrix(xyz_to_camera, &SRGB_TO_XYZ);
    for row in &mut rgb_to_camera {
        let white = row.iter().sum::<f32>();
        if !white.is_finite() || white <= 0.00001 {
            return None;
        }
        for element in row {
            *element /= white;
        }
    }
    invert_matrix(&rgb_to_camera)
}

/// One calibration carried by the file.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Calibration {
    pub(super) illuminant: Illuminant,
    /// `None`: the file has this calibration but its matrix is unusable.
    pub(super) xyz_to_camera: Option<CameraMatrix>,
    /// DNG ForwardMatrix for this illuminant; rawler does not expose it yet.
    pub(super) forward: Option<CameraMatrix>,
}

/// Identifies a profile's calibration data, for cache keys (used from 45.3).
#[cfg_attr(not(test), allow(dead_code))]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) struct ProfileId(u64);

/// The colour calibrations of one camera (from one decoded file).
#[derive(Clone, Debug, PartialEq)]
pub(super) struct CameraProfile {
    /// Sorted by illuminant code, so the id does not depend on map order.
    calibrations: Vec<Calibration>,
}

impl CameraProfile {
    pub(super) fn from_raw(raw: &rawler::RawImage) -> Self {
        Self::new(
            raw.color_matrix
                .iter()
                .map(|(illuminant, flat)| Calibration {
                    illuminant: *illuminant,
                    xyz_to_camera: matrix_from_flat(flat),
                    forward: None,
                })
                .collect(),
        )
    }

    pub(super) fn new(mut calibrations: Vec<Calibration>) -> Self {
        calibrations.sort_by_key(|c| u16::from(c.illuminant));
        Self { calibrations }
    }

    #[cfg_attr(not(test), allow(dead_code))]
    pub(super) fn id(&self) -> ProfileId {
        let mut hasher = blake3::Hasher::new();
        for calibration in &self.calibrations {
            hasher.update(&u16::from(calibration.illuminant).to_le_bytes());
            for matrix in [&calibration.xyz_to_camera, &calibration.forward] {
                match matrix {
                    Some(m) => m.iter().flatten().for_each(|v| {
                        hasher.update(&v.to_bits().to_le_bytes());
                    }),
                    None => {
                        hasher.update(b"none");
                    }
                }
            }
        }
        let hash = hasher.finalize();
        ProfileId(u64::from_le_bytes(hash.as_bytes()[..8].try_into().unwrap()))
    }

    /// `None` when absent, `Some(None)` when present but unusable.
    fn matrix(&self, illuminant: Illuminant) -> Option<Option<CameraMatrix>> {
        self.calibrations
            .iter()
            .find(|c| c.illuminant == illuminant)
            .map(|c| c.xyz_to_camera)
    }

    /// Legacy1's XYZ→camera matrix, exactly as before candidate 45: the D65
    /// matrix, moved toward the Bradford-adapted A matrix by how far the
    /// as-shot white lies toward A (the weight is returned for tracing).
    /// The pre-45 code wrote this into the decoded file's D65 slot.
    pub(super) fn legacy1_xyz_to_camera(
        &self,
        wb: [f32; 4],
    ) -> (Result<CameraMatrix>, Option<f32>) {
        let blended = (|| {
            let a = self.matrix(Illuminant::A)??;
            let d65 = self.matrix(Illuminant::D65)??;
            let fraction = illuminant_a_fraction(wb, &a, &d65)?;
            let adapted_a = adapt_bradford(&Illuminant::A, &Illuminant::D65, &a);
            let blended: CameraMatrix = std::array::from_fn(|i| {
                std::array::from_fn(|j| d65[i][j] * (1.0 - fraction) + adapted_a[i][j] * fraction)
            });
            if blended.iter().flatten().any(|v| !v.is_finite()) {
                return None;
            }
            Some((blended, fraction))
        })();
        match blended {
            Some((matrix, fraction)) => (Ok(matrix), Some(fraction)),
            None => {
                let matrix = self
                    .matrix(Illuminant::D65)
                    .context("Nikon NEF has no D65 camera colour matrix")
                    .and_then(|m| {
                        m.context("Nikon NEF contains an invalid D65 camera colour matrix")
                    });
                (matrix, None)
            }
        }
    }
}

// ---- Scene2 (used from stage 45.4; computed in f64, applied in f32) ----

type Matrix64 = [[f64; 3]; 3];

/// ITU-R BT.2020 primaries with D65 white, linear RGB → CIE XYZ.
const REC2020_TO_XYZ: Matrix64 = [
    [0.636_958_0, 0.144_616_9, 0.168_881_0],
    [0.262_700_2, 0.677_998_1, 0.059_301_7],
    [0.000_000_0, 0.028_072_7, 1.060_985_1],
];
/// IEC 61966-2-1 sRGB primaries with D65 white, linear RGB → CIE XYZ.
const SRGB_TO_XYZ64: Matrix64 = [
    [0.412_456_4, 0.357_576_1, 0.180_437_5],
    [0.212_672_9, 0.715_152_2, 0.072_175_0],
    [0.019_333_9, 0.119_192_0, 0.950_304_1],
];
/// Bradford cone response (published constants).
const BRADFORD: Matrix64 = [
    [0.8951, 0.2664, -0.1614],
    [-0.7502, 1.7135, 0.0367],
    [0.0389, -0.0685, 1.0296],
];
/// CIE 1931 chromaticities of D65 and D50.
const D65_XY: [f64; 2] = [0.312_7, 0.329_0];
const D50_XY: [f64; 2] = [0.345_7, 0.358_5];

fn mul64(a: &Matrix64, b: &Matrix64) -> Matrix64 {
    std::array::from_fn(|r| std::array::from_fn(|c| (0..3).map(|k| a[r][k] * b[k][c]).sum()))
}

fn apply64(m: &Matrix64, v: [f64; 3]) -> [f64; 3] {
    std::array::from_fn(|r| (0..3).map(|k| m[r][k] * v[k]).sum())
}

fn invert64(m: &Matrix64) -> Option<Matrix64> {
    let det = m[0][0] * (m[1][1] * m[2][2] - m[1][2] * m[2][1])
        - m[0][1] * (m[1][0] * m[2][2] - m[1][2] * m[2][0])
        + m[0][2] * (m[1][0] * m[2][1] - m[1][1] * m[2][0]);
    if !det.is_finite() || det.abs() < 1e-12 {
        return None;
    }
    let cof =
        |r0: usize, r1: usize, c0: usize, c1: usize| m[r0][c0] * m[r1][c1] - m[r0][c1] * m[r1][c0];
    let adj = [
        [cof(1, 2, 1, 2), -cof(0, 2, 1, 2), cof(0, 1, 1, 2)],
        [-cof(1, 2, 0, 2), cof(0, 2, 0, 2), -cof(0, 1, 0, 2)],
        [cof(1, 2, 0, 1), -cof(0, 2, 0, 1), cof(0, 1, 0, 1)],
    ];
    Some(adj.map(|row| row.map(|v| v / det)))
}

fn to64(m: &CameraMatrix) -> Matrix64 {
    m.map(|row| row.map(f64::from))
}

fn xy_to_xyz([x, y]: [f64; 2]) -> [f64; 3] {
    [x / y, 1.0, (1.0 - x - y) / y]
}

fn xyz_to_xy(v: [f64; 3]) -> Option<[f64; 2]> {
    let sum = v[0] + v[1] + v[2];
    (sum.is_finite() && sum > 0.0).then(|| [v[0] / sum, v[1] / sum])
}

/// Correlated colour temperature of a chromaticity (McCamy), kept inside
/// the range the calibrations interpolate over.
fn temperature([x, y]: [f64; 2]) -> f64 {
    let n = (x - 0.3320) / (0.1858 - y);
    (449.0 * n.powi(3) + 3525.0 * n.powi(2) + 6823.3 * n + 5520.33).clamp(2000.0, 12500.0)
}

/// Temperature of a calibration illuminant (DNG specification's table),
/// `None` for illuminants that cannot be placed on that scale.
fn illuminant_temperature(illuminant: Illuminant) -> Option<f64> {
    use Illuminant::*;
    Some(match illuminant {
        A | Tungsten | IsoStudioTungsten => 2856.0,
        B => 4874.0,
        C => 6774.0,
        D50 | DaylightWhiteFluorescent => 5003.0,
        D55 | Daylight | Flash | FineWeather => 5503.0,
        D65 | CloudyWeather | DaylightFluorescent => 6504.0,
        D75 | Shade => 7504.0,
        CoolWhiteFluorescent | Fluorescent => 4230.0,
        WhiteFluorescent => 3450.0,
        Unknown => return None,
    })
}

/// CIE 1960 UCS (u, v) of a chromaticity.
fn xy_to_uv([x, y]: [f64; 2]) -> [f64; 2] {
    let d = -2.0 * x + 12.0 * y + 3.0;
    [4.0 * x / d, 6.0 * y / d]
}

fn uv_to_xy([u, v]: [f64; 2]) -> [f64; 2] {
    let d = 2.0 * u - 8.0 * v + 4.0;
    [3.0 * u / d, 2.0 * v / d]
}

/// Chromaticity of a black body (Planckian locus), Kim et al.'s published
/// cubic approximation, valid 1667-25000 K.
fn planckian_xy(kelvin: f64) -> [f64; 2] {
    let t = kelvin.clamp(1667.0, 25000.0);
    let (t1, t2, t3) = (1e3 / t, 1e6 / (t * t), 1e9 / (t * t * t));
    let x = if t <= 4000.0 {
        -0.266_123_9 * t3 - 0.234_358_9 * t2 + 0.877_695_6 * t1 + 0.179_910
    } else {
        -3.025_846_9 * t3 + 2.107_037_9 * t2 + 0.222_634_7 * t1 + 0.240_390
    };
    let y = if t <= 2222.0 {
        -1.106_381_4 * x.powi(3) - 1.348_110_20 * x * x + 2.185_558_32 * x - 0.202_196_83
    } else if t <= 4000.0 {
        -0.954_947_6 * x.powi(3) - 1.374_185_93 * x * x + 2.091_370_15 * x - 0.167_488_67
    } else {
        3.081_758_0 * x.powi(3) - 5.873_386_70 * x * x + 3.751_129_97 * x - 0.370_014_83
    };
    [x, y]
}

/// Unit normal to the locus in (u, v), pointing toward green (+Duv).
fn locus_normal(kelvin: f64) -> [f64; 2] {
    let mired = 1e6 / kelvin;
    let a = xy_to_uv(planckian_xy(1e6 / (mired - 0.5)));
    let b = xy_to_uv(planckian_xy(1e6 / (mired + 0.5)));
    let (du, dv) = (b[0] - a[0], b[1] - a[1]);
    let length = (du * du + dv * dv).sqrt();
    // Tangent points toward lower temperature (redder, larger u); its left
    // normal points toward larger v (green).
    [-dv / length, du / length]
}

/// Tint unit: Duv × 1000, positive = magenta (below the locus), the way
/// photo editors label it.
const TINT_PER_DUV: f64 = 1000.0;

/// White chromaticity for a colour temperature and tint.
pub(super) fn white_xy(kelvin: f32, tint: f32) -> [f64; 2] {
    let kelvin = f64::from(kelvin).clamp(1667.0, 25000.0);
    let duv = -f64::from(tint) / TINT_PER_DUV;
    let base = xy_to_uv(planckian_xy(kelvin));
    let normal = locus_normal(kelvin);
    uv_to_xy([base[0] + duv * normal[0], base[1] + duv * normal[1]])
}

/// Colour temperature and tint of a white chromaticity: the nearest point
/// of the locus (searched in mireds), and the signed distance from it.
#[cfg_attr(not(test), allow(dead_code))] // the editor shows it from 45.5
pub(super) fn kelvin_tint(xy: [f64; 2]) -> (f32, f32) {
    let uv = xy_to_uv(xy);
    let distance = |mired: f64| {
        let p = xy_to_uv(planckian_xy(1e6 / mired));
        (p[0] - uv[0]).powi(2) + (p[1] - uv[1]).powi(2)
    };
    let (mut lo, mut hi) = (40.0f64, 600.0f64);
    let best = (40..=600)
        .map(f64::from)
        .min_by(|a, b| distance(*a).total_cmp(&distance(*b)))
        .unwrap();
    lo = lo.max(best - 1.0);
    hi = hi.min(best + 1.0);
    for _ in 0..60 {
        let (m1, m2) = (lo + (hi - lo) / 3.0, hi - (hi - lo) / 3.0);
        if distance(m1) < distance(m2) {
            hi = m2;
        } else {
            lo = m1;
        }
    }
    let kelvin = 1e6 / ((lo + hi) / 2.0);
    let base = xy_to_uv(planckian_xy(kelvin));
    let normal = locus_normal(kelvin);
    let duv = (uv[0] - base[0]) * normal[0] + (uv[1] - base[1]) * normal[1];
    (kelvin as f32, (-duv * TINT_PER_DUV) as f32)
}

/// Camera neutral (the white's camera response, green = 1) from the
/// decoder's white-balance multipliers.
#[cfg_attr(not(test), allow(dead_code))]
pub(super) fn neutral_from_wb(wb: [f32; 4]) -> Option<[f32; 3]> {
    let wb = [wb[0], wb[1], wb[2]];
    wb.iter()
        .all(|v| v.is_finite() && *v > 0.0)
        .then(|| wb.map(|v| wb[1] / v))
}

#[cfg_attr(not(test), allow(dead_code))]
impl CameraProfile {
    /// Usable calibrations placed on the temperature scale, coolest first.
    fn placed(&self) -> Vec<(f64, Matrix64)> {
        let mut placed: Vec<_> = self
            .calibrations
            .iter()
            .filter_map(|c| {
                Some((
                    illuminant_temperature(c.illuminant)?,
                    to64(c.xyz_to_camera.as_ref()?),
                ))
            })
            .collect();
        placed.sort_by(|a, b| a.0.total_cmp(&b.0));
        placed.dedup_by(|a, b| a.0 == b.0);
        placed
    }

    /// XYZ→camera at a temperature: the nearest calibration outside the
    /// calibrated range, else linear in mireds between the bracketing two.
    fn xyz_to_camera_at(placed: &[(f64, Matrix64)], kelvin: f64) -> Matrix64 {
        let (first, last) = (placed[0], placed[placed.len() - 1]);
        if kelvin <= first.0 {
            return first.1;
        }
        if kelvin >= last.0 {
            return last.1;
        }
        let upper = placed.iter().position(|(t, _)| *t >= kelvin).unwrap();
        let (t1, m1) = placed[upper - 1];
        let (t2, m2) = placed[upper];
        let w = (1.0 / kelvin - 1.0 / t2) / (1.0 / t1 - 1.0 / t2);
        std::array::from_fn(|r| std::array::from_fn(|c| w * m1[r][c] + (1.0 - w) * m2[r][c]))
    }

    /// The scene white for a camera neutral, and the calibration at it: the
    /// white and the interpolation depend on each other, so iterate.
    fn white_for_neutral(&self, neutral: [f32; 3]) -> Result<([f64; 2], Matrix64)> {
        let placed = self.placed();
        anyhow::ensure!(
            !placed.is_empty(),
            "camera has no usable colour calibration"
        );
        let neutral = neutral.map(f64::from);
        let mut xy = D50_XY;
        let mut matrix = Self::xyz_to_camera_at(&placed, temperature(xy));
        for _ in 0..30 {
            let camera_to_xyz = invert64(&matrix).context("camera colour matrix is singular")?;
            let next = xyz_to_xy(apply64(&camera_to_xyz, neutral))
                .context("camera neutral has no white")?;
            let moved = (next[0] - xy[0]).abs() + (next[1] - xy[1]).abs();
            xy = next;
            matrix = Self::xyz_to_camera_at(&placed, temperature(xy));
            if moved < 1e-7 {
                break;
            }
        }
        Ok((xy, matrix))
    }

    /// The camera's response to a white of chromaticity `xy` (green = 1),
    /// through the calibration interpolated at that white: the camera
    /// neutral for a chosen white balance.
    pub(super) fn neutral_for_white(&self, xy: [f64; 2]) -> Result<[f32; 3]> {
        let placed = self.placed();
        anyhow::ensure!(
            !placed.is_empty(),
            "camera has no usable colour calibration"
        );
        let m = Self::xyz_to_camera_at(&placed, temperature(xy));
        let n = apply64(&m, xy_to_xyz(xy));
        anyhow::ensure!(
            n.iter().all(|v| v.is_finite() && *v > 0.0),
            "camera has no positive response to this white"
        );
        Ok([n[0] / n[1], 1.0, n[2] / n[1]].map(|v| v as f32))
    }

    /// The white chromaticity a camera neutral stands for (inverse of
    /// [`Self::neutral_for_white`]); gives the as-shot temperature and tint.
    pub(super) fn white_of_neutral(&self, neutral: [f32; 3]) -> Result<[f64; 2]> {
        Ok(self.white_for_neutral(neutral)?.0)
    }

    /// The camera's response to a D65 white (green = 1): the white balance
    /// used when a file records no as-shot white.
    pub(super) fn reference_neutral(&self) -> Option<[f32; 3]> {
        let placed = self.placed();
        if placed.is_empty() {
            return None;
        }
        let m = Self::xyz_to_camera_at(&placed, 6504.0);
        let n = apply64(&m, xy_to_xyz(D65_XY));
        (n.iter().all(|v| v.is_finite() && *v > 0.0))
            .then(|| [n[0] / n[1], 1.0, n[2] / n[1]].map(|v| v as f32))
    }

    /// Matrix from white-balanced camera RGB (the camera neutral scaled to
    /// 1,1,1) to scene-linear Rec.2020 with D65 white: white balance happens
    /// in camera space *before* this matrix. The neutral maps to Rec.2020
    /// (1,1,1) at luminance 1.
    pub(super) fn scene2_camera_to_working(&self, neutral: [f32; 3]) -> Result<CameraMatrix> {
        let (white_xy, xyz_to_camera) = self.white_for_neutral(neutral)?;
        let camera_to_xyz = invert64(&xyz_to_camera).context("camera colour matrix is singular")?;
        // White-balanced camera c' is c / neutral, so camera = diag(neutral) c'.
        let neutral = neutral.map(f64::from);
        let mut balanced_to_xyz = camera_to_xyz;
        for row in &mut balanced_to_xyz {
            for (c, value) in row.iter_mut().enumerate() {
                *value *= neutral[c];
            }
        }
        let white = apply64(&balanced_to_xyz, [1.0; 3]);
        anyhow::ensure!(
            white[1].is_finite() && white[1] > 0.0,
            "camera white has no luminance"
        );
        let scale = 1.0 / white[1];
        let source_white = xy_to_xyz(white_xy);
        let target_white = xy_to_xyz(D65_XY);
        let cone = |v| apply64(&BRADFORD, v);
        let (s, t) = (cone(source_white), cone(target_white));
        let gain = [
            [t[0] / s[0], 0.0, 0.0],
            [0.0, t[1] / s[1], 0.0],
            [0.0, 0.0, t[2] / s[2]],
        ];
        let adapt = mul64(&invert64(&BRADFORD).unwrap(), &mul64(&gain, &BRADFORD));
        let xyz_to_rec2020 = invert64(&REC2020_TO_XYZ).unwrap();
        let total = mul64(&xyz_to_rec2020, &mul64(&adapt, &balanced_to_xyz));
        let total = total.map(|row| row.map(|v| (v * scale) as f32));
        anyhow::ensure!(
            total.iter().flatten().all(|v| v.is_finite()),
            "camera profile is not finite"
        );
        Ok(total)
    }

    /// [`Self::scene2_camera_to_working`] followed by Rec.2020 → linear
    /// sRGB (both linear, so one matrix): what the Scene2 look takes. Colours
    /// outside sRGB come out negative; the look compresses them.
    pub(super) fn scene2_camera_to_linear_srgb(&self, neutral: [f32; 3]) -> Result<CameraMatrix> {
        let working = to64(&self.scene2_camera_to_working(neutral)?);
        let xyz_to_srgb = invert64(&SRGB_TO_XYZ64).context("sRGB matrix")?;
        let total = mul64(&mul64(&xyz_to_srgb, &REC2020_TO_XYZ), &working);
        Ok(total.map(|row| row.map(|v| v as f32)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn calibration_weights_reach_measured_illuminant_endpoints() {
        let d65: CameraMatrix = [[0.9, -0.2, 0.0], [-0.4, 1.2, 0.2], [-0.1, 0.2, 0.8]];
        let a: CameraMatrix = [[1.05, -0.15, 0.0], [-0.3, 1.15, 0.15], [-0.1, 0.16, 1.10]];
        let camera_neutral_for = |matrix: &CameraMatrix, white: [f32; 3]| {
            let ratio = sensor_white_ratio(matrix, white).expect("positive white response");
            [1.0 / ratio[0], 1.0, 1.0 / ratio[1], f32::NAN]
        };
        let d_wb = camera_neutral_for(&d65, CIE_1931_TRISTIMULUS_D65);
        let a_wb = camera_neutral_for(&a, CIE_1931_TRISTIMULUS_A);
        assert!(illuminant_a_fraction(d_wb, &a, &d65).unwrap() < 0.001);
        assert!(illuminant_a_fraction(a_wb, &a, &d65).unwrap() > 0.999);
        assert!(illuminant_a_fraction([f32::NAN; 4], &a, &d65).is_none());
    }

    const D65_CAL: CameraMatrix = [[0.9, -0.2, 0.0], [-0.4, 1.2, 0.2], [-0.1, 0.2, 0.8]];
    const A_CAL: CameraMatrix = [[1.05, -0.15, 0.0], [-0.3, 1.15, 0.15], [-0.1, 0.16, 1.10]];
    const D50_CAL: CameraMatrix = [[0.95, -0.18, 0.0], [-0.35, 1.18, 0.18], [-0.1, 0.18, 0.92]];

    fn profile(calibrations: &[(Illuminant, CameraMatrix)]) -> CameraProfile {
        CameraProfile::new(
            calibrations
                .iter()
                .map(|(illuminant, m)| Calibration {
                    illuminant: *illuminant,
                    xyz_to_camera: Some(*m),
                    forward: None,
                })
                .collect(),
        )
    }

    /// The camera's response to a white of chromaticity `xy`, as the camera
    /// itself (interpolated at that white) would see it: its neutral.
    fn neutral_of(profile: &CameraProfile, xy: [f64; 2]) -> [f32; 3] {
        let m = CameraProfile::xyz_to_camera_at(&profile.placed(), temperature(xy));
        let n = apply64(&m, xy_to_xyz(xy));
        [n[0] / n[1], 1.0, n[2] / n[1]].map(|v| v as f32)
    }

    fn apply(m: &CameraMatrix, v: [f32; 3]) -> [f32; 3] {
        std::array::from_fn(|r| (0..3).map(|k| m[r][k] * v[k]).sum())
    }

    #[test]
    fn a_camera_neutral_becomes_working_white_under_any_calibrated_light() {
        let two = profile(&[(Illuminant::A, A_CAL), (Illuminant::D65, D65_CAL)]);
        let three = profile(&[
            (Illuminant::A, A_CAL),
            (Illuminant::D50, D50_CAL),
            (Illuminant::D65, D65_CAL),
        ]);
        let lights = [
            [0.4476, 0.4074],
            [0.3805, 0.3768],
            D50_XY,
            D65_XY,
            [0.2990, 0.3149],
        ];
        for p in [&two, &three] {
            for xy in lights {
                let neutral = neutral_of(p, xy);
                let m = p.scene2_camera_to_working(neutral).unwrap();
                let white = apply(&m, [1.0; 3]);
                for c in white {
                    assert!((c - 1.0).abs() < 2e-4, "{xy:?} gave {white:?}");
                }
            }
        }
    }

    #[test]
    fn white_balance_happens_in_camera_space_before_the_matrix() {
        // Under D65 with a D65-only profile, a colour must come out as its
        // own Rec.2020 value: camera = M·XYZ, balanced in camera space, then
        // the profile matrix.
        let p = profile(&[(Illuminant::D65, D65_CAL)]);
        let neutral = neutral_of(&p, D65_XY);
        let to_working = p.scene2_camera_to_working(neutral).unwrap();
        let xyz_to_rec2020 = invert64(&REC2020_TO_XYZ).unwrap();
        let d65_white_y = 1.0;
        for xyz in [[0.30, 0.25, 0.15], [0.10, 0.20, 0.40], [0.5, 0.4, 0.05]] {
            let camera = apply64(&to64(&D65_CAL), xyz);
            // Neutral has green = 1, so the matrix's white luminance is the
            // camera green response of the D65 white.
            let green_of_white = apply64(&to64(&D65_CAL), xy_to_xyz(D65_XY))[1];
            let balanced = std::array::from_fn::<f32, 3, _>(|c| {
                (camera[c] / green_of_white) as f32 / neutral[c]
            });
            let actual = apply(&to_working, balanced);
            let expected = apply64(&xyz_to_rec2020, xyz.map(|v| v * d65_white_y));
            for c in 0..3 {
                assert!(
                    (f64::from(actual[c]) - expected[c]).abs() < 2e-4,
                    "{xyz:?}: {actual:?} vs {expected:?}"
                );
            }
            // Balancing after the matrix instead gives a different colour.
            let unbalanced = apply(
                &to_working,
                std::array::from_fn(|c| (camera[c] / green_of_white) as f32),
            );
            let wrong = std::array::from_fn::<f32, 3, _>(|c| {
                unbalanced[c] / apply(&to_working, neutral)[c]
            });
            assert!((0..3).any(|c| (f64::from(wrong[c]) - expected[c]).abs() > 1e-3));
        }
    }

    #[test]
    fn profile_id_follows_the_calibration_data() {
        let a = profile(&[(Illuminant::A, A_CAL), (Illuminant::D65, D65_CAL)]);
        let same = profile(&[(Illuminant::D65, D65_CAL), (Illuminant::A, A_CAL)]);
        let other = profile(&[(Illuminant::A, A_CAL), (Illuminant::D65, D50_CAL)]);
        assert_eq!(a.id(), same.id(), "independent of the file's map order");
        assert_ne!(a.id(), other.id());
        assert!(profile(&[]).scene2_camera_to_working([1.0; 3]).is_err());
    }

    #[test]
    fn colour_temperature_and_tint_round_trip_and_match_published_whites() {
        // Illuminant A is a 2856 K black body (the cubic is good to ~1e-3).
        let a = white_xy(2856.0, 0.0);
        assert!(
            (a[0] - 0.4476).abs() < 1e-3 && (a[1] - 0.4074).abs() < 1e-3,
            "{a:?}"
        );
        // D65 lies 3.2 thousandths of Duv above the locus (green), near 6500 K.
        let (k, tint) = kelvin_tint(D65_XY);
        assert!(
            (k - 6504.0).abs() < 60.0 && (tint + 3.2).abs() < 0.4,
            "{k} {tint}"
        );
        for (kelvin, tint) in [(2500.0, 0.0), (3200.0, 8.0), (5000.0, -6.0), (9000.0, 3.0)] {
            let (k, t) = kelvin_tint(white_xy(kelvin, tint));
            assert!(
                (k - kelvin).abs() / kelvin < 1e-3 && (t - tint).abs() < 0.05,
                "{kelvin} {tint} → {k} {t}"
            );
        }
        // Positive tint is magenta: less green (lower y) than the locus.
        assert!(white_xy(5000.0, 10.0)[1] < white_xy(5000.0, 0.0)[1]);
    }

    #[test]
    fn a_white_and_its_camera_neutral_are_inverse() {
        let p = profile(&[(Illuminant::A, A_CAL), (Illuminant::D65, D65_CAL)]);
        for xy in [white_xy(3000.0, 0.0), D50_XY, white_xy(7000.0, -4.0)] {
            let neutral = p.neutral_for_white(xy).unwrap();
            let back = p.white_of_neutral(neutral).unwrap();
            assert!(
                (back[0] - xy[0]).abs() < 1e-5 && (back[1] - xy[1]).abs() < 1e-5,
                "{xy:?} → {back:?}"
            );
        }
    }

    #[test]
    fn neutral_comes_from_the_decoders_white_balance() {
        assert_eq!(
            neutral_from_wb([2.0, 1.0, 1.6, f32::NAN]),
            Some([0.5, 1.0, 0.625])
        );
        assert_eq!(neutral_from_wb([0.0, 1.0, 1.0, 1.0]), None);
    }
}
