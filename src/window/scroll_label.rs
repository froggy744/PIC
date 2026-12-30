//! The label beside the scrollbar while it is dragged: where in the gallery
//! the page on screen is. What the photos are sorted by, large, and the folder
//! of the first photo below it. The words are `photo_sort::place_in`; it
//! looks the same in every theme (`.scroll-label` in `photo_wall.css`).
//!
//! It follows the pages of the drag (`grid/calm_drag.rs`): new words only with
//! a new page, no thumbnail and no database. Settings > Interface turns it off.

use std::cell::Cell;
use std::rc::Rc;

use gtk::prelude::*;
use gtk::{graphene, pango};
use gtk4 as gtk;
use rusqlite::Connection;

use crate::grid::Gallery;
use crate::photo_object::PhotoObject;

/// The label's size in pixels. By the gallery, not by the words, or it would
/// change with every folder name.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Size {
    width: i32,
    /// The text of the place and of the folder.
    place: i32,
    folder: i32,
    /// Around the text: at the sides, above and below.
    sides: i32,
    ends: i32,
}

/// The gallery's width with PIC maximised at 1366 and at 2560 pixels.
const SMALL_GALLERY: f64 = 1150.0;
const LARGE_GALLERY: f64 = 2230.0;

/// About a tenth of the gallery, but no text too small to read.
fn size_for(gallery: i32) -> Size {
    let grown =
        ((f64::from(gallery) - SMALL_GALLERY) / (LARGE_GALLERY - SMALL_GALLERY)).clamp(0.0, 1.0);
    let between = |small: f64, large: f64| (small + (large - small) * grown).round() as i32;
    Size {
        width: between(136.0, 230.0),
        place: between(14.0, 18.0),
        folder: between(11.0, 13.0),
        sides: between(10.0, 16.0),
        ends: between(6.0, 9.0),
    }
}

const GAP: f32 = 12.0;

const SETTING: &str = "scroll-label";

thread_local! {
    static WANTED: Cell<bool> = const { Cell::new(true) };
}

/// The library's saved choice; on when none is saved.
pub(crate) fn saved(connection: &Connection) -> bool {
    crate::settings::saved_bool(connection, SETTING).unwrap_or(true)
}

pub(crate) fn save(connection: &Connection, wanted: bool) -> anyhow::Result<()> {
    crate::db::set_setting(connection, SETTING, &wanted.to_string())?;
    apply(wanted);
    Ok(())
}

/// Show the label from now on, or not, without saving.
pub(crate) fn apply(wanted: bool) {
    WANTED.set(wanted);
}

pub(super) struct ScrollLabel {
    overlay: gtk::Overlay,
    root: gtk::Box,
    place: gtk::Label,
    folder: gtk::Label,
    /// The page the words are about; `None` when the scrollbar is not held.
    page: Cell<Option<f64>>,
    /// The middle of the scrollbar's handle, and the scrollbar's left edge.
    beside: Cell<(f32, f32)>,
}

impl ScrollLabel {
    /// Lies over the gallery in `overlay`; hidden until [`Self::follow`].
    pub(super) fn new(overlay: &gtk::Overlay) -> Rc<Self> {
        let line = |class: &str| {
            let label = gtk::Label::new(None);
            label.set_xalign(0.0);
            label.set_ellipsize(pango::EllipsizeMode::End);
            label.add_css_class(class);
            label
        };
        let (place, folder) = (line("place"), line("folder"));
        let root = gtk::Box::new(gtk::Orientation::Vertical, 1);
        root.add_css_class("scroll-label");
        root.set_can_target(false);
        root.append(&place);
        root.append(&folder);
        overlay.add_overlay(&root);
        let this = Rc::new(Self {
            overlay: overlay.clone(),
            root,
            place,
            folder,
            page: Cell::default(),
            beside: Cell::default(),
        });
        let weak = Rc::downgrade(&this);
        overlay.connect_get_child_position(move |overlay, child| {
            let this = weak.upgrade().filter(|this| child == &this.root)?;
            let width = child.measure(gtk::Orientation::Horizontal, -1).1;
            let height = child.measure(gtk::Orientation::Vertical, width).1;
            let (middle, left) = this.beside.get();
            Some(gtk::gdk::Rectangle::new(
                (left - GAP) as i32 - width,
                top(middle, height, overlay.height()),
                width,
                height,
            ))
        });
        this
    }

    /// Once a frame. `words`: the place in the gallery of its first photo on
    /// screen, by how far down the page is (0 to 1).
    pub(super) fn follow(
        &self,
        gallery: &Gallery,
        scroller: &gtk::ScrolledWindow,
        words: impl FnOnce(&PhotoObject, f64) -> String,
    ) {
        let page = gallery.dragged_page().filter(|_| WANTED.get());
        let before = self.page.replace(page);
        let Some(y) = page else {
            if before.is_some() {
                self.root.remove_css_class("shown");
            }
            return;
        };
        if before != page {
            let Some(photo) = gallery.first_photo_of_page(y) else {
                return;
            };
            let scroll = scroller.vadjustment();
            let way = (scroll.upper() - scroll.page_size() - scroll.lower()).max(1.0);
            self.place
                .set_text(&words(&photo, ((y - scroll.lower()) / way).clamp(0.0, 1.0)));
            self.folder.set_text(&photo.with_path(folder_of));
        }
        if before.is_none() {
            self.fit(size_for(scroller.width()));
            self.root.add_css_class("shown");
        }
        if let Some(beside) = self.handle(scroller) {
            if self.beside.replace(beside) != beside {
                self.overlay.queue_allocate();
            }
        }
    }

    fn fit(&self, size: Size) {
        self.root.set_size_request(size.width, -1);
        for (label, text) in [(&self.place, size.place), (&self.folder, size.folder)] {
            let attributes = pango::AttrList::new();
            attributes.insert(pango::AttrSize::new_size_absolute(text * pango::SCALE));
            label.set_attributes(Some(&attributes));
            label.set_margin_start(size.sides);
            label.set_margin_end(size.sides);
        }
        self.place.set_margin_top(size.ends);
        self.folder.set_margin_bottom(size.ends);
    }

    fn handle(&self, scroller: &gtk::ScrolledWindow) -> Option<(f32, f32)> {
        let range = scroller
            .vscrollbar()
            .first_child()
            .and_downcast::<gtk::Range>()?;
        let (start, end) = range.slider_range();
        let middle = graphene::Point::new(0.0, (start + end) as f32 / 2.0);
        let at = range.compute_point(&self.overlay, &middle)?;
        Some((at.y(), at.x()))
    }
}

/// Where the label begins: in the middle beside the handle, inside the gallery.
fn top(middle: f32, height: i32, room: i32) -> i32 {
    let last = (room - height - GAP as i32).max(0);
    (middle as i32 - height / 2).clamp((GAP as i32).min(last), last)
}

/// The name of the folder a photo lies in.
fn folder_of(path: &str) -> String {
    path.rsplit_once('/')
        .map(|(folder, _)| crate::db::folder_name(folder))
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_label_stays_inside_the_gallery() {
        assert_eq!(top(400.0, 60, 900), 370);
        assert_eq!(top(20.0, 60, 900), 12);
        assert_eq!(top(890.0, 60, 900), 828);
        assert_eq!(top(20.0, 60, 40), 0);
    }

    #[test]
    fn the_label_grows_with_the_gallery_and_stays_readable() {
        let [small, middle, large] = [1165, 1677, 2234].map(size_for);
        assert_eq!((small.width, small.place, small.folder), (137, 14, 11));
        assert_eq!((large.width, large.place, large.folder), (230, 18, 13));
        assert!((170..200).contains(&middle.width), "{middle:?}");
        assert_eq!(size_for(500), size_for(1150));
        assert_eq!(size_for(5000), large);
    }

    #[test]
    fn the_folder_is_the_one_the_photo_lies_in() {
        assert_eq!(folder_of("/pics/Beach weekend/DSC_1.NEF"), "Beach weekend");
        assert_eq!(folder_of("smb://nas/pics/Road%20trip/a.jpg"), "Road trip");
    }
}
