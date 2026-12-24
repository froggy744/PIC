//! **Database snapshot**: one consistent copy of a library's database in a
//! new file, for manual backups, automatic backups and restoring.
//!
//! The copy gets its name only once it is complete and checked. A copy that
//! fails leaves nothing behind, and no file is ever replaced.

use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{Context, Result};
use rusqlite::{backup::Backup, Connection, OpenFlags};

/// Copy the database at `source` to `destination`, a file that does not exist
/// yet. The library may be open, and a scan may be saving to it meanwhile.
pub(super) fn take(source: &Path, destination: &Path) -> Result<()> {
    anyhow::ensure!(
        !destination.exists(),
        "a file already exists at {}",
        destination.display()
    );
    let folder = destination
        .parent()
        .context("the new database has no parent folder")?;
    std::fs::create_dir_all(folder)?;
    let partial = Partial::beside(destination)?;

    let source = Connection::open_with_flags(source, OpenFlags::SQLITE_OPEN_READ_ONLY)
        .with_context(|| format!("could not open database {}", source.display()))?;
    source.busy_timeout(Duration::from_secs(2))?;
    // Copy one moment of the library: without this read, every save made
    // between two steps would start the copy again from the beginning.
    let _moment = source.unchecked_transaction()?;
    source.query_row("SELECT COUNT(*) FROM sqlite_master", [], |_| Ok(()))?;

    let mut target = Connection::open(&partial.0)?;
    Backup::new(&source, &mut target)?.run_to_completion(128, Duration::from_millis(10), None)?;
    let integrity: String = target.query_row("PRAGMA integrity_check", [], |row| row.get(0))?;
    anyhow::ensure!(integrity == "ok", "integrity check failed: {integrity}");
    drop(target);

    std::fs::rename(&partial.0, destination)?;
    Ok(())
}

/// The unfinished copy, removed however the snapshot ends.
struct Partial(PathBuf);

impl Partial {
    /// A name of its own, so what an earlier crash left is never in the way.
    fn beside(destination: &Path) -> Result<Self> {
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let mut name = destination
            .file_name()
            .context("the new database has no name")?
            .to_owned();
        name.push(format!(
            ".{}-{}-{}.partial",
            std::process::id(),
            chrono::Utc::now().timestamp_millis(),
            NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        ));
        Ok(Self(destination.with_file_name(name)))
    }
}

impl Drop for Partial {
    fn drop(&mut self) {
        for suffix in ["", "-wal", "-shm", "-journal"] {
            let mut path = self.0.clone().into_os_string();
            path.push(suffix);
            let _ = std::fs::remove_file(path);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folder(label: &str) -> PathBuf {
        let folder =
            std::env::temp_dir().join(format!("pic-snapshot-{label}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(&folder).unwrap();
        folder
    }

    #[test]
    fn a_failed_copy_leaves_nothing_and_never_replaces_a_file() {
        let folder = folder("failed");
        let source = folder.join("library.db");
        drop(crate::db::open(&source).unwrap());
        // Damage a page past the header: it opens and copies, but the check
        // of the copy fails.
        let mut bytes = std::fs::read(&source).unwrap();
        let middle = bytes.len() / 2;
        bytes[middle..middle + 8192].fill(0xff);
        let damaged = folder.join("damaged.db");
        std::fs::write(&damaged, bytes).unwrap();
        let copies = folder.join("copies");

        assert!(take(&damaged, &copies.join("copy.db")).is_err());
        assert_eq!(std::fs::read_dir(&copies).unwrap().count(), 0);

        // The same name works once the source is sound, and only once.
        take(&source, &copies.join("copy.db")).unwrap();
        assert!(take(&source, &copies.join("copy.db")).is_err());
        assert_eq!(std::fs::read_dir(&copies).unwrap().count(), 1);
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn saves_during_the_copy_do_not_start_it_again() {
        let folder = folder("busy");
        let source = folder.join("library.db");
        let library = crate::db::open(&source).unwrap();
        // About 20 steps of 128 pages, each followed by a save.
        library
            .execute_batch(
                "WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < 2500)
                 INSERT INTO settings SELECT 'large-' || i, hex(zeroblob(2000)) FROM n",
            )
            .unwrap();
        let (done, stop) = std::sync::mpsc::channel::<()>();
        let copy = {
            let (source, copy) = (source.clone(), folder.join("copy.db"));
            std::thread::spawn(move || {
                let result = take(&source, &copy);
                drop(done);
                result
            })
        };
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        while stop.try_recv() == Err(std::sync::mpsc::TryRecvError::Empty) {
            assert!(std::time::Instant::now() < deadline, "the copy never ends");
            crate::db::set_setting(&library, "scan", "saved").unwrap();
            std::thread::sleep(Duration::from_millis(5));
        }
        copy.join().unwrap().unwrap();
        drop(library);
        std::fs::remove_dir_all(folder).unwrap();
    }
}
