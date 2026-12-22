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

/// An eyedropper that points with its tip: white with a thin dark edge, so it
/// shows on dark and light photos alike.
fn eyedropper_cursor() -> Option<gtk::gdk::Cursor> {
    const SIZE: i32 = 32;
    const TIP: (i32, i32) = (4, 28);
    let draw = || -> Result<gtk::cairo::ImageSurface, gtk::cairo::Error> {
        use std::f64::consts::{FRAC_PI_2, FRAC_PI_4, PI};
        let surface =
            gtk::cairo::ImageSurface::create(gtk::cairo::Format::ARgb32, SIZE, SIZE)?;
        let cr = gtk::cairo::Context::new(&surface)?;
        // Drawn upright on its tip, then leaned to the right.
        cr.translate(f64::from(TIP.0), f64::from(TIP.1));
        cr.rotate(FRAC_PI_4);
        cr.set_line_join(gtk::cairo::LineJoin::Round);
        // A rounded bar, centred on the dropper.
        let bar = |top: f64, width: f64, height: f64, radius: f64| {
            let (right, bottom) = (width / 2.0 - radius, top + height - radius);
            cr.new_sub_path();
            cr.arc(right, top + radius, radius, -FRAC_PI_2, 0.0);
            cr.arc(right, bottom, radius, 0.0, FRAC_PI_2);
            cr.arc(-right, bottom, radius, FRAC_PI_2, PI);
            cr.arc(-right, top + radius, radius, PI, PI + FRAC_PI_2);
            cr.close_path();
        };
        let body = || {
            cr.move_to(-2.6, -14.0);
            cr.line_to(2.6, -14.0);
            cr.line_to(2.6, -5.0);
            cr.line_to(0.9, -0.6);
            cr.curve_to(0.3, 0.2, -0.3, 0.2, -0.9, -0.6);
            cr.line_to(-2.6, -5.0);
            cr.close_path();
            bar(-16.6, 10.8, 3.4, 1.5);
            bar(-25.0, 6.8, 10.0, 3.4);
        };
        body();
        cr.set_source_rgba(0.0, 0.0, 0.0, 0.8);
        cr.set_line_width(2.2);
        cr.stroke()?;
        body();
        cr.set_source_rgb(1.0, 1.0, 1.0);
        cr.fill()?;
        // The glass.
        bar(-12.0, 2.2, 7.4, 1.1);
        cr.set_source_rgb(0.29, 0.31, 0.33);
        cr.fill()?;
        drop(cr);
        Ok(surface)
    };
    let fallback = gtk::gdk::Cursor::from_name("crosshair", None);
    let Ok(mut surface) = draw() else {
        return fallback;
    };
    let stride = surface.stride() as usize;
    let Ok(pixels) = surface.data().map(|data| glib::Bytes::from(&data[..])) else {
        return fallback;
    };
    let texture = gtk::gdk::MemoryTexture::new(
        SIZE,
        SIZE,
        gtk::gdk::MemoryFormat::B8g8r8a8Premultiplied,
        &pixels,
        stride,
    );
    Some(gtk::gdk::Cursor::from_texture(
        &texture,
        TIP.0,
        TIP.1,
        fallback.as_ref(),
    ))
}

/// Lets a panel ask for clicks on the photo. While one does, a click goes to
/// it instead of doing nothing, and a drag still pans.
#[derive(Clone)]
struct CanvasPick {
    /// Fills the canvas inside `scroll`; its cursor wins over the pan cursor.
    stage: gtk::Overlay,
    scroll: gtk::ScrolledWindow,
    picture: gtk::Picture,
    dimensions: Rc<Cell<(i32, i32)>>,
    picked: Rc<RefCell<Option<Rc<dyn Fn((f64, f64))>>>>,
}

impl CanvasPick {
    /// A press that moves less than this is a click.
    const CLICK: f64 = 6.0;

    fn is_on(&self) -> bool {
        self.picked.borrow().is_some()
    }

    /// Give clicks to `picked`, as a point from the photo's top left (`0..=1`),
    /// or stop.
    fn set(&self, picked: Option<Rc<dyn Fn((f64, f64))>>) {
        let cursor = picked.is_some().then(eyedropper_cursor).flatten();
        self.stage.set_cursor(cursor.as_ref());
        self.picked.replace(picked);
    }

    /// A press at `x`, `y` in the canvas's viewport ended after `dx`, `dy`.
    fn released(&self, (x, y): (f64, f64), dx: f64, dy: f64) {
        let Some(picked) = self.picked.borrow().clone() else {
            return;
        };
        let Some(bounds) = self.picture.compute_bounds(&self.scroll) else {
            return;
        };
        if dx.hypot(dy) >= Self::CLICK {
            return;
        }
        let (width, height) = self.dimensions.get();
        let (left, top, width, height) = fit_photo_rect(
            f64::from(bounds.width()),
            f64::from(bounds.height()),
            f64::from(width),
            f64::from(height),
        );
        let (left, top) = (left + f64::from(bounds.x()), top + f64::from(bounds.y()));
        // `bounds` already holds the scroll position.
        if let Some(at) = normalized_image_point(x, y, left, top, width, height, 0.0, 0.0) {
            picked(at);
        }
    }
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
    fn zoom_steps_start_from_the_current_view_and_pause_at_fit() {
        let fit = 0.2;
        let native = current_zoom(true, 0.0, fit);
        assert!((native - 5.0).abs() < 1e-9);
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

/// The zoom relative to Fit that shows the photo as it is now.
fn current_zoom(native_one_to_one: bool, canvas_zoom: f64, fit: f64) -> f64 {
    if native_one_to_one {
        1.0 / fit.max(f64::EPSILON)
    } else if canvas_zoom <= 0.0 {
        1.0
    } else {
        canvas_zoom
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
