//! The preview's photo clip. GTK smooths a rounded clip once per layer, so
//! where the tile's rounded edge cuts through the photo and the outline
//! together, part of the photo shows through the outline's rim. The export
//! masks the finished tile once and shows no photo there. This clip stops the
//! photo where the export's photo stops, inside the outline, so the tile's
//! edge only ever smooths the outline and the canvas.
use glib::subclass::prelude::*;
use gtk4::{self as gtk, graphene, gsk, prelude::*, subclass::prelude::*};
use std::cell::{Cell, RefCell};

/// The photo's visible shape in tile pixels: a rectangle with elliptical
/// corners `rx`×`ry`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ClipShape {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    pub rx: f32,
    pub ry: f32,
}

mod imp {
    use super::*;
    #[derive(Default)]
    pub struct PhotoClip {
        pub child: RefCell<Option<gtk::Fixed>>,
        pub shape: Cell<Option<ClipShape>>,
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
            let corner = graphene::Size::new(shape.rx.max(0.0), shape.ry.max(0.0));
            snapshot.push_rounded_clip(&gsk::RoundedRect::new(
                graphene::Rect::new(shape.x, shape.y, shape.w.max(0.0), shape.h.max(0.0)),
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

    /// None shows the whole photo, as without an outline.
    pub(super) fn set_shape(&self, shape: Option<ClipShape>) {
        if self.imp().shape.replace(shape) != shape {
            self.queue_draw();
        }
    }
}
