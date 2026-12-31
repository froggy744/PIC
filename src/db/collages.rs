//! Every collage, exported or not. An exported collage lives beside its
//! picture (`collage_projects`, keyed by the photo); one that was never
//! exported has only its project (`collage_drafts`). Neither depends on
//! History, so clearing that loses nothing.
use super::*;

/// Where a collage is stored.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum CollageKey {
    /// Never exported: a row of `collage_drafts`.
    Draft(i64),
    /// Exported as this library photo.
    Exported(i64),
}

#[derive(Clone, Debug)]
pub struct SavedCollage {
    pub key: CollageKey,
    pub draft: String,
    /// Milliseconds since 1970.
    pub updated_at: i64,
    /// The exported picture.
    pub picture: Option<PathBuf>,
}

/// History lists a collage that was never exported among its photos. It has no
/// `photos` row, so it goes by an id no other photo has: catalogued ones are
/// positive, files opened from outside the library count down from -1.
const DRAFT_PHOTOS: i64 = -(1 << 40);

pub fn draft_photo_id(draft: i64) -> i64 {
    DRAFT_PHOTOS - draft
}

/// The `collage_drafts` row behind a photo of History, if it is one.
pub fn draft_of_photo(photo_id: i64) -> Option<i64> {
    (photo_id < DRAFT_PHOTOS).then(|| DRAFT_PHOTOS - photo_id)
}

/// What a photo is called: its file's name, or a collage's date while it has
/// no file.
pub fn photo_name(id: i64, path: &str, edited_at: i64) -> String {
    match draft_of_photo(id) {
        Some(_) => draft_name(edited_at),
        None => crate::source::filename(path),
    }
}

/// A collage that was never exported goes by the day it last changed.
pub fn draft_name(updated_at: i64) -> String {
    let date = chrono::DateTime::from_timestamp_millis(updated_at)
        .map(|date| date.with_timezone(&chrono::Local).format("%-d %b %Y"))
        .map(|date| date.to_string())
        .unwrap_or_default();
    format!("Collage of {date}")
}

/// Add what an older library lacks. PIC used to remember only the last
/// collage, without saying where it is stored: it becomes a draft.
pub(super) fn migrate(connection: &Connection) -> Result<()> {
    if !has_column(connection, "collage_projects", "updated_at")? {
        connection.execute(
            "ALTER TABLE collage_projects ADD COLUMN updated_at INTEGER NOT NULL DEFAULT 0",
            [],
        )?;
    }
    if !has_column(connection, "collage_drafts", "history_at")? {
        connection.execute_batch(
            "ALTER TABLE collage_drafts ADD COLUMN history_at INTEGER;
             UPDATE collage_drafts SET history_at=updated_at;",
        )?;
    }
    let Some(mut draft) =
        last_collage(connection)?.filter(|draft| draft.key().is_none() && !draft.items.is_empty())
    else {
        return Ok(());
    };
    let transaction = write(connection)?;
    draft.set_key(save_collage(&transaction, None, &draft.to_json())?);
    set_setting(
        &transaction,
        crate::collage::DRAFT_SETTING_KEY,
        &draft.to_json(),
    )?;
    transaction.commit()?;
    Ok(())
}

/// The collage "Resume Collage?" offers.
fn last_collage(connection: &Connection) -> Result<Option<crate::collage::CollageDraft>> {
    Ok(setting(connection, crate::collage::DRAFT_SETTING_KEY)?
        .and_then(|json| crate::collage::draft_from_json(&json)))
}

fn has_column(connection: &Connection, table: &str, column: &str) -> Result<bool> {
    Ok(connection.query_row(
        "SELECT EXISTS(SELECT 1 FROM pragma_table_info(?1) WHERE name=?2)",
        [table, column],
        |row| row.get(0),
    )?)
}

/// Every collage, the last changed first.
pub fn collages(connection: &Connection) -> Result<Vec<SavedCollage>> {
    let mut statement = connection.prepare(
        "SELECT NULL, id, draft, updated_at FROM collage_drafts
         UNION ALL
         SELECT p.path, c.photo_id, c.draft,
                MAX(c.updated_at, COALESCE(h.edited_at, 0), p.added_at * 1000 * (c.updated_at = 0 AND h.edited_at IS NULL))
         FROM collage_projects c JOIN photos p ON p.id=c.photo_id
         LEFT JOIN recently_edited h ON h.photo_id=c.photo_id
         WHERE p.trashed=0
         ORDER BY 4 DESC, 2 DESC",
    )?;
    let rows = statement.query_map([], |row| {
        let picture: Option<String> = row.get(0)?;
        let id = row.get(1)?;
        Ok(SavedCollage {
            key: match picture {
                Some(_) => CollageKey::Exported(id),
                None => CollageKey::Draft(id),
            },
            draft: row.get(2)?,
            updated_at: row.get(3)?,
            picture: picture.map(PathBuf::from),
        })
    })?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

pub fn collage_count(connection: &Connection) -> Result<i64> {
    Ok(connection.query_row(
        "SELECT (SELECT COUNT(*) FROM collage_drafts)
              + (SELECT COUNT(*) FROM collage_projects c JOIN photos p ON p.id=c.photo_id WHERE p.trashed=0)",
        [],
        |row| row.get(0),
    )?)
}

/// The collages without a picture that History shows among its photos, the
/// last changed first: the ones that were never exported.
pub fn history_drafts(connection: &Connection) -> Result<Vec<SavedCollage>> {
    let mut statement = connection.prepare(
        "SELECT id, draft, updated_at FROM collage_drafts
         WHERE history_at IS NOT NULL ORDER BY history_at DESC, id DESC",
    )?;
    let rows = statement.query_map([], |row| {
        Ok(SavedCollage {
            key: CollageKey::Draft(row.get(0)?),
            draft: row.get(1)?,
            updated_at: row.get(2)?,
            picture: None,
        })
    })?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

pub fn history_draft_count(connection: &Connection) -> Result<i64> {
    Ok(connection.query_row(
        "SELECT COUNT(*) FROM collage_drafts WHERE history_at IS NOT NULL",
        [],
        |row| row.get(0),
    )?)
}

pub fn collage(connection: &Connection, key: CollageKey) -> Result<Option<String>> {
    match key {
        CollageKey::Exported(photo_id) => collage_project(connection, photo_id),
        CollageKey::Draft(id) => Ok(connection
            .query_row(
                "SELECT draft FROM collage_drafts WHERE id=?1",
                [id],
                |row| row.get(0),
            )
            .optional()?),
    }
}

/// Save a collage where it already lives, or as a new draft. A collage that
/// did not change keeps its date; one that is gone becomes a draft again.
/// Every change shows in History.
pub fn save_collage(
    connection: &Connection,
    key: Option<CollageKey>,
    draft: &str,
) -> Result<CollageKey> {
    let now = chrono::Utc::now().timestamp_millis();
    if let Some(key) = key {
        let stored = collage(connection, key)?;
        if stored.as_deref() == Some(draft) {
            return Ok(key);
        }
        if stored.is_some() {
            let (query, id) = match key {
                CollageKey::Draft(id) => (
                    "UPDATE collage_drafts SET draft=?1, updated_at=?2, history_at=?2 WHERE id=?3",
                    id,
                ),
                CollageKey::Exported(id) => (
                    "UPDATE collage_projects SET draft=?1, updated_at=?2 WHERE photo_id=?3",
                    id,
                ),
            };
            connection.execute(query, params![draft, now, id])?;
            if let CollageKey::Exported(photo_id) = key {
                record_edit(connection, photo_id, "collage_saved", None)?;
            }
            return Ok(key);
        }
    }
    connection.execute(
        "INSERT INTO collage_drafts(draft, updated_at, history_at) VALUES (?1, ?2, ?2)",
        params![draft, now],
    )?;
    Ok(CollageKey::Draft(connection.last_insert_rowid()))
}

/// Forget a collage. Its photos stay, and so does an exported picture, which
/// becomes an ordinary photo.
pub fn delete_collage(connection: &Connection, key: CollageKey) -> Result<()> {
    let (query, id) = match key {
        CollageKey::Draft(id) => ("DELETE FROM collage_drafts WHERE id=?1", id),
        CollageKey::Exported(id) => ("DELETE FROM collage_projects WHERE photo_id=?1", id),
    };
    let transaction = write(connection)?;
    transaction.execute(query, [id])?;
    if last_collage(&transaction)?.is_some_and(|draft| draft.key() == Some(key)) {
        transaction.execute(
            "DELETE FROM settings WHERE key=?1",
            [crate::collage::DRAFT_SETTING_KEY],
        )?;
    }
    transaction.commit()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn library() -> Connection {
        let connection = Connection::open_in_memory().unwrap();
        connection.execute_batch(SCHEMA).unwrap();
        connection
            .execute_batch("INSERT INTO photos(id,path) VALUES (1,'/a.jpg'),(2,'/collage.jpg');")
            .unwrap();
        connection
    }

    fn keys(connection: &Connection) -> Vec<CollageKey> {
        let keys: Vec<_> = (collages(connection).unwrap().iter())
            .map(|collage| collage.key)
            .collect();
        assert_eq!(collage_count(connection).unwrap(), keys.len() as i64);
        keys
    }

    #[test]
    fn a_draft_in_history_is_told_apart_from_every_photo() {
        assert_eq!(draft_of_photo(draft_photo_id(1)), Some(1));
        assert_eq!(draft_of_photo(draft_photo_id(90)), Some(90));
        // In the library, and opened from outside it.
        assert_eq!(draft_of_photo(1), None);
        assert_eq!(draft_of_photo(-1), None);
        assert_eq!(photo_name(1, "/a/b.jpg", 0), "b.jpg");
        assert!(photo_name(draft_photo_id(1), "/cache/x.jpg", 0).starts_with("Collage of "));
    }

    #[test]
    fn clearing_history_keeps_every_collage() {
        let c = library();
        save_collage_project(
            &c,
            None,
            Path::new("/exported.jpg"),
            &PhotoMetadata::default(),
            "{}",
        )
        .unwrap();
        let draft = save_collage(&c, None, "{\"a\":1}").unwrap();
        clear_edit_history(&c).unwrap();
        assert_eq!(keys(&c).len(), 2);
        assert!(keys(&c).contains(&draft));
    }

    #[test]
    fn history_lists_a_collage_from_its_last_change_until_it_is_cleared() {
        let c = library();
        c.execute_batch("INSERT INTO collage_projects(photo_id,draft) VALUES (2,'{}')")
            .unwrap();
        let shown = |c: &Connection| {
            let drafts: Vec<_> = (history_drafts(c).unwrap().iter())
                .map(|collage| collage.key)
                .collect();
            assert_eq!(history_draft_count(c).unwrap(), drafts.len() as i64);
            let exported = history_photos(c).unwrap().len();
            assert_eq!(
                sidebar_counts(c).unwrap().history,
                (drafts.len() + exported) as i64
            );
            (drafts, exported)
        };
        let draft = save_collage(&c, None, "{}").unwrap();
        assert_eq!(shown(&c), (vec![draft], 0));
        clear_edit_history(&c).unwrap();
        assert_eq!(shown(&c), (vec![], 0));
        save_collage(&c, Some(draft), "{}").unwrap();
        assert_eq!(shown(&c), (vec![], 0), "only looked at");
        save_collage(&c, Some(draft), "{\"a\":1}").unwrap();
        save_collage(&c, Some(CollageKey::Exported(2)), "{\"a\":1}").unwrap();
        assert_eq!(shown(&c), (vec![draft], 1));

        // The first version with this table had no History column.
        c.execute_batch("ALTER TABLE collage_drafts DROP COLUMN history_at")
            .unwrap();
        migrate(&c).unwrap();
        assert_eq!(shown(&c), (vec![draft], 1));
    }

    #[test]
    fn a_collage_is_saved_where_it_lives_and_only_when_it_changed() {
        let c = library();
        c.execute_batch("INSERT INTO collage_projects(photo_id,draft) VALUES (2,'{}')")
            .unwrap();
        let exported = CollageKey::Exported(2);
        let updated = |c: &Connection| -> i64 {
            c.query_row("SELECT updated_at FROM collage_projects", [], |row| {
                row.get(0)
            })
            .unwrap()
        };
        assert_eq!(save_collage(&c, Some(exported), "{}").unwrap(), exported);
        assert_eq!(updated(&c), 0, "nothing changed");
        assert_eq!(
            save_collage(&c, Some(exported), "{\"a\":1}").unwrap(),
            exported
        );
        assert!(updated(&c) > 0);
        assert_eq!(collage(&c, exported).unwrap().unwrap(), "{\"a\":1}");

        // Deleting it keeps the picture; saving it once more makes a draft.
        delete_collage(&c, exported).unwrap();
        assert!(photo(&c, 2).unwrap().is_some());
        let again = save_collage(&c, Some(exported), "{}").unwrap();
        assert!(matches!(again, CollageKey::Draft(_)));
        assert_eq!(keys(&c), [again]);
    }

    #[test]
    fn an_older_library_keeps_the_one_collage_it_remembered() {
        let c = library();
        let project = r#"{"version":VERSION,"layout":"Grid","orientation":"Landscape","aspect":"Square","custom_aspect":1.0,"background":"White","round_corners":false,"corner_radius":0.0,"spacing":0.0,"keep_photo_aspect":false,"seed":1,"items":[{"id":1,"x":0.0,"y":0.0,"width":1.0,"height":1.0,"rotation":0.0,"z":0}]}"#
            .replace("VERSION", &crate::collage::DRAFT_VERSION.to_string());
        let last_key = crate::collage::DRAFT_SETTING_KEY;
        set_setting(&c, last_key, &project).unwrap();
        migrate(&c).unwrap();
        migrate(&c).unwrap();
        let [CollageKey::Draft(id)] = keys(&c)[..] else {
            panic!("one draft expected");
        };
        let last = setting(&c, crate::collage::DRAFT_SETTING_KEY).unwrap();
        let last = crate::collage::draft_from_json(&last.unwrap()).unwrap();
        assert_eq!(
            last.saved_draft_id,
            Some(id),
            "Resume opens the same collage"
        );

        delete_collage(&c, CollageKey::Draft(id)).unwrap();
        migrate(&c).unwrap();
        assert!(keys(&c).is_empty(), "a deleted collage does not come back");
    }
}
