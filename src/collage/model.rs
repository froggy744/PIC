use std::collections::HashSet;

use serde::{Deserialize, Serialize};

use crate::db::CollageKey;
use crate::photo_object::PhotoObject;

#[derive(Clone, Debug)]
pub struct CollagePhoto {
    pub id: i64,
    pub folder_id: Option<i64>,
    pub path: String,
    pub filename: String,
    pub thumbnail_path: Option<String>,
    pub mtime: i64,
    pub size_bytes: i64,
    pub library_rotation: i32,
    pub edit_recipe: String,
    pub aspect_ratio: f32,
    /// On-device visual-interest estimate derived from the cached thumbnail.
    /// Smart layout uses this to give the clearest, most visually distinctive
    /// selections the strongest positions instead of trusting selection order.
    pub visual_weight: f32,
    /// Long edge of the original in pixels, 0 while unknown.
    pub source_long_edge: u32,
}

fn photo_aspect_ratio(photo: &PhotoObject) -> f32 {
    let mut width = photo.width().max(1) as u32;
    let mut height = photo.height().max(1) as u32;
    if photo.rotation().rem_euclid(180) == 90 {
        std::mem::swap(&mut width, &mut height);
    }
    let recipe = crate::edit::EditRecipe::decode(&photo.edit_recipe());
    let (width, height) = crate::edit::render::estimated_output_dimensions(width, height, &recipe);
    let ratio = width as f32 / height.max(1) as f32;
    if ratio.is_finite() && ratio > 0.0 {
        ratio
    } else {
        1.5
    }
}

/// Small, deterministic on-device vision model for collage composition.
///
/// A collage should not promote an arbitrary first-selected image.  The model
/// samples the already-generated thumbnail (never the full original) and
/// combines usable exposure, contrast, edge detail, colourfulness and centre
/// detail into a visual-interest score.  It deliberately has a neutral
/// fallback: unavailable/offline thumbnails remain valid collage candidates.
fn visual_interest(photo: &PhotoObject) -> f32 {
    match photo.cached_thumbnail_path() {
        Some(path) => visual_interest_of(&path),
        None => 0.5,
    }
}

/// Visual interest of a cached thumbnail (0.2..1.0; 0.5 when unreadable).
/// Plain values in and out, so it can run on any thread.
pub(super) fn visual_interest_of(path: &str) -> f32 {
    let Ok(image) = image::open(path) else {
        return 0.5;
    };
    let image = image.to_rgb8();
    let (width, height) = image.dimensions();
    if width < 2 || height < 2 {
        return 0.5;
    }
    // Bound work for large cache entries while retaining a representative
    // image sample. Thumbnails are normally 320px, so this is inexpensive.
    let step_x = (width / 96).max(1);
    let step_y = (height / 96).max(1);
    let mut count = 0.0f32;
    let mut sum_luma = 0.0;
    let mut sum_luma_squared = 0.0;
    let mut saturation = 0.0;
    let mut detail = 0.0;
    let mut centre_detail = 0.0;
    let mut centre_count = 0.0f32;
    for y in (step_y..height).step_by(step_y as usize) {
        for x in (step_x..width).step_by(step_x as usize) {
            let pixel = image.get_pixel(x, y).0;
            let luma =
                (0.2126 * pixel[0] as f32 + 0.7152 * pixel[1] as f32 + 0.0722 * pixel[2] as f32)
                    / 255.0;
            let maximum = pixel[0].max(pixel[1]).max(pixel[2]) as f32;
            let minimum = pixel[0].min(pixel[1]).min(pixel[2]) as f32;
            let left = image.get_pixel(x - step_x, y).0;
            let above = image.get_pixel(x, y - step_y).0;
            let left_luma =
                (0.2126 * left[0] as f32 + 0.7152 * left[1] as f32 + 0.0722 * left[2] as f32)
                    / 255.0;
            let above_luma =
                (0.2126 * above[0] as f32 + 0.7152 * above[1] as f32 + 0.0722 * above[2] as f32)
                    / 255.0;
            let edge = (luma - left_luma).abs() + (luma - above_luma).abs();
            count += 1.0;
            sum_luma += luma;
            sum_luma_squared += luma * luma;
            saturation += (maximum - minimum) / 255.0;
            detail += edge;
            // Detail around the centre is a useful, privacy-preserving proxy
            // for a subject without attempting face recognition.
            if x * 4 >= width && x * 4 <= width * 3 && y * 4 >= height && y * 4 <= height * 3 {
                centre_detail += edge;
                centre_count += 1.0;
            }
        }
    }
    if count == 0.0 {
        return 0.5;
    }
    let mean = sum_luma / count;
    let contrast = ((sum_luma_squared / count - mean * mean).max(0.0).sqrt() / 0.24).min(1.0);
    let colour = (saturation / count / 0.45).min(1.0);
    let detail = (detail / count / 0.34).min(1.0);
    let centred =
        (centre_detail / centre_count.max(1.0) / (detail * 0.34).max(0.001)).min(1.5) / 1.5;
    let exposure = 1.0 - ((mean - 0.52).abs() / 0.52).min(1.0) * 0.45;
    (0.18 + contrast * 0.25 + detail * 0.30 + colour * 0.14 + centred * 0.08 + exposure * 0.05)
        .clamp(0.2, 1.0)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum LayoutKind {
    Mosaic,
    SmartMosaic,
    Grid,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum AspectRatio {
    Square,
    FourThree,
    ThreeTwo,
    SixteenNine,
    /// ISO paper sizes share the 1:√2 shape; each is its own choice so the
    /// canvas says which sheet it is printed on.
    A5,
    A4,
    A3,
    UsLetter,
    UsLegal,
    UsTabloid,
    Custom,
}

impl AspectRatio {
    /// Every choice in the order the Aspect ratio list shows it.
    pub const CHOICES: [AspectRatio; 11] = [
        AspectRatio::Square,
        AspectRatio::FourThree,
        AspectRatio::ThreeTwo,
        AspectRatio::SixteenNine,
        AspectRatio::A5,
        AspectRatio::A4,
        AspectRatio::A3,
        AspectRatio::UsLetter,
        AspectRatio::UsLegal,
        AspectRatio::UsTabloid,
        AspectRatio::Custom,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Square => "Square 1:1",
            Self::FourThree => "4:3",
            Self::ThreeTwo => "3:2",
            Self::SixteenNine => "16:9",
            Self::A5 => "A5 (148 × 210 mm)",
            Self::A4 => "A4 (210 × 297 mm)",
            Self::A3 => "A3 (297 × 420 mm)",
            Self::UsLetter => "US Letter (8.5 × 11 in)",
            Self::UsLegal => "US Legal (8.5 × 14 in)",
            Self::UsTabloid => "US Tabloid (11 × 17 in)",
            Self::Custom => "Custom",
        }
    }

    /// The long side over the short side.
    pub fn value(self) -> f32 {
        match self.paper_inches() {
            Some((long, short)) => long / short,
            None => match self {
                Self::FourThree => 4.0 / 3.0,
                Self::ThreeTwo => 3.0 / 2.0,
                Self::SixteenNine => 16.0 / 9.0,
                _ => 1.0,
            },
        }
    }

    /// A paper sheet's long and short side in inches.
    fn paper_inches(self) -> Option<(f32, f32)> {
        const MM: f32 = 1.0 / 25.4;
        match self {
            Self::A5 => Some((210.0 * MM, 148.0 * MM)),
            Self::A4 => Some((297.0 * MM, 210.0 * MM)),
            Self::A3 => Some((420.0 * MM, 297.0 * MM)),
            Self::UsLetter => Some((11.0, 8.5)),
            Self::UsLegal => Some((14.0, 8.5)),
            Self::UsTabloid => Some((17.0, 11.0)),
            _ => None,
        }
    }

    /// For a paper size, its name and long edge in pixels at 300 DPI.
    pub fn print_size(self) -> Option<(&'static str, u32)> {
        let (long, _) = self.paper_inches()?;
        let name = match self {
            Self::A5 => "A5",
            Self::A4 => "A4",
            Self::A3 => "A3",
            Self::UsLetter => "US Letter",
            Self::UsLegal => "US Legal",
            _ => "US Tabloid",
        };
        Some((name, (long * 300.0).round() as u32))
    }
}

#[cfg(test)]
mod aspect_tests {
    use super::AspectRatio;

    #[test]
    fn paper_sizes_have_their_sheet_shape_and_print_size() {
        for paper in [AspectRatio::A5, AspectRatio::A4, AspectRatio::A3] {
            assert!((paper.value() - 2f32.sqrt()).abs() < 0.005, "{paper:?}");
        }
        assert!((AspectRatio::UsLetter.value() - 11.0 / 8.5).abs() < 1e-6);
        assert!((AspectRatio::UsLegal.value() - 14.0 / 8.5).abs() < 1e-6);
        assert!((AspectRatio::UsTabloid.value() - 17.0 / 11.0).abs() < 1e-6);
        assert_eq!(AspectRatio::A4.print_size(), Some(("A4", 3508)));
        assert_eq!(AspectRatio::A3.print_size(), Some(("A3", 4961)));
        assert_eq!(AspectRatio::A5.print_size(), Some(("A5", 2480)));
        assert_eq!(
            AspectRatio::UsLetter.print_size(),
            Some(("US Letter", 3300))
        );
        assert_eq!(
            AspectRatio::UsTabloid.print_size(),
            Some(("US Tabloid", 5100))
        );
        assert_eq!(AspectRatio::SixteenNine.print_size(), None);
        // Every choice is listed once.
        for (index, choice) in AspectRatio::CHOICES.iter().enumerate() {
            assert_eq!(
                AspectRatio::CHOICES.iter().position(|c| c == choice),
                Some(index)
            );
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum CollageOrientation {
    Landscape,
    Portrait,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Background {
    White,
    Black,
    LightGray,
}

impl Background {
    /// The canvas colour; the preview's CSS uses the same values.
    pub fn rgb(self) -> [u8; 3] {
        match self {
            Self::White => [255, 255, 255],
            Self::Black => [0, 0, 0],
            Self::LightGray => [238, 238, 238],
        }
    }
}

/// Optional photo outline separate from the canvas background.
/// None is the default for backwards-compatible projects.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum PhotoBorder {
    #[default]
    None,
    White,
    Black,
    Grey,
}

impl PhotoBorder {
    pub fn rgb(self) -> Option<[u8; 3]> {
        match self {
            Self::None => None,
            Self::White => Some([255, 255, 255]),
            Self::Black => Some([0, 0, 0]),
            Self::Grey => Some([136, 136, 136]),
        }
    }
}

/// Resolve the same physical border width for every photo in a collage.
///
/// The slider stores a resolution-independent fraction of the **canvas**
/// shortest side, never an individual tile. Preview and final export pass
/// their respective canvas dimensions, so output borders scale with image
/// resolution without looking thicker on large tiles or thinner on small ones.
///
/// The factor keeps the slider range visually subtle: its thinnest end is a
/// hairline (1 px in the preview, 1-2 px on a full-size export).
pub(super) fn border_pixels(canvas_short_side: u32, fraction: f32) -> u32 {
    ((canvas_short_side.max(1) as f32 * fraction.clamp(MIN_BORDER_WIDTH, MAX_BORDER_WIDTH) * 0.4)
        .round() as u32)
        .max(1)
}

/// The Thickness slider's thinnest end, a hairline; also the default.
pub const MIN_BORDER_WIDTH: f32 = 0.001;
/// The Opacity slider's faintest end; at 0 the outline would be gone, which
/// is what "No border" is for.
pub const MIN_BORDER_OPACITY: f32 = 0.1;
/// The Thickness slider's thickest end.
pub const MAX_BORDER_WIDTH: f32 = 0.04;

/// The Gap slider's top: 3% of the canvas short side, about twice the
/// thickest outline.
pub const MAX_BORDER_GAP: f32 = 0.03;

/// The clear space between outline and photo, in pixels, for the same
/// canvas short side the outline uses.
pub(super) fn gap_pixels(canvas_short_side: u32, fraction: f32) -> u32 {
    (canvas_short_side.max(1) as f32 * fraction.clamp(0.0, MAX_BORDER_GAP)).round() as u32
}

#[cfg(test)]
mod photo_border_tests {
    use super::{border_pixels, MIN_BORDER_WIDTH};

    #[test]
    fn every_tile_uses_the_same_canvas_border_width() {
        let canvas_width = border_pixels(600, 0.025);
        // Sizes 40, 160 and 500 are deliberately irrelevant: the canvas
        // determines the actual outline stroke for all three tiles.
        for _tile_short_side in [40, 160, 500] {
            assert_eq!(border_pixels(600, 0.025), canvas_width);
        }
        assert_eq!(canvas_width, 6);
    }

    #[test]
    fn width_scales_with_export_resolution_and_slider() {
        assert_eq!(border_pixels(600, 0.005), 1);
        // The thinnest end is a hairline in the preview and on export.
        assert_eq!(border_pixels(600, MIN_BORDER_WIDTH), 1);
        assert_eq!(border_pixels(4000, MIN_BORDER_WIDTH), 2);
        assert_eq!(border_pixels(6000, MIN_BORDER_WIDTH), 2);
        assert_eq!(border_pixels(600, 0.04), 10);
        assert_eq!(border_pixels(2400, 0.025), 24);
    }
}

/// Position and dimensions of the visible shape within its original collage
/// layout tile. Roundness progressively reduces only the longer dimension,
/// keeping the composition centre fixed. At 50% every visible tile is square:
/// a 50% corner radius then clips it into a mathematically true circle.
/// Coordinates use pixels and work identically in preview and final export.
pub(super) fn rounded_tile_bounds(
    width: u32,
    height: u32,
    corner_radius: f32,
) -> (u32, u32, u32, u32) {
    let width = width.max(1);
    let height = height.max(1);
    let side = width.min(height);
    let progress = (corner_radius.clamp(0.0, 0.5) * 2.0) as f64;
    let visible_width = (width as f64 - (width - side) as f64 * progress).round() as u32;
    let visible_height = (height as f64 - (height - side) as f64 * progress).round() as u32;
    let visible_width = visible_width.clamp(1, width);
    let visible_height = visible_height.clamp(1, height);
    (
        (width - visible_width) / 2,
        (height - visible_height) / 2,
        visible_width,
        visible_height,
    )
}

#[cfg(test)]
mod tile_geometry_tests {
    use super::*;

    #[test]
    fn rectangle_and_circle_have_same_centre_for_any_canvas() {
        let item = CollageItem {
            photo: CollagePhoto {
                id: 123,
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
            x: 0.125,
            y: 0.25,
            width: 0.50,
            height: 0.20,
            rotation: 0.0,
            z: 0,
        };
        for (cw, ch) in [(1000, 750), (1920, 1440)] {
            let square = tile_geometry(&item, cw, ch, 0.0);
            let circle = tile_geometry(&item, cw, ch, 0.5);
            assert_eq!(
                square.x * 2 + square.w as i64,
                circle.x * 2 + circle.w as i64
            );
            assert_eq!(
                square.y * 2 + square.h as i64,
                circle.y * 2 + circle.h as i64
            );
            assert_eq!(circle.w, circle.h);
            assert_eq!(square.x, square.slot_x);
        }
    }

    #[test]
    fn border_choice_does_not_affect_shared_geometry() {
        let item = CollageItem {
            photo: CollagePhoto {
                id: 5,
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
            x: 0.2,
            y: 0.1,
            width: 0.35,
            height: 0.3,
            rotation: 0.0,
            z: 0,
        };
        let geometry = tile_geometry(&item, 1920, 1440, 0.15);
        for _border in [
            PhotoBorder::None,
            PhotoBorder::White,
            PhotoBorder::Black,
            PhotoBorder::Grey,
        ] {
            assert_eq!(tile_geometry(&item, 1920, 1440, 0.15), geometry);
        }
    }
}

#[cfg(test)]
mod round_tile_tests {
    use super::rounded_tile_bounds;

    #[test]
    fn no_rounding_keeps_original_layout_tile() {
        assert_eq!(rounded_tile_bounds(300, 110, 0.0), (0, 0, 300, 110));
        assert_eq!(rounded_tile_bounds(80, 200, 0.0), (0, 0, 80, 200));
    }

    #[test]
    fn full_rounding_creates_true_circles_from_rectangular_tiles() {
        assert_eq!(rounded_tile_bounds(300, 110, 0.5), (95, 0, 110, 110));
        assert_eq!(rounded_tile_bounds(80, 200, 0.5), (0, 60, 80, 80));
        assert_eq!(rounded_tile_bounds(140, 140, 0.5), (0, 0, 140, 140));
    }

    #[test]
    fn intermediate_rounding_shrinks_only_longer_axis() {
        assert_eq!(rounded_tile_bounds(300, 100, 0.25), (50, 0, 200, 100));
    }
}

#[derive(Clone, Debug)]
pub struct CollageItem {
    pub photo: CollagePhoto,
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
    pub rotation: f32,
    pub z: usize,
}

impl CollageItem {
    /// The photo's width over height as it shows in the collage: a photo
    /// turned a quarter in its tile counts as standing the other way.
    pub fn shown_aspect(&self) -> f32 {
        let aspect = self.photo.aspect_ratio;
        if super::tile_plan::quarter_turns(self.rotation) % 2 == 1 {
            1.0 / aspect.max(0.01)
        } else {
            aspect
        }
    }
}

/// Shared, pixel-aligned tile position for the live GTK canvas and export.
/// Both use the *same* rounding and centred inset so stroke never changes
/// layout, and screenshots can be compared with exported pixel positions.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct TileGeometry {
    pub slot_x: i64,
    pub slot_y: i64,
    pub slot_w: u32,
    pub slot_h: u32,
    pub x: i64,
    pub y: i64,
    pub w: u32,
    pub h: u32,
}

pub(super) fn tile_geometry(
    item: &CollageItem,
    canvas_w: u32,
    canvas_h: u32,
    radius: f32,
) -> TileGeometry {
    let canvas_w = canvas_w.max(1);
    let canvas_h = canvas_h.max(1);
    let slot_x = (item.x * canvas_w as f32).round() as i64;
    let slot_y = (item.y * canvas_h as f32).round() as i64;
    let slot_w = (item.width * canvas_w as f32)
        .round()
        .clamp(1.0, canvas_w as f32) as u32;
    let slot_h = (item.height * canvas_h as f32)
        .round()
        .clamp(1.0, canvas_h as f32) as u32;
    let (inset_x, inset_y, w, h) = rounded_tile_bounds(slot_w, slot_h, radius);
    TileGeometry {
        slot_x,
        slot_y,
        slot_w,
        slot_h,
        x: slot_x + inset_x as i64,
        y: slot_y + inset_y as i64,
        w,
        h,
    }
}

/// Integer content rectangle for a centered, aspect-preserving fit. Preview
/// and export use the same rounding so photo placement is independent of the
/// canvas resolution.
pub(super) fn fit_content_rect(
    source_width: u32,
    source_height: u32,
    tile_width: u32,
    tile_height: u32,
) -> (u32, u32, u32, u32) {
    let source_width = source_width.max(1) as f64;
    let source_height = source_height.max(1) as f64;
    let tile_width = tile_width.max(1);
    let tile_height = tile_height.max(1);
    let scale = (tile_width as f64 / source_width).min(tile_height as f64 / source_height);
    let width = (source_width * scale).round().clamp(1.0, tile_width as f64) as u32;
    let height = (source_height * scale)
        .round()
        .clamp(1.0, tile_height as f64) as u32;
    (
        (tile_width - width) / 2,
        (tile_height - height) / 2,
        width,
        height,
    )
}

#[cfg(test)]
mod fit_content_rect_tests {
    use super::fit_content_rect;

    #[test]
    fn aspect_fit_is_centered_and_scales_with_the_canvas() {
        assert_eq!(fit_content_rect(1600, 900, 683, 683), (0, 149, 683, 384));
        assert_eq!(fit_content_rect(900, 1600, 683, 683), (149, 0, 384, 683));
        assert_eq!(
            fit_content_rect(3200, 1800, 1366, 1366),
            (0, 299, 1366, 768)
        );
    }

    #[test]
    fn tiny_and_zero_dimensions_stay_inside_tile() {
        assert_eq!(fit_content_rect(0, 0, 20, 10), (5, 0, 10, 10));
    }
}

#[derive(Clone, Debug)]
pub struct CollageProject {
    pub aspect: AspectRatio,
    pub custom_aspect: f32,
    pub orientation: CollageOrientation,
    pub background: Background,
    pub border: PhotoBorder,
    pub border_width: f32,
    /// Clear space between the outline and the photo, as a fraction of the
    /// canvas short side (0 = the outline touches the photo).
    pub border_gap: f32,
    /// How solid the outline is, MIN_BORDER_OPACITY..=1.
    pub border_opacity: f32,
    pub round_corners: bool,
    pub corner_radius: f32,
    pub layout: LayoutKind,
    pub keep_photo_aspect: bool,
    pub spacing: f32,
    pub seed: u64,
    pub items: Vec<CollageItem>,
    /// Which photo sits where (candidate 73). Chosen by a full solve (layout,
    /// canvas, Fit/Fill, photos, Shuffle), re-placed by Spacing, changed by a
    /// dragged swap, rebuilt from the rectangles of a restored draft.
    pub(super) arrangement: Option<super::arrangement::Arrangement>,
}

impl CollageProject {
    pub fn new(photos: Vec<PhotoObject>) -> Self {
        let mut project = Self::blank();
        project.items = photos
            .into_iter()
            .enumerate()
            .map(|(z, photo)| CollageItem {
                photo: collage_photo_from_object(&photo),
                x: 0.0,
                y: 0.0,
                width: 1.0,
                height: 1.0,
                rotation: 0.0,
                z,
            })
            .collect();
        project.choose_smart_canvas();
        project.relayout();
        project
    }

    /// A resumed collage: the draft's settings and arrangement, with no
    /// solve and no second read of each photo.
    pub fn from_draft(draft: &CollageDraft, photos: &[PhotoObject]) -> Self {
        let mut project = Self::blank();
        project.apply_draft(draft, photos);
        project
    }

    /// Default settings and no photos.
    fn blank() -> Self {
        Self {
            aspect: AspectRatio::SixteenNine,
            custom_aspect: 16.0 / 9.0,
            orientation: CollageOrientation::Landscape,
            background: Background::White,
            border: PhotoBorder::None,
            border_width: default_border_width(),
            border_gap: 0.0,
            border_opacity: 1.0,
            round_corners: false,
            corner_radius: 0.06,
            layout: LayoutKind::SmartMosaic,
            keep_photo_aspect: true,
            spacing: 0.018,
            seed: 1,
            arrangement: None,
            items: Vec::new(),
        }
    }

    /// Pick the closest supported canvas shape for a new Smart AI collage.
    /// The weighted log-distance is stable across portrait and landscape
    /// photos, and using visual interest lets the strongest selections have
    /// more influence than incidental supporting shots.  Users can still
    /// choose any aspect manually after the initial recommendation.
    pub fn choose_smart_canvas(&mut self) {
        if self.items.is_empty() {
            return;
        }
        let candidates = [
            (AspectRatio::Square, CollageOrientation::Landscape),
            (AspectRatio::FourThree, CollageOrientation::Landscape),
            (AspectRatio::ThreeTwo, CollageOrientation::Landscape),
            (AspectRatio::SixteenNine, CollageOrientation::Landscape),
            (AspectRatio::Square, CollageOrientation::Portrait),
            (AspectRatio::FourThree, CollageOrientation::Portrait),
            (AspectRatio::ThreeTwo, CollageOrientation::Portrait),
            (AspectRatio::SixteenNine, CollageOrientation::Portrait),
        ];
        let (aspect, orientation) = candidates
            .into_iter()
            .min_by(
                |(left_aspect, left_orientation), (right_aspect, right_orientation)| {
                    let cost = |aspect: AspectRatio, orientation: CollageOrientation| {
                        let canvas = match orientation {
                            CollageOrientation::Landscape => aspect.value(),
                            CollageOrientation::Portrait => 1.0 / aspect.value(),
                        };
                        self.items
                            .iter()
                            .map(|item| {
                                let importance = item.photo.visual_weight.max(0.2);
                                importance * (canvas / item.shown_aspect().max(0.01)).ln().powi(2)
                            })
                            .sum::<f32>()
                    };
                    cost(*left_aspect, *left_orientation)
                        .total_cmp(&cost(*right_aspect, *right_orientation))
                },
            )
            .expect("Smart canvas candidates are never empty");
        self.aspect = aspect;
        self.orientation = orientation;
        self.custom_aspect = aspect.value();
    }

    pub fn relayout(&mut self) {
        crate::collage::layout::apply(self);
    }

    /// Change only the gutter sizes; keep Smart AI's chosen composition while
    /// dragging Spacing. Unlike relayout(), this performs no global search.
    pub fn relayout_spacing(&mut self) {
        crate::collage::layout::apply_spacing(self);
    }

    pub fn base_aspect_ratio(&self) -> f32 {
        if self.aspect == AspectRatio::Custom {
            self.custom_aspect.max(0.01)
        } else {
            self.aspect.value()
        }
    }

    pub fn effective_aspect_ratio(&self) -> f32 {
        let ratio = self.base_aspect_ratio();
        match self.orientation {
            CollageOrientation::Landscape => ratio.max(1.0 / ratio),
            CollageOrientation::Portrait => ratio.min(1.0 / ratio),
        }
    }

    pub fn set_photos(&mut self, photos: Vec<PhotoObject>) {
        let existing = self
            .items
            .iter()
            .cloned()
            .map(|item| (item.photo.id, item))
            .collect::<std::collections::HashMap<_, _>>();
        let mut seen = HashSet::new();
        self.items = photos
            .into_iter()
            .filter(|photo| seen.insert(photo.id()))
            .enumerate()
            .map(|(z, photo)| {
                existing
                    .get(&photo.id())
                    .cloned()
                    .unwrap_or_else(|| CollageItem {
                        photo: collage_photo_from_object(&photo),
                        x: 0.0,
                        y: 0.0,
                        width: 1.0,
                        height: 1.0,
                        rotation: 0.0,
                        z,
                    })
            })
            .collect();
        for (z, item) in self.items.iter_mut().enumerate() {
            item.z = z;
        }
        self.relayout();
    }

    /// Refresh embedded photo metadata (edits, rotations, thumbnails) for
    /// matching ids without touching the saved arrangement. Used when
    /// returning from the photo editor so tiles reflect latest edits.
    pub fn refresh_photo_metadata(&mut self, photos: &[PhotoObject]) {
        for item in self.items.iter_mut() {
            if let Some(photo) = photos.iter().find(|photo| photo.id() == item.photo.id) {
                item.photo = collage_photo_from_object(photo);
            }
        }
    }

    pub fn shuffle(&mut self) {
        self.seed = self.seed.wrapping_mul(6364136223846793005).wrapping_add(1);
        let mut random = self.seed;
        for index in (1..self.items.len()).rev() {
            random = random
                .wrapping_mul(2862933555777941757)
                .wrapping_add(3037000493);
            let swap_index = (random % (index as u64 + 1)) as usize;
            self.items.swap(index, swap_index);
        }
        self.relayout();
    }

    /// A dragged swap: the two photos exchange places in the arrangement,
    /// so a later Spacing change keeps them there. Rotation stays with its
    /// photo.
    pub fn swap_item_positions(&mut self, first: usize, second: usize) {
        if first == second || first >= self.items.len() || second >= self.items.len() {
            return;
        }
        if let Some(mut arrangement) = self.arrangement.take() {
            arrangement.swap(first, second);
            crate::collage::layout::place(self, arrangement);
            return;
        }
        // No arrangement yet (a restored draft that lost a photo): swap the
        // rectangles; the next full solve replaces them anyway.
        let (a, b) = (self.items[first].clone(), self.items[second].clone());
        for (item, from) in [(first, &b), (second, &a)] {
            let item = &mut self.items[item];
            item.x = from.x;
            item.y = from.y;
            item.width = from.width;
            item.height = from.height;
        }
    }

    /// Snapshot of every user-visible project decision, ready to persist.
    /// Geometry is stored per photo id; photos are re-fetched from the
    /// library when the draft is restored so edits/rotations stay current.
    pub fn to_draft(&self) -> CollageDraft {
        CollageDraft {
            version: COLLAGE_DRAFT_VERSION,
            saved_photo_id: None,
            saved_draft_id: None,
            layout: self.layout,
            orientation: self.orientation,
            aspect: self.aspect,
            custom_aspect: self.custom_aspect,
            background: self.background,
            border: self.border,
            border_width: self.border_width,
            border_gap: self.border_gap,
            border_opacity: self.border_opacity,
            round_corners: self.round_corners,
            corner_radius: self.corner_radius,
            spacing: self.spacing,
            keep_photo_aspect: self.keep_photo_aspect,
            seed: self.seed,
            items: self
                .items
                .iter()
                .map(|item| DraftItem {
                    id: item.photo.id,
                    x: item.x,
                    y: item.y,
                    width: item.width,
                    height: item.height,
                    rotation: item.rotation,
                    z: item.z,
                })
                .collect(),
        }
    }

    /// Restore settings and per-photo geometry from a draft. `photos` are
    /// freshly fetched from the library; draft entries whose photo is gone
    /// are dropped, and the remaining geometry is applied as saved (no
    /// relayout, the saved arrangement is the point of a draft).
    pub fn apply_draft(&mut self, draft: &CollageDraft, photos: &[PhotoObject]) {
        self.restore(draft, |id| {
            photos
                .iter()
                .find(|photo| photo.id() == id)
                .map(collage_photo_from_object)
        });
    }

    /// `apply_draft` over plain photo values: `photo(id)` is the library's
    /// current photo, or `None` when it is gone.
    pub(super) fn restore(
        &mut self,
        draft: &CollageDraft,
        mut photo: impl FnMut(i64) -> Option<CollagePhoto>,
    ) {
        self.layout = draft.layout;
        self.orientation = draft.orientation;
        self.aspect = draft.aspect;
        // A draft is outside data: every value comes back inside the range
        // its control can show.
        self.custom_aspect = draft.custom_aspect.clamp(0.01, 100.0);
        self.background = draft.background;
        self.border = draft.border;
        self.border_width = draft.border_width.clamp(MIN_BORDER_WIDTH, MAX_BORDER_WIDTH);
        self.border_gap = draft.border_gap.clamp(0.0, MAX_BORDER_GAP);
        self.border_opacity = draft.border_opacity.clamp(MIN_BORDER_OPACITY, 1.0);
        self.corner_radius = draft.corner_radius.clamp(0.0, 0.5);
        self.round_corners = draft.round_corners && self.corner_radius > 0.0;
        self.spacing = draft.spacing.clamp(0.0, 0.08);
        self.keep_photo_aspect = draft.keep_photo_aspect;
        self.seed = draft.seed;
        let mut items: Vec<CollageItem> = draft
            .items
            .iter()
            .filter_map(|entry| {
                Some(CollageItem {
                    photo: photo(entry.id)?,
                    x: entry.x,
                    y: entry.y,
                    width: entry.width,
                    height: entry.height,
                    rotation: entry.rotation,
                    z: entry.z,
                })
            })
            .collect();
        items.sort_by_key(|item| item.z);
        for (z, item) in items.iter_mut().enumerate() {
            item.z = z;
        }
        let complete = items.len() == draft.items.len();
        self.items = items;
        // Spacing must keep the saved arrangement: read it back from the
        // rectangles. A draft that lost a photo would show a hole where it
        // was, so it is solved afresh instead.
        self.arrangement = complete
            .then(|| {
                super::arrangement::Arrangement::from_items(
                    crate::collage::layout::gaps(self),
                    &self.items,
                    self.effective_aspect_ratio(),
                    self.spacing,
                )
            })
            .flatten();
        if !complete {
            self.relayout();
        }
    }
}

fn collage_photo_from_object(photo: &PhotoObject) -> CollagePhoto {
    CollagePhoto {
        id: photo.id(),
        folder_id: Some(photo.folder_id()),
        path: photo.path(),
        filename: photo.filename(),
        thumbnail_path: photo.cached_thumbnail_path(),
        mtime: photo.mtime(),
        size_bytes: photo.size_bytes(),
        library_rotation: photo.rotation(),
        edit_recipe: photo.edit_recipe(),
        aspect_ratio: photo_aspect_ratio(photo),
        visual_weight: visual_interest(photo),
        source_long_edge: photo.long_edge(),
    }
}

pub const COLLAGE_DRAFT_VERSION: u32 = 1;

fn default_border_width() -> f32 {
    MIN_BORDER_WIDTH
}

fn default_border_opacity() -> f32 {
    1.0
}

/// Persisted snapshot of an in-progress collage; stored as JSON in the
/// library's settings table so work survives leaving the collage editor.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct CollageDraft {
    pub version: u32,
    #[serde(default)]
    pub saved_photo_id: Option<i64>,
    /// The `collage_drafts` row of a collage that was never exported.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub saved_draft_id: Option<i64>,
    pub layout: LayoutKind,
    pub orientation: CollageOrientation,
    pub aspect: AspectRatio,
    pub custom_aspect: f32,
    pub background: Background,
    #[serde(default)]
    pub border: PhotoBorder,
    #[serde(default = "default_border_width")]
    pub border_width: f32,
    #[serde(default)]
    pub border_gap: f32,
    #[serde(default = "default_border_opacity")]
    pub border_opacity: f32,
    pub round_corners: bool,
    pub corner_radius: f32,
    pub spacing: f32,
    pub keep_photo_aspect: bool,
    pub seed: u64,
    pub items: Vec<DraftItem>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct DraftItem {
    pub id: i64,
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
    pub rotation: f32,
    pub z: usize,
}

pub fn draft_to_json(project: &CollageProject) -> String {
    project.to_draft().to_json()
}

impl CollageDraft {
    /// Where the collage is stored, if it is.
    pub fn key(&self) -> Option<CollageKey> {
        (self.saved_photo_id.map(CollageKey::Exported))
            .or(self.saved_draft_id.map(CollageKey::Draft))
    }

    pub fn set_key(&mut self, key: CollageKey) {
        (self.saved_photo_id, self.saved_draft_id) = match key {
            CollageKey::Exported(id) => (Some(id), None),
            CollageKey::Draft(id) => (None, Some(id)),
        };
    }

    /// The one JSON form of a draft, for the settings key and the saved
    /// collage alike.
    pub fn to_json(&self) -> String {
        serde_json::to_string(self).unwrap_or_else(|_| "null".to_string())
    }
}

pub fn draft_from_json(json: &str) -> Option<CollageDraft> {
    let draft = serde_json::from_str::<CollageDraft>(json).ok()?;
    if draft.version != COLLAGE_DRAFT_VERSION {
        return None;
    }
    Some(draft)
}

#[cfg(test)]
mod draft_tests {
    use super::*;

    #[test]
    fn draft_json_round_trips_project_settings_and_rejects_versions() {
        let project = CollageProject {
            aspect: AspectRatio::Square,
            custom_aspect: 1.5,
            orientation: CollageOrientation::Portrait,
            background: Background::Black,
            border: PhotoBorder::Grey,
            border_width: 0.025,
            border_gap: 0.02,
            border_opacity: 0.5,
            round_corners: true,
            corner_radius: 0.15,
            layout: LayoutKind::Grid,
            keep_photo_aspect: false,
            spacing: 0.05,
            seed: 42,
            arrangement: None,
            items: vec![CollageItem {
                photo: CollagePhoto {
                    id: 7,
                    folder_id: None,
                    path: String::new(),
                    filename: "a.jpg".to_string(),
                    thumbnail_path: None,
                    mtime: 0,
                    size_bytes: 0,
                    library_rotation: 0,
                    edit_recipe: String::new(),
                    aspect_ratio: 1.5,
                    visual_weight: 0.5,
                    source_long_edge: 0,
                },
                x: 0.25,
                y: 0.5,
                width: 0.5,
                height: 0.5,
                rotation: 90.0,
                z: 0,
            }],
        };
        // No relayout here: it is allowed to reset per-item rotations, and
        // the draft must capture project state exactly as the user left it.
        let json = draft_to_json(&project);
        let draft = draft_from_json(&json).expect("round trip");
        assert_eq!(draft.version, COLLAGE_DRAFT_VERSION);
        assert_eq!(draft.layout, LayoutKind::Grid);
        assert_eq!(draft.orientation, CollageOrientation::Portrait);
        assert_eq!(draft.background, Background::Black);
        assert_eq!(draft.border, PhotoBorder::Grey);
        assert!((draft.border_width - 0.025).abs() < 1e-6);
        assert!((draft.border_gap - 0.02).abs() < 1e-6);
        assert!((draft.border_opacity - 0.5).abs() < 1e-6);
        assert_eq!(draft.aspect, AspectRatio::Square);
        assert!((draft.custom_aspect - 1.5).abs() < 1e-6);
        assert!(draft.round_corners);
        assert!((draft.corner_radius - 0.15).abs() < 1e-6);
        assert!((draft.spacing - 0.05).abs() < 1e-6);
        assert_eq!(draft.seed, 42);
        assert!(!draft.keep_photo_aspect);
        assert_eq!(draft.items.len(), 1);
        assert_eq!(draft.items[0].id, 7);
        assert!((draft.items[0].rotation - 90.0).abs() < 1e-6);
        // Drafts from a different schema version must be refused.
        let mut foreign = draft_to_json(&project);
        foreign = foreign.replace("\"version\":1", "\"version\":99");
        assert!(draft_from_json(&foreign).is_none());
    }

    #[test]
    fn apply_draft_restores_settings_and_drops_missing_photos() {
        let json = r#"{
            "version": 1,
            "layout": "Grid",
            "orientation": "Portrait",
            "aspect": "Square",
            "custom_aspect": 1.0,
            "background": "LightGray",
            "round_corners": true,
            "corner_radius": 0.1,
            "spacing": 0.02,
            "keep_photo_aspect": false,
            "seed": 9,
            "items": [
                {"id": 11, "x": 0.0, "y": 0.0, "width": 0.5, "height": 1.0, "rotation": 0.0, "z": 0},
                {"id": 99, "x": 0.5, "y": 0.0, "width": 0.5, "height": 1.0, "rotation": 90.0, "z": 1}
            ]
        }"#;
        let draft = draft_from_json(json).expect("parse");
        let mut project = CollageProject {
            aspect: AspectRatio::SixteenNine,
            custom_aspect: 16.0 / 9.0,
            orientation: CollageOrientation::Landscape,
            background: Background::White,
            border: PhotoBorder::None,
            border_width: default_border_width(),
            border_gap: 0.0,
            border_opacity: 1.0,
            round_corners: false,
            corner_radius: 0.0,
            layout: LayoutKind::Mosaic,
            keep_photo_aspect: true,
            spacing: 0.0,
            seed: 1,
            arrangement: None,
            items: Vec::new(),
        };
        // No photos supplied: every draft entry refers to a missing photo,
        // so the arrangement must end up empty instead of panicking.
        project.apply_draft(&draft, &[]);
        assert!(project.items.is_empty());
        assert_eq!(project.layout, LayoutKind::Grid);
        assert_eq!(project.orientation, CollageOrientation::Portrait);
        assert_eq!(project.background, Background::LightGray);
        assert_eq!(project.border, PhotoBorder::None);
        assert!((project.border_width - default_border_width()).abs() < 1e-6);
        assert!(project.round_corners);
        assert!((project.spacing - 0.02).abs() < 1e-6);
        assert_eq!(project.seed, 9);
    }
}
