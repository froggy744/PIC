//! Collage tile plan (candidate 74): everything about one tile that the GTK
//! preview and the export must agree on, decided once from the project and a
//! canvas size. The preview draws it with GTK and Cairo, the export with
//! image buffers; neither decides fit, corner radius, outline or rotation on
//! its own.
use std::sync::OnceLock;

use super::model::{
    border_pixels, fit_content_rect, gap_pixels, tile_geometry, CollageItem, CollageProject,
    LayoutKind, TileGeometry,
};

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct TilePlan {
    /// Slot and visible rectangle on the canvas, in pixels.
    pub geometry: TileGeometry,
    /// Fit: the whole photo inside the tile on the background. Otherwise the
    /// photo fills (and is cropped to) the tile.
    pub contain: bool,
    /// Corner radius in canvas pixels, the same for every photo; a photo too
    /// small for it gets round ends ([`TileFrame::new`]).
    pub radius: f32,
    /// Outline width in pixels; 0 when there is no outline.
    pub stroke: u32,
    /// Clear space in pixels between the outline and the photo; 0 without
    /// an outline.
    pub gap: u32,
    /// Quarter turns clockwise, 0..=3: the photo turns inside its own tile.
    pub quarter_turns: u8,
}

/// Fit applies to the packed layouts only; Grid always fills its cells.
pub(super) fn contains(project: &CollageProject) -> bool {
    matches!(project.layout, LayoutKind::Mosaic | LayoutKind::SmartMosaic)
        && project.keep_photo_aspect
}

/// The Round corners slider: 0 square, 0.5 fully round.
fn roundness(project: &CollageProject) -> f32 {
    if project.round_corners {
        project.corner_radius.clamp(0.0, 0.5)
    } else {
        0.0
    }
}

/// From here to the slider's end a filled tile turns into a circle; before,
/// rounding never changes a tile's size.
const CIRCLE_FROM: f32 = 0.4;

/// One radius for every photo, from the largest tile's short side, so all of
/// them are fully round at the slider's end.
fn radius(project: &CollageProject, canvas_w: u32, canvas_h: u32) -> f32 {
    let largest = project
        .items
        .iter()
        .map(|item| {
            let tile = tile_geometry(item, canvas_w, canvas_h, 0.0);
            tile.w.min(tile.h)
        })
        .max()
        .unwrap_or(0);
    largest as f32 * roundness(project)
}

/// One outline width for every tile, from the canvas's short side.
pub(super) fn stroke(project: &CollageProject, canvas_w: u32, canvas_h: u32) -> u32 {
    if project.border.rgb().is_none() {
        0
    } else {
        border_pixels(canvas_w.min(canvas_h), project.border_width)
    }
}

/// One gap width for every tile, on the same scale as the outline.
pub(super) fn gap(project: &CollageProject, canvas_w: u32, canvas_h: u32) -> u32 {
    if project.border.rgb().is_none() {
        0
    } else {
        gap_pixels(canvas_w.min(canvas_h), project.border_gap)
    }
}

pub(super) fn quarter_turns(rotation: f32) -> u8 {
    ((rotation / 90.0).round() as i64).rem_euclid(4) as u8
}

impl TilePlan {
    pub(super) fn of(
        project: &CollageProject,
        item: &CollageItem,
        canvas_w: u32,
        canvas_h: u32,
    ) -> Self {
        let contain = contains(project);
        let circle = if contain {
            0.0
        } else {
            (roundness(project) - CIRCLE_FROM) / (0.5 - CIRCLE_FROM)
        };
        TilePlan {
            geometry: tile_geometry(item, canvas_w, canvas_h, circle),
            contain,
            radius: radius(project, canvas_w, canvas_h),
            stroke: stroke(project, canvas_w, canvas_h),
            gap: gap(project, canvas_w, canvas_h),
            quarter_turns: quarter_turns(item.rotation),
        }
    }

    pub(super) fn turned_sideways(&self) -> bool {
        self.quarter_turns % 2 == 1
    }

    /// How far the photo stands inside its outline's outer edge: the outline
    /// plus the gap; 0 without an outline. Both make the photo smaller; they
    /// never cover any of it.
    pub(super) fn photo_inset(&self) -> u32 {
        if self.stroke == 0 {
            return 0;
        }
        let short = self.geometry.w.min(self.geometry.h);
        (self.stroke + self.gap).min(short.saturating_sub(1) / 2)
    }

    /// The corners, outline and gap round a framed rectangle of `w`×`h`, as
    /// [`content_rect`](Self::content_rect) gives it.
    pub(super) fn frame(&self, w: u32, h: u32) -> TileFrame {
        TileFrame::new(w, h, self.radius, self.stroke, self.gap)
    }

    /// What the outline frames inside the visible tile, for a source of
    /// `source_w`×`source_h` *before* the tile's own rotation: the whole tile
    /// when filling, the centred fit when containing. The photo itself stands
    /// [`photo_inset`](Self::photo_inset) further in on every side, so a
    /// fitted photo keeps its shape. The rectangle is in the tile's upright
    /// pixels.
    pub(super) fn content_rect(&self, source_w: u32, source_h: u32) -> (u32, u32, u32, u32) {
        let (w, h) = (self.geometry.w, self.geometry.h);
        if !self.contain {
            return (0, 0, w, h);
        }
        let (source_w, source_h) = if self.turned_sideways() {
            (source_h, source_w)
        } else {
            (source_w, source_h)
        };
        let inset = self.photo_inset();
        let (x, y, photo_w, photo_h) =
            fit_content_rect(source_w, source_h, w - 2 * inset, h - 2 * inset);
        (x, y, photo_w + 2 * inset, photo_h + 2 * inset)
    }

    /// The upright size the whole photo is scaled to, for the same source:
    /// exactly its place inside the outline when containing, just covering
    /// that place (which then crops it) when filling.
    pub(super) fn photo_size(&self, source_w: u32, source_h: u32) -> (u32, u32) {
        let inset = self.photo_inset();
        let (_, _, w, h) = self.content_rect(source_w, source_h);
        let (w, h) = (w - 2 * inset, h - 2 * inset);
        if self.contain {
            return (w, h);
        }
        let (source_w, source_h) = if self.turned_sideways() {
            (source_h.max(1) as f64, source_w.max(1) as f64)
        } else {
            (source_w.max(1) as f64, source_h.max(1) as f64)
        };
        let scale = (w as f64 / source_w).max(h as f64 / source_h);
        (
            ((source_w * scale).round() as u32).max(w),
            ((source_h * scale).round() as u32).max(h),
        )
    }
}

/// A rectangle whose corners are true quarter circles, in pixels.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) struct Rounded {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    pub r: f32,
}

impl Rounded {
    /// The same shape `by` pixels further in on every side; its corners keep
    /// their centres.
    pub(super) fn inset(self, by: f32) -> Self {
        Rounded {
            x: self.x + by,
            y: self.y + by,
            w: (self.w - 2.0 * by).max(0.0),
            h: (self.h - 2.0 * by).max(0.0),
            r: (self.r - by).max(0.0),
        }
    }

    /// How much of pixel (`x`, `y`) lies inside, 0 to 1, from the distance of
    /// its centre to the edge, which changes over one pixel. With `soft` a
    /// curve changes over a little more: a thin outline otherwise alternates
    /// between one full and two half pixels and looks like a string of beads.
    pub(super) fn coverage(&self, x: u32, y: u32, soft: bool) -> f32 {
        let beyond_x = (x as f32 + 0.5 - self.x - self.w / 2.0).abs() - self.w / 2.0 + self.r;
        let beyond_y = (y as f32 + 0.5 - self.y - self.h / 2.0).abs() - self.h / 2.0 + self.r;
        let (corner_x, corner_y) = (beyond_x.max(0.0), beyond_y.max(0.0));
        let outside = corner_x.hypot(corner_y);
        let distance = outside + beyond_x.max(beyond_y).min(0.0) - self.r;
        let over = if soft {
            let slant = corner_x.min(corner_y) / outside.max(f32::EPSILON);
            1.0 + 0.4 * (slant / 0.15).min(1.0)
        } else {
            1.0
        };
        (0.5 - distance / over).clamp(0.0, 1.0)
    }
}

/// The three edges of one framed photo of `w`×`h`: the outline's outer edge,
/// its inner edge, and the photo's edge inside the gap. The preview and the
/// export draw these same shapes.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) struct TileFrame {
    pub w: u32,
    pub h: u32,
    pub radius: f32,
    pub stroke: u32,
    pub gap: u32,
}

impl TileFrame {
    pub(super) fn new(w: u32, h: u32, radius: f32, stroke: u32, gap: u32) -> Self {
        let short = w.min(h);
        let room = short.saturating_sub(1) / 2;
        let stroke = stroke.min(room);
        TileFrame {
            w,
            h,
            radius: radius.clamp(0.0, short as f32 / 2.0),
            stroke,
            gap: if stroke == 0 {
                0
            } else {
                gap.min(room - stroke)
            },
        }
    }

    pub(super) fn outer(&self) -> Rounded {
        Rounded {
            x: 0.0,
            y: 0.0,
            w: self.w as f32,
            h: self.h as f32,
            r: self.radius,
        }
    }

    /// The outline's inner edge.
    pub(super) fn inner(&self) -> Rounded {
        self.outer().inset(self.stroke as f32)
    }

    /// How much of pixel (`x`, `y`) the outline covers, 0 to 1.
    pub(super) fn outline(&self, x: u32, y: u32) -> f32 {
        (self.outer().coverage(x, y, true) - self.inner().coverage(x, y, true)).max(0.0)
    }

    /// The part of row `y` where the outline of the left side can be, from its
    /// first to past its last pixel; the right side mirrors it. A corner is
    /// large and its line thin, so drawing looks at this part only.
    pub(super) fn outline_span(&self, y: u32) -> (u32, u32) {
        let depth = (y as f32 + 0.5).min(self.h as f32 - y as f32 - 0.5);
        // Where a shape begins in a row `depth` below its frame's edge.
        let begin = |shape: Rounded, depth: f32| {
            let below = depth - shape.y;
            if below <= 0.0 {
                return self.w as f32;
            }
            let up = (shape.r - below).max(0.0);
            shape.x + shape.r - (shape.r * shape.r - up * up).max(0.0).sqrt()
        };
        // A row further in and out, for the smoothing where the arc is flat.
        let first = (begin(self.outer(), depth + 1.0) - 2.0).max(0.0) as u32;
        let past = begin(self.inner(), depth - 1.0).ceil() as u32 + 2;
        (first, past.min(self.w))
    }

    /// The photo's edge inside the gap.
    pub(super) fn photo(&self) -> Rounded {
        self.outer().inset((self.stroke + self.gap) as f32)
    }
}

/// The outline's colour on a collage background, and how strongly a partly
/// covered pixel takes it.
pub(super) struct OutlineInk {
    /// Below full opacity the background shows through.
    pub color: [f32; 3],
    /// The strength for a coverage of 0 to 1, in 256 steps.
    strength: [f32; 257],
}

impl OutlineInk {
    /// Mixing the stored colour values makes a half covered pixel far darker
    /// than half the light: a thin light outline on a dark background then
    /// breaks up in its corners. These strengths mix nearly as light does.
    pub(super) fn new(color: [u8; 3], opacity: f32, under: [u8; 3]) -> Self {
        /// The usual display curve.
        const DISPLAY: f32 = 2.2;
        let opacity = opacity.clamp(0.0, 1.0);
        let color: [f32; 3] =
            std::array::from_fn(|i| under[i] as f32 * (1.0 - opacity) + color[i] as f32 * opacity);
        let grey = |[r, g, b]: [f32; 3]| (0.21 * r + 0.72 * g + 0.07 * b) / 255.0;
        let (line, behind) = (grey(color), grey(under.map(f32::from)));
        // 1 would mix as light does, the display's 2.2 the stored values. A dark
        // line needs less help, and would look greyer in its corners.
        let mix = if line < behind { 1.8 } else { 1.3 };
        let strength = std::array::from_fn(|step| {
            let coverage = step as f32 / 256.0;
            if (line - behind).abs() < 0.02 {
                return coverage;
            }
            let space = |value: f32| value.powf(DISPLAY / mix);
            let mixed = space(behind) * (1.0 - coverage) + space(line) * coverage;
            ((mixed.powf(mix / DISPLAY) - behind) / (line - behind)).clamp(0.0, 1.0)
        });
        OutlineInk { color, strength }
    }

    pub(super) fn strength(&self, coverage: f32) -> f32 {
        self.strength[(coverage.clamp(0.0, 1.0) * 256.0).round() as usize]
    }
}

/// `PIC_COLLAGE_TRACE`, read once.
pub(super) fn trace_enabled() -> bool {
    static ENABLED: OnceLock<bool> = OnceLock::new();
    *ENABLED.get_or_init(|| {
        std::env::var("PIC_COLLAGE_TRACE")
            .ok()
            .is_some_and(|value| value != "0")
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::collage::model::{CollagePhoto, PhotoBorder};

    fn project(layout: LayoutKind, keep: bool) -> CollageProject {
        let mut project = CollageProject::new(Vec::new());
        project.layout = layout;
        project.keep_photo_aspect = keep;
        project
    }

    fn item(rotation: f32) -> CollageItem {
        CollageItem {
            photo: CollagePhoto {
                id: 1,
                folder_id: None,
                path: String::new(),
                filename: String::new(),
                thumbnail_path: None,
                mtime: 0,
                size_bytes: 0,
                library_rotation: 0,
                edit_recipe: String::new(),
                aspect_ratio: 1.5,
                visual_weight: 0.5,
                source_long_edge: 0,
            },
            x: 0.1,
            y: 0.1,
            width: 0.5,
            height: 0.4,
            rotation,
            z: 0,
        }
    }

    #[test]
    fn fit_applies_to_packed_layouts_only() {
        assert!(contains(&project(LayoutKind::SmartMosaic, true)));
        assert!(contains(&project(LayoutKind::Mosaic, true)));
        assert!(!contains(&project(LayoutKind::Mosaic, false)));
        assert!(!contains(&project(LayoutKind::Grid, true)));
    }

    #[test]
    fn a_sideways_photo_is_fitted_inside_its_own_tile() {
        let project = project(LayoutKind::SmartMosaic, true);
        // 1000x500 canvas: the tile is 500x200 pixels.
        let upright = TilePlan::of(&project, &item(0.0), 1000, 500);
        assert_eq!(upright.content_rect(300, 200), (100, 0, 300, 200));
        let turned = TilePlan::of(&project, &item(90.0), 1000, 500);
        assert_eq!(turned.quarter_turns, 1);
        // Turned, the 3:2 photo stands 2:3 and stays inside the 500x200 tile.
        assert_eq!(turned.content_rect(300, 200), (183, 0, 133, 200));
        assert_eq!(quarter_turns(-90.0), 3);
        assert_eq!(quarter_turns(450.0), 1);
    }

    #[test]
    fn filling_uses_the_whole_tile_whatever_the_rotation() {
        let project = project(LayoutKind::Grid, true);
        let plan = TilePlan::of(&project, &item(270.0), 1000, 500);
        assert_eq!(plan.content_rect(300, 200), (0, 0, 500, 200));
    }

    #[test]
    fn no_outline_means_no_stroke_and_the_edges_share_their_corner_centres() {
        let mut project = project(LayoutKind::SmartMosaic, true);
        assert_eq!(stroke(&project, 1000, 500), 0);
        project.border = PhotoBorder::Black;
        assert_eq!(
            stroke(&project, 1000, 500),
            border_pixels(500, project.border_width)
        );
        let frame = TileFrame::new(100, 50, 20.0, 4, 3);
        assert_eq!(
            (frame.outer().r, frame.inner().r, frame.photo().r),
            (20.0, 16.0, 13.0)
        );
        assert_eq!((frame.inner().x, frame.photo().x), (4.0, 7.0));
        // Without an outline there is no gap; the photo has the whole frame.
        let bare = TileFrame::new(100, 50, 20.0, 0, 3);
        assert_eq!(bare.photo(), bare.outer());
    }

    #[test]
    fn the_outline_and_the_gap_make_the_photo_smaller_and_keep_its_shape() {
        let mut fit = project(LayoutKind::SmartMosaic, true);
        fit.border = PhotoBorder::Black;
        fit.border_gap = 0.03;
        // 2000x1000 canvas: the tile is 1000x400 pixels.
        for (rotation, source, whole) in [(0.0, (300, 200), 1.5), (90.0, (300, 200), 1.0 / 1.5)] {
            let plan = TilePlan::of(&fit, &item(rotation), 2000, 1000);
            let inset = plan.photo_inset();
            assert_eq!(inset, plan.stroke + 30);
            let (x, y, w, h) = plan.content_rect(source.0, source.1);
            // The outline still reaches the tile's edge; the whole photo,
            // in its own shape, stands inside the gap.
            assert_eq!((y, h), (0, 400));
            assert!(x + w <= 1000);
            let (photo_w, photo_h) = plan.photo_size(source.0, source.1);
            assert_eq!((photo_w, photo_h), (w - 2 * inset, h - 2 * inset));
            assert!((photo_w as f32 / photo_h as f32 - whole).abs() < 0.01);
        }
        // Filling keeps the outline on the tile and covers the place inside.
        fit.keep_photo_aspect = false;
        let plan = TilePlan::of(&fit, &item(0.0), 2000, 1000);
        let inset = plan.photo_inset();
        assert_eq!(plan.content_rect(300, 200), (0, 0, 1000, 400));
        let (photo_w, photo_h) = plan.photo_size(300, 200);
        assert_eq!(photo_w, 1000 - 2 * inset);
        assert!(photo_h >= 400 - 2 * inset);
        // The outline alone takes its own width; without one the photo has
        // the whole tile.
        fit.border_gap = 0.0;
        let plan = TilePlan::of(&fit, &item(0.0), 2000, 1000);
        assert!(plan.stroke > 0);
        assert_eq!(plan.photo_inset(), plan.stroke);
        fit.border = PhotoBorder::None;
        assert_eq!(TilePlan::of(&fit, &item(0.0), 2000, 1000).photo_inset(), 0);
    }

    #[test]
    fn the_gap_sits_between_the_outline_and_the_photo_only_with_an_outline() {
        let mut project = project(LayoutKind::SmartMosaic, true);
        project.border_gap = 0.02;
        assert_eq!(gap(&project, 1000, 500), 0);
        project.border = PhotoBorder::Black;
        assert_eq!(gap(&project, 1000, 500), 10);
    }

    #[test]
    fn every_photo_gets_the_same_quarter_circles_and_keeps_its_size() {
        for keep in [true, false] {
            let mut project = project(LayoutKind::SmartMosaic, keep);
            let mut small = item(0.0);
            (small.width, small.height) = (0.2, 0.2);
            project.items = vec![item(0.0), small];
            let square = project
                .items
                .iter()
                .map(|item| TilePlan::of(&project, item, 1000, 500).content_rect(300, 200));
            let square = square.collect::<Vec<_>>();
            project.round_corners = true;
            // The larger tile is 500x200 pixels: a tenth of its short side.
            project.corner_radius = 0.1;
            for (item, square) in project.items.iter().zip(&square) {
                let plan = TilePlan::of(&project, item, 1000, 500);
                let framed = plan.content_rect(300, 200);
                assert_eq!(&framed, square, "rounding never resizes a photo");
                assert!((plan.frame(framed.2, framed.3).radius - 20.0).abs() < 0.01);
            }
        }
        // As far in from the side as from the top, also on a wide photo.
        let wide = TileFrame::new(120, 40, 15.0, 0, 0).outer();
        for i in 0..20 {
            assert_eq!(wide.coverage(i, 0, false), wide.coverage(0, i, false));
        }
        assert_eq!(
            (wide.coverage(0, 0, false), wide.coverage(15, 0, false)),
            (0.0, 1.0)
        );
    }

    #[test]
    fn the_sliders_end_makes_circles_when_filling_and_round_ends_when_fitting() {
        let mut fill = project(LayoutKind::Grid, false);
        fill.items = vec![item(0.0)];
        fill.round_corners = true;
        fill.corner_radius = 0.5;
        let plan = TilePlan::of(&fill, &fill.items[0], 1000, 500);
        assert_eq!((plan.geometry.w, plan.geometry.h), (200, 200));
        assert_eq!(plan.frame(200, 200).radius, 100.0);
        let mut fit = fill.clone();
        fit.layout = LayoutKind::SmartMosaic;
        fit.keep_photo_aspect = true;
        let plan = TilePlan::of(&fit, &fit.items[0], 1000, 500);
        assert_eq!(plan.content_rect(300, 200), (100, 0, 300, 200));
        assert_eq!(plan.frame(300, 200).radius, 100.0);
    }

    #[test]
    fn the_outline_lies_within_its_span_in_every_row() {
        for (w, h) in [(1, 1), (5, 5), (31, 30), (120, 81), (301, 77)] {
            for radius in [0.0, 0.4, 3.3, 17.6, 60.0] {
                for stroke in [1, 2, 9, 40] {
                    let frame = TileFrame::new(w, h, radius, stroke, 0);
                    for y in 0..h {
                        let (first, past) = frame.outline_span(y);
                        for x in (0..w.div_ceil(2)).filter(|x| !(first..past).contains(x)) {
                            assert_eq!(frame.outline(x, y), 0.0, "{frame:?} at {x},{y}");
                        }
                    }
                }
            }
        }
    }
}
