//! Folder imports: register the root in the catalogue and queue it on the
//! **scan job**.

use rusqlite::Connection;
use std::cell::RefCell;

use super::scan_job::ScanJob;

/// Register the local folder `root` (picked, or filled from a card) as
/// imported and queue it on the scan job. The caller starts the next scan.
pub(super) fn queue_local_import(
    connection: &RefCell<Connection>,
    job: &RefCell<ScanJob>,
    root: &str,
) -> Result<(), String> {
    crate::db::mark_import_root(&connection.borrow(), root).map_err(|error| error.to_string())?;
    // Probe the new root now (off the GTK thread), so its rows are not shown
    // as unknown while the import runs.
    crate::source::roots().add_root(root);
    job.borrow_mut().queue_import(root.to_owned());
    Ok(())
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
}
