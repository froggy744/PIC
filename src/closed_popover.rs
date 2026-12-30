//! Closed popovers: a menu built each time it opens leaves the screen and
//! memory when it closes.

use gtk4 as gtk;
use gtk4::glib;
use gtk4::prelude::*;

/// Take a closed popover off its parent and let go of what it shows. For
/// `connect_closed`. Its items usually hold the popover, to close it; with
/// its child still in place, each opened menu stayed in memory.
pub(crate) fn free(popover: &gtk::Popover) {
    // The chosen item may still be running its action. That can remove the
    // parent: held here, since a popover does not hold it and GTK crashes on
    // one whose parent is gone.
    let popover = popover.clone();
    let parent = popover.parent();
    glib::idle_add_local_once(move || {
        if popover.parent().is_some() {
            popover.unparent();
        }
        drop(parent);
        popover.set_child(None::<&gtk::Widget>);
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "requires a GTK display; run with --ignored --test-threads=1"]
    fn a_closed_menu_is_freed_though_its_items_hold_it() {
        gtk::init().unwrap();
        let settle = |done: &dyn Fn() -> bool| {
            let until = std::time::Instant::now() + std::time::Duration::from_secs(3);
            while !done() && std::time::Instant::now() < until {
                glib::MainContext::default().iteration(false);
            }
            done()
        };
        let anchor = gtk::Box::new(gtk::Orientation::Vertical, 0);
        let window = gtk::Window::builder().child(&anchor).build();
        window.present();
        let menu = gtk::Popover::new();
        let item = gtk::Button::with_label("Item");
        let held = menu.clone();
        item.connect_clicked(move |_| held.popdown());
        menu.set_child(Some(&item));
        menu.set_parent(&anchor);
        menu.connect_closed(free);
        menu.popup();
        assert!(settle(&|| menu.is_mapped()));
        item.emit_clicked();
        let menu = {
            let weak = menu.downgrade();
            drop((menu, item));
            weak
        };
        assert!(settle(&|| menu.upgrade().is_none()), "the menu is kept");
    }

    /// Duplicating a collage lists the cards again: the one with the menu goes
    /// while the menu closes.
    #[test]
    #[ignore = "requires a GTK display; run with --ignored --test-threads=1"]
    fn a_menu_outlives_the_button_its_action_removes() {
        gtk::init().unwrap();
        let list = gtk::Box::new(gtk::Orientation::Vertical, 0);
        let window = gtk::Window::builder().child(&list).build();
        window.present();
        let card = gtk::Button::with_label("Card");
        list.append(&card);
        let menu = gtk::Popover::new();
        menu.set_parent(&card);
        menu.connect_closed(free);
        menu.popup();
        while !menu.is_mapped() {
            glib::MainContext::default().iteration(true);
        }
        menu.popdown();
        list.remove(&card);
        let gone = card.downgrade();
        drop(card);
        while glib::MainContext::default().iteration(false) {}
        assert!(menu.parent().is_none());
        assert!(gone.upgrade().is_none(), "the button is kept");
    }
}
