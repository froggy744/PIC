//! Suppress GTK tooltip queries across PIC without altering the text,
//! accessible names or each control's own tooltip policy.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use gtk::{glib, prelude::*};
use gtk4 as gtk;
use rusqlite::Connection;

const KEY: &str = "show-tooltips";

pub(crate) fn saved(connection: &Connection) -> bool {
    super::saved_bool(connection, KEY).unwrap_or(true)
}

pub(super) fn switch(connection: Rc<RefCell<Connection>>) -> gtk::Switch {
    let toggle = gtk::Switch::new();
    toggle.update_property(&[gtk::accessible::Property::Label("Show tooltips")]);
    toggle.set_active(saved(&connection.borrow()));
    toggle.connect_active_notify(move |toggle| {
        let enabled = toggle.is_active();
        if saved(&connection.borrow()) == enabled {
            return;
        }
        if let Err(error) = crate::db::set_setting(&connection.borrow(), KEY, &enabled.to_string())
        {
            eprintln!("Could not save tooltip preference: {error}");
            toggle.set_active(!enabled);
            return;
        }
        apply(enabled);
    });
    toggle
}

thread_local! {
    // The hook exists only while tooltips are disabled.
    static MAP_HOOK: Cell<Option<(u32, std::ffi::c_ulong)>> = const { Cell::new(None) };
}

fn guard(widget: &gtk::Widget) {
    const KEY: &str = "pic-tooltip-query-guard";
    // SAFETY: only this function uses KEY, always with a bool. The marker
    // belongs to the widget so reparenting never stacks signal handlers.
    unsafe {
        if widget.data::<bool>(KEY).is_some() {
            return;
        }
        widget.set_data(KEY, true);
    }
    widget.connect_query_tooltip(|widget, _, _, _, _| {
        if MAP_HOOK.get().is_some() {
            widget.stop_signal_emission_by_name("query-tooltip");
        }
        false
    });
}

fn guard_mapped_tree(widget: &gtk::Widget) {
    if !widget.is_mapped() {
        return;
    }
    guard(widget);
    let mut child = widget.first_child();
    while let Some(current) = child {
        child = current.next_sibling();
        guard_mapped_tree(&current);
    }
}

// GTK maps every visible widget, including controls in popovers and recycled
// rows. Install before the first tooltip query, even if text is set later.
unsafe extern "C" fn on_map(
    _: *mut glib::gobject_ffi::GSignalInvocationHint,
    _: u32,
    values: *const glib::gobject_ffi::GValue,
    _: glib::ffi::gpointer,
) -> glib::ffi::gboolean {
    use glib::translate::{from_glib_borrow, Borrowed};
    // SAFETY: parameter zero of GtkWidget::map is the emitting widget.
    // The signal keeps it alive for the duration of this callback.
    let widget: Borrowed<gtk::Widget> = unsafe {
        from_glib_borrow(
            glib::gobject_ffi::g_value_get_object(values).cast::<gtk::ffi::GtkWidget>(),
        )
    };
    guard(&widget);
    glib::ffi::GTRUE
}

pub(crate) fn apply(enabled: bool) {
    use glib::{gobject_ffi, translate::IntoGlib};
    if enabled {
        if let Some((signal, hook)) = MAP_HOOK.take() {
            // SAFETY: the pair is taken exactly once from the registration below.
            unsafe { gobject_ffi::g_signal_remove_emission_hook(signal, hook) };
        }
        return;
    }
    if MAP_HOOK.get().is_some() {
        return;
    }
    // GTK 4 has no display-wide tooltip preference. GLib's emission hook
    // covers future maps without observing every container or pointer event.
    // SAFETY: on_map uses the GSignalEmissionHook ABI and no user data.
    let (signal, hook) = unsafe {
        let signal =
            gobject_ffi::g_signal_lookup(c"map".as_ptr(), gtk::Widget::static_type().into_glib());
        let hook = gobject_ffi::g_signal_add_emission_hook(
            signal,
            0,
            Some(on_map),
            std::ptr::null_mut(),
            None,
        );
        (signal, hook)
    };
    MAP_HOOK.set(Some((signal, hook)));
    for window in gtk::Window::list_toplevels() {
        guard_mapped_tree(&window);
        if window.is_mapped() {
            window.trigger_tooltip_query();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "requires Xvfb, xdotool and ImageMagick"]
    fn tooltip_switch_controls_real_hover_and_persists() {
        use std::process::Command;
        use std::time::{Duration, Instant};
        fn settle(ms: u64) {
            let start = Instant::now();
            while start.elapsed() < Duration::from_millis(ms) {
                glib::MainContext::default().iteration(false);
                std::thread::sleep(Duration::from_millis(3));
            }
        }
        fn hover(x: &str) -> Vec<u8> {
            assert!(Command::new("xdotool")
                .args(["mousemove", x, "40"])
                .status()
                .unwrap()
                .success());
            capture()
        }
        fn capture() -> Vec<u8> {
            settle(950);
            let image = Command::new("import")
                .args([
                    "-window",
                    "root",
                    "-crop",
                    "300x80+0+20",
                    "-depth",
                    "8",
                    "rgb:-",
                ])
                .output()
                .unwrap();
            assert!(image.status.success() && !image.stdout.is_empty());
            image.stdout
        }
        gtk::init().unwrap();
        let db = Rc::new(RefCell::new(Connection::open_in_memory().unwrap()));
        db.borrow()
            .execute_batch("CREATE TABLE settings(key TEXT PRIMARY KEY, value TEXT NOT NULL)")
            .unwrap();
        let toggle = switch(db.clone());
        assert!(toggle.is_active());
        toggle.set_active(false);
        assert!(!switch(db.clone()).is_active());
        let window = gtk::Window::new();
        window.set_default_size(480, 220);
        let button = gtk::Label::new(Some("Photo"));
        button.set_tooltip_text(Some("Edit photo"));
        window.set_child(Some(&button));
        window.present();
        settle(300);
        let hidden = hover("60");
        button.set_tooltip_text(Some("Edit selected photos"));
        assert!(hover("110") == hidden, "a dynamic tooltip appeared");
        let button = gtk::Label::new(Some("Photo"));
        button.set_tooltip_text(Some("Edit selected photos"));
        window.set_child(Some(&button));
        settle(250);
        button.trigger_tooltip_query();
        assert!(
            capture() == hidden,
            "a replacement control showed a tooltip"
        );
        toggle.set_active(true);
        assert!(saved(&db.borrow()));
        assert!(hover("70") != hidden, "expected a visible tooltip");
        assert_eq!(
            button.tooltip_text().as_deref(),
            Some("Edit selected photos")
        );
        window.close();
    }
    #[test]
    #[ignore = "requires Xvfb, xdotool and ImageMagick"]
    fn interface_switch_suppresses_toolbar_hints() {
        use std::process::Command;
        use std::time::{Duration, Instant};
        fn settle(ms: u64) {
            let start = Instant::now();
            while start.elapsed() < Duration::from_millis(ms) {
                glib::MainContext::default().iteration(false);
                std::thread::sleep(Duration::from_millis(3));
            }
        }
        fn capture() -> Vec<u8> {
            let image = Command::new("import")
                .args([
                    "-window",
                    "root",
                    "-crop",
                    "440x70+0+50",
                    "-depth",
                    "8",
                    "rgb:-",
                ])
                .output()
                .unwrap();
            assert!(image.status.success() && !image.stdout.is_empty());
            image.stdout
        }
        fn find_switch(widget: &gtk::Widget) -> Option<gtk::Switch> {
            if widget
                .downcast_ref::<gtk::Label>()
                .is_some_and(|label| label.text() == "Show tooltips")
            {
                return widget.parent()?.next_sibling()?.downcast().ok();
            }
            let mut child = widget.first_child();
            while let Some(current) = child {
                if let Some(found) = find_switch(&current) {
                    return Some(found);
                }
                child = current.next_sibling();
            }
            None
        }
        libadwaita::init().unwrap();
        let db = Rc::new(RefCell::new(Connection::open_in_memory().unwrap()));
        db.borrow().execute_batch(crate::db::SCHEMA).unwrap();
        let page = crate::settings::interface_page(
            db.clone(),
            Rc::new(|| {}),
            Rc::new(|| {}),
            Rc::new(|| {}),
            Rc::new(|| {}),
        );
        let toggle = find_switch(page.upcast_ref()).unwrap();
        let window = gtk::Window::new();
        window.set_default_size(480, 220);
        let button = crate::toolbar_action::icon("emblem-system-symbolic", "Settings", "Settings");
        button.set_valign(gtk::Align::Fill);
        button.set_halign(gtk::Align::Fill);
        window.set_child(Some(&button));
        window.present();
        settle(350);
        assert!(Command::new("xdotool")
            .args(["mousemove", "80", "40"])
            .status()
            .unwrap()
            .success());
        settle(220);
        let baseline = capture();
        settle(800);
        assert!(
            capture() != baseline,
            "positive control: tooltip did not appear"
        );
        toggle.set_active(false);
        assert!(!saved(&db.borrow()));
        settle(400);
        assert!(
            capture() == baseline,
            "tooltip still visible after disabling"
        );
        button.set_tooltip_text(Some("Screensaver"));
        button.trigger_tooltip_query();
        settle(850);
        assert!(capture() == baseline, "updated toolbar tooltip appeared");
        button.set_sensitive(false);
        settle(300);
        let disabled = capture();
        assert!(Command::new("xdotool")
            .args(["mousemove", "190", "40"])
            .status()
            .unwrap()
            .success());
        settle(950);
        assert!(capture() == disabled, "disabled button showed a tooltip");
        button.set_sensitive(true);
        toggle.set_active(true);
        button.trigger_tooltip_query();
        settle(950);
        assert!(capture() != baseline, "tooltips did not return");
        window.close();
    }
    #[test]
    #[ignore = "requires a GTK display"]
    fn disabling_tooltips_blocks_sidebar_and_new_controls_without_pointer_motion() {
        gtk::init().unwrap();
        let window = gtk::Window::new();
        let list = gtk::ListBox::new();
        let button = crate::sidebar::sidebar_action_button("list-add-symbolic", Some("Add folder"));
        list.append(&button);
        window.set_child(Some(&list));
        window.present();
        let query = |widget: &gtk::Widget| {
            assert!(widget.is_mapped());
            let tooltip = glib::Object::new::<gtk::Tooltip>();
            widget.emit_by_name::<bool>("query-tooltip", &[&1i32, &1i32, &false, &tooltip])
        };
        assert!(
            query(button.upcast_ref()),
            "expected sidebar tooltip before disabling"
        );
        apply(false);
        assert!(!query(button.upcast_ref()), "sidebar tooltip escaped");
        let row = gtk::ListBoxRow::new();
        list.append(&row);
        row.set_tooltip_text(Some("/photos/Family"));
        assert!(!query(row.upcast_ref()), "late folder tooltip escaped");
        let dialog = gtk::Window::new();
        let hint = gtk::Label::new(Some("Details"));
        hint.set_tooltip_text(Some("Photo details"));
        dialog.set_child(Some(&hint));
        dialog.present();
        assert!(!query(hint.upcast_ref()), "new window tooltip escaped");
        apply(true);
        assert!(query(button.upcast_ref()) && query(row.upcast_ref()) && query(hint.upcast_ref()));
        apply(false);
        assert!(!query(row.upcast_ref()));
        apply(true);
        dialog.close();
        window.close();
    }
}
