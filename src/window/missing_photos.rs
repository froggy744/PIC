//! **Missing photos** (Settings > Maintenance): the photos of the open library
//! whose file is gone, each with the place where the library has the same
//! picture now, and a button that tidies the old records
//! (`scanner::leftover_records` decides). The library is backed up first; no
//! photo file is changed.

use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::rc::Rc;

use adw::prelude::*;
use gtk4 as gtk;
use libadwaita as adw;

use crate::scanner::{
    leftover_records::{self, Leftover, Tidied, Tidy},
    NoScan,
};

fn explain(photo: &Leftover) -> String {
    let copy = photo.copy_path().unwrap_or_default();
    match photo.tidy {
        Tidy::Remove => format!("Now at {copy}"),
        Tidy::KeepWork => format!("Now at {copy} · your edits, marks and albums move there"),
        Tidy::NoCopy => "No certain copy in this library · stays as it is".to_owned(),
        Tidy::BothHaveWork => {
            format!("Now at {copy} · both have your edits, marks or albums · stays as it is")
        }
    }
}

/// Whether tidying changes this record.
fn tidied(photo: &Leftover) -> bool {
    matches!(photo.tidy, Tidy::Remove | Tidy::KeepWork)
}

fn summary(photos: &[Leftover]) -> String {
    let count = |tidy| photos.iter().filter(|photo| photo.tidy == tidy).count();
    if photos.is_empty() {
        return "No missing photos found.".to_owned();
    }
    let format = super::format_count;
    let mut text = format!(
        "{} missing · {} are also at a new place",
        format(photos.len()),
        format(photos.iter().filter(|photo| tidied(photo)).count()),
    );
    let work = count(Tidy::KeepWork);
    if work > 0 {
        text.push_str(&format!(" · {} of them with your work", format(work)));
    }
    let stay = photos.len() - photos.iter().filter(|photo| tidied(photo)).count();
    if stay > 0 {
        text.push_str(&format!(" · {} stay as they are", format(stay)));
    }
    text
}

fn finished(done: Tidied, backup: &Path) -> String {
    let format = super::format_count;
    format!(
        "Done: {} old records removed, {} moved to the new place with your work. Backup: {}",
        format(done.removed),
        format(done.work_kept),
        backup.display()
    )
}

/// What the window is doing, or the result; the spinner before the text turns
/// while something runs.
fn say(heading: &gtk::Label, text: &str, busy: bool) {
    heading.set_text(text);
    if let Some(spinner) = heading.prev_sibling().and_downcast::<gtk::Spinner>() {
        spinner.set_spinning(busy);
        spinner.set_visible(busy);
    }
}

/// Look at the files. Local folders and shares are listed once each.
fn look(library: &Path) -> anyhow::Result<Vec<Leftover>> {
    let connection = crate::db::open_existing(library)?;
    // Which imported folders can be reached now.
    let _ = crate::db::folders(&connection);
    let mut files = crate::source::original_probe::OriginalProbe::shared().batch();
    leftover_records::find(&connection, |path, folder| {
        if path.is_empty() || !crate::source::folder_available(folder) {
            return None;
        }
        files.check(path, folder.unwrap_or_default())
    })
}

/// `back_up` saves the library first; `changed` runs after records were tidied.
pub(super) fn present(
    parent: &impl IsA<gtk::Window>,
    library: PathBuf,
    back_up: fn(&Path) -> anyhow::Result<PathBuf>,
    changed: Rc<dyn Fn()>,
) -> gtk::Window {
    let window = gtk::Window::builder()
        .title("Missing Photos")
        .default_width(820)
        .default_height(600)
        .transient_for(parent)
        .build();
    let content = gtk::Box::new(gtk::Orientation::Vertical, 12);
    content.set_margin_top(18);
    content.set_margin_bottom(18);
    content.set_margin_start(18);
    content.set_margin_end(18);
    let state = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    let spinner = gtk::Spinner::new();
    spinner.set_valign(gtk::Align::Center);
    state.append(&spinner);
    let heading = gtk::Label::new(None);
    heading.set_xalign(0.0);
    heading.set_wrap(true);
    heading.set_wrap_mode(gtk::pango::WrapMode::WordChar);
    state.append(&heading);
    content.append(&state);
    say(&heading, "Checking which photos are missing…", true);
    let advice = gtk::Label::new(Some(
        "These files are no longer where this library knows them. Tidy up removes the old records of photos the library also has at a new place. Your photo files are not changed.",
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
    let tidy = gtk::Button::with_label("Tidy up…");
    tidy.add_css_class("suggested-action");
    tidy.set_sensitive(false);
    controls.append(&tidy);
    content.append(&controls);

    let rows = gtk::gio::ListStore::new::<gtk::glib::BoxedAnyObject>();
    let factory = gtk::SignalListItemFactory::new();
    factory.connect_setup(|_, item| {
        let Some(item) = item.downcast_ref::<gtk::ListItem>() else {
            return;
        };
        let row = gtk::Box::new(gtk::Orientation::Vertical, 2);
        for dim in [false, true] {
            let label = gtk::Label::new(None);
            label.set_xalign(0.0);
            label.set_ellipsize(gtk::pango::EllipsizeMode::Middle);
            if dim {
                label.add_css_class("dim-label");
            }
            row.append(&label);
        }
        item.set_child(Some(&row));
    });
    factory.connect_bind(|_, item| {
        let Some(item) = item.downcast_ref::<gtk::ListItem>() else {
            return;
        };
        let (Some(photo), Some(row)) = (
            item.item().and_downcast::<gtk::glib::BoxedAnyObject>(),
            item.child(),
        ) else {
            return;
        };
        let photo = photo.borrow::<Leftover>();
        let labels = [row.first_child(), row.last_child()];
        for (label, text) in labels
            .into_iter()
            .zip([photo.path.clone(), explain(&photo)])
        {
            if let Some(label) = label.and_downcast::<gtk::Label>() {
                label.set_text(&text);
                label.set_tooltip_text(Some(&text));
            }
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

    let photos = Rc::new(RefCell::new(Vec::<Leftover>::new()));
    let refill: Rc<dyn Fn()> = {
        let photos = photos.clone();
        let search = search.downgrade();
        Rc::new(move || {
            let Some(search) = search.upgrade() else {
                return;
            };
            let text = search.text().to_lowercase();
            let shown: Vec<_> = photos
                .borrow()
                .iter()
                .filter(|photo| photo.path.to_lowercase().contains(&text))
                .cloned()
                .map(gtk::glib::BoxedAnyObject::new)
                .collect();
            rows.splice(0, rows.n_items(), &shown);
        })
    };
    {
        let refill = refill.clone();
        search.connect_search_changed(move |_| refill());
    }

    // Look, then show the list under `note` (the result of tidying) or its
    // own summary.
    let load: Rc<dyn Fn(Option<String>)> = {
        let (library, photos) = (library.clone(), photos.clone());
        let (heading, tidy) = (heading.downgrade(), tidy.downgrade());
        Rc::new(move |note| {
            let library = library.clone();
            let (photos, refill) = (photos.clone(), refill.clone());
            let (heading, tidy) = (heading.clone(), tidy.clone());
            crate::background_job::run(
                move || look(&library),
                move |result| {
                    let (Some(heading), Some(tidy)) = (heading.upgrade(), tidy.upgrade()) else {
                        return;
                    };
                    match result {
                        Ok(found) => {
                            say(&heading, &note.unwrap_or_else(|| summary(&found)), false);
                            tidy.set_sensitive(found.iter().any(tidied));
                            photos.replace(found);
                            refill();
                        }
                        Err(error) => {
                            say(
                                &heading,
                                &format!("Could not list the photos: {error}"),
                                false,
                            );
                        }
                    }
                },
            );
        })
    };
    load(None);

    let start: Rc<dyn Fn()> = {
        let photos = photos.clone();
        let (heading, tidy) = (heading.downgrade(), tidy.downgrade());
        Rc::new(move || {
            let (Some(heading_now), Some(tidy_now)) = (heading.upgrade(), tidy.upgrade()) else {
                return;
            };
            tidy_now.set_sensitive(false);
            let waited = Cell::new(false);
            let (library, photos) = (library.clone(), photos.clone());
            let (heading, tidy) = (heading.clone(), tidy.clone());
            let (load, changed) = (load.clone(), changed.clone());
            let run = move |waited: bool| {
                let (library, chosen) = (library.clone(), photos.borrow().clone());
                let (heading, tidy) = (heading.clone(), tidy.clone());
                let (load, changed) = (load.clone(), changed.clone());
                crate::background_job::run(
                    move || {
                        let turn = NoScan::wait();
                        // The scan may have changed what is missing.
                        let chosen = if waited { look(&library)? } else { chosen };
                        let backup = back_up(&library)?;
                        let connection = crate::db::open_existing(&library)?;
                        leftover_records::tidy(&connection, &chosen, &turn)
                            .map(|done| (done, backup))
                    },
                    move |result| {
                        // Also when it stopped partway: what was saved stays.
                        changed();
                        match result {
                            Ok((done, backup)) => load(Some(finished(done, &backup))),
                            Err(error) => {
                                if let Some(heading) = heading.upgrade() {
                                    say(&heading, &format!("Could not tidy up: {error}"), false);
                                }
                                if let Some(tidy) = tidy.upgrade() {
                                    tidy.set_sensitive(true);
                                }
                            }
                        }
                    },
                );
            };
            // Closing the window ends the wait.
            let heading = heading_now.downgrade();
            let step = move || {
                let Some(heading) = heading.upgrade() else {
                    return gtk::glib::ControlFlow::Break;
                };
                if crate::scanner::scan_running() {
                    waited.set(true);
                    say(
                        &heading,
                        "Waiting for the scan to finish. Tidy up then starts by itself; keep this window open.",
                        true,
                    );
                    return gtk::glib::ControlFlow::Continue;
                }
                say(&heading, "Backing up the library, then tidying up…", true);
                run(waited.get());
                gtk::glib::ControlFlow::Break
            };
            if step().is_continue() {
                gtk::glib::timeout_add_local(std::time::Duration::from_millis(300), step);
            }
        })
    };
    {
        let window = window.downgrade();
        tidy.connect_clicked(move |_| {
            let Some(window) = window.upgrade() else {
                return;
            };
            let count = photos.borrow().iter().filter(|photo| tidied(photo)).count();
            let dialog = adw::AlertDialog::builder()
                .heading(format!("Tidy up {} old records?", super::format_count(count)))
                .body("Each of these photos is in the library a second time, at its new place. The old records are removed; edits, ratings, favourites and albums move to the new place. PIC backs up the library first. Your photo files are not changed.")
                .close_response("cancel")
                .default_response("cancel")
                .build();
            dialog.add_response("cancel", "Cancel");
            dialog.add_response("tidy", "Tidy up");
            dialog.set_response_appearance("tidy", adw::ResponseAppearance::Suggested);
            let start = start.clone();
            dialog.connect_response(None, move |_, response| {
                if response == "tidy" {
                    start();
                }
            });
            dialog.present(Some(&window));
        });
    }
    window.present();
    window
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    fn widgets(root: &gtk::Widget) -> Vec<gtk::Widget> {
        let mut all = vec![root.clone()];
        let mut next = 0;
        while next < all.len() {
            let mut child = all[next].first_child();
            while let Some(widget) = child {
                child = widget.next_sibling();
                all.push(widget);
            }
            next += 1;
        }
        all
    }

    fn text() -> String {
        gtk::Window::list_toplevels()
            .iter()
            .flat_map(widgets)
            .filter_map(|widget| widget.downcast::<gtk::Label>().ok())
            .map(|label| format!("{}\n", label.text()))
            .collect()
    }

    fn click(label: &str) {
        gtk::Window::list_toplevels()
            .iter()
            .flat_map(widgets)
            .filter_map(|widget| widget.downcast::<gtk::Button>().ok())
            .find(|button| button.label().as_deref() == Some(label))
            .unwrap_or_else(|| panic!("no {label} button"))
            .emit_clicked();
    }

    fn wait_for(wanted: &str) {
        let until = Instant::now() + Duration::from_secs(8);
        while !text().contains(wanted) {
            assert!(Instant::now() < until, "no {wanted:?} in:\n{}", text());
            gtk::glib::MainContext::default().iteration(false);
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    #[test]
    #[ignore = "requires a GTK display"]
    fn missing_photos_window_lists_and_tidies_after_a_backup() {
        adw::init().unwrap();
        let folder = std::env::temp_dir().join(format!("pic-tidy-{}", std::process::id()));
        std::fs::create_dir_all(folder.join("new")).unwrap();
        std::fs::write(folder.join("new/a.jpg"), "picture").unwrap();
        let library = folder.join("library.db");
        let db = rusqlite::Connection::open(&library).unwrap();
        db.execute_batch(crate::db::SCHEMA).unwrap();
        for (name, rating) in [("a.jpg", 4), ("new/a.jpg", 0), ("gone.jpg", 0)] {
            db.execute(
                "INSERT INTO photos(path,mtime,size_bytes,rating) VALUES(?1,10,?2,?3)",
                rusqlite::params![
                    folder.join(name).to_string_lossy(),
                    name.trim_start_matches("new/").len() as i64,
                    rating
                ],
            )
            .unwrap();
        }
        let changes = Rc::new(Cell::new(0));
        let parent = gtk::Window::new();
        let window = present(
            &parent,
            library.clone(),
            |library| {
                let backup = library.with_extension("backup");
                std::fs::copy(library, &backup)?;
                Ok(backup)
            },
            Rc::new({
                let changes = changes.clone();
                move || changes.set(changes.get() + 1)
            }),
        );
        wait_for("2 missing · 1 are also at a new place · 1 of them with your work · 1 stay");
        click("Tidy up…");
        wait_for("Tidy up 1 old records?");
        assert!(!library.with_extension("backup").exists());
        // A scan runs: no backup yet, and it goes on by itself afterwards.
        let scan = NoScan::wait();
        click("Tidy up");
        wait_for("Waiting for the scan to finish.");
        assert!(!library.with_extension("backup").exists());
        drop(scan);
        wait_for("Done: 0 old records removed, 1 moved to the new place with your work.");
        assert_eq!(changes.get(), 1);
        assert!(library.with_extension("backup").exists());
        let rated: String = db
            .query_row("SELECT path FROM photos WHERE rating=4", [], |row| {
                row.get(0)
            })
            .unwrap();
        assert_eq!(rated, folder.join("new/a.jpg").to_string_lossy());
        window.close();
        let _ = std::fs::remove_dir_all(folder);
    }
}
