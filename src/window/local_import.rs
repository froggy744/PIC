//! Folder imports: ask before importing an excluded folder, register the
//! root in the catalogue and queue it on the **scan job**.

use gtk4::prelude::*;
use libadwaita as adw;
use libadwaita::prelude::*;
use rusqlite::Connection;
use std::cell::RefCell;
use std::path::Path;
use std::rc::Rc;

use super::scan_job::ScanJob;

/// Where a folder the user imports comes from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum ImportSource {
    /// Picked on this computer.
    Local,
    /// Picked on a network share.
    Network,
    /// Just filled with the photos copied from a card.
    Card,
}

impl ImportSource {
    /// Hand `root` to `queue`. A folder the user excluded (itself or a
    /// parent) is imported only after they choose to restore it. False when
    /// it was not handed over (yet).
    pub(super) fn import(
        self,
        parent: &impl IsA<gtk4::Widget>,
        connection: &Rc<RefCell<Connection>>,
        root: String,
        queue: Rc<dyn Fn(String)>,
    ) -> bool {
        let blocked = match exclusions_of(&connection.borrow(), &root) {
            Ok(blocked) => blocked,
            Err(error) => {
                eprintln!("Could not read excluded folders: {error}");
                return false;
            }
        };
        if blocked.is_empty() {
            queue(root);
            return true;
        }
        let (heading, body) = self.excluded_message(&root);
        let dialog = adw::AlertDialog::builder()
            .heading(heading)
            .body(body)
            .close_response("cancel")
            .build();
        dialog.add_response("cancel", "Keep Excluded");
        dialog.add_response("restore", "Restore & Import");
        dialog.set_response_appearance("restore", adw::ResponseAppearance::Suggested);
        let connection = connection.clone();
        dialog.connect_response(Some("restore"), move |_, _| {
            for excluded in &blocked {
                if let Err(error) =
                    crate::db::restore_excluded_folder(&connection.borrow(), excluded)
                {
                    eprintln!("Could not restore excluded folder {excluded}: {error}");
                    return;
                }
            }
            queue(root.clone());
        });
        dialog.present(Some(parent));
        false
    }

    fn excluded_message(self, root: &str) -> (&'static str, String) {
        match self {
            Self::Local => (
                "This folder is excluded",
                "You previously chose Remove & Exclude. Restore this folder to the library and import its photos?".to_owned(),
            ),
            Self::Network => (
                "This network folder is excluded",
                "You previously chose Remove & Exclude. Restore this folder and import its photos?".to_owned(),
            ),
            Self::Card => (
                "The import folder is excluded",
                format!("Your photos were copied to {root}, but you previously chose Remove & Exclude for this folder, so PIC does not show it. Restore it to the library and import its photos? The copied files stay there either way."),
            ),
        }
    }
}

/// The user's exclusions that cover `root`.
fn exclusions_of(connection: &Connection, root: &str) -> anyhow::Result<Vec<String>> {
    let mut excluded = crate::db::excluded_folders(connection)?;
    excluded.retain(|entry| crate::db::path_is_excluded(root, std::slice::from_ref(entry)));
    Ok(excluded)
}

/// Register the local folder `root` (picked, or filled from a card) as
/// imported and queue it on the scan job. The caller starts the next scan.
/// An excluded folder is refused: its scan would find nothing.
pub(super) fn queue_local_import(
    connection: &RefCell<Connection>,
    job: &RefCell<ScanJob>,
    root: &str,
) -> Result<(), String> {
    let excluded = exclusions_of(&connection.borrow(), root).map_err(|error| error.to_string())?;
    if !excluded.is_empty() {
        return Err("the folder is excluded from the library".to_owned());
    }
    crate::db::mark_import_root(&connection.borrow(), root).map_err(|error| error.to_string())?;
    // Probe the new root now (off the GTK thread), so its rows are not shown
    // as unknown while the import runs.
    crate::source::roots().add_root(root);
    job.borrow_mut().queue_import(root.to_owned());
    Ok(())
}

/// A card copy that ends after another library was opened: register `root` in
/// `library`, where it was started, which shows the photos at its next
/// Refresh. False when `library` is still the open one. A folder excluded
/// there stays excluded.
pub(super) fn register_elsewhere(open: &Connection, library: Option<&Path>, root: &str) -> bool {
    let Some(library) = library else { return false };
    if crate::db::connection_path(open).is_ok_and(|open| open == library) {
        return false;
    }
    let registered = crate::db::open_existing(library).and_then(|connection| {
        if exclusions_of(&connection, root)?.is_empty() {
            crate::db::mark_import_root(&connection, root)?;
        }
        Ok(())
    });
    if let Err(error) = registered {
        eprintln!("Could not add {root} to the library it was imported for: {error:#}");
    }
    true
}

/// Save stopped network imports as paused, so they do not start again by
/// themselves when the library is opened. Local folders have nothing to save.
pub(super) fn pause_network_imports(connection: &Connection, roots: &[String]) {
    for root in roots {
        if let Err(error) = crate::db::pause_network_import(connection, root) {
            eprintln!("Could not save stopped import {root}: {error}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn catalogue(network_roots: &[&str]) -> Connection {
        let connection = Connection::open_in_memory().unwrap();
        connection.execute_batch(crate::db::SCHEMA).unwrap();
        for root in network_roots {
            crate::db::mark_import_root(&connection, root).unwrap();
            crate::db::register_network_import(&connection, root).unwrap();
        }
        connection
    }

    #[test]
    fn a_card_copy_goes_to_the_library_it_was_started_in() {
        let folder = std::env::temp_dir().join(format!("pic-card-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let a = crate::db::open(&folder.join("a.db")).unwrap();
        let b = crate::db::open(&folder.join("b.db")).unwrap();
        let started_in = crate::db::connection_path(&a).unwrap();
        let roots = |connection| crate::db::imported_root_paths(connection).unwrap();
        // Still open: the normal import does it.
        assert!(!register_elsewhere(&a, Some(&started_in), "/card/one"));
        assert!(roots(&a).is_empty());
        assert!(register_elsewhere(&b, Some(&started_in), "/card/one"));
        assert_eq!(roots(&a), ["/card/one"]);
        assert!(roots(&b).is_empty());
        drop((a, b));
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn a_local_import_is_registered_and_queued_once() {
        let connection = RefCell::new(catalogue(&[]));
        let job = RefCell::new(ScanJob::default());
        queue_local_import(&connection, &job, "/photos").unwrap();
        assert_eq!(job.borrow().waiting(), ["/photos"]);
        assert_eq!(
            crate::db::imported_root_paths(&connection.borrow()).unwrap(),
            vec!["/photos"]
        );
    }

    #[test]
    fn an_excluded_folder_is_never_registered_or_queued() {
        let connection = RefCell::new(catalogue(&[]));
        let job = RefCell::new(ScanJob::default());
        crate::db::exclude_folder(&connection.borrow(), "/photos").unwrap();
        assert!(queue_local_import(&connection, &job, "/photos/card").is_err());
        assert!(job.borrow().waiting().is_empty());
        assert!(crate::db::imported_root_paths(&connection.borrow())
            .unwrap()
            .is_empty());
    }

    #[test]
    fn switching_library_pauses_its_network_imports_instead_of_resuming_them() {
        let roots = ["smb://nas/first", "nfs://nas/second"];
        let connection = catalogue(&roots);
        let mut job = ScanJob::default();
        for root in roots {
            assert!(job.queue_import(root.into()));
        }
        job.start();
        pause_network_imports(&connection, &job.leave_library());
        assert!(crate::db::resumable_network_imports(&connection)
            .unwrap()
            .is_empty());
    }

    fn button(widget: &gtk4::Widget, label: &str) -> Option<gtk4::Button> {
        if let Some(button) = widget.downcast_ref::<gtk4::Button>() {
            if button.label().as_deref() == Some(label) {
                return Some(button.clone());
            }
        }
        let mut child = widget.first_child();
        while let Some(widget) = child {
            if let Some(found) = button(&widget, label) {
                return Some(found);
            }
            child = widget.next_sibling();
        }
        None
    }

    /// Photos copied from a card into an excluded folder are not lost
    /// silently: PIC asks, and imports the folder once it is restored.
    #[test]
    #[ignore = "requires a GTK display; run with --ignored --test-threads=1"]
    fn a_card_import_into_an_excluded_folder_asks_first() {
        adw::init().unwrap();
        let connection = Rc::new(RefCell::new(catalogue(&[])));
        crate::db::exclude_folder(&connection.borrow(), "/photos").unwrap();
        let window = adw::Window::new();
        window.present();
        let queued = Rc::new(RefCell::new(Vec::new()));
        let queue: Rc<dyn Fn(String)> = {
            let queued = queued.clone();
            Rc::new(move |root| queued.borrow_mut().push(root))
        };
        let settle = || {
            let context = gtk4::glib::MainContext::default();
            let until = std::time::Instant::now() + std::time::Duration::from_millis(500);
            while std::time::Instant::now() < until {
                while context.pending() {
                    context.iteration(false);
                }
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
        };
        let answer = |label: &str| {
            let folder = "/photos/card".to_owned();
            let handed_over =
                ImportSource::Card.import(&window, &connection, folder, queue.clone());
            assert!(!handed_over, "it waits for the answer");
            settle();
            let dialog = window
                .visible_dialog()
                .and_downcast::<adw::AlertDialog>()
                .expect("PIC asks about the excluded folder");
            assert!(dialog.body().contains("/photos/card"), "it says where");
            button(dialog.upcast_ref(), label)
                .unwrap_or_else(|| panic!("no button '{label}'"))
                .emit_clicked();
            settle();
            assert!(window.visible_dialog().is_none(), "{label} closes it");
        };

        answer("Keep Excluded");
        assert!(queued.borrow().is_empty(), "Keep Excluded imports nothing");

        answer("Restore & Import");
        assert_eq!(*queued.borrow(), ["/photos/card"]);
        assert!(crate::db::excluded_folders(&connection.borrow())
            .unwrap()
            .is_empty());
        window.close();
    }
}
