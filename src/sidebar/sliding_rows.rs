//! A section's rows while the section opens or closes: they slide under its
//! heading together with the divider below them, as Library's do. A
//! `GtkRevealer` cannot do that in a `GtkPaned`, where it runs its own
//! animation beside the divider's.

use gtk::prelude::*;
use gtk::subclass::prelude::*;
use gtk4 as gtk;
use gtk4::glib;

mod imp {
    use super::*;
    use std::cell::Cell;

    #[derive(Default)]
    pub struct SlidingRows {
        /// While sliding: the height of all rows, and how much of it shows.
        pub(super) slide: Cell<Option<(i32, i32)>>,
        pub(super) slides: Cell<u64>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for SlidingRows {
        const NAME: &'static str = "PicSidebarSlidingRows";
        type Type = super::SlidingRows;
        type ParentType = gtk::LayoutManager;
    }

    impl ObjectImpl for SlidingRows {}

    impl LayoutManagerImpl for SlidingRows {
        fn request_mode(&self, _: &gtk::Widget) -> gtk::SizeRequestMode {
            gtk::SizeRequestMode::HeightForWidth
        }

        fn measure(
            &self,
            part: &gtk::Widget,
            orientation: gtk::Orientation,
            for_size: i32,
        ) -> (i32, i32, i32, i32) {
            let Some(rows) = part.first_child() else {
                return (0, 0, -1, -1);
            };
            match self.slide.get() {
                Some((_, shown)) if orientation == gtk::Orientation::Vertical => (0, shown, -1, -1),
                _ => {
                    let (least, natural, _, _) = rows.measure(orientation, for_size);
                    (least, natural, -1, -1)
                }
            }
        }

        fn allocate(&self, part: &gtk::Widget, width: i32, height: i32, _: i32) {
            let Some(rows) = part.first_child() else {
                return;
            };
            let Some((full, shown)) = self.slide.get() else {
                return rows.allocate(width, height, -1, None);
            };
            let full = full.max(rows.measure(gtk::Orientation::Vertical, width).0);
            let up = gtk::graphene::Point::new(0.0, (shown - full) as f32);
            let slide = gtk::gsk::Transform::new().translate(&up);
            rows.allocate(width, full, -1, Some(slide));
        }
    }
}

glib::wrapper! {
    pub struct SlidingRows(ObjectSubclass<imp::SlidingRows>)
        @extends gtk::LayoutManager;
}

impl SlidingRows {
    /// Put `rows` in a widget they can slide in.
    pub(super) fn around(rows: &gtk::ScrolledWindow) -> (gtk::Widget, Self) {
        let sliding: Self = glib::Object::new();
        let part = libadwaita::Bin::new();
        part.set_overflow(gtk::Overflow::Hidden);
        part.set_layout_manager(Some(sliding.clone()));
        libadwaita::prelude::BinExt::set_child(&part, Some(rows));
        (part.upcast(), sliding)
    }

    /// Show the lowest `shown` pixels of rows that are `full` high.
    pub(super) fn slide(&self, full: i32, shown: i32) {
        self.imp().slide.set(Some((full, shown)));
        self.layout_changed();
    }

    /// The rows have arrived: they fill the room they are given again.
    pub(super) fn rest(&self) {
        if self.imp().slide.take().is_some() {
            self.layout_changed();
        }
    }

    /// The full and the shown height, while sliding.
    pub(super) fn sliding(&self) -> Option<(i32, i32)> {
        self.imp().slide.get()
    }

    /// A number for a new slide; an earlier one stops when it is not `current`.
    pub(super) fn begin(&self) -> u64 {
        let slides = &self.imp().slides;
        slides.set(slides.get() + 1);
        slides.get()
    }

    pub(super) fn is_current(&self, slide: u64) -> bool {
        self.imp().slides.get() == slide
    }
}
