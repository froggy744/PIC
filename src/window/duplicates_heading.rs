//! The line above the grid while the Duplicates filter is on: that PIC is
//! still reading files, how many copies it found, or that there are none, so
//! an empty grid explains itself.

use std::cell::RefCell;

use gtk::prelude::*;
use gtk4 as gtk;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum DuplicatesState {
    /// Another filter, or none.
    Off,
    Looking,
    Found {
        copies: usize,
        unchecked: usize,
    },
}

thread_local! {
    static HEADING: RefCell<Option<gtk::Label>> = const { RefCell::new(None) };
}

pub(super) fn build() -> gtk::Widget {
    let label = gtk::Label::new(None);
    label.set_xalign(0.0);
    label.set_wrap(true);
    label.set_margin_top(12);
    label.set_margin_bottom(8);
    label.set_margin_start(18);
    label.set_margin_end(18);
    label.set_visible(false);
    HEADING.with(|slot| slot.replace(Some(label.clone())));
    label.upcast()
}

pub(super) fn show(state: DuplicatesState) {
    HEADING.with(|slot| {
        if let Some(label) = slot.borrow().as_ref() {
            let text = text(state);
            label.set_visible(text.is_some());
            label.set_text(&text.unwrap_or_default());
        }
    });
}

fn text(state: DuplicatesState) -> Option<String> {
    let (copies, unchecked) = match state {
        DuplicatesState::Off => return None,
        DuplicatesState::Looking => return Some("Looking for duplicates…".into()),
        DuplicatesState::Found { copies, unchecked } => (copies, unchecked),
    };
    let mut text = if copies == 0 {
        "No duplicates in this view. For other versions of a photo, right-click it \
         and choose Find Similar Photos."
            .to_owned()
    } else {
        format!(
            "{copies} files share their picture with another file. Every copy is shown, \
             so keep one of each."
        )
    };
    match unchecked {
        0 => {}
        1 => text.push_str(" 1 photo could not be checked."),
        count => text.push_str(&format!(" {count} photos could not be checked.")),
    }
    Some(text)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_empty_result_and_unchecked_photos_are_said() {
        let found = |copies, unchecked| text(DuplicatesState::Found { copies, unchecked }).unwrap();
        assert_eq!(text(DuplicatesState::Off), None);
        assert!(found(0, 0).starts_with("No duplicates"));
        assert!(found(38, 0).starts_with("38 files"));
        assert!(!found(38, 0).contains("checked"));
        assert!(found(0, 7).ends_with("7 photos could not be checked."));
    }
}
