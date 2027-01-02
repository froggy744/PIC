//! The Keyboard shortcuts page (issue #316): every key PIC answers, grouped by
//! where it works. The keys themselves live with their owners (the window's
//! in `window/key_dispatch.rs`); its tests compare the Shift letters listed
//! here with the ones it answers.

use gtk4 as gtk;
use gtk4::prelude::*;

use super::{page_content, scroll_page, settings_list, shell};

/// One key: what it does, and the keys in GTK accelerator syntax
/// (`GtkShortcutLabel`; a space separates alternatives).
type Row = (&'static str, &'static str);

pub(crate) const SHORTCUTS: &[(&str, &[Row])] = &[
    (
        "Everywhere",
        &[
            ("Search", "<Control>f"),
            ("Settings", "<Shift>s"),
            ("Immersive Mode", "<Shift>i"),
            ("Full screen", "F11"),
            ("Close or go back", "Escape"),
        ],
    ),
    (
        "Photos",
        &[
            ("Open the selected photo (Space or Enter)", "space Return"),
            ("Edit", "<Shift>e"),
            ("Export", "<Shift>x"),
            ("Print", "<Shift>p"),
            ("Add to or remove from Favourites", "<Shift>f"),
            ("Compare", "<Shift>c"),
            ("Copy edits", "<Control>c"),
            ("Paste edits", "<Control>v"),
            ("Rate (0 clears the rating)", "0...5"),
            ("Select all", "<Control>a"),
            ("Clear the selection", "Escape <Control>d"),
            ("Move between photos", "Left Right Up Down"),
            ("Move a page", "Page_Up Page_Down"),
            ("First or last photo of the folder", "Home End"),
            ("First or last photo of all", "<Control>Home <Control>End"),
            ("Previous or next folder", "<Control>Up <Control>Down"),
        ],
    ),
    (
        "Photo viewer",
        &[
            ("Previous or next photo", "Left Right"),
            ("Previous or next collection", "Up Down"),
            ("Fit or actual size (Space)", "space"),
            ("Play or pause a video (Space)", "space"),
            ("Zoom in", "<Shift>plus <Control>plus"),
            ("Zoom out", "<Shift>minus <Control>minus"),
            ("Edit", "<Shift>e"),
            ("Export", "<Shift>x"),
            ("Print", "<Shift>p"),
            ("Add to or remove from Favourites", "<Shift>f"),
            ("Compare", "<Shift>c"),
            ("Copy edits", "<Control>c"),
            ("Paste edits", "<Control>v"),
            ("Show or hide the photostrip", "<Shift>t"),
            ("Rate (0 clears the rating)", "0...5"),
            ("Close the viewer", "Escape BackSpace"),
        ],
    ),
    (
        "Compare",
        &[
            ("Previous or next", "Left Right"),
            ("Fit or actual size (Space)", "space"),
            ("Make the other side active", "<Shift>a"),
            ("Swap the pinned photo", "<Shift>w"),
            ("Sync zoom and pan", "<Shift>l"),
            ("Edit", "<Shift>e"),
            ("Export", "<Shift>x"),
            ("Print", "<Shift>p"),
            ("Add to or remove from Favourites", "<Shift>f"),
            ("Copy edits", "<Control>c"),
            ("Paste edits", "<Control>v"),
            ("Show or hide the photostrip", "<Shift>t"),
            ("Rate the active photo (0 clears)", "0...5"),
            ("Close Compare", "<Shift>c"),
            ("Step back", "Escape BackSpace"),
        ],
    ),
    (
        "Photo editor",
        &[
            ("Undo", "<Control>z"),
            ("Redo", "<Control>y"),
            ("Fit or actual size (Space)", "space"),
            ("Export the edited photo", "<Shift>x"),
            ("Add to or remove from Favourites", "<Shift>f"),
            ("Rate (0 clears the rating)", "0...5"),
            ("Show or hide the photostrip", "<Shift>t"),
            ("Apply the crop (Enter)", "Return"),
            (
                "Copy, cut or paste text and drawings",
                "<Control>c <Control>x <Control>v",
            ),
            ("Delete the selected text or drawing", "Delete"),
            ("Move the selected curve point", "Left Right Up Down"),
            ("Next or previous curve point", "Page_Up Page_Down"),
            ("Save and close the editor", "<Shift>e"),
        ],
    ),
    (
        "Collage",
        &[
            ("Undo", "<Control>z"),
            ("Redo", "<Control>y"),
            ("Fit or actual size (Space)", "space"),
        ],
    ),
    (
        "Sidebar",
        &[
            ("Move between rows", "Up Down"),
            ("Close or open a folder", "Left Right"),
            ("Go to the photos", "Tab"),
            ("Next section", "<Shift>Tab"),
            ("Rename the album", "F2"),
            ("Next divider between sections", "F8"),
            ("Move the divider", "Up Down"),
            ("Menu of the row", "<Shift>F10 Menu"),
        ],
    ),
    (
        "Libraries (in Settings)",
        &[
            ("New library", "<Control>n"),
            ("Add an existing library", "<Control>o"),
            ("Open the library", "<Control>Return"),
            ("Back up", "<Control>b"),
            ("Add to or remove from favourites", "<Control>d"),
            ("Rename", "F2"),
            ("Properties", "<Alt>Return"),
            ("Copy database path", "<Control>c"),
            ("Remove from the list", "Delete"),
        ],
    ),
    ("Screensaver", &[("Pause or resume (Space)", "space")]),
];

pub(super) fn page() -> gtk::ScrolledWindow {
    let spec = shell::spec("shortcuts").expect("the page is in PAGES");
    let content = page_content(
        spec.title,
        "PIC's own shortcuts are Shift with one key. Plain letters start a search and plain numbers rate photos.",
    );
    for (group, rows) in SHORTCUTS {
        let heading = gtk::Label::new(Some(group));
        heading.set_xalign(0.0);
        heading.add_css_class("settings-section-title");
        content.append(&heading);
        let list = settings_list();
        for (title, keys) in *rows {
            let label = gtk::ShortcutLabel::new(keys);
            super::append_row(&list, title, None, Some(label.upcast_ref()));
            // One line of text: level with its keys.
            if let Some(title) = list
                .last_child()
                .and_downcast::<gtk::ListBoxRow>()
                .and_then(|row| row.child())
                .and_then(|line| line.first_child())
            {
                title.set_valign(gtk::Align::Center);
            }
        }
        content.append(&list);
    }
    scroll_page(content)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Issue #316: one modifier at most, and a plain key only where it types
    /// nothing in a search (digits rate).
    #[test]
    fn a_shortcut_is_one_modifier_and_a_key() {
        for (group, rows) in SHORTCUTS {
            for (title, keys) in *rows {
                for key in keys.split(' ') {
                    let modifiers = key.matches('<').count();
                    assert!(modifiers <= 1, "{group}: {title} ({key})");
                    let types = key.chars().count() == 1 && !key.starts_with(char::is_numeric);
                    assert!(!types, "{group}: {title} is a plain {key}");
                }
            }
        }
    }
}
