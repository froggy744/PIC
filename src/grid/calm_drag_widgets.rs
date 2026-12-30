//! Draws the pages of a scrollbar drag (`calm_drag.rs`): stands
//! around a gallery scroller and shows the page it kept instead of it, under
//! the live scrollbar. Outside such a drag it draws nothing itself.

use std::cell::{Cell, RefCell};

use glib::subclass::prelude::*;
use gtk4::{self as gtk, gdk::prelude::PaintableExt, prelude::*, subclass::prelude::*};

use super::calm_drag::Page;

/// `part` of the scroller as GTK drew it last, at its place in `page`.
fn append_part(snapshot: &gtk::Snapshot, part: &gtk::Widget, page: &gtk::Widget) {
    let Some(bounds) = part.compute_bounds(page).filter(|_| part.is_mapped()) else {
        return;
    };
    let drawn = gtk::WidgetPaintable::new(Some(part)).current_image();
    let (width, height) = (f64::from(bounds.width()), f64::from(bounds.height()));
    snapshot.save();
    snapshot.translate(&gtk::graphene::Point::new(bounds.x(), bounds.y()));
    drawn.snapshot(snapshot, width, height);
    snapshot.restore();
}

/// What the theme puts behind the photos. It stays where it is.
fn append_background(snapshot: &gtk::Snapshot, scroller: &gtk::ScrolledWindow, page: &gtk::Widget) {
    let Some(bounds) = scroller.compute_bounds(page) else {
        return;
    };
    // GTK has no newer call for this.
    #[allow(deprecated)]
    snapshot.render_background(
        &scroller.style_context(),
        f64::from(bounds.x()),
        f64::from(bounds.y()),
        f64::from(bounds.width()),
        f64::from(bounds.height()),
    );
}

mod imp {
    use super::*;

    type Node = Option<gtk::gsk::RenderNode>;

    #[derive(Default)]
    pub struct CalmPage {
        pub scroller: RefCell<Option<gtk::ScrolledWindow>>,
        /// The page turned to last, and whether to show it instead of the
        /// gallery, which has moved on.
        pub kept: RefCell<Node>,
        pub shows_kept: Cell<bool>,
        /// Keep what the next frame draws.
        pub turn: Cell<bool>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for CalmPage {
        const NAME: &'static str = "PicCalmPage";
        type Type = super::CalmPage;
        type ParentType = gtk::Widget;

        fn class_init(class: &mut Self::Class) {
            class.set_layout_manager_type::<gtk::BinLayout>();
        }
    }

    impl ObjectImpl for CalmPage {
        fn dispose(&self) {
            if let Some(scroller) = self.scroller.take() {
                scroller.unparent();
            }
        }
    }

    impl WidgetImpl for CalmPage {
        fn unmap(&self) {
            self.kept.take();
            self.shows_kept.set(false);
            self.turn.set(false);
            self.parent_unmap();
        }

        fn snapshot(&self, snapshot: &gtk::Snapshot) {
            let scroller = self.scroller.borrow();
            let Some(scroller) = scroller.as_ref() else {
                return;
            };
            let obj = self.obj();
            let page = obj.upcast_ref::<gtk::Widget>();
            let turn = self.turn.take();
            if !turn && !self.shows_kept.get() {
                obj.snapshot_child(scroller, snapshot);
                return;
            }
            // Not drawn itself: it brings the nodes of its parts up to date.
            obj.snapshot_child(scroller, &gtk::Snapshot::new());
            let live = gtk::Snapshot::new();
            append_background(&live, scroller, page);
            if let Some(child) = scroller.child() {
                append_part(&live, &child, page);
            }
            let live = live.to_node();
            if turn {
                self.kept.replace(live.clone());
            }
            let kept = self.kept.borrow();
            let kept = kept.as_ref().filter(|_| self.shows_kept.get());
            if let Some(shown) = kept.or(live.as_ref()) {
                snapshot.append_node(shown);
            }
            append_part(snapshot, scroller.vscrollbar().upcast_ref(), page);
        }
    }
}

glib::wrapper! {
    pub struct CalmPage(ObjectSubclass<imp::CalmPage>) @extends gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl CalmPage {
    pub fn new(scroller: &gtk::ScrolledWindow) -> Self {
        let page: Self = glib::Object::new();
        page.set_hexpand(true);
        page.set_vexpand(true);
        page.set_overflow(gtk::Overflow::Hidden);
        scroller.set_parent(&page);
        page.imp().scroller.replace(Some(scroller.clone()));
        page
    }

    /// What this frame shows. True when it goes back to the live gallery,
    /// whose photos were not asked for meanwhile.
    pub(super) fn show(&self, page: Page) -> bool {
        let imp = self.imp();
        let keep = page == Page::Keep;
        if imp.shows_kept.replace(keep) != keep || page == Page::Next {
            self.queue_draw();
        }
        match page {
            Page::Next => imp.turn.set(true),
            Page::Same | Page::Keep => {}
            Page::Live => {
                imp.turn.set(false);
                return imp.kept.take().is_some();
            }
        }
        false
    }
}
