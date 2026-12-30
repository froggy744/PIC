//! Library's rows and the divider below them (#296). Library sits outside the
//! two `GtkPaned`s, so its divider is a line of its own that looks and drags
//! like theirs, and a layout gives the rows the height it was dragged to.
//! Decisions: `section_heights`.

use gtk::prelude::*;
use gtk::subclass::prelude::*;
use gtk4 as gtk;
use gtk4::glib;

use super::section_heights::{Divider, SectionHeights};
use super::section_layout::{
    end_library_drag, library_dragged, pressed_twice, LibraryDrag, DIVIDER_TOOLTIP,
};

mod imp {
    use super::*;
    use std::cell::Cell;

    /// The height one part of the sidebar asks for; it has one child.
    #[derive(Default)]
    pub struct SectionRoom {
        /// Library's rows, at the height in `heights`. False: everything
        /// below, which asks for its least and takes what is left, so in a
        /// short window it gives way before Library does.
        pub(super) library: Cell<bool>,
        pub(super) heights: Cell<SectionHeights>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for SectionRoom {
        const NAME: &'static str = "PicSidebarSectionRoom";
        type Type = super::SectionRoom;
        type ParentType = gtk::LayoutManager;
    }

    impl ObjectImpl for SectionRoom {}

    impl LayoutManagerImpl for SectionRoom {
        fn request_mode(&self, _: &gtk::Widget) -> gtk::SizeRequestMode {
            gtk::SizeRequestMode::HeightForWidth
        }

        fn measure(
            &self,
            part: &gtk::Widget,
            orientation: gtk::Orientation,
            for_size: i32,
        ) -> (i32, i32, i32, i32) {
            let Some(child) = part.first_child() else {
                return (0, 0, -1, -1);
            };
            let (least, natural, _, _) = child.measure(orientation, for_size);
            if orientation == gtk::Orientation::Horizontal {
                return (least, natural, -1, -1);
            }
            if !self.library.get() {
                return (least, least, -1, -1);
            }
            let (low, high) = self.heights.get().library_request(natural);
            (low.max(least), high.max(least), -1, -1)
        }

        fn allocate(&self, part: &gtk::Widget, width: i32, height: i32, _: i32) {
            if let Some(child) = part.first_child() {
                child.allocate(width, height, -1, None);
            }
        }
    }
}

glib::wrapper! {
    pub struct SectionRoom(ObjectSubclass<imp::SectionRoom>)
        @extends gtk::LayoutManager;
}

impl SectionRoom {
    /// Put Library's scrolling rows in the height the user chose for them.
    pub(super) fn library(rows: &gtk::ScrolledWindow) -> (gtk::Widget, Self) {
        let room: Self = glib::Object::new();
        room.imp().library.set(true);
        (room.wrap(rows.upcast_ref()), room)
    }

    /// Put the sections below Library in what it leaves.
    pub(super) fn rest(sections: &gtk::Paned) -> gtk::Widget {
        glib::Object::new::<Self>().wrap(sections.upcast_ref())
    }

    fn wrap(&self, child: &gtk::Widget) -> gtk::Widget {
        let part = libadwaita::Bin::new();
        part.set_layout_manager(Some(self.clone()));
        libadwaita::prelude::BinExt::set_child(&part, Some(child));
        part.upcast()
    }

    pub(super) fn show(&self, heights: SectionHeights) {
        if self.imp().heights.replace(heights) != heights {
            self.layout_changed();
        }
    }
}

/// The divider below Library's rows.
pub(super) fn library_divider(sidebar: &gtk::ScrolledWindow, rows: &gtk::Revealer) -> gtk::Box {
    let line = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    line.add_css_class("sidebar-section-line");
    line.set_cursor_from_name(Some("row-resize"));
    line.set_tooltip_text(Some(DIVIDER_TOOLTIP));

    // Like the others it is there only while the rows above it are.
    let weak = line.downgrade();
    let follow = move |rows: &gtk::Revealer| {
        if let Some(line) = weak.upgrade() {
            let shown = rows.reveals_child() || rows.is_child_revealed();
            line.set_visible(rows.get_visible() && shown);
        }
    };
    for property in ["visible", "reveal-child", "child-revealed"] {
        let follow = follow.clone();
        rows.connect_notify_local(Some(property), move |rows, _| follow(rows));
    }

    // The line moves under the pointer, so the drag is measured in the window.
    let pointer = |gesture: &gtk::GestureDrag| Some(gesture.current_event()?.position()?.1);
    let drag = gtk::GestureDrag::new();
    drag.set_button(1);
    let began: std::rc::Rc<std::cell::Cell<Option<LibraryDrag>>> = Default::default();
    drag.connect_drag_begin({
        let (sidebar, began) = (sidebar.downgrade(), began.clone());
        move |gesture, _, _| {
            if let (Some(sidebar), Some(y)) = (sidebar.upgrade(), pointer(gesture)) {
                let twice = pressed_twice(&sidebar, Divider::Library, gesture);
                began.set(LibraryDrag::begin(&sidebar, y, twice));
                gesture.set_state(gtk::EventSequenceState::Claimed);
            }
        }
    });
    drag.connect_drag_update({
        let (sidebar, began) = (sidebar.downgrade(), began.clone());
        move |gesture, _, _| {
            if let (Some(sidebar), Some(began), Some(y)) =
                (sidebar.upgrade(), began.get(), pointer(gesture))
            {
                library_dragged(&sidebar, began, y);
            }
        }
    });
    drag.connect_drag_end({
        let sidebar = sidebar.downgrade();
        move |_, _, _| {
            if let (Some(sidebar), Some(began)) = (sidebar.upgrade(), began.take()) {
                end_library_drag(&sidebar, began);
            }
        }
    });
    line.add_controller(drag);
    line
}
