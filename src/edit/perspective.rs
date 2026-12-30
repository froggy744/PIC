//! **Perspective** (pure): lines that lean because the camera was tilted or
//! stood to one side become upright again.
//!
//! [`Upright`] is the photo after Straighten and Perspective, before the
//! crop: how large it is and which point of the photo each of its points
//! shows. The CPU renderer, the GPU preview and the drawings all ask it, so
//! they cannot differ. Both corrections are one step, so the photo is
//! resampled once.

use super::model::EditRecipe;
use super::render::largest_rotated_rect;
use super::tone::NEUTRAL_EPSILON;

/// `-1..=1` each; 0 leaves the photo as it is.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Perspective {
    /// Above 0 the top is stretched: for a building that narrows upwards.
    pub vertical: f32,
    /// Above 0 the right is stretched: for a wall that recedes to the right.
    pub horizontal: f32,
}

impl Perspective {
    /// How much larger or smaller the edges get at a full slider.
    const STRONGEST: f32 = 0.35;

    pub fn new(vertical: f32, horizontal: f32) -> Self {
        let valid = |value: f32| match value.is_finite() {
            true => value.clamp(-1.0, 1.0),
            false => 0.0,
        };
        Self {
            vertical: valid(vertical),
            horizontal: valid(horizontal),
        }
    }

    pub fn is_neutral(&self) -> bool {
        self.vertical.abs() < NEUTRAL_EPSILON && self.horizontal.abs() < NEUTRAL_EPSILON
    }

    /// For the photo turned by `clockwise_degrees`, a multiple of 90.
    pub fn turned(self, clockwise_degrees: i32) -> Self {
        let (vertical, horizontal) = match clockwise_degrees.rem_euclid(360) {
            90 => (-self.horizontal, self.vertical),
            180 => (-self.vertical, -self.horizontal),
            270 => (self.horizontal, -self.vertical),
            _ => (self.vertical, self.horizontal),
        };
        Self {
            vertical,
            horizontal,
        }
    }

    /// `vertical,horizontal`, or `None` when it changes nothing.
    pub fn encode(&self) -> Option<String> {
        (!self.is_neutral()).then(|| format!("{:.4},{:.4}", self.vertical, self.horizontal))
    }

    /// Read [`Self::encode`]. Bad text is no correction.
    pub fn decode(text: &str) -> Self {
        let read = || {
            let (vertical, horizontal) = text.split_once(',')?;
            Some(Self::new(vertical.parse().ok()?, horizontal.parse().ok()?))
        };
        read().unwrap_or_default()
    }
}

/// See the module. Points are offsets in pixels from the middle, right and
/// down.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Upright {
    pub width: u32,
    pub height: u32,
    /// Where its middle lies when the photo's middle stays in place.
    pub centre: [f32; 2],
    pub cos: f32,
    pub sin: f32,
    /// Added to the divisor per pixel right and down: the perspective.
    pub pull: [f32; 2],
}

impl Upright {
    /// `source` is the photo's size after its library rotation.
    pub fn of(source: (u32, u32), recipe: &EditRecipe) -> Self {
        let mut upright = Self {
            width: source.0,
            height: source.1,
            centre: [0.0; 2],
            cos: 1.0,
            sin: 0.0,
            pull: [0.0; 2],
        };
        let straight = recipe.straighten.abs() < 0.01;
        if source.0 < 2 || source.1 < 2 || (straight && recipe.perspective.is_neutral()) {
            return upright;
        }
        let (width, height) = (source.0 as f32, source.1 as f32);
        let angle = match straight {
            true => 0.0,
            false => recipe.straighten.to_radians(),
        };
        (upright.sin, upright.cos) = angle.sin_cos();
        let (width, height) = if recipe.perspective.is_neutral() {
            largest_rotated_rect(width, height, angle)
        } else {
            let strongest = 2.0 * Perspective::STRONGEST;
            upright.pull = [
                recipe.perspective.horizontal * strongest / width,
                -recipe.perspective.vertical * strongest / height,
            ];
            let [left, top, right, bottom] = upright.largest_frame([width, height]);
            upright.centre = [(left + right) * 0.5, (top + bottom) * 0.5];
            (right - left, bottom - top)
        };
        upright.width = width.floor().max(1.0) as u32;
        upright.height = height.floor().max(1.0) as u32;
        upright
    }

    /// Nothing to do: it is the photo itself.
    pub fn is_plain(&self) -> bool {
        self.sin == 0.0 && self.pull == [0.0; 2]
    }

    /// The point of the photo that its point `at` shows.
    pub fn to_photo(&self, at: [f32; 2]) -> [f32; 2] {
        let [x, y] = [at[0] + self.centre[0], at[1] + self.centre[1]];
        let divisor = 1.0 + self.pull[0] * x + self.pull[1] * y;
        let [x, y] = [x / divisor, y / divisor];
        [self.cos * x + self.sin * y, -self.sin * x + self.cos * y]
    }

    /// The reverse of [`Self::to_photo`].
    pub fn from_photo(&self, at: [f32; 2]) -> [f32; 2] {
        let x = self.cos * at[0] - self.sin * at[1];
        let y = self.sin * at[0] + self.cos * at[1];
        // Far outside the photo there is no such point.
        let divisor = (1.0 - self.pull[0] * x - self.pull[1] * y).max(0.05);
        [x / divisor - self.centre[0], y / divisor - self.centre[1]]
    }

    /// Left, top, right and bottom of the largest frame without empty corners.
    fn largest_frame(&self, source: [f32; 2]) -> [f32; 4] {
        let [cos, sin] = [self.cos, self.sin].map(f64::from);
        let pull = self.pull.map(f64::from);
        let half = source.map(|size| f64::from(size) * 0.5);
        // The photo's edges are straight lines here: `a x + b y <= c`.
        let edges = [
            ([cos, sin], half[0]),
            ([-cos, -sin], half[0]),
            ([-sin, cos], half[1]),
            ([sin, -cos], half[1]),
        ]
        .map(|([a, b], c)| [a - pull[0] * c, b - pull[1] * c, c]);
        // The best top and bottom for a left and a right, and by how much an
        // upright edge of the photo is passed (below 0).
        let sides = |left: f64, right: f64| {
            let (mut top, mut bottom) = (f64::NEG_INFINITY, f64::INFINITY);
            let mut inside = 0.0_f64;
            for [a, b, c] in edges {
                let room = c - (a * left).max(a * right);
                if b > 1e-12 {
                    bottom = bottom.min(room / b);
                } else if b < -1e-12 {
                    top = top.max(room / b);
                } else {
                    inside = inside.min(room);
                }
            }
            (top, bottom, inside)
        };
        // The area, or below 0 how far outside the photo it is: this has one
        // peak, so it can be closed in on.
        let score = |left: f64, right: f64| {
            let (top, bottom, inside) = sides(left, right);
            match inside.min(bottom - top) {
                outside if outside < 0.0 => outside,
                _ => (right - left) * (bottom - top),
            }
        };
        let farthest = 4.0 * (half[0] + half[1]);
        let best_right = |left: f64| peak(0.0, farthest, |right| score(left, right));
        let left = peak(-farthest, 0.0, |left| score(left, best_right(left)));
        let right = best_right(left);
        let (top, bottom, _) = sides(left, right);
        [left, top, right, bottom].map(|value| value as f32)
    }
}

/// Where `value`, which rises and then falls, is highest.
fn peak(mut from: f64, mut to: f64, value: impl Fn(f64) -> f64) -> f64 {
    for _ in 0..56 {
        let third = (to - from) / 3.0;
        if value(from + third) < value(to - third) {
            from += third;
        } else {
            to -= third;
        }
    }
    (from + to) * 0.5
}

#[cfg(test)]
mod tests {
    use super::super::model::{CropRect, DrawAnnotation, DrawKind};
    use super::super::render::{apply_geometry, change_upright};
    use super::super::rotation::rotate_recipe;
    use super::*;
    use image::{Rgba, RgbaImage};

    fn recipe(straighten: f32, vertical: f32, horizontal: f32) -> EditRecipe {
        EditRecipe {
            straighten,
            perspective: Perspective::new(vertical, horizontal),
            ..EditRecipe::default()
        }
    }

    const CASES: [(f32, f32, f32); 7] = [
        (0.0, 0.5, 0.0),
        (0.0, -1.0, 0.0),
        (0.0, 0.0, 0.7),
        (0.0, 1.0, 1.0),
        (4.0, 0.6, -0.3),
        (-10.0, -1.0, 1.0),
        (2.0, 0.001, 0.0),
    ];

    /// No empty corners, and no larger frame around the same middle.
    #[test]
    fn the_frame_is_filled_and_touches_the_photos_edges() {
        for size in [(600, 400), (400, 600), (3000, 500)] {
            for (straighten, vertical, horizontal) in CASES {
                let upright = Upright::of(size, &recipe(straighten, vertical, horizontal));
                let half = [upright.width as f32 / 2.0, upright.height as f32 / 2.0];
                let mut nearest = f32::INFINITY;
                for (x, y) in [(-1.0, -1.0), (1.0, -1.0), (-1.0, 1.0), (1.0, 1.0)] {
                    let [sx, sy] = upright.to_photo([x * half[0], y * half[1]]);
                    let room = (size.0 as f32 / 2.0 - sx.abs()).min(size.1 as f32 / 2.0 - sy.abs());
                    assert!(room > -0.6, "{size:?} {straighten} {vertical} {horizontal}");
                    nearest = nearest.min(room);
                }
                assert!(nearest < 2.0, "{size:?} {straighten} {vertical}: {nearest}");
                let area = 4.0 * half[0] * half[1] / (size.0 * size.1) as f32;
                assert!(
                    area > 0.3,
                    "{size:?} {straighten} {vertical} {horizontal}: {area}"
                );
            }
        }
    }

    #[test]
    fn there_and_back_is_the_same_point() {
        for (straighten, vertical, horizontal) in CASES {
            let upright = Upright::of((600, 400), &recipe(straighten, vertical, horizontal));
            for at in [[0.0, 0.0], [120.0, -90.0], [-150.0, 100.0]] {
                let back = upright.from_photo(upright.to_photo(at));
                assert!((back[0] - at[0]).abs() < 0.05 && (back[1] - at[1]).abs() < 0.05);
            }
        }
    }

    /// Two walls that lean together upwards; the slider makes both upright.
    #[test]
    fn leaning_walls_become_upright() {
        let k = 0.5 * Perspective::STRONGEST;
        // A wall at `x` narrows to the middle towards the top.
        let photo = RgbaImage::from_fn(600, 400, |x, y| {
            let (dx, dy) = (x as f32 - 299.5, y as f32 - 199.5);
            let upright_x = dx / (1.0 + k * dy / 200.0);
            let wall = (upright_x.abs() - 150.0).abs() < 6.0;
            Rgba([if wall { 255 } else { 0 }, 0, 0, 255])
        });
        let shown = apply_geometry(photo, &recipe(0.0, 0.5, 0.0));
        let middle = shown.width() / 2;
        let wall = |y: u32, right: bool| {
            let lit: Vec<u32> = (0..shown.width())
                .filter(|&x| (x >= middle) == right && shown.get_pixel(x, y)[0] > 127)
                .collect();
            lit.iter().sum::<u32>() as f32 / lit.len() as f32
        };
        for right in [false, true] {
            let (top, bottom) = (wall(10, right), wall(shown.height() - 10, right));
            assert!((top - bottom).abs() < 1.5, "{right}: {top} and {bottom}");
        }
    }

    #[test]
    fn a_quarter_turn_turns_the_correction_with_the_photo() {
        for degrees in [90, 180, 270] {
            let before = recipe(3.0, 0.6, -0.25);
            let mut after = before.clone();
            rotate_recipe(&mut after, degrees);
            let size = if degrees == 180 {
                (600, 400)
            } else {
                (400, 600)
            };
            let (a, b) = (Upright::of((600, 400), &before), Upright::of(size, &after));
            let turn = |[x, y]: [f32; 2]| match degrees {
                90 => [-y, x],
                180 => [-x, -y],
                _ => [y, -x],
            };
            let at = [70.0, -40.0];
            let (one, other) = (turn(a.to_photo(at)), b.to_photo(turn(at)));
            assert!(
                (one[0] - other[0]).abs() < 0.6 && (one[1] - other[1]).abs() < 0.6,
                "{degrees}: {one:?} and {other:?}"
            );
        }
    }

    /// The crop is part of the way from a drawing to the photo.
    #[test]
    fn a_drawing_stays_on_its_place_in_the_photo() {
        let mut edit = recipe(2.0, 0.0, 0.0);
        edit.crop = CropRect {
            left: 0.1,
            top: 0.2,
            right: 0.9,
            bottom: 0.8,
        };
        edit.drawings = vec![DrawAnnotation {
            kind: DrawKind::Rectangle,
            points: vec![(0.3, 0.4), (0.6, 0.7)],
            color: 0xff0000ff,
            width: 0.02,
            opacity: 1.0,
            arrow_start: false,
            arrow_end: false,
            filled: false,
            corner: 0.0,
        }];
        let places = |edit: &EditRecipe| {
            let upright = Upright::of((600, 400), edit);
            let (w, h) = (upright.width as f32, upright.height as f32);
            let place = |&(x, y): &(f32, f32)| {
                upright.to_photo([(0.1 + x * 0.8 - 0.5) * w, (0.2 + y * 0.6 - 0.5) * h])
            };
            edit.drawings[0]
                .points
                .iter()
                .map(place)
                .collect::<Vec<_>>()
        };
        let before = places(&edit);
        change_upright(&mut edit, (600, 400), |edit| {
            edit.perspective = Perspective::new(0.8, -0.4);
        });
        for (a, b) in before.iter().zip(places(&edit)) {
            assert!((a[0] - b[0]).abs() < 0.1 && (a[1] - b[1]).abs() < 0.1);
        }
    }

    #[test]
    fn it_is_stored_only_when_on_and_bad_text_is_nothing() {
        let edit = recipe(0.0, 0.25, -0.5);
        assert!(!edit.is_default());
        assert!(edit.encode().contains("|persp=0.2500,-0.5000"));
        assert_eq!(EditRecipe::decode(&edit.encode()), edit);
        assert!(!recipe(1.0, 0.0, 0.0).encode().contains("persp"));
        for text in ["", "1", "a,b", "NaN,0"] {
            assert!(Perspective::decode(text).is_neutral(), "{text}");
        }
        assert_eq!(Perspective::decode("9,-9"), Perspective::new(1.0, -1.0));
    }
}
