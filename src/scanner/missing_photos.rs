//! Missing photos: what becomes of catalogue rows a complete scan did not
//! list. One rule for local and network scans, decided in this order:
//!
//! 1. Nothing is concluded about what the scan could not read.
//! 2. A photo that turned up elsewhere (moved or renamed outside PIC) keeps its
//!    row, and with it every edit, mark and album place.
//! 3. A photo that is gone and carries the user's work is hidden, and comes
//!    back with that work when its file does. Any other row is removed.
//!
//! A hidden photo gives up its path, so another file saved under that name
//! later is a photo of its own and never inherits the edits.
//!
//! A photo in the Trash is shown again when its file is found back. One the
//! user removed from the library stays hidden.

use std::collections::{HashMap, HashSet};
use std::path::Path;

use anyhow::Result;
use rusqlite::{params, Connection, OptionalExtension};

use super::ScanControl;
use crate::db;

/// Rows per write transaction, so other writers never wait long.
pub(super) const BATCH: usize = 128;

/// Whether photo `p` carries anything the user made.
pub(super) const HAS_WORK: &str = "(p.edit_recipe <> '' OR COALESCE(p.rotation, 0) <> 0
    OR COALESCE(p.favorite, 0) <> 0 OR p.rating <> 0
    OR EXISTS(SELECT 1 FROM album_photos a WHERE a.photo_id = p.id)
    OR EXISTS(SELECT 1 FROM albums a WHERE a.cover_photo_id = p.id)
    OR EXISTS(SELECT 1 FROM scrapbook_details s WHERE s.photo_id = p.id
              AND (s.note <> '' OR s.tags <> '[]'))
    OR EXISTS(SELECT 1 FROM collage_projects c WHERE c.photo_id = p.id))";

const ROOT_FOLDERS: &str = "WITH RECURSIVE inside(id) AS (
    SELECT ?1 UNION ALL
    SELECT f.id FROM folders f JOIN inside ON f.parent_id = inside.id)";

/// A listed file the catalogue has no row for yet.
pub(super) struct NewFile {
    pub path: String,
    pub folder_id: i64,
    pub mtime: Option<i64>,
    pub size: Option<i64>,
}

/// What one complete scan of an imported root saw.
pub(super) struct Listing<'a> {
    pub root_id: i64,
    /// [`newest_photo`] when the scan began: later rows are its own finds.
    pub newest_before: i64,
    pub photo_listed: &'a dyn Fn(&str) -> Result<bool>,
    pub folder_listed: &'a dyn Fn(&str) -> Result<bool>,
    pub new_files: Vec<NewFile>,
    /// Folders (and files) the scan could not read.
    pub unread: &'a [String],
    /// The storage was checked to be the one the photos came from. Without
    /// that, a listing with no photos at all proves nothing.
    pub storage_proven: bool,
}

/// What changed, for the scan to report.
#[derive(Default)]
pub(super) struct Outcome {
    /// Shown photos that have a new path.
    pub moved: Vec<db::Photo>,
    /// Hidden photos that are shown again.
    pub returned: Vec<db::Photo>,
    /// Photos no longer shown: removed, or hidden with their work.
    pub removed: Vec<i64>,
    pub folders_removed: bool,
    /// The storage answered but listed no photo of the ones PIC knows there,
    /// so nothing was changed.
    pub listed_nothing: bool,
}

/// A photo whose file is not where the catalogue says.
pub(super) struct Gone {
    pub id: i64,
    pub path: String,
    pub mtime: Option<i64>,
    pub size: Option<i64>,
    pub shown: bool,
    /// Taken out of the library by the user.
    pub removed: bool,
    /// From the root being scanned, rather than found missing earlier.
    pub in_root: bool,
}

/// A file that may be where a gone photo went.
pub(super) struct Found {
    pub path: String,
    pub folder_id: Option<i64>,
    pub mtime: Option<i64>,
    pub size: Option<i64>,
    /// Its row, when a scan already added it as a new photo.
    pub row: Option<i64>,
}

/// The newest photo row, to tell a scan's own finds from what was there.
pub(super) fn newest_photo(connection: &Connection) -> Result<i64> {
    Ok(
        connection.query_row("SELECT COALESCE(MAX(id), 0) FROM photos", [], |row| {
            row.get(0)
        })?,
    )
}

/// Note that everything under the root has been accounted for: a photo added
/// after this can be where one of the root's photos moved to.
pub(super) fn remember_finished(connection: &Connection, root_id: i64) -> Result<()> {
    db::scan_memory::remember_newest_photo(connection, root_id, newest_photo(connection)?)
}

pub(super) fn reconcile(
    connection: &Connection,
    listing: &Listing,
    control: &ScanControl,
) -> Result<Outcome> {
    let mut outcome = Outcome::default();
    let (mut gone, any_listed) = gone_from_root(connection, listing)?;
    if !listing.storage_proven && !any_listed && gone.iter().any(|photo| photo.shown) {
        outcome.listed_nothing = true;
        return Ok(outcome);
    }
    // A removed photo stays hidden where it was, file or no file; its folder's
    // row may go, and the id be used again.
    for photo in gone.iter().filter(|photo| photo.removed) {
        connection.execute(
            "UPDATE photos SET folder_id = NULL WHERE id = ?1",
            [photo.id],
        )?;
    }
    gone.retain(|photo| !photo.removed);
    gone.extend(gone_elsewhere(connection, listing.root_id)?);
    follow_moves(connection, listing, &mut gone, control, &mut outcome)?;
    gone.retain(|photo| photo.in_root);
    remove_or_hide(connection, &gone, control, &mut outcome)?;
    if !control.is_cancelled() {
        outcome.folders_removed = remove_folders(connection, listing, control)?;
    }
    Ok(outcome)
}

/// The root's photos the scan proved absent, and whether it listed any other.
fn gone_from_root(connection: &Connection, listing: &Listing) -> Result<(Vec<Gone>, bool)> {
    let mut any_listed = !listing.new_files.is_empty();
    let mut gone = Vec::new();
    let mut statement = connection.prepare(&format!(
        "{ROOT_FOLDERS} SELECT id, path, mtime, size_bytes, trashed,
           COALESCE(hidden_by = 'removed', 0) FROM photos
         WHERE folder_id IN inside"
    ))?;
    let mut rows = statement.query([listing.root_id])?;
    while let Some(row) = rows.next()? {
        let path: String = row.get(1)?;
        if (listing.photo_listed)(&path)? {
            any_listed = true;
        } else if !db::path_is_excluded(&path, listing.unread) {
            gone.push(Gone {
                id: row.get(0)?,
                path,
                mtime: row.get(2)?,
                size: row.get(3)?,
                shown: !row.get::<_, bool>(4)?,
                removed: row.get(5)?,
                in_root: true,
            });
        }
    }
    Ok((gone, any_listed))
}

/// Photos known to be gone from anywhere else: hidden ones, and those of an
/// imported folder that was itself renamed, moved or deleted.
fn gone_elsewhere(connection: &Connection, root_id: i64) -> Result<Vec<Gone>> {
    let mut gone = connection
        .prepare("SELECT id, path, mtime, size_bytes FROM photos WHERE hidden_by = 'gone'")?
        .query_map([], |row| {
            let id = row.get(0)?;
            Ok(Gone {
                id,
                path: original_path(id, row.get(1)?),
                mtime: row.get(2)?,
                size: row.get(3)?,
                shown: false,
                removed: false,
                in_root: false,
            })
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let roots = connection
        .prepare(
            "SELECT id, path FROM folders WHERE id <> ?1
             AND id IN (SELECT folder_id FROM folder_scan_memory WHERE storage IS NOT NULL)",
        )?
        .query_map([root_id], |row| Ok((row.get(0)?, row.get(1)?)))?
        .collect::<rusqlite::Result<Vec<(i64, String)>>>()?;
    for (id, path) in roots {
        if !super::root_was_deleted(connection, id, &path) {
            continue;
        }
        let mut statement = connection.prepare(&format!(
            "{ROOT_FOLDERS} SELECT id, path, mtime, size_bytes FROM photos
             WHERE folder_id IN inside AND trashed = 0"
        ))?;
        let rows = statement.query_map([id], |row| {
            Ok(Gone {
                id: row.get(0)?,
                path: row.get(1)?,
                mtime: row.get(2)?,
                size: row.get(3)?,
                shown: true,
                removed: false,
                in_root: false,
            })
        })?;
        for photo in rows {
            gone.push(photo?);
        }
    }
    Ok(gone)
}

fn hidden_path(id: i64, path: &str) -> String {
    format!("gone://{id}/{path}")
}

fn original_path(id: i64, hidden: String) -> String {
    match hidden.strip_prefix(&format!("gone://{id}/")) {
        Some(path) => path.to_owned(),
        None => hidden,
    }
}

/// Give each gone photo the file it certainly became, and drop it from `gone`.
fn follow_moves(
    connection: &Connection,
    listing: &Listing,
    gone: &mut Vec<Gone>,
    control: &ScanControl,
    outcome: &mut Outcome,
) -> Result<()> {
    if gone.is_empty() {
        return Ok(());
    }
    // A photo of this root can have moved to anything added since the root was
    // last scanned; one found missing earlier only to what this scan found.
    let since_finished = db::scan_memory::newest_photo(connection, listing.root_id)?
        .unwrap_or(listing.newest_before)
        .min(listing.newest_before);
    let gone_ids = gone.iter().map(|photo| photo.id).collect::<HashSet<_>>();
    let mut found = listing
        .new_files
        .iter()
        .map(|file| Found {
            path: file.path.clone(),
            folder_id: Some(file.folder_id),
            mtime: file.mtime,
            size: file.size,
            row: None,
        })
        .collect::<Vec<_>>();
    let added = connection
        .prepare(&format!(
            "SELECT p.id, p.path, p.folder_id, p.mtime, p.size_bytes FROM photos p
             WHERE p.id > ?1 AND p.trashed = 0 AND NOT {HAS_WORK}"
        ))?
        .query_map([since_finished], |row| {
            Ok(Found {
                row: Some(row.get(0)?),
                path: row.get(1)?,
                folder_id: row.get(2)?,
                mtime: row.get(3)?,
                size: row.get(4)?,
            })
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    found.extend(
        added
            .into_iter()
            .filter(|found| found.row.is_some_and(|row| !gone_ids.contains(&row))),
    );

    let pairs = certain_moves(gone, &found, |gone, found| {
        gone.in_root || found.row.is_none_or(|row| row > listing.newest_before)
    });
    let mut settled = HashSet::new();
    for chunk in pairs.chunks(BATCH) {
        if control.is_cancelled() {
            break;
        }
        let transaction = db::write(connection)?;
        let mut done = Vec::new();
        for &(from, to) in chunk {
            let (photo, file) = (&gone[from], &found[to]);
            if let Some(row) = file.row {
                // Edited since it was found: it is a photo of its own now.
                let replaced = transaction.execute(
                    &format!("DELETE FROM photos AS p WHERE p.id = ?1 AND NOT {HAS_WORK}"),
                    [row],
                )?;
                if replaced == 0 {
                    continue;
                }
            }
            transaction.execute(
                "UPDATE photos SET path = ?2, folder_id = ?3, trashed = 0, hidden_by = NULL,
                   hidden_at = NULL WHERE id = ?1",
                params![photo.id, file.path, file.folder_id],
            )?;
            done.push((from, to));
        }
        transaction.commit()?;
        for (from, to) in done {
            let (photo, file) = (&gone[from], &found[to]);
            crate::thumbnail::follow_moved_photo(&photo.path, &file.path, photo.mtime, photo.size);
            outcome.removed.extend(file.row);
            if let Some(record) = db::photo(connection, photo.id)? {
                if photo.shown {
                    outcome.moved.push(record);
                } else {
                    outcome.returned.push(record);
                }
            }
            settled.insert(photo.id);
        }
    }
    gone.retain(|photo| !settled.contains(&photo.id));
    Ok(())
}

/// Pairs of gone photo and found file that can only belong together. Size,
/// modified time and file type must be equal; the path, then the name, choose
/// between several. What is still unclear is left alone: a wrong pair would
/// put one photo's edits on another.
pub(super) fn certain_moves(
    gone: &[Gone],
    found: &[Found],
    allowed: impl Fn(&Gone, &Found) -> bool,
) -> Vec<(usize, usize)> {
    type Key = (i64, i64, String);
    fn key(path: &str, mtime: Option<i64>, size: Option<i64>) -> Option<Key> {
        let extension = Path::new(path).extension()?.to_str()?.to_ascii_lowercase();
        Some((mtime?, size.filter(|size| *size > 0)?, extension))
    }
    let mut groups = HashMap::<Key, (Vec<usize>, Vec<usize>)>::new();
    for (index, photo) in gone.iter().enumerate() {
        if let Some(key) = key(&photo.path, photo.mtime, photo.size) {
            groups.entry(key).or_default().0.push(index);
        }
    }
    for (index, file) in found.iter().enumerate() {
        if let Some(group) =
            key(&file.path, file.mtime, file.size).and_then(|key| groups.get_mut(&key))
        {
            group.1.push(index);
        }
    }

    let same_path = |gone: &Gone, found: &Found| gone.path == found.path;
    let same_name = |gone: &Gone, found: &Found| {
        Path::new(&gone.path).file_name() == Path::new(&found.path).file_name()
    };
    let any = |_: &Gone, _: &Found| true;
    let rules: [&dyn Fn(&Gone, &Found) -> bool; 3] = [&same_path, &same_name, &any];
    let mut pairs = Vec::new();
    for (mut from, mut to) in groups.into_values() {
        for rule in rules {
            let fits =
                |f: usize, t: usize| allowed(&gone[f], &found[t]) && rule(&gone[f], &found[t]);
            let only = |mut fitting: Box<dyn Iterator<Item = usize> + '_>| {
                fitting.next().filter(|_| fitting.next().is_none())
            };
            let agreed = from
                .iter()
                .filter_map(|&f| {
                    let t = only(Box::new(to.iter().copied().filter(|&t| fits(f, t))))?;
                    only(Box::new(from.iter().copied().filter(|&f| fits(f, t))))?;
                    Some((f, t))
                })
                .collect::<Vec<_>>();
            from.retain(|f| !agreed.iter().any(|(done, _)| done == f));
            to.retain(|t| !agreed.iter().any(|(_, done)| done == t));
            pairs.extend(agreed);
        }
    }
    pairs
}

fn remove_or_hide(
    connection: &Connection,
    gone: &[Gone],
    control: &ScanControl,
    outcome: &mut Outcome,
) -> Result<()> {
    let mut hidden = 0;
    for chunk in gone.chunks(BATCH) {
        if control.is_cancelled() {
            break;
        }
        let transaction = db::write(connection)?;
        for photo in chunk {
            hidden += usize::from(give_up_path(&transaction, photo.id, &photo.path)?);
        }
        transaction.commit()?;
        outcome.removed.extend(chunk.iter().map(|photo| photo.id));
    }
    if hidden > 0 {
        eprintln!("SCAN: {hidden} photo(s) are gone from disk; their edits and marks are kept");
    }
    Ok(())
}

/// Free the path of a photo that is not there any more: its row goes, or is
/// hidden when it carries work (then true).
fn give_up_path(connection: &Connection, id: i64, path: &str) -> Result<bool> {
    let removed = connection.execute(
        &format!("DELETE FROM photos AS p WHERE p.id = ?1 AND NOT {HAS_WORK}"),
        [id],
    )?;
    if removed > 0 {
        return Ok(false);
    }
    // Its folder's row may go, and the id be used again.
    connection.execute(
        "UPDATE photos SET path = ?2, folder_id = NULL, trashed = 1, hidden_by = 'gone'
         WHERE id = ?1",
        params![id, hidden_path(id, path)],
    )?;
    db::forget_network_work(connection, id)?;
    Ok(true)
}

/// A scan that began at `started` (ms) found a file at `path`. If the photo
/// catalogued there is hidden, decide whose file it is: the photo's own comes
/// back from the Trash (then its id), and another file takes the path over. A
/// photo hidden since the scan began may have been listed before that, so it
/// stays hidden.
pub(super) fn file_found(
    connection: &Connection,
    path: &str,
    mtime: Option<i64>,
    size: Option<i64>,
    started: i64,
) -> Result<Option<i64>> {
    let hidden: Option<(i64, bool, bool)> = connection
        .prepare_cached(
            "SELECT id, hidden_by = 'trash', mtime IS ?2 AND size_bytes IS ?3 FROM photos
             WHERE path = ?1 AND trashed = 1 AND hidden_by IN ('trash', 'removed')
             AND hidden_at <= ?4",
        )?
        .query_row(params![path, mtime, size, started], |row| {
            Ok((row.get(0)?, row.get(1)?, row.get(2)?))
        })
        .optional()?;
    match hidden {
        Some((id, true, true)) => {
            db::unhide_photo(connection, id)?;
            Ok(Some(id))
        }
        Some((id, _, false)) => {
            give_up_path(connection, id, path)?;
            Ok(None)
        }
        _ => Ok(None),
    }
}

/// [`file_found`] for a whole local listing.
pub(super) fn files_found(
    connection: &Connection,
    listed: &HashMap<String, (Option<i64>, Option<i64>)>,
    started: i64,
) -> Result<Vec<i64>> {
    let paths = connection
        .prepare("SELECT path FROM photos WHERE trashed = 1 AND hidden_by IN ('trash', 'removed')")?
        .query_map([], |row| row.get::<_, String>(0))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let mut returned = Vec::new();
    for path in paths {
        if let Some((mtime, size)) = listed.get(&path) {
            let transaction = db::write(connection)?;
            returned.extend(file_found(&transaction, &path, *mtime, *size, started)?);
            transaction.commit()?;
        }
    }
    Ok(returned)
}

/// Remove the rows of folders the scan proved absent. Existing empty folders
/// and the root itself stay.
fn remove_folders(
    connection: &Connection,
    listing: &Listing,
    control: &ScanControl,
) -> Result<bool> {
    let folders = connection
        .prepare(
            "WITH RECURSIVE inside(id, path, depth) AS (
               SELECT id, path, 0 FROM folders WHERE id = ?1 UNION ALL
               SELECT f.id, f.path, inside.depth + 1
               FROM folders f JOIN inside ON f.parent_id = inside.id)
             SELECT id, path FROM inside WHERE depth > 0 ORDER BY depth DESC",
        )?
        .query_map([listing.root_id], |row| Ok((row.get(0)?, row.get(1)?)))?
        .collect::<rusqlite::Result<Vec<(i64, String)>>>()?;
    let mut absent = Vec::new();
    for (id, path) in folders {
        if !(listing.folder_listed)(&path)? && !db::path_is_excluded(&path, listing.unread) {
            absent.push(id);
        }
    }
    // Children come before parents, so the links stay valid between batches.
    for chunk in absent.chunks(BATCH) {
        if control.is_cancelled() {
            break;
        }
        let transaction = db::write(connection)?;
        for id in chunk {
            db::forget_folder(&transaction, *id)?;
        }
        transaction.commit()?;
    }
    Ok(!absent.is_empty())
}

#[cfg(test)]
mod tests {
    use super::super::*;
    use super::{certain_moves, Found, Gone};
    use std::time::{SystemTime, UNIX_EPOCH};

    /// A temporary library next to the folders it imports.
    struct Library {
        workspace: PathBuf,
        database: PathBuf,
        connection: Connection,
    }

    impl Library {
        fn new(name: &str) -> Self {
            let unique = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos();
            let workspace = std::env::temp_dir().join(format!(
                "pic-missing-{name}-{}-{unique}",
                std::process::id()
            ));
            fs::create_dir_all(&workspace).unwrap();
            let database = workspace.join("catalog.db");
            Connection::open(&database)
                .unwrap()
                .execute_batch(db::SCHEMA)
                .unwrap();
            let connection = db::open_existing(&database).unwrap();
            Self {
                workspace,
                database,
                connection,
            }
        }

        fn path(&self, name: &str) -> PathBuf {
            self.workspace.join(name)
        }

        /// A real JPEG; `width` makes one picture differ from another.
        fn photo(&self, name: &str, width: u32) -> PathBuf {
            let path = self.path(name);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            image::RgbImage::new(width, 8)
                .save_with_format(&path, image::ImageFormat::Jpeg)
                .unwrap();
            path
        }

        fn refresh(&self, root: &str) -> Result<usize> {
            scan_with_control(
                self.path(root).to_str().unwrap(),
                &self.database,
                None,
                &ScanControl::default(),
            )
            .map(|scanned| scanned.imported)
        }

        fn shown(&self, name: &str) -> Option<db::Photo> {
            let path = self.path(name);
            db::photos(&self.connection, None, false, None)
                .unwrap()
                .into_iter()
                .find(|photo| Path::new(&photo.path) == path)
        }

        fn shown_count(&self) -> usize {
            db::photos(&self.connection, None, false, None)
                .unwrap()
                .len()
        }

        fn edit(&self, name: &str) -> i64 {
            let id = self.shown(name).expect("photo to edit").id;
            db::set_edit_recipe(&self.connection, id, r#"{"exposure":0.5}"#).unwrap();
            self.connection
                .execute("UPDATE photos SET rating = 5 WHERE id = ?1", [id])
                .unwrap();
            id
        }

        #[track_caller]
        fn assert_edited(&self, name: &str) {
            let photo = self.shown(name).expect("the photo is not shown");
            assert_eq!(photo.edit_recipe, r#"{"exposure":0.5}"#, "{name}");
            assert_eq!(photo.rating, 5, "{name}");
        }
    }

    impl Drop for Library {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.workspace);
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_subfolder_that_cannot_be_read_keeps_its_photos_and_edits() {
        use std::os::unix::fs::PermissionsExt;
        // Not listable, and listable but closed (names without file facts).
        for mode in [0o311, 0o444] {
            let library = Library::new("unreadable");
            library.photo("photos/trip/day/a.jpg", 8);
            library.refresh("photos").unwrap();
            library.edit("photos/trip/day/a.jpg");

            let closed = library.path("photos/trip");
            fs::set_permissions(&closed, fs::Permissions::from_mode(mode)).unwrap();
            let refreshed = library.refresh("photos");
            fs::set_permissions(&closed, fs::Permissions::from_mode(0o755)).unwrap();

            refreshed.unwrap();
            library.assert_edited("photos/trip/day/a.jpg");
            library.refresh("photos").unwrap();
            library.assert_edited("photos/trip/day/a.jpg");
        }
    }

    /// The files macOS leaves beside photos are not photos: not taken, and an
    /// entry from before that rule goes at the next refresh, its file untouched.
    #[test]
    fn files_macos_leaves_beside_photos_are_not_taken() {
        let library = Library::new("macos");
        library.photo("a.jpg", 40);
        library.refresh("").unwrap();
        let companion = library.photo("._a.jpg", 41);
        library
            .connection
            .execute(
                "INSERT INTO photos(path, folder_id)
                 SELECT ?1, folder_id FROM photos LIMIT 1",
                [companion.to_string_lossy()],
            )
            .unwrap();
        assert_eq!(library.shown_count(), 2);
        library.refresh("").unwrap();
        assert_eq!(library.shown_count(), 1);
        assert!(library.shown("a.jpg").is_some());
        assert!(companion.is_file());
    }

    #[test]
    fn photos_in_a_folder_renamed_outside_pic_keep_their_edits() {
        let library = Library::new("renamed");
        library.photo("photos/trip/a.jpg", 8);
        library.photo("photos/trip/b.jpg", 16);
        library.refresh("photos").unwrap();
        let id = library.edit("photos/trip/a.jpg");

        fs::rename(library.path("photos/trip"), library.path("photos/holiday")).unwrap();
        library.refresh("photos").unwrap();

        library.assert_edited("photos/holiday/a.jpg");
        assert_eq!(library.shown("photos/holiday/a.jpg").unwrap().id, id);
        assert_eq!(library.shown_count(), 2);
    }
    #[test]
    fn a_deleted_photo_leaves_no_edits_to_a_new_one_of_its_name() {
        let library = Library::new("deleted");
        library.photo("photos/a.jpg", 8);
        library.photo("photos/plain.jpg", 16);
        library.refresh("photos").unwrap();
        library.edit("photos/a.jpg");

        fs::remove_file(library.path("photos/a.jpg")).unwrap();
        fs::remove_file(library.path("photos/plain.jpg")).unwrap();
        library.refresh("photos").unwrap();
        assert_eq!(library.shown_count(), 0);
        let rows: i64 = library
            .connection
            .query_row("SELECT COUNT(*) FROM photos", [], |row| row.get(0))
            .unwrap();
        assert_eq!(rows, 1, "only the photo with work is kept");

        library.photo("photos/a.jpg", 400);
        library.refresh("photos").unwrap();
        assert_eq!(library.shown("photos/a.jpg").unwrap().edit_recipe, "");
    }

    #[test]
    fn a_photo_back_in_its_place_is_shown_again_with_its_edits() {
        let library = Library::new("back");
        library.photo("photos/trip/a.jpg", 8);
        library.refresh("photos").unwrap();
        let id = library.edit("photos/trip/a.jpg");
        let away = library.path("away");
        fs::rename(library.path("photos/trip"), &away).unwrap();
        library.refresh("photos").unwrap();
        assert_eq!(library.shown_count(), 0);

        fs::rename(&away, library.path("photos/trip")).unwrap();
        library.refresh("photos").unwrap();

        library.assert_edited("photos/trip/a.jpg");
        assert_eq!(library.shown("photos/trip/a.jpg").unwrap().id, id);
    }

    #[test]
    fn edits_follow_a_move_between_imported_folders_in_either_order() {
        for order in [["one", "two"], ["two", "one"]] {
            let library = Library::new("between");
            library.photo("one/a.jpg", 8);
            library.photo("two/other.jpg", 16);
            library.refresh("one").unwrap();
            library.refresh("two").unwrap();
            library.edit("one/a.jpg");

            fs::rename(library.path("one/a.jpg"), library.path("two/a.jpg")).unwrap();
            for root in order {
                library.refresh(root).unwrap();
            }

            library.assert_edited("two/a.jpg");
            assert_eq!(library.shown_count(), 2, "{order:?}");
        }
    }

    #[test]
    fn a_copy_the_library_already_had_never_takes_over_the_edits() {
        let library = Library::new("copy");
        let original = library.photo("one/a.jpg", 8);
        fs::create_dir_all(library.path("two")).unwrap();
        let copy = library.path("two/a.jpg");
        fs::copy(&original, &copy).unwrap();
        let modified = fs::metadata(&original).unwrap().modified().unwrap();
        fs::File::options()
            .write(true)
            .open(&copy)
            .unwrap()
            .set_modified(modified)
            .unwrap();
        library.refresh("two").unwrap();
        library.refresh("one").unwrap();
        library.edit("one/a.jpg");

        fs::remove_file(&original).unwrap();
        library.refresh("one").unwrap();
        library.refresh("two").unwrap();

        assert_eq!(library.shown("two/a.jpg").unwrap().edit_recipe, "");
        assert_eq!(library.shown_count(), 1);
    }

    #[test]
    fn an_imported_folder_that_was_renamed_keeps_its_photos_until_added_again() {
        let library = Library::new("root");
        let import = |name: &str| {
            db::mark_import_root(&library.connection, library.path(name).to_str().unwrap())
                .unwrap();
            library.refresh(name)
        };
        library.photo("trip/a.jpg", 8);
        import("trip").unwrap();
        library.edit("trip/a.jpg");

        fs::rename(library.path("trip"), library.path("holiday")).unwrap();
        assert!(library.refresh("trip").is_err());
        library.assert_edited("trip/a.jpg");

        import("holiday").unwrap();
        library.assert_edited("holiday/a.jpg");
        assert_eq!(library.shown_count(), 1);
    }

    #[test]
    fn a_photo_restored_from_the_trash_returns_with_its_edits() {
        // Restored before the next refresh, and after one saw it gone.
        for refreshed_meanwhile in [false, true] {
            let library = Library::new("trash");
            library.photo("photos/a.jpg", 8);
            library.refresh("photos").unwrap();
            let id = library.edit("photos/a.jpg");
            db::hide_photo(&library.connection, id, db::Hidden::Trash).unwrap();
            fs::rename(library.path("photos/a.jpg"), library.path("trash.jpg")).unwrap();
            if refreshed_meanwhile {
                library.refresh("photos").unwrap();
            }
            assert_eq!(library.shown_count(), 0);

            fs::rename(library.path("trash.jpg"), library.path("photos/a.jpg")).unwrap();
            library.refresh("photos").unwrap();

            library.assert_edited("photos/a.jpg");
        }
    }

    #[test]
    fn another_file_in_place_of_a_trashed_photo_is_a_photo_of_its_own() {
        let library = Library::new("replaced");
        library.photo("photos/a.jpg", 8);
        library.refresh("photos").unwrap();
        let id = library.edit("photos/a.jpg");
        db::hide_photo(&library.connection, id, db::Hidden::Trash).unwrap();
        library.photo("photos/a.jpg", 400);

        library.refresh("photos").unwrap();

        let photo = library.shown("photos/a.jpg").unwrap();
        assert_ne!(photo.id, id);
        assert_eq!(photo.edit_recipe, "");
    }

    #[test]
    fn the_counts_of_a_refresh_leave_out_the_photos_it_removed() {
        let library = Library::new("counts");
        library.photo("photos/a.jpg", 8);
        library.photo("photos/b.jpg", 16);
        library.refresh("photos").unwrap();
        fs::remove_file(library.path("photos/a.jpg")).unwrap();
        library.photo("photos/c.jpg", 24);
        library.photo("photos/d.jpg", 32);

        let (sender, receiver) = std::sync::mpsc::channel();
        scan_with_control(
            library.path("photos").to_str().unwrap(),
            &library.database,
            Some(&sender),
            &ScanControl::default(),
        )
        .unwrap();
        drop(sender);

        let counted = receiver.iter().find_map(|event| match event {
            ScanEvent::PhotosIndexed { counts, .. } => Some(counts.photos),
            _ => None,
        });
        assert_eq!(counted, Some(3));
    }

    #[test]
    fn a_photo_removed_from_the_library_stays_hidden() {
        let library = Library::new("removed");
        library.photo("photos/trip/a.jpg", 8);
        library.refresh("photos").unwrap();
        let id = library.edit("photos/trip/a.jpg");
        let away = library.path("away");
        fs::rename(library.path("photos/trip"), &away).unwrap();
        db::hide_photo(&library.connection, id, db::Hidden::Removed).unwrap();
        library.refresh("photos").unwrap();

        fs::rename(&away, library.path("photos/trip")).unwrap();
        library.refresh("photos").unwrap();
        library.refresh("photos").unwrap();

        assert_eq!(library.shown_count(), 0);
    }

    #[test]
    fn a_photo_trashed_while_a_scan_runs_does_not_come_straight_back() {
        let library = Library::new("race");
        let path = library.photo("photos/a.jpg", 8);
        library.refresh("photos").unwrap();
        let photo = library.shown("photos/a.jpg").unwrap();
        let started = chrono::Utc::now().timestamp_millis() - 1000;
        db::hide_photo(&library.connection, photo.id, db::Hidden::Trash).unwrap();

        let returned = super::file_found(
            &library.connection,
            path.to_str().unwrap(),
            photo.mtime,
            photo.size_bytes,
            started,
        )
        .unwrap();

        assert_eq!(returned, None);
        assert_eq!(library.shown_count(), 0);
    }

    #[test]
    fn only_a_move_that_can_be_nothing_else_is_followed() {
        let gone = |id, path: &str| Gone {
            id,
            path: path.into(),
            mtime: Some(10),
            size: Some(100),
            shown: true,
            removed: false,
            in_root: true,
        };
        let found = |path: &str, mtime| Found {
            path: path.into(),
            folder_id: None,
            mtime: Some(mtime),
            size: Some(100),
            row: None,
        };
        let moves = |gone: &[Gone], found: &[Found]| {
            let mut pairs = certain_moves(gone, found, |_, _| true);
            pairs.sort();
            pairs
        };
        // A burst: one second, one file size. Names tell them apart.
        let burst = [gone(1, "/a/1.nef"), gone(2, "/a/2.nef")];
        assert_eq!(
            moves(&burst, &[found("/b/2.nef", 10), found("/b/1.nef", 10)]),
            [(0, 1), (1, 0)]
        );
        // Renamed as well, or one of them deleted: nothing is certain.
        assert!(moves(&burst, &[found("/a/x.nef", 10), found("/a/y.nef", 10)]).is_empty());
        assert!(moves(&burst, &[found("/a/x.nef", 10)]).is_empty());
        // One photo, one file: a new name is fine, another time or type not.
        assert_eq!(moves(&burst[..1], &[found("/a/x.nef", 10)]), [(0, 0)]);
        assert!(moves(&burst[..1], &[found("/a/x.nef", 11)]).is_empty());
        assert!(moves(&burst[..1], &[found("/a/1.jpg", 10)]).is_empty());
        // Two copies of one name in two folders.
        assert!(moves(&burst[..1], &[found("/b/1.nef", 10), found("/c/1.nef", 10)]).is_empty());
    }
}
