//! Blank picture: the plain grey a recycled tile shows while the gallery
//! moves, until the thumbnail of its new photo arrives.
//!
//! The picture of the photo it showed before would be the wrong photo under
//! the new name. The empty tile (`missing-thumbnail` and its icon) is right
//! but restyles every recycled tile, which cost a third of the scroll frame
//! rate. This is only another paintable, of the size of the one it replaces,
//! so GTK neither restyles nor lays out the tile again. It draws the empty
//! tile's icon itself, so nothing changes when the empty tile takes over.

use std::cell::RefCell;
use std::collections::HashMap;

use gtk::prelude::*;
use gtk::subclass::prelude::*;
use gtk4 as gtk;

use super::small_pictures::SmallPicture;

/// Seen on both light and dark themes, close to their empty tiles.
const GREY: gtk::gdk::RGBA = gtk::gdk::RGBA::new(0.5, 0.5, 0.5, 0.16);

/// The icon of an empty tile, for the real one and for the blank picture.
pub(super) const ICON_NAME: &str = "image-x-generic-symbolic";
pub(super) const ICON_SIZE: i32 = 32;
/// What `dim-label` makes of the real icon.
const ICON_OPACITY: f32 = 0.55;

/// Thumbnails come in a few sizes; more than this and the cache starts over.
const LOOKS_KEPT: usize = 64;

mod imp {
    use super::*;

    #[derive(Default)]
    pub struct BlankPicture {
        pub size: std::cell::Cell<(i32, i32)>,
        pub icon: RefCell<Option<(gtk::IconPaintable, gtk::gdk::RGBA)>>,
        /// A small picture of the tile's own photo, instead of the grey.
        pub photo: RefCell<Option<gtk::gdk::MemoryTexture>>,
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
                if let Some(photo) = self.photo.borrow().as_ref() {
                    snapshot.append_texture(photo, &bounds);
                    return;
                }
                snapshot.append_color(&GREY, &bounds);
                if let Some((icon, color)) = self.icon.borrow().as_ref() {
                    // A cropped picture is drawn larger than its tile, but
                    // around the same centre.
                    let size = f64::from(ICON_SIZE);
                    let corner = gtk::graphene::Point::new(
                        ((width - size) / 2.0) as f32,
                        ((height - size) / 2.0) as f32,
                    );
                    snapshot.save();
                    snapshot.translate(&corner);
                    icon.snapshot_symbolic(snapshot, size, size, &[*color]);
                    snapshot.restore();
                }
            }
        }
    }
}

glib::wrapper! {
    pub struct BlankPicture(ObjectSubclass<imp::BlankPicture>)
        @implements gtk::gdk::Paintable;
}

/// Size and icon colour (another theme has another text colour).
type Look = ((i32, i32), [u32; 4]);

thread_local! {
    static BY_LOOK: RefCell<HashMap<Look, BlankPicture>> = RefCell::default();
    static ICON: RefCell<Option<(i32, gtk::IconPaintable)>> = const { RefCell::new(None) };
}

impl BlankPicture {
    /// The blank of `size`, with its icon in the text colour of `picture`.
    /// It never changes once made: GTK may keep what it drew.
    fn for_picture(picture: &gtk::Picture, size: (i32, i32)) -> Self {
        let color = picture.color();
        let color = color.with_alpha(color.alpha() * ICON_OPACITY);
        let channels = [color.red(), color.green(), color.blue(), color.alpha()];
        let look = (size, channels.map(f32::to_bits));
        BY_LOOK.with_borrow_mut(|by_look| {
            if by_look.len() >= LOOKS_KEPT && !by_look.contains_key(&look) {
                by_look.clear();
            }
            let blank = by_look.entry(look).or_insert_with(|| {
                let blank: Self = glib::Object::new();
                blank.imp().size.set(size);
                blank.imp().icon.replace(Some((icon(picture), color)));
                blank
            });
            blank.clone()
        })
    }
}

fn icon(widget: &gtk::Picture) -> gtk::IconPaintable {
    let scale = widget.scale_factor();
    ICON.with_borrow_mut(|cached| {
        if let Some((_, icon)) = cached.as_ref().filter(|(at, _)| *at == scale) {
            return icon.clone();
        }
        let theme = gtk::IconTheme::for_display(&widget.display());
        let (direction, flags) = (widget.direction(), gtk::IconLookupFlags::empty());
        let icon = theme.lookup_icon(ICON_NAME, &[], ICON_SIZE, scale, direction, flags);
        *cached = Some((scale, icon.clone()));
        icon
    })
}

/// Replace the photo `picture` shows, if any, by a blank of the same size.
pub(super) fn blank(picture: &gtk::Picture) {
    let Some(shown) = picture.paintable().filter(|shown| !is_grey(shown)) else {
        return;
    };
    let size = (shown.intrinsic_width(), shown.intrinsic_height());
    picture.set_paintable(Some(&BlankPicture::for_picture(picture, size)));
}

/// Show `small`, the picture of the tile's own photo, until its thumbnail
/// arrives.
pub(super) fn show_small(picture: &gtk::Picture, small: &SmallPicture) {
    let blank: BlankPicture = glib::Object::new();
    blank.imp().size.set(small.shown_size());
    blank.imp().photo.replace(Some(small.texture()));
    picture.set_paintable(Some(&blank));
}

/// A blank picture without a photo of its own.
pub(super) fn is_grey(paintable: &gtk::gdk::Paintable) -> bool {
    paintable
        .downcast_ref::<BlankPicture>()
        .is_some_and(|blank| blank.imp().photo.borrow().is_none())
}

pub(super) fn is_blank(paintable: &gtk::gdk::Paintable) -> bool {
    paintable.is::<BlankPicture>()
}
