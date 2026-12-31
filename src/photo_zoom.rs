//! The zoom of the photo under the pointer, inside its own edges (issue #329):
//! as on PIC's website, the photo grows while its tile, corners, badges and
//! outline stay as they are.
//!
//! [`follow_pointer`] is all a card needs; a gallery tile, which decides itself
//! when it is pointed at, uses [`point`]. For as long as a photo zooms, its picture
//! shows a [`ZoomedPhoto`] in the photo's place, of the same size, so nothing
//! is laid out or styled again. A new thumbnail for that photo goes in with
//! [`show`]; any other `set_paintable` ends the zoom. Whoever reads the
//! picture's paintable to use the photo elsewhere asks [`photo_of`].

use std::cell::{Cell, RefCell};

use gtk::prelude::*;
use gtk::subclass::prelude::*;
use gtk4 as gtk;
use libadwaita::prelude::AnimationExt;

/// How long it takes and how it slows down: the website's.
const ZOOM_MS: u32 = 600;
const EASING: libadwaita::Easing = libadwaita::Easing::EaseOutCubic;

mod imp {
    use super::*;

    #[derive(Default)]
    pub struct ZoomedPhoto {
        pub photo: RefCell<Option<gtk::gdk::Paintable>>,
        /// From 0, as it was, to 1.
        pub level: Cell<f32>,
        pub pointed: Cell<bool>,
        pub animation: RefCell<Option<libadwaita::TimedAnimation>>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for ZoomedPhoto {
        const NAME: &'static str = "PicZoomedPhoto";
        type Type = super::ZoomedPhoto;
        type Interfaces = (gtk::gdk::Paintable,);
    }

    impl ObjectImpl for ZoomedPhoto {}

    impl ZoomedPhoto {
        fn of_photo<T>(&self, read: impl FnOnce(&gtk::gdk::Paintable) -> T) -> Option<T> {
            self.photo.borrow().as_ref().map(read)
        }
    }

    impl PaintableImpl for ZoomedPhoto {
        fn intrinsic_width(&self) -> i32 {
            self.of_photo(|photo| photo.intrinsic_width()).unwrap_or(0)
        }

        fn intrinsic_height(&self) -> i32 {
            self.of_photo(|photo| photo.intrinsic_height()).unwrap_or(0)
        }

        fn intrinsic_aspect_ratio(&self) -> f64 {
            self.of_photo(|photo| photo.intrinsic_aspect_ratio())
                .unwrap_or(0.0)
        }

        fn snapshot(&self, snapshot: &gtk::gdk::Snapshot, width: f64, height: f64) {
            let Some(snapshot) = snapshot.downcast_ref::<gtk::Snapshot>() else {
                return;
            };
            let (w, h) = (width as f32, height as f32);
            let scale = super::scale(self.level.get());
            // A photo shown whole has room round it in its tile.
            snapshot.push_clip(&gtk::graphene::Rect::new(0.0, 0.0, w, h));
            snapshot.save();
            snapshot.translate(&gtk::graphene::Point::new(w / 2.0, h / 2.0));
            snapshot.scale(scale, scale);
            snapshot.translate(&gtk::graphene::Point::new(-w / 2.0, -h / 2.0));
            self.of_photo(|photo| photo.snapshot(snapshot, width, height));
            snapshot.restore();
            snapshot.pop();
        }
    }
}

glib::wrapper! {
    pub struct ZoomedPhoto(ObjectSubclass<imp::ZoomedPhoto>)
        @implements gtk::gdk::Paintable;
}

/// Zoom the photo in `picture` while the pointer is on `card`, the widget the
/// user points at.
pub fn follow_pointer(card: &impl IsA<gtk::Widget>, picture: &gtk::Picture) {
    let picture = picture.downgrade();
    card.connect_state_flags_changed(move |card, _| {
        if let Some(picture) = picture.upgrade() {
            let pointed = card.state_flags().contains(gtk::StateFlags::PRELIGHT);
            point(&picture, pointed, || {});
        }
    });
}

/// The pointer is on the photo in `picture`, or has left it: zoom it, or let it
/// go back from where it is. `at_rest` is called once the photo is itself
/// again.
pub fn point(picture: &gtk::Picture, pointed: bool, at_rest: impl Fn() + 'static) {
    let zoomed = match zoomed_in(picture) {
        Some(zoomed) => zoomed,
        None if pointed && crate::photo_hover::zoom() > 0.0 => {
            let Some(photo) = picture.paintable() else {
                return;
            };
            let zoomed: ZoomedPhoto = glib::Object::new();
            zoomed.imp().photo.replace(Some(photo));
            picture.set_paintable(Some(&zoomed));
            zoomed
        }
        None => return,
    };
    let imp = zoomed.imp();
    if imp.pointed.replace(pointed) == pointed {
        return;
    }
    if let Some(animation) = imp.animation.take() {
        animation.pause();
    }
    let target = libadwaita::CallbackAnimationTarget::new({
        let zoomed = zoomed.downgrade();
        move |level| {
            if let Some(zoomed) = zoomed.upgrade() {
                zoomed.imp().level.set(level as f32);
                zoomed.invalidate_contents();
            }
        }
    });
    let (from, to) = (f64::from(imp.level.get()), f64::from(u8::from(pointed)));
    let animation = libadwaita::TimedAnimation::new(picture, from, to, ZOOM_MS, target);
    animation.set_easing(EASING);
    if !pointed {
        let (picture, zoomed) = (picture.downgrade(), zoomed.downgrade());
        animation.connect_done(move |_| {
            let (Some(picture), Some(zoomed)) = (picture.upgrade(), zoomed.upgrade()) else {
                return;
            };
            // Not when the picture has another photo by now.
            if zoomed_in(&picture).as_ref() == Some(&zoomed) {
                picture.set_paintable(zoomed.imp().photo.borrow().as_ref());
                at_rest();
            }
        });
    }
    imp.animation.replace(Some(animation.clone()));
    animation.play();
}

/// Another picture of the same photo, such as a sharper thumbnail: it takes
/// over the zoom.
pub fn show(picture: &gtk::Picture, photo: &gtk::gdk::Paintable) {
    match zoomed_in(picture) {
        Some(zoomed) => {
            zoomed.imp().photo.replace(Some(photo.clone()));
            zoomed.invalidate_size();
            zoomed.invalidate_contents();
        }
        None => picture.set_paintable(Some(photo)),
    }
}

/// Whether the photo in `picture` zooms, or is still on its way back.
pub fn is_zoomed(picture: &gtk::Picture) -> bool {
    zoomed_in(picture).is_some()
}

/// The photo itself, when `shown` is a zoom of it.
pub fn photo_of(shown: gtk::gdk::Paintable) -> Option<gtk::gdk::Paintable> {
    match shown.downcast_ref::<ZoomedPhoto>() {
        Some(zoomed) => zoomed.imp().photo.borrow().clone(),
        None => Some(shown),
    }
}

/// How much larger a photo is drawn `level` of the way into its zoom, for a
/// view that draws its photos itself.
pub fn scale(level: f32) -> f32 {
    1.0 + crate::photo_hover::zoom() * level
}

fn zoomed_in(picture: &gtk::Picture) -> Option<ZoomedPhoto> {
    picture.paintable().and_downcast::<ZoomedPhoto>()
}
