//! **Scan memory**: what a scan remembers about a folder for the next one:
//! the storage its photos were on, and the newest photo when it finished.
//!
//! It belongs to the folder's row and goes with it, however that row goes, so
//! a later folder with the same id starts without it.

use anyhow::Result;
use rusqlite::{params, Connection, OptionalExtension};

/// The storage recorded for `folder_id`, as the scanner wrote it.
pub fn storage(connection: &Connection, folder_id: i64) -> Result<Option<String>> {
    recall(connection, folder_id, "storage")
}

pub fn remember_storage(connection: &Connection, folder_id: i64, storage: &str) -> Result<()> {
    connection.execute(
        "INSERT INTO folder_scan_memory(folder_id, storage) VALUES (?1, ?2)
         ON CONFLICT(folder_id) DO UPDATE SET storage = excluded.storage",
        params![folder_id, storage],
    )?;
    Ok(())
}

/// The newest photo row when the last complete scan of `folder_id` ended.
pub fn newest_photo(connection: &Connection, folder_id: i64) -> Result<Option<i64>> {
    recall(connection, folder_id, "newest_photo")
}

pub fn remember_newest_photo(connection: &Connection, folder_id: i64, photo: i64) -> Result<()> {
    connection.execute(
        "INSERT INTO folder_scan_memory(folder_id, newest_photo) VALUES (?1, ?2)
         ON CONFLICT(folder_id) DO UPDATE SET newest_photo = excluded.newest_photo",
        params![folder_id, photo],
    )?;
    Ok(())
}

fn recall<T: rusqlite::types::FromSql>(
    connection: &Connection,
    folder_id: i64,
    column: &str,
) -> Result<Option<T>> {
    Ok(connection
        .query_row(
            &format!("SELECT {column} FROM folder_scan_memory WHERE folder_id = ?1"),
            [folder_id],
            |row| row.get(0),
        )
        .optional()?
        .flatten())
}

/// Older versions kept this in the settings, under the folder's id, and Clear
/// all left it there. Take over what is about the folder that has the id now
/// (its own path is in the record) and drop the rest.
pub(super) fn migrate(connection: &Connection) -> Result<()> {
    const OLD: &str = "key GLOB 'scan-devices:*' OR key GLOB 'scan-newest-photo:*'";
    let any: bool = connection.query_row(
        &format!("SELECT EXISTS(SELECT 1 FROM settings WHERE {OLD})"),
        [],
        |row| row.get(0),
    )?;
    if !any {
        return Ok(());
    }
    let transaction = super::write(connection)?;
    let folders = transaction
        .prepare(
            "SELECT f.id, f.path,
               (SELECT value FROM settings WHERE key = 'scan-devices:' || f.id),
               (SELECT value FROM settings WHERE key = 'scan-newest-photo:' || f.id)
             FROM folders f",
        )?
        .query_map([], |row| {
            Ok((
                row.get::<_, i64>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, Option<String>>(2)?,
                row.get::<_, Option<String>>(3)?,
            ))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    for (id, path, storage, newest) in folders {
        let storage = storage.filter(|storage| {
            serde_json::from_str::<serde_json::Value>(storage)
                .is_ok_and(|devices| devices.get(&path).is_some())
        });
        if let Some(storage) = storage {
            remember_storage(&transaction, id, &storage)?;
        }
        if let Some(newest) = newest.and_then(|newest| newest.parse().ok()) {
            remember_newest_photo(&transaction, id, newest)?;
        }
    }
    transaction.execute(&format!("DELETE FROM settings WHERE {OLD}"), [])?;
    transaction.commit()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_goes_with_the_folder_and_old_records_move_once() {
        let folder = std::env::temp_dir().join(format!("pic-folder-memory-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        let path = folder.join("library.db");
        let connection = crate::db::open(&path).unwrap();
        let kept = crate::db::insert_folder(&connection, "/a/kept").unwrap();
        let reused = crate::db::insert_folder(&connection, "/b/new").unwrap();
        for (key, value) in [
            (format!("scan-devices:{kept}"), r#"{"/a/kept":5}"#),
            (format!("scan-newest-photo:{kept}"), "41"),
            // Left by a folder that had this id before Clear all.
            (format!("scan-devices:{reused}"), r#"{"/media/old":6}"#),
            ("scan-devices:999".into(), r#"{"/gone":7}"#),
        ] {
            crate::db::set_setting(&connection, &key, value).unwrap();
        }
        drop(connection);

        let connection = crate::db::open(&path).unwrap();
        assert_eq!(
            storage(&connection, kept).unwrap().as_deref(),
            Some(r#"{"/a/kept":5}"#)
        );
        assert_eq!(newest_photo(&connection, kept).unwrap(), Some(41));
        assert_eq!(storage(&connection, reused).unwrap(), None);
        let left: i64 = connection
            .query_row(
                "SELECT COUNT(*) FROM settings WHERE key LIKE 'scan-devices%'
                 OR key LIKE 'scan-newest%'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(left, 0);

        crate::db::remove_folder(&connection, kept).unwrap();
        assert_eq!(newest_photo(&connection, kept).unwrap(), None);
        drop(connection);
        std::fs::remove_dir_all(folder).unwrap();
    }
}
