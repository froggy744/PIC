//! The large photos of Library Home as widgets: [`Mosaic`] puts one
//! [`PhotoTile`] at each [`Place`] that the pure modules work out (`comb.rs`
//! for the honeycomb, `hero.rs` for the blocks). A tile cuts its photo to its
//! shape, follows the mouse as the galleries do (`photo_zoom.rs`,
//! `photo_hover.rs`) and opens its photo with a click.

use std::cell::{Cell, OnceCell, RefCell};
use std::rc::Rc;

use gtk::prelude::*;
use gtk::subclass::prelude::*;
use gtk4 as gtk;

/// Corner radius of the block of photos, the hero's own (`.home-cinema-hero`).
const BLOCK_RADIUS: f32 = 16.0;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Rect {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

impl Rect {
    pub fn new(x: f64, y: f64, width: f64, height: f64) -> Self {
        Self {
            x,
            y,
            width,
            height,
        }
    }

    pub fn right(&self) -> f64 {
        self.x + self.width
    }

    pub fn bottom(&self) -> f64 {
        self.y + self.height
    }
}

/// How a tile cuts what it shows.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Shape {
    /// Not at all.
    #[default]
    Whole,
    Hexagon,
    /// A rectangle, rounded at the ends of the block it is part of.
    Block {
        first: bool,
        last: bool,
    },
}

/// One tile. The photo is scaled to cover `photo`, the tile itself or the area
/// it shares with others.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Place {
    pub tile: Rect,
    pub photo: Rect,
    pub shape: Shape,
}

mod imp {
    use super::*;

    /// A photo, or the part of it that one tile shows: it has no size of its
    /// own, so a new photo or place is a redraw and never a new layout.
    #[derive(Default)]
    pub struct PhotoPart {
        pub photo: RefCell<Option<gtk::gdk::Texture>>,
        /// The tile's size, and the area the photo covers seen from the tile.
        pub tile: Cell<(f64, f64)>,
        pub area: Cell<Rect>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for PhotoPart {
        const NAME: &'static str = "PicHomePhotoPart";
        type Type = super::PhotoPart;
        type Interfaces = (gtk::gdk::Paintable,);
    }

    impl ObjectImpl for PhotoPart {}

    impl PaintableImpl for PhotoPart {
        fn snapshot(&self, snapshot: &gtk::gdk::Snapshot, width: f64, height: f64) {
            let photo = self.photo.borrow();
            let (Some(snapshot), Some(photo)) = (snapshot.downcast_ref::<gtk::Snapshot>(), &*photo)
            else {
                return;
            };
            let (tile, area) = (self.tile.get(), self.area.get());
            if tile.0 <= 0.0 || tile.1 <= 0.0 || photo.width() <= 0 || photo.height() <= 0 {
                return;
            }
            let covered = super::cover(area, f64::from(photo.width()), f64::from(photo.height()));
            snapshot.push_clip(&graphene(Rect::new(0.0, 0.0, width, height)));
            snapshot.save();
            snapshot.scale((width / tile.0) as f32, (height / tile.1) as f32);
            snapshot.append_scaled_texture(
                photo,
                gtk::gsk::ScalingFilter::Trilinear,
                &graphene(covered),
            );
            snapshot.restore();
            snapshot.pop();
        }
    }

    fn graphene(rect: Rect) -> gtk::graphene::Rect {
        gtk::graphene::Rect::new(
            rect.x as f32,
            rect.y as f32,
            rect.width as f32,
            rect.height as f32,
        )
    }

    #[derive(Default)]
    pub struct PhotoTile {
        pub shape: Cell<Shape>,
        pub roundness: Cell<u32>,
        /// The mask with the size, scale and roundness it was made for.
        mask: RefCell<Option<((i32, i32, i32, u32), gtk::gsk::RenderNode)>>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for PhotoTile {
        const NAME: &'static str = "PicHomePhotoTile";
        type Type = super::PhotoTile;
        type ParentType = gtk::Widget;

        fn class_init(class: &mut Self::Class) {
            class.set_layout_manager_type::<gtk::BinLayout>();
        }
    }

    impl ObjectImpl for PhotoTile {
        fn dispose(&self) {
            while let Some(child) = self.obj().first_child() {
                child.unparent();
            }
        }
    }

    impl PhotoTile {
        fn mask(&self) -> Option<gtk::gsk::RenderNode> {
            let obj = self.obj();
            let roundness = self.roundness.get();
            let scale = obj.scale_factor().max(1);
            let key = (obj.width(), obj.height(), scale, roundness);
            if let Some((made_for, mask)) = &*self.mask.borrow() {
                if *made_for == key {
                    return Some(mask.clone());
                }
            }
            let mask = crate::grid::hexagon_mask((key.0, key.1), roundness, scale)?;
            self.mask.replace(Some((key, mask.clone())));
            Some(mask)
        }
    }

    impl WidgetImpl for PhotoTile {
        fn contains(&self, x: f64, y: f64) -> bool {
            let obj = self.obj();
            match self.shape.get() {
                Shape::Hexagon => {
                    let size = (obj.width(), obj.height());
                    crate::grid::on_hexagon(size, self.roundness.get(), x, y)
                }
                _ => self.parent_contains(x, y),
            }
        }

        fn snapshot(&self, snapshot: &gtk::Snapshot) {
            let obj = self.obj();
            let (width, height) = (obj.width() as f32, obj.height() as f32);
            if width <= 0.0 || height <= 0.0 {
                return;
            }
            let cut = match self.shape.get() {
                Shape::Whole => false,
                Shape::Hexagon => {
                    let Some(mask) = self.mask() else {
                        return;
                    };
                    snapshot.push_mask(gtk::gsk::MaskMode::Alpha);
                    snapshot.append_node(&mask);
                    snapshot.pop();
                    true
                }
                Shape::Block { first, last } => {
                    let corner = |round: bool| {
                        let radius = if round { BLOCK_RADIUS } else { 0.0 };
                        gtk::graphene::Size::new(radius, radius)
                    };
                    let bounds = gtk::graphene::Rect::new(0.0, 0.0, width, height);
                    let (left, right) = (corner(first), corner(last));
                    snapshot.push_rounded_clip(&gtk::gsk::RoundedRect::new(
                        bounds, left, right, right, left,
                    ));
                    true
                }
            };
            self.parent_snapshot(snapshot);
            if cut {
                snapshot.pop();
            }
        }
    }

    pub struct Slot {
        pub tile: super::PhotoTile,
        pub picture: gtk::Picture,
        pub part: super::PhotoPart,
    }

    type Arrangement = Box<dyn Fn(f64, f64) -> Vec<Place>>;

    #[derive(Default)]
    pub struct Mosaic {
        pub slots: OnceCell<Vec<Slot>>,
        pub arrangement: RefCell<Option<Arrangement>>,
        pub places: RefCell<Vec<Place>>,
        pub photos: RefCell<Vec<Option<gtk::gdk::Texture>>>,
        /// Every tile shows a part of the first photo.
        pub spread: Cell<bool>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for Mosaic {
        const NAME: &'static str = "PicHomeMosaic";
        type Type = super::Mosaic;
        type ParentType = gtk::Widget;
    }

    impl ObjectImpl for Mosaic {
        fn dispose(&self) {
            while let Some(child) = self.obj().first_child() {
                child.unparent();
            }
        }
    }

    impl WidgetImpl for Mosaic {
        /// It takes the room it is given (`set_size_request`).
        fn measure(&self, _: gtk::Orientation, _: i32) -> (i32, i32, i32, i32) {
            (0, 0, -1, -1)
        }

        fn size_allocate(&self, width: i32, height: i32, _baseline: i32) {
            let places = match &*self.arrangement.borrow() {
                Some(arrange) => arrange(f64::from(width), f64::from(height)),
                None => Vec::new(),
            };
            for (index, slot) in self.slots.get().into_iter().flatten().enumerate() {
                let Some(place) = places.get(index) else {
                    slot.tile.set_child_visible(false);
                    continue;
                };
                slot.tile.set_child_visible(true);
                slot.tile.set_shape(place.shape);
                slot.part.set_place(place);
                let at = gtk::graphene::Point::new(place.tile.x as f32, place.tile.y as f32);
                slot.tile.allocate(
                    place.tile.width as i32,
                    place.tile.height as i32,
                    -1,
                    Some(gtk::gsk::Transform::new().translate(&at)),
                );
            }
            self.places.replace(places);
        }
    }
}

glib::wrapper! {
    pub struct PhotoPart(ObjectSubclass<imp::PhotoPart>)
        @implements gtk::gdk::Paintable;
}

glib::wrapper! {
    /// Cuts its one child to a [`Shape`].
    pub struct PhotoTile(ObjectSubclass<imp::PhotoTile>)
        @extends gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

glib::wrapper! {
    pub struct Mosaic(ObjectSubclass<imp::Mosaic>)
        @extends gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

/// A photo `width` × `height` scaled to cover `area`, centred; it is cropped,
/// never stretched.
fn cover(area: Rect, width: f64, height: f64) -> Rect {
    let scale = (area.width / width).max(area.height / height);
    let (w, h) = (width * scale, height * scale);
    Rect::new(
        area.x + (area.width - w) / 2.0,
        area.y + (area.height - h) / 2.0,
        w,
        h,
    )
}

impl PhotoPart {
    fn set_place(&self, place: &Place) {
        let imp = self.imp();
        let tile = (place.tile.width, place.tile.height);
        let area = Rect {
            x: place.photo.x - place.tile.x,
            y: place.photo.y - place.tile.y,
            ..place.photo
        };
        if imp.tile.replace(tile) != tile || imp.area.replace(area) != area {
            self.invalidate_contents();
        }
        imp.area.set(area);
    }
}

impl PhotoTile {
    /// `.home-cinema-tile` is what rises under the mouse (`photo_hover.rs`).
    pub fn new(child: &impl IsA<gtk::Widget>) -> Self {
        let tile: Self = glib::Object::new();
        tile.add_css_class("home-cinema-tile");
        child.as_ref().set_parent(&tile);
        tile
    }

    pub fn set_shape(&self, shape: Shape) {
        if self.imp().shape.replace(shape) != shape {
            self.queue_draw();
        }
    }

    pub fn set_roundness(&self, percent: u32) {
        if self.imp().roundness.replace(percent) != percent {
            self.queue_draw();
        }
    }
}

impl Mosaic {
    /// `open` gets the place in the row of photos of the one clicked; without
    /// it a click does nothing.
    pub fn new(most: usize, open: Option<Rc<dyn Fn(usize)>>) -> Self {
        let mosaic: Self = glib::Object::new();
        mosaic.add_css_class("home-mosaic");
        mosaic.set_overflow(gtk::Overflow::Hidden);
        let slots = (0..most)
            .map(|index| {
                let part: PhotoPart = glib::Object::new();
                let picture = gtk::Picture::for_paintable(&part);
                picture.set_can_shrink(true);
                picture.set_content_fit(gtk::ContentFit::Fill);
                picture.set_can_target(false);
                picture.add_css_class("home-mosaic-photo");
                let tile = PhotoTile::new(&picture);
                tile.set_parent(&mosaic);
                tile.set_can_target(false);
                crate::photo_zoom::follow_pointer(&tile, &picture);
                if let Some(open) = open.clone() {
                    tile.set_cursor_from_name(Some("pointer"));
                    let click = gtk::GestureClick::new();
                    let weak = mosaic.downgrade();
                    click.connect_released(move |click, _, x, y| {
                        let (Some(mosaic), Some(tile)) = (weak.upgrade(), click.widget()) else {
                            return;
                        };
                        if tile.contains(x, y) {
                            open(if mosaic.imp().spread.get() { 0 } else { index });
                        }
                    });
                    tile.add_controller(click);
                }
                imp::Slot {
                    tile,
                    picture,
                    part,
                }
            })
            .collect();
        let imp = mosaic.imp();
        let _ = imp.slots.set(slots);
        imp.photos.replace(vec![None; most]);
        mosaic
    }

    /// Where the tiles are in an area of the given width and height. Call
    /// `queue_allocate` when the answer changes for another reason.
    pub fn arrange(&self, places: impl Fn(f64, f64) -> Vec<Place> + 'static) {
        self.imp().arrangement.replace(Some(Box::new(places)));
        self.queue_allocate();
    }

    pub fn set_roundness(&self, percent: u32) {
        for slot in self.imp().slots.get().into_iter().flatten() {
            slot.tile.set_roundness(percent);
        }
    }

    /// Whether every tile shows a part of the first photo.
    pub fn set_spread(&self, spread: bool) {
        if self.imp().spread.replace(spread) != spread {
            self.show_photos();
            self.queue_allocate();
        }
    }

    pub fn show(&self, index: usize, photo: Option<gtk::gdk::Texture>) {
        self.imp().photos.borrow_mut()[index] = photo;
        self.show_photos();
    }

    fn show_photos(&self) {
        let imp = self.imp();
        let photos = imp.photos.borrow();
        for (index, slot) in imp.slots.get().into_iter().flatten().enumerate() {
            let photo = &photos[if imp.spread.get() { 0 } else { index }];
            if *slot.part.imp().photo.borrow() == *photo {
                continue;
            }
            slot.part.imp().photo.replace(photo.clone());
            slot.part.invalidate_contents();
            // A zoom under way goes on with it.
            crate::photo_zoom::show(&slot.picture, slot.part.upcast_ref());
            slot.tile.set_can_target(photo.is_some());
        }
    }

    /// The pixels that cover the area of a photo; none before the first
    /// layout or when it is not shown.
    pub fn photo_size(&self, index: usize) -> (u32, u32) {
        let imp = self.imp();
        if imp.spread.get() && index > 0 {
            return (0, 0);
        }
        let places = imp.places.borrow();
        places.get(index).map_or((0, 0), |place| {
            super::preview::physical(place.photo.width, place.photo.height, self.scale_factor())
        })
    }

    #[cfg(test)]
    pub fn tiles(&self) -> Vec<(PhotoTile, gtk::Picture)> {
        let slots = self.imp().slots.get().into_iter().flatten();
        slots
            .filter(|slot| slot.tile.is_child_visible())
            .map(|slot| (slot.tile.clone(), slot.picture.clone()))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_photo_covers_its_area_centred_and_in_proportion() {
        let area = Rect::new(10.0, 20.0, 100.0, 200.0);
        let wide = cover(area, 400.0, 200.0);
        assert_eq!(wide, Rect::new(-140.0, 20.0, 400.0, 200.0));
        let tall = cover(area, 100.0, 400.0);
        assert_eq!(tall, Rect::new(10.0, -80.0, 100.0, 400.0));
    }
}
