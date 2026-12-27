//! Blank picture: the plain grey a recycled tile shows while the gallery
//! moves, until the thumbnail of its new photo arrives.
//!
//! The picture of the photo it showed before would be the wrong photo under
//! the new name. The empty tile (`missing-thumbnail` and its icon) is right
//! but restyles every recycled tile, which cost a third of the scroll frame
//! rate. This is only another paintable, of the size of the one it replaces,
//! so GTK neither restyles nor lays out the tile again.

use std::cell::RefCell;
use std::collections::HashMap;

use gtk::prelude::*;
use gtk::subclass::prelude::*;
use gtk4 as gtk;

/// Seen on both light and dark themes, close to their empty tiles.
const GREY: gtk::gdk::RGBA = gtk::gdk::RGBA::new(0.5, 0.5, 0.5, 0.16);

/// Thumbnails come in a few sizes; more than this and the cache starts over.
const SIZES_KEPT: usize = 64;

mod imp {
    use super::*;

    #[derive(Default)]
    pub struct BlankPicture {
        pub size: std::cell::Cell<(i32, i32)>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for BlankPicture {
        const NAME: &'static str = "PicBlankPicture";
        type Type = super::BlankPicture;
        type Interfaces = (gtk::gdk::Paintable,);
    }

    impl ObjectImpl for BlankPicture {}

    impl PaintableImpl for BlankPicture {
        fn flags(&self) -> gtk::gdk::PaintableFlags {
            gtk::gdk::PaintableFlags::SIZE | gtk::gdk::PaintableFlags::CONTENTS
        }

        fn intrinsic_width(&self) -> i32 {
            self.size.get().0
        }

        fn intrinsic_height(&self) -> i32 {
            self.size.get().1
        }

        fn snapshot(&self, snapshot: &gtk::gdk::Snapshot, width: f64, height: f64) {
            if let Some(snapshot) = snapshot.downcast_ref::<gtk::Snapshot>() {
                let bounds = gtk::graphene::Rect::new(0.0, 0.0, width as f32, height as f32);
                snapshot.append_color(&GREY, &bounds);
            }
        }
    }
}

glib::wrapper! {
    pub struct BlankPicture(ObjectSubclass<imp::BlankPicture>)
        @implements gtk::gdk::Paintable;
}

thread_local! {
    static BY_SIZE: RefCell<HashMap<(i32, i32), BlankPicture>> = RefCell::default();
}

impl BlankPicture {
    fn of_size(size: (i32, i32)) -> Self {
        BY_SIZE.with_borrow_mut(|by_size| {
            if by_size.len() >= SIZES_KEPT && !by_size.contains_key(&size) {
                by_size.clear();
            }
            let blank = by_size.entry(size).or_insert_with(|| {
                let blank: Self = glib::Object::new();
                blank.imp().size.set(size);
                blank
            });
            blank.clone()
        })
    }
}

/// Replace the photo `picture` shows, if any, by a blank of the same size.
pub(super) fn blank(picture: &gtk::Picture) {
    let Some(shown) = picture.paintable().filter(|shown| !is_blank(shown)) else {
        return;
    };
    let size = (shown.intrinsic_width(), shown.intrinsic_height());
    picture.set_paintable(Some(&BlankPicture::of_size(size)));
}

pub(super) fn is_blank(paintable: &gtk::gdk::Paintable) -> bool {
    paintable.is::<BlankPicture>()
}
