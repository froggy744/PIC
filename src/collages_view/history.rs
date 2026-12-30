//! History's collages that were never exported, as cards: one row above the
//! photos, or the whole page when there are no photos.
use std::cell::RefCell;
use std::rc::Rc;

use gtk4 as gtk;
use gtk4::prelude::*;
use rusqlite::Connection;

use super::cards::CollageCards;
use super::{CollageActions, CARD_INSET};
use crate::db;

pub struct HistoryCollages {
    pub root: gtk::ScrolledWindow,
    cards: Rc<CollageCards>,
}

impl HistoryCollages {
    pub fn new(connection: Rc<RefCell<Connection>>, actions: CollageActions) -> Self {
        let cards = CollageCards::new(connection, actions);
        cards.root.set_margin_top(8);
        cards.root.set_margin_bottom(12);
        // In line with the History heading above.
        cards.root.set_margin_start(18 - CARD_INSET);
        cards.root.set_margin_end(18 - CARD_INSET);
        let root = gtk::ScrolledWindow::builder().child(&cards.root).build();
        root.add_css_class("collages-page");
        root.set_visible(false);
        crate::window::wheel_scrolls_sideways(&root);
        Self { root, cards }
    }

    pub fn hide(&self) {
        if self.root.is_visible() {
            self.root.set_visible(false);
            self.cards.clear();
        }
    }

    pub fn show_row(&self) {
        self.root
            .set_policy(gtk::PolicyType::Automatic, gtk::PolicyType::Never);
        self.root.set_vexpand(false);
        self.cards.fill_row(self.cards.read(db::history_drafts));
        self.root.set_visible(true);
    }

    pub fn show_page(&self) {
        self.root
            .set_policy(gtk::PolicyType::Never, gtk::PolicyType::Automatic);
        self.root.set_vexpand(true);
        self.cards.fill(self.cards.read(db::history_drafts));
        self.root.set_visible(true);
    }
}
