//! The preview's photo clip: it stops the photo where the export's photo
//! stops. The outline is drawn over it with its own edge, so every edge is
//! smoothed once and no photo shows through the outline's rim.
use glib::subclass::prelude::*;
use gtk4::{self as gtk, graphene, gsk, prelude::*, subclass::prelude::*};
use std::cell::{Cell, RefCell};

use super::tile_plan::Rounded;

mod imp {
    use super::*;
    #[derive(Default)]
    pub struct PhotoClip {
        pub child: RefCell<Option<gtk::Fixed>>,
        pub(in crate::collage) shape: Cell<Option<Rounded>>,
    }
    #[glib::object_subclass]
    impl ObjectSubclass for PhotoClip {
        const NAME: &'static str = "PicCollagePhotoClip";
        type Type = super::PhotoClip;
        type ParentType = gtk::Widget;
    }
    impl ObjectImpl for PhotoClip {
        fn dispose(&self) {
            if let Some(child) = self.child.take() {
                child.unparent();
            }
        }
    }
    impl WidgetImpl for PhotoClip {
        fn measure(&self, orientation: gtk::Orientation, for_size: i32) -> (i32, i32, i32, i32) {
            self.child
                .borrow()
                .as_ref()
                .map(|child| child.measure(orientation, for_size))
                .unwrap_or((0, 0, -1, -1))
        }
        fn size_allocate(&self, width: i32, height: i32, baseline: i32) {
            if let Some(child) = self.child.borrow().as_ref() {
                child.allocate(width, height, baseline, None);
            }
        }
        fn snapshot(&self, snapshot: &gtk::Snapshot) {
            let Some(child) = self.child.borrow().clone() else {
                return;
            };
            let Some(shape) = self.shape.get() else {
                self.obj().snapshot_child(&child, snapshot);
                return;
            };
            let corner = graphene::Size::new(shape.r, shape.r);
            snapshot.push_rounded_clip(&gsk::RoundedRect::new(
                graphene::Rect::new(shape.x, shape.y, shape.w, shape.h),
                corner,
                corner,
                corner,
                corner,
            ));
            self.obj().snapshot_child(&child, snapshot);
            snapshot.pop();
        }
    }
}

glib::wrapper! {
    pub struct PhotoClip(ObjectSubclass<imp::PhotoClip>) @extends gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl PhotoClip {
    pub(super) fn new(child: &gtk::Fixed) -> Self {
        let clip: Self = glib::Object::new();
        clip.set_hexpand(true);
        clip.set_vexpand(true);
        child.set_parent(&clip);
        clip.imp().child.replace(Some(child.clone()));
        clip
    }

    /// None shows the whole photo, as without an outline or round corners.
    pub(super) fn set_shape(&self, shape: Option<Rounded>) {
        if self.imp().shape.replace(shape) != shape {
            self.queue_draw();
        }
    }
}
