#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum CropAspectPreset {
    Free,
    Original,
    Square,
    FourThree,
    ThreeTwo,
    SixteenNine,
    A4,
    UsLetter,
}

impl CropAspectPreset {
    fn label(self) -> &'static str {
        match self {
            Self::Free => "Free",
            Self::Original => "Original",
            Self::Square => "1:1",
            Self::FourThree => "4:3",
            Self::ThreeTwo => "3:2",
            Self::SixteenNine => "16:9",
            Self::A4 => "A4",
            Self::UsLetter => "US Letter",
        }
    }

    fn ratio(self, image_width: i32, image_height: i32, portrait: bool) -> Option<f64> {
        let ratio = match self {
            Self::Free => return None,
            Self::Original => {
                if image_width <= 0 || image_height <= 0 {
                    return None;
                }
                image_width as f64 / image_height as f64
            }
            Self::Square => 1.0,
            Self::FourThree => 4.0 / 3.0,
            Self::ThreeTwo => 3.0 / 2.0,
            Self::SixteenNine => 16.0 / 9.0,
            Self::A4 => 297.0 / 210.0,
            Self::UsLetter => 11.0 / 8.5,
        };
        Some(if portrait && ratio != 1.0 {
            1.0 / ratio
        } else {
            ratio
        })
    }
}

fn centered_crop_for_aspect(image_width: i32, image_height: i32, ratio: f64) -> CropRect {
    if image_width <= 0 || image_height <= 0 || !ratio.is_finite() || ratio <= 0.0 {
        return CropRect::default();
    }

    let source_ratio = image_width as f64 / image_height as f64;
    if (source_ratio - ratio).abs() < 0.0001 {
        return CropRect::default();
    }

    if source_ratio > ratio {
        let normalized_width = (ratio / source_ratio).clamp(0.0, 1.0);
        let margin = (1.0 - normalized_width) * 0.5;
        CropRect {
            left: margin as f32,
            top: 0.0,
            right: (1.0 - margin) as f32,
            bottom: 1.0,
        }
    } else {
        let normalized_height = (source_ratio / ratio).clamp(0.0, 1.0);
        let margin = (1.0 - normalized_height) * 0.5;
        CropRect {
            left: 0.0,
            top: margin as f32,
            right: 1.0,
            bottom: (1.0 - margin) as f32,
        }
    }
}

/// The Crop tool: the frame being chosen, its shape, and starting, applying,
/// cancelling and clearing it. Clones share it.
#[derive(Clone)]
struct CropWorkspace(Rc<CropParts>);

struct CropParts {
    changes: EditChanges,
    zoom: CanvasZoom,
    /// The size of the photo as shown.
    dimensions: Rc<Cell<(i32, i32)>>,
    /// The frame, as part of the photo as shown. Nothing is cropped until it
    /// is applied.
    pending: Cell<CropRect>,
    preset: Cell<CropAspectPreset>,
    portrait: Cell<bool>,
    /// Takes the pointer and draws the frame while the tool is open.
    overlay: gtk::DrawingArea,
    /// Texts and images; they would only obscure the frame.
    overlay_layer: gtk::DrawingArea,
    apply: gtk::Button,
    free: gtk::ToggleButton,
    landscape: gtk::ToggleButton,
}

impl CropWorkspace {
    /// `buttons` are Apply Crop, the Free shape and Landscape.
    fn new(
        changes: &EditChanges,
        zoom: &CanvasZoom,
        dimensions: &Rc<Cell<(i32, i32)>>,
        overlay: &gtk::DrawingArea,
        overlay_layer: &gtk::DrawingArea,
        (apply, free, landscape): (&gtk::Button, &gtk::ToggleButton, &gtk::ToggleButton),
    ) -> Self {
        let crop = Self(Rc::new(CropParts {
            changes: changes.clone(),
            zoom: zoom.clone(),
            dimensions: dimensions.clone(),
            pending: Cell::new(CropRect::default()),
            preset: Cell::new(CropAspectPreset::Free),
            portrait: Cell::new(false),
            overlay: overlay.clone(),
            overlay_layer: overlay_layer.clone(),
            apply: apply.clone(),
            free: free.clone(),
            landscape: landscape.clone(),
        }));
        configure_crop_overlay(&crop);
        let clicked = crop.clone();
        apply.connect_clicked(move |_| {
            if clicked.is_open() {
                clicked.apply();
            } else {
                clicked.start();
            }
        });
        crop
    }

    fn is_open(&self) -> bool {
        self.0.overlay.is_visible()
    }

    /// Show the frame, around the whole photo. It is drawn for Fit.
    fn start(&self) {
        let parts = &self.0;
        parts.zoom.show(Zoom::Fit);
        parts.pending.set(CropRect::default());
        parts.overlay_layer.set_visible(false);
        parts.overlay.set_visible(true);
        parts.overlay.queue_draw();
        parts.apply.set_label("Apply Crop");
        parts.apply.set_tooltip_text(Some(APPLY_CROP_HINT));
    }

    /// Crop to the frame, as one Undo step; the whole photo is no edit.
    fn apply(&self) {
        if !self.is_open() {
            return;
        }
        let parts = &self.0;
        let child = parts.pending.get();
        self.close();
        parts.overlay_layer.set_visible(true);
        parts.overlay_layer.set_can_target(false);
        parts.overlay_layer.set_cursor_from_name(None);
        parts.overlay_layer.queue_draw();
        parts.apply.set_label("Crop Again");
        parts.apply.set_tooltip_text(Some("Crop again"));
        if !child.is_full() {
            let size = self.photo_size();
            parts.changes.edit(EditChange::Value, |recipe| {
                super::model::remap_drawings_for_crop(&mut recipe.drawings, child, size);
                recipe.crop = recipe.crop.compose(child);
            });
        }
    }

    /// Drop the frame. False when the tool was not open.
    fn cancel(&self) -> bool {
        let open = self.is_open();
        self.close();
        open
    }

    fn close(&self) {
        self.0.pending.set(CropRect::default());
        self.0.overlay.set_visible(false);
    }

    /// A Free frame around the whole photo.
    fn clear_shape(&self) {
        let parts = &self.0;
        parts.free.set_active(true);
        parts.landscape.set_active(true);
        parts.preset.set(CropAspectPreset::Free);
        parts.portrait.set(false);
        parts.pending.set(CropRect::default());
        parts.overlay.queue_draw();
    }

    /// Put the tab back to its start, as one Undo step: no crop, Straighten
    /// or Perspective, and a Free frame around the whole photo, ready for the
    /// next crop. `source_size` is the photo's after its library rotation.
    fn reset(&self, source_size: (u32, u32)) {
        let parts = &self.0;
        let recipe = parts.changes.session().borrow().recipe.clone();
        let (crop, size) = (recipe.crop, self.photo_size());
        self.clear_shape();
        if !crop.is_full() || recipe.straighten != 0.0 || !recipe.perspective.is_neutral() {
            // Values: the sliders go back too.
            parts.changes.edit(EditChange::Values, |recipe| {
                super::model::remap_drawings_for_uncrop(&mut recipe.drawings, crop, size);
                recipe.crop = CropRect::default();
                super::render::change_upright(recipe, source_size, |recipe| {
                    recipe.straighten = 0.0;
                    recipe.perspective = Default::default();
                });
            });
        }
        self.start();
    }

    fn set_preset(&self, preset: CropAspectPreset) {
        self.0.preset.set(preset);
        self.reshape();
    }

    fn set_portrait(&self, portrait: bool) {
        self.0.portrait.set(portrait);
        self.reshape();
    }

    /// The largest centred frame of the chosen shape; after Apply Crop this
    /// is how the next crop starts.
    fn reshape(&self) {
        if !self.is_open() {
            self.start();
        }
        let (width, height) = self.0.dimensions.get();
        let frame = self
            .ratio()
            .map(|ratio| centered_crop_for_aspect(width, height, ratio));
        self.0.pending.set(frame.unwrap_or_default());
        self.0.overlay.queue_draw();
    }

    /// Width over height of the chosen shape; None for Free.
    fn ratio(&self) -> Option<f64> {
        let (width, height) = self.0.dimensions.get();
        self.0.preset.get().ratio(width, height, self.0.portrait.get())
    }

    fn photo_size(&self) -> (u32, u32) {
        let (width, height) = self.0.dimensions.get();
        (width.max(1) as u32, height.max(1) as u32)
    }
}

fn configure_crop_overlay(crop: &CropWorkspace) {
    let overlay = &crop.0.overlay;
    let preview_dimensions = crop.0.dimensions.clone();
    let drawn = crop.clone();
    let preview_for_draw = preview_dimensions.clone();
    overlay.set_draw_func(move |_, context, width, height| {
        let (image_width, image_height) = preview_for_draw.get();
        let (x, y, w, h) = contained_rect(
            width as f64,
            height as f64,
            image_width as f64,
            image_height as f64,
        );
        let crop = drawn.0.pending.get().normalized();
        let sx = x + crop.left as f64 * w;
        let sy = y + crop.top as f64 * h;
        let sw = (crop.right - crop.left) as f64 * w;
        let sh = (crop.bottom - crop.top) as f64 * h;

        context.set_source_rgba(0.0, 0.0, 0.0, 0.52);
        context.rectangle(x, y, w, (sy - y).max(0.0));
        context.rectangle(x, sy + sh, w, (y + h - sy - sh).max(0.0));
        context.rectangle(x, sy, (sx - x).max(0.0), sh);
        context.rectangle(sx + sw, sy, (x + w - sx - sw).max(0.0), sh);
        let _ = context.fill();
        context.set_source_rgba(1.0, 1.0, 1.0, 0.95);
        context.set_line_width(2.0);
        context.rectangle(sx, sy, sw, sh);
        let _ = context.stroke();
        context.set_line_width(1.0);
        context.set_source_rgba(1.0, 1.0, 1.0, 0.55);
        for third in [1.0 / 3.0, 2.0 / 3.0] {
            context.move_to(sx + sw * third, sy);
            context.line_to(sx + sw * third, sy + sh);
            context.move_to(sx, sy + sh * third);
            context.line_to(sx + sw, sy + sh * third);
        }
        let _ = context.stroke();
    });

    // A drag that starts inside the current selection moves it; any other
    // drag draws a new selection.
    let drag = gtk::GestureDrag::new();
    drag.set_button(1);
    let origin = Rc::new(Cell::new((0.0f64, 0.0f64)));
    let moving_from = Rc::new(Cell::new(None::<CropRect>));
    {
        let overlay = overlay.clone();
        let crop = crop.clone();
        let preview_dimensions = preview_dimensions.clone();
        let origin = origin.clone();
        let moving_from = moving_from.clone();
        drag.connect_drag_begin(move |_, x, y| {
            origin.set((x, y));
            let current = crop.0.pending.get().normalized();
            let inside = point_to_normalized(&overlay, preview_dimensions.get(), x, y)
                .is_some_and(|point| crop_selection_contains(current, point));
            moving_from.set(inside.then_some(current));
        });
    }
    {
        let overlay = overlay.clone();
        let crop = crop.clone();
        let preview_dimensions = preview_dimensions.clone();
        let origin = origin.clone();
        drag.connect_drag_update(move |_, dx, dy| {
            let (ox, oy) = origin.get();
            if let Some(start_rect) = moving_from.get() {
                let (_, _, width, height) = contained_rect(
                    overlay.width() as f64,
                    overlay.height() as f64,
                    preview_dimensions.get().0 as f64,
                    preview_dimensions.get().1 as f64,
                );
                if width > 0.0 && height > 0.0 {
                    crop.0.pending.set(move_crop_selection(start_rect, dx / width, dy / height));
                    overlay.queue_draw();
                }
                return;
            }
            let start = point_to_normalized(&overlay, preview_dimensions.get(), ox, oy);
            let current = point_to_normalized(&overlay, preview_dimensions.get(), ox + dx, oy + dy);
            let (Some((sx, sy)), Some((cx, cy))) = (start, current) else {
                return;
            };
            let (mut cx, mut cy) = (cx, cy);
            if let Some(target_ratio) = crop.ratio() {
                let (image_width, image_height) = preview_dimensions.get();
                if image_width > 0 && image_height > 0 && target_ratio > 0.0 {
                    // In normalized coordinates the required width/height
                    // ratio must account for the displayed image aspect.
                    let normalized_ratio = target_ratio * image_height as f64 / image_width as f64;
                    let sign_x = if cx >= sx { 1.0 } else { -1.0 };
                    let sign_y = if cy >= sy { 1.0 } else { -1.0 };
                    let mut width = (cx - sx).abs();
                    let mut height = (cy - sy).abs();
                    if width > 0.0 && height > 0.0 && normalized_ratio > 0.0 {
                        if width / height > normalized_ratio {
                            width = height * normalized_ratio;
                        } else {
                            height = width / normalized_ratio;
                        }
                        cx = (sx + sign_x * width).clamp(0.0, 1.0);
                        cy = (sy + sign_y * height).clamp(0.0, 1.0);
                    }
                }
            }
            crop.0.pending.set(
                CropRect {
                    left: sx.min(cx) as f32,
                    top: sy.min(cy) as f32,
                    right: sx.max(cx) as f32,
                    bottom: sy.max(cy) as f32,
                }
                .normalized(),
            );
            overlay.queue_draw();
        });
    }
    overlay.add_controller(drag);

    // Show a move cursor over a selection that can be dragged.
    let motion = gtk::EventControllerMotion::new();
    {
        let overlay = overlay.clone();
        let crop = crop.clone();
        motion.connect_motion(move |_, x, y| {
            let current = crop.0.pending.get().normalized();
            let inside = point_to_normalized(&overlay, preview_dimensions.get(), x, y)
                .is_some_and(|point| crop_selection_contains(current, point));
            overlay.set_cursor_from_name(Some(if inside { "move" } else { "crosshair" }));
        });
    }
    overlay.add_controller(motion);
}

/// Whether a normalized point lies inside a real (not full-photo) selection.
fn crop_selection_contains(rect: CropRect, (x, y): (f64, f64)) -> bool {
    !rect.is_full()
        && x >= f64::from(rect.left)
        && x <= f64::from(rect.right)
        && y >= f64::from(rect.top)
        && y <= f64::from(rect.bottom)
}

/// Shift a selection by a normalized delta, keeping its size and stopping
/// at the photo edges.
fn move_crop_selection(rect: CropRect, dx: f64, dy: f64) -> CropRect {
    let width = f64::from(rect.right - rect.left);
    let height = f64::from(rect.bottom - rect.top);
    let left = (f64::from(rect.left) + dx).clamp(0.0, (1.0 - width).max(0.0));
    let top = (f64::from(rect.top) + dy).clamp(0.0, (1.0 - height).max(0.0));
    CropRect {
        left: left as f32,
        top: top as f32,
        right: (left + width) as f32,
        bottom: (top + height) as f32,
    }
}

fn point_to_normalized(
    overlay: &gtk::DrawingArea,
    preview: (i32, i32),
    px: f64,
    py: f64,
) -> Option<(f64, f64)> {
    let (x, y, width, height) = contained_rect(
        overlay.width() as f64,
        overlay.height() as f64,
        preview.0 as f64,
        preview.1 as f64,
    );
    if width <= 0.0 || height <= 0.0 {
        return None;
    }
    Some((
        ((px - x) / width).clamp(0.0, 1.0),
        ((py - y) / height).clamp(0.0, 1.0),
    ))
}

fn contained_rect(
    container_w: f64,
    container_h: f64,
    image_w: f64,
    image_h: f64,
) -> (f64, f64, f64, f64) {
    if container_w <= 0.0 || container_h <= 0.0 || image_w <= 0.0 || image_h <= 0.0 {
        return (0.0, 0.0, container_w.max(0.0), container_h.max(0.0));
    }
    let scale = (container_w / image_w).min(container_h / image_h);
    let width = image_w * scale;
    let height = image_h * scale;
    (
        (container_w - width) * 0.5,
        (container_h - height) * 0.5,
        width,
        height,
    )
}
