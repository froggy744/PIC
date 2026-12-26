//! The heading above the grid for results PIC worked out itself: the Duplicates
//! filter and Find Similar Photos. It says that PIC is still looking, what it
//! found and what it could not check, so a short or empty grid explains
//! itself.

use std::cell::RefCell;
use std::rc::Rc;

use gtk::prelude::*;
use gtk4 as gtk;

use crate::duplicate_files::{extras, Copy};

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) enum ResultHeading {
    /// Any other view.
    #[default]
    Off,
    LookingForDuplicates,
    LookingForMissing,
    Duplicates {
        copies: usize,
        /// The copies of each picture, the one to keep first.
        sets: Vec<Vec<Copy>>,
        unchecked: usize,
    },
    LookingForSimilar,
    Similar {
        /// The photo asked about.
        name: String,
        /// Its other versions, by file type.
        raws: usize,
        others: usize,
        look_alikes: usize,
        /// The photo asked about has no thumbnail: nothing was compared.
        no_thumbnail: bool,
        /// Other photos without a thumbnail, so not compared.
        uncompared: usize,
    },
}

/// What the heading says, before it is laid out.
#[derive(Debug, Default, PartialEq, Eq)]
struct Content {
    title: String,
    /// The counts, most important first.
    facts: Vec<String>,
    /// A quieter line below: what to do, or what could not be checked.
    note: Option<String>,
    looking: bool,
    /// Copies Select Extra Copies would select; no button without any.
    extras: usize,
}

struct Heading {
    root: gtk::Box,
    spinner: gtk::Spinner,
    title: gtk::Label,
    facts: gtk::Box,
    note: gtk::Label,
    select: gtk::Button,
    /// What the button chooses from.
    sets: Rc<RefCell<Vec<Vec<Copy>>>>,
}

thread_local! {
    static HEADING: RefCell<Option<Heading>> = const { RefCell::new(None) };
}

/// Build the heading. `select` gets the sets of copies when the user asks
/// for the extra ones.
pub(super) fn build(select: impl Fn(&[Vec<Copy>]) + 'static) -> gtk::Widget {
    let root = gtk::Box::new(gtk::Orientation::Vertical, 6);
    root.add_css_class("result-heading");
    root.set_margin_top(12);
    root.set_margin_bottom(4);
    root.set_margin_start(18);
    root.set_margin_end(18);
    root.set_visible(false);

    let row = gtk::Box::new(gtk::Orientation::Horizontal, 14);
    let spinner = gtk::Spinner::new();
    row.append(&spinner);
    let title = gtk::Label::new(None);
    title.add_css_class("title-3");
    title.set_ellipsize(gtk::pango::EllipsizeMode::Middle);
    row.append(&title);
    let facts = gtk::Box::new(gtk::Orientation::Horizontal, 6);
    facts.set_valign(gtk::Align::Center);
    row.append(&facts);
    let sets = Rc::new(RefCell::new(Vec::new()));
    let button = gtk::Button::new();
    button.set_hexpand(true);
    button.set_halign(gtk::Align::End);
    button.set_valign(gtk::Align::Center);
    // Keys keep going to the photos.
    button.set_focus_on_click(false);
    button.connect_clicked({
        let sets = sets.clone();
        move |_| select(&sets.borrow())
    });
    row.append(&button);
    root.append(&row);

    let note = gtk::Label::new(None);
    note.set_xalign(0.0);
    note.set_wrap(true);
    note.add_css_class("result-heading-note");
    root.append(&note);

    HEADING.with(|slot| {
        slot.replace(Some(Heading {
            root: root.clone(),
            spinner,
            title,
            facts,
            note,
            select: button,
            sets,
        }))
    });
    root.upcast()
}

pub(super) fn show(heading: &ResultHeading) {
    HEADING.with(|slot| {
        let slot = slot.borrow();
        let Some(widgets) = slot.as_ref() else {
            return;
        };
        let content = content(heading);
        widgets.root.set_visible(content.is_some());
        let content = content.unwrap_or_default();
        widgets.spinner.set_visible(content.looking);
        widgets.spinner.set_spinning(content.looking);
        widgets.title.set_text(&content.title);
        while let Some(fact) = widgets.facts.first_child() {
            widgets.facts.remove(&fact);
        }
        for fact in &content.facts {
            let label = gtk::Label::new(Some(fact));
            label.set_ellipsize(gtk::pango::EllipsizeMode::End);
            label.add_css_class("result-heading-fact");
            widgets.facts.append(&label);
        }
        widgets.facts.set_visible(!content.facts.is_empty());
        widgets.sets.replace(match heading {
            ResultHeading::Duplicates { sets, .. } => sets.clone(),
            _ => Vec::new(),
        });
        widgets.select.set_visible(content.extras > 0);
        widgets.select.set_label(&match content.extras {
            1 => "Select Extra Copy".to_owned(),
            extras => format!("Select {} Extra Copies", super::format_count(extras)),
        });
        widgets.note.set_visible(content.note.is_some());
        widgets.note.set_text(&content.note.unwrap_or_default());
    });
}

fn counted(count: usize, one: &str, many: &str) -> String {
    let noun = if count == 1 { one } else { many };
    format!("{} {noun}", super::format_count(count))
}

fn content(heading: &ResultHeading) -> Option<Content> {
    let looking = |title: &str| Content {
        title: title.into(),
        looking: true,
        ..Content::default()
    };
    Some(match heading {
        ResultHeading::Off => return None,
        ResultHeading::LookingForDuplicates => looking("Looking for duplicates…"),
        ResultHeading::LookingForMissing => looking("Checking which photos are missing…"),
        ResultHeading::LookingForSimilar => looking("Looking for similar photos…"),
        ResultHeading::Duplicates {
            copies,
            sets,
            unchecked,
        } => {
            let extras = extras(sets, |_| true).len();
            let (title, facts, mut note) = if *copies == 0 {
                (
                    "No duplicates in this view",
                    Vec::new(),
                    "For other versions of a photo, right-click it and choose Find Similar \
                     Photos."
                        .to_owned(),
                )
            } else {
                (
                    "Duplicates",
                    vec![counted(*copies, "file", "files")],
                    "Each file has the same picture as another one. Selecting the extra copies \
                     leaves one of each: the one you edited, rated or put in an album, \
                     otherwise the oldest."
                        .to_owned(),
                )
            };
            if *unchecked > 0 {
                let photos = counted(*unchecked, "photo", "photos");
                note.push_str(&format!(" {photos} could not be checked."));
            }
            Content {
                title: title.into(),
                facts,
                note: Some(note),
                looking: false,
                extras,
            }
        }
        ResultHeading::Similar {
            name,
            raws,
            others,
            look_alikes,
            no_thumbnail,
            uncompared,
        } => {
            let mut facts = vec![match raws + others {
                0 => "No other versions".to_owned(),
                versions => counted(versions, "other version", "other versions"),
            }];
            if *raws > 0 {
                facts.push(format!("{raws} RAW"));
                if *others > 0 {
                    facts.push(format!("{others} JPEG or other"));
                }
            }
            if *look_alikes > 0 {
                facts.push(counted(*look_alikes, "looks similar", "look similar"));
            }
            let note = if *no_thumbnail {
                Some(
                    "This photo has no thumbnail yet, so PIC could not look for similar \
                     ones. Try again when its thumbnail shows."
                        .to_owned(),
                )
            } else if *uncompared > 0 {
                let photos = counted(*uncompared, "photo was", "photos were");
                Some(format!("{photos} not compared: no thumbnail yet."))
            } else {
                None
            };
            Content {
                title: format!("Similar to {name}"),
                facts,
                note,
                looking: false,
                extras: 0,
            }
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn duplicates_say_an_empty_result_and_unchecked_photos() {
        let found = |copies, unchecked| {
            let copy = |id| Copy {
                id,
                own_work: false,
            };
            content(&ResultHeading::Duplicates {
                copies,
                sets: if copies == 0 {
                    vec![]
                } else {
                    vec![vec![copy(1), copy(2)]]
                },
                unchecked,
            })
            .unwrap()
        };
        assert_eq!(content(&ResultHeading::Off), None);
        assert!(found(0, 0).title.starts_with("No duplicates"));
        assert_eq!((found(0, 0).extras, found(38, 0).extras), (0, 1));
        assert_eq!(found(38, 0).facts, ["38 files"]);
        assert!(!found(38, 0).note.unwrap().contains("checked"));
        assert!(found(0, 7)
            .note
            .unwrap()
            .ends_with("7 photos could not be checked."));
    }

    #[test]
    fn similar_photos_say_versions_look_alikes_and_missing_thumbnails() {
        let found = |raws, others, look_alikes, no_thumbnail, uncompared| {
            content(&ResultHeading::Similar {
                name: "a.NEF".into(),
                raws,
                others,
                look_alikes,
                no_thumbnail,
                uncompared,
            })
            .unwrap()
        };
        let alone = found(0, 0, 0, false, 0);
        assert_eq!(alone.title, "Similar to a.NEF");
        assert_eq!(alone.facts, ["No other versions"]);
        assert_eq!(alone.note, None);
        assert_eq!(
            found(1, 4, 2, false, 0).facts,
            [
                "5 other versions",
                "1 RAW",
                "4 JPEG or other",
                "2 look similar"
            ]
        );
        assert_eq!(
            found(0, 1, 1, false, 1334).note.unwrap(),
            "1,334 photos were not compared: no thumbnail yet."
        );
        // The one missing thumbnail that matters, not the other photos'.
        let unseen = found(0, 0, 0, true, 1334).note.unwrap();
        assert!(unseen.starts_with("This photo has no thumbnail") && !unseen.contains("1,334"));
    }
}
