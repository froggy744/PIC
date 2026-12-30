//! History's All | Collages | Photos switch: a heading row above the grid,
//! shown only while History is browsed without a search.
//!
//! The photo-list pipeline decides what it shows ([`HistorySwitchState`]:
//! the chosen kind and every kind's count, from the same photos as the grid),
//! and every applied list reaches [`show`]. A click only stores the kind (the
//! session setting `BrowseScope::load` reads) and asks for a grid refresh, so
//! the grid, the counts and the switch never disagree.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use gtk::prelude::*;
use gtk4 as gtk;

use super::photo_list::HistorySwitchState;
use crate::db::HistoryKind;

const KINDS: [(HistoryKind, &str); 3] = [
    (HistoryKind::All, "All"),
    (HistoryKind::Collages, "Collages"),
    (HistoryKind::Photos, "Photos"),
];

struct HistorySwitch {
    root: gtk::Box,
    buttons: Vec<(HistoryKind, gtk::ToggleButton, gtk::Label)>,
    /// Told what is shown, for the collage cards below the switch.
    shown: Rc<dyn Fn(Option<HistorySwitchState>)>,
    /// Set while [`show`] writes the buttons, so their handlers stay quiet.
    syncing: Cell<bool>,
}

thread_local! {
    static SWITCH: RefCell<Option<Rc<HistorySwitch>>> = const { RefCell::new(None) };
}

/// Build the heading row. `choose` runs when the user picks another kind,
/// `shown` after every [`show`].
pub(super) fn build(
    choose: Rc<dyn Fn(HistoryKind)>,
    shown: Rc<dyn Fn(Option<HistorySwitchState>)>,
) -> gtk::Widget {
    let root = gtk::Box::new(gtk::Orientation::Horizontal, 16);
    root.add_css_class("history-switch-bar");
    root.set_margin_top(12);
    root.set_margin_bottom(4);
    root.set_margin_start(18);
    root.set_margin_end(18);
    root.set_visible(false);
    let title = gtk::Label::new(Some("History"));
    title.add_css_class("title-2");
    root.append(&title);

    let group = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    group.add_css_class("linked");
    group.set_valign(gtk::Align::Center);
    let mut buttons = Vec::new();
    let mut first: Option<gtk::ToggleButton> = None;
    for (kind, name) in KINDS {
        let content = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        content.append(&gtk::Label::new(Some(name)));
        let count = gtk::Label::new(None);
        count.add_css_class("dim-label");
        count.add_css_class("numeric");
        content.append(&count);
        let button = gtk::ToggleButton::new();
        button.set_child(Some(&content));
        button.set_tooltip_text(Some(match kind {
            HistoryKind::All => "Show every edited photo and collage",
            HistoryKind::Collages => "Show only collages",
            HistoryKind::Photos => "Show only edited photos",
        }));
        if let Some(first) = &first {
            button.set_group(Some(first));
        } else {
            first = Some(button.clone());
        }
        group.append(&button);
        buttons.push((kind, button, count));
    }
    root.append(&group);

    let switch = Rc::new(HistorySwitch {
        root: root.clone(),
        buttons,
        shown,
        syncing: Cell::new(false),
    });
    for (kind, button, _) in &switch.buttons {
        let kind = *kind;
        let weak = Rc::downgrade(&switch);
        let choose = choose.clone();
        button.connect_toggled(move |button| {
            let Some(switch) = weak.upgrade() else {
                return;
            };
            if button.is_active() && !switch.syncing.get() {
                choose(kind);
            }
        });
    }
    SWITCH.with(|slot| slot.replace(Some(switch)));
    root.upcast()
}

/// Show `state`, or hide the row (`None`: not History, or a search).
pub(super) fn show(state: Option<HistorySwitchState>) {
    SWITCH.with(|slot| {
        let Some(switch) = slot.borrow().clone() else {
            return;
        };
        (switch.shown)(state);
        let Some(state) = state else {
            switch.root.set_visible(false);
            return;
        };
        switch.syncing.set(true);
        for (kind, button, count) in &switch.buttons {
            count.set_label(
                &match kind {
                    HistoryKind::All => state.all,
                    HistoryKind::Collages => state.collages,
                    HistoryKind::Photos => state.photos,
                }
                .to_string(),
            );
            if *kind == state.kind {
                button.set_active(true);
            }
        }
        switch.syncing.set(false);
        switch.root.set_visible(true);
    });
}
