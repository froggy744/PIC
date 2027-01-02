//! The editor's **photostrip**: the photos Edit was opened from, under the
//! editor. A click saves the open photo's edits and edits the clicked photo
//! instead; `window/build.rs` does both through [`EditPhotostrip::attach`].
//!
//! It has no photos, and stays hidden, for a photo outside the library and
//! for one edited from a collage tile: neither has a list to move through.

use std::cell::{Cell, OnceCell, RefCell};
use std::collections::HashMap;
use std::rc::{Rc, Weak};

use gtk::{gdk, prelude::*};
use gtk4 as gtk;
use rusqlite::Connection;

use crate::grid::Gallery;
use crate::photo_object::PhotoObject;
use crate::photostrip::Photostrip;

pub(super) struct EditPhotostrip {
    strip: Rc<Photostrip>,
    photos: RefCell<Vec<PhotoObject>>,
    current: Cell<i64>,
    /// Turned on, and not in full screen or Immersive Mode.
    wanted: Cell<bool>,
    /// The gallery and what a click on another photo does.
    attached: OnceCell<(Weak<Gallery>, Box<dyn Fn(i64)>)>,
}

impl EditPhotostrip {
    pub(super) fn new(connection: &Rc<RefCell<Connection>>) -> Rc<Self> {
        Rc::new_cyclic(|this: &Weak<Self>| {
            let this = this.clone();
            let strip = super::viewer_photostrip::new_strip(connection, move |position, _| {
                if let Some(this) = this.upgrade() {
                    this.clicked(position);
                }
            });
            Self {
                strip,
                photos: RefCell::default(),
                current: Cell::new(0),
                wanted: Cell::new(false),
                attached: OnceCell::new(),
            }
        })
    }

    pub(super) fn attach(&self, gallery: &Rc<Gallery>, edit: impl Fn(i64) + 'static) {
        let attached = (Rc::downgrade(gallery), Box::new(edit) as Box<dyn Fn(i64)>);
        assert!(self.attached.set(attached).is_ok(), "attached once");
    }

    pub(super) fn root(&self) -> &gtk::Box {
        &self.strip.root
    }

    pub(super) fn photos(&self) -> Vec<PhotoObject> {
        self.photos.borrow().clone()
    }

    /// The editor opened on `id`, one of `photos`.
    pub(super) fn show(&self, photos: Vec<PhotoObject>, id: i64) {
        self.photos.replace(photos);
        self.current.set(id);
        self.update();
        self.sync(self.wanted.get(), false);
    }

    /// Photos changed (marks, edits). A rebuilt gallery has new objects for
    /// them, and only those get later changes.
    pub(super) fn refresh(&self) {
        if !self.strip.root.is_mapped() {
            return;
        }
        if let Some(gallery) = self.attached.get().and_then(|it| it.0.upgrade()) {
            let fresh: HashMap<i64, PhotoObject> = gallery
                .photo_objects()
                .into_iter()
                .map(|photo| (photo.id(), photo))
                .collect();
            for photo in self.photos.borrow_mut().iter_mut() {
                if let Some(fresh) = fresh.get(&photo.id()) {
                    *photo = fresh.clone();
                }
            }
        }
        self.update();
    }

    /// There are photos to move through.
    pub(super) fn has_list(&self) -> bool {
        self.photos.borrow().len() > 1
    }

    /// The strip is `wanted`, at the current height; `animated` slides it.
    pub(super) fn sync(&self, wanted: bool, animated: bool) {
        self.wanted.set(wanted);
        self.strip.fit_height();
        self.strip.reveal(wanted && self.has_list(), animated);
    }

    /// The strip's thumbnail of `id`, with its edits.
    pub(super) fn thumbnail(&self, id: i64) -> Option<gdk::Paintable> {
        let position = self.position(id)?;
        self.strip
            .thumbnail(position)
            .map(|texture| texture.upcast())
    }

    fn position(&self, id: i64) -> Option<usize> {
        self.photos.borrow().iter().position(|it| it.id() == id)
    }

    fn update(&self) {
        let position = self.position(self.current.get()).unwrap_or_default();
        self.strip.show(self.photos(), position);
    }

    fn clicked(&self, position: usize) {
        // A video cannot be edited.
        let photo = self.photos.borrow().get(position).cloned();
        let id = photo
            .filter(|photo| !photo.is_clip())
            .map(|photo| photo.id());
        if let (Some(id), Some((_, edit))) = (id, self.attached.get()) {
            if id != self.current.get() {
                edit(id);
            }
        }
    }
}
