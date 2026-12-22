//! The navigator (#307): while a photo is larger than its canvas, a small
//! preview of the whole photo shows which part is on screen; dragging its box
//! moves the view. Edit mode and the photo viewer share it.
//!
//! The owner gives it the picture ([`Navigator::set_image`]). Everything else
//! follows the canvas' scroll position.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use gtk4 as gtk;
use gtk4::glib;
use gtk4::prelude::*;

/// The preview fits in this; it keeps the photo's shape.
const MAX_SIZE: (f64, f64) = (180.0, 140.0);
const MARGIN: i32 = 18;
pub const CSS_CLASS: &str = "photo-navigator";

/// Where the canvas view lies along one axis, as `(start, length)` fractions
/// of the photo.
fn visible_part(value: f64, page: f64, upper: f64) -> (f64, f64) {
    if upper <= page + 1.0 || upper <= 0.0 {
        return (0.0, 1.0);
    }
    let length = page / upper;
    ((value / upper).clamp(0.0, 1.0 - length), length)
}

/// The box `(x, y, width, height)`, in fractions of the photo.
fn view_of(scroll: &gtk::ScrolledWindow) -> (f64, f64, f64, f64) {
    let part = |adjustment: gtk::Adjustment| {
        visible_part(
            adjustment.value(),
            adjustment.page_size(),
            adjustment.upper(),
        )
    };
    let (x, width) = part(scroll.hadjustment());
    let (y, height) = part(scroll.vadjustment());
    (x, y, width, height)
}

/// The navigator sits at the bottom right and steps to the top right when
/// the view reaches the photo's bottom right corner, so it never hides a part
/// of the photo for good.
fn sits_at_top(at_top: bool, (x, y, width, height): (f64, f64, f64, f64)) -> bool {
    const NEAR: f64 = 0.02;
    let right = x + width > 1.0 - NEAR;
    let bottom = y + height > 1.0 - NEAR;
    let top = y < NEAR;
    match (right, top, bottom) {
        (true, false, true) => true,
        (true, true, false) => false,
        _ => at_top,
    }
}

#[derive(Clone)]
pub struct Navigator(Rc<Inner>);

/// For handlers the navigator itself keeps.
pub struct WeakNavigator(std::rc::Weak<Inner>);

impl WeakNavigator {
    pub fn upgrade(&self) -> Option<Navigator> {
        self.0.upgrade().map(Navigator)
    }
}

struct Inner {
    widget: gtk::Overlay,
    /// Gives the size: a picture would ask for its own.
    size: gtk::Box,
    picture: gtk::Picture,
    frame: gtk::DrawingArea,
    scroll: glib::WeakRef<gtk::ScrolledWindow>,
    enabled: Cell<bool>,
    dragging: Cell<bool>,
    queued: Cell<bool>,
    on_wanted: RefCell<Option<Rc<dyn Fn()>>>,
    at_fit: RefCell<Option<Box<dyn Fn() -> bool>>>,
}

impl Navigator {
    /// Add a navigator for `scroll`'s view on top of `canvas`.
    pub fn new(canvas: &gtk::Overlay, scroll: &gtk::ScrolledWindow) -> Self {
        let picture = gtk::Picture::new();
        picture.set_content_fit(gtk::ContentFit::Fill);
        picture.set_can_shrink(true);
        let frame = gtk::DrawingArea::new();
        frame.set_cursor_from_name(Some("grab"));
        frame.set_tooltip_text(Some("Drag to move the view"));
        frame.update_property(&[gtk::accessible::Property::Label("Navigator")]);
        let size = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        let widget = gtk::Overlay::new();
        widget.add_css_class(CSS_CLASS);
        widget.set_overflow(gtk::Overflow::Hidden);
        widget.set_child(Some(&size));
        widget.add_overlay(&picture);
        widget.add_overlay(&frame);
        widget.set_halign(gtk::Align::End);
        widget.set_valign(gtk::Align::End);
        widget.set_margin_end(MARGIN);
        widget.set_margin_top(MARGIN);
        widget.set_margin_bottom(MARGIN);
        widget.set_visible(false);
        canvas.add_overlay(&widget);

        let navigator = Self(Rc::new(Inner {
            widget,
            size,
            picture,
            frame,
            scroll: scroll.downgrade(),
            enabled: Cell::new(true),
            dragging: Cell::new(false),
            queued: Cell::new(false),
            on_wanted: RefCell::new(None),
            at_fit: RefCell::new(None),
        }));
        navigator.connect_draw();
        navigator.connect_drag();
        for adjustment in [scroll.hadjustment(), scroll.vadjustment()] {
            let changed = navigator.clone();
            adjustment.connect_changed(move |_| changed.follow_soon());
            let moved = navigator.clone();
            adjustment.connect_value_changed(move |_| moved.follow_soon());
        }
        navigator
    }

    pub fn downgrade(&self) -> WeakNavigator {
        WeakNavigator(Rc::downgrade(&self.0))
    }

    /// Whether some of the photo is off screen and the navigator may show it.
    pub fn wanted(&self) -> bool {
        self.0.enabled.get()
            && !self
                .0
                .at_fit
                .borrow()
                .as_ref()
                .is_some_and(|at_fit| at_fit())
            && self.0.scroll.upgrade().is_some_and(|scroll| {
                let (_, _, width, height) = view_of(&scroll);
                width < 1.0 || height < 1.0
            })
    }

    /// `handler` runs while the navigator is [`wanted`](Self::wanted), each
    /// time the view moved: the moment to provide or refresh the image.
    pub fn connect_wanted(&self, handler: impl Fn() + 'static) {
        self.0.on_wanted.replace(Some(Rc::new(handler)));
    }

    /// `at_fit` says the photo is shown whole. A photo that follows its canvas
    /// a frame late is larger than it for that moment, which is no zoom.
    pub fn set_at_fit(&self, at_fit: impl Fn() -> bool + 'static) {
        self.0.at_fit.replace(Some(Box::new(at_fit)));
    }

    /// A disabled navigator stays hidden (Crop, Compare Mode).
    pub fn set_enabled(&self, enabled: bool) {
        self.0.enabled.set(enabled);
        self.follow();
    }

    /// The whole photo as it is shown now, in any size and shape.
    pub fn set_image(&self, image: Option<&image::RgbaImage>) {
        let inner = &self.0;
        if let Some(image) = image {
            let (width, height) = image.dimensions();
            let (w, h) = (width.max(1) as f64, height.max(1) as f64);
            let scale = (MAX_SIZE.0 / w).min(MAX_SIZE.1 / h);
            inner.size.set_size_request(
                (w * scale).round().max(24.0) as i32,
                (h * scale).round().max(24.0) as i32,
            );
            let texture = gtk::gdk::MemoryTexture::new(
                width as i32,
                height as i32,
                gtk::gdk::MemoryFormat::R8g8b8a8,
                &glib::Bytes::from(image.as_raw()),
                width as usize * 4,
            );
            inner.picture.set_paintable(Some(&texture));
        } else {
            inner.picture.set_paintable(gtk::gdk::Paintable::NONE);
        }
        self.show_if_wanted();
    }

    /// The scroll position can change while GTK lays the canvas out, when a
    /// widget must not be shown or moved: follow right after.
    fn follow_soon(&self) {
        if self.0.queued.replace(true) {
            return;
        }
        let navigator = self.clone();
        glib::idle_add_local_full(glib::Priority::HIGH_IDLE, move || {
            navigator.0.queued.set(false);
            navigator.follow();
            glib::ControlFlow::Break
        });
    }

    fn follow(&self) {
        if self.wanted() {
            let handler = self.0.on_wanted.borrow().clone();
            if let Some(handler) = handler {
                handler();
            }
        }
        self.show_if_wanted();
    }

    fn show_if_wanted(&self) {
        let inner = &self.0;
        let shown = self.wanted() && inner.picture.paintable().is_some();
        if inner.widget.is_visible() != shown {
            inner.widget.set_visible(shown);
        }
        if let Some(scroll) = inner.scroll.upgrade().filter(|_| shown) {
            if !inner.dragging.get() {
                let at_top = inner.widget.valign() == gtk::Align::Start;
                let top = sits_at_top(at_top, view_of(&scroll));
                if top != at_top {
                    inner.widget.set_valign(if top {
                        gtk::Align::Start
                    } else {
                        gtk::Align::End
                    });
                    // The canvas places its children: without this the move
                    // waits for its next layout.
                    if let Some(canvas) = inner.widget.parent() {
                        canvas.queue_allocate();
                    }
                }
            }
            inner.frame.queue_draw();
        }
    }

    /// Scroll so the view starts at `(x, y)`, in fractions of the photo.
    fn move_to(&self, x: f64, y: f64) {
        if let Some(scroll) = self.0.scroll.upgrade() {
            for (adjustment, start) in [(scroll.hadjustment(), x), (scroll.vadjustment(), y)] {
                let last = (adjustment.upper() - adjustment.page_size()).max(0.0);
                adjustment.set_value((start * adjustment.upper()).clamp(0.0, last));
            }
        }
    }

    fn connect_draw(&self) {
        let scroll = self.0.scroll.clone();
        self.0.frame.set_draw_func(move |_, cr, width, height| {
            let Some(scroll) = scroll.upgrade() else {
                return;
            };
            let (width, height) = (width as f64, height as f64);
            let (x, y, w, h) = view_of(&scroll);
            let (x, y, w, h) = (x * width, y * height, w * width, h * height);
            cr.set_fill_rule(gtk::cairo::FillRule::EvenOdd);
            cr.rectangle(0.0, 0.0, width, height);
            cr.rectangle(x, y, w, h);
            cr.set_source_rgba(0.0, 0.0, 0.0, 0.45);
            let _ = cr.fill();
            for (line, level) in [(3.0, 0.0), (1.5, 1.0)] {
                cr.rectangle(x + 1.0, y + 1.0, (w - 2.0).max(1.0), (h - 2.0).max(1.0));
                cr.set_line_width(line);
                cr.set_source_rgba(level, level, level, 0.4 + 0.6 * level);
                let _ = cr.stroke();
            }
        });
    }

    /// Press in the box to drag it; press elsewhere to centre it there first.
    fn connect_drag(&self) {
        let drag = gtk::GestureDrag::new();
        drag.set_button(1);
        let origin = Rc::new(Cell::new((0.0, 0.0)));
        {
            let inner = Rc::downgrade(&self.0);
            let origin = origin.clone();
            drag.connect_drag_begin(move |gesture, px, py| {
                let Some(navigator) = inner.upgrade().map(Self) else {
                    return;
                };
                let Some(scroll) = navigator.0.scroll.upgrade() else {
                    return;
                };
                gesture.set_state(gtk::EventSequenceState::Claimed);
                let area = &navigator.0.frame;
                area.set_cursor_from_name(Some("grabbing"));
                navigator.0.dragging.set(true);
                let px = px / area.width().max(1) as f64;
                let py = py / area.height().max(1) as f64;
                let (x, y, w, h) = view_of(&scroll);
                if !(x..=x + w).contains(&px) || !(y..=y + h).contains(&py) {
                    navigator.move_to(px - w / 2.0, py - h / 2.0);
                }
                let (x, y, ..) = view_of(&scroll);
                origin.set((x, y));
            });
        }
        {
            let inner = Rc::downgrade(&self.0);
            drag.connect_drag_update(move |_, dx, dy| {
                if let Some(navigator) = inner.upgrade().map(Self) {
                    let area = &navigator.0.frame;
                    let (x, y) = origin.get();
                    navigator.move_to(
                        x + dx / area.width().max(1) as f64,
                        y + dy / area.height().max(1) as f64,
                    );
                }
            });
        }
        let inner = Rc::downgrade(&self.0);
        drag.connect_drag_end(move |_, _, _| {
            if let Some(navigator) = inner.upgrade().map(Self) {
                navigator.0.frame.set_cursor_from_name(Some("grab"));
                navigator.0.dragging.set(false);
                navigator.follow();
            }
        });
        self.0.frame.add_controller(drag);
    }
}

/// A small copy of `texture` for [`Navigator::set_image`]. Reads every pixel:
/// call it off the GTK thread.
pub fn small_copy(texture: &gtk::gdk::Texture) -> Option<image::RgbaImage> {
    const LONG_EDGE: u32 = 400;
    let (width, height) = (texture.width() as u32, texture.height() as u32);
    let mut downloader = gtk::gdk::TextureDownloader::new(texture);
    downloader.set_format(gtk::gdk::MemoryFormat::R8g8b8a8);
    let (bytes, stride) = downloader.download_bytes();
    if stride != width as usize * 4 {
        return None;
    }
    let full = image::ImageBuffer::<image::Rgba<u8>, &[u8]>::from_raw(width, height, &bytes)?;
    let scale = (LONG_EDGE as f64 / width.max(height).max(1) as f64).min(1.0);
    let part = |length: u32| ((length as f64 * scale).round() as u32).max(1);
    Some(image::imageops::thumbnail(&full, part(width), part(height)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_box_is_the_visible_part_of_the_photo() {
        assert_eq!(visible_part(0.0, 800.0, 800.0), (0.0, 1.0), "Fit");
        assert_eq!(visible_part(1000.0, 500.0, 4000.0), (0.25, 0.125));
        assert_eq!(visible_part(9000.0, 1000.0, 4000.0), (0.75, 0.25));
    }

    #[test]
    fn it_leaves_the_corner_it_would_hide_and_comes_back() {
        assert!(!sits_at_top(false, (0.4, 0.4, 0.2, 0.2)));
        assert!(sits_at_top(false, (0.8, 0.8, 0.2, 0.2)));
        assert!(sits_at_top(true, (0.4, 0.4, 0.2, 0.2)), "stays");
        assert!(!sits_at_top(true, (0.8, 0.0, 0.2, 0.2)));
        assert!(!sits_at_top(false, (0.8, 0.0, 0.2, 1.0)), "full height");
    }
}
