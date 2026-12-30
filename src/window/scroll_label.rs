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

/// Fixed, or the label would change its size with every folder name.
const WIDTH: i32 = 230;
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
        root.set_size_request(WIDTH, -1);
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
            self.root.add_css_class("shown");
        }
        if let Some(beside) = self.handle(scroller) {
            if self.beside.replace(beside) != beside {
                self.overlay.queue_allocate();
            }
        }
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
    fn the_folder_is_the_one_the_photo_lies_in() {
        assert_eq!(folder_of("/pics/Beach weekend/DSC_1.NEF"), "Beach weekend");
        assert_eq!(folder_of("smb://nas/pics/Road%20trip/a.jpg"), "Road trip");
    }
}
