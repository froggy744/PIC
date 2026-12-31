//! The Collages page: every saved collage as a card that opens it for
//! editing, exported or not (`db::collages`). The window decides what opening
//! does; this page lists, duplicates and deletes.
mod card;
mod cards;
mod history;
mod menu;

use std::cell::RefCell;
use std::rc::Rc;

use adw::prelude::*;
use gtk4 as gtk;
use libadwaita as adw;
use rusqlite::Connection;

use crate::db::{self, CollageKey};

use cards::CollageCards;
pub use history::{history_photos, HistoryCollages};

/// From a card's outside to its picture: its padding and the grid's own.
const CARD_INSET: i32 = 11;

#[derive(Clone)]
pub struct CollageActions {
    pub open: Rc<dyn Fn(CollageKey)>,
    pub create: Rc<dyn Fn()>,
    /// A collage was added or deleted here: every list and count of them is
    /// to be refreshed.
    pub changed: Rc<dyn Fn()>,
}

pub struct CollagesPage {
    pub root: gtk::ScrolledWindow,
    stack: gtk::Stack,
    count: gtk::Label,
    cards: Rc<CollageCards>,
}

impl CollagesPage {
    pub fn new(connection: Rc<RefCell<Connection>>, actions: CollageActions) -> Rc<Self> {
        let title = gtk::Label::new(Some("Collages"));
        title.add_css_class("collages-title");
        let count = gtk::Label::new(None);
        count.add_css_class("dim-label");
        count.set_hexpand(true);
        count.set_xalign(0.0);
        let create = gtk::Button::with_label("New Collage");
        create.add_css_class("suggested-action");
        let header = gtk::Box::new(gtk::Orientation::Horizontal, 12);
        header.append(&title);
        header.append(&count);
        header.append(&create);
        // In line with the pictures: a card has room around its own.
        header.set_margin_start(CARD_INSET);
        header.set_margin_end(CARD_INSET);

        let cards = CollageCards::new(connection, actions.clone());

        let empty = adw::StatusPage::builder()
            .icon_name(crate::toolbar_action::icons::COLLAGE)
            .title("No Collages Yet")
            .description("Every collage you make is kept here, so you can change it later. You do not have to export it.")
            .vexpand(true)
            .build();
        let stack = gtk::Stack::new();
        stack.set_vhomogeneous(false);
        stack.add_named(&cards.root, Some("cards"));
        stack.add_named(&empty, Some("empty"));

        let content = gtk::Box::new(gtk::Orientation::Vertical, 22);
        content.add_css_class("collages-page");
        content.set_margin_top(28);
        content.set_margin_bottom(32);
        content.set_margin_start(32 - CARD_INSET);
        content.set_margin_end(32 - CARD_INSET);
        content.append(&header);
        content.append(&stack);
        let root = gtk::ScrolledWindow::builder()
            .hscrollbar_policy(gtk::PolicyType::Never)
            .child(&content)
            .build();

        let page = Rc::new(Self {
            root,
            stack,
            count,
            cards,
        });
        let weak = Rc::downgrade(&page);
        page.root.connect_map(move |_| {
            if let Some(page) = weak.upgrade() {
                page.refresh();
            }
        });
        create.connect_clicked(move |_| (actions.create)());
        page
    }

    /// List the collages again, when the page is on screen; it does so by
    /// itself every time it is shown.
    pub fn refresh(self: &Rc<Self>) {
        if !self.root.is_mapped() {
            return;
        }
        let collages = self.cards.read(db::collages);
        self.count.set_text(&collages.len().to_string());
        let shown = if collages.is_empty() {
            "empty"
        } else {
            "cards"
        };
        self.stack.set_visible_child_name(shown);
        self.cards.fill(collages);
    }
}
