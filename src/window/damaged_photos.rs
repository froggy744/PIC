//! **Damaged photos**: the photos of the open library whose file is empty or
//! cannot be decoded, in one list (Settings > Maintenance), so they can be
//! restored from a backup. It only shows them; it changes no file.
//!
//! [`find`] decides from what is already known: the catalogued size, the
//! thumbnail cache's decode-failure marker and the open failures. It opens no
//! photo, so it is quick for a large library on a sleeping share.

use std::cell::RefCell;
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use adw::prelude::*;
use gtk4 as gtk;
use libadwaita as adw;
use rusqlite::Connection;

use super::activity::{self, OperationKind};
use super::failure_actions::FailureActions;
use crate::operation_outcome::FileOutcome;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Problem {
    Empty,
    Unreadable,
}

impl Problem {
    fn text(self) -> &'static str {
        match self {
            Self::Empty => "Empty file (0 bytes)",
            Self::Unreadable => "The picture cannot be read",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct DamagedPhoto {
    path: String,
    problem: Problem,
}

/// `undecodable` tells whether the thumbnail cache knows that this file could
/// not be decoded.
fn find(
    db: &Connection,
    undecodable: impl Fn(&str, Option<i64>, Option<i64>) -> bool,
) -> anyhow::Result<Vec<DamagedPhoto>> {
    let failed: HashSet<String> = activity::corrupt_paths(db)?;
    let mut statement = db.prepare(
        "SELECT path,mtime,size_bytes FROM photos WHERE COALESCE(trashed,0)=0 ORDER BY path",
    )?;
    let mut rows = statement.query([])?;
    let mut damaged = Vec::new();
    while let Some(row) = rows.next()? {
        let path: String = row.get(0)?;
        let (mtime, size) = (row.get(1)?, row.get(2)?);
        let problem = if size == Some(0) {
            Problem::Empty
        } else if failed.contains(&path) || undecodable(&path, mtime, size) {
            Problem::Unreadable
        } else {
            continue;
        };
        damaged.push(DamagedPhoto { path, problem });
    }
    Ok(damaged)
}

fn summary(photos: &[DamagedPhoto]) -> String {
    let empty = photos
        .iter()
        .filter(|photo| photo.problem == Problem::Empty)
        .count();
    match photos.len() {
        0 => "No damaged photos found.".to_owned(),
        total => format!(
            "{} damaged · {} empty · {} cannot be read",
            super::format_count(total),
            super::format_count(empty),
            super::format_count(total - empty)
        ),
    }
}

/// The rows for the filter (0 all, 1 empty, 2 cannot be read) and search text.
fn shown(photos: &[DamagedPhoto], filter: u32, search: &str) -> Vec<DamagedPhoto> {
    let search = search.to_lowercase();
    photos
        .iter()
        .filter(|photo| match filter {
            1 => photo.problem == Problem::Empty,
            2 => photo.problem == Problem::Unreadable,
            _ => true,
        })
        .filter(|photo| photo.path.to_lowercase().contains(&search))
        .cloned()
        .collect()
}

fn save_list(destination: &Path, photos: &[DamagedPhoto]) -> anyhow::Result<usize> {
    crate::csv_file::save(
        destination,
        &["filename", "full_path", "problem"],
        |output| {
            for photo in photos {
                output.push(&[
                    &crate::source::filename(&photo.path),
                    &photo.path,
                    photo.problem.text(),
                ])?;
            }
            Ok(())
        },
    )
}

pub(super) fn present(
    parent: &impl IsA<gtk::Window>,
    library: PathBuf,
    actions: Rc<FailureActions>,
) -> gtk::Window {
    let window = gtk::Window::builder()
        .title("Damaged Photos")
        .default_width(780)
        .default_height(600)
        .transient_for(parent)
        .build();
    let content = gtk::Box::new(gtk::Orientation::Vertical, 12);
    content.set_margin_top(18);
    content.set_margin_bottom(18);
    content.set_margin_start(18);
    content.set_margin_end(18);
    let heading = gtk::Label::new(Some("Looking for damaged photos…"));
    heading.set_xalign(0.0);
    content.append(&heading);
    let advice = gtk::Label::new(Some(
        "Restore these files from a backup, then press Retry to scan their folder again. PIC does not change or delete them.",
    ));
    advice.set_xalign(0.0);
    advice.set_wrap(true);
    advice.add_css_class("dim-label");
    content.append(&advice);

    let controls = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    let search = gtk::SearchEntry::new();
    search.set_placeholder_text(Some("Search files"));
    search.set_hexpand(true);
    controls.append(&search);
    let filter = gtk::DropDown::from_strings(&["All", "Empty", "Cannot be read"]);
    controls.append(&filter);
    let export = gtk::Button::with_label("Export list");
    export.set_tooltip_text(Some("Save the rows shown as a CSV file"));
    export.set_sensitive(false);
    controls.append(&export);
    content.append(&controls);

    let rows = gtk::gio::ListStore::new::<gtk::glib::BoxedAnyObject>();
    let factory = gtk::SignalListItemFactory::new();
    {
        let library = library.clone();
        factory.connect_bind(move |_, item| {
            let Some(item) = item.downcast_ref::<gtk::ListItem>() else {
                return;
            };
            let Some(photo) = item.item().and_downcast::<gtk::glib::BoxedAnyObject>() else {
                return;
            };
            let photo = photo.borrow::<DamagedPhoto>();
            let row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
            let details = gtk::Box::new(gtk::Orientation::Vertical, 2);
            details.set_hexpand(true);
            let name = gtk::Label::new(Some(&crate::source::filename(&photo.path)));
            name.set_xalign(0.0);
            name.set_ellipsize(gtk::pango::EllipsizeMode::End);
            details.append(&name);
            let detail =
                gtk::Label::new(Some(&format!("{} · {}", photo.problem.text(), photo.path)));
            detail.set_xalign(0.0);
            detail.set_ellipsize(gtk::pango::EllipsizeMode::Middle);
            detail.set_tooltip_text(Some(&photo.path));
            detail.add_css_class("dim-label");
            details.append(&detail);
            row.append(&details);
            // As a refresh failure: Retry scans the folder again, which is
            // what a restored file needs.
            actions.append_buttons(
                &row,
                &library,
                &OperationKind::LibraryRefresh,
                &FileOutcome::Failed,
                Path::new(&photo.path),
                photo.problem.text(),
            );
            item.set_child(Some(&row));
        });
    }
    factory.connect_unbind(|_, item| {
        if let Some(item) = item.downcast_ref::<gtk::ListItem>() {
            item.set_child(gtk::Widget::NONE);
        }
    });
    let list = gtk::ListView::new(
        Some(gtk::NoSelection::new(Some(rows.clone()))),
        Some(factory),
    );
    list.set_show_separators(true);
    let scroll = gtk::ScrolledWindow::new();
    scroll.set_vexpand(true);
    scroll.set_child(Some(&list));
    content.append(&scroll);
    // Themes may leave panes of a bare toplevel to paint themselves (#294).
    let surface = gtk::Box::new(gtk::Orientation::Vertical, 0);
    surface.add_css_class("view");
    surface.append(&content);
    window.set_child(Some(&surface));

    let photos = Rc::new(RefCell::new(Vec::<DamagedPhoto>::new()));
    let refill: Rc<dyn Fn()> = {
        let photos = photos.clone();
        let (search, filter) = (search.downgrade(), filter.downgrade());
        let export = export.downgrade();
        Rc::new(move || {
            let (Some(search), Some(filter), Some(export)) =
                (search.upgrade(), filter.upgrade(), export.upgrade())
            else {
                return;
            };
            let found: Vec<_> = shown(&photos.borrow(), filter.selected(), &search.text())
                .into_iter()
                .map(gtk::glib::BoxedAnyObject::new)
                .collect();
            export.set_sensitive(!found.is_empty());
            rows.splice(0, rows.n_items(), &found);
        })
    };
    {
        let refill = refill.clone();
        search.connect_search_changed(move |_| refill());
    }
    {
        let refill = refill.clone();
        filter.connect_selected_notify(move |_| refill());
    }
    {
        let photos = photos.clone();
        let (window, heading) = (window.downgrade(), heading.downgrade());
        let (search, filter) = (search.downgrade(), filter.downgrade());
        export.connect_clicked(move |_| {
            let (Some(window), Some(search), Some(filter)) =
                (window.upgrade(), search.upgrade(), filter.upgrade())
            else {
                return;
            };
            let chosen = shown(&photos.borrow(), filter.selected(), &search.text());
            let heading = heading.clone();
            crate::save_dialog::choose_export_save_path(
                &window,
                "Export Damaged Photos",
                "Export",
                "damaged-photos.csv",
                Some("csv"),
                None,
                Rc::new(move |destination, _| {
                    let (chosen, heading) = (chosen.clone(), heading.clone());
                    crate::background_job::run(
                        move || save_list(&destination, &chosen),
                        move |result| {
                            if let Some(heading) = heading.upgrade() {
                                heading.set_text(&match result {
                                    Ok(count) => format!("List saved · {count} photos"),
                                    Err(error) => format!("Could not save the list: {error}"),
                                });
                            }
                        },
                    );
                }),
            );
        });
    }
    let heading = heading.downgrade();
    crate::background_job::run(
        move || {
            find(
                &activity::open_reports(&library)?,
                crate::thumbnail::decode_failed_before,
            )
        },
        move |result| {
            let Some(heading) = heading.upgrade() else {
                return;
            };
            match result {
                Ok(found) => {
                    heading.set_text(&summary(&found));
                    photos.replace(found);
                    refill();
                }
                Err(error) => heading.set_text(&format!("Could not list the photos: {error}")),
            }
        },
    );
    window.present();
    window
}

#[cfg(test)]
mod tests {
    use super::*;

    fn library() -> Connection {
        let db = Connection::open_in_memory().unwrap();
        db.execute_batch(crate::db::SCHEMA).unwrap();
        for (path, size, trashed) in [
            ("/p/good.jpg", 9, 0),
            ("/p/empty.jpg", 0, 0),
            ("/p/marked.jpg", 9, 0),
            ("/p/failed.jpg", 9, 0),
            ("/p/share-error.jpg", 9, 0),
            ("/p/trashed.jpg", 0, 1),
        ] {
            db.execute(
                "INSERT INTO photos(path,size_bytes,trashed) VALUES(?1,?2,?3)",
                rusqlite::params![path, size, trashed],
            )
            .unwrap();
        }
        for (path, kind, resolved) in [
            ("/p/failed.jpg", "corrupt", 0),
            ("/p/good.jpg", "corrupt", 1),
            ("/p/share-error.jpg", "processing", 0),
        ] {
            db.execute(
                "INSERT INTO activity_failures(failure_key,path,reason,operation,kind,timestamp,resolved)
                 VALUES(?1,?1,'',  'import',?2,1,?3)",
                rusqlite::params![path, kind, resolved],
            )
            .unwrap();
        }
        db
    }

    #[test]
    fn lists_empty_and_undecodable_photos_but_no_share_errors() {
        let found = find(&library(), |path, _, _| path == "/p/marked.jpg").unwrap();
        let named = |photos: &[DamagedPhoto]| -> Vec<(String, Problem)> {
            photos
                .iter()
                .map(|photo| (photo.path.clone(), photo.problem))
                .collect()
        };
        assert_eq!(
            named(&found),
            [
                ("/p/empty.jpg".to_owned(), Problem::Empty),
                ("/p/failed.jpg".to_owned(), Problem::Unreadable),
                ("/p/marked.jpg".to_owned(), Problem::Unreadable),
            ]
        );
        assert_eq!(summary(&found), "3 damaged · 1 empty · 2 cannot be read");
        assert_eq!(shown(&found, 1, "").len(), 1);
        assert_eq!(named(&shown(&found, 2, "MARK"))[0].0, "/p/marked.jpg");
    }

    #[test]
    #[ignore = "requires a GTK display"]
    fn damaged_photos_window_lists_the_library() {
        adw::init().unwrap();
        let file = std::env::temp_dir().join(format!("pic-damaged-{}.db", std::process::id()));
        let _ = std::fs::remove_file(&file);
        library()
            .execute("VACUUM INTO ?1", [file.to_string_lossy()])
            .unwrap();
        let parent = gtk::Window::new();
        let activity = activity::ActivityState::in_memory();
        let window = present(&parent, file.clone(), FailureActions::new(&activity));
        let context = gtk::glib::MainContext::default();
        let until = std::time::Instant::now() + std::time::Duration::from_secs(5);
        let mut text = String::new();
        while !text.contains("empty.jpg") && std::time::Instant::now() < until {
            context.iteration(false);
            text.clear();
            let mut widgets = vec![window.clone().upcast::<gtk::Widget>()];
            while let Some(widget) = widgets.pop() {
                if let Some(label) = widget.downcast_ref::<gtk::Label>() {
                    text.push_str(&label.text());
                    text.push('\n');
                }
                let mut child = widget.first_child();
                while let Some(next) = child {
                    child = next.next_sibling();
                    widgets.push(next);
                }
            }
        }
        let _ = std::fs::remove_file(&file);
        assert!(
            text.contains("2 damaged · 1 empty · 1 cannot be read"),
            "{text}"
        );
        assert!(
            text.contains("empty.jpg") && text.contains("failed.jpg"),
            "{text}"
        );
        window.close();
    }
}
