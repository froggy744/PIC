//! **Leftover records**: photos of the library whose file is gone while the
//! library also has the same picture at its new place. That happens when the
//! photos were moved outside PIC and the new folder was added before a
//! complete scan of the old one (a scan never gives a photo's edits to a copy
//! the library already had, see `missing_photos`).
//!
//! [`find`] lists every missing photo and what tidying does with it; it
//! changes nothing. [`tidy`] does it on request (Settings > Maintenance):
//!
//! - A record without the user's work goes; the copy stays.
//! - A record with work takes the copy's place, and with it keeps every edit,
//!   mark and album place.
//! - Anything not certain, or with work on both, is left alone.
//!
//! No photo file is read or changed.

use std::collections::HashSet;
use std::path::Path;

use anyhow::Result;
use rusqlite::{params, Connection};

use super::missing_photos::{certain_moves, Found, Gone, BATCH, HAS_WORK};
use crate::db;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tidy {
    /// The old record goes.
    Remove,
    /// The old record, with its work, takes the copy's place.
    KeepWork,
    /// No certain copy in the library.
    NoCopy,
    /// Both the old record and the copy carry work.
    BothHaveWork,
}

#[derive(Clone, Debug)]
pub struct Leftover {
    id: i64,
    pub path: String,
    /// The record and path of the same picture at its new place.
    copy: Option<(i64, String)>,
    pub tidy: Tidy,
}

impl Leftover {
    pub fn copy_path(&self) -> Option<&str> {
        self.copy.as_ref().map(|(_, path)| path.as_str())
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Tidied {
    pub removed: usize,
    pub work_kept: usize,
}

/// `exists` tells whether the file at a path (of that folder) is there;
/// `None` when that is not known, and then nothing is concluded about it.
pub fn find(
    connection: &Connection,
    mut exists: impl FnMut(&str, Option<i64>) -> Option<bool>,
) -> Result<Vec<Leftover>> {
    let mut statement = connection.prepare(&format!(
        "SELECT p.id, p.path, p.folder_id, p.mtime, p.size_bytes, {HAS_WORK}
         FROM photos p WHERE COALESCE(p.trashed, 0) = 0 ORDER BY p.path"
    ))?;
    let mut rows = statement.query([])?;
    let (mut gone, mut gone_work) = (Vec::new(), Vec::<bool>::new());
    let (mut found, mut found_work) = (Vec::new(), Vec::<bool>::new());
    while let Some(row) = rows.next()? {
        let (id, path): (i64, String) = (row.get(0)?, row.get(1)?);
        let folder_id = row.get(2)?;
        let (mtime, size, work) = (row.get(3)?, row.get(4)?, row.get(5)?);
        match exists(&path, folder_id) {
            Some(true) => {
                found.push(Found {
                    path,
                    folder_id,
                    mtime,
                    size,
                    row: Some(id),
                });
                found_work.push(work);
            }
            Some(false) => {
                gone.push(Gone {
                    id,
                    path,
                    mtime,
                    size,
                    shown: true,
                    removed: false,
                    in_root: true,
                });
                gone_work.push(work);
            }
            None => {}
        }
    }

    let mut copies = vec![None; gone.len()];
    for (from, to) in certain_moves(&gone, &found, |_, _| true) {
        copies[from] = Some(to);
    }
    // Several copies of one file: any of them shows that a record without
    // work is not needed. Work is only moved to a copy that is certain.
    let mut by_file = std::collections::HashMap::new();
    for (index, file) in found.iter().enumerate() {
        if let Some(key) = same_file(&file.path, file.mtime, file.size) {
            by_file.entry(key).or_insert(index);
        }
    }
    for (index, photo) in gone.iter().enumerate() {
        if copies[index].is_none() && !gone_work[index] {
            copies[index] = same_file(&photo.path, photo.mtime, photo.size)
                .and_then(|key| by_file.get(&key).copied());
        }
    }

    Ok(gone
        .into_iter()
        .enumerate()
        .map(|(index, photo)| Leftover {
            id: photo.id,
            path: photo.path,
            copy: copies[index].and_then(|to| Some((found[to].row?, found[to].path.clone()))),
            tidy: match copies[index] {
                None => Tidy::NoCopy,
                Some(_) if !gone_work[index] => Tidy::Remove,
                Some(to) if found_work[to] => Tidy::BothHaveWork,
                Some(_) => Tidy::KeepWork,
            },
        })
        .collect())
}

/// File name, modified time and size.
fn same_file(
    path: &str,
    mtime: Option<i64>,
    size: Option<i64>,
) -> Option<(std::ffi::OsString, i64, i64)> {
    Some((
        Path::new(path).file_name()?.to_owned(),
        mtime?,
        size.filter(|size| *size > 0)?,
    ))
}

/// Do what [`find`] planned. A record that changed since then is left alone.
/// Not while a scan runs: a scan decides about missing photos itself.
pub fn tidy(connection: &Connection, leftovers: &[Leftover], _: &super::NoScan) -> Result<Tidied> {
    let mut tidied = Tidied::default();
    // Work first: it needs the copy's record, which removals never touch.
    let (work, plain): (Vec<_>, Vec<_>) = leftovers
        .iter()
        .filter(|photo| matches!(photo.tidy, Tidy::Remove | Tidy::KeepWork))
        .partition(|photo| photo.tidy == Tidy::KeepWork);
    let mut replaced = HashSet::new();
    for chunk in work.chunks(BATCH) {
        let transaction = db::write(connection)?;
        for photo in chunk {
            let Some((copy, new_path)) = &photo.copy else {
                continue;
            };
            let folder: Option<Option<i64>> = {
                let mut statement = transaction.prepare_cached(
                    "SELECT folder_id FROM photos WHERE id = ?1 AND path = ?2 AND trashed = 0
                     AND EXISTS(SELECT 1 FROM photos WHERE id = ?3 AND path = ?4 AND trashed = 0)",
                )?;
                let mut rows = statement.query(params![copy, new_path, photo.id, photo.path])?;
                match rows.next()? {
                    Some(row) => Some(row.get(0)?),
                    None => None,
                }
            };
            let Some(folder) = folder else { continue };
            let freed = transaction.execute(
                &format!("DELETE FROM photos AS p WHERE p.id = ?1 AND NOT {HAS_WORK}"),
                [copy],
            )?;
            if freed == 0 {
                continue;
            }
            transaction.execute(
                "UPDATE photos SET path = ?2, folder_id = ?3 WHERE id = ?1",
                params![photo.id, new_path, folder],
            )?;
            replaced.insert(*copy);
            tidied.work_kept += 1;
        }
        transaction.commit()?;
    }
    for chunk in plain.chunks(BATCH) {
        let transaction = db::write(connection)?;
        for photo in chunk {
            let Some((copy, new_path)) = &photo.copy else {
                continue;
            };
            // The picture must still be in the library: as the copy, or as
            // the record that took its place.
            tidied.removed += transaction.execute(
                &format!(
                    "DELETE FROM photos AS p WHERE p.id = ?1 AND p.path = ?2 AND NOT {HAS_WORK}
                     AND EXISTS(SELECT 1 FROM photos c WHERE c.path = ?3 AND c.trashed = 0
                                AND (c.id = ?4 OR ?5))"
                ),
                params![
                    photo.id,
                    photo.path,
                    new_path,
                    copy,
                    replaced.contains(copy)
                ],
            )?;
        }
        transaction.commit()?;
    }
    Ok(tidied)
}

#[cfg(test)]
mod tests {
    use super::super::NoScan;
    use super::*;

    /// Records: (path, size, rating). A path under `/new` exists, under
    /// `/off` is on a drive that is away, any other is missing.
    fn library(records: &[(&str, i64, i64)]) -> Connection {
        let db = Connection::open_in_memory().unwrap();
        db.execute_batch(crate::db::SCHEMA).unwrap();
        db.pragma_update(None, "foreign_keys", "ON").unwrap();
        for (path, size, rating) in records {
            db.execute(
                "INSERT INTO photos(path,mtime,size_bytes,rating) VALUES(?1,10,?2,?3)",
                params![path, size, rating],
            )
            .unwrap();
        }
        db
    }

    fn exists(path: &str, _: Option<i64>) -> Option<bool> {
        (!path.starts_with("/off")).then(|| path.starts_with("/new"))
    }

    fn shown(db: &Connection) -> Vec<(String, i64)> {
        db.prepare("SELECT path, rating FROM photos ORDER BY path")
            .unwrap()
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
            .unwrap()
            .map(Result::unwrap)
            .collect()
    }

    #[test]
    fn old_records_go_and_their_work_moves_to_the_copy() {
        let db = library(&[
            ("/old/plain.jpg", 100, 0),
            ("/new/plain.jpg", 100, 0),
            ("/old/album.jpg", 200, 0),
            ("/new/album.jpg", 200, 0),
            ("/old/twice.jpg", 300, 0),
            ("/new/a/twice.jpg", 300, 0),
            ("/new/b/twice.jpg", 300, 0),
        ]);
        db.execute_batch(
            "INSERT INTO albums(id,name) VALUES(1,'Trip');
             INSERT INTO album_photos SELECT 1, id FROM photos WHERE path='/old/album.jpg';",
        )
        .unwrap();

        let found = find(&db, exists).unwrap();
        assert_eq!(shown(&db).len(), 7, "looking changes nothing");
        assert_eq!(
            tidy(&db, &found, &NoScan::wait()).unwrap(),
            Tidied {
                removed: 2,
                work_kept: 1
            }
        );
        let paths: Vec<_> = shown(&db).into_iter().map(|(path, _)| path).collect();
        assert_eq!(
            paths,
            [
                "/new/a/twice.jpg",
                "/new/album.jpg",
                "/new/b/twice.jpg",
                "/new/plain.jpg"
            ]
        );
        let in_album: String = db
            .query_row(
                "SELECT p.path FROM album_photos a JOIN photos p ON p.id=a.photo_id",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(in_album, "/new/album.jpg");
    }

    #[test]
    fn what_is_not_certain_is_left_alone() {
        let records = [
            // No copy; the same size but another name twice; work on both;
            // rated with two copies; a drive that is away.
            ("/old/gone.jpg", 100, 0),
            ("/old/1.jpg", 200, 0),
            ("/old/2.jpg", 200, 0),
            ("/new/x.jpg", 200, 0),
            ("/old/both.jpg", 300, 4),
            ("/new/both.jpg", 300, 5),
            ("/old/rated.jpg", 400, 3),
            ("/new/a/rated.jpg", 400, 0),
            ("/new/b/rated.jpg", 400, 0),
            ("/off/away.jpg", 500, 0),
            ("/new/away.jpg", 500, 0),
        ];
        let db = library(&records);
        let before = shown(&db);
        let found = find(&db, exists).unwrap();
        assert_eq!(found.len(), 5, "the drive that is away is not missing");
        assert_eq!(
            tidy(&db, &found, &NoScan::wait()).unwrap(),
            Tidied::default()
        );
        assert_eq!(shown(&db), before);
    }

    #[test]
    fn a_copy_edited_after_the_list_was_made_keeps_its_record() {
        let db = library(&[("/old/a.jpg", 100, 4), ("/new/a.jpg", 100, 0)]);
        let found = find(&db, exists).unwrap();
        assert_eq!(found[0].tidy, Tidy::KeepWork);
        db.execute("UPDATE photos SET rating=2 WHERE path='/new/a.jpg'", [])
            .unwrap();
        assert_eq!(
            tidy(&db, &found, &NoScan::wait()).unwrap(),
            Tidied::default()
        );
        assert_eq!(shown(&db).len(), 2);
    }
}
