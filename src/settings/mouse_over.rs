//! Settings > Interface > Mouse over photos (issue #329): what the photo under
//! the mouse does, how much, and its shadow and outline. The choices
//! themselves are `photo_hover.rs`'s.

use std::{cell::RefCell, rc::Rc};

use gtk4 as gtk;
use gtk4::prelude::*;
use rusqlite::Connection;

use super::{append_row, settings_list, DEFAULT_MARK_HINT};
use crate::photo_hover::{self, Effect, Motion, SIZES};

/// Rise and zoom are one choice: together they were too much.
const MOTIONS: [(Motion, &str); 3] = [
    (Motion::Still, "None"),
    (Motion::Raise, "Raise"),
    (Motion::Zoom, "Zoom *"),
];

/// The photo effect and its size, each saved when it is changed. Help has these
/// choices too.
pub(crate) fn choices(connection: &Rc<RefCell<Connection>>) -> (gtk::DropDown, gtk::DropDown) {
    let now = photo_hover::saved(&connection.borrow());
    let motion = dropdown(
        &MOTIONS.map(|(_, name)| name),
        MOTIONS.iter().position(|(motion, _)| *motion == now.motion),
    );
    let size = dropdown(
        &SIZES.map(|size| size.name),
        SIZES.iter().position(|size| *size == now.size),
    );
    size.set_sensitive(now.motion != Motion::Still);
    motion.connect_selected_notify({
        let (connection, size) = (connection.clone(), size.clone());
        move |dropdown| {
            let motion = chosen(dropdown);
            size.set_sensitive(motion != Motion::Still);
            report(photo_hover::save_motion(&connection.borrow(), motion));
        }
    });
    size.connect_selected_notify({
        let connection = connection.clone();
        move |dropdown| {
            let size = SIZES[dropdown.selected() as usize];
            report(photo_hover::save_size(&connection.borrow(), size));
        }
    });
    (motion, size)
}

fn chosen(motion: &gtk::DropDown) -> Motion {
    MOTIONS[motion.selected() as usize].0
}

pub(super) fn append(content: &gtk::Box, connection: &Rc<RefCell<Connection>>) {
    let heading = gtk::Label::new(Some("Mouse over photos"));
    heading.set_halign(gtk::Align::Start);
    heading.set_hexpand(true);
    heading.set_ellipsize(gtk::pango::EllipsizeMode::End);
    heading.add_css_class("settings-section-title");
    content.append(&heading);

    let list = settings_list();
    let now = photo_hover::saved(&connection.borrow());

    let (motion, size) = choices(connection);
    append_row(
        &list,
        "Photo effect",
        Some(
            "Raise makes the photo under the mouse a little larger. Zoom enlarges it inside \
             its tile, which keeps its size. Album covers, the photostrip and Home too.",
        ),
        Some(motion.upcast_ref()),
    );
    let shadow = switch(connection, Effect::Shadow, now.shadow);
    shadow.set_sensitive(now.motion != Motion::Zoom);
    motion.connect_selected_notify({
        let shadow = shadow.clone();
        move |dropdown| shadow.set_sensitive(chosen(dropdown) != Motion::Zoom)
    });
    append_row(
        &list,
        "Effect size",
        Some("How far the photo rises or zooms."),
        Some(size.upcast_ref()),
    );
    append_row(
        &list,
        "Drop shadow",
        Some("A soft shadow under a raised photo in Grid, Photo Wall and Masonry. Not with Zoom."),
        Some(shadow.upcast_ref()),
    );
    let outline = switch(connection, Effect::Outline, now.outline);
    append_row(
        &list,
        "Outline",
        Some("A line round that photo. Selected photos always keep theirs."),
        Some(outline.upcast_ref()),
    );
    content.append(&list);
}

fn dropdown(names: &[&str], chosen: Option<usize>) -> gtk::DropDown {
    let dropdown = gtk::DropDown::from_strings(names);
    dropdown.set_valign(gtk::Align::Center);
    dropdown.set_tooltip_text(Some(DEFAULT_MARK_HINT));
    dropdown.set_selected(chosen.unwrap_or(0) as u32);
    dropdown
}

fn switch(connection: &Rc<RefCell<Connection>>, effect: Effect, on: bool) -> gtk::Switch {
    let switch = gtk::Switch::new();
    switch.set_valign(gtk::Align::Center);
    switch.set_active(on);
    let connection = connection.clone();
    switch.connect_active_notify(move |switch| {
        report(photo_hover::save(
            &connection.borrow(),
            effect,
            switch.is_active(),
        ));
    });
    switch
}

fn report(saved: anyhow::Result<()>) {
    if let Err(error) = saved {
        eprintln!("Could not save the mouse-over setting: {error}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn controls<T: IsA<gtk::Widget>>(widget: &gtk::Widget, found: &mut Vec<T>) {
        if let Some(control) = widget.downcast_ref::<T>() {
            found.push(control.clone());
            return;
        }
        let mut child = widget.first_child();
        while let Some(current) = child {
            controls(&current, found);
            child = current.next_sibling();
        }
    }

    #[test]
    #[ignore = "requires a GTK display; verifies the real Settings control"]
    fn one_photo_effect_is_chosen_with_its_size() {
        gtk::init().unwrap();
        let connection = Rc::new(RefCell::new(Connection::open_in_memory().unwrap()));
        connection
            .borrow()
            .execute_batch("CREATE TABLE settings (key TEXT PRIMARY KEY, value TEXT NOT NULL)")
            .unwrap();
        let content = gtk::Box::new(gtk::Orientation::Vertical, 0);
        append(&content, &connection);
        let mut found = Vec::new();
        controls::<gtk::DropDown>(content.upcast_ref(), &mut found);
        let mut switches = Vec::new();
        controls::<gtk::Switch>(content.upcast_ref(), &mut switches);
        let shadow = &switches[0];
        let [motion, size] = &found[..] else {
            panic!("an effect and a size, not {}", found.len());
        };
        let chosen = |dropdown: &gtk::DropDown| {
            let item = dropdown.selected_item().and_downcast::<gtk::StringObject>();
            item.unwrap().string().to_string()
        };
        assert_eq!(
            (chosen(motion), chosen(size)),
            ("Zoom *".into(), "Standard *".into())
        );

        motion.set_selected(2);
        size.set_selected(4);
        assert_eq!((photo_hover::raise_px(), photo_hover::zoom()), (0.0, 0.25));
        assert!(!shadow.is_sensitive(), "a zoomed photo casts none");
        assert!(shadow.is_active(), "kept for the next raise");
        motion.set_selected(0);
        assert_eq!((photo_hover::raise_px(), photo_hover::zoom()), (0.0, 0.0));
        assert!(!size.is_sensitive(), "no effect, no size");
        motion.set_selected(1);
        assert!(size.is_sensitive() && shadow.is_sensitive());
        assert_eq!(photo_hover::saved(&connection.borrow()).size, SIZES[4]);
    }
}
