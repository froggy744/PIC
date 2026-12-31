//! The right-click menu of a collage, on its card and on its tile in History.
use std::cell::RefCell;
use std::rc::Rc;

use adw::prelude::*;
use gtk4 as gtk;
use gtk4::{gdk, gio};
use libadwaita as adw;
use rusqlite::Connection;

use super::CollageActions;
use crate::db::{self, CollageKey, SavedCollage};
use crate::right_click_menu::RightClickMenu;

#[derive(Clone)]
pub(super) struct CollageMenu {
    connection: Rc<RefCell<Connection>>,
    actions: CollageActions,
}

impl CollageMenu {
    pub(super) fn new(connection: Rc<RefCell<Connection>>, actions: CollageActions) -> Self {
        Self {
            connection,
            actions,
        }
    }

    /// Open it on `parent`, at `point` when the mouse asked for it.
    pub(super) fn popup(
        &self,
        parent: &gtk::Widget,
        point: Option<(f64, f64)>,
        collage: &SavedCollage,
    ) {
        let popover = gtk::Popover::new();
        popover.set_has_arrow(false);
        // The card or tile can be gone when a dialog opens; its window is not.
        let window = parent.root().map(|root| root.upcast::<gtk::Widget>());
        self.fill(&popover, window.as_ref(), collage);
        popover.set_parent(parent);
        if let Some((x, y)) = point {
            popover.set_pointing_to(Some(&gdk::Rectangle::new(x as i32, y as i32, 1, 1)));
        }
        popover.connect_closed(crate::closed_popover::free);
        popover.popup();
    }

    fn fill(&self, popover: &gtk::Popover, window: Option<&gtk::Widget>, collage: &SavedCollage) {
        let menu = RightClickMenu::fill(popover);
        let window = window.map(|window| window.downgrade()).unwrap_or_default();
        let item = |label: &str, action: fn(&Self, &gtk::Widget, &SavedCollage)| {
            let (this, window, collage) = (self.clone(), window.clone(), collage.clone());
            menu.item(label, move || {
                if let Some(window) = window.upgrade() {
                    action(&this, &window, &collage);
                }
            });
        };
        item("Edit Collage", |menu, _, collage| {
            (menu.actions.open)(collage.key)
        });
        item("Duplicate", |menu, window, collage| {
            let saved = db::save_collage(&menu.connection.borrow(), None, &collage.draft);
            menu.show_change(window, saved.map(|_| ()), "Could not duplicate the collage");
        });
        if matches!(collage.key, CollageKey::Exported(_)) {
            item("Show in Folder", |_, _, collage| {
                if let Some(path) = &collage.picture {
                    crate::platform::reveal_file(&gio::File::for_path(path));
                }
            });
        }
        menu.separator();
        item("Delete Collage…", Self::confirm_delete);
    }

    fn confirm_delete(&self, window: &gtk::Widget, collage: &SavedCollage) {
        let dialog = adw::AlertDialog::new(
            Some("Delete Collage?"),
            Some(match collage.key {
                CollageKey::Exported(_) => "You can no longer edit this collage. The exported picture and the photos in it stay in your library.",
                CollageKey::Draft(_) => "This collage was not exported. The photos in it stay in your library.",
            }),
        );
        dialog.add_response("cancel", "Cancel");
        dialog.add_response("delete", "Delete Collage");
        dialog.set_response_appearance("delete", adw::ResponseAppearance::Destructive);
        dialog.set_default_response(Some("cancel"));
        dialog.set_close_response("cancel");
        let (menu, parent, key) = (self.clone(), window.downgrade(), collage.key);
        dialog.choose(Some(window), None::<&gio::Cancellable>, move |response| {
            let Some(window) = parent.upgrade().filter(|_| response == "delete") else {
                return;
            };
            let deleted = db::delete_collage(&menu.connection.borrow(), key);
            menu.show_change(&window, deleted, "Could not delete the collage");
        });
    }

    fn show_change(&self, window: &gtk::Widget, result: anyhow::Result<()>, failure: &str) {
        if let Err(error) = result {
            let dialog = adw::AlertDialog::new(Some(failure), Some(&error.to_string()));
            dialog.add_response("close", "Close");
            dialog.present(Some(window));
            return;
        }
        (self.actions.changed)();
    }
}
