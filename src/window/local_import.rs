//! Explicit local folder import: register the root and authorize one scan.

use rusqlite::Connection;
use std::cell::RefCell;
use std::rc::Rc;

/// Register `root` as an imported folder and queue it on the scan job.
/// The caller starts the next scan.
pub(super) fn queue_local_import(
    connection: &Rc<RefCell<Connection>>,
    job: &Rc<RefCell<super::ScanJobState>>,
    root: &str,
) -> Result<(), String> {
    crate::db::mark_import_root(&connection.borrow(), root).map_err(|error| error.to_string())?;
    // Probe the new root now (off the GTK thread), so its rows are not shown
    // as unknown while the import runs.
    crate::source::roots().add_root(root);
    let mut job = job.borrow_mut();
    job.authorize_photo_scan(super::PhotoScanRequestReason::ImportFolder)
        .expect("local import is an authorized scan reason");
    job.pending.push_back(root.to_string());
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ordinary_folder_import_registers_and_authorizes_one_scan() {
        let connection = Connection::open_in_memory().unwrap();
        connection.execute_batch(crate::db::SCHEMA).unwrap();
        let connection = Rc::new(RefCell::new(connection));
        let job = Rc::new(RefCell::new(super::super::ScanJobState::default()));
        queue_local_import(&connection, &job, "/photos").unwrap();
        assert_eq!(job.borrow().kind, Some(super::super::ScanJobKind::Import));
        assert_eq!(job.borrow().generation, 1);
        assert_eq!(
            job.borrow().pending.front().map(String::as_str),
            Some("/photos")
        );
        assert_eq!(
            crate::db::imported_root_paths(&connection.borrow()).unwrap(),
            vec!["/photos"]
        );
    }
}
