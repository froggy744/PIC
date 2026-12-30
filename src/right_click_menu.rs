//! Right-click menus: one look, one highlight that glides between the items
//! (`row_glide`), and the same keys in each. A caller lists the items. The
//! photo menu, an overlay with its own way of opening, takes only its items
//! and highlight from here.

use crate::row_glide::{KeyMove, RowGlide};
use gtk4 as gtk;
use gtk4::prelude::*;
use gtk4::{gdk, glib};
use std::cell::Cell;

/// How long a menu takes to appear, in seconds.
const APPEAR: f64 = 0.125;
/// A long list scrolls above this height, in pixels.
const LONG_LIST: i32 = 360;

/// What a key does in a menu.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum MenuKey {
    Move(KeyMove),
    Choose,
}

pub(crate) fn menu_key(key: gdk::Key) -> Option<MenuKey> {
    use gdk::Key;
    Some(match key {
        Key::Down | Key::KP_Down | Key::Tab => MenuKey::Move(KeyMove::Next),
        Key::Up | Key::KP_Up | Key::ISO_Left_Tab => MenuKey::Move(KeyMove::Previous),
        Key::Home | Key::KP_Home => MenuKey::Move(KeyMove::First),
        Key::End | Key::KP_End => MenuKey::Move(KeyMove::Last),
        Key::Return | Key::KP_Enter | Key::space => MenuKey::Choose,
        _ => return None,
    })
}

/// An item of a menu, put at the end of `list`.
pub(crate) fn append_item(list: &RowGlide, label: &str) -> gtk::Button {
    let text = gtk::Label::new(Some(label));
    text.set_xalign(0.0);
    text.set_hexpand(true);
    let button = gtk::Button::builder()
        .child(&text)
        .focus_on_click(false)
        .css_classes(["flat", "right-click-menu-item"])
        .build();
    list.append(&button);
    button
}

/// A menu being listed into a popover.
pub(crate) struct RightClickMenu {
    popover: glib::WeakRef<gtk::Popover>,
    list: RowGlide,
}

impl RightClickMenu {
    /// Make `popover`, not open yet, a right-click menu without items.
    pub(crate) fn fill(popover: &gtk::Popover) -> Self {
        let list = RowGlide::for_items();
        popover.set_child(Some(&list));
        Self::with_list(popover, list)
    }

    /// The same for a list that may be long: it scrolls.
    pub(crate) fn fill_scrolling(popover: &gtk::Popover) -> Self {
        let list = RowGlide::for_items();
        let scroll = gtk::ScrolledWindow::new();
        scroll.set_policy(gtk::PolicyType::Never, gtk::PolicyType::Automatic);
        scroll.set_propagate_natural_width(true);
        scroll.set_propagate_natural_height(true);
        scroll.set_max_content_height(LONG_LIST);
        list.wait_for_scroll(&scroll.vadjustment());
        scroll.set_child(Some(&list));
        popover.set_child(Some(&scroll));
        Self::with_list(popover, list)
    }

    fn with_list(popover: &gtk::Popover, list: RowGlide) -> Self {
        popover.add_css_class("right-click-menu");
        take_keys(&list, popover);
        popover.connect_map(appear);
        Self {
            popover: popover.downgrade(),
            list,
        }
    }

    /// Add an item: choosing it closes the menu, then runs `action`.
    pub(crate) fn item(&self, label: &str, action: impl Fn() + 'static) -> gtk::Button {
        let button = append_item(&self.list, label);
        let popover = self.popover.clone();
        button.connect_clicked(move |_| {
            if let Some(popover) = popover.upgrade() {
                popover.popdown();
            }
            action();
        });
        button
    }

    /// Add an item for a window action. It runs before the menu closes: a
    /// closed menu has left the window and cannot reach `win.` actions.
    pub(crate) fn window_item(
        &self,
        label: &str,
        action: &'static str,
        target: glib::Variant,
    ) -> gtk::Button {
        let button = append_item(&self.list, label);
        let popover = self.popover.clone();
        button.connect_clicked(move |button| {
            let _ = button.activate_action(action, Some(&target));
            if let Some(popover) = popover.upgrade() {
                popover.popdown();
            }
        });
        button
    }

    /// What the menu is about, above its items.
    pub(crate) fn heading(&self, text: &str) {
        let heading = gtk::Label::new(Some(text));
        heading.set_xalign(0.0);
        heading.add_css_class("heading");
        heading.add_css_class("right-click-menu-heading");
        self.list.append(&heading);
    }

    pub(crate) fn separator(&self) {
        self.list
            .append(&gtk::Separator::new(gtk::Orientation::Horizontal));
    }
}

/// Fade the menu in as it opens.
fn appear(popover: &gtk::Popover) {
    if !popover.settings().is_gtk_enable_animations() {
        return;
    }
    popover.set_opacity(0.0);
    let started = Cell::new(None);
    popover.add_tick_callback(move |popover, clock| {
        let now = clock.frame_time();
        let since = now - started.get().unwrap_or(now);
        started.set(started.get().or(Some(now)));
        let progress = (since as f64 / 1e6 / APPEAR).clamp(0.0, 1.0);
        popover.set_opacity(progress * progress * (3.0 - 2.0 * progress));
        if progress < 1.0 {
            glib::ControlFlow::Continue
        } else {
            glib::ControlFlow::Break
        }
    });
}

fn take_keys(list: &RowGlide, popover: &gtk::Popover) {
    let keys = gtk::EventControllerKey::new();
    keys.set_propagation_phase(gtk::PropagationPhase::Capture);
    let weak = list.downgrade();
    keys.connect_key_pressed(move |_, key, _, _| {
        let (Some(list), Some(key)) = (weak.upgrade(), menu_key(key)) else {
            return glib::Propagation::Proceed;
        };
        match key {
            MenuKey::Move(to) => focus_moved(&list, to),
            // Only what is highlighted: GTK's focus is on the first item
            // from the start.
            MenuKey::Choose => {
                if let Some(item) = list.current_item() {
                    item.emit_clicked();
                }
            }
        }
        glib::Propagation::Stop
    });
    popover.add_controller(keys);
    // Opened by a key, which gives no point to open at: start on the first
    // item.
    let weak = list.downgrade();
    popover.connect_map(move |popover| {
        if popover.pointing_to().0 {
            return;
        }
        let weak = weak.clone();
        glib::idle_add_local_once(move || {
            if let Some(list) = weak.upgrade() {
                focus_moved(&list, KeyMove::First);
            }
        });
    });
}

/// Move by key, with GTK's focus, which a screen reader follows.
fn focus_moved(list: &RowGlide, to: KeyMove) {
    if let Some(item) = list.key_move(to) {
        item.grab_focus();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    #[test]
    #[ignore = "requires a GTK display; run with --ignored --test-threads=1"]
    fn enter_chooses_only_the_highlighted_item_and_the_menu_is_freed() {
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
        let popover = gtk::Popover::new();
        let chosen = std::rc::Rc::new(RefCell::new(Vec::new()));
        let menu = RightClickMenu::fill(&popover);
        let add = |name: &'static str| {
            let chosen = chosen.clone();
            menu.item(name, move || chosen.borrow_mut().push(name))
        };
        add("off").set_sensitive(false);
        add("first");
        menu.separator();
        add("second");
        popover.set_parent(&anchor);
        popover.set_pointing_to(Some(&gdk::Rectangle::new(1, 1, 1, 1)));
        popover.connect_closed(crate::closed_popover::free);
        popover.popup();
        assert!(settle(&|| popover.is_mapped()));

        let list = menu.list.clone();
        assert!(
            list.current_item().is_none(),
            "opened by the mouse, nothing is highlighted yet"
        );
        list.key_move(KeyMove::Next);
        list.key_move(KeyMove::Next);
        let current = list.current_item().unwrap();
        current.emit_clicked();
        assert_eq!(*chosen.borrow(), ["second"]);

        let weak = popover.downgrade();
        drop((popover, menu, list, current));
        assert!(settle(&|| weak.upgrade().is_none()), "the menu is kept");
    }
}
