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
    /// Slot and visible (rounding-shrunk) rectangle on the canvas, in pixels.
    pub geometry: TileGeometry,
    /// Fit: the whole photo inside the tile on the background. Otherwise the
    /// photo fills (and is cropped to) the tile.
    pub contain: bool,
    /// Corner radius as a fraction of each side (0 = square, 0.5 = ellipse).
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

pub(super) fn radius(project: &CollageProject) -> f32 {
    if project.round_corners {
        project.corner_radius.clamp(0.0, 0.5)
    } else {
        0.0
    }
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
        let radius = radius(project);
        TilePlan {
            geometry: tile_geometry(item, canvas_w, canvas_h, radius),
            contain: contains(project),
            radius,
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

/// The outline drawn just inside a shape of `w`×`h` whose corners use
/// `radius`: the band between the shape's own edge and an inner rounded
/// rectangle inset by the stroke.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct BorderBand {
    pub inset: f32,
    pub outer_rx: f32,
    pub outer_ry: f32,
    pub inner_rx: f32,
    pub inner_ry: f32,
}

pub(super) fn border_band(w: u32, h: u32, radius: f32, stroke: u32) -> Option<BorderBand> {
    if w == 0 || h == 0 || stroke == 0 {
        return None;
    }
    let inset = stroke.max(1).min(w.min(h) / 2);
    if inset == 0 {
        return None;
    }
    let fraction = radius.clamp(0.0, 0.5);
    let inset = inset as f32;
    Some(BorderBand {
        inset,
        outer_rx: w as f32 * fraction,
        outer_ry: h as f32 * fraction,
        inner_rx: (w as f32 * fraction - inset).max(0.0),
        inner_ry: (h as f32 * fraction - inset).max(0.0),
    })
}

/// The clear ring between the outline and the photo: from the outline's
/// inner edge (`outer_*`, inset by the stroke) to the photo's edge (`inner_*`,
/// inset by stroke + gap). Its corners follow the tile's own rounding, so a
/// circle stays a circle.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct GapBand {
    pub outer_inset: f32,
    pub outer_rx: f32,
    pub outer_ry: f32,
    pub inner_inset: f32,
    pub inner_rx: f32,
    pub inner_ry: f32,
}

pub(super) fn gap_band(w: u32, h: u32, radius: f32, stroke: u32, gap: u32) -> Option<GapBand> {
    let border = border_band(w, h, radius, stroke)?;
    if gap == 0 {
        return None;
    }
    let inner_inset = (stroke.max(1) + gap).min(w.min(h) / 2) as f32;
    if inner_inset <= border.inset {
        return None;
    }
    Some(GapBand {
        outer_inset: border.inset,
        outer_rx: border.inner_rx,
        outer_ry: border.inner_ry,
        inner_inset,
        inner_rx: (border.outer_rx - inner_inset).max(0.0),
        inner_ry: (border.outer_ry - inner_inset).max(0.0),
    })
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
    fn no_outline_means_no_stroke_and_the_band_follows_the_corners() {
        let mut project = project(LayoutKind::SmartMosaic, true);
        assert_eq!(stroke(&project, 1000, 500), 0);
        project.border = PhotoBorder::Black;
        assert_eq!(
            stroke(&project, 1000, 500),
            border_pixels(500, project.border_width)
        );
        let band = border_band(100, 50, 0.2, 4).unwrap();
        assert_eq!((band.outer_rx, band.outer_ry), (20.0, 10.0));
        assert_eq!((band.inner_rx, band.inner_ry), (16.0, 6.0));
        assert_eq!(border_band(100, 50, 0.2, 0), None);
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
        let band = gap_band(100, 50, 0.2, 4, 3).unwrap();
        assert_eq!((band.outer_inset, band.inner_inset), (4.0, 7.0));
        assert_eq!((band.outer_rx, band.outer_ry), (16.0, 6.0));
        assert_eq!((band.inner_rx, band.inner_ry), (13.0, 3.0));
        assert_eq!(gap_band(100, 50, 0.2, 4, 0), None);
        assert_eq!(gap_band(100, 50, 0.2, 0, 3), None);
    }
}
