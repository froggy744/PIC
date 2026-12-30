//! The widget of one group heading. What it says is decided in `heading`.

use std::cell::RefCell;
use std::rc::Rc;

use gtk::prelude::*;
use gtk4 as gtk;

use super::heading::{Heading, TEXT_HEIGHT};

#[derive(Clone)]
pub(super) struct HeadingWidget {
    pub root: gtk::Box,
    title: gtk::Label,
    details: gtk::Label,
    shown: Rc<RefCell<Heading>>,
}

impl HeadingWidget {
    pub fn new() -> Self {
        let line = |class: &str| {
            let label = gtk::Label::new(None);
            label.set_xalign(0.0);
            label.set_ellipsize(gtk::pango::EllipsizeMode::End);
            // The themes colour `section-heading` for the photos' background.
            label.add_css_class("section-heading");
            label.add_css_class(class);
            label
        };
        let title = line("group-title");
        let details = line("group-details");
        let bar = gtk::Box::new(gtk::Orientation::Vertical, 0);
        bar.add_css_class("group-bar");
        let lines = gtk::Box::new(gtk::Orientation::Vertical, 2);
        lines.set_hexpand(true);
        lines.set_valign(gtk::Align::Center);
        lines.append(&title);
        lines.append(&details);
        let root = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        root.add_css_class("group-heading");
        root.append(&bar);
        root.append(&lines);
        Self {
            root,
            title,
            details,
            shown: Rc::default(),
        }
    }

    /// Called for every frame of a scroll, so only a change reaches GTK.
    pub fn show(&self, heading: &Heading, width: i32) {
        self.root.set_size_request(width, TEXT_HEIGHT as i32);
        if *self.shown.borrow() == *heading {
            return;
        }
        self.title.set_text(&heading.title);
        self.details.set_text(&heading.details);
        self.root.set_tooltip_text(heading.path.as_deref());
        self.shown.replace(heading.clone());
    }
}
