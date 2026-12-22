//! **Colour loupe**: the ring round the pointer while a colour is picked from
//! the photo. The ring is filled with the colour under the pointer and a tag
//! names what a click chooses. The photo stays free inside the ring.
//!
//! Drawn with GSK nodes on a layer over the canvas, not as a pointer bitmap,
//! so it is sharp at every display scale and moves without a new layout.

use gtk4 as gtk;
use gtk4::glib;
use gtk4::prelude::*;
use std::cell::{Cell, RefCell};

/// Radius of the ring's outer edge, and the widths of its white rims and of
/// the colour between them.
const RADIUS: f32 = 34.0;
const RIM: f32 = 2.0;
const BAND: f32 = 9.0;
/// Between the ring and its tag.
const GAP: f32 = 9.0;
const TAG_HEIGHT: f32 = 26.0;
const TAG_PADDING: f32 = 10.0;
const ICON: f32 = 14.0;

fn grey(level: f32, alpha: f32) -> gtk::gdk::RGBA {
    gtk::gdk::RGBA::new(level, level, level, alpha)
}

fn circle((x, y): (f32, f32), radius: f32) -> gtk::gsk::RoundedRect {
    let side = radius * 2.0;
    let rect = gtk::graphene::Rect::new(x - radius, y - radius, side, side);
    gtk::gsk::RoundedRect::from_rect(rect, radius)
}

/// Top left of the tag: under the ring, or above it where the canvas ends,
/// and never past the canvas's sides.
fn tag_place((x, y): (f32, f32), width: f32, canvas: (f32, f32)) -> (f32, f32) {
    let below = y + RADIUS + GAP;
    let top = if below + TAG_HEIGHT > canvas.1 {
        y - RADIUS - GAP - TAG_HEIGHT
    } else {
        below
    };
    let left = (x - width / 2.0).min(canvas.0 - width).max(0.0);
    (left, top)
}

mod imp {
    use super::*;
    use gtk4::subclass::prelude::*;

    #[derive(Default)]
    pub struct ColourLoupe {
        /// The pointer, while it is over the photo.
        pub at: Cell<Option<(f32, f32)>>,
        /// The colour there and its name, once known.
        pub colour: RefCell<Option<([f32; 3], String)>>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for ColourLoupe {
        const NAME: &'static str = "PicEditColourLoupe";
        type Type = super::ColourLoupe;
        type ParentType = gtk::Widget;
    }

    impl ObjectImpl for ColourLoupe {}

    impl WidgetImpl for ColourLoupe {
        fn snapshot(&self, snapshot: &gtk::Snapshot) {
            let colour = self.colour.borrow();
            let (Some(at), Some((rgb, name))) = (self.at.get(), colour.as_ref()) else {
                return;
            };
            let widget = self.obj();
            let canvas = (widget.width() as f32, widget.height() as f32);
            let bounds = gtk::graphene::Rect::new(0.0, 0.0, canvas.0, canvas.1);
            snapshot.push_clip(&bounds);

            // From the outside in: shadow, white rim, colour, white rim.
            snapshot.append_outset_shadow(
                &circle(at, RADIUS),
                &grey(0.0, 0.5),
                0.0,
                2.0,
                0.0,
                10.0,
            );
            snapshot.append_outset_shadow(
                &circle(at, RADIUS),
                &grey(0.0, 0.45),
                0.0,
                0.0,
                1.0,
                0.0,
            );
            let [r, g, b] = *rgb;
            let band = gtk::gdk::RGBA::new(r, g, b, 1.0);
            let white = grey(1.0, 1.0);
            for (radius, width, colour) in [
                // The colour goes under both rims, so no photo shows between.
                (RADIUS - RIM / 2.0, BAND + RIM, band),
                (RADIUS, RIM, white),
                (RADIUS - RIM - BAND, RIM, white),
            ] {
                snapshot.append_border(&circle(at, radius), &[width; 4], &[colour; 4]);
            }
            let hole = circle(at, RADIUS - RIM * 2.0 - BAND);
            snapshot.append_inset_shadow(&hole, &grey(0.0, 0.45), 0.0, 0.0, 1.0, 0.0);

            let text = widget.create_pango_layout(Some(name));
            let mut font = widget
                .pango_context()
                .font_description()
                .unwrap_or_default();
            font.set_absolute_size(13.0 * f64::from(gtk::pango::SCALE));
            font.set_weight(gtk::pango::Weight::Semibold);
            text.set_font_description(Some(&font));
            let (text_width, text_height) = text.pixel_size();
            let width = TAG_PADDING * 2.0 + ICON + 6.0 + text_width as f32;
            let (left, top) = tag_place(at, width, canvas);
            let tag = gtk::graphene::Rect::new(left, top, width, TAG_HEIGHT);
            let tag_shape = gtk::gsk::RoundedRect::from_rect(tag, TAG_HEIGHT / 2.0);
            snapshot.append_outset_shadow(&tag_shape, &grey(0.0, 0.4), 0.0, 2.0, 0.0, 8.0);
            snapshot.push_rounded_clip(&tag_shape);
            snapshot.append_color(&grey(0.1, 0.92), &tag);
            snapshot.pop();
            snapshot.append_border(&tag_shape, &[1.0; 4], &[grey(1.0, 0.18); 4]);

            let icon = gtk::IconTheme::for_display(&widget.display()).lookup_icon(
                "color-select-symbolic",
                &[],
                ICON as i32,
                widget.scale_factor(),
                gtk::TextDirection::Ltr,
                gtk::IconLookupFlags::FORCE_SYMBOLIC,
            );
            let place = |x: f32, height: f32| {
                gtk::graphene::Point::new(x.round(), (top + (TAG_HEIGHT - height) / 2.0).round())
            };
            snapshot.save();
            snapshot.translate(&place(left + TAG_PADDING, ICON));
            icon.snapshot_symbolic(snapshot, f64::from(ICON), f64::from(ICON), &[white]);
            snapshot.restore();
            snapshot.save();
            snapshot.translate(&place(left + TAG_PADDING + ICON + 6.0, text_height as f32));
            snapshot.append_layout(&text, &white);
            snapshot.restore();
            snapshot.pop();
        }
    }
}

glib::wrapper! {
    pub struct ColourLoupe(ObjectSubclass<imp::ColourLoupe>)
        @extends gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl ColourLoupe {
    /// A layer to lie over the canvas, with the same origin.
    pub fn new() -> Self {
        let loupe: Self = glib::Object::new();
        loupe.set_can_target(false);
        loupe
    }

    fn imp(&self) -> &imp::ColourLoupe {
        glib::subclass::prelude::ObjectSubclassIsExt::imp(self)
    }

    /// Follow the pointer; `None` hides the loupe.
    pub fn move_to(&self, at: Option<(f64, f64)>) {
        let at = at.map(|(x, y)| (x as f32, y as f32));
        if at.is_none() {
            self.imp().colour.take();
        }
        if self.imp().at.replace(at) != at {
            self.queue_draw();
        }
    }

    /// The colour under the pointer (`0..=1` per channel) and its name.
    pub fn show_colour(&self, rgb: [f32; 3], name: &str) {
        self.imp().colour.replace(Some((rgb, name.to_string())));
        self.queue_draw();
    }

    #[cfg(test)]
    pub fn shown(&self) -> Option<String> {
        self.imp().at.get()?;
        Some(self.imp().colour.borrow().as_ref()?.1.clone())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_tag_stays_on_the_canvas() {
        let canvas = (800.0, 600.0);
        let (left, top) = tag_place((400.0, 300.0), 80.0, canvas);
        assert_eq!((left, top), (360.0, 300.0 + RADIUS + GAP));
        let (left, top) = tag_place((795.0, 590.0), 80.0, canvas);
        assert_eq!((left, top), (720.0, 590.0 - RADIUS - GAP - TAG_HEIGHT));
        assert_eq!(tag_place((2.0, 100.0), 80.0, canvas).0, 0.0);
    }
}
