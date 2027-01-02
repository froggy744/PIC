pub fn database_path() -> Result<PathBuf> {
    let data_dir = dirs_path().context("could not determine the user's data directory")?;
    Ok(data_dir.join(crate::app_paths::APP_DIRECTORY).join("library.db"))
}

fn dirs_path() -> Option<PathBuf> {
    dirs::data_dir()
}

pub fn open(path: &Path) -> Result<Connection> {
    crate::app_paths::migration_status()?;
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .with_context(|| format!("could not create database directory {}", parent.display()))?;
    }
    let connection = Connection::open(path)
        .with_context(|| format!("could not open database {}", path.display()))?;
    configure_connection(&connection)?;
    connection.pragma_update(None, "journal_mode", "WAL")?;
    connection.execute_batch(SCHEMA)?;
    migrate_photo_schema(&connection)?;
    migrate_edit_preset_schema(&connection)?;
    migrate_activity_failure_schema(&connection)?;
    metadata::seed_existing(&connection)?;
    migrate_folder_schema(&connection)?;
    scan_memory::migrate(&connection)?;
    migrate_album_schema(&connection)?;
    collages::migrate(&connection)?;
    migrate_stored_paths(&connection)?;
    Ok(connection)
}

fn migrate_activity_failure_schema(connection: &Connection) -> Result<()> {
    let columns = connection.prepare("PRAGMA table_info(activity_failures)")?
        .query_map([], |row| row.get::<_, String>(1))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    if !columns.iter().any(|column| column == "dismissed") {
        connection.execute("ALTER TABLE activity_failures ADD COLUMN dismissed INTEGER NOT NULL DEFAULT 0", [])?;
    }
    Ok(())
}

/// Open a catalog that was already initialized by `open`. Background query
/// workers use this path so merely navigating never runs schema DDL or tries
/// to change journal mode while the scanner is committing.
pub fn open_existing(path: &Path) -> Result<Connection> {
    let connection = Connection::open_with_flags(path, rusqlite::OpenFlags::SQLITE_OPEN_READ_WRITE)
        .with_context(|| format!("could not open database {}", path.display()))?;
    configure_connection(&connection)?;
    Ok(connection)
}

/// **Catalogue write**: begin a save of several steps. It takes the write lock
/// before anything is read and waits its turn for it, as long as the
/// connection's busy timeout: a save that reads first and writes second is
/// refused at once when a scan saved something in between.
pub fn write(connection: &Connection) -> Result<rusqlite::Transaction<'_>> {
    Ok(rusqlite::Transaction::new_unchecked(
        connection,
        rusqlite::TransactionBehavior::Immediate,
    )?)
}

fn configure_connection(connection: &Connection) -> Result<()> {
    // Every application connection participates in the same WAL database.
    // A bounded busy handler absorbs the tiny overlap between short writers;
    // expensive filesystem/image work is kept outside write transactions.
    connection.busy_timeout(std::time::Duration::from_millis(750))?;
    connection.pragma_update(None, "foreign_keys", "ON")?;
    connection.pragma_update(None, "synchronous", "NORMAL")?;
    Ok(())
}

pub fn connection_path(connection: &Connection) -> Result<PathBuf> {
    let path: String = connection.query_row(
        "SELECT file FROM pragma_database_list WHERE name = 'main'",
        [],
        |row| row.get(0),
    )?;
    if path.is_empty() {
        anyhow::bail!("connection does not have a file-backed main database");
    }
    Ok(PathBuf::from(path))
}

fn migrate_edit_preset_schema(connection: &Connection) -> Result<()> {
    let imported_presets: bool = connection.query_row(
        "SELECT EXISTS(SELECT 1 FROM pragma_table_info('edit_presets') WHERE name = 'imported')",
        [],
        |row| row.get(0),
    )?;
    if !imported_presets {
        connection.execute(
            "ALTER TABLE edit_presets ADD COLUMN imported INTEGER NOT NULL DEFAULT 0",
            [],
        )?;
    }
    Ok(())
}

fn migrate_photo_schema(connection: &Connection) -> Result<()> {
    let columns = connection
        .prepare("PRAGMA table_info(photos)")?
        .query_map([], |row| row.get::<_, String>(1))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    if !columns.iter().any(|column| column == "added_at") {
        connection.execute(
            "ALTER TABLE photos ADD COLUMN added_at INTEGER NOT NULL DEFAULT 0",
            [],
        )?;
    }
    if !columns.iter().any(|column| column == "edit_recipe") {
        connection.execute(
            "ALTER TABLE photos ADD COLUMN edit_recipe TEXT NOT NULL DEFAULT ''",
            [],
        )?;
    }
    if !columns.iter().any(|column| column == "aperture") {
        connection.execute("ALTER TABLE photos ADD COLUMN aperture REAL", [])?;
    }
    for (name, kind) in [
        ("lens", "TEXT"),
        ("shutter_speed", "REAL"),
        ("iso", "INTEGER"),
        ("focal_length", "REAL"),
        ("exposure_bias", "REAL"),
    ] {
        if !columns.iter().any(|column| column == name) {
            connection.execute(&format!("ALTER TABLE photos ADD COLUMN {name} {kind}"), [])?;
        }
    }
    if !columns.iter().any(|column| column == "rating") {
        connection.execute(
            "ALTER TABLE photos ADD COLUMN rating INTEGER NOT NULL DEFAULT 0",
            [],
        )?;
    }
    for (name, kind) in [("hidden_by", "TEXT"), ("hidden_at", "INTEGER"), ("clip_ms", "INTEGER")] {
        if !columns.iter().any(|column| column == name) {
            connection.execute(&format!("ALTER TABLE photos ADD COLUMN {name} {kind}"), [])?;
        }
    }
    // Videos are few among many photos: counting them reads only these.
    connection.execute_batch(
        "CREATE INDEX IF NOT EXISTS photos_clips ON photos(clip_ms, trashed) WHERE clip_ms IS NOT NULL",
    )?;
    // Older direct SMB/NFS rows have ISO=0 because their scan read only stat
    // data. Clear that examined marker once so refresh indexes a bounded EXIF
    // header, then keep zero for sources with no readable EXIF.
    let remote_exif_backfilled: Option<i64> = connection
        .query_row(
            "SELECT 1 FROM settings WHERE key = 'remote-exif-header-v1'",
            [],
            |row| row.get(0),
        )
        .optional()?;
    if remote_exif_backfilled.is_none() {
        let transaction = write(connection)?;
        transaction.execute(
            "UPDATE photos SET iso = NULL WHERE iso = 0
             AND (path LIKE 'smb://%' OR path LIKE 'nfs://%')",
            [],
        )?;
        transaction.execute(
            "INSERT INTO settings(key, value) VALUES ('remote-exif-header-v1', 'complete')",
            [],
        )?;
        transaction.commit()?;
    }
    // The scanner used to drop EXIF it could only partly parse (Lightroom
    // exports with a stray next-IFD pointer) and date those photos by file
    // time, stored as RFC 3339 with a 'T'. Re-read such rows once.
    let partial_exif_backfilled: Option<i64> = connection
        .query_row(
            "SELECT 1 FROM settings WHERE key = 'partial-exif-v1'",
            [],
            |row| row.get(0),
        )
        .optional()?;
    if partial_exif_backfilled.is_none() {
        let transaction = write(connection)?;
        transaction.execute(
            "UPDATE photos SET iso = NULL WHERE iso = 0 AND camera IS NULL
             AND taken_at LIKE '____-__-__T%'",
            [],
        )?;
        transaction.execute(
            "INSERT INTO settings(key, value) VALUES ('partial-exif-v1', 'complete')",
            [],
        )?;
        transaction.commit()?;
    }
    // Existing records have no import timestamp. Their stable row IDs retain
    // the database's historical insertion order until they are refreshed.
    connection.execute("UPDATE photos SET added_at = id WHERE added_at = 0", [])?;
    connection.execute_batch(
        "CREATE INDEX IF NOT EXISTS idx_photos_added_at ON photos(added_at DESC);
         CREATE INDEX IF NOT EXISTS idx_photos_iso ON photos(iso);
         CREATE INDEX IF NOT EXISTS idx_photos_aperture ON photos(aperture);
         CREATE INDEX IF NOT EXISTS idx_photos_focal ON photos(focal_length);
         CREATE INDEX IF NOT EXISTS idx_photos_rating ON photos(rating);",
    )?;
    Ok(())
}

fn migrate_folder_schema(connection: &Connection) -> Result<()> {
    let columns = connection
        .prepare("PRAGMA table_info(folders)")?
        .query_map([], |row| row.get::<_, String>(1))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let had_parent_id = columns.iter().any(|column| column == "parent_id");
    let had_imported_root = columns.iter().any(|column| column == "imported_root");
    let needs_inference = !had_parent_id || !had_imported_root;
    if !had_parent_id {
        connection.execute("ALTER TABLE folders ADD COLUMN parent_id INTEGER REFERENCES folders(id)", [])?;
    }
    if !had_imported_root {
        connection.execute("ALTER TABLE folders ADD COLUMN imported_root BOOLEAN NOT NULL DEFAULT 0", [])?;
    }
    // Keep the per-root watch preference when upgrading older libraries.
    if !columns.iter().any(|column| column == "watched") {
        connection.execute("ALTER TABLE folders ADD COLUMN watched BOOLEAN NOT NULL DEFAULT 0", [])?;
    }
    if !columns
        .iter()
        .any(|column| column == "raw_jpeg_pair_count")
    {
        connection.execute(
            "ALTER TABLE folders ADD COLUMN raw_jpeg_pair_count INTEGER NOT NULL DEFAULT 0",
            [],
        )?;
    }
    if !needs_inference {
        repair_folder_parent_links(connection)?;
        repair_legacy_root_state(connection)?;
        connection.execute_batch("CREATE INDEX IF NOT EXISTS idx_folders_parent ON folders(parent_id);")?;
        return Ok(());
    }
    let rows = connection
        .prepare("SELECT id, path FROM folders ORDER BY length(path) ASC")?
        .query_map([], |row| Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?)))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    for (id, path) in &rows {
        let parent = rows
            .iter()
            .filter(|(candidate_id, candidate_path)| candidate_id != id && path_is_inside(path, candidate_path))
            .min_by_key(|(_, candidate_path)| candidate_path.len())
            .map(|(candidate_id, _)| *candidate_id);
        connection.execute(
            "UPDATE folders SET parent_id = ?1, imported_root = ?2 WHERE id = ?3",
            rusqlite::params![parent, parent.is_none(), id],
        )?;
    }
    repair_folder_parent_links(connection)?;
    connection.execute(
        "INSERT OR REPLACE INTO settings(key, value) VALUES ('folder-root-legacy-migration-v1', 'complete')",
        [],
    )?;
    connection.execute_batch("CREATE INDEX IF NOT EXISTS idx_folders_parent ON folders(parent_id);")?;
    Ok(())
}

/// Recover the one legacy shape that can be identified after the root flag was
/// introduced: a parent grouping row was created after a nested root and was
/// therefore left unmarked. This runs once, before new explicit imports can
/// establish a different intentional nested-root scope.
fn repair_legacy_root_state(connection: &Connection) -> Result<()> {
    let already_repaired: Option<String> = connection
        .query_row(
            "SELECT value FROM settings WHERE key = 'folder-root-legacy-migration-v1'",
            [],
            |row| row.get(0),
        )
        .optional()?;
    if already_repaired.is_some() {
        return Ok(());
    }

    let candidates = connection
        .prepare(&format!(
            "SELECT parent.id, parent.path
             FROM folders parent
             WHERE parent.parent_id IS NULL
               AND parent.imported_root = 0
               AND EXISTS (
                 SELECT 1 FROM folders child
                 WHERE child.imported_root = 1
                   AND {inside}
                   AND child.id < parent.id
               )
               AND (
                 SELECT COUNT(*) FROM folders child
                 WHERE child.imported_root = 1
                   AND {inside}
               ) = 1
             ORDER BY length(parent.path), parent.path",
            inside = inside_sql("child.path", "parent.path"),
        ))?
        .query_map([], |row| Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?)))?
        .collect::<rusqlite::Result<Vec<_>>>()?;

    for (id, path) in candidates {
        connection.execute(
            &format!(
                "UPDATE folders SET imported_root = 0 WHERE imported_root = 1 AND {}",
                inside_sql("path", "?1")
            ),
            [&path],
        )?;
        connection.execute(
            "UPDATE folders SET imported_root = 1 WHERE id = ?1",
            [id],
        )?;
    }

    connection.execute(
        "INSERT OR REPLACE INTO settings(key, value) VALUES ('folder-root-legacy-migration-v1', 'complete')",
        [],
    )?;
    Ok(())
}

/// Keep persisted folder links consistent when a parent folder is registered
/// after one of its descendants. This also repairs databases created before
/// the hierarchy fields were introduced.
fn repair_folder_parent_links(connection: &Connection) -> Result<()> {
    let rows = connection
        .prepare("SELECT id, path, parent_id FROM folders")?
        .query_map([], |row| {
            Ok((
                row.get::<_, i64>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, Option<i64>>(2)?,
            ))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;

    for (id, path, current_parent_id) in rows {
        let direct_parent_id = Path::new(&path)
            .parent()
            .and_then(|parent| parent.to_str())
            .and_then(|parent_path| {
                connection
                    .query_row(
                        "SELECT id FROM folders WHERE path = ?1 AND id != ?2",
                        rusqlite::params![parent_path, id],
                        |row| row.get::<_, i64>(0),
                    )
                    .optional()
                    .ok()
                    .flatten()
            });

        if direct_parent_id.is_some() && direct_parent_id != current_parent_id {
            connection.execute(
                "UPDATE folders SET parent_id = ?1 WHERE id = ?2",
                rusqlite::params![direct_parent_id, id],
            )?;
        }
    }
    Ok(())
}

fn migrate_album_schema(connection: &Connection) -> Result<()> {
    let columns = {
        let mut statement = connection.prepare("PRAGMA table_info(albums)")?;
        let columns = statement
            .query_map([], |row| row.get::<_, String>(1))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        columns
    };
    if !columns.iter().any(|column| column == "created_at") {
        connection.execute_batch(
            "ALTER TABLE albums ADD COLUMN created_at INTEGER NOT NULL DEFAULT 0;
             UPDATE albums SET created_at = CAST(strftime('%s', 'now') AS INTEGER)
             WHERE created_at = 0;",
        )?;
    }
    if !columns.iter().any(|column| column == "cover_frame") {
        connection.execute("ALTER TABLE albums ADD COLUMN cover_frame TEXT", [])?;
    }
    if !columns.iter().any(|column| column == "cover_photo_id") {
        connection.execute(
            "ALTER TABLE albums ADD COLUMN cover_photo_id INTEGER
             REFERENCES photos(id) ON DELETE SET NULL",
            [],
        )?;
    }
    // Smart Albums: NULL keeps every existing album manual.
    if !columns.iter().any(|column| column == "rules") {
        connection.execute("ALTER TABLE albums ADD COLUMN rules TEXT", [])?;
    }
    // System albums (Library Hero): NULL keeps every existing album the user's.
    if !columns.iter().any(|column| column == "system") {
        connection.execute("ALTER TABLE albums ADD COLUMN system TEXT", [])?;
    }
    // Which rule made the album (`album_sets`): NULL for one made on its own.
    if !columns.iter().any(|column| column == "set_id") {
        connection.execute("ALTER TABLE albums ADD COLUMN set_id INTEGER", [])?;
    }
    // Which of a rule's albums were deleted, so editing it leaves them away.
    let sets_without_deleted: bool = connection.query_row(
        "SELECT COUNT(*) > 0 AND SUM(name = 'deleted') = 0 FROM pragma_table_info('album_sets')",
        [],
        |row| Ok(row.get::<_, Option<bool>>(0)?.unwrap_or(false)),
    )?;
    if sets_without_deleted {
        connection.execute(
            "ALTER TABLE album_sets ADD COLUMN deleted TEXT NOT NULL DEFAULT '[]'",
            [],
        )?;
    }

    let foreign_key_count: i64 = connection.query_row(
        "SELECT COUNT(*) FROM pragma_foreign_key_list('album_photos')",
        [],
        |row| row.get(0),
    )?;
    if foreign_key_count == 0 {
        connection.execute_batch(
            "PRAGMA foreign_keys = OFF;
             ALTER TABLE album_photos RENAME TO album_photos_legacy;
             CREATE TABLE album_photos (
               album_id INTEGER NOT NULL REFERENCES albums(id) ON DELETE CASCADE,
               photo_id INTEGER NOT NULL REFERENCES photos(id) ON DELETE CASCADE,
               PRIMARY KEY(album_id, photo_id)
             );
             INSERT OR IGNORE INTO album_photos(album_id, photo_id)
               SELECT old.album_id, old.photo_id FROM album_photos_legacy old
               JOIN albums a ON a.id = old.album_id
               JOIN photos p ON p.id = old.photo_id;
             DROP TABLE album_photos_legacy;
             CREATE INDEX IF NOT EXISTS idx_album_photos_photo ON album_photos(photo_id);
             PRAGMA foreign_keys = ON;",
        )?;
    }
    Ok(())
}

#[cfg(test)]
mod catalogue_write_tests {
    use super::*;

    /// A scan saves a batch while the user saves something that reads before
    /// it writes: the save waits for the batch and is not refused.
    #[test]
    fn a_save_during_a_scan_waits_its_turn() {
        let directory =
            std::env::temp_dir().join(format!("pic-catalogue-write-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&directory);
        let path = directory.join("library.db");
        let window = open(&path).unwrap();
        window
            .execute_batch("INSERT INTO photos(id, path) VALUES (1, '/1.jpg'), (2, '/2.jpg')")
            .unwrap();
        let first = create_album(&window, "First").unwrap().id;
        let second = create_album(&window, "Second").unwrap().id;
        let draft = |spacing: i32| format!("{{\"spacing\":{spacing}}}");
        let details = PhotoMetadata::default();
        let collage =
            save_collage_project(&window, None, Path::new("/collage.jpg"), &details, &draft(1))
                .unwrap();
        let block = |name: &str| PlannedAlbum {
            name: name.into(),
            rules: filters::AlbumRules {
                rating: "5".into(),
                ..Default::default()
            },
            photos: 0,
            exists: false,
        };
        let saves: Vec<(&str, Box<dyn Fn() -> Result<()> + '_>)> = vec![
            ("collage", Box::new(|| {
                save_collage_project(
                    &window, Some(collage), Path::new("/collage.jpg"), &details, &draft(2),
                ).map(drop)
            })),
            ("one tag", Box::new(|| scrapbook_add_tag(&window, 1, "Beach"))),
            ("tag on several", Box::new(|| scrapbook_add_tag_to_photos(&window, &[1, 2], "Sea"))),
            ("tag removed", Box::new(|| scrapbook_remove_tag(&window, 1, "Sea"))),
            ("albums deleted", Box::new(|| delete_albums(&window, &[first, second]).map(drop))),
            ("time blocks", Box::new(|| {
                create_planned_albums(
                    &window,
                    &AlbumSet {
                        name: String::new(),
                        rules: block("").rules,
                        names: TimeBlockNames::Time,
                    },
                    &[block("Morning")],
                )
                .map(drop)
            })),
        ];
        let mut refused = Vec::new();
        for (name, save) in &saves {
            let (started, scanning) = std::sync::mpsc::channel();
            let scan_path = path.clone();
            let scan = std::thread::spawn(move || {
                let scan = open_existing(&scan_path).unwrap();
                scan.execute_batch("BEGIN IMMEDIATE; UPDATE photos SET camera = 'scan'").unwrap();
                started.send(()).unwrap();
                std::thread::sleep(std::time::Duration::from_millis(100));
                scan.execute_batch("COMMIT").unwrap();
            });
            scanning.recv().unwrap();
            if let Err(error) = save() {
                refused.push(format!("{name}: {error:#}"));
            }
            scan.join().unwrap();
        }
        assert!(refused.is_empty(), "{refused:?}");
        assert_eq!(scrapbook_details(&window, 1).unwrap().0, ["Beach"]);
        drop(saves);
        drop(window);
        std::fs::remove_dir_all(directory).unwrap();
    }
}
