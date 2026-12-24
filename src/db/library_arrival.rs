//! **Library arrival**: how a library comes into PIC, for Settings and for the
//! recovery window at startup.
//!
//! The caller says what the user asked for and gets a registered library, or
//! the reason there is none. Opening it is the caller's next step: a running
//! window switches to it, the recovery window builds its first one.
//!
//! PIC's own backups are never used in place: opening one restores a copy,
//! because old automatic backups are deleted as new ones are made.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use rusqlite::{Connection, OpenFlags};

use super::LibraryEntry;

/// What the user asked for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LibraryArrival {
    /// A new, empty library in PIC's own folder.
    Create { name: String, description: String },
    /// A database file the user chose.
    Open(PathBuf),
    /// A new library from a backup, which stays as it is.
    Restore(PathBuf),
}

impl LibraryArrival {
    /// Bring the library in. It copies when it restores, so a window runs it
    /// on a worker.
    pub fn bring_in(self) -> Result<LibraryEntry> {
        match self {
            Self::Create { name, description } => {
                let path = super::suggested_library_path(&name)?;
                super::create_library(&path, &name, &description)
            }
            Self::Open(path) => {
                if let Some(known) = registered_at(&path)? {
                    return Ok(known);
                }
                ensure_pic_library(&path)?;
                if is_pic_backup(&path) {
                    return restore(&path);
                }
                super::add_existing_library(&path, &name_of(&path), "")
            }
            Self::Restore(path) => {
                ensure_pic_library(&path)?;
                restore(&path)
            }
        }
    }
}

/// Whether `path` is one of the backups PIC keeps in its own folder.
pub fn is_pic_backup(path: &Path) -> bool {
    super::backup_directory().is_ok_and(|backups| resolved(path).starts_with(resolved(&backups)))
}

/// What a library file is called when nobody named it.
pub fn name_of(path: &Path) -> String {
    path.file_stem()
        .and_then(|stem| stem.to_str())
        .filter(|stem| !stem.trim().is_empty())
        .unwrap_or("PIC Library")
        .to_owned()
}

fn restore(backup: &Path) -> Result<LibraryEntry> {
    let name = format!("Restored {}", name_of(backup));
    let destination = super::suggested_library_path(&name)?;
    super::restore_as_library(
        backup,
        &destination,
        &name,
        &format!("Restored from {}", backup.display()),
    )
}

fn registered_at(path: &Path) -> Result<Option<LibraryEntry>> {
    let path = resolved(path);
    Ok(super::known_libraries()?
        .into_iter()
        .find(|library| resolved(&library.path) == path))
}

fn resolved(path: &Path) -> PathBuf {
    path.canonicalize().unwrap_or_else(|_| path.to_path_buf())
}

/// Opening a database for use creates PIC's tables in it, so look first,
/// without writing. Every version of PIC has had these tables.
fn ensure_pic_library(path: &Path) -> Result<()> {
    anyhow::ensure!(path.is_file(), "There is no file at {}", path.display());
    let tables = || -> rusqlite::Result<i64> {
        Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)?.query_row(
            "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table'
             AND name IN ('photos', 'folders', 'albums', 'settings')",
            [],
            |row| row.get(0),
        )
    };
    let found = tables().with_context(|| format!("Could not read {}", path.display()))?;
    anyhow::ensure!(found == 4, "{} is not a PIC library", path.display());
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// PIC's data folders in a temporary home for one test.
    struct Home {
        root: PathBuf,
        saved: Vec<(&'static str, Option<std::ffi::OsString>)>,
    }

    impl Home {
        fn new(label: &str) -> Self {
            let root = std::env::temp_dir().join(format!(
                "pic-library-arrival-{label}-{}",
                std::process::id()
            ));
            let _ = std::fs::remove_dir_all(&root);
            let saved = [
                ("HOME", root.clone()),
                ("XDG_DATA_HOME", root.join(".local/share")),
                ("XDG_CONFIG_HOME", root.join(".config")),
            ]
            .map(|(key, value)| {
                let old = std::env::var_os(key);
                std::fs::create_dir_all(&value).unwrap();
                std::env::set_var(key, value);
                (key, old)
            })
            .into();
            Self { root, saved }
        }

        fn library(&self, path: &Path, marker: &str) {
            let connection = crate::db::open(path).unwrap();
            crate::db::set_setting(&connection, "marker", marker).unwrap();
        }
    }

    impl Drop for Home {
        fn drop(&mut self) {
            for (key, value) in &self.saved {
                match value {
                    Some(value) => std::env::set_var(key, value),
                    None => std::env::remove_var(key),
                }
            }
            let _ = std::fs::remove_dir_all(&self.root);
        }
    }

    fn marker(path: &Path) -> Option<String> {
        crate::db::setting(&crate::db::open_existing(path).unwrap(), "marker").unwrap()
    }

    #[test]
    fn a_backup_is_restored_and_never_used_in_place() {
        let home = Home::new("backup");
        let backup = crate::db::backup_directory()
            .unwrap()
            .join("some-library/auto-2026-09-01-120000.db");
        home.library(&backup, "from the backup");

        let library = LibraryArrival::Open(backup.clone()).bring_in().unwrap();

        assert_ne!(library.path, backup);
        assert!(!is_pic_backup(&library.path));
        assert_eq!(marker(&library.path).as_deref(), Some("from the backup"));
        assert!(backup.is_file());
    }

    #[test]
    fn a_file_that_is_no_pic_library_is_refused_and_left_alone() {
        let home = Home::new("foreign");
        let foreign = home.root.join("music.db");
        Connection::open(&foreign)
            .unwrap()
            .execute_batch("CREATE TABLE songs(id INTEGER PRIMARY KEY)")
            .unwrap();
        let text = home.root.join("notes.db");
        std::fs::write(&text, "not a database, only text in a file").unwrap();
        for path in [foreign, text, home.root.join("missing.db")] {
            let before = std::fs::read(&path).ok();
            for request in [
                LibraryArrival::Open(path.clone()),
                LibraryArrival::Restore(path.clone()),
            ] {
                assert!(request.bring_in().is_err(), "{}", path.display());
            }
            assert_eq!(std::fs::read(&path).ok(), before);
        }
    }

    #[test]
    fn a_library_is_registered_once_under_any_spelling_of_its_path() {
        let home = Home::new("known");
        let path = home.root.join("Holiday.db");
        home.library(&path, "holiday");
        let first = LibraryArrival::Open(path.clone()).bring_in().unwrap();
        assert_eq!((first.name.as_str(), &first.path), ("Holiday", &path));
        let count = crate::db::known_libraries().unwrap().len();

        let link = home.root.join("link.db");
        std::os::unix::fs::symlink(&path, &link).unwrap();
        for spelling in [path, link] {
            let again = LibraryArrival::Open(spelling).bring_in().unwrap();
            assert_eq!(again.id, first.id);
        }
        assert_eq!(crate::db::known_libraries().unwrap().len(), count);
    }
}
