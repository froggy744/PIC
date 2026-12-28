//! Two widgets on one line, or under each other where they do not fit.

use gtk::prelude::*;
use gtk::subclass::prelude::*;
use gtk4 as gtk;

/// `lead` and `trail` on one line, `trail` at its end; `lead` gets the rest.
/// Under each other where the line is too narrow for both.
pub(super) fn one_line(
    lead: &impl IsA<gtk::Widget>,
    trail: &impl IsA<gtk::Widget>,
    spacing: i32,
) -> gtk::Box {
    let layout: OneLine = gtk::glib::Object::new();
    layout.imp().spacing.set(spacing);
    let line = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    line.append(lead);
    line.append(trail);
    line.set_layout_manager(Some(layout));
    line
}

/// Where `lead` ends and how wide `trail` is on a line `width` wide, from
/// their natural widths; `None` puts them under each other.
fn split(lead: i32, trail: i32, spacing: i32, width: i32) -> Option<(i32, i32)> {
    let rest = width - spacing - trail;
    (lead <= rest).then_some((rest, trail))
}

fn widths(widget: &gtk::Widget) -> (i32, i32) {
    let (least, natural, ..) = widget.measure(gtk::Orientation::Horizontal, -1);
    (least, natural)
}

fn height(widget: &gtk::Widget, width: i32) -> i32 {
    widget.measure(gtk::Orientation::Vertical, width).1
}

fn pair(line: &gtk::Widget) -> Option<(gtk::Widget, gtk::Widget)> {
    Some((line.first_child()?, line.last_child()?))
}

mod imp {
    use super::*;

    #[derive(Default)]
    pub struct OneLine {
        pub(super) spacing: std::cell::Cell<i32>,
    }

    #[gtk::glib::object_subclass]
    impl ObjectSubclass for OneLine {
        const NAME: &'static str = "PicOneLineLayout";
        type Type = super::OneLine;
        type ParentType = gtk::LayoutManager;
    }

    impl ObjectImpl for OneLine {}

    impl LayoutManagerImpl for OneLine {
        fn request_mode(&self, _: &gtk::Widget) -> gtk::SizeRequestMode {
            gtk::SizeRequestMode::HeightForWidth
        }

        fn measure(
            &self,
            line: &gtk::Widget,
            orientation: gtk::Orientation,
            for_size: i32,
        ) -> (i32, i32, i32, i32) {
            let Some((lead, trail)) = pair(line) else {
                return (0, 0, -1, -1);
            };
            let spacing = self.spacing.get();
            let (lead_width, trail_width) = (widths(&lead), widths(&trail));
            if orientation == gtk::Orientation::Horizontal {
                let natural = lead_width.1 + spacing + trail_width.1;
                return (lead_width.0.max(trail_width.0), natural, -1, -1);
            }
            let split = if for_size < 0 {
                Some((-1, -1))
            } else {
                split(lead_width.1, trail_width.1, spacing, for_size)
            };
            let tall = match split {
                Some((start, end)) => height(&lead, start).max(height(&trail, end)),
                None => height(&lead, for_size) + spacing + height(&trail, for_size),
            };
            (tall, tall, -1, -1)
        }

        fn allocate(&self, line: &gtk::Widget, width: i32, tall: i32, _: i32) {
            let Some((lead, trail)) = pair(line) else {
                return;
            };
            let spacing = self.spacing.get();
            let place = |widget: &gtk::Widget, x: i32, y: i32, width: i32, tall: i32| {
                widget.size_allocate(&gtk::Allocation::new(x, y, width, tall), -1);
            };
            if let Some((start, end)) = split(widths(&lead).1, widths(&trail).1, spacing, width) {
                place(&lead, 0, 0, start, tall);
                place(&trail, width - end, 0, end, tall);
            } else {
                let first = height(&lead, width);
                place(&lead, 0, 0, width, first);
                place(&trail, 0, first + spacing, width, tall - first - spacing);
            }
        }
    }
}

gtk::glib::wrapper! {
    pub struct OneLine(ObjectSubclass<imp::OneLine>)
        @extends gtk::LayoutManager;
}

#[cfg(test)]
mod tests {
    use super::split;

    #[test]
    fn the_second_widget_drops_under_the_first_when_the_line_is_too_narrow() {
        assert_eq!(split(200, 300, 8, 800), Some((492, 300)));
        assert_eq!(split(200, 300, 8, 508), Some((200, 300)));
        assert_eq!(split(200, 300, 8, 507), None);
    }
}
