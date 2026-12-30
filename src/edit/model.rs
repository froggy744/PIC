use super::adjustments;
use super::recipe_parts::Part;
use super::tone_curve::CurveChannel;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CropRect {
    pub left: f32,
    pub top: f32,
    pub right: f32,
    pub bottom: f32,
}

impl Default for CropRect {
    fn default() -> Self {
        Self {
            left: 0.0,
            top: 0.0,
            right: 1.0,
            bottom: 1.0,
        }
    }
}

impl CropRect {
    pub fn normalized(self) -> Self {
        let mut left = self.left.clamp(0.0, 1.0);
        let mut right = self.right.clamp(0.0, 1.0);
        let mut top = self.top.clamp(0.0, 1.0);
        let mut bottom = self.bottom.clamp(0.0, 1.0);
        if right < left {
            std::mem::swap(&mut left, &mut right);
        }
        if bottom < top {
            std::mem::swap(&mut top, &mut bottom);
        }
        if right - left < 0.01 {
            right = (left + 0.01).min(1.0);
            left = (right - 0.01).max(0.0);
        }
        if bottom - top < 0.01 {
            bottom = (top + 0.01).min(1.0);
            top = (bottom - 0.01).max(0.0);
        }
        Self {
            left,
            top,
            right,
            bottom,
        }
    }

    pub fn is_full(self) -> bool {
        (self.left.abs() < 0.0001)
            && (self.top.abs() < 0.0001)
            && ((self.right - 1.0).abs() < 0.0001)
            && ((self.bottom - 1.0).abs() < 0.0001)
    }

    /// Compose a crop selected inside the already-cropped image with the
    /// persisted crop. This makes repeated crop operations predictable while
    /// keeping every crop normalized to the original edited frame.
    pub fn compose(self, child: CropRect) -> CropRect {
        let parent = self.normalized();
        let child = child.normalized();
        let width = parent.right - parent.left;
        let height = parent.bottom - parent.top;
        CropRect {
            left: parent.left + child.left * width,
            top: parent.top + child.top * height,
            right: parent.left + child.right * width,
            bottom: parent.top + child.bottom * height,
        }
        .normalized()
    }
}

/// Which point of an overlay's bounding box is pinned at `(x, y)`.
///
/// Anchors are saved with the edit recipe so pasted overlays remain pinned to
/// the chosen edge/corner even when the destination photo's aspect changes.
/// The historical five anchor codes are kept for existing library records.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OverlayAnchor {
    TopLeft,
    TopCenter,
    TopRight,
    CenterLeft,
    Center,
    CenterRight,
    BottomLeft,
    BottomCenter,
    BottomRight,
}

impl OverlayAnchor {
    #[cfg(test)]
    pub const ALL: [OverlayAnchor; 9] = [
        Self::TopLeft,
        Self::TopCenter,
        Self::TopRight,
        Self::CenterLeft,
        Self::Center,
        Self::CenterRight,
        Self::BottomLeft,
        Self::BottomCenter,
        Self::BottomRight,
    ];

    pub fn from_grid(col: u8, row: u8) -> Self {
        match (col.min(2), row.min(2)) {
            (0, 0) => Self::TopLeft,
            (1, 0) => Self::TopCenter,
            (2, 0) => Self::TopRight,
            (0, 1) => Self::CenterLeft,
            (1, 1) => Self::Center,
            (2, 1) => Self::CenterRight,
            (0, 2) => Self::BottomLeft,
            (1, 2) => Self::BottomCenter,
            _ => Self::BottomRight,
        }
    }

    pub fn grid_position(self) -> (u8, u8) {
        match self {
            Self::TopLeft => (0, 0),
            Self::TopCenter => (1, 0),
            Self::TopRight => (2, 0),
            Self::CenterLeft => (0, 1),
            Self::Center => (1, 1),
            Self::CenterRight => (2, 1),
            Self::BottomLeft => (0, 2),
            Self::BottomCenter => (1, 2),
            Self::BottomRight => (2, 2),
        }
    }

    /// Normalized point within the layer rectangle: left/centre/right and
    /// top/middle/bottom. Used for both image and text geometry.
    pub fn factors(self) -> (f32, f32) {
        let (col, row) = self.grid_position();
        (f32::from(col) * 0.5, f32::from(row) * 0.5)
    }

    pub fn code(self) -> &'static str {
        match self {
            Self::TopLeft => "tl",
            Self::TopCenter => "tc",
            Self::TopRight => "tr",
            Self::CenterLeft => "cl",
            Self::Center => "c",
            Self::CenterRight => "cr",
            Self::BottomLeft => "bl",
            Self::BottomCenter => "bc",
            Self::BottomRight => "br",
        }
    }

    pub fn from_code(code: &str) -> Option<Self> {
        match code {
            "tl" => Some(Self::TopLeft),
            "tc" => Some(Self::TopCenter),
            "tr" => Some(Self::TopRight),
            "cl" => Some(Self::CenterLeft),
            "c" => Some(Self::Center),
            "cr" => Some(Self::CenterRight),
            "bl" => Some(Self::BottomLeft),
            "bc" => Some(Self::BottomCenter),
            "br" => Some(Self::BottomRight),
            _ => None,
        }
    }
}

/// Horizontal alignment of the lines inside a text layer's bounding box.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TextAlign {
    Left,
    Center,
    Right,
}

impl TextAlign {
    pub fn code(self) -> &'static str {
        match self {
            Self::Left => "l",
            Self::Center => "c",
            Self::Right => "r",
        }
    }

    pub fn from_code(code: &str) -> Option<Self> {
        match code {
            "l" => Some(Self::Left),
            "c" => Some(Self::Center),
            "r" => Some(Self::Right),
            _ => None,
        }
    }
}

/// Axis-aligned rectangle in normalized final-photo space (0..1 per axis).
///
/// Overlay geometry is stored and rendered relative to the final photograph
/// dimensions, never in screen or canvas pixels, so an overlay placed on a
/// 6000x4000 photo keeps the same relative position and size when pasted onto
/// a 4000x6000 photo.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct NormRect {
    pub left: f32,
    pub top: f32,
    pub width: f32,
    pub height: f32,
}

impl NormRect {
    pub fn right(self) -> f32 {
        self.left + self.width
    }

    pub fn bottom(self) -> f32 {
        self.top + self.height
    }

    /// Translate-only clamp that keeps the rectangle inside the photo when it
    /// fits, and centres it on axes where it is larger than the photo.
    /// Size is never altered, so an overlay's aspect ratio survives dragging.
    pub fn clamp_inside(self) -> Self {
        let width = self.width.max(0.0);
        let height = self.height.max(0.0);
        let left = if width >= 1.0 {
            (1.0 - width) * 0.5
        } else {
            self.left.clamp(0.0, 1.0 - width)
        };
        let top = if height >= 1.0 {
            (1.0 - height) * 0.5
        } else {
            self.top.clamp(0.0, 1.0 - height)
        };
        Self {
            left,
            top,
            width,
            height,
        }
    }
}

/// One image overlay placed on a photograph.
///
/// Positions and sizes are resolution-independent: `(x, y)` is the normalized
/// photo position of `anchor`, and `width` is the overlay's width as a fraction
/// of the photo's width. Height is derived from the asset's intrinsic aspect
/// ratio and the photo's aspect ratio, which preserves the overlay's pixel
/// aspect ratio across any destination dimensions.
#[derive(Clone, Debug, PartialEq)]
pub struct OverlaySpec {
    /// Content hash (blake3 hex) of the managed copy in the overlay
    /// directory. Recipes saved before copies existed hold the original's
    /// `file:` URI here instead, until the overlay store copies it.
    pub asset: String,
    /// `file:` URI of the image the user chose. While it is readable it is
    /// drawn, so edits to the original show; the copy covers a moved or
    /// deleted original. `None` for overlays imported before links were kept.
    pub source: Option<String>,
    pub anchor: OverlayAnchor,
    pub x: f32,
    pub y: f32,
    pub width: f32,
    /// 0.0 ..= 1.0
    pub opacity: f32,
    /// Degrees. Reserved for future rotation controls; 0.0 for now.
    pub rotation: f32,
    pub visible: bool,
}

impl OverlaySpec {
    pub const MIN_WIDTH: f32 = 0.02;
    pub const MAX_WIDTH: f32 = 1.0;
    pub const DEFAULT_WIDTH: f32 = 0.25;
    #[cfg(test)]
    pub const POSITION_MARGIN: f32 = 0.03;

    /// A centered overlay covering a quarter of the photo's width.
    pub fn new_centered(asset: impl Into<String>) -> Self {
        Self {
            asset: asset.into(),
            source: None,
            anchor: OverlayAnchor::Center,
            x: 0.5,
            y: 0.5,
            width: Self::DEFAULT_WIDTH,
            opacity: 1.0,
            rotation: 0.0,
            visible: true,
        }
    }

    /// Normalized rectangle for this overlay on a photo of the given
    /// dimensions. `asset_aspect` is the overlay image's width / height.
    pub fn rect(&self, photo_width: f32, photo_height: f32, asset_aspect: f32) -> NormRect {
        let photo_width = photo_width.max(1.0e-6);
        let photo_height = photo_height.max(1.0e-6);
        let aspect = if asset_aspect.is_finite() && asset_aspect > 1.0e-6 {
            asset_aspect
        } else {
            1.0
        };
        let width = self.width.clamp(Self::MIN_WIDTH, Self::MAX_WIDTH);
        // Pixel height = pixel width / asset aspect; normalized height divides
        // that by the photo height.
        let height = width * photo_width / photo_height / aspect;
        let (ax, ay) = self.anchor.factors();
        let (left, top) = (self.x - width * ax, self.y - height * ay);
        NormRect {
            left,
            top,
            width,
            height,
        }
    }

    /// Re-express position and size as a stored anchor point plus width
    /// fraction. `photo_*` and `asset_aspect` are accepted so callers can pass
    /// them uniformly; only the anchor mapping needs them indirectly through
    /// the rectangle itself.
    pub fn set_rect(
        &mut self,
        rect: NormRect,
        _photo_width: f32,
        _photo_height: f32,
        _asset_aspect: f32,
    ) {
        let rect = NormRect {
            left: rect.left,
            top: rect.top,
            width: rect.width.clamp(Self::MIN_WIDTH, Self::MAX_WIDTH),
            height: rect.height,
        };
        self.width = rect.width;
        let (ax, ay) = self.anchor.factors();
        let (x, y) = (rect.left + rect.width * ax, rect.top + rect.height * ay);
        self.x = x;
        self.y = y;
    }

    /// Change the anchor while keeping the overlay exactly where it is.
    #[allow(dead_code)]
    pub fn reanchor(
        &mut self,
        anchor: OverlayAnchor,
        photo_width: f32,
        photo_height: f32,
        asset_aspect: f32,
    ) {
        let rect = self.rect(photo_width, photo_height, asset_aspect);
        self.anchor = anchor;
        self.set_rect(rect, photo_width, photo_height, asset_aspect);
    }

    /// Restore the default placement used when an overlay is first added.
    #[cfg(test)]
    pub fn position_at(&mut self, anchor: OverlayAnchor) {
        let margin = Self::POSITION_MARGIN;
        self.anchor = anchor;
        let (col, row) = anchor.grid_position();
        let values = [margin, 0.5, 1.0 - margin];
        let (x, y) = (values[usize::from(col)], values[usize::from(row)]);
        self.x = x;
        self.y = y;
    }

    pub fn reset_placement(&mut self) {
        self.anchor = OverlayAnchor::Center;
        self.x = 0.5;
        self.y = 0.5;
        self.width = Self::DEFAULT_WIDTH;
        self.opacity = 1.0;
        self.rotation = 0.0;
        self.visible = true;
    }

    /// Widest fraction this overlay may occupy while still fitting inside the
    /// photo both horizontally and vertically, preserving aspect ratio.
    pub fn max_fitting_width(photo_width: f32, photo_height: f32, asset_aspect: f32) -> f32 {
        let photo_width = photo_width.max(1.0);
        let photo_height = photo_height.max(1.0);
        let aspect = if asset_aspect.is_finite() && asset_aspect > 1.0e-6 {
            asset_aspect
        } else {
            1.0
        };
        let by_height = photo_height * aspect / photo_width;
        Self::MAX_WIDTH.min(by_height).max(Self::MIN_WIDTH)
    }

    pub fn fit_to_width(&mut self, photo_width: f32, photo_height: f32, asset_aspect: f32) {
        let photo_width = photo_width.max(1.0);
        let photo_height = photo_height.max(1.0);
        let aspect = if asset_aspect.is_finite() && asset_aspect > 1.0e-6 {
            asset_aspect
        } else {
            1.0
        };
        let current = self.rect(photo_width, photo_height, aspect);
        let centre_y = current.top + current.height * 0.5;
        let height = Self::MAX_WIDTH * photo_width / photo_height / aspect;
        let top = if height >= 1.0 {
            (1.0 - height) * 0.5
        } else {
            (centre_y - height * 0.5).clamp(0.0, 1.0 - height)
        };
        self.set_rect(
            NormRect {
                left: 0.0,
                top,
                width: Self::MAX_WIDTH,
                height,
            },
            photo_width,
            photo_height,
            asset_aspect,
        );
    }

    pub fn fit_to_screen(&mut self, photo_width: f32, photo_height: f32, asset_aspect: f32) {
        let photo_width = photo_width.max(1.0);
        let photo_height = photo_height.max(1.0);
        let aspect = if asset_aspect.is_finite() && asset_aspect > 1.0e-6 {
            asset_aspect
        } else {
            1.0
        };
        let width = Self::max_fitting_width(photo_width, photo_height, aspect);
        let height = width * photo_width / photo_height / aspect;
        self.set_rect(
            NormRect {
                left: (1.0 - width) * 0.5,
                top: (1.0 - height) * 0.5,
                width,
                height,
            },
            photo_width,
            photo_height,
            asset_aspect,
        );
    }
}

fn next_text_layer_id() -> String {
    use std::sync::atomic::{AtomicU64, Ordering};
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let n = COUNTER.fetch_add(1, Ordering::Relaxed);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_nanos())
        .unwrap_or(0);
    format!("t{nanos:x}-{n:x}")
}

/// One editable text layer placed on a photograph. Geometry follows the same
/// normalized anchor model as image overlays: `(x, y)` is the photo position
/// of `anchor`, and the bounding box is derived at render time from the font
/// size, content and photo dimensions (it is not stored).
#[derive(Clone, Debug, PartialEq)]
pub struct TextLayerSpec {
    pub id: String,
    /// Multiline content; `\n` separates lines.
    pub text: String,
    /// Editable source when text contains per-photo metadata fields.
    pub template: Option<String>,
    pub font_family: String,
    /// Font height as a fraction of the photo height, so text stays sharp at
    /// any export resolution.
    pub size: f32,
    pub bold: bool,
    pub italic: bool,
    /// 0xRRGGBBAA
    pub color: u32,
    pub align: TextAlign,
    pub anchor: OverlayAnchor,
    pub x: f32,
    pub y: f32,
    /// 0.0 ..= 1.0
    pub opacity: f32,
    pub visible: bool,
}

/// One vector annotation in normalized image coordinates. Stroke width is a
/// fraction of the image's shorter edge, so it scales consistently at export.
#[derive(Clone, Debug, PartialEq)]
pub struct DrawAnnotation {
    pub kind: DrawKind,
    pub points: Vec<(f32, f32)>,
    /// Packed 0xRRGGBBAA.
    pub color: u32,
    pub width: f32,
    pub opacity: f32,
    pub arrow_start: bool,
    pub arrow_end: bool,
    /// Closed shapes (rectangle, ellipse, triangle, hexagon) are filled with
    /// the colour instead of outlined. Ignored by open strokes.
    pub filled: bool,
    /// Corner rounding for straight-sided shapes, as a fraction of the
    /// shape's shorter side (0 = sharp, 0.5 = fully rounded).
    pub corner: f32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DrawKind {
    Pen,
    Line,
    Arrow,
    Rectangle,
    Ellipse,
    Highlighter,
    Triangle,
    Hexagon,
}

impl DrawKind {
    /// Straight-sided shapes can have rounded corners.
    pub fn has_corners(self) -> bool {
        matches!(
            self,
            DrawKind::Rectangle | DrawKind::Triangle | DrawKind::Hexagon
        )
    }

    /// Closed shapes can be drawn filled.
    pub fn is_closed_shape(self) -> bool {
        matches!(
            self,
            DrawKind::Rectangle | DrawKind::Ellipse | DrawKind::Triangle | DrawKind::Hexagon
        )
    }

    /// Vertices of a straight-sided shape inscribed in the box spanned by two
    /// drag corners. Upright regardless of the drag direction. `None` for
    /// kinds that are not polygons.
    pub fn polygon(self, a: (f64, f64), b: (f64, f64)) -> Option<Vec<(f64, f64)>> {
        let (left, right) = (a.0.min(b.0), a.0.max(b.0));
        let (top, bottom) = (a.1.min(b.1), a.1.max(b.1));
        let cx = (left + right) / 2.;
        let quarter = (bottom - top) / 4.;
        match self {
            DrawKind::Rectangle => Some(vec![
                (left, top),
                (right, top),
                (right, bottom),
                (left, bottom),
            ]),
            DrawKind::Triangle => Some(vec![(cx, top), (right, bottom), (left, bottom)]),
            DrawKind::Hexagon => Some(vec![
                (cx, top),
                (right, top + quarter),
                (right, bottom - quarter),
                (cx, bottom),
                (left, bottom - quarter),
                (left, top + quarter),
            ]),
            _ => None,
        }
    }
}

/// Move annotations into the cropped image's normalized coordinate space.
/// Points beyond the crop are deliberately retained so the renderer clips
/// the original stroke at the new image boundary.
pub fn remap_drawings_for_crop(
    drawings: &mut [DrawAnnotation],
    crop: CropRect,
    old_size: (u32, u32),
) {
    let crop = crop.normalized();
    let sx = (crop.right - crop.left).max(0.01);
    let sy = (crop.bottom - crop.top).max(0.01);
    let old_short = old_size.0.min(old_size.1).max(1) as f32;
    let new_short = ((old_size.0 as f32 * sx).min(old_size.1 as f32 * sy)).max(1.0);
    for item in drawings {
        for (x, y) in &mut item.points {
            *x = (*x - crop.left) / sx;
            *y = (*y - crop.top) / sy;
        }
        item.width = (item.width * old_short / new_short).clamp(0.0001, 0.1);
    }
}

pub fn remap_drawings_for_uncrop(
    drawings: &mut [DrawAnnotation],
    crop: CropRect,
    current_size: (u32, u32),
) {
    let crop = crop.normalized();
    let sx = (crop.right - crop.left).max(0.01);
    let sy = (crop.bottom - crop.top).max(0.01);
    let cropped_short = current_size.0.min(current_size.1).max(1) as f32;
    let full_short = ((current_size.0 as f32 / sx).min(current_size.1 as f32 / sy)).max(1.0);
    for item in drawings {
        for (x, y) in &mut item.points {
            *x = crop.left + *x * sx;
            *y = crop.top + *y * sy;
        }
        item.width = (item.width * cropped_short / full_short).clamp(0.0001, 0.1);
    }
}

pub fn remap_drawings_for_rotation(drawings: &mut [DrawAnnotation], clockwise_degrees: i32) {
    let turns = clockwise_degrees.rem_euclid(360);
    if !matches!(turns, 90 | 180 | 270) {
        return;
    }
    for item in drawings {
        for (x, y) in &mut item.points {
            (*x, *y) = match turns {
                90 => (1.0 - *y, *x),
                180 => (1.0 - *x, 1.0 - *y),
                270 => (*y, 1.0 - *x),
                _ => (*x, *y),
            };
        }
    }
}

#[derive(serde::Serialize, serde::Deserialize)]
struct DrawWire {
    k: String,
    p: Vec<[f32; 2]>,
    c: u32,
    w: f32,
    o: f32,
    #[serde(default)]
    a: bool,
    #[serde(default)]
    e: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    f: bool,
    #[serde(default, skip_serializing_if = "is_zero")]
    r: f32,
}

fn is_zero(value: &f32) -> bool {
    *value == 0.0
}

fn decode_draw(value: &str) -> Vec<DrawAnnotation> {
    serde_json::from_str::<Vec<DrawWire>>(value)
        .unwrap_or_default()
        .into_iter()
        .filter_map(|wire| {
            let kind = match wire.k.as_str() {
                "pen" => DrawKind::Pen,
                "line" => DrawKind::Line,
                "arrow" => DrawKind::Arrow,
                "rect" => DrawKind::Rectangle,
                "ellipse" => DrawKind::Ellipse,
                "highlight" => DrawKind::Highlighter,
                "triangle" => DrawKind::Triangle,
                "hexagon" => DrawKind::Hexagon,
                _ => return None,
            };
            if wire.p.len() < 2
                || wire
                    .p
                    .iter()
                    .any(|p| !p[0].is_finite() || !p[1].is_finite())
            {
                return None;
            }
            Some(DrawAnnotation {
                kind,
                points: wire
                    .p
                    .into_iter()
                    .map(|p| (p[0].clamp(-1.0, 2.0), p[1].clamp(-1.0, 2.0)))
                    .collect(),
                color: wire.c,
                width: if wire.w.is_finite() {
                    wire.w.clamp(0.0001, 0.1)
                } else {
                    0.005
                },
                opacity: if wire.o.is_finite() {
                    wire.o.clamp(0.0, 1.0)
                } else {
                    1.0
                },
                arrow_start: wire.a,
                arrow_end: wire.e,
                filled: wire.f,
                corner: if wire.r.is_finite() {
                    wire.r.clamp(0.0, 0.5)
                } else {
                    0.0
                },
            })
        })
        .collect()
}

fn encode_draw(items: &[DrawAnnotation]) -> String {
    let wires = items
        .iter()
        .map(|item| DrawWire {
            k: match item.kind {
                DrawKind::Pen => "pen",
                DrawKind::Line => "line",
                DrawKind::Arrow => "arrow",
                DrawKind::Rectangle => "rect",
                DrawKind::Ellipse => "ellipse",
                DrawKind::Highlighter => "highlight",
                DrawKind::Triangle => "triangle",
                DrawKind::Hexagon => "hexagon",
            }
            .into(),
            p: item.points.iter().map(|(x, y)| [*x, *y]).collect(),
            c: item.color,
            w: item.width,
            o: item.opacity,
            a: item.arrow_start,
            e: item.arrow_end,
            f: item.filled,
            r: item.corner,
        })
        .collect::<Vec<_>>();
    serde_json::to_string(&wires).unwrap_or_else(|_| "[]".into())
}

impl TextLayerSpec {
    pub const MIN_SIZE: f32 = 0.004;
    pub const MAX_SIZE: f32 = 0.5;
    pub const DEFAULT_SIZE: f32 = 0.045;
    #[cfg(test)]
    pub const POSITION_MARGIN: f32 = OverlaySpec::POSITION_MARGIN;

    /// A centred layer with placeholder content, matching the defaults the
    /// Text panel shows on first use.
    pub fn new_default() -> Self {
        Self {
            id: next_text_layer_id(),
            text: "Your text".to_string(),
            template: None,
            font_family: "Sans".to_string(),
            size: Self::DEFAULT_SIZE,
            bold: false,
            italic: false,
            color: 0xFFFF_FFFF,
            align: TextAlign::Left,
            anchor: OverlayAnchor::Center,
            x: 0.5,
            y: 0.5,
            opacity: 1.0,
            visible: true,
        }
    }

    /// Normalized bounding box for a measured box already expressed as photo
    /// fractions, anchored like `OverlaySpec::rect`.
    pub fn rect_with_size(&self, width: f32, height: f32) -> NormRect {
        let (ax, ay) = self.anchor.factors();
        let (left, top) = (self.x - width * ax, self.y - height * ay);
        NormRect {
            left,
            top,
            width,
            height,
        }
    }

    /// Store the layer's anchor point so its bounding box lands exactly on
    /// `rect` (size is re-measured at render time, never stored here).
    pub fn set_position_from_rect(&mut self, rect: NormRect) {
        let (ax, ay) = self.anchor.factors();
        let (x, y) = (rect.left + rect.width * ax, rect.top + rect.height * ay);
        self.x = x;
        self.y = y;
    }

    /// Move the layer to a named photo position with the standard 3% margin,
    /// keeping content, formatting, size and opacity untouched.
    #[cfg(test)]
    pub fn position_at(&mut self, anchor: OverlayAnchor) {
        let margin = Self::POSITION_MARGIN;
        self.anchor = anchor;
        let (col, row) = anchor.grid_position();
        let values = [margin, 0.5, 1.0 - margin];
        let (x, y) = (values[usize::from(col)], values[usize::from(row)]);
        self.x = x;
        self.y = y;
    }

    pub fn color_rgba(&self) -> (f32, f32, f32, f32) {
        (
            ((self.color >> 24) & 0xFF) as f32 / 255.0,
            ((self.color >> 16) & 0xFF) as f32 / 255.0,
            ((self.color >> 8) & 0xFF) as f32 / 255.0,
            (self.color & 0xFF) as f32 / 255.0,
        )
    }

    pub fn set_color_rgba(&mut self, red: f32, green: f32, blue: f32, alpha: f32) {
        let channel = |value: f32| ((value.clamp(0.0, 1.0) * 255.0).round() as u32) & 0xFF;
        self.color =
            (channel(red) << 24) | (channel(green) << 16) | (channel(blue) << 8) | channel(alpha);
    }
}

/// Compact JSON wire form for one overlay inside the edit-recipe string.
/// Field names stay short and are strictly typed (no free-form user text) so
/// the recipe's `key=value|key=value` framing is never ambiguous.
#[derive(serde::Serialize, serde::Deserialize)]
struct OverlayWire {
    /// asset content hash
    a: String,
    /// source file URI
    #[serde(default, skip_serializing_if = "Option::is_none")]
    s: Option<String>,
    /// anchor code
    n: String,
    x: f32,
    y: f32,
    /// width as fraction of photo width
    w: f32,
    /// opacity 0..1
    o: f32,
    /// rotation degrees
    r: f32,
    /// visible
    v: bool,
}

fn decode_overlays(value: &str) -> Vec<OverlaySpec> {
    let Ok(wires) = serde_json::from_str::<Vec<OverlayWire>>(value) else {
        return Vec::new();
    };
    wires
        .into_iter()
        .filter_map(|wire| {
            if wire.a.trim().is_empty() {
                return None;
            }
            let anchor = OverlayAnchor::from_code(&wire.n)?;
            Some(OverlaySpec {
                asset: wire.a,
                source: wire.s.filter(|source| !source.trim().is_empty()),
                anchor,
                x: wire.x,
                y: wire.y,
                width: wire.w.clamp(OverlaySpec::MIN_WIDTH, OverlaySpec::MAX_WIDTH),
                opacity: wire.o.clamp(0.0, 1.0),
                rotation: wire.r,
                visible: wire.v,
            })
        })
        .collect()
}

fn encode_overlays(overlays: &[OverlaySpec]) -> String {
    let wires = overlays
        .iter()
        .map(|overlay| OverlayWire {
            a: overlay.asset.clone(),
            s: overlay.source.clone(),
            n: overlay.anchor.code().to_string(),
            x: overlay.x,
            y: overlay.y,
            w: overlay.width,
            o: overlay.opacity,
            r: overlay.rotation,
            v: overlay.visible,
        })
        .collect::<Vec<_>>();
    serde_json::to_string(&wires).unwrap_or_else(|_| "[]".to_string())
}

/// Compact JSON wire form for one text layer inside the edit-recipe string.
/// Field names stay short and strictly typed so the recipe's
/// `key=value|key=value` framing is never ambiguous.
#[derive(serde::Serialize, serde::Deserialize)]
struct TextLayerWire {
    /// layer identifier
    i: String,
    /// Resolved text remains readable by older versions.
    t: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    template: Option<String>,
    /// font family
    f: String,
    /// size as fraction of photo height
    s: f32,
    b: bool,
    /// italic
    k: bool,
    /// colour 0xRRGGBBAA
    c: u32,
    /// alignment code
    a: String,
    /// anchor code
    n: String,
    x: f32,
    y: f32,
    /// opacity
    o: f32,
    v: bool,
}

fn decode_text_layers(value: &str) -> Vec<TextLayerSpec> {
    let Ok(wires) = serde_json::from_str::<Vec<TextLayerWire>>(value) else {
        return Vec::new();
    };
    wires
        .into_iter()
        .filter_map(|wire| {
            let anchor = OverlayAnchor::from_code(&wire.n)?;
            Some(TextLayerSpec {
                id: if wire.i.trim().is_empty() {
                    next_text_layer_id()
                } else {
                    wire.i
                },
                text: wire.t,
                template: wire.template,
                font_family: if wire.f.trim().is_empty() {
                    "Sans".to_string()
                } else {
                    wire.f
                },
                size: wire
                    .s
                    .clamp(TextLayerSpec::MIN_SIZE, TextLayerSpec::MAX_SIZE),
                bold: wire.b,
                italic: wire.k,
                color: wire.c,
                align: TextAlign::from_code(&wire.a).unwrap_or(TextAlign::Left),
                anchor,
                x: wire.x,
                y: wire.y,
                opacity: wire.o.clamp(0.0, 1.0),
                visible: wire.v,
            })
        })
        .collect()
}

fn encode_text_layers(layers: &[TextLayerSpec]) -> String {
    let wires = layers
        .iter()
        .map(|layer| TextLayerWire {
            i: layer.id.clone(),
            t: layer.text.clone(),
            template: layer.template.clone(),
            f: layer.font_family.clone(),
            s: layer.size,
            b: layer.bold,
            k: layer.italic,
            c: layer.color,
            a: layer.align.code().to_string(),
            n: layer.anchor.code().to_string(),
            x: layer.x,
            y: layer.y,
            o: layer.opacity,
            v: layer.visible,
        })
        .collect::<Vec<_>>();
    let json = serde_json::to_string(&wires).unwrap_or_else(|_| "[]".to_string());
    // A raw `|` inside user text would split the recipe's key=value framing;
    // JSON allows it escaped, and serde decodes the escape transparently.
    json.replace('|', "\\u007c")
}

/// Paste All Edits: the clipboard's whole recipe, except that a photo keeps
/// its own RAW process (only "Use current RAW processing" changes it), and a
/// non-RAW photo never carries one.
pub fn paste_all(destination: &str, clipboard: &str, destination_is_raw: bool) -> String {
    let mut pasted = EditRecipe::decode(clipboard);
    if destination_is_raw {
        pasted.take(&[Part::RawProcess], &EditRecipe::decode(destination));
    } else {
        pasted.clear(&[Part::RawProcess]);
    }
    pasted.for_photo(destination_is_raw).encode()
}

/// Replace only the image overlays and text layers of `destination` with the
/// clipboard's, leaving exposure, contrast, saturation, crop and rotation of
/// the destination untouched.
///
/// Paste Text & Overlays Only **replaces** the destination's layers (it never
/// appends), so pasting the same clipboard twice is idempotent and can never
/// silently accumulate duplicates.
pub fn paste_layers_only(destination: &str, clipboard: &str) -> String {
    let mut merged = EditRecipe::decode(destination);
    merged.take(&[Part::Layers], &EditRecipe::decode(clipboard));
    merged.encode()
}

#[derive(Clone, Debug, PartialEq)]
pub struct EditRecipe {
    pub crop: CropRect,
    pub straighten: f32,
    pub perspective: super::perspective::Perspective,
    pub exposure: f32,
    pub contrast: f32,
    pub curves: super::tone_curve::ToneCurves,
    pub mixer: super::colour_mixer::ColourMixer,
    /// Tints of the shadows, midtones and highlights, after every other tone
    /// setting, so it also tones a black and white photo.
    pub grading: super::colour_grading::ColourGrading,
    pub fill_light: f32,
    pub highlights: f32,
    pub shadows: f32,
    pub whites: f32,
    pub blacks: f32,
    pub temperature: f32,
    pub tint: f32,
    pub saturation: f32,
    pub vibrance: f32,
    pub auto_contrast: bool,
    pub auto_color: bool,
    pub auto_brightness: bool,
    pub auto_enhance: bool,
    /// Preserve the rendering of saved Auto Enhance edits until re-enabled.
    pub legacy_auto_enhance: bool,
    pub black_white: bool,
    pub sepia: bool,
    pub filter: super::filters::FilterPreset,
    /// Selected creative filter strength: 0 = original, 1 = full preset.
    /// Old recipes without this key retain their original full-strength look.
    pub filter_amount: f32,
    pub sharpen: f32,
    pub clarity: f32,
    pub smooth: f32,
    pub colour_noise: f32,
    /// Noise reduction on the sensor data: a RAW-stage setting of Scene2.
    pub raw_noise: f32,
    pub texture: f32,
    pub dehaze: f32,
    pub grain: f32,
    pub vignette: f32,
    /// Non-destructive image overlays, painted after crop, rotation and tone.
    /// Paint order follows vector order (later entries stack on top).
    pub overlays: Vec<OverlaySpec>,
    /// Non-destructive editable text layers, painted above the image
    /// overlays. Vector order is the stacking order among text layers.
    pub text_layers: Vec<TextLayerSpec>,
    /// Non-destructive vector annotations in image-space coordinates.
    pub drawings: Vec<DrawAnnotation>,
    /// How a RAW photo's sensor data is developed (candidate 45). Under
    /// Scene2, `exposure`, `temperature`, `tint` and negative `highlights`
    /// are RAW-stage settings, never also applied to the developed pixels
    /// (see [`EditRecipe::display_stage`]). Meaningless for other formats.
    pub raw_process: crate::develop::RawProcess,
    /// Area tone chosen by RAW Auto; `None` for every other edit. A RAW-stage
    /// setting of Scene2, stored only when present.
    pub area_tone: Option<crate::develop::AreaTone>,
}

impl Default for EditRecipe {
    fn default() -> Self {
        Self {
            crop: CropRect::default(),
            straighten: 0.0,
            perspective: Default::default(),
            exposure: 0.0,
            contrast: 0.0,
            curves: super::tone_curve::ToneCurves::default(),
            mixer: super::colour_mixer::ColourMixer::default(),
            grading: super::colour_grading::ColourGrading::default(),
            fill_light: 0.0,
            highlights: 0.0,
            shadows: 0.0,
            whites: 0.0,
            blacks: 0.0,
            temperature: 0.0,
            tint: 0.0,
            saturation: 0.0,
            vibrance: 0.0,
            auto_contrast: false,
            auto_color: false,
            auto_brightness: false,
            auto_enhance: false,
            legacy_auto_enhance: false,
            black_white: false,
            sepia: false,
            filter: super::filters::FilterPreset::None,
            filter_amount: 1.0,
            sharpen: 0.0,
            clarity: 0.0,
            smooth: 0.0,
            colour_noise: 0.0,
            raw_noise: 0.0,
            texture: 0.0,
            dehaze: 0.0,
            grain: 0.0,
            vignette: 0.0,
            overlays: Vec::new(),
            text_layers: Vec::new(),
            drawings: Vec::new(),
            raw_process: crate::develop::RawProcess::FOR_NEW_EDITS,
            area_tone: None,
        }
    }
}

/// The sliders every stored recipe names, in the order it has always named
/// them, before and after the automatic corrections and looks. Photos and
/// thumbnails are recognised by that text, so these two lists never change:
/// a newer slider is written behind them, and only while it is on.
const TEXT_BEFORE_LOOKS: [&str; 11] = [
    "exposure",
    "contrast",
    "fill",
    "highlights",
    "shadows",
    "whites",
    "blacks",
    "temp",
    "tint",
    "sat",
    "vibrance",
];
const TEXT_AFTER_LOOKS: [&str; 5] = ["sharpen", "clarity", "smooth", "grain", "vignette"];

impl EditRecipe {
    pub fn decode(value: &str) -> Self {
        if value.trim().is_empty() {
            return Self::default();
        }
        let mut recipe = Self::default();
        // A stored edit without a process key predates candidate 45: it
        // keeps the process it was made with.
        recipe.raw_process = crate::develop::RawProcess::Legacy1;
        let mut backlight_recovery = false;
        for part in value.split('|') {
            let Some((key, value)) = part.split_once('=') else {
                continue;
            };
            let number = || value.parse::<f32>().ok();
            let flag = || matches!(value, "1" | "true" | "yes" | "on");
            match key {
                "crop" => {
                    let values = value
                        .split(',')
                        .filter_map(|item| item.parse::<f32>().ok())
                        .collect::<Vec<_>>();
                    if values.len() == 4 {
                        recipe.crop = CropRect {
                            left: values[0],
                            top: values[1],
                            right: values[2],
                            bottom: values[3],
                        }
                        .normalized();
                    }
                }
                "straighten" => recipe.straighten = number().unwrap_or(0.0).clamp(-10.0, 10.0),
                "persp" => {
                    recipe.perspective = super::perspective::Perspective::decode(value);
                }
                "autocontrast" => recipe.auto_contrast = flag(),
                "autocolor" => recipe.auto_color = flag(),
                "autobrightness" => recipe.auto_brightness = flag(),
                "autoenhance" => recipe.auto_enhance = flag(),
                "enhanceproc" => backlight_recovery = value == "2",
                "bw" => recipe.black_white = flag(),
                "sepia" => recipe.sepia = flag(),
                "filter" => recipe.filter = super::filters::FilterPreset::decode(value),
                "filteramount" => recipe.filter_amount = number().unwrap_or(1.0).clamp(0.0, 1.0),
                "ov" => recipe.overlays = decode_overlays(value),
                "tl" => recipe.text_layers = decode_text_layers(value),
                "dr" => recipe.drawings = decode_draw(value),
                "mixer" => recipe.mixer.decode_colours(value),
                "neutrals" => recipe.mixer.decode_neutrals(value),
                "grade" => recipe.grading = super::colour_grading::ColourGrading::decode(value),
                "area" => recipe.area_tone = crate::develop::AreaTone::decode(value),
                "rawproc" => {
                    if let Some(process) = crate::develop::RawProcess::from_key(value) {
                        recipe.raw_process = process;
                    }
                }
                _ => {
                    let channel = CurveChannel::EACH.into_iter().find(|c| c.key() == key);
                    if let Some(adjustment) = adjustments::by_key(key) {
                        let (min, max) = (adjustment.min as f32, adjustment.max as f32);
                        (adjustment.set)(&mut recipe, number().unwrap_or(0.0).clamp(min, max));
                    } else if let Some(channel) = channel {
                        *recipe.curves.get_mut(channel) =
                            super::tone_curve::ToneCurve::decode(value).unwrap_or_default();
                    }
                }
            }
        }
        recipe.legacy_auto_enhance = recipe.auto_enhance && !backlight_recovery;
        recipe
    }

    /// [`Self::decode`] for a photo: a non-RAW photo has no RAW process of
    /// its own, so it always takes the one for new edits; otherwise a stored
    /// JPEG recipe (no `rawproc`) would read as a pinned Legacy1 edit and
    /// never be unedited again.
    pub fn decode_for_photo(value: &str, is_raw: bool) -> Self {
        let mut recipe = Self::decode(value);
        if !is_raw {
            recipe.raw_process = crate::develop::RawProcess::FOR_NEW_EDITS;
        }
        recipe
    }

    pub fn encode(&self) -> String {
        if self.is_default() {
            return String::new();
        }
        let mut encoded = format!(
            "v=1|crop={:.5},{:.5},{:.5},{:.5}|straighten={:.4}",
            self.crop.left, self.crop.top, self.crop.right, self.crop.bottom, self.straighten,
        );
        let push = |encoded: &mut String, adjustment: &adjustments::Adjustment| {
            let value = (adjustment.get)(self);
            encoded.push_str(&format!("|{}={value:.4}", adjustment.key));
        };
        for adjustment in TEXT_BEFORE_LOOKS
            .iter()
            .filter_map(|key| adjustments::by_key(key))
        {
            push(&mut encoded, adjustment);
        }
        encoded.push_str(&format!(
            "|autocontrast={}|autocolor={}|autobrightness={}|autoenhance={}|bw={}|sepia={}|filter={}|filteramount={:.4}",
            self.auto_contrast as u8,
            self.auto_color as u8,
            self.auto_brightness as u8,
            self.auto_enhance as u8,
            self.black_white as u8,
            self.sepia as u8,
            self.filter.key(),
            self.filter_amount,
        ));
        for adjustment in TEXT_AFTER_LOOKS
            .iter()
            .filter_map(|key| adjustments::by_key(key))
        {
            push(&mut encoded, adjustment);
        }
        for adjustment in &adjustments::ALL {
            let always = TEXT_BEFORE_LOOKS
                .iter()
                .chain(&TEXT_AFTER_LOOKS)
                .any(|key| *key == adjustment.key);
            if !always && (adjustment.get)(self) != 0.0 {
                push(&mut encoded, adjustment);
            }
        }
        if let Some(value) = self.perspective.encode() {
            encoded.push_str("|persp=");
            encoded.push_str(&value);
        }
        for channel in CurveChannel::EACH {
            let curve = self.curves.get(channel);
            if !curve.is_identity() {
                encoded.push_str(&format!("|{}={}", channel.key(), curve.encode()));
            }
        }
        for (key, value) in ["mixer", "neutrals"].into_iter().zip(self.mixer.encode()) {
            if let Some(value) = value {
                encoded.push_str(&format!("|{key}={value}"));
            }
        }
        if let Some(value) = self.grading.encode() {
            encoded.push_str("|grade=");
            encoded.push_str(&value);
        }
        if !self.overlays.is_empty() {
            encoded.push_str("|ov=");
            encoded.push_str(&encode_overlays(&self.overlays));
        }
        if !self.text_layers.is_empty() {
            encoded.push_str("|tl=");
            encoded.push_str(&encode_text_layers(&self.text_layers));
        }
        if !self.drawings.is_empty() {
            encoded.push_str("|dr=");
            encoded.push_str(&encode_draw(&self.drawings));
        }
        if self.auto_enhance && !self.legacy_auto_enhance {
            encoded.push_str("|enhanceproc=2");
        }
        if let Some(key) = self.raw_process.key() {
            encoded.push_str("|rawproc=");
            encoded.push_str(key);
        }
        if let Some(area) = &self.area_tone {
            encoded.push_str("|area=");
            encoded.push_str(&area.encode());
        }
        encoded
    }

    /// The recipe the display stages (`apply_recipe`) get when the pixels
    /// were developed by `self.raw_process`: under Scene2, the RAW-stage
    /// settings already acted on the sensor data, so they are removed here
    /// and can never apply twice. Positive highlights stay display-referred.
    pub fn display_stage(&self) -> Self {
        let mut recipe = self.clone();
        if recipe.raw_process == crate::develop::RawProcess::Scene2 {
            adjustments::clear_stage(&mut recipe, adjustments::Stage::Raw);
            recipe.highlights = recipe.highlights.max(0.0);
            recipe.area_tone = None;
        }
        recipe
    }

    /// The RAW-stage settings a Scene2 develop takes from this recipe
    /// (`None` under Legacy1): the same values [`Self::display_stage`]
    /// removes.
    pub fn scene2_settings(&self, is_raw: bool) -> Option<crate::develop::Scene2Settings> {
        // A JPEG's recipe carries the process for new edits too (45.7), but
        // only a RAW photo has a RAW stage (45.8).
        (is_raw && self.raw_process == crate::develop::RawProcess::Scene2).then(|| {
            crate::develop::Scene2Settings {
                exposure: self.exposure,
                temperature: self.temperature,
                tint: self.tint,
                recovery: (-self.highlights).max(0.0),
                area: self.area_tone,
                // In hundredths: each value is a developed frame of its own.
                noise: (self.raw_noise * 100.0).round() / 100.0,
            }
        })
    }

    /// Whether the editor offers "Use current RAW processing": a RAW photo
    /// edited with an older process (owner decision Q1; an unedited photo
    /// already gets [`RawProcess::FOR_NEW_EDITS`]).
    ///
    /// [`RawProcess::FOR_NEW_EDITS`]: crate::develop::RawProcess::FOR_NEW_EDITS
    pub fn offers_current_raw_processing(&self, is_raw: bool) -> bool {
        is_raw && self.raw_process != crate::develop::RawProcess::CURRENT && !self.is_default()
    }

    /// One intensity slider controls creative looks and enabled Quick Fixes.
    /// Manual exposure/colour sliders are intentionally independent.
    pub fn has_adjustable_effect(&self) -> bool {
        self.filter != super::filters::FilterPreset::None
            || self.black_white
            || self.sepia
            || self.auto_color
            || self.auto_contrast
            || self.auto_brightness
            || self.auto_enhance
    }

    pub fn is_default(&self) -> bool {
        self.crop.is_full()
            && self.straighten.abs() < 0.0001
            && self.perspective.is_neutral()
            && super::tone::is_neutral(self)
            && self.overlays.is_empty()
            && self.text_layers.is_empty()
            && self.drawings.is_empty()
            && self.raw_process == crate::develop::RawProcess::FOR_NEW_EDITS
    }
}

#[derive(Default)]
pub struct EditSession {
    pub recipe: EditRecipe,
    undo: Vec<EditRecipe>,
    redo: Vec<EditRecipe>,
    active_action: Option<EditRecipe>,
    /// Whether the photo is a RAW: only a RAW has a RAW stage.
    is_raw: bool,
}

impl EditSession {
    pub fn new(recipe: EditRecipe) -> Self {
        Self {
            recipe,
            undo: Vec::new(),
            redo: Vec::new(),
            active_action: None,
            is_raw: false,
        }
    }

    /// The session for a photo's stored recipe ([`EditRecipe::decode_for_photo`]).
    pub fn for_photo(stored: &str, is_raw: bool) -> Self {
        Self {
            is_raw,
            ..Self::new(EditRecipe::decode_for_photo(stored, is_raw))
        }
    }

    /// The current recipe's RAW stage, `None` unless the photo is a Scene2
    /// RAW.
    pub fn raw_stage(&self) -> Option<crate::develop::Scene2Settings> {
        self.recipe.scene2_settings(self.is_raw)
    }

    /// Re-express every state the session can return to (current, Undo,
    /// Redo, an open drag) in a new frame, without adding a step. Used when
    /// the library rotation changes under the editor: the rotation is saved at
    /// once and is not undoable, so Undo must not bring back the old frame.
    pub fn reframe(&mut self, mut update: impl FnMut(&mut EditRecipe)) {
        update(&mut self.recipe);
        self.undo.iter_mut().for_each(&mut update);
        self.redo.iter_mut().for_each(&mut update);
        if let Some(active) = self.active_action.as_mut() {
            update(active);
        }
    }

    pub fn replace(&mut self, next: EditRecipe) {
        self.end_action();
        if self.recipe == next {
            return;
        }
        self.undo.push(self.recipe.clone());
        if self.undo.len() > 100 {
            self.undo.remove(0);
        }
        self.recipe = next;
        self.redo.clear();
    }

    pub fn mutate(&mut self, update: impl FnOnce(&mut EditRecipe)) {
        let mut next = self.recipe.clone();
        update(&mut next);
        self.replace(next);
    }

    /// "Use current RAW processing": the only way an old edit changes
    /// process (owner decision Q1). One Undo step; slider values stay and
    /// take the new process's meaning.
    pub fn use_current_raw_processing(&mut self) {
        self.mutate(|recipe| recipe.raw_process = crate::develop::RawProcess::CURRENT);
    }

    /// Begin one continuous UI action, such as dragging a slider. Intermediate
    /// values update the preview immediately, but only the recipe that existed
    /// before the drag is added to Undo when the action finishes. Any pending
    /// continuous action is closed first so every action stays its own step.
    pub fn begin_action(&mut self) {
        self.end_action();
        self.active_action = Some(self.recipe.clone());
    }

    /// Apply one intermediate value of a continuous action. With no action
    /// open (it was closed by Undo, Redo or another edit) this opens one, so
    /// the change still reaches Undo.
    pub fn mutate_active(&mut self, update: impl FnOnce(&mut EditRecipe)) {
        if self.active_action.is_none() {
            self.active_action = Some(self.recipe.clone());
        }
        update(&mut self.recipe);
        self.redo.clear();
    }

    /// True while a continuous UI action (a slider drag) is in progress.
    pub fn action_active(&self) -> bool {
        self.active_action.is_some()
    }

    /// Close the open continuous action. True when it added an Undo step
    /// (the recipe changed since the action began).
    pub fn end_action(&mut self) -> bool {
        let Some(previous) = self.active_action.take() else {
            return false;
        };
        if previous == self.recipe {
            return false;
        }
        self.undo.push(previous);
        if self.undo.len() > 100 {
            self.undo.remove(0);
        }
        self.redo.clear();
        true
    }

    /// Drop the open continuous action and what it changed. True when one was
    /// open.
    pub fn cancel_action(&mut self) -> bool {
        let previous = self.active_action.take();
        let open = previous.is_some();
        if let Some(previous) = previous {
            self.recipe = previous;
        }
        open
    }

    pub fn undo(&mut self) -> bool {
        self.end_action();
        let Some(previous) = self.undo.pop() else {
            return false;
        };
        self.redo.push(self.recipe.clone());
        self.recipe = previous;
        true
    }

    pub fn redo(&mut self) -> bool {
        self.end_action();
        let Some(next) = self.redo.pop() else {
            return false;
        };
        self.undo.push(self.recipe.clone());
        self.recipe = next;
        true
    }

    pub fn reset(&mut self) {
        self.replace(EditRecipe::default());
    }

    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
            || self
                .active_action
                .as_ref()
                .is_some_and(|previous| previous != &self.recipe)
    }

    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::super::filters::FilterPreset;
    use super::*;

    #[test]
    fn recipe_round_trip() {
        let mut recipe = EditRecipe::default();
        recipe.crop = CropRect {
            left: 0.1,
            top: 0.2,
            right: 0.8,
            bottom: 0.9,
        };
        recipe.exposure = 0.7;
        recipe.contrast = 0.45;
        for (i, channel) in CurveChannel::EACH.into_iter().enumerate() {
            let curve = recipe.curves.get_mut(channel);
            curve.insert(0.4);
            curve.move_to(1, 0.4, 0.5 + i as f32 / 10.0);
        }
        recipe
            .mixer
            .get_mut(super::super::colour_mixer::MixerColour::Green)
            .hue = -0.3;
        recipe
            .mixer
            .get_mut(super::super::colour_mixer::MixerColour::Black)
            .saturation = 0.6;
        recipe
            .grading
            .choose(super::super::colour_grading::Harmony::Triad);
        recipe.whites = 0.35;
        recipe.blacks = -0.4;
        recipe.tint = -0.3;
        recipe.vibrance = 0.65;
        recipe.auto_color = true;
        recipe.auto_brightness = true;
        recipe.sepia = true;
        recipe.filter = FilterPreset::Valencia;
        recipe.filter_amount = 0.42;
        recipe.sharpen = 0.4;
        recipe.clarity = 0.55;
        recipe.smooth = 0.6;
        recipe.vignette = -0.25;
        recipe.grain = 0.25;
        let decoded = EditRecipe::decode(&recipe.encode());
        assert!((decoded.crop.left - 0.1).abs() < 0.001);
        assert!((decoded.exposure - 0.7).abs() < 0.001);
        assert!((decoded.contrast - 0.45).abs() < 0.001);
        assert_eq!(decoded.curves, recipe.curves);
        assert_eq!(decoded.mixer, recipe.mixer);
        assert_eq!(decoded.grading, recipe.grading);
        assert!((decoded.whites - 0.35).abs() < 0.001);
        assert!((decoded.blacks + 0.4).abs() < 0.001);
        assert!((decoded.tint + 0.3).abs() < 0.001);
        assert!((decoded.vibrance - 0.65).abs() < 0.001);
        assert!(decoded.auto_color);
        assert!(decoded.auto_brightness);
        assert!(decoded.sepia);
        assert_eq!(decoded.filter, FilterPreset::Valencia);
        assert!((decoded.filter_amount - 0.42).abs() < 0.001);
        assert!((decoded.sharpen - 0.4).abs() < 0.001);
        assert!((decoded.clarity - 0.55).abs() < 0.001);
        assert!((decoded.smooth - 0.6).abs() < 0.001);
        assert!((decoded.vignette + 0.25).abs() < 0.001);
        assert!((decoded.grain - 0.25).abs() < 0.001);
    }

    #[test]
    fn shared_amount_is_available_for_quick_fixes_and_creative_looks() {
        let mut recipe = EditRecipe::default();
        assert!(!recipe.has_adjustable_effect());
        recipe.auto_color = true;
        assert!(recipe.has_adjustable_effect());
        recipe.auto_color = false;
        recipe.auto_contrast = true;
        assert!(recipe.has_adjustable_effect());
        recipe.auto_contrast = false;
        recipe.auto_brightness = true;
        assert!(recipe.has_adjustable_effect());
        recipe.auto_brightness = false;
        recipe.auto_enhance = true;
        assert!(recipe.has_adjustable_effect());
        recipe.auto_enhance = false;
        recipe.black_white = true;
        assert!(recipe.has_adjustable_effect());
        recipe.black_white = false;
        recipe.sepia = true;
        assert!(recipe.has_adjustable_effect());
        recipe.sepia = false;
        recipe.filter = super::super::filters::FilterPreset::Clarendon;
        assert!(recipe.has_adjustable_effect());
        recipe.filter = super::super::filters::FilterPreset::None;
        assert!(!recipe.has_adjustable_effect());
        recipe.exposure = 0.25;
        assert!(
            !recipe.has_adjustable_effect(),
            "manual adjustments must not enable the shared effect slider"
        );
    }

    #[test]
    fn auto_enhance_persists_and_defaults_off_for_legacy_recipes() {
        let mut recipe = EditRecipe::default();
        assert!(recipe.is_default());
        recipe.auto_enhance = true;
        let encoded = recipe.encode();
        assert!(encoded.contains("autoenhance=1"));
        assert!(EditRecipe::decode(&encoded).auto_enhance);
        assert!(!EditRecipe::decode("v=1|autocolor=1|autobrightness=1").auto_enhance);
        assert!(!recipe.is_default());
        assert!(EditRecipe::decode("").is_default());
    }

    #[test]
    fn auto_enhance_participates_in_undo_redo_and_reset() {
        let mut session = EditSession::new(EditRecipe::default());
        session.mutate(|recipe| recipe.auto_enhance = true);
        assert!(session.recipe.auto_enhance);
        assert!(session.undo());
        assert!(!session.recipe.auto_enhance);
        assert!(session.redo());
        assert!(session.recipe.auto_enhance);
        session.reset();
        assert!(!session.recipe.auto_enhance);
    }

    #[test]
    fn old_filter_recipes_remain_full_strength_and_amount_is_clamped() {
        let old = EditRecipe::decode("v=1|filter=newspaper|exposure=0.2500");
        assert!(!old.auto_brightness);
        assert_eq!((old.whites, old.blacks, old.smooth), (0.0, 0.0, 0.0));
        assert_eq!((old.tint, old.vibrance, old.vignette), (0.0, 0.0, 0.0));
        assert_eq!(old.filter, FilterPreset::Newspaper);
        assert_eq!(old.filter_amount, 1.0);
        let zero = EditRecipe::decode("v=1|filter=old_photo|filteramount=-3");
        assert_eq!(zero.filter_amount, 0.0);
        let full = EditRecipe::decode("v=1|filter=old_photo|filteramount=9");
        assert_eq!(full.filter_amount, 1.0);
        let amount_without_filter = EditRecipe {
            filter_amount: 0.4,
            ..EditRecipe::default()
        };
        assert!(
            amount_without_filter.is_default(),
            "An unused filter amount is not a photo edit"
        );
    }

    #[test]
    fn filter_is_persisted_and_makes_recipe_non_default() {
        let mut recipe = EditRecipe::default();
        assert!(recipe.is_default());
        recipe.filter = FilterPreset::Clarendon;
        assert!(!recipe.is_default());
        assert_eq!(
            EditRecipe::decode(&recipe.encode()).filter,
            FilterPreset::Clarendon
        );
    }

    #[test]
    fn legacy_bw_and_sepia_recipes_still_decode_without_a_named_filter() {
        let bw = EditRecipe::decode("v=1|bw=1");
        let sepia = EditRecipe::decode("v=1|sepia=1");
        assert_eq!(bw.filter, FilterPreset::None);
        assert_eq!(sepia.filter, FilterPreset::None);
        assert!(bw.black_white);
        assert!(sepia.sepia);
    }

    #[test]
    fn old_recipe_without_contrast_defaults_to_zero() {
        let decoded = EditRecipe::decode("v=1|exposure=0.2500|sat=0.1000|bw=1");
        assert!((decoded.exposure - 0.25).abs() < 0.001);
        assert!(decoded.contrast.abs() < 0.001);
        assert!((decoded.saturation - 0.1).abs() < 0.001);
        assert!(decoded.black_white);
    }

    #[test]
    fn session_keeps_bw_and_sepia_independently() {
        let mut session = EditSession::new(EditRecipe::default());
        session.mutate(|recipe| recipe.black_white = true);
        session.mutate(|recipe| recipe.sepia = true);
        assert!(session.recipe.black_white);
        assert!(session.recipe.sepia);
        let decoded = EditRecipe::decode(&session.recipe.encode());
        assert!(decoded.black_white);
        assert!(decoded.sepia);
    }

    #[test]
    fn composed_crop_stays_normalized() {
        let outer = CropRect {
            left: 0.1,
            top: 0.1,
            right: 0.9,
            bottom: 0.9,
        };
        let inner = CropRect {
            left: 0.25,
            top: 0.25,
            right: 0.75,
            bottom: 0.75,
        };
        let result = outer.compose(inner);
        assert!((result.left - 0.3).abs() < 0.001);
        assert!((result.right - 0.7).abs() < 0.001);
    }

    #[test]
    fn continuous_slider_drag_is_one_undo_action() {
        let mut session = EditSession::new(EditRecipe::default());
        session.begin_action();
        session.mutate_active(|recipe| recipe.exposure = 0.2);
        session.mutate_active(|recipe| recipe.exposure = 0.7);
        session.mutate_active(|recipe| recipe.exposure = 1.1);
        session.end_action();

        assert!((session.recipe.exposure - 1.1).abs() < 0.001);
        assert!(session.undo());
        assert!(session.recipe.exposure.abs() < 0.001);
        assert!(!session.undo());
        assert!(session.redo());
        assert!((session.recipe.exposure - 1.1).abs() < 0.001);
    }

    #[test]
    fn changed_active_slider_action_can_be_undone_before_release() {
        let mut session = EditSession::new(EditRecipe::default());
        session.begin_action();
        session.mutate_active(|recipe| recipe.exposure = 0.8);

        assert!(
            session.can_undo(),
            "a changed edit must enable Undo while active"
        );
        assert!(session.undo());
        assert_eq!(session.recipe.exposure, 0.0);
        assert!(session.can_redo());
        assert!(session.redo());
        assert_eq!(session.recipe.exposure, 0.8);
        assert!(session.recipe.encode().contains("exposure=0.8000"));
    }

    #[test]
    fn continuous_change_with_no_open_action_still_reaches_undo() {
        // A panel whose action was already closed (by Undo, or a lost
        // release) must not write past the history.
        let mut session = EditSession::new(EditRecipe::default());
        session.mutate_active(|recipe| recipe.exposure = 0.4);
        session.mutate_active(|recipe| recipe.exposure = 0.6);
        session.end_action();

        assert!(session.undo());
        assert_eq!(session.recipe.exposure, 0.0);
        assert!(!session.undo());
    }

    #[test]
    fn multiple_edit_tools_undo_and_redo_in_order() {
        let mut session = EditSession::new(EditRecipe::default());
        session.mutate(|recipe| recipe.exposure = 0.8);
        session.mutate(|recipe| recipe.contrast = 0.4);

        assert!(session.undo());
        assert_eq!(session.recipe.exposure, 0.8);
        assert_eq!(session.recipe.contrast, 0.0);
        assert!(session.undo());
        assert!(session.recipe.is_default());
        assert!(session.redo());
        assert_eq!(session.recipe.exposure, 0.8);
        assert!(session.redo());
        assert_eq!(session.recipe.contrast, 0.4);
        assert_eq!(EditRecipe::decode(&session.recipe.encode()), session.recipe);
    }

    #[test]
    fn removing_filter_preserves_tool_adjustments() {
        let mut recipe = EditRecipe::default();
        recipe.filter = FilterPreset::Clarendon;
        recipe.exposure = 0.65;
        recipe.saturation = 0.25;
        let mut session = EditSession::new(recipe);

        session.mutate(|recipe| recipe.filter = FilterPreset::None);

        assert_eq!(session.recipe.filter, FilterPreset::None);
        assert!((session.recipe.exposure - 0.65).abs() < 0.001);
        assert!((session.recipe.saturation - 0.25).abs() < 0.001);
    }

    #[test]
    fn reset_clears_filter_and_tool_adjustments() {
        let mut recipe = EditRecipe::default();
        recipe.filter = FilterPreset::Clarendon;
        recipe.exposure = 0.65;
        recipe.saturation = 0.25;
        let mut session = EditSession::new(recipe);

        session.reset();

        assert_eq!(session.recipe, EditRecipe::default());
    }

    #[test]
    fn overlay_recipe_round_trips_every_field() {
        let mut recipe = EditRecipe::default();
        recipe.exposure = 0.25;
        recipe.overlays.push(OverlaySpec {
            asset: "deadbeefcafe0123456789abcdef".to_string(),
            source: Some("file:///home/user/logo%20one.png".to_string()),
            anchor: OverlayAnchor::BottomRight,
            x: 0.93,
            y: 0.95,
            width: 0.2,
            opacity: 0.65,
            rotation: 0.0,
            visible: true,
        });
        recipe.overlays.push(OverlaySpec {
            asset: "0123456789abcdefdeadbeefcafe".to_string(),
            source: None,
            anchor: OverlayAnchor::TopLeft,
            x: 0.02,
            y: 0.03,
            width: 0.4,
            opacity: 1.0,
            rotation: 0.0,
            visible: false,
        });

        let decoded = EditRecipe::decode(&recipe.encode());

        assert!((decoded.exposure - 0.25).abs() < 0.001);
        assert_eq!(decoded.overlays.len(), 2);
        assert_eq!(decoded.overlays[0].asset, recipe.overlays[0].asset);
        assert_eq!(decoded.overlays[0].anchor, OverlayAnchor::BottomRight);
        assert!((decoded.overlays[0].x - 0.93).abs() < 0.001);
        assert!((decoded.overlays[0].y - 0.95).abs() < 0.001);
        assert!((decoded.overlays[0].width - 0.2).abs() < 0.001);
        assert!((decoded.overlays[0].opacity - 0.65).abs() < 0.001);
        assert!(decoded.overlays[0].visible);
        assert_eq!(decoded.overlays[1].anchor, OverlayAnchor::TopLeft);
        assert!(!decoded.overlays[1].visible);
        assert_eq!(decoded, recipe);
    }

    #[test]
    fn legacy_recipes_decode_with_no_overlays() {
        let decoded = EditRecipe::decode("v=1|exposure=0.2500|sat=0.1000");
        assert!(decoded.overlays.is_empty());
        assert!(EditRecipe::default().is_default());
    }

    #[test]
    fn overlay_makes_a_recipe_non_default_and_encode_is_non_empty() {
        let mut recipe = EditRecipe::default();
        assert!(recipe.is_default());
        assert_eq!(recipe.encode(), "");

        recipe.overlays.push(OverlaySpec::new_centered("aabbcc"));

        assert!(!recipe.is_default());
        let encoded = recipe.encode();
        assert!(encoded.contains("|ov="));
        assert_eq!(EditRecipe::decode(&encoded).overlays.len(), 1);
    }

    #[test]
    fn malformed_overlay_json_is_dropped_without_losing_other_edits() {
        let decoded = EditRecipe::decode("v=1|exposure=0.5000|ov=not-json");
        assert!((decoded.exposure - 0.5).abs() < 0.001);
        assert!(decoded.overlays.is_empty());
    }

    #[test]
    fn overlay_stays_in_the_bottom_right_corner_across_photo_orientations() {
        // Brand a 6000x4000 landscape, then paste onto a 4000x6000 portrait.
        let mut overlay = OverlaySpec::new_centered("logo");
        overlay.anchor = OverlayAnchor::BottomRight;
        let source_rect = {
            let mut candidate = overlay.clone();
            candidate.width = 0.2;
            candidate.x = 0.95;
            candidate.y = 0.95;
            candidate.rect(6000.0, 4000.0, 2.0)
        };

        overlay.x = 0.95;
        overlay.y = 0.95;
        overlay.width = 0.2;
        let landscape = overlay.rect(6000.0, 4000.0, 2.0);
        let portrait = overlay.rect(4000.0, 6000.0, 2.0);

        // Same relative width on both photos…
        assert!((landscape.width - 0.2).abs() < 1e-6);
        assert!((portrait.width - 0.2).abs() < 1e-6);
        // …and the pixel aspect ratio of the overlay is preserved.
        let landscape_pixel_aspect = (landscape.width * 6000.0) / (landscape.height * 4000.0);
        let portrait_pixel_aspect = (portrait.width * 4000.0) / (portrait.height * 6000.0);
        assert!((landscape_pixel_aspect - 2.0).abs() < 1e-4);
        assert!((portrait_pixel_aspect - 2.0).abs() < 1e-4);
        // The bottom-right corner of the overlay stays in the bottom-right.
        assert!((landscape.right() - 0.95).abs() < 1e-6);
        assert!((landscape.bottom() - 0.95).abs() < 1e-6);
        assert!((portrait.right() - 0.95).abs() < 1e-6);
        assert!((portrait.bottom() - 0.95).abs() < 1e-6);
        assert_eq!(overlay.rect(6000.0, 4000.0, 2.0), source_rect);
    }

    #[test]
    fn center_anchor_places_the_overlay_in_the_middle() {
        let overlay = OverlaySpec::new_centered("badge");
        let rect = overlay.rect(800.0, 600.0, 1.0);
        assert!((rect.left + rect.width * 0.5 - 0.5).abs() < 1e-6);
        assert!((rect.top + rect.height * 0.5 - 0.5).abs() < 1e-6);
        // A square asset on a 4:3 photo is wider than tall in normalized
        // units, but square in pixels.
        let pixel_aspect = (rect.width * 800.0) / (rect.height * 600.0);
        assert!((pixel_aspect - 1.0).abs() < 1e-4);
    }

    #[test]
    fn every_anchor_round_trips_through_rect_and_set_rect() {
        for anchor in OverlayAnchor::ALL {
            let mut overlay = OverlaySpec::new_centered("asset");
            overlay.anchor = anchor;
            overlay.x = 0.4;
            overlay.y = 0.6;
            overlay.width = 0.3;
            let rect = overlay.rect(1000.0, 500.0, 1.5);
            let restored = {
                let mut copy = overlay.clone();
                copy.set_rect(rect, 1000.0, 500.0, 1.5);
                copy.rect(1000.0, 500.0, 1.5)
            };
            assert!(
                (restored.left - rect.left).abs() < 1e-5,
                "{anchor:?} left drift"
            );
            assert!(
                (restored.top - rect.top).abs() < 1e-5,
                "{anchor:?} top drift"
            );
            assert!((restored.width - rect.width).abs() < 1e-5);
            assert!((restored.height - rect.height).abs() < 1e-5);
        }
    }

    #[test]
    fn position_at_pins_corners_with_a_uniform_margin() {
        let mut overlay = OverlaySpec::new_centered("logo");
        overlay.width = 0.25;
        overlay.opacity = 0.6;
        overlay.position_at(OverlayAnchor::BottomRight);
        assert_eq!(overlay.anchor, OverlayAnchor::BottomRight);
        let rect = overlay.rect(1600.0, 900.0, 1.0);
        assert!((rect.right() - 0.97).abs() < 1e-6);
        assert!((rect.bottom() - 0.97).abs() < 1e-6);
        assert!((rect.width - 0.25).abs() < 1e-6);
        assert!((overlay.opacity - 0.6).abs() < 1e-6);

        overlay.position_at(OverlayAnchor::TopLeft);
        let rect = overlay.rect(1600.0, 900.0, 1.0);
        assert!((rect.left - 0.03).abs() < 1e-6);
        assert!((rect.top - 0.03).abs() < 1e-6);
        assert!((rect.width - 0.25).abs() < 1e-6);

        overlay.position_at(OverlayAnchor::Center);
        let rect = overlay.rect(1600.0, 900.0, 1.0);
        assert!((rect.left + rect.width * 0.5 - 0.5).abs() < 1e-6);
        assert!((rect.top + rect.height * 0.5 - 0.5).abs() < 1e-6);
        assert!((rect.width - 0.25).abs() < 1e-6);
        assert!((overlay.opacity - 0.6).abs() < 1e-6);
    }

    #[test]
    fn reanchoring_keeps_the_overlay_where_it_is() {
        let mut overlay = OverlaySpec::new_centered("logo");
        overlay.anchor = OverlayAnchor::BottomRight;
        overlay.x = 0.9;
        overlay.y = 0.9;
        overlay.width = 0.25;
        let before = overlay.rect(1600.0, 900.0, 1.0);

        overlay.reanchor(OverlayAnchor::Center, 1600.0, 900.0, 1.0);

        assert_eq!(overlay.anchor, OverlayAnchor::Center);
        let after = overlay.rect(1600.0, 900.0, 1.0);
        assert!((after.left - before.left).abs() < 1e-5);
        assert!((after.top - before.top).abs() < 1e-5);
        assert!((after.width - before.width).abs() < 1e-6);
    }

    #[test]
    fn clamp_inside_translates_without_changing_size() {
        let rect = NormRect {
            left: 0.9,
            top: -0.2,
            width: 0.2,
            height: 0.4,
        }
        .clamp_inside();
        assert!((rect.left - 0.8).abs() < 1e-6);
        assert!((rect.top - 0.0).abs() < 1e-6);
        assert!((rect.width - 0.2).abs() < 1e-6);
        assert!((rect.height - 0.4).abs() < 1e-6);
    }

    #[test]
    fn paste_layers_only_replaces_overlays_and_preserves_tone() {
        let source = "v=1|exposure=1.0000|ov=[{\"a\":\"hash1\",\"n\":\"br\",\"x\":0.9,\"y\":0.9,\"w\":0.2,\"o\":1,\"r\":0,\"v\":true}]";
        let destination = "v=1|exposure=-0.5000|sat=0.3000|crop=0.10000,0.10000,0.90000,0.90000|ov=[{\"a\":\"old\",\"n\":\"c\",\"x\":0.5,\"y\":0.5,\"w\":0.5,\"o\":1,\"r\":0,\"v\":true}]";

        let merged = EditRecipe::decode(&paste_layers_only(destination, source));

        // Destination tone and crop untouched…
        assert!((merged.exposure + 0.5).abs() < 0.001);
        assert!((merged.saturation - 0.3).abs() < 0.001);
        assert!((merged.crop.left - 0.1).abs() < 0.001);
        // …overlays replaced by the clipboard's, never appended.
        assert_eq!(merged.overlays.len(), 1);
        assert_eq!(merged.overlays[0].asset, "hash1");
        assert_eq!(merged.overlays[0].anchor, OverlayAnchor::BottomRight);
    }

    #[test]
    fn paste_layers_only_is_idempotent() {
        let source = "v=1|ov=[{\"a\":\"hash1\",\"n\":\"br\",\"x\":0.9,\"y\":0.9,\"w\":0.2,\"o\":1,\"r\":0,\"v\":true}]";
        let destination = "v=1|exposure=0.2500";

        let once = paste_layers_only(destination, source);
        let twice = paste_layers_only(&once, source);

        assert_eq!(once, twice);
        assert_eq!(EditRecipe::decode(&twice).overlays.len(), 1);
    }

    #[test]
    fn paste_layers_only_replaces_text_layers_without_accumulating() {
        let mut clipboard = EditRecipe::default();
        clipboard.text_layers.push(TextLayerSpec::new_default());
        let mut destination = EditRecipe::default();
        destination.exposure = 0.4;
        let destination = destination.encode();
        let clipboard = clipboard.encode();

        let once = paste_layers_only(&destination, &clipboard);
        let twice = paste_layers_only(&once, &clipboard);

        assert_eq!(EditRecipe::decode(&once).text_layers.len(), 1);
        assert_eq!(EditRecipe::decode(&twice).text_layers.len(), 1);
        assert!((EditRecipe::decode(&twice).exposure - 0.4).abs() < 0.001);
        assert_eq!(once, twice);
    }

    #[test]
    fn pasted_text_and_overlays_land_in_the_same_relative_place_on_a_differently_shaped_destination(
    ) {
        // Brand a landscape photo at the bottom-right with the 3% margin,
        // paste onto a portrait destination, and require the same relative
        // placement with the pixel aspect of both layer kinds preserved.
        let mut clipboard = EditRecipe::default();
        let mut overlay = OverlaySpec::new_centered("logo");
        overlay.anchor = OverlayAnchor::BottomRight;
        overlay.x = 1.0 - OverlaySpec::POSITION_MARGIN;
        overlay.y = 1.0 - OverlaySpec::POSITION_MARGIN;
        overlay.width = 0.2;
        clipboard.overlays.push(overlay);
        let mut text = TextLayerSpec::new_default();
        text.anchor = OverlayAnchor::BottomRight;
        text.x = 1.0 - TextLayerSpec::POSITION_MARGIN;
        text.y = 1.0 - TextLayerSpec::POSITION_MARGIN;
        text.size = 0.05;
        clipboard.text_layers.push(text);

        let destination = EditRecipe {
            exposure: 0.3,
            ..EditRecipe::default()
        }
        .encode();
        let pasted = EditRecipe::decode(&paste_layers_only(&destination, &clipboard.encode()));

        // Destination tone survives; layers are replaced, not accumulated.
        assert!((pasted.exposure - 0.3).abs() < 0.001);
        assert_eq!(pasted.overlays.len(), 1);
        assert_eq!(pasted.text_layers.len(), 1);

        let overlay = &pasted.overlays[0];
        let text = &pasted.text_layers[0];
        let landscape = overlay.rect(6000.0, 4000.0, 2.0);
        let portrait = overlay.rect(4000.0, 6000.0, 2.0);
        assert!((landscape.right() - portrait.right()).abs() < 1e-6);
        assert!((landscape.bottom() - portrait.bottom()).abs() < 1e-6);
        assert!((landscape.right() - (1.0 - OverlaySpec::POSITION_MARGIN)).abs() < 1e-6);
        let landscape_aspect = (landscape.width * 6000.0) / (landscape.height * 4000.0);
        let portrait_aspect = (portrait.width * 4000.0) / (portrait.height * 6000.0);
        assert!((landscape_aspect - 2.0).abs() < 1e-4);
        assert!((portrait_aspect - 2.0).abs() < 1e-4);

        // Text size is a height fraction, so its normalized box is
        // identical across destinations; its bottom-right corner keeps
        // the same relative margin.
        let landscape_text = text.rect_with_size(0.2, text.size);
        let portrait_text = text.rect_with_size(0.2, text.size);
        assert!((landscape_text.right() - portrait_text.right()).abs() < 1e-6);
        assert!((landscape_text.bottom() - portrait_text.bottom()).abs() < 1e-6);
        assert!((landscape_text.right() - (1.0 - TextLayerSpec::POSITION_MARGIN)).abs() < 1e-6);
        assert!((landscape_text.bottom() - (1.0 - TextLayerSpec::POSITION_MARGIN)).abs() < 1e-6);
    }

    #[test]
    fn the_raw_process_round_trips_and_old_edits_stay_legacy1() {
        use crate::develop::RawProcess;
        // A stored pre-45 edit has no process key: Legacy1, byte for byte.
        let old = "v=1|exposure=0.3000|temp=0.2000";
        assert_eq!(EditRecipe::decode(old).raw_process, RawProcess::Legacy1);
        assert!(!EditRecipe::decode(old).encode().contains("rawproc"));
        // Unedited photos and new edits get the process for new edits.
        assert_eq!(
            EditRecipe::decode("").raw_process,
            RawProcess::FOR_NEW_EDITS
        );
        assert_eq!(EditRecipe::default().raw_process, RawProcess::FOR_NEW_EDITS);
        // Scene2 is written and read back, even with no other edit.
        let scene2 = EditRecipe {
            raw_process: RawProcess::Scene2,
            exposure: 0.5,
            ..EditRecipe::default()
        };
        assert!(scene2.encode().contains("|rawproc=2"));
        assert_eq!(EditRecipe::decode(&scene2.encode()), scene2);
        let bare = EditRecipe {
            raw_process: RawProcess::Scene2,
            ..EditRecipe::default()
        };
        assert_eq!(
            bare.is_default(),
            RawProcess::FOR_NEW_EDITS == RawProcess::Scene2
        );
        assert_eq!(
            EditRecipe::decode(&bare.encode()).raw_process,
            RawProcess::Scene2
        );
    }

    #[test]
    fn an_area_tone_is_stored_only_when_used_and_stays_in_the_raw_stage() {
        let plain = EditRecipe {
            exposure: 0.5,
            ..EditRecipe::default()
        };
        assert!(!plain.encode().contains("area="));
        let recipe = EditRecipe {
            area_tone: crate::develop::AreaTone::decode("1,0.8,0.25,1.1,0.9,0.03,0.12"),
            ..EditRecipe::default()
        };
        assert!(recipe.area_tone.is_some() && !recipe.is_default());
        assert_eq!(EditRecipe::decode(&recipe.encode()), recipe);
        assert_eq!(recipe.scene2_settings(true).unwrap().area, recipe.area_tone);
        assert_eq!(recipe.display_stage().area_tone, None);
        // A JPEG has no RAW stage to draw it: pasting leaves it unedited.
        assert_eq!(paste_all("", &recipe.encode(), false), "");
        assert_eq!(paste_all("", &recipe.encode(), true), recipe.encode());
        // Damaged values and a later version are ignored, not guessed.
        for value in [
            "",
            "1,0.8",
            "1,0.8,nan,1,1,0,0",
            "2,0.8,0.25,1.1,0.9,0.03,0.12",
        ] {
            assert_eq!(crate::develop::AreaTone::decode(value), None, "{value}");
        }
    }

    #[test]
    fn scene2_raw_settings_never_reach_the_display_stages() {
        let recipe = EditRecipe {
            raw_process: crate::develop::RawProcess::Scene2,
            exposure: 1.0,
            temperature: 0.4,
            tint: -0.3,
            highlights: -0.6,
            contrast: 0.2,
            ..EditRecipe::default()
        };
        let display = recipe.display_stage();
        assert_eq!(
            (
                display.exposure,
                display.temperature,
                display.tint,
                display.highlights
            ),
            (0.0, 0.0, 0.0, 0.0)
        );
        assert_eq!(
            display.contrast, 0.2,
            "other sliders keep their display meaning"
        );
        let brighter = EditRecipe {
            highlights: 0.5,
            ..recipe.clone()
        }
        .display_stage();
        assert_eq!(
            brighter.highlights, 0.5,
            "positive highlights stay display-referred"
        );
        let legacy = EditRecipe {
            raw_process: crate::develop::RawProcess::Legacy1,
            ..recipe
        };
        assert_eq!(
            legacy.display_stage(),
            legacy,
            "Legacy1 applies everything in the display stages"
        );
    }

    /// 45.5 step d: the button shows only on an edited RAW photo still on
    /// the old process; using it switches the process and Undo reverts it.
    #[test]
    fn raw_noise_reduction_acts_on_the_sensor_data_only() {
        let recipe = EditRecipe {
            raw_noise: 0.4,
            ..Default::default()
        };
        assert!(recipe.encode().contains("|rawnoise=0.4000"));
        let plain = EditRecipe {
            exposure: 0.5,
            ..Default::default()
        };
        assert!(!plain.encode().contains("rawnoise"), "old text is unchanged");
        assert_eq!(recipe.scene2_settings(true).unwrap().noise, 0.4);
        assert_eq!(recipe.display_stage().raw_noise, 0.0, "never twice");
        let pasted = |raw| EditRecipe::decode(&paste_all("", &recipe.encode(), raw)).raw_noise;
        assert_eq!((pasted(true), pasted(false)), (0.4, 0.0));
    }

    #[test]
    fn use_current_raw_processing_is_offered_once_and_undoable() {
        use crate::develop::RawProcess;
        let edited = EditRecipe {
            exposure: 0.3,
            raw_process: RawProcess::Legacy1,
            ..EditRecipe::default()
        };
        assert!(edited.offers_current_raw_processing(true));
        assert!(
            !edited.offers_current_raw_processing(false),
            "never on a JPEG"
        );
        let unedited = EditRecipe {
            raw_process: RawProcess::Legacy1,
            ..EditRecipe::default()
        };
        assert_eq!(
            unedited.offers_current_raw_processing(true),
            RawProcess::FOR_NEW_EDITS != RawProcess::Legacy1,
            "an unedited photo already gets the process for new edits"
        );

        let mut session = EditSession {
            recipe: edited.clone(),
            ..EditSession::default()
        };
        session.use_current_raw_processing();
        assert_eq!(session.recipe.raw_process, RawProcess::CURRENT);
        assert_eq!(session.recipe.exposure, 0.3, "slider values stay");
        assert!(!session.recipe.offers_current_raw_processing(true));
        assert!(session.undo());
        assert_eq!(session.recipe, edited);
        // 45.8: fully reversible both ways, down to the stored string (the
        // Legacy1 string is what gate A1 renders byte-identically).
        let migrated = {
            let mut copy = edited.clone();
            copy.raw_process = RawProcess::CURRENT;
            copy
        };
        assert!(session.redo());
        assert_eq!(session.recipe, migrated);
        assert!(session.recipe.encode().contains("rawproc=2"));
        assert!(session.undo());
        assert_eq!(session.recipe.encode(), edited.encode());
        assert!(!edited.encode().contains("rawproc"));
        assert!(
            session.recipe.offers_current_raw_processing(true),
            "offered again after Undo"
        );
    }

    /// 45.8: a JPEG's recipe takes the process for new edits (Scene2), but
    /// a JPEG has no RAW stage: its sliders never key the editor's caches.
    #[test]
    fn only_a_raw_photo_has_a_raw_stage() {
        let mut recipe = EditRecipe::decode_for_photo("", false);
        recipe.exposure = 0.5;
        assert_eq!(recipe.raw_process, crate::develop::RawProcess::Scene2);
        assert_eq!(recipe.scene2_settings(false), None);
        assert!(recipe.scene2_settings(true).is_some());
        let jpeg = EditSession::for_photo("", false);
        assert_eq!(jpeg.raw_stage(), None);
        let mut raw = EditSession::for_photo("", true);
        raw.recipe.exposure = 0.5;
        assert_eq!(raw.raw_stage().map(|s| s.exposure), Some(0.5));
    }

    /// 45.7: a JPEG's stored recipe (no `rawproc`) must not pin it to
    /// Legacy1, or resetting it would leave it "edited" for ever.
    #[test]
    fn a_reset_jpeg_is_unedited_whatever_its_stored_recipe_said() {
        let mut jpeg = EditRecipe::decode_for_photo("v=1|exposure=0.3000", false);
        jpeg.exposure = 0.0;
        assert!(jpeg.is_default());
        assert_eq!(jpeg.encode(), "");
        // A RAW keeps its stored process: Legacy1 stays pinned.
        let raw = EditRecipe::decode_for_photo("v=1|exposure=0.3000", true);
        assert_eq!(raw.raw_process, crate::develop::RawProcess::Legacy1);
    }

    #[test]
    fn pasting_never_changes_a_photos_raw_process() {
        let scene2 = EditRecipe {
            raw_process: crate::develop::RawProcess::Scene2,
            exposure: 0.7,
            ..EditRecipe::default()
        }
        .encode();
        let legacy = "v=1|exposure=0.2000";
        let onto_legacy = EditRecipe::decode(&paste_all(legacy, &scene2, true));
        assert_eq!(onto_legacy.raw_process, crate::develop::RawProcess::Legacy1);
        assert!((onto_legacy.exposure - 0.7).abs() < 1e-4);
        let onto_scene2 = EditRecipe::decode(&paste_all(&scene2, legacy, true));
        assert_eq!(onto_scene2.raw_process, crate::develop::RawProcess::Scene2);
        // A non-RAW photo has no RAW process of its own: it takes the one
        // for new edits, so a neutral paste still clears it.
        let onto_jpeg = EditRecipe::decode(&paste_all("", &scene2, false));
        assert_eq!(
            onto_jpeg.raw_process,
            crate::develop::RawProcess::FOR_NEW_EDITS
        );
        let neutral = EditRecipe {
            raw_process: crate::develop::RawProcess::Legacy1,
            ..EditRecipe::default()
        }
        .encode();
        assert!(!neutral.is_empty(), "a pinned Legacy1 RAW stays pinned");
        assert_eq!(
            paste_all("", &neutral, false),
            "",
            "a JPEG pasted neutral is unedited"
        );
        let layers = EditRecipe::decode(&paste_layers_only(&scene2, legacy));
        assert_eq!(layers.raw_process, crate::develop::RawProcess::Scene2);
    }

    #[test]
    fn paste_all_edits_replaces_the_whole_recipe_including_overlays() {
        let source = EditRecipe {
            exposure: 0.75,
            overlays: vec![OverlaySpec::new_centered("brand")],
            ..EditRecipe::default()
        };
        let destination = EditRecipe {
            sepia: true,
            overlays: vec![OverlaySpec::new_centered("other")],
            ..EditRecipe::default()
        };

        let pasted = EditRecipe::decode(&paste_all(
            &destination.encode(),
            &source.encode(),
            false,
        ));

        assert!((pasted.exposure - 0.75).abs() < 0.001);
        assert!(!pasted.sepia);
        assert_eq!(pasted.overlays.len(), 1);
        assert_eq!(pasted.overlays[0].asset, "brand");
    }

    #[test]
    fn one_canvas_gesture_is_a_single_undo_step() {
        let mut session = EditSession::new(EditRecipe::default());
        session.mutate(|recipe| recipe.overlays.push(OverlaySpec::new_centered("logo")));
        let after_add = session.recipe.clone();

        // A drag reports many intermediate positions but commits once.
        session.begin_action();
        for step in 1..=10 {
            session.mutate_active(|recipe| {
                let overlay = recipe.overlays.first_mut().expect("overlay");
                overlay.x = 0.5 + step as f32 * 0.01;
            });
        }
        session.end_action();

        // First undo reverts only the drag, not the add that preceded it.
        assert!(session.undo());
        assert_eq!(session.recipe, after_add);
        // The drag itself was a single step: undoing again reaches the add.
        assert!(session.undo());
        assert!(session.recipe.overlays.is_empty());
        assert!(!session.undo(), "add and drag are two distinct steps");
        // Redo walks back: add, then the full drag at its final position.
        assert!(session.redo());
        assert!(session.redo());
        assert!((session.recipe.overlays[0].x - 0.6).abs() < 0.001);
    }

    #[test]
    fn reset_all_edits_removes_overlays() {
        let mut session = EditSession::new(EditRecipe::default());
        session.mutate(|recipe| recipe.overlays.push(OverlaySpec::new_centered("logo")));

        session.reset();

        assert!(session.recipe.overlays.is_empty());
        assert!(session.recipe.is_default());
    }

    #[test]
    fn max_fitting_width_keeps_tall_overlays_inside_portrait_photos() {
        // A square asset (aspect 1) on a 4000x800 portrait: fitting vertically
        // allows at most a fifth of the width.
        let max = OverlaySpec::max_fitting_width(4000.0, 800.0, 1.0);
        assert!((max - 0.2).abs() < 1e-5);
        // A wide logo (aspect 2) on a 4:3 landscape: height still binds, but
        // less tightly than for a square.
        let max = OverlaySpec::max_fitting_width(8000.0, 6000.0, 2.0);
        assert!((max - 1.0).abs() < 1e-5, "width bound applies: {max}");
        // A very wide logo on a square photo is limited by photo width.
        let max = OverlaySpec::max_fitting_width(4000.0, 4000.0, 4.0);
        assert!((max - 1.0).abs() < 1e-5, "width bound applies: {max}");
    }

    #[test]
    fn text_layer_recipe_round_trips_every_field() {
        let mut recipe = EditRecipe::default();
        recipe.exposure = 0.25;
        let mut layer = TextLayerSpec::new_default();
        layer.text = "Line one\nLine two".to_string();
        layer.font_family = "DejaVu Sans".to_string();
        layer.size = 0.07;
        layer.bold = true;
        layer.italic = true;
        layer.set_color_rgba(0.2, 0.4, 0.6, 0.8);
        layer.align = TextAlign::Right;
        layer.anchor = OverlayAnchor::BottomRight;
        layer.x = 0.97;
        layer.y = 0.97;
        layer.opacity = 0.55;
        layer.visible = false;
        recipe.text_layers.push(layer.clone());

        let decoded = EditRecipe::decode(&recipe.encode());

        assert!((decoded.exposure - 0.25).abs() < 0.001);
        assert_eq!(decoded.text_layers.len(), 1);
        assert_eq!(decoded, recipe);
        let restored = &decoded.text_layers[0];
        assert_eq!(restored.id, layer.id);
        assert_eq!(restored.text, "Line one\nLine two");
        assert_eq!(restored.font_family, "DejaVu Sans");
        assert!((restored.size - 0.07).abs() < 1e-6);
        assert!(restored.bold);
        assert!(restored.italic);
        assert_eq!(restored.align, TextAlign::Right);
        assert_eq!(restored.anchor, OverlayAnchor::BottomRight);
        assert!((restored.opacity - 0.55).abs() < 1e-6);
        assert!(!restored.visible);
        let (r, g, b, a) = restored.color_rgba();
        assert!((r - 0.2).abs() < 0.01);
        assert!((g - 0.4).abs() < 0.01);
        assert!((b - 0.6).abs() < 0.01);
        assert!((a - 0.8).abs() < 0.01);
    }

    #[test]
    fn multiline_text_with_recipe_metacharacters_survives_round_trip() {
        let mut recipe = EditRecipe::default();
        let mut layer = TextLayerSpec::new_default();
        layer.text = "a|b=c\nd=e|f\n\"quoted\" \\ backslash".to_string();
        recipe.text_layers.push(layer);

        let encoded = recipe.encode();
        assert!(!encoded.is_empty());
        let decoded = EditRecipe::decode(&encoded);

        assert_eq!(decoded.text_layers.len(), 1);
        assert_eq!(
            decoded.text_layers[0].text,
            "a|b=c\nd=e|f\n\"quoted\" \\ backslash"
        );
        assert_eq!(decoded, recipe);
    }

    #[test]
    fn old_recipes_without_text_layers_decode_to_an_empty_list() {
        let old_overlay_recipe =
            EditRecipe::decode("v=1|exposure=0.2500|ov=[{\"a\":\"h\",\"n\":\"c\",\"x\":0.5,\"y\":0.5,\"w\":0.2,\"o\":1,\"r\":0,\"v\":true}]");
        assert!(old_overlay_recipe.text_layers.is_empty());
        assert_eq!(old_overlay_recipe.overlays.len(), 1);

        let legacy = EditRecipe::decode("v=1|bw=1");
        assert!(legacy.text_layers.is_empty());
        assert!(!legacy.is_default());
    }

    #[test]
    fn text_layers_make_a_recipe_non_default_and_encode_is_non_empty() {
        let mut recipe = EditRecipe::default();
        assert!(recipe.is_default());
        assert_eq!(recipe.encode(), "");
        recipe.text_layers.push(TextLayerSpec::new_default());
        assert!(!recipe.is_default());
        assert!(!recipe.encode().is_empty());
        assert!(EditRecipe::decode(&recipe.encode()).text_layers.len() == 1);
    }

    #[test]
    fn text_position_at_uses_a_uniform_three_percent_margin() {
        let mut layer = TextLayerSpec::new_default();

        layer.position_at(OverlayAnchor::TopLeft);
        assert!((layer.x - 0.03).abs() < 1e-6);
        assert!((layer.y - 0.03).abs() < 1e-6);

        layer.position_at(OverlayAnchor::BottomRight);
        assert!((layer.x - 0.97).abs() < 1e-6);
        assert!((layer.y - 0.97).abs() < 1e-6);

        layer.position_at(OverlayAnchor::Center);
        assert!((layer.x - 0.5).abs() < 1e-6);
        assert!((layer.y - 0.5).abs() < 1e-6);
        assert_eq!(layer.text, "Your text");
        assert!((layer.size - TextLayerSpec::DEFAULT_SIZE).abs() < 1e-6);
    }

    #[test]
    fn text_rect_mapping_matches_the_shared_anchor_model() {
        let mut layer = TextLayerSpec::new_default();
        layer.anchor = OverlayAnchor::TopRight;
        layer.x = 0.9;
        layer.y = 0.2;
        let rect = layer.rect_with_size(0.3, 0.1);
        assert!((rect.right() - 0.9).abs() < 1e-6);
        assert!((rect.top - 0.2).abs() < 1e-6);

        layer.set_position_from_rect(rect);
        assert!((layer.x - 0.9).abs() < 1e-6);
        assert!((layer.y - 0.2).abs() < 1e-6);
    }

    #[test]
    fn text_editing_flow_is_one_undo_step_per_operation() {
        let mut session = EditSession::new(EditRecipe::default());

        session.mutate(|recipe| recipe.text_layers.push(TextLayerSpec::new_default()));
        assert_eq!(session.recipe.text_layers.len(), 1);
        let after_add = session.recipe.clone();

        session.begin_action();
        session.mutate_active(|recipe| recipe.text_layers[0].text = "Y".to_string());
        session.mutate_active(|recipe| recipe.text_layers[0].text = "Your".to_string());
        session.mutate_active(|recipe| recipe.text_layers[0].text = "Your words".to_string());
        session.end_action();

        session.mutate(|recipe| {
            recipe.text_layers[0].font_family = "Serif".to_string();
        });

        assert_eq!(session.recipe.text_layers[0].font_family, "Serif");
        assert!(session.undo());
        assert_eq!(session.recipe.text_layers[0].text, "Your words");
        assert_eq!(session.recipe.text_layers[0].font_family, "Sans");
        assert!(session.undo());
        assert_eq!(session.recipe, after_add);
        assert!(session.undo());
        assert!(session.recipe.text_layers.is_empty());
        assert!(!session.undo());

        assert!(session.redo());
        assert!(session.redo());
        assert!(session.redo());
        assert_eq!(session.recipe.text_layers[0].font_family, "Serif");
    }

    #[test]
    fn pending_text_action_flushes_before_a_new_discrete_mutation() {
        let mut session = EditSession::new(EditRecipe::default());
        session.mutate(|recipe| recipe.text_layers.push(TextLayerSpec::new_default()));

        session.begin_action();
        session.mutate_active(|recipe| recipe.text_layers[0].text = "typed".to_string());
        session.mutate(|recipe| recipe.text_layers[0].bold = true);

        assert!(session.recipe.text_layers[0].bold);
        assert_eq!(session.recipe.text_layers[0].text, "typed");
        assert!(session.undo(), "bold toggle is its own step");
        assert!(!session.recipe.text_layers[0].bold);
        assert_eq!(session.recipe.text_layers[0].text, "typed");
        assert!(session.undo());
        assert_eq!(session.recipe.text_layers[0].text, "Your text");
        assert!(session.undo());
        assert!(session.recipe.text_layers.is_empty());
    }

    #[test]
    fn new_shapes_and_fill_round_trip_and_old_drawings_stay_outlined() {
        let mut recipe = EditRecipe::default();
        for (kind, filled) in [
            (DrawKind::Triangle, true),
            (DrawKind::Hexagon, false),
            (DrawKind::Rectangle, true),
        ] {
            recipe.drawings.push(DrawAnnotation {
                kind,
                points: vec![(0.1, 0.1), (0.4, 0.5)],
                color: 0xff0000ff,
                width: 0.005,
                opacity: 1.0,
                arrow_start: false,
                arrow_end: false,
                filled,
                corner: if filled { 0.25 } else { 0.0 },
            });
        }
        assert_eq!(
            EditRecipe::decode(&recipe.encode()).drawings,
            recipe.drawings
        );
        let old =
            decode_draw(r#"[{"k":"rect","p":[[0.1,0.1],[0.4,0.5]],"c":255,"w":0.005,"o":1.0}]"#);
        assert!(
            !old[0].filled,
            "drawings saved before fill existed stay outlined"
        );
    }

    #[test]
    fn shape_polygons_are_upright_in_their_drag_box_whatever_the_drag_direction() {
        let up = DrawKind::Triangle.polygon((10., 40.), (0., 0.)).unwrap();
        assert_eq!(up, vec![(5., 0.), (10., 40.), (0., 40.)]);
        let hex = DrawKind::Hexagon.polygon((0., 0.), (10., 40.)).unwrap();
        assert_eq!(
            hex,
            vec![
                (5., 0.),
                (10., 10.),
                (10., 30.),
                (5., 40.),
                (0., 30.),
                (0., 10.)
            ]
        );
        assert!(DrawKind::Ellipse.polygon((0., 0.), (1., 1.)).is_none());
    }

    #[test]
    fn reset_all_edits_removes_text_layers() {
        let mut session = EditSession::new(EditRecipe::default());
        session.mutate(|recipe| recipe.text_layers.push(TextLayerSpec::new_default()));
        session.reset();
        assert!(session.recipe.text_layers.is_empty());
        assert_eq!(session.recipe, EditRecipe::default());
    }

    #[test]
    fn fit_to_width_spans_the_photo_and_keeps_vertical_centre() {
        let mut overlay = OverlaySpec::new_centered("banner");
        overlay.width = 0.2;
        overlay.x = 0.5;
        overlay.y = 0.75;
        overlay.fit_to_width(1600.0, 900.0, 4.0);
        let rect = overlay.rect(1600.0, 900.0, 4.0);
        assert!(rect.left.abs() < 1e-5);
        assert!((rect.right() - 1.0).abs() < 1e-5);
        let centre_y = rect.top + rect.height * 0.5;
        assert!((centre_y - 0.75).abs() < 1e-5);
    }

    #[test]
    fn fit_to_screen_contains_the_overlay_and_centres_it() {
        let mut overlay = OverlaySpec::new_centered("badge");
        overlay.width = 0.9;
        overlay.x = 0.2;
        overlay.y = 0.2;
        overlay.fit_to_screen(1600.0, 900.0, 0.5);
        let rect = overlay.rect(1600.0, 900.0, 0.5);
        assert!((rect.width - 0.28125).abs() < 1e-5);
        assert!((rect.height - 1.0).abs() < 1e-5);
        assert!((rect.left - (1.0 - 0.28125) * 0.5).abs() < 1e-5);
        assert!(rect.top.abs() < 1e-5);
    }

    #[test]
    fn draw_annotations_round_trip_through_edit_recipe() {
        let mut recipe = EditRecipe::default();
        recipe.drawings.push(DrawAnnotation {
            kind: DrawKind::Arrow,
            points: vec![(0.12, 0.2), (0.82, 0.74)],
            color: 0xf04438cc,
            width: 0.007,
            opacity: 0.63,
            arrow_start: true,
            arrow_end: false,
            filled: false,
            corner: 0.0,
        });
        recipe.drawings.push(DrawAnnotation {
            kind: DrawKind::Highlighter,
            points: vec![(0.1, 0.4), (0.6, 0.42)],
            color: 0xfec84bff,
            width: 0.02,
            opacity: 0.24,
            arrow_start: false,
            arrow_end: false,
            filled: false,
            corner: 0.0,
        });
        let encoded = recipe.encode();
        assert!(encoded.contains("|dr="));
        assert_eq!(EditRecipe::decode(&encoded).drawings, recipe.drawings);
    }

    #[test]
    fn crop_transform_keeps_drawings_attached_to_the_cropped_image() {
        let mut drawings = vec![DrawAnnotation {
            kind: DrawKind::Pen,
            points: vec![(0.25, 0.5), (0.75, 0.5)],
            color: 0xffffffff,
            width: 0.01,
            opacity: 1.0,
            arrow_start: false,
            arrow_end: false,
            filled: false,
            corner: 0.0,
        }];
        let crop = CropRect {
            left: 0.25,
            top: 0.25,
            right: 0.75,
            bottom: 0.75,
        };
        remap_drawings_for_crop(&mut drawings, crop, (1000, 800));
        assert_eq!(drawings[0].points, vec![(0.0, 0.5), (1.0, 0.5)]);
        assert!((drawings[0].width - 0.02).abs() < 1e-6);
        remap_drawings_for_uncrop(&mut drawings, crop, (500, 400));
        assert_eq!(drawings[0].points, vec![(0.25, 0.5), (0.75, 0.5)]);
        assert!((drawings[0].width - 0.01).abs() < 1e-6);
    }

    #[test]
    fn drawings_participate_in_editor_undo_and_redo() {
        let mut session = EditSession::new(EditRecipe::default());
        session.mutate(|recipe| {
            recipe.drawings.push(DrawAnnotation {
                kind: DrawKind::Line,
                points: vec![(0.1, 0.2), (0.9, 0.8)],
                color: 0xffffffff,
                width: 0.01,
                opacity: 1.0,
                arrow_start: false,
                arrow_end: false,
                filled: false,
                corner: 0.0,
            })
        });
        assert_eq!(session.recipe.drawings.len(), 1);
        assert!(session.undo());
        assert!(session.recipe.drawings.is_empty());
        assert!(session.redo());
        assert_eq!(session.recipe.drawings.len(), 1);
    }

    #[test]
    fn rotation_transform_keeps_drawings_attached_to_the_image() {
        let mut drawings = vec![DrawAnnotation {
            kind: DrawKind::Line,
            points: vec![(0.2, 0.3), (0.8, 0.6)],
            color: 0xffffffff,
            width: 0.01,
            opacity: 1.0,
            arrow_start: false,
            arrow_end: false,
            filled: false,
            corner: 0.0,
        }];
        remap_drawings_for_rotation(&mut drawings, 90);
        for (actual, expected) in drawings[0].points.iter().zip([(0.7, 0.2), (0.4, 0.8)]) {
            assert!((actual.0 - expected.0).abs() < 1e-6);
            assert!((actual.1 - expected.1).abs() < 1e-6);
        }
        remap_drawings_for_rotation(&mut drawings, 270);
        assert!((drawings[0].points[0].0 - 0.2).abs() < 1e-6);
        assert!((drawings[0].points[0].1 - 0.3).abs() < 1e-6);
    }
}
