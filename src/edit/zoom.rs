#[derive(Clone, Copy)]
enum OneToOneAnchor {
    Cursor {
        normalized_x: f64,
        normalized_y: f64,
        pointer_x: f64,
        pointer_y: f64,
    },
    Center,
}

/// Scale from GTK widget units to physical display pixels. Prefer the
/// fractional surface scale; an unrealized widget has no surface yet, so use
/// GTK's integer widget scale as a fallback.
fn widget_device_scale(widget: &gtk::Widget) -> f64 {
    widget
        .root()
        .and_then(|root| root.surface())
        .map(|surface| surface.scale())
        .filter(|scale| scale.is_finite() && *scale > 0.0)
        .unwrap_or_else(|| widget.scale_factor().max(1) as f64)
}

fn logical_scale_for_physical(physical_scale: f64, device_scale: f64) -> f64 {
    physical_scale.max(0.0) / device_scale.max(f64::EPSILON)
}

fn logical_canvas_size(
    dimensions: (i32, i32),
    physical_scale: f64,
    device_scale: f64,
) -> (f64, f64) {
    let logical_scale = logical_scale_for_physical(physical_scale, device_scale);
    (
        dimensions.0.max(1) as f64 * logical_scale,
        dimensions.1.max(1) as f64 * logical_scale,
    )
}

fn rounded_canvas_size(size: (f64, f64)) -> (i32, i32) {
    (size.0.round().max(1.0) as i32, size.1.round().max(1.0) as i32)
}

fn fit_zoom_for_canvas(scroll: &gtk::ScrolledWindow, dimensions: (i32, i32)) -> f64 {
    let device_scale = widget_device_scale(scroll.upcast_ref());
    fit_zoom_for_viewport((scroll.width(), scroll.height()), device_scale, dimensions)
}

fn fit_zoom_for_viewport(viewport: (i32, i32), device_scale: f64, dimensions: (i32, i32)) -> f64 {
    let source_w = dimensions.0.max(1) as f64;
    let source_h = dimensions.1.max(1) as f64;
    // Leave a small breathing margin so the first + click visibly enlarges
    // the photo instead of jumping straight from Fit to native 100%.
    let viewport_w = (viewport.0 - 24).max(1) as f64;
    let viewport_h = (viewport.1 - 24).max(1) as f64;
    ((viewport_w * device_scale) / source_w)
        .min((viewport_h * device_scale) / source_h)
        .min(1.0)
        .max(0.01)
}

fn canvas_size_for_zoom(
    scroll: &gtk::ScrolledWindow,
    dimensions: (i32, i32),
    zoom: f64,
) -> (f64, f64) {
    let fit = fit_zoom_for_canvas(scroll, dimensions);
    let effective_zoom = (fit * zoom).clamp(0.01, 8.0);
    logical_canvas_size(
        dimensions,
        effective_zoom,
        widget_device_scale(scroll.upcast_ref()),
    )
}

fn native_canvas_size(scroll: &gtk::ScrolledWindow, dimensions: (i32, i32)) -> (i32, i32) {
    rounded_canvas_size(logical_canvas_size(
        dimensions,
        1.0,
        widget_device_scale(scroll.upcast_ref()),
    ))
}

fn anchored_scroll_target(
    current_scroll: f64,
    pointer: f64,
    viewport: f64,
    old_content: f64,
    new_content: f64,
) -> f64 {
    let old_content = old_content.max(1.0);
    let new_content = new_content.max(1.0);
    let old_padding = ((viewport - old_content) * 0.5).max(0.0);
    let new_padding = ((viewport - new_content) * 0.5).max(0.0);
    let image_position = (current_scroll + pointer - old_padding).clamp(0.0, old_content);
    let normalized = image_position / old_content;
    normalized * new_content + new_padding - pointer
}

#[cfg(test)]
fn pointer_over_content(pointer: f64, viewport: f64, content: f64) -> bool {
    if !pointer.is_finite() || !viewport.is_finite() || !content.is_finite() {
        return false;
    }
    let padding = ((viewport - content) * 0.5).max(0.0);
    let visible_end = if content >= viewport {
        viewport
    } else {
        padding + content
    };
    pointer >= padding && pointer <= visible_end
}

fn fit_photo_rect(
    container_w: f64,
    container_h: f64,
    image_w: f64,
    image_h: f64,
) -> (f64, f64, f64, f64) {
    contained_rect(container_w, container_h, image_w, image_h)
}

fn normalized_image_point(
    pointer_x: f64,
    pointer_y: f64,
    photo_x: f64,
    photo_y: f64,
    photo_width: f64,
    photo_height: f64,
    h_scroll: f64,
    v_scroll: f64,
) -> Option<(f64, f64)> {
    if !pointer_x.is_finite()
        || !pointer_y.is_finite()
        || photo_width <= 0.0
        || photo_height <= 0.0
        || pointer_x < photo_x
        || pointer_y < photo_y
        || pointer_x > photo_x + photo_width
        || pointer_y > photo_y + photo_height
    {
        return None;
    }
    Some((
        ((h_scroll + pointer_x - photo_x) / photo_width).clamp(0.0, 1.0),
        ((v_scroll + pointer_y - photo_y) / photo_height).clamp(0.0, 1.0),
    ))
}

fn normalized_scroll_target(
    normalized: f64,
    pointer: f64,
    viewport: f64,
    native_content: f64,
) -> f64 {
    let padding = ((viewport - native_content) * 0.5).max(0.0);
    normalized.clamp(0.0, 1.0) * native_content + padding - pointer
}

fn one_to_one_scroll_target(
    current_scroll: f64,
    pointer: f64,
    viewport: f64,
    old_content: f64,
    native_content: f64,
    anchor_cursor: bool,
) -> f64 {
    if anchor_cursor {
        anchored_scroll_target(
            current_scroll,
            pointer,
            viewport,
            old_content,
            native_content,
        )
    } else {
        ((native_content - viewport) * 0.5).max(0.0)
    }
}

/// Only the FIRST entrance to 1:1 or an actual change of native geometry may
/// move the scroll offsets; tone/colour/filter updates only replace pixels.
fn native_preview_needs_reanchor(
    old_dimensions: (i32, i32),
    display_dimensions: (i32, i32),
    entering_with_anchor: bool,
) -> bool {
    entering_with_anchor || old_dimensions != display_dimensions
}

#[cfg(test)]
mod native_preview_geometry_tests {
    use super::*;

    #[test]
    fn a_new_size_scrolls_to_the_named_point_or_keeps_the_centre() {
        // The point Ctrl+wheel named for this content size.
        assert_eq!(scroll_for_size(Some((2000.0, 300.0)), 0.5, 800.0, 2000.0), 300.0);
        // Meant for another size: keep the middle of the view.
        assert_eq!(scroll_for_size(Some((2500.0, 300.0)), 0.5, 800.0, 2000.0), 600.0);
        assert_eq!(scroll_for_size(None, 0.9, 800.0, 2000.0), 1200.0);
        // A photo that fits has nothing to scroll.
        assert_eq!(scroll_for_size(Some((500.0, -150.0)), 0.5, 800.0, 800.0), 0.0);
    }

    #[test]
    fn a_zoom_names_the_scale_it_shows() {
        // (zoom, times Fit, times the photo's own pixels) where Fit is 20%.
        for (zoom, of_fit, scale) in [
            (Zoom::Fit, 1.0, 0.0),
            (Zoom::OfFit(3.0), 3.0, 0.6),
            (Zoom::Native, 5.0, 1.0),
        ] {
            assert!((zoom.of_fit(0.2) - of_fit).abs() < 1e-9, "{zoom:?}");
            assert!((zoom.scale(0.2) - scale).abs() < 1e-9, "{zoom:?}");
        }
        assert_eq!(Zoom::at_scale(0.0, 0.2), Zoom::Fit);
        assert_eq!(Zoom::at_scale(0.2, 0.2), Zoom::Fit);
        assert_eq!(Zoom::at_scale(0.5, 0.25), Zoom::OfFit(2.0));
        assert_eq!(Zoom::at_scale(9.0, 0.1), Zoom::OfFit(20.0), "200% at most");
    }

    #[test]
    fn zoom_steps_start_from_the_current_view_and_pause_at_fit() {
        let fit = 0.2;
        let native = Zoom::Native.of_fit(fit);
        assert!(stepped_zoom(native, true, fit) > native, "in from 1:1");
        assert!((stepped_zoom(native, false, fit) - native / 1.15).abs() < 1e-9);
        assert_eq!(stepped_zoom(1.1, false, fit), 1.0);
        assert!(stepped_zoom(1.0, false, fit) < 1.0);
        assert_eq!(stepped_zoom(100.0, true, 0.1), 20.0);
    }

    #[test]
    fn native_refinement_does_not_recenter_unchanged_image() {
        let native = (4000, 3000);
        assert!(!native_preview_needs_reanchor(native, native, false));
    }

    #[test]
    fn first_one_to_one_and_real_geometry_changes_still_reanchor() {
        assert!(native_preview_needs_reanchor((1800, 1400), (4000, 3000), true));
        assert!(native_preview_needs_reanchor((4000, 3000), (3600, 2800), false));
    }

    #[test]
    fn native_canvas_maps_source_pixels_to_device_pixels_at_integer_and_fractional_scales() {
        assert_eq!(logical_canvas_size((6016, 4016), 1.0, 1.0), (6016.0, 4016.0));
        assert_eq!(logical_canvas_size((6016, 4016), 1.0, 2.0), (3008.0, 2008.0));
        assert_eq!(logical_canvas_size((6000, 4000), 1.0, 1.5), (4000.0, 4000.0 / 1.5));
        assert_eq!(logical_scale_for_physical(1.0, 2.0) * 2.0, 1.0);
        assert_eq!(logical_scale_for_physical(1.0, 1.5) * 1.5, 1.0);
    }

    #[test]
    fn fit_and_manual_zoom_use_physical_source_scale_but_logical_canvas_geometry() {
        let fit_physical = (800.0_f64 * 2.0 / 6000.0).min(600.0 * 2.0 / 4000.0);
        let fit_canvas = logical_canvas_size((6000, 4000), fit_physical, 2.0);
        assert_eq!(fit_canvas, (800.0, 800.0 * 2.0 / 3.0));

        let manual_physical = fit_physical * 2.0;
        let manual_canvas = logical_canvas_size((6000, 4000), manual_physical, 2.0);
        assert_eq!(manual_canvas, (1600.0, 1600.0 * 2.0 / 3.0));
    }

    #[test]
    fn normalized_cursor_anchor_survives_logical_canvas_resizing() {
        let normalized = (0.37, 0.62);
        let viewport = (900.0, 700.0);
        let pointer = (247.0, 381.0);
        for device_scale in [1.0, 2.0, 1.5, 1.75] {
            let logical = rounded_canvas_size(logical_canvas_size(
                (6016, 4016),
                1.0,
                device_scale,
            ));
            let target_x = normalized_scroll_target(
                normalized.0,
                pointer.0,
                viewport.0,
                logical.0 as f64,
            );
            let target_y = normalized_scroll_target(
                normalized.1,
                pointer.1,
                viewport.1,
                logical.1 as f64,
            );
            let padding_x = ((viewport.0 - logical.0 as f64) * 0.5).max(0.0);
            let padding_y = ((viewport.1 - logical.1 as f64) * 0.5).max(0.0);
            let restored_x = (target_x + pointer.0 - padding_x) / logical.0 as f64;
            let restored_y = (target_y + pointer.1 - padding_y) / logical.1 as f64;
            assert!((restored_x - normalized.0).abs() < 1e-12);
            assert!((restored_y - normalized.1).abs() < 1e-12);
        }
    }
}

/// The middle of the view as a fraction of the photo.
fn view_centre(value: f64, page: f64, upper: f64) -> f64 {
    if upper <= page || upper <= 0.0 {
        0.5
    } else {
        (value + page * 0.5) / upper
    }
}

/// One scroll direction of the canvas. It keeps what is in the middle of the
/// view there when the photo or the canvas changes size (zoom slider, +/-,
/// window resize), or the point Ctrl+wheel names.
#[derive(Clone)]
struct CanvasAxis {
    adjustment: gtk::Adjustment,
    centre: Rc<Cell<f64>>,
    /// Where the next layout should scroll to instead of keeping the centre:
    /// `(content size it is meant for, scroll value)`.
    pending: Rc<Cell<Option<(f64, f64)>>>,
}

impl CanvasAxis {
    fn new(adjustment: &gtk::Adjustment) -> Self {
        let centre_of = |a: &gtk::Adjustment| view_centre(a.value(), a.page_size(), a.upper());
        let axis = Self {
            adjustment: adjustment.clone(),
            centre: Rc::new(Cell::new(0.5)),
            pending: Rc::default(),
        };
        let centre = axis.centre.clone();
        adjustment.connect_value_changed(move |adjustment| centre.set(centre_of(adjustment)));
        let (centre, pending) = (axis.centre.clone(), axis.pending.clone());
        adjustment.connect_changed(move |adjustment| {
            let (page, upper) = (adjustment.page_size(), adjustment.upper());
            let value = scroll_for_size(pending.take(), centre.get(), page, upper);
            adjustment.set_value(value);
            centre.set(centre_of(adjustment));
        });
        axis
    }

    /// Scroll for a photo of `content` pixels now and return the value. GTK's
    /// layout would change the range only after it has placed the photo at the
    /// old value, so a zoom must settle the scroll before the layout: the
    /// photo, the GPU canvas and the layers over it then share one value.
    fn settle(&self, content: i32) -> f64 {
        let upper = f64::from(content).max(self.adjustment.page_size());
        if (upper - self.adjustment.upper()).abs() >= 0.5 {
            // The `changed` handler above sets the value.
            self.adjustment.set_upper(upper);
        }
        self.adjustment.value()
    }
}

fn scroll_for_size(pending: Option<(f64, f64)>, centre: f64, page: f64, upper: f64) -> f64 {
    let target = match pending {
        Some((content, value)) if (content.max(page) - upper).abs() <= 2.0 => value,
        _ => centre * upper - page * 0.5,
    };
    target.clamp(0.0, (upper - page).max(0.0))
}

/// One zoom step (+/-, Ctrl+wheel) from `current`, both relative to Fit.
/// Steps are proportional, so each looks the same size at any zoom, and stop
/// at Fit on the way past it.
fn stepped_zoom(current: f64, zoom_in: bool, fit: f64) -> f64 {
    const STEP: f64 = 1.15;
    let next = if zoom_in {
        current * STEP
    } else {
        current / STEP
    };
    let next = if (current - 1.0) * (next - 1.0) < 0.0 && (current - 1.0).abs() > 0.001 {
        1.0
    } else {
        next
    };
    // At least 200% of the photo's own pixels, however small Fit is.
    next.clamp(0.25, (2.0 / fit.max(f64::EPSILON)).max(8.0))
}

/// How large the photo lies on the canvas.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Zoom {
    Fit,
    /// This many times the size it has at Fit.
    OfFit(f64),
    /// 1:1, a photo pixel on a screen pixel.
    Native,
}

impl Zoom {
    /// The zoom that shows the photo at `scale` of its own pixels.
    fn at_scale(scale: f64, fit: f64) -> Self {
        if scale <= fit * 1.001 {
            Self::Fit
        } else {
            Self::OfFit(scale.min(2.0) / fit.max(f64::EPSILON))
        }
    }

    fn of_fit(self, fit: f64) -> f64 {
        match self {
            Self::Fit => 1.0,
            Self::OfFit(times) => times,
            Self::Native => 1.0 / fit.max(f64::EPSILON),
        }
    }

    /// The part of the photo's own pixels it shows, as the zoom slider takes
    /// it: 0.0 is Fit, 1.0 is 1:1.
    fn scale(self, fit: f64) -> f64 {
        match self {
            Self::Fit => 0.0,
            Self::OfFit(times) => fit * times,
            Self::Native => 1.0,
        }
    }
}

/// The zoom of the editor's canvas. Every change of it goes through here:
/// it lays the photo out, and tells the 1:1 button and the zoom slider.
/// Clones share it.
#[derive(Clone)]
struct CanvasZoom(Rc<CanvasZoomInner>);

struct CanvasZoomInner {
    zoom: Cell<Zoom>,
    picture: gtk::Picture,
    scroll: gtk::ScrolledWindow,
    /// The size of the photo as shown (cropped and turned), in its pixels.
    dimensions: Rc<Cell<(i32, i32)>>,
    axis_h: CanvasAxis,
    axis_v: CanvasAxis,
    /// The point 1:1 was asked for, until its frame is laid out.
    anchor: Cell<Option<OneToOneAnchor>>,
    /// Drawn over the photo at its size.
    draw_layer: gtk::DrawingArea,
    on_one_to_one: RefCell<Option<Box<dyn Fn(bool)>>>,
    on_zoom: RefCell<Option<Box<dyn Fn(f64, f64)>>>,
}

impl CanvasZoom {
    fn new(
        picture: &gtk::Picture,
        scroll: &gtk::ScrolledWindow,
        draw_layer: &gtk::DrawingArea,
        dimensions: Rc<Cell<(i32, i32)>>,
    ) -> Self {
        Self(Rc::new(CanvasZoomInner {
            zoom: Cell::new(Zoom::Fit),
            picture: picture.clone(),
            scroll: scroll.clone(),
            dimensions,
            axis_h: CanvasAxis::new(&scroll.hadjustment()),
            axis_v: CanvasAxis::new(&scroll.vadjustment()),
            anchor: Cell::new(None),
            draw_layer: draw_layer.clone(),
            on_one_to_one: RefCell::default(),
            on_zoom: RefCell::default(),
        }))
    }

    fn get(&self) -> Zoom {
        self.0.zoom.get()
    }

    fn is_native(&self) -> bool {
        self.get() == Zoom::Native
    }

    fn fit_scale(&self) -> f64 {
        fit_zoom_for_canvas(&self.0.scroll, self.0.dimensions.get())
    }

    /// See [`Zoom::scale`].
    fn scale(&self) -> f64 {
        self.get().scale(self.fit_scale())
    }

    /// `told(on)` hears when the canvas leaves 1:1 by itself.
    fn on_one_to_one(&self, told: impl Fn(bool) + 'static) {
        self.0.on_one_to_one.replace(Some(Box::new(told)));
    }

    /// `told(scale, fit_scale)` hears every zoom, see [`Zoom::scale`].
    fn on_zoom(&self, told: impl Fn(f64, f64) + 'static) {
        self.0.on_zoom.replace(Some(Box::new(told)));
    }

    fn tell(&self) {
        if let Some(told) = self.0.on_zoom.borrow().as_ref() {
            told(self.scale(), self.fit_scale());
        }
    }

    fn show(&self, zoom: Zoom) {
        debug_assert!(zoom != Zoom::Native, "1:1 needs a frame: show_native");
        self.0.anchor.set(None);
        // The 1:1 button may answer by asking for Fit: before the new zoom.
        if self.0.zoom.replace(Zoom::Fit) == Zoom::Native {
            if let Some(told) = self.0.on_one_to_one.borrow().as_ref() {
                told(false);
            }
        }
        self.0.zoom.set(zoom);
        self.lay_out();
        self.0.draw_layer.queue_draw();
        self.tell();
    }

    fn show_scale(&self, scale: f64) {
        self.show(Zoom::at_scale(scale, self.fit_scale()));
    }

    /// Fit, scrolled to its start.
    fn reset(&self) {
        self.show(Zoom::Fit);
        for adjustment in [self.0.scroll.hadjustment(), self.0.scroll.vadjustment()] {
            adjustment.set_value(adjustment.lower());
        }
    }

    /// 1:1 with the photo's point under `pointer` kept there, or its middle
    /// in the middle. The caller asks for the native frame, which
    /// [`Self::frame_changed`] then lays out.
    fn show_native(&self, pointer: (f64, f64)) {
        let (view_w, view_h) = self.view_size();
        let (x, y, w, h) = self.photo_rect(view_w, view_h);
        let (pointer_x, pointer_y) = pointer;
        let point = normalized_image_point(
            pointer_x,
            pointer_y,
            x.max(0.0),
            y.max(0.0),
            w,
            h,
            (-x).max(0.0),
            (-y).max(0.0),
        );
        let anchor = match point {
            Some((normalized_x, normalized_y)) => OneToOneAnchor::Cursor {
                normalized_x,
                normalized_y,
                pointer_x,
                pointer_y,
            },
            None => OneToOneAnchor::Center,
        };
        self.0.anchor.set(Some(anchor));
        self.0.zoom.set(Zoom::Native);
        if std::env::var_os("PICASA_TRACE").is_some() {
            eprintln!(
                "PIC_EDIT_1TO1 state enabled=true anchor_cursor={} dims={:?}",
                matches!(anchor, OneToOneAnchor::Cursor { .. }),
                self.0.dimensions.get(),
            );
        }
        self.tell();
    }

    /// One step of Ctrl+wheel. The photo's point under `pointer` stays there.
    fn step(&self, zoom_in: bool, pointer: (f64, f64)) {
        let inner = &self.0;
        let (old_w, old_h) = self.content_size();
        // An earlier step may still wait for its layout.
        let (old_x, old_y) = self.settle_scroll();
        let fit = self.fit_scale();
        self.show(Zoom::OfFit(stepped_zoom(self.get().of_fit(fit), zoom_in, fit)));
        if !(pointer.0.is_finite() && pointer.1.is_finite()) {
            return;
        }
        let (view_w, view_h) = self.view_size();
        let (new_w, new_h) = self.content_size();
        let target_h = anchored_scroll_target(old_x, pointer.0, view_w, old_w, new_w);
        let target_v = anchored_scroll_target(old_y, pointer.1, view_h, old_h, new_h);
        inner.axis_h.pending.set(Some((new_w, target_h)));
        inner.axis_v.pending.set(Some((new_h, target_v)));
    }

    /// The canvas was `before` large. The zoom is a multiple of Fit, and Fit
    /// follows the canvas (side by side, the window, the tool panel): keep
    /// the photo's magnification, not the multiple.
    fn view_resized(&self, before: (i32, i32)) {
        if let Zoom::OfFit(times) = self.get() {
            let device_scale = widget_device_scale(self.0.scroll.upcast_ref());
            let old_fit = fit_zoom_for_viewport(before, device_scale, self.0.dimensions.get());
            self.0
                .zoom
                .set(Zoom::OfFit(times * old_fit / self.fit_scale()));
            self.tell();
        }
    }

    /// The screen's scale changed: the same photo pixels take another size.
    fn screen_rescaled(&self) {
        let (picture, scroll) = (&self.0.picture, &self.0.scroll);
        match self.get() {
            Zoom::Fit => {}
            Zoom::OfFit(_) => self.lay_out(),
            Zoom::Native => {
                // Preserve the image point at the viewport centre while the
                // source-pixel canvas changes logical dimensions.
                let hadj = scroll.hadjustment();
                let vadj = scroll.vadjustment();
                let pointer_x = hadj.page_size() * 0.5;
                let pointer_y = vadj.page_size() * 0.5;
                let old_width = picture.width().max(1) as f64;
                let old_height = picture.height().max(1) as f64;
                let old_pad_x = ((hadj.page_size() - old_width) * 0.5).max(0.0);
                let old_pad_y = ((vadj.page_size() - old_height) * 0.5).max(0.0);
                self.lay_out_native(Some(OneToOneAnchor::Cursor {
                    normalized_x: ((hadj.value() + pointer_x - old_pad_x) / old_width)
                        .clamp(0.0, 1.0),
                    normalized_y: ((vadj.value() + pointer_y - old_pad_y) / old_height)
                        .clamp(0.0, 1.0),
                    pointer_x,
                    pointer_y,
                }));
            }
        }
    }

    /// A frame is on the canvas; the photo's size was `old_dimensions`. An
    /// edit that keeps the size keeps the place too.
    fn frame_changed(&self, old_dimensions: (i32, i32)) {
        let dimensions = self.0.dimensions.get();
        if self.is_native() {
            let anchor = self.0.anchor.take();
            if native_preview_needs_reanchor(old_dimensions, dimensions, anchor.is_some()) {
                self.lay_out_native(anchor);
            }
        } else if old_dimensions != dimensions {
            self.lay_out();
            // Fit is another scale now, and so is a multiple of it.
            self.tell();
        }
    }

    fn lay_out(&self) {
        let times = match self.get() {
            Zoom::OfFit(times) => times,
            Zoom::Fit | Zoom::Native => 0.0,
        };
        apply_canvas_zoom(
            &self.0.picture,
            &self.0.scroll,
            self.0.dimensions.get(),
            times,
        );
    }

    fn lay_out_native(&self, anchor: Option<OneToOneAnchor>) {
        let zoom = self.clone();
        apply_native_preview_layout(
            &self.0.picture,
            &self.0.scroll,
            self.0.dimensions.get(),
            anchor,
            move || zoom.is_native(),
        );
    }

    /// The scroll position the photo's size has now, before GTK's layout.
    fn settle_scroll(&self) -> (f64, f64) {
        (
            self.0.axis_h.settle(self.0.picture.width_request()),
            self.0.axis_v.settle(self.0.picture.height_request()),
        )
    }

    /// The cursor of the canvas while nothing is dragged.
    fn show_cursor(&self) {
        let pans = self.is_native() || matches!(self.get(), Zoom::OfFit(times) if times > 1.0);
        self.0
            .scroll
            .set_cursor_from_name(pans.then_some("grab"));
    }

    fn view_size(&self) -> (f64, f64) {
        let scroll = &self.0.scroll;
        (scroll.width().max(1) as f64, scroll.height().max(1) as f64)
    }

    /// The photo's size on the canvas in GTK units; at Fit with the margin
    /// the first zoom step starts from.
    fn content_size(&self) -> (f64, f64) {
        let (scroll, dimensions) = (&self.0.scroll, self.0.dimensions.get());
        match self.get() {
            Zoom::Fit => canvas_size_for_zoom(scroll, dimensions, 1.0),
            Zoom::OfFit(times) => canvas_size_for_zoom(scroll, dimensions, times),
            Zoom::Native => {
                let (width, height) = native_canvas_size(scroll, dimensions);
                (width as f64, height as f64)
            }
        }
    }

    /// Where the photo lies on a layer over the canvas of this size.
    fn photo_rect(&self, layer_w: f64, layer_h: f64) -> (f64, f64, f64, f64) {
        let content = (self.get() != Zoom::Fit).then(|| self.content_size());
        let scroll = &self.0.scroll;
        overlay_display_rect(
            (layer_w, layer_h),
            self.0.dimensions.get(),
            content,
            (scroll.hadjustment().value(), scroll.vadjustment().value()),
        )
    }
}

fn apply_canvas_zoom(
    picture: &gtk::Picture,
    scroll: &gtk::ScrolledWindow,
    dimensions: (i32, i32),
    zoom: f64,
) {
    if zoom <= 0.0 {
        picture.set_can_shrink(true);
        picture.set_hexpand(true);
        picture.set_vexpand(true);
        picture.set_halign(gtk::Align::Fill);
        picture.set_valign(gtk::Align::Fill);
        picture.set_size_request(1, 1);
        scroll.set_cursor_from_name(None);
        // The layout scrolls to 0: a fitted photo has nothing to scroll.
        // Doing it here would lose the view's centre when 1:1 passes
        // through Fit on its way to another zoom.
        return;
    }
    // Positive zoom values are multipliers of the current Fit scale.
    let (width, height) = canvas_size_for_zoom(scroll, dimensions, zoom);
    let width = width.round() as i32;
    let height = height.round() as i32;
    // Keep shrinking enabled: disabling it makes GtkPicture insist on the
    // paintable's intrinsic size and defeats incremental size requests.
    picture.set_can_shrink(true);
    picture.set_hexpand(false);
    picture.set_vexpand(false);
    picture.set_halign(gtk::Align::Center);
    picture.set_valign(gtk::Align::Center);
    picture.set_size_request(width, height);
    scroll.set_cursor_from_name(if zoom > 1.0 { Some("grab") } else { None });
    picture.queue_resize();
}

fn apply_canvas_one_to_one(
    picture: &gtk::Picture,
    scroll: &gtk::ScrolledWindow,
    dimensions: (i32, i32),
) {
    let (width, height) = native_canvas_size(scroll, dimensions);
    picture.set_can_shrink(true);
    picture.set_hexpand(false);
    picture.set_vexpand(false);
    picture.set_halign(gtk::Align::Center);
    picture.set_valign(gtk::Align::Center);
    picture.set_size_request(width, height);
    scroll.set_cursor_from_name(Some("grab"));
    picture.queue_resize();
}
