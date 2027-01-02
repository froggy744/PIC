fn photo_from_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<Photo> {
    Ok(Photo {
        id: row.get(0)?,
        path: row.get(1)?,
        folder_id: row.get(2)?,
        taken_at: row.get(3)?,
        camera: row.get(4)?,
        aperture: row.get(5)?,
        lens: row.get(17)?,
        shutter_speed: row.get(18)?,
        iso: row.get(19)?,
        focal_length: row.get(20)?,
        exposure_bias: row.get(21)?,
        width: row.get(6)?,
        height: row.get(7)?,
        size_bytes: row.get(8)?,
        mtime: row.get(9)?,
        added_at: row.get(10)?,
        rotation: row.get(11)?,
        edit_recipe: row.get(12)?,
        favorite: row.get(13)?,
        rating: row.get(14)?,
        trashed: row.get(15)?,
        folder_path: row.get(16)?,
        history_caption: None,
        section: None,
        edited_at: 0,
        clip_ms: row.get(22)?,
    })
}

#[cfg(test)]
mod tests {
    use std::time::{SystemTime, UNIX_EPOCH};

    use super::*;

    #[test]
    fn expanded_exif_columns_migrate_and_round_trip() {
        let c = Connection::open_in_memory().unwrap();
        c.execute_batch("CREATE TABLE photos (
            id INTEGER PRIMARY KEY, path TEXT UNIQUE NOT NULL, folder_id INTEGER,
            taken_at TEXT, camera TEXT, aperture REAL, width INTEGER, height INTEGER,
            size_bytes INTEGER, mtime INTEGER, rotation INTEGER DEFAULT 0,
            favorite BOOLEAN DEFAULT 0, trashed BOOLEAN DEFAULT 0
        );
        CREATE TABLE settings (key TEXT PRIMARY KEY, value TEXT NOT NULL);").unwrap();
        c.execute("INSERT INTO photos(path, aperture) VALUES ('/old.jpg', 4.0)", []).unwrap();
        migrate_photo_schema(&c).unwrap();
        migrate_photo_schema(&c).unwrap();
        let marker: Option<i64> = c.query_row("SELECT iso FROM photos WHERE path='/old.jpg'", [], |row| row.get(0)).unwrap();
        assert_eq!(marker, None);

        let metadata = PhotoMetadata {
            lens: Some("85mm prime".into()),
            shutter_speed: Some(0.001),
            iso: Some(3200),
            focal_length: Some(85.0),
            exposure_bias: Some(0.7),
            ..Default::default()
        };
        // Create the other tables while preserving the migrated photos table.
        c.execute_batch(SCHEMA).unwrap();
        upsert_photo(&c, Path::new("/old.jpg"), None, &metadata).unwrap();
        let loaded = photo(&c, 1).unwrap().unwrap();
        assert_eq!(loaded.lens.as_deref(), Some("85mm prime"));
        assert_eq!(loaded.shutter_speed, Some(0.001));
        assert_eq!(loaded.iso, Some(3200));
        assert_eq!(loaded.focal_length, Some(85.0));
        assert_eq!(loaded.exposure_bias, Some(0.7));
    }

    #[test]
    fn direct_share_exif_backfill_runs_once() {
        let c = Connection::open_in_memory().unwrap();
        c.execute_batch(SCHEMA).unwrap();
        c.execute(
            "INSERT INTO photos(path, iso) VALUES ('smb://server/share/a.jpg', 0),
             ('nfs://server/photos/b.jpg', 0), ('/local/c.jpg', 0)",
            [],
        )
        .unwrap();
        migrate_photo_schema(&c).unwrap();
        let iso_for = |path: &str| -> Option<i64> {
            c.query_row("SELECT iso FROM photos WHERE path = ?1", [path], |row| row.get(0))
                .unwrap()
        };
        assert_eq!(iso_for("smb://server/share/a.jpg"), None);
        assert_eq!(iso_for("nfs://server/photos/b.jpg"), None);
        assert_eq!(iso_for("/local/c.jpg"), Some(0));
        c.execute(
            "UPDATE photos SET iso = 0 WHERE path = 'smb://server/share/a.jpg'",
            [],
        )
        .unwrap();
        migrate_photo_schema(&c).unwrap();
        assert_eq!(iso_for("smb://server/share/a.jpg"), Some(0));
    }

    #[test]
    fn file_time_dated_photos_are_reread_once() {
        let c = Connection::open_in_memory().unwrap();
        c.execute_batch(SCHEMA).unwrap();
        c.execute(
            "INSERT INTO photos(path, taken_at, camera, iso) VALUES
             ('/a.jpg', '2026-12-12T12:58:29+02:00', NULL, 0),
             ('/b.jpg', '2026-12-12 06-24-17', NULL, 0),
             ('/c.jpg', '2026-12-12T12:58:29+02:00', 'NIKON Z 5', 0)",
            [],
        )
        .unwrap();
        migrate_photo_schema(&c).unwrap();
        let iso_for = |path: &str| -> Option<i64> {
            c.query_row("SELECT iso FROM photos WHERE path = ?1", [path], |row| row.get(0))
                .unwrap()
        };
        assert_eq!(iso_for("/a.jpg"), None);
        assert_eq!(iso_for("/b.jpg"), Some(0));
        assert_eq!(iso_for("/c.jpg"), Some(0));
        c.execute("UPDATE photos SET iso = 0 WHERE path = '/a.jpg'", [])
            .unwrap();
        migrate_photo_schema(&c).unwrap();
        assert_eq!(iso_for("/a.jpg"), Some(0));
    }

    #[test]
    fn rating_round_trips_and_rejects_out_of_range_values() {
        let c = Connection::open_in_memory().unwrap();
        c.execute_batch(SCHEMA).unwrap();
        c.execute("INSERT INTO photos(id,path) VALUES (1,'/rated.jpg')", [])
            .unwrap();

        set_rating(&c, 1, 4).unwrap();
        assert_eq!(photo(&c, 1).unwrap().unwrap().rating, 4);

        set_rating(&c, 1, 0).unwrap();
        assert_eq!(photo(&c, 1).unwrap().unwrap().rating, 0);

        assert!(set_rating(&c, 1, -1).is_err());
        assert!(set_rating(&c, 1, 6).is_err());
    }

    #[test]
    fn favourites_for_photos_skip_trashed_and_write_all_or_nothing() {
        let c = Connection::open_in_memory().unwrap();
        c.execute_batch(SCHEMA).unwrap();
        c.execute(
            "INSERT INTO photos(id,path,trashed) VALUES (1,'/a.jpg',0),(2,'/b.jpg',1),(3,'/c.jpg',0)",
            [],
        )
        .unwrap();
        let favorite = |id| photo(&c, id).unwrap().unwrap().favorite;

        set_favorite_for_photos(&c, &[1, 2, 3], true).unwrap();
        assert!(favorite(1) && favorite(3));
        assert!(!favorite(2), "a trashed photo is not marked");

        // A failure on the last photo must leave the first one unchanged.
        c.execute_batch(
            "CREATE TRIGGER refuse_three BEFORE UPDATE ON photos WHEN NEW.id = 3
             BEGIN SELECT RAISE(ABORT, 'refused'); END;",
        )
        .unwrap();
        assert!(set_favorite_for_photos(&c, &[1, 3], false).is_err());
        assert!(favorite(1) && favorite(3));

        set_favorite_for_photos(&c, &[], false).unwrap();
    }

    #[test]
    fn raw_auto_resumes_after_history_clear_and_event_id_reuse() {
        let c = Connection::open_in_memory().unwrap();
        c.execute_batch(SCHEMA).unwrap();
        c.execute_batch("INSERT INTO photos(id,path) VALUES (1,'a.nef'),(2,'b.nef'),(3,'c.nef'),(4,'d.nef')").unwrap();
        let commit = |id, event| {
            let source = photo(&c, id).unwrap().unwrap();
            commit_raw_auto(&c, &source, "auto", event).unwrap().unwrap()
        };
        let first = commit(1, None);
        clear_edit_history(&c).unwrap();
        let second = commit(2, Some(first));
        assert!(!undo_raw_auto(&c, 1, "auto", second).unwrap());

        clear_edit_history(&c).unwrap();
        set_edit_recipe(&c, 4, "manual").unwrap();
        assert!(!undo_raw_auto(&c, 4, "manual", second).unwrap());
        let third = commit(3, Some(second));
        assert_ne!(third, second);
        assert!(undo_raw_auto(&c, 3, "auto", third).unwrap());
        assert_eq!(photo(&c, 2).unwrap().unwrap().edit_recipe, "auto");
        assert_eq!(photo(&c, 4).unwrap().unwrap().edit_recipe, "manual");
    }

    #[test]
    fn raw_auto_guarded_writes_and_undo_preserve_newer_edits() {
        let c = Connection::open_in_memory().unwrap();
        c.execute_batch(SCHEMA).unwrap();
        c.execute_batch("INSERT INTO photos(id,path) VALUES (1,'a.nef'),(2,'b.nef')")
            .unwrap();
        let a = photo(&c, 1).unwrap().unwrap();
        let b = photo(&c, 2).unwrap().unwrap();
        let event = commit_raw_auto(&c, &a, "auto1", None).unwrap().unwrap();
        assert_eq!(commit_raw_auto(&c, &a, "duplicate", None).unwrap(), None);
        assert_eq!(
            commit_raw_auto(&c, &b, "auto2", Some(event)).unwrap(),
            Some(event)
        );
        set_edit_recipe(&c, 1, "manual").unwrap();
        assert!(!undo_raw_auto(&c, 1, "auto1", event).unwrap());
        assert!(undo_raw_auto(&c, 2, "auto2", event).unwrap());
        assert_eq!(photo(&c, 1).unwrap().unwrap().edit_recipe, "manual");
        assert_eq!(photo(&c, 2).unwrap().unwrap().edit_recipe, "");
        assert!(commit_raw_auto(&c, &b, "fail", Some(-1)).is_err());
        assert_eq!(photo(&c, 2).unwrap().unwrap().edit_recipe, "");
        c.execute_batch("UPDATE photos SET mtime=42 WHERE id=2")
            .unwrap();
        assert_eq!(commit_raw_auto(&c, &b, "stale", None).unwrap(), None);
    }

    #[test]
    fn history_records_only_changed_commits_and_reorders_unique_items() {
        let c = Connection::open_in_memory().unwrap();
        c.execute_batch(SCHEMA).unwrap();
        c.execute(
            "INSERT INTO photos(id,path) VALUES (1,'/a.jpg'),(2,'/b.jpg')",
            [],
        )
        .unwrap();
        set_edit_recipe(&c, 1, "").unwrap();
        assert_eq!(
            c.query_row("SELECT count(*) FROM editing_events", [], |r| r
                .get::<_, i64>(0))
                .unwrap(),
            0
        );
        set_edit_recipe(&c, 1, "first").unwrap();
        set_edit_recipe(&c, 2, "second").unwrap();
        set_edit_recipe(&c, 1, "third").unwrap();
        set_edit_recipe(&c, 1, "third").unwrap();
        let ids = c
            .prepare("SELECT photo_id FROM recently_edited ORDER BY event_id DESC")
            .unwrap()
            .query_map([], |r| r.get::<_, i64>(0))
            .unwrap()
            .collect::<rusqlite::Result<Vec<_>>>()
            .unwrap();
        assert_eq!(ids, vec![1, 2]);
        assert_eq!(
            c.query_row("SELECT count(*) FROM editing_events", [], |r| r
                .get::<_, i64>(0))
                .unwrap(),
            3
        );
        // Reset Edits leaves nothing edited, so the photo leaves History and
        // its now-empty events go with it.
        set_edit_recipe(&c, 1, "").unwrap();
        let ids = c
            .prepare("SELECT photo_id FROM recently_edited")
            .unwrap()
            .query_map([], |r| r.get::<_, i64>(0))
            .unwrap()
            .collect::<rusqlite::Result<Vec<_>>>()
            .unwrap();
        assert_eq!(ids, vec![2]);
        assert_eq!(
            c.query_row("SELECT count(*) FROM editing_events", [], |r| r
                .get::<_, i64>(0))
                .unwrap(),
            1
        );
        // A collage stays in History: the collage itself is the edit.
        set_edit_recipe(&c, 2, "").unwrap();
        c.execute(
            "INSERT INTO collage_projects(photo_id,draft) VALUES (1,'{}')",
            [],
        )
        .unwrap();
        set_edit_recipe(&c, 1, "edited").unwrap();
        set_edit_recipe(&c, 1, "").unwrap();
        assert_eq!(
            c.query_row("SELECT photo_id FROM recently_edited", [], |r| r
                .get::<_, i64>(0))
                .unwrap(),
            1
        );
    }

    #[test]
    fn history_persists_across_reopen_and_imports_do_not_count() {
        let path = std::env::temp_dir().join(format!(
            "pic-history-{}-{}.db",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        {
            let c = open(&path).unwrap();
            let id =
                upsert_photo(&c, Path::new("/photo.jpg"), None, &PhotoMetadata::default()).unwrap();
            assert_eq!(
                c.query_row("SELECT count(*) FROM editing_events", [], |r| r
                    .get::<_, i64>(0))
                    .unwrap(),
                0
            );
            set_edit_recipe(&c, id, "edited").unwrap();
        }
        {
            let c = open(&path).unwrap();
            assert_eq!(
                c.query_row("SELECT count(*) FROM recently_edited", [], |r| r
                    .get::<_, i64>(0))
                    .unwrap(),
                1
            );
            assert_eq!(
                c.query_row("SELECT edit_recipe FROM photos", [], |r| r
                    .get::<_, String>(0))
                    .unwrap(),
                "edited"
            );
        }
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn history_failure_rolls_back_recipe_change() {
        let c = Connection::open_in_memory().unwrap();
        c.execute_batch(SCHEMA).unwrap();
        c.execute("INSERT INTO photos(id,path) VALUES (1,'/a.jpg')", [])
            .unwrap();
        c.execute_batch("CREATE TRIGGER reject_history BEFORE INSERT ON editing_events BEGIN SELECT RAISE(ABORT, 'test failure'); END;").unwrap();
        assert!(set_edit_recipe(&c, 1, "edited").is_err());
        assert_eq!(photo(&c, 1).unwrap().unwrap().edit_recipe, "");
    }

    #[test]
    fn history_batch_paste_has_one_event_for_one_hundred_photos() {
        let c = Connection::open_in_memory().unwrap();
        c.execute_batch(SCHEMA).unwrap();
        for id in 1..=100 {
            c.execute(
                "INSERT INTO photos(id,path) VALUES (?1,?2)",
                params![id, format!("/{id}.jpg")],
            )
            .unwrap();
        }
        let updates = (1..=100)
            .map(|id| (id, "edited".to_owned()))
            .collect::<Vec<_>>();
        commit_edit_recipes(&c, &updates, "batch_paste", None).unwrap();
        assert_eq!(
            c.query_row(
                "SELECT count(*) FROM editing_events WHERE action = 'batch_paste'",
                [],
                |r| r.get::<_, i64>(0)
            )
            .unwrap(),
            1
        );
        assert_eq!(
            c.query_row("SELECT count(*) FROM editing_event_items", [], |r| r
                .get::<_, i64>(0))
                .unwrap(),
            100
        );
        assert_eq!(
            c.query_row("SELECT count(*) FROM recently_edited", [], |r| r
                .get::<_, i64>(0))
                .unwrap(),
            100
        );
    }

    #[test]
    fn history_chunks_reuse_event_and_skip_missing_unchanged_or_trashed_photos() {
        let c = Connection::open_in_memory().unwrap();
        c.execute_batch(SCHEMA).unwrap();
        for id in 1..=100 {
            c.execute(
                "INSERT INTO photos(id,path) VALUES (?1,?2)",
                params![id, format!("/{id}.jpg")],
            )
            .unwrap();
        }
        let updates = (1..=100)
            .map(|id| (id, "edited".to_owned()))
            .collect::<Vec<_>>();
        let event = commit_edit_recipes(&c, &updates[..64], "batch_paste", None).unwrap();
        assert!(commit_edit_recipes(&c, &updates[64..], "reset", event).is_err());
        assert_eq!(photo(&c, 65).unwrap().unwrap().edit_recipe, "");
        assert_eq!(
            commit_edit_recipes(&c, &updates[64..], "batch_paste", event).unwrap(),
            event
        );
        c.execute("UPDATE photos SET trashed=1 WHERE id=100", [])
            .unwrap();
        commit_edit_recipes(
            &c,
            &[
                (1, "edited".into()),
                (100, "other".into()),
                (101, "other".into()),
            ],
            "paste",
            None,
        )
        .unwrap();
        assert_eq!(
            c.query_row("SELECT count(*) FROM editing_events", [], |r| r
                .get::<_, i64>(0))
                .unwrap(),
            1
        );
        assert_eq!(
            c.query_row("SELECT count(*) FROM editing_event_items", [], |r| r
                .get::<_, i64>(0))
                .unwrap(),
            100
        );
        assert_eq!(history_photos(&c).unwrap().len(), 99);
    }

    #[test]
    fn history_collage_save_keeps_identity_and_editable_project() {
        let c = Connection::open_in_memory().unwrap();
        c.execute_batch(SCHEMA).unwrap();
        let metadata = PhotoMetadata::default();
        let id = save_collage_project(
            &c,
            None,
            Path::new("/collage.jpg"),
            &metadata,
            r#"{"name":"project one"}"#,
        )
        .unwrap();
        let saved = save_collage_project(
            &c,
            Some(id),
            Path::new("/collage-new.jpg"),
            &metadata,
            r#"{"name":"project two"}"#,
        )
        .unwrap();
        assert_eq!(saved, id);
        save_collage_project(
            &c,
            Some(id),
            Path::new("/collage-new.jpg"),
            &metadata,
            r#"{"name":"project two"}"#,
        )
        .unwrap();
        assert_eq!(
            collage_project(&c, id).unwrap().as_deref(),
            Some(r#"{"name":"project two"}"#)
        );
        let resumed: serde_json::Value = serde_json::from_str(
            &setting(&c, crate::collage::DRAFT_SETTING_KEY)
                .unwrap()
                .expect("saved identity must survive restart"),
        )
        .unwrap();
        assert_eq!(resumed["saved_photo_id"], id);
        let recent = history_photos(&c).unwrap();
        assert_eq!(recent.len(), 1);
        assert!(recent[0]
            .history_caption
            .as_ref()
            .unwrap()
            .starts_with("Collage · "));
        assert_eq!(recent[0].path, "/collage-new.jpg");
        assert_eq!(
            c.query_row("SELECT count(*) FROM editing_events", [], |r| r
                .get::<_, i64>(0))
                .unwrap(),
            2
        );
    }


    #[test]
    fn folder_search_uses_registered_database_names_and_paths() {
        let connection = Connection::open_in_memory().unwrap();
        connection.execute_batch(SCHEMA).unwrap();
        connection.execute(
            "INSERT INTO folders(path, name) VALUES
             ('/photos/marianne portraits', 'Marianne Portraits'),
             ('/photos/rugga kids', 'Sports Archive'),
             ('/photos/camera', 'Camera')",
            [],
        ).unwrap();
        connection
            .execute(
                "INSERT INTO photos(path, folder_id, trashed) VALUES
                 ('/photos/marianne portraits/a.jpg', 1, 0),
                 ('/photos/rugga kids/a.jpg', 2, 0)",
                [],
            )
            .unwrap();

        let by_name = search_folders(&connection, "MARIANNE", 20).unwrap();
        assert_eq!(by_name.len(), 1);
        assert_eq!(by_name[0].name, "Marianne Portraits");

        let by_path = search_folders(&connection, "rugga kids", 20).unwrap();
        assert_eq!(by_path.len(), 1);
        assert_eq!(by_path[0].path, "/photos/rugga kids");

        assert!(search_folders(&connection, "m", 20).unwrap().is_empty());
    }

    #[test]
    fn folder_search_excludes_empty_folders_but_keeps_photo_bearing_ancestors() {
        let connection = Connection::open_in_memory().unwrap();
        connection.execute_batch(SCHEMA).unwrap();
        connection.execute(
            "INSERT INTO folders(path, name, parent_id) VALUES
             ('/photos/marianne', 'Marianne', NULL),
             ('/photos/marianne/empty', 'Empty Marianne', 1),
             ('/photos/marianne/with-photos', 'Photos Marianne', 1)",
            [],
        ).unwrap();
        connection
            .execute(
                "INSERT INTO photos(path, folder_id, trashed) VALUES (?1, ?2, 0)",
                rusqlite::params!["/photos/marianne/with-photos/a.jpg", 3],
            )
            .unwrap();

        let results = search_folders(&connection, "marianne", 20).unwrap();
        let ids = results.iter().map(|folder| folder.id).collect::<Vec<_>>();
        assert_eq!(ids, vec![1, 3]);
    }

    #[test]
    fn photo_search_matches_path_capture_date_and_album_name() {
        let connection = Connection::open_in_memory().unwrap();
        connection.execute_batch(SCHEMA).unwrap();
        connection
            .execute_batch(
                "INSERT INTO folders(id, path, name) VALUES (1, '/photos', 'photos');
                 INSERT INTO photos(id, path, folder_id, taken_at, trashed) VALUES
                   (1, '/photos/beach.jpg', 1, '2023-05-14 10-20-23', 0),
                   (2, '/photos/city.jpg', 1, '2021-08-01T09:15:00+02:00', 0),
                   (3, '/photos/forest.jpg', 1, NULL, 0),
                   (4, '/photos/trashed holiday.jpg', 1, '2023-05-20 08-00-00', 1);
                 INSERT INTO albums(id, name) VALUES (1, 'Summer Holiday');
                 INSERT INTO album_photos(album_id, photo_id) VALUES (1, 3), (1, 4);",
            )
            .unwrap();
        let ids = |query: &str| {
            let mut ids = photos(&connection, None, false, Some(query))
                .unwrap()
                .iter()
                .map(|photo| photo.id)
                .collect::<Vec<_>>();
            ids.sort();
            ids
        };

        assert_eq!(ids("beach"), vec![1]);
        assert_eq!(ids("2023-05"), vec![1]);
        assert_eq!(ids("2021"), vec![2]);
        assert_eq!(ids("holiday"), vec![3]);
        // Clock times are not part of the date match.
        assert!(ids("20-23").is_empty());
        // LIKE wildcards in the query are matched literally.
        assert!(ids("_").is_empty());

        let in_album = photos_in_album(&connection, 1, Some("forest"))
            .unwrap()
            .iter()
            .map(|photo| photo.id)
            .collect::<Vec<_>>();
        assert_eq!(in_album, vec![3]);
    }

    #[test]
    fn search_date_pattern_reads_written_dates() {
        let cases = [
            ("May 2023", Some("2023-05-%")),
            ("2023 may", Some("2023-05-%")),
            ("Sept 2021", Some("2021-09-%")),
            ("05/2023", Some("2023-05-%")),
            ("2023/05", Some("2023-05-%")),
            ("14 May 2023", Some("2023-05-14")),
            ("14th May, 2023", Some("2023-05-14")),
            ("May 14, 2023", Some("2023-05-14")),
            ("2023 May 14", Some("2023-05-14")),
            ("14/05/2023", Some("2023-05-14")),
            ("14.05.2023", Some("2023-05-14")),
            ("2023/05/14", Some("2023-05-14")),
            ("2023-05-14", Some("2023-05-14")),
            // Not dates: a lone month, words, impossible days, no year.
            ("may", None),
            ("mar", None),
            ("marianne 2023", None),
            ("31 Feb 2023", None),
            ("13/2023", None),
            ("14/05", None),
            ("2023", None),
            ("holiday", None),
        ];
        for (query, expected) in cases {
            assert_eq!(search_date_pattern(query).as_deref(), expected, "{query}");
        }
    }

    #[test]
    fn photo_search_finds_written_dates_in_both_stored_formats() {
        let connection = Connection::open_in_memory().unwrap();
        connection.execute_batch(SCHEMA).unwrap();
        connection
            .execute_batch(
                "INSERT INTO photos(id, path, taken_at, trashed) VALUES
                   (1, '/p/a.jpg', '2023-05-14 10-20-23', 0),
                   (2, '/p/b.jpg', '2023-05-02T09:15:00+02:00', 0),
                   (3, '/p/c.jpg', '2023-06-14 08-00-00', 0);
                 INSERT INTO albums(id, name) VALUES (1, 'All');
                 INSERT INTO album_photos(album_id, photo_id) VALUES (1, 1), (1, 2), (1, 3);",
            )
            .unwrap();
        let ids = |photos: Vec<Photo>| {
            let mut ids = photos.iter().map(|photo| photo.id).collect::<Vec<_>>();
            ids.sort();
            ids
        };

        assert_eq!(ids(photos(&connection, None, false, Some("May 2023")).unwrap()), vec![1, 2]);
        assert_eq!(ids(photos(&connection, None, false, Some("14 May 2023")).unwrap()), vec![1]);
        assert_eq!(ids(photos(&connection, None, false, Some("02/05/2023")).unwrap()), vec![2]);
        assert_eq!(ids(photos_in_album(&connection, 1, Some("June 2023")).unwrap()), vec![3]);
    }

    #[test]
    fn album_search_ranks_exact_then_prefix_and_counts_visible_photos() {
        let connection = Connection::open_in_memory().unwrap();
        connection.execute_batch(SCHEMA).unwrap();
        connection
            .execute_batch(
                "INSERT INTO photos(id, path, trashed) VALUES
                   (1, '/p/a.jpg', 0), (2, '/p/b.jpg', 0), (3, '/p/c.jpg', 1);
                 INSERT INTO albums(id, name) VALUES
                   (1, 'Best of Holiday'), (2, 'Holiday 2023'), (3, 'holiday'), (4, 'Work');
                 INSERT INTO album_photos(album_id, photo_id) VALUES
                   (2, 1), (2, 2), (2, 3), (3, 1);",
            )
            .unwrap();

        let all = BrowseScope::default();
        let results = search_albums(&connection, &all, "HOLIDAY", 10).unwrap();
        let ids = results.iter().map(|album| album.id).collect::<Vec<_>>();
        assert_eq!(ids, vec![3, 2, 1]);
        // Trashed photos are not counted.
        assert_eq!(results[1].photo_count, 2);

        assert_eq!(search_albums(&connection, &all, "holiday", 1).unwrap().len(), 1);
        assert!(search_albums(&connection, &all, "h", 10).unwrap().is_empty());
        assert!(search_albums(&connection, &all, "beach", 10).unwrap().is_empty());
    }

    #[test]
    fn folder_path_lookup_returns_exact_registered_folder() {
        let connection = Connection::open_in_memory().unwrap();
        connection.execute_batch(SCHEMA).unwrap();
        connection
            .execute("INSERT INTO folders(path, name) VALUES (?1, ?2)",
                ["/photos/exact-target", "Exact Target"])
            .unwrap();
        let id = connection.last_insert_rowid();

        assert_eq!(
            folder_path_by_id(&connection, id).unwrap().as_deref(),
            Some("/photos/exact-target")
        );
        assert_eq!(folder_path_by_id(&connection, id + 100).unwrap(), None);
    }
    #[test]
    fn rename_and_trash_updates_are_persisted() {
        let connection = Connection::open_in_memory().unwrap();
        connection.execute_batch(SCHEMA).unwrap();
        connection
            .execute("INSERT INTO photos(path) VALUES (?1)", ["/tmp/old.jpg"])
            .unwrap();
        let id = connection.last_insert_rowid();

        set_photo_path(&connection, id, "/tmp/new.jpg").unwrap();
        hide_photo(&connection, id, Hidden::Trash).unwrap();

        let photo = photo(&connection, id).unwrap().unwrap();
        assert_eq!(photo.path, "/tmp/new.jpg");
        assert!(photo.trashed);
    }

    #[test]
    fn appearance_setting_is_replaced_and_persisted() {
        let connection = Connection::open_in_memory().unwrap();
        connection.execute_batch(SCHEMA).unwrap();

        assert_eq!(setting(&connection, "appearance-theme").unwrap(), None);
        set_setting(&connection, "appearance-theme", "iphone").unwrap();
        assert_eq!(
            setting(&connection, "appearance-theme").unwrap().as_deref(),
            Some("iphone")
        );
        set_setting(&connection, "appearance-theme", "standard").unwrap();
        assert_eq!(
            setting(&connection, "appearance-theme").unwrap().as_deref(),
            Some("standard")
        );
    }

    #[test]
    fn albums_keep_unique_memberships_and_do_not_delete_photos() {
        let connection = Connection::open_in_memory().unwrap();
        connection
            .pragma_update(None, "foreign_keys", "ON")
            .unwrap();
        connection.execute_batch(SCHEMA).unwrap();
        connection
            .execute(
                "INSERT INTO photos(path) VALUES ('/tmp/a.jpg'), ('/tmp/b.jpg')",
                [],
            )
            .unwrap();
        let photo_ids = connection
            .prepare("SELECT id FROM photos ORDER BY id")
            .unwrap()
            .query_map([], |row| row.get::<_, i64>(0))
            .unwrap()
            .collect::<rusqlite::Result<Vec<_>>>()
            .unwrap();

        let album = create_album(&connection, "  Holiday  ").unwrap();
        assert_eq!(album.name, "Holiday");
        assert!(create_album(&connection, "holiday").is_err());
        assert_eq!(
            add_photos_to_album(&connection, album.id, &photo_ids).unwrap(),
            2
        );
        assert_eq!(
            add_photos_to_album(&connection, album.id, &photo_ids).unwrap(),
            0
        );
        assert_eq!(
            photos_in_album(&connection, album.id, None).unwrap().len(),
            2
        );

        assert_eq!(
            remove_photos_from_album(&connection, album.id, &[photo_ids[0]]).unwrap(),
            1
        );
        assert_eq!(
            photos_in_album(&connection, album.id, None).unwrap().len(),
            1
        );

        let second_album = create_album(&connection, "Portfolio").unwrap();
        assert_eq!(
            add_photos_to_album(&connection, second_album.id, &[photo_ids[1]]).unwrap(),
            1
        );
        assert_eq!(
            photos_in_album(&connection, second_album.id, None)
                .unwrap()
                .len(),
            1
        );

        delete_album(&connection, album.id).unwrap();
        assert_eq!(albums(&connection).unwrap().len(), 1);
        let photo_count: i64 = connection
            .query_row("SELECT COUNT(*) FROM photos", [], |row| row.get(0))
            .unwrap();
        assert_eq!(photo_count, 2);
    }

    #[test]
    fn renaming_an_album_trims_its_name_and_preserves_uniqueness() {
        let connection = Connection::open_in_memory().unwrap();
        connection.execute_batch(SCHEMA).unwrap();
        let holiday = create_album(&connection, "Holiday").unwrap();
        create_album(&connection, "Work").unwrap();

        rename_album(&connection, holiday.id, "  Summer  ").unwrap();
        assert_eq!(
            albums(&connection)
                .unwrap()
                .into_iter()
                .find(|album| album.id == holiday.id)
                .unwrap()
                .name,
            "Summer"
        );
        assert!(rename_album(&connection, holiday.id, "work").is_err());
        assert!(rename_album(&connection, holiday.id, " ").is_err());
    }

    #[test]
    fn album_membership_survives_reopening_database() {
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let path = std::env::temp_dir().join(format!(
            "pic-rs-album-test-{}-{unique}.db",
            std::process::id()
        ));

        {
            let connection = open(&path).unwrap();
            connection
                .execute(
                    "INSERT INTO photos(path) VALUES ('/tmp/persistent.jpg')",
                    [],
                )
                .unwrap();
            let photo_id = connection.last_insert_rowid();
            let album = create_album(&connection, "Persistent").unwrap();
            add_photos_to_album(&connection, album.id, &[photo_id]).unwrap();
        }

        {
            let connection = open(&path).unwrap();
            let album = albums(&connection).unwrap().remove(0);
            assert_eq!(album.name, "Persistent");
            assert_eq!(
                photos_in_album(&connection, album.id, None).unwrap().len(),
                1
            );
        }

        let _ = std::fs::remove_file(&path);
        let _ = std::fs::remove_file(path.with_extension("db-shm"));
        let _ = std::fs::remove_file(path.with_extension("db-wal"));
    }

    #[test]
    fn album_cover_frame_selection_is_persisted() {
        let connection = Connection::open_in_memory().unwrap();
        connection.execute_batch(SCHEMA).unwrap();
        let album = create_album(&connection, "Styled").unwrap();
        assert_eq!(album.cover_frame.as_deref(), None);

        set_album_cover_frame(&connection, album.id, "vintage/blue-frame.png").unwrap();

        let album = albums(&connection).unwrap().remove(0);
        assert_eq!(album.cover_frame.as_deref(), Some("vintage/blue-frame.png"));

        clear_album_cover_frame(&connection, album.id).unwrap();

        let album = albums(&connection).unwrap().remove(0);
        assert_eq!(album.cover_frame, None);
    }

    #[test]
    fn every_album_cover_frame_can_be_cleared_at_once() {
        let connection = Connection::open_in_memory().unwrap();
        connection.execute_batch(SCHEMA).unwrap();
        let first = create_album(&connection, "First").unwrap();
        let second = create_album(&connection, "Second").unwrap();
        let _ = create_album(&connection, "Untouched").unwrap();
        set_album_cover_frame(&connection, first.id, "vintage/blue-frame.png").unwrap();
        set_album_cover_frame(&connection, second.id, "vintage/green-frame.png").unwrap();

        assert_eq!(clear_all_album_cover_frames(&connection).unwrap(), 2);

        for album in albums(&connection).unwrap() {
            assert_eq!(
                album.cover_frame, None,
                "album {} kept its cover",
                album.name
            );
        }
        assert_eq!(clear_all_album_cover_frames(&connection).unwrap(), 0);
    }

    #[test]
    fn album_cover_photo_selection_is_persisted() {
        let connection = Connection::open_in_memory().unwrap();
        connection.execute_batch(SCHEMA).unwrap();
        let album = create_album(&connection, "Styled").unwrap();
        assert_eq!(album.cover_photo_id, None);
        connection
            .execute_batch(
                "INSERT INTO photos (id, path) VALUES (7, '/tmp/seven.jpg');
                 INSERT INTO photos (id, path) VALUES (8, '/tmp/eight.jpg');",
            )
            .unwrap();

        set_album_cover_photo(&connection, album.id, 7).unwrap();
        assert_eq!(
            albums(&connection).unwrap().remove(0).cover_photo_id,
            Some(7)
        );

        // Only albums that had a chosen photo are counted.
        set_album_cover_photo(&connection, album.id, 8).unwrap();
        assert_eq!(clear_all_album_cover_photos(&connection).unwrap(), 1);
        assert_eq!(albums(&connection).unwrap().remove(0).cover_photo_id, None);
        assert_eq!(clear_all_album_cover_photos(&connection).unwrap(), 0);

        set_album_cover_photo(&connection, album.id, 7).unwrap();
        clear_album_cover_photo(&connection, album.id).unwrap();
        assert_eq!(albums(&connection).unwrap().remove(0).cover_photo_id, None);
    }

    #[test]
    fn deleting_a_photo_clears_the_albums_that_used_it_as_cover() {
        let connection = Connection::open_in_memory().unwrap();
        connection.execute_batch(SCHEMA).unwrap();
        connection
            .pragma_update(None, "foreign_keys", "ON")
            .unwrap();
        let album = create_album(&connection, "Styled").unwrap();
        connection
            .execute_batch("INSERT INTO photos (id, path) VALUES (7, '/tmp/seven.jpg');")
            .unwrap();
        set_album_cover_photo(&connection, album.id, 7).unwrap();

        connection
            .execute("DELETE FROM photos WHERE id = 7", [])
            .unwrap();

        assert_eq!(albums(&connection).unwrap().remove(0).cover_photo_id, None);
    }

    #[test]
    fn existing_album_tables_gain_timestamps_and_cascades() {
        let connection = Connection::open_in_memory().unwrap();
        connection
            .execute_batch(
                "CREATE TABLE photos (id INTEGER PRIMARY KEY);
                 CREATE TABLE albums (id INTEGER PRIMARY KEY, name TEXT NOT NULL UNIQUE);
                 CREATE TABLE album_photos (
                   album_id INTEGER NOT NULL,
                   photo_id INTEGER NOT NULL,
                   UNIQUE(album_id, photo_id)
                 );
                 INSERT INTO photos(id) VALUES (1);
                 INSERT INTO albums(id, name) VALUES (1, 'Existing');
                 INSERT INTO album_photos(album_id, photo_id) VALUES (1, 1);",
            )
            .unwrap();

        migrate_album_schema(&connection).unwrap();
        connection
            .pragma_update(None, "foreign_keys", "ON")
            .unwrap();
        let created_at: i64 = connection
            .query_row("SELECT created_at FROM albums WHERE id = 1", [], |row| {
                row.get(0)
            })
            .unwrap();
        assert!(created_at > 0);
        let album_columns = connection
            .prepare("PRAGMA table_info(albums)")
            .unwrap()
            .query_map([], |row| row.get::<_, String>(1))
            .unwrap()
            .collect::<rusqlite::Result<Vec<_>>>()
            .unwrap();
        assert!(album_columns.iter().any(|column| column == "cover_frame"));
        assert!(album_columns
            .iter()
            .any(|column| column == "cover_photo_id"));
        connection
            .execute("DELETE FROM albums WHERE id = 1", [])
            .unwrap();
        let membership_count: i64 = connection
            .query_row("SELECT COUNT(*) FROM album_photos", [], |row| row.get(0))
            .unwrap();
        assert_eq!(membership_count, 0);
        let photo_count: i64 = connection
            .query_row("SELECT COUNT(*) FROM photos", [], |row| row.get(0))
            .unwrap();
        assert_eq!(photo_count, 1);
    }

    #[test]
    fn folder_relationships_and_duplicate_roots_are_persisted() {
        let connection = Connection::open_in_memory().unwrap();
        connection.execute_batch(SCHEMA).unwrap();

        let root = mark_import_root(&connection, "/mnt/steam/Wickus").unwrap();
        assert_eq!(
            mark_import_root(&connection, "/mnt/steam/Wickus").unwrap(),
            root
        );
        let dcim = insert_discovered_folder(&connection, "/mnt/steam/Wickus/DCIM", root).unwrap();
        let leaf =
            insert_discovered_folder(&connection, "/mnt/steam/Wickus/DCIM/104NCZ_5", dcim).unwrap();

        let folders_by_path = folders(&connection)
            .unwrap()
            .into_iter()
            .map(|folder| (folder.path.clone(), folder))
            .collect::<std::collections::HashMap<_, _>>();
        assert_eq!(folders_by_path.len(), 4);
        assert!(!folders_by_path["/mnt/steam"].imported_root);
        assert!(folders_by_path["/mnt/steam/Wickus"].imported_root);
        assert_eq!(
            folders_by_path["/mnt/steam/Wickus/DCIM"].parent_id,
            Some(root)
        );
        assert_eq!(
            folders_by_path["/mnt/steam/Wickus/DCIM/104NCZ_5"].parent_id,
            Some(dcim)
        );
        assert!(!folders_by_path["/mnt/steam/Wickus/DCIM/104NCZ_5"].imported_root);
        assert_eq!(leaf, folders_by_path["/mnt/steam/Wickus/DCIM/104NCZ_5"].id);
    }

    #[test]
    fn folders_with_similar_names_both_stay_imported_roots() {
        // `_` and `%` mean something in SQL LIKE, which also ignores capitals.
        for (one, two) in [
            ("/p/my_photos", "/p/my-photos/2020"),
            ("/p/50%", "/p/50 more/2020"),
            ("/p/Photos", "/p/photos/2020"),
        ] {
            for order in [[one, two], [two, one]] {
                let connection = Connection::open_in_memory().unwrap();
                connection.execute_batch(SCHEMA).unwrap();
                for path in order {
                    mark_import_root(&connection, path).unwrap();
                }
                let roots = imported_root_paths(&connection).unwrap();
                assert!(
                    roots.contains(&one.to_owned()) && roots.contains(&two.to_owned()),
                    "{order:?}: {roots:?}"
                );
            }
        }
    }

    #[test]
    fn imported_root_paths_include_empty_roots_and_exclude_discovered_descendants() {
        let connection = Connection::open_in_memory().unwrap();
        connection.execute_batch(SCHEMA).unwrap();

        let root = mark_import_root(&connection, "/photos/root").unwrap();
        insert_discovered_folder(&connection, "/photos/root/child", root).unwrap();

        assert_eq!(
            imported_root_paths(&connection).unwrap(),
            vec!["/photos/root".to_string()]
        );
    }

    #[test]
    fn old_folder_schema_migrates_top_level_imported_root_only() {
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let path = std::env::temp_dir().join(format!(
            "pic-rs-legacy-folder-migration-{}-{unique}.db",
            std::process::id()
        ));

        {
            let connection = Connection::open(&path).unwrap();
            connection
                .execute_batch(
                    "CREATE TABLE photos (
                         id INTEGER PRIMARY KEY,
                         path TEXT UNIQUE NOT NULL,
                         folder_id INTEGER,
                         taken_at TEXT,
                         camera TEXT,
                         width INTEGER,
                         height INTEGER,
                         size_bytes INTEGER,
                         mtime INTEGER,
                         rotation INTEGER DEFAULT 0,
                         favorite BOOLEAN DEFAULT 0,
                         trashed BOOLEAN DEFAULT 0
                     );
                     CREATE TABLE folders (
                         id INTEGER PRIMARY KEY,
                         path TEXT UNIQUE NOT NULL,
                         name TEXT
                     );
                     CREATE TABLE albums (
                         id INTEGER PRIMARY KEY,
                         name TEXT NOT NULL UNIQUE
                     );
                     CREATE TABLE album_photos (
                         album_id INTEGER NOT NULL,
                         photo_id INTEGER NOT NULL,
                         PRIMARY KEY(album_id, photo_id)
                     );
                     CREATE TABLE settings (
                         key TEXT PRIMARY KEY,
                         value TEXT NOT NULL
                     );
                     INSERT INTO folders(id, path, name) VALUES
                         (1, '/Pics', 'Pics'),
                         (2, '/Pics/Marianne Lotter', 'Marianne Lotter'),
                         (3, '/Pics/Marianne Lotter/FB-Marianne', 'FB-Marianne');
                     INSERT INTO photos(id, path, folder_id) VALUES
                         (1, '/Pics/Marianne Lotter/FB-Marianne/photo.jpg', 3);",
                )
                .unwrap();
        }

        let connection = open(&path).unwrap();
        let folders_by_path = folders(&connection)
            .unwrap()
            .into_iter()
            .map(|folder| (folder.path.clone(), folder))
            .collect::<std::collections::HashMap<_, _>>();
        assert!(folders_by_path["/Pics"].imported_root);
        assert!(!folders_by_path["/Pics/Marianne Lotter"].imported_root);
        assert!(!folders_by_path["/Pics/Marianne Lotter/FB-Marianne"].imported_root);
        assert_eq!(
            imported_root_paths(&connection).unwrap(),
            vec!["/Pics".to_string()]
        );

        let _ = std::fs::remove_file(&path);
        let _ = std::fs::remove_file(path.with_extension("db-shm"));
        let _ = std::fs::remove_file(path.with_extension("db-wal"));
    }

    #[test]
    fn legacy_root_repair_promotes_late_parent_and_demotes_nested_root() {
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let path = std::env::temp_dir().join(format!(
            "pic-rs-root-repair-{}-{unique}.db",
            std::process::id()
        ));
        {
            let connection = Connection::open(&path).unwrap();
            connection.execute_batch(SCHEMA).unwrap();
            connection
                .execute(
                    "INSERT INTO folders(id,path,name,parent_id,imported_root) VALUES
                     (62, '/Pics/Clive', 'Clive', 68, 1),
                     (68, '/Pics', 'Pics', NULL, 0)",
                    [],
                )
                .unwrap();
        }

        let connection = open(&path).unwrap();
        assert_eq!(
            imported_root_paths(&connection).unwrap(),
            vec!["/Pics".to_string()]
        );
        assert!(!folders(&connection)
            .unwrap()
            .into_iter()
            .find(|folder| folder.path == "/Pics/Clive")
            .unwrap()
            .imported_root);

        let _ = std::fs::remove_file(&path);
        let _ = std::fs::remove_file(path.with_extension("db-shm"));
        let _ = std::fs::remove_file(path.with_extension("db-wal"));
    }

    #[test]
    fn legacy_root_repair_keeps_multiple_nested_roots_independent() {
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let path = std::env::temp_dir().join(format!(
            "pic-rs-root-repair-multiple-{}-{unique}.db",
            std::process::id()
        ));
        {
            let connection = Connection::open(&path).unwrap();
            connection.execute_batch(SCHEMA).unwrap();
            connection
                .execute(
                    "INSERT INTO folders(id,path,name,parent_id,imported_root) VALUES
                     (136, '/4TBP/one', 'one', 155, 1),
                     (141, '/4TBP/two', 'two', 155, 1),
                     (155, '/4TBP', '4TBP', NULL, 0)",
                    [],
                )
                .unwrap();
        }

        let connection = open(&path).unwrap();
        assert_eq!(
            imported_root_paths(&connection).unwrap(),
            vec!["/4TBP/one".to_string(), "/4TBP/two".to_string()]
        );
        assert!(!folders(&connection)
            .unwrap()
            .into_iter()
            .find(|folder| folder.path == "/4TBP")
            .unwrap()
            .imported_root);

        let _ = std::fs::remove_file(&path);
        let _ = std::fs::remove_file(path.with_extension("db-shm"));
        let _ = std::fs::remove_file(path.with_extension("db-wal"));
    }

    #[test]
    fn reimporting_a_discovered_folder_promotes_it_to_an_imported_root() {
        let connection = Connection::open_in_memory().unwrap();
        connection.execute_batch(SCHEMA).unwrap();

        let parent = insert_folder(&connection, "/photos/root").unwrap();
        insert_discovered_folder(&connection, "/photos/root/child", parent).unwrap();
        mark_import_root(&connection, "/photos/root/child").unwrap();

        let child = folders(&connection)
            .unwrap()
            .into_iter()
            .find(|folder| folder.path == "/photos/root/child")
            .unwrap();
        assert!(child.imported_root);
        assert_eq!(imported_root_paths(&connection).unwrap(), vec![child.path]);
    }

    #[test]
    fn folder_upsert_does_not_clear_an_existing_imported_root() {
        let connection = Connection::open_in_memory().unwrap();
        connection.execute_batch(SCHEMA).unwrap();

        mark_import_root(&connection, "/photos/root").unwrap();
        insert_folder(&connection, "/photos/root").unwrap();
        insert_discovered_folder(
            &connection,
            "/photos/root/child",
            connection
                .query_row("SELECT id FROM folders WHERE path = '/photos/root'", [], |row| {
                    row.get(0)
                })
                .unwrap(),
        )
        .unwrap();

        assert_eq!(
            imported_root_paths(&connection).unwrap(),
            vec!["/photos/root".to_string()]
        );
    }

    #[test]
    fn imported_root_persists_after_reopening_and_clearing_indexed_photos() {
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let path = std::env::temp_dir().join(format!(
            "pic-rs-import-root-test-{}-{unique}.db",
            std::process::id()
        ));

        {
            let connection = open(&path).unwrap();
            let root = mark_import_root(&connection, "/photos/root").unwrap();
            upsert_photo(
                &connection,
                Path::new("/photos/root/a.jpg"),
                Some(root),
                &PhotoMetadata::default(),
            )
            .unwrap();
            connection.execute("DELETE FROM photos", []).unwrap();
        }

        {
            let connection = open(&path).unwrap();
            assert_eq!(
                imported_root_paths(&connection).unwrap(),
                vec!["/photos/root".to_string()]
            );
        }

        let _ = std::fs::remove_file(&path);
        let _ = std::fs::remove_file(path.with_extension("db-shm"));
        let _ = std::fs::remove_file(path.with_extension("db-wal"));
    }

    #[test]
    fn importing_a_folder_under_an_existing_root_remains_an_explicit_root() {
        let connection = Connection::open_in_memory().unwrap();
        connection.execute_batch(SCHEMA).unwrap();

        let root = insert_folder(&connection, "/home/peet/Pictures").unwrap();
        let child = mark_import_root(&connection, "/home/peet/Pictures/Screenshots").unwrap();
        let child_folder = folders(&connection)
            .unwrap()
            .into_iter()
            .find(|folder| folder.id == child)
            .unwrap();

        assert_eq!(child_folder.parent_id, Some(root));
        assert!(child_folder.imported_root);
        assert_eq!(
            folders(&connection)
                .unwrap()
                .iter()
                .filter(|folder| folder.imported_root)
                .count(),
            1
        );
    }

    #[test]
    fn importing_parent_after_child_reparents_the_existing_child_root() {
        let connection = Connection::open_in_memory().unwrap();
        connection.execute_batch(SCHEMA).unwrap();

        let child = insert_folder(&connection, "/mnt/steam/Wickus/DCIM/104NCZ_5").unwrap();
        let root = insert_folder(&connection, "/mnt/steam/Wickus").unwrap();
        let child_folder = folders(&connection)
            .unwrap()
            .into_iter()
            .find(|folder| folder.id == child)
            .unwrap();

        assert_eq!(child_folder.parent_id, Some(root + 1));
        assert!(!child_folder.imported_root);
    }

    #[test]
    fn refreshing_a_discovered_folder_preserves_its_real_parent() {
        let connection = Connection::open_in_memory().unwrap();
        connection.execute_batch(SCHEMA).unwrap();

        let root = insert_folder(&connection, "/mnt/steam/Wickus").unwrap();
        let dcim = insert_discovered_folder(&connection, "/mnt/steam/Wickus/DCIM", root).unwrap();
        let leaf =
            insert_discovered_folder(&connection, "/mnt/steam/Wickus/DCIM/104NCZ_5", dcim).unwrap();

        assert_eq!(
            insert_folder(&connection, "/mnt/steam/Wickus/DCIM/104NCZ_5").unwrap(),
            leaf
        );
        let refreshed = folders(&connection)
            .unwrap()
            .into_iter()
            .find(|folder| folder.id == leaf)
            .unwrap();
        assert_eq!(refreshed.parent_id, Some(dcim));
        assert!(!refreshed.imported_root);
    }

    #[test]
    fn a_network_folder_has_no_parents_above_its_server() {
        let connection = Connection::open_in_memory().unwrap();
        connection.execute_batch(SCHEMA).unwrap();
        mark_import_root(&connection, "nfs://nas/mnt/photos").unwrap();
        mark_import_root(&connection, "smb://nas/share/photos").unwrap();

        let paths = connection
            .prepare("SELECT path FROM folders ORDER BY path")
            .unwrap()
            .query_map([], |row| row.get::<_, String>(0))
            .unwrap()
            .collect::<rusqlite::Result<Vec<_>>>()
            .unwrap();
        assert_eq!(
            paths,
            [
                "nfs://nas",
                "nfs://nas/mnt",
                "nfs://nas/mnt/photos",
                "smb://nas",
                "smb://nas/share",
                "smb://nas/share/photos",
            ]
        );
    }

    #[test]
    fn the_folder_list_leaves_out_pieces_of_network_addresses() {
        let connection = Connection::open_in_memory().unwrap();
        connection.execute_batch(SCHEMA).unwrap();
        // As earlier versions stored them.
        connection
            .execute_batch(
                "INSERT INTO folders(id,path,name,parent_id,imported_root) VALUES
                 (1,'','',NULL,0),(2,'nfs:','nfs:',1,0),(3,'smb:','smb:',1,0),
                 (4,'nfs://nas','nas',2,0),(5,'nfs://nas/photos','photos',4,1),
                 (6,'/home/me/Pictures','Pictures',NULL,1);",
            )
            .unwrap();
        let listed = folders(&connection)
            .unwrap()
            .into_iter()
            .map(|folder| folder.id)
            .collect::<Vec<_>>();
        assert_eq!(listed, [6, 4, 5]);
    }

    #[test]
    fn importing_siblings_registers_their_shared_parent() {
        let connection = Connection::open_in_memory().unwrap();
        connection.execute_batch(SCHEMA).unwrap();

        let camera = insert_folder(&connection, "/mnt/steam/Tatiana Pics/Camera").unwrap();
        let biology = insert_folder(&connection, "/mnt/steam/Tatiana Pics/Biology").unwrap();
        let folders_by_id = folders(&connection)
            .unwrap()
            .into_iter()
            .map(|folder| (folder.id, folder))
            .collect::<std::collections::HashMap<_, _>>();
        let parent = folders_by_id
            .values()
            .find(|folder| folder.path == "/mnt/steam/Tatiana Pics")
            .unwrap();

        assert_eq!(folders_by_id[&camera].parent_id, Some(parent.id));
        assert_eq!(folders_by_id[&biology].parent_id, Some(parent.id));
        assert!(!parent.imported_root);
    }

    #[test]
    fn marking_nested_import_replaces_ancestor_refresh_scope() {
        let connection = Connection::open_in_memory().unwrap();
        connection.execute_batch(SCHEMA).unwrap();

        insert_folder(&connection, "/mnt").unwrap();
        let selected = mark_import_root(&connection, "/mnt/steam/Tatiana Pics").unwrap();
        let folders_by_path = folders(&connection)
            .unwrap()
            .into_iter()
            .map(|folder| (folder.path.clone(), folder))
            .collect::<std::collections::HashMap<_, _>>();

        assert!(!folders_by_path["/mnt"].imported_root);
        assert!(folders_by_path["/mnt/steam/Tatiana Pics"].imported_root);
        assert_eq!(selected, folders_by_path["/mnt/steam/Tatiana Pics"].id);
    }

    #[test]
    fn importing_an_empty_nested_folder_uses_its_direct_parent() {
        let connection = Connection::open_in_memory().unwrap();
        connection.execute_batch(SCHEMA).unwrap();

        let root = insert_folder(&connection, "/mnt/steam/Tatiana Pics/Camera").unwrap();
        let year =
            insert_discovered_folder(&connection, "/mnt/steam/Tatiana Pics/Camera/2026", root)
                .unwrap();
        let empty =
            insert_folder(&connection, "/mnt/steam/Tatiana Pics/Camera/2026/2026-Test").unwrap();

        let folder = folders(&connection)
            .unwrap()
            .into_iter()
            .find(|folder| folder.id == empty)
            .unwrap();
        assert_eq!(folder.parent_id, Some(year));
        assert_eq!(folder.photo_count, 0);
    }

    #[test]
    fn parent_counts_and_filters_include_descendant_photos() {
        let connection = Connection::open_in_memory().unwrap();
        connection.execute_batch(SCHEMA).unwrap();
        let root = insert_folder(&connection, "/photos/root").unwrap();
        let child = insert_discovered_folder(&connection, "/photos/root/child", root).unwrap();
        let grandchild =
            insert_discovered_folder(&connection, "/photos/root/child/grandchild", child).unwrap();
        upsert_photo(
            &connection,
            Path::new("/photos/root/a.jpg"),
            Some(root),
            &PhotoMetadata::default(),
        )
        .unwrap();
        upsert_photo(
            &connection,
            Path::new("/photos/root/child/b.jpg"),
            Some(child),
            &PhotoMetadata::default(),
        )
        .unwrap();
        upsert_photo(
            &connection,
            Path::new("/photos/root/child/grandchild/c.jpg"),
            Some(grandchild),
            &PhotoMetadata::default(),
        )
        .unwrap();

        let folders_by_id = folders(&connection)
            .unwrap()
            .into_iter()
            .map(|folder| (folder.id, folder))
            .collect::<std::collections::HashMap<_, _>>();
        assert_eq!(folders_by_id[&root].photo_count, 3);
        assert_eq!(folders_by_id[&child].photo_count, 2);
        assert_eq!(folders_by_id[&grandchild].photo_count, 1);
        assert_eq!(
            photos(&connection, Some(root), false, None).unwrap().len(),
            3
        );
        assert_eq!(
            photos(&connection, Some(child), false, None).unwrap().len(),
            2
        );
        assert_eq!(
            photos(&connection, Some(grandchild), false, None)
                .unwrap()
                .len(),
            1
        );
    }

    #[test]
    fn watched_folder_state_is_persisted_for_imported_roots() {
        let connection = Connection::open_in_memory().unwrap();
        connection.execute_batch(SCHEMA).unwrap();

        let root = mark_import_root(&connection, "/home/peet/Pictures").unwrap();
        let initial = folders(&connection)
            .unwrap()
            .into_iter()
            .find(|folder| folder.id == root)
            .unwrap();
        assert!(!initial.watched);

        assert!(set_folder_watched(&connection, root, true).unwrap());
        let watched = folders(&connection)
            .unwrap()
            .into_iter()
            .find(|folder| folder.id == root)
            .unwrap();
        assert!(watched.watched);

        assert!(set_folder_watched(&connection, root, false).unwrap());
        let unwatched = folders(&connection)
            .unwrap()
            .into_iter()
            .find(|folder| folder.id == root)
            .unwrap();
        assert!(!unwatched.watched);
    }

    #[test]
    fn discovered_subfolder_can_be_marked_watched() {
        let connection = Connection::open_in_memory().unwrap();
        connection.execute_batch(SCHEMA).unwrap();

        let root = mark_import_root(&connection, "/home/peet/Pictures").unwrap();
        let child = insert_discovered_folder(
            &connection,
            "/home/peet/Pictures/Screenshots",
            root,
        )
        .unwrap();

        assert!(set_folder_watched(&connection, child, true).unwrap());
        let child = folders(&connection)
            .unwrap()
            .into_iter()
            .find(|folder| folder.id == child)
            .unwrap();
        assert!(child.watched);
    }

    #[test]
    fn automatic_folder_watching_defaults_on_and_can_be_disabled() {
        let connection = Connection::open_in_memory().unwrap();
        connection.execute_batch(SCHEMA).unwrap();

        assert!(folder_watching_enabled(&connection));
        set_folder_watching_enabled(&connection, false).unwrap();
        assert!(!folder_watching_enabled(&connection));
        set_folder_watching_enabled(&connection, true).unwrap();
        assert!(folder_watching_enabled(&connection));
    }

    #[test]
    fn imported_root_availability_is_inherited_by_descendant_folders() {
        let folders = vec![
            Folder {
                id: 10,
                path: "/run/media/peet/USB/Photos".to_string(),
                name: "Photos".to_string(),
                parent_id: None,
                imported_root: true,
                watched: false,
                photo_count: 5_000,
                subfolder_count: 1,
                available: true,
            },
            Folder {
                id: 11,
                path: "/run/media/peet/USB/Photos/2026".to_string(),
                name: "2026".to_string(),
                parent_id: Some(10),
                imported_root: false,
                watched: false,
                photo_count: 5_000,
                subfolder_count: 0,
                available: true,
            },
            Folder {
                id: 20,
                path: "/home/peet/Pictures".to_string(),
                name: "Pictures".to_string(),
                parent_id: None,
                imported_root: true,
                watched: false,
                photo_count: 1,
                subfolder_count: 0,
                available: true,
            },
        ];
        let checked = std::cell::RefCell::new(Vec::new());

        let availability = folder_availability_by_id(&folders, |path| {
            checked.borrow_mut().push(path.to_string());
            path != "/run/media/peet/USB/Photos"
        });

        assert_eq!(availability[&10], false);
        assert_eq!(availability[&11], false);
        assert_eq!(availability[&20], true);
        assert_eq!(
            checked.into_inner(),
            vec![
                "/run/media/peet/USB/Photos".to_string(),
                "/home/peet/Pictures".to_string(),
            ]
        );
    }

    #[test]
    fn network_folder_names_are_decoded_for_new_and_existing_shares() {
        let connection = Connection::open_in_memory().unwrap();
        connection.execute_batch(SCHEMA).unwrap();
        let path = "smb://server/Spar%20ladies%2020";

        let id = mark_import_root(&connection, path).unwrap();
        let stored_name: String = connection
            .query_row("SELECT name FROM folders WHERE id = ?1", [id], |row| {
                row.get(0)
            })
            .unwrap();
        assert_eq!(stored_name, "Spar ladies 20");

        connection
            .execute(
                "UPDATE folders SET name = 'Spar%20ladies%2020' WHERE id = ?1",
                [id],
            )
            .unwrap();
        let loaded = folders(&connection)
            .unwrap()
            .into_iter()
            .find(|folder| folder.id == id)
            .unwrap();
        assert_eq!(loaded.name, "Spar ladies 20");
        assert_eq!(loaded.path, path);
    }

    #[test]
    fn bulk_set_edit_recipes_applies_to_every_id_and_any_edited_detects_them() {
        let connection = Connection::open_in_memory().unwrap();
        connection.execute_batch(SCHEMA).unwrap();
        connection
            .execute(
                "INSERT INTO folders(path, name) VALUES ('/photos', 'Photos')",
                [],
            )
            .unwrap();
        for index in 0..120 {
            connection
                .execute(
                    "INSERT INTO photos(path, folder_id, edit_recipe, trashed)
                     VALUES (?1, 1, '', 0)",
                    rusqlite::params![format!("/photos/img-{index:03}.jpg")],
                )
                .unwrap();
        }
        let ids: Vec<i64> = connection
            .prepare("SELECT id FROM photos ORDER BY id")
            .unwrap()
            .query_map([], |row| row.get(0))
            .unwrap()
            .map(|row| row.unwrap())
            .collect();
        assert_eq!(ids.len(), 120);
        assert!(!any_edited(&connection, &ids).unwrap());

        let recipe = "v=1|exposure=0.5000".to_string();
        let updates: Vec<(i64, String)> = ids
            .iter()
            .map(|id| (*id, recipe.clone()))
            .collect();
        commit_edit_recipes(&connection, &updates, "batch_paste", None).unwrap();

        for id in &ids {
            let stored: String = connection
                .query_row(
                    "SELECT edit_recipe FROM photos WHERE id = ?1",
                    [*id],
                    |row| row.get(0),
                )
                .unwrap();
            assert_eq!(stored, recipe);
        }
        assert!(any_edited(&connection, &ids).unwrap());
        assert!(!any_edited(&connection, &[]).unwrap());
    }

    #[test]
    fn bulk_set_edit_recipes_can_reset_every_photo() {
        let connection = Connection::open_in_memory().unwrap();
        connection.execute_batch(SCHEMA).unwrap();
        connection
            .execute(
                "INSERT INTO folders(path, name) VALUES ('/photos', 'Photos')",
                [],
            )
            .unwrap();
        connection
            .execute(
                "INSERT INTO photos(path, folder_id, edit_recipe, trashed)
                 VALUES ('/photos/a.jpg', 1, 'v=1|exposure=0.5000', 0)",
                [],
            )
            .unwrap();
        let id: i64 = connection
            .query_row("SELECT id FROM photos", [], |row| row.get(0))
            .unwrap();
        assert!(any_edited(&connection, &[id]).unwrap());
        commit_edit_recipes(&connection, &[(id, String::new())], "reset", None).unwrap();
        let stored: String = connection
            .query_row("SELECT edit_recipe FROM photos WHERE id = ?1", [id], |row| {
                row.get(0)
            })
            .unwrap();
        assert_eq!(stored, "");
        assert!(!any_edited(&connection, &[id]).unwrap());
    }

    fn smart_album_catalog() -> Connection {
        let connection = Connection::open_in_memory().unwrap();
        connection.pragma_update(None, "foreign_keys", "ON").unwrap();
        connection.execute_batch(SCHEMA).unwrap();
        migrate_album_schema(&connection).unwrap();
        connection
            .execute_batch(
                "INSERT INTO folders(id,path) VALUES (1,'/a'),(2,'/b');
                 INSERT INTO photos(id,path,folder_id,rating,favorite,taken_at) VALUES
                    (1,'/a/one.jpg',1,5,1,'2024-01-03'),
                    (2,'/a/two.jpg',1,3,0,'2024-01-02'),
                    (3,'/b/three.jpg',2,0,1,'2024-01-01');",
            )
            .unwrap();
        connection
    }

    fn rated(rating: &str) -> filters::AlbumRules {
        filters::AlbumRules {
            rating: rating.into(),
            ..Default::default()
        }
    }

    fn album_ids(connection: &Connection, album_id: i64) -> Vec<i64> {
        photos_in_album(connection, album_id, None)
            .unwrap()
            .into_iter()
            .map(|photo| photo.id)
            .collect()
    }

    #[test]
    fn smart_album_membership_follows_rules_and_marks() {
        let connection = smart_album_catalog();
        let mut rules = rated("stars");
        rules.categories.insert(
            filters::Field::SourceFolder,
            filters::Selection { values: vec!["/a".into()], ..Default::default() },
        );
        let album = create_smart_album(&connection, "Rated in A", &rules).unwrap();
        assert!(album.is_smart());
        assert_eq!(albums(&connection).unwrap()[0].photo_count, 2);
        assert_eq!(album_ids(&connection, album.id), vec![1, 2]);

        // Membership is dynamic: a rating change moves the photo out.
        connection.execute("UPDATE photos SET rating=0 WHERE id=2", []).unwrap();
        assert_eq!(album_ids(&connection, album.id), vec![1]);
        let listed = albums(&connection).unwrap();
        assert_eq!(listed[0].photo_count, 1);
        // Trashed photos leave Smart Albums like manual ones.
        connection.execute("UPDATE photos SET trashed=1 WHERE id=1", []).unwrap();
        assert!(album_ids(&connection, album.id).is_empty());

        // A Smart Album is a source, never a destination.
        assert!(add_photos_to_album(&connection, album.id, &[3]).is_err());
        assert!(manual_albums(&connection).unwrap().is_empty());
        let stored: i64 = connection
            .query_row("SELECT COUNT(*) FROM album_photos", [], |row| row.get(0))
            .unwrap();
        assert_eq!(stored, 0);
    }

    #[test]
    fn time_blocks_make_one_album_per_chosen_block_and_day() {
        let connection = smart_album_catalog();
        connection
            .execute_batch(
                "INSERT INTO photos(id,path,folder_id,rating) VALUES
                    (4,'/a/four.jpg',1,0),(5,'/b/five.jpg',2,0),(6,'/a/six.jpg',1,0);
                 INSERT INTO photo_metadata(photo_id,captured_at) VALUES
                    (1,'2026-12-13 09-05-00'),(2,'2026-12-13 09:29:59'),
                    (3,'2026-12-13 09-30-00'),(4,'2026-12-13 11-45-10'),
                    (5,'2026-12-14 09-10-00');",
            )
            .unwrap();
        let blocks = |values: &[&str]| {
            let mut rules = filters::AlbumRules::default();
            rules.categories.insert(
                filters::Field::TimeBlocks,
                filters::Selection {
                    values: values.iter().map(|v| v.to_string()).collect(),
                    ..Default::default()
                },
            );
            rules
        };

        // The chooser lists the blocks photos were taken in, any date;
        // photo 6 has no capture time.
        let listed = |minutes| -> Vec<(String, i64)> {
            filters::time_block_facets(&connection, minutes)
                .unwrap()
                .into_iter()
                .map(|f| (f.value, f.count))
                .collect()
        };
        assert_eq!(
            listed(30),
            [
                ("09:00-09:29".into(), 3),
                ("09:30-09:59".into(), 1),
                ("11:30-11:59".into(), 1)
            ]
        );
        assert_eq!(
            listed(60),
            [("09:00-09:59".into(), 4), ("11:00-11:59".into(), 1)]
        );
        assert_eq!(
            filters::Field::TimeBlocks.display("09:00-09:29"),
            "09:00 – 09:29"
        );

        // One album per chosen block and day; unchosen blocks get none.
        let chosen = blocks(&["09:00-09:29", "09:30-09:59"]);
        let plan =
            plan_time_block_albums(&connection, "Race", &chosen, TimeBlockNames::NameDateTime)
                .unwrap();
        let names: Vec<_> = plan
            .iter()
            .map(|album| (album.name.as_str(), album.photos))
            .collect();
        assert_eq!(
            names,
            [
                ("Race 2026-12-13 09:00–09:30", 2),
                ("Race 2026-12-13 09:30–10:00", 1),
                ("Race 2026-12-14 09:00–09:30", 1),
            ]
        );
        // Other conditions narrow it, here to one day.
        let mut day = blocks(&["09:00-09:59", "11:00-11:59"]);
        day.categories.insert(
            filters::Field::CaptureDate,
            filters::Selection {
                values: vec!["2026-12-13".into()],
                ..Default::default()
            },
        );
        let hours =
            plan_time_block_albums(&connection, "", &day, TimeBlockNames::NameDateTime).unwrap();
        let names: Vec<_> = hours.iter().map(|album| album.name.as_str()).collect();
        assert_eq!(names, ["2026-12-13 09:00–10:00", "2026-12-13 11:00–12:00"]);

        // Each album is an ordinary Smart Album: a photo indexed later in
        // that time joins it.
        let set = AlbumSet {
            name: "Race".into(),
            rules: chosen.clone(),
            names: TimeBlockNames::NameDateTime,
        };
        assert_eq!(create_planned_albums(&connection, &set, &plan).unwrap(), 3);
        let first = albums(&connection)
            .unwrap()
            .into_iter()
            .find(|a| a.name == plan[0].name)
            .unwrap();
        assert!(first.is_smart());
        assert_eq!(album_ids(&connection, first.id), vec![1, 2]);
        connection
            .execute(
                "INSERT INTO photo_metadata(photo_id,captured_at) VALUES (6,'2026-12-13 09-15-00')",
                [],
            )
            .unwrap();
        assert_eq!(album_ids(&connection, first.id), vec![1, 2, 6]);
        // Running it again adds only blocks that are new.
        let again =
            plan_time_block_albums(&connection, "Race", &chosen, TimeBlockNames::NameDateTime)
                .unwrap();
        assert!(again.iter().all(|album| album.exists));
        assert_eq!(create_planned_albums(&connection, &set, &again).unwrap(), 0);

        // Names: time only, or ddmmyy and time. Time-only names would repeat
        // across days, so they need one day.
        assert!(
            plan_time_block_albums(&connection, "Race", &chosen, TimeBlockNames::Time).is_err()
        );
        let mut one_day = chosen.clone();
        one_day.categories.insert(
            filters::Field::CaptureDate,
            filters::Selection {
                values: vec!["2026-12-14".into()],
                ..Default::default()
            },
        );
        let named = |names| -> Vec<String> {
            plan_time_block_albums(&connection, "Race", &one_day, names)
                .unwrap()
                .into_iter()
                .map(|album| album.name)
                .collect()
        };
        assert_eq!(named(TimeBlockNames::Time), ["09:00–09:30"]);
        assert_eq!(named(TimeBlockNames::DateTime), ["141226 - 09:00–09:30"]);
        assert_eq!(named(TimeBlockNames::NameTime), ["Race 09:00–09:30"]);
        // The dialog's choices are example names, with the album's name
        // when known.
        let examples: Vec<_> = TimeBlockNames::ALL
            .iter()
            .map(|names| names.example("Run"))
            .collect();
        assert_eq!(
            examples,
            [
                "09:00–09:30",
                "131226 - 09:00–09:30",
                "Run 09:00–09:30",
                "Run 2026-12-13 09:00–09:30"
            ]
        );
        assert_eq!(TimeBlockNames::NameTime.example(""), "Name 09:00–09:30");

        // Never saved as one album, and not combined with Capture time.
        assert!(create_smart_album(&connection, "One", &chosen).is_err());
        let mut timed = chosen.clone();
        timed.categories.insert(
            filters::Field::CaptureTime,
            filters::Selection {
                values: vec!["09".into()],
                ..Default::default()
            },
        );
        assert!(plan_time_block_albums(&connection, "Race", &timed, TimeBlockNames::Time).is_err());
    }

    #[test]
    fn editing_a_rule_changes_every_album_it_made() {
        use filters::Field;
        let c = Connection::open_in_memory().unwrap();
        c.execute_batch(SCHEMA).unwrap();
        c.execute_batch(
            "INSERT INTO photos(id,path,rating,taken_at) VALUES
                (1,'1',5,'2018-12-24 18-00-00'),(2,'2',0,'2019-12-01 09-00-00'),
                (3,'3',5,'2020-12-31 09-00-00'),(4,'4',5,'2021-12-30 09-00-00');",
        )
        .unwrap();
        let rule = |name: &str, years: &[&str], rating: &str| {
            let mut rules = filters::AlbumRules {
                rating: rating.into(),
                ..Default::default()
            };
            for (field, values) in [(Field::CaptureMonth, &["12"][..]), (Field::YearAlbums, years)] {
                let chosen = rules.categories.entry(field).or_default();
                chosen.values = values.iter().map(|value| value.to_string()).collect();
            }
            AlbumSet {
                name: name.into(),
                rules,
                names: TimeBlockNames::Time,
            }
        };
        let smart = || -> Vec<(i64, String, i64)> {
            let all = albums(&c).unwrap().into_iter();
            all.map(|a| (a.id, a.name, a.photo_count)).collect()
        };
        let named = |albums: &[(i64, String, i64)]| -> Vec<(String, i64)> {
            albums.iter().map(|a| (a.1.clone(), a.2)).collect()
        };
        let made = rule("7", &["2018", "2019", "2020"], "");
        let plan = plan_albums(&c, &made.name, &made.rules, made.names).unwrap();
        create_planned_albums(&c, &made, &plan.unwrap()).unwrap();
        let before = smart();
        assert_eq!(before.len(), 3);
        let id = before[1].0;
        set_album_cover_photo(&c, id, 2).unwrap();

        for remembered in [true, false] {
            if !remembered {
                // As made before PIC kept sets: recognised by name and rules.
                c.execute_batch("UPDATE albums SET set_id=NULL; DELETE FROM album_sets")
                    .unwrap();
            }
            let saved = saved_album_set(&c, id).unwrap().unwrap();
            assert_eq!(saved.set, made, "remembered={remembered}");
            assert_eq!(saved.albums.len(), 3);
        }

        // Another name, five stars, without 2018 and with 2021. 2019 has no
        // such photo but is still chosen: it stays, with its cover.
        let saved = saved_album_set(&c, id).unwrap().unwrap();
        change_album_set(&c, &saved, &rule("", &["2019", "2020", "2021"], "5")).unwrap();
        let after = smart();
        assert_eq!(
            named(&after),
            [
                ("2019-12 December".into(), 0),
                ("2020-12 December".into(), 1),
                ("2021-12 December".into(), 1)
            ]
        );
        assert_eq!(after[0].0, id);
        assert_eq!(album_list(&c, None).unwrap()[0].cover_photo_id, Some(2));

        // An album renamed by hand keeps its name; a deleted one stays away.
        rename_album(&c, id, "Cape Town").unwrap();
        delete_album(&c, after[2].0).unwrap();
        let saved = saved_album_set(&c, id).unwrap().unwrap();
        let mut again = saved.set.clone();
        assert_eq!(again.rules.categories[&Field::YearAlbums].values, ["2019", "2020"]);
        again.name = "Xmas".into();
        change_album_set(&c, &saved, &again).unwrap();
        assert_eq!(
            named(&smart()),
            [("Cape Town".into(), 0), ("Xmas 2020".into(), 1)]
        );

        // A name another album has is refused and nothing changes.
        create_album(&c, "Trip 2020").unwrap();
        let saved = saved_album_set(&c, id).unwrap().unwrap();
        again.name = "Trip".into();
        assert!(change_album_set(&c, &saved, &again).is_err());
        assert!(smart().iter().any(|album| album.1 == "Xmas 2020"));
    }

    #[test]
    fn a_deleted_album_of_a_rule_stays_deleted_until_chosen_again() {
        use filters::Field;
        for remembered in [true, false] {
            let c = Connection::open_in_memory().unwrap();
            c.execute_batch(SCHEMA).unwrap();
            c.execute_batch(
                "INSERT INTO photos(path,taken_at) VALUES
                    ('1','2018-11-24 18-00-00'),('2','2018-12-01 09-00-00'),
                    ('3','2019-11-01 09-00-00'),('4','2019-12-01 09-00-00')",
            )
            .unwrap();
            let rule = |name: &str, months: &[&str]| {
                let mut rules = filters::AlbumRules::default();
                for (field, values) in
                    [(Field::YearAlbums, &["2018", "2019"][..]), (Field::MonthAlbums, months)]
                {
                    let chosen = rules.categories.entry(field).or_default();
                    chosen.values = values.iter().map(|value| value.to_string()).collect();
                }
                AlbumSet { name: name.into(), rules, names: TimeBlockNames::Time }
            };
            let named = || -> Vec<String> {
                let all = album_list(&c, None).unwrap().into_iter();
                all.map(|album| album.name).collect()
            };
            let sets = || -> i64 {
                c.query_row("SELECT COUNT(*) FROM album_sets", [], |row| row.get(0)).unwrap()
            };
            let made = rule("Cal", &["11", "12"]);
            let plan = plan_albums(&c, &made.name, &made.rules, made.names).unwrap();
            create_planned_albums(&c, &made, &plan.unwrap()).unwrap();
            if !remembered {
                // As made before PIC kept sets.
                c.execute_batch("UPDATE albums SET set_id=NULL; DELETE FROM album_sets").unwrap();
            }
            let last = album_list(&c, None).unwrap().pop().unwrap();
            assert_eq!(last.name, "Cal 2019-12 December");
            delete_album(&c, last.id).unwrap();

            // Edited twice, only the name: the other December is still
            // chosen, but the deleted album is not made again.
            let id = album_list(&c, None).unwrap()[0].id;
            for name in ["Diary", "Days"] {
                let saved = saved_album_set(&c, id).unwrap().unwrap();
                change_album_set(&c, &saved, &rule(name, &["11", "12"])).unwrap();
                let left = ["2018-11 November", "2018-12 December", "2019-11 November"];
                assert_eq!(named(), left.map(|date| format!("{name} {date}")));
            }
            // No longer chosen, then chosen again: it has its album again.
            for (months, albums) in [(&["11"][..], 2), (&["11", "12"][..], 4)] {
                let saved = saved_album_set(&c, id).unwrap().unwrap();
                change_album_set(&c, &saved, &rule("Days", months)).unwrap();
                assert_eq!(named().len(), albums);
            }
            // The rule goes with its last album.
            let all: Vec<_> = album_list(&c, None).unwrap().iter().map(|album| album.id).collect();
            delete_albums(&c, &all[1..]).unwrap();
            assert_eq!(sets(), 1);
            delete_album(&c, all[0]).unwrap();
            assert_eq!(sets(), 0);
        }
    }

    #[test]
    fn delete_albums_removes_several_but_never_photos_or_pic_albums() {
        let connection = smart_album_catalog();
        let manual = create_album(&connection, "Kept photos").unwrap();
        add_photos_to_album(&connection, manual.id, &[1, 2]).unwrap();
        let smart = create_smart_album(&connection, "Five stars", &rated("5")).unwrap();
        let other = create_album(&connection, "Other").unwrap();
        connection
            .execute(
                "UPDATE albums SET system='library-hero' WHERE id=?1",
                [other.id],
            )
            .unwrap();

        // PIC's own album refuses, and nothing is deleted.
        assert!(delete_albums(&connection, &[manual.id, other.id]).is_err());
        assert_eq!(albums(&connection).unwrap().len(), 3);

        assert_eq!(
            delete_albums(&connection, &[manual.id, smart.id]).unwrap(),
            2
        );
        let left: Vec<_> = albums(&connection)
            .unwrap()
            .into_iter()
            .map(|a| a.id)
            .collect();
        assert_eq!(left, vec![other.id]);
        let photos: i64 = connection
            .query_row("SELECT COUNT(*) FROM photos", [], |row| row.get(0))
            .unwrap();
        assert_eq!(photos, 3);
    }

    #[test]
    fn smart_albums_allow_zero_matches_but_need_a_valid_rule() {
        let connection = smart_album_catalog();
        let empty = create_smart_album(&connection, "Four stars", &rated("4")).unwrap();
        assert_eq!(empty.counted(), None);
        assert_eq!(albums(&connection).unwrap()[0].counted(), Some(0));
        assert!(create_smart_album(&connection, "Nothing", &filters::AlbumRules::default()).is_err());
        assert!(create_smart_album(&connection, "Offline", &rated("offline")).is_err());
        assert!(create_smart_album(&connection, "four stars", &rated("5")).is_err());
    }

    /// Counts are read for all albums at once; each must be the number of
    /// photos the album shows when it is opened.
    #[test]
    fn every_smart_album_counts_the_photos_it_shows() {
        use filters::Field;
        let c = smart_album_catalog();
        c.execute_batch(
            r#"INSERT INTO folders(id,path,parent_id) VALUES (8,'/a/sub',1);
               INSERT INTO photos(id,path,folder_id,rating,iso,width,height,camera,taken_at,trashed) VALUES
                 (11,'/a/sub/k.jpg',8,5,800,30,20,' Nikon Z5 ','2019-12-24 23-30-00',0),
                 (12,'/a/l.jpg',1,0,100,20,30,NULL,'2019-12-25 01-10-00',0),
                 (13,'/a/m.jpg',1,3,NULL,NULL,NULL,NULL,'2021-12-26T15:06:34+02:00',0),
                 (14,'/a/n.jpg',1,5,800,30,20,'Nikon Z5','2019-12-24 23-30-00',1);
               INSERT INTO photo_metadata(photo_id,captured_at,flash) VALUES (13,'2020-01-05 22-15-00',1);
               INSERT INTO scrapbook_details(photo_id,tags) VALUES (11,'["Beach","Family"]'),(12,'[]');"#,
        )
        .unwrap();
        type Choice = (Field, Vec<&'static str>, Option<&'static str>, Option<&'static str>);
        fn choose(field: Field, values: &[&'static str]) -> Choice {
            (field, values.to_vec(), None, None)
        }
        let missing = filters::MISSING;
        let range = |field, min, max| (field, vec![], min, max);
        let one = |choice: Choice| {
            let mut rules = filters::AlbumRules::default();
            let selection = filters::Selection {
                values: choice.1.iter().map(|v| v.to_string()).collect(),
                min: choice.2.map(str::to_owned),
                max: choice.3.map(str::to_owned),
            };
            rules.categories.insert(choice.0, selection);
            rules
        };
        // Each with the photos it must show among 11, 12 and 13.
        let mut cases = vec![
            (one(choose(Field::Camera, &["nikon z5"])), vec![11]),
            (one(choose(Field::Iso, &["100", "800"])), vec![11, 12]),
            (one(choose(Field::Iso, &["100", missing])), vec![12, 13]),
            (one(range(Field::Iso, Some("200"), None)), vec![11]),
            (one(choose(Field::CaptureYear, &["2019"])), vec![11, 12]),
            (one(choose(Field::CaptureMonth, &["01"])), vec![13]),
            (one(range(Field::CaptureDate, None, Some("2019-12-24"))), vec![11]),
            (one(range(Field::CaptureTime, Some("22:00"), Some("01:00"))), vec![11, 13]),
            (one(choose(Field::CaptureTime, &["01"])), vec![12]),
            (one(choose(Field::SourceFolder, &["/a/sub"])), vec![11]),
            (one(choose(Field::Tags, &["Beach"])), vec![11]),
            (one(choose(Field::Tags, &[missing])), vec![12, 13]),
            (one(choose(Field::Orientation, &["Portrait"])), vec![12]),
            (one(choose(Field::Flash, &["1"])), vec![13]),
        ];
        let mut both = one(choose(Field::CaptureYear, &["2019"]));
        both.rating = "stars".into();
        cases.push((both, vec![11]));
        for (index, (rules, _)) in cases.iter().enumerate() {
            create_smart_album(&c, &format!("{index:02}"), rules).unwrap();
        }
        // More albums than one read takes.
        for index in 0..200 {
            create_smart_album(&c, &format!("more {index:03}"), &rated("5")).unwrap();
        }
        let listed = albums(&c).unwrap();
        for ((rules, expected), album) in cases.iter().zip(&listed) {
            let shown = album_ids(&c, album.id);
            let mut added: Vec<_> = shown.iter().copied().filter(|id| *id > 10).collect();
            added.sort();
            assert_eq!(&added, expected, "{rules:?}");
            assert_eq!(album.photo_count, shown.len() as i64, "{rules:?}");
        }
        let fives = album_ids(&c, listed[214].id).len() as i64;
        assert!(listed[15..].iter().all(|album| album.photo_count == fives));
        // Narrowed by the browsing filters, as the Albums home shows them.
        let mut filters = filters::Filters::default();
        filters.toggle(Field::SourceFolder, "/a/sub".into(), true);
        let scope = BrowseScope { filters, ..Default::default() };
        let narrowed = browse_albums(&c, &scope).unwrap();
        assert_eq!((narrowed[0].photo_count, narrowed[5].photo_count), (1, 0));
    }

    #[test]
    fn unusable_smart_album_rules_match_no_photos() {
        let connection = smart_album_catalog();
        let album = create_smart_album(&connection, "Broken", &rated("5")).unwrap();
        for rules in [
            "not json",
            "{}",
            r#"{"rating":"corrupt"}"#,
            r#"{"categories":{"NoSuchField":{"values":["x"]}}}"#,
            r#"{"categories":{"Iso":{"values":[],"min":"NaN"}}}"#,
        ] {
            connection
                .execute("UPDATE albums SET rules=?1 WHERE id=?2", params![rules, album.id])
                .unwrap();
            assert!(album_ids(&connection, album.id).is_empty(), "{rules}");
            assert_eq!(albums(&connection).unwrap()[0].photo_count, 0, "{rules}");
            let scope = BrowseScope { destination: Destination::Album(album.id), ..Default::default() };
            assert_eq!(
                filters::count_matching(&connection, &scope).unwrap(),
                0,
                "{rules}"
            );
            assert!(album_rules(&connection, album.id).is_err());
        }
    }

    #[test]
    fn captured_rules_keep_rating_and_drop_files_choices() {
        let mut browsing = BrowseScope::default();
        browsing.filters.toggle(filters::Field::Favorite, "1".into(), true);
        browsing.rating = RatingFilter::AllStars;
        let (rules, unsaved) = filters::AlbumRules::capture(&browsing);
        assert_eq!(unsaved, filters::Unsaved::default());
        let saved = filters::AlbumRules::parse(&rules.to_json().unwrap()).unwrap();
        assert_eq!(saved.rating, "stars");
        // An independent copy: later browsing changes do not reach it.
        browsing.filters.toggle(filters::Field::Favorite, "1".into(), false);
        browsing.rating = RatingFilter::Two;
        assert!(saved.categories.contains_key(&filters::Field::Favorite));
        assert_eq!(saved.rating, "stars");

        browsing.rating = RatingFilter::Files(FilesChoice::Corrupt);
        let (rules, unsaved) = filters::AlbumRules::capture(&browsing);
        assert_eq!(unsaved.files, Some("Corrupt photos"));
        assert!(rules.rating.is_empty());

        // In a sidebar rating destination the saved rule is the rating shown.
        browsing.rating = RatingFilter::Unrated;
        browsing.destination = Destination::Rating(4);
        assert_eq!(filters::AlbumRules::capture(&browsing).0.rating, "4");
    }

    #[test]
    fn saved_smart_album_rating_spellings_still_match() {
        // Rules saved before the typed rating: every accepted spelling keeps
        // its membership, and the stored JSON is not rewritten.
        let connection = smart_album_catalog();
        for (saved, expected) in [
            ("0", vec![3]),
            ("unrated", vec![3]),
            ("stars", vec![1, 2]),
            ("3", vec![2]),
            ("5", vec![1]),
        ] {
            let album = create_smart_album(&connection, saved, &rated(saved)).unwrap();
            assert_eq!(album_ids(&connection, album.id), expected, "rule {saved}");
            assert_eq!(album_rules(&connection, album.id).unwrap(), Some(rated(saved)));
            let json: String = connection
                .query_row("SELECT rules FROM albums WHERE id=?1", [album.id], |row| row.get(0))
                .unwrap();
            assert!(json.contains(&format!("\"rating\":\"{saved}\"")), "{json}");
            delete_album(&connection, album.id).unwrap();
        }
    }

    #[test]
    fn editing_rules_keeps_identity_cover_and_presentation() {
        let connection = smart_album_catalog();
        let album = create_smart_album(&connection, "Best", &rated("5")).unwrap();
        set_album_cover_photo(&connection, album.id, 3).unwrap();
        set_album_cover_frame(&connection, album.id, "frame.png").unwrap();
        set_album_rules(&connection, album.id, &rated("3")).unwrap();
        let edited = albums(&connection).unwrap().remove(0);
        assert_eq!((edited.id, edited.name.as_str()), (album.id, "Best"));
        assert_eq!(edited.cover_photo_id, Some(3));
        assert_eq!(edited.cover_frame.as_deref(), Some("frame.png"));
        assert_eq!(album_ids(&connection, album.id), vec![2]);
        assert_eq!(album_rules(&connection, album.id).unwrap(), Some(rated("3")));
        rename_album(&connection, album.id, "Good").unwrap();
        assert!(albums(&connection).unwrap()[0].is_smart());

        let manual = create_album(&connection, "Manual").unwrap();
        assert!(set_album_rules(&connection, manual.id, &rated("5")).is_err());
        assert_eq!(album_rules(&connection, manual.id).unwrap(), None);
    }

    #[test]
    fn deleting_a_smart_album_keeps_every_photo() {
        let connection = smart_album_catalog();
        let album = create_smart_album(&connection, "All rated", &rated("stars")).unwrap();
        delete_album(&connection, album.id).unwrap();
        assert!(albums(&connection).unwrap().is_empty());
        let photos: i64 = connection
            .query_row("SELECT COUNT(*) FROM photos", [], |row| row.get(0))
            .unwrap();
        assert_eq!(photos, 3);
    }

    #[test]
    fn browsing_filters_narrow_smart_albums_without_changing_rules() {
        let connection = smart_album_catalog();
        let album = create_smart_album(&connection, "Favourites", &{
            let mut rules = filters::AlbumRules::default();
            rules.categories.insert(
                filters::Field::Favorite,
                filters::Selection { values: vec!["1".into()], ..Default::default() },
            );
            rules
        })
        .unwrap();
        let mut browsing = filters::Filters::default();
        browsing.toggle(filters::Field::SourceFolder, "/b".into(), true);
        browsing.save(&connection).unwrap();
        let scope = BrowseScope::load(&connection, Destination::Album(album.id), "");
        assert_eq!(
            browse_photos(&connection, &scope)
                .unwrap()
                .iter()
                .map(|photo| photo.id)
                .collect::<Vec<_>>(),
            vec![3]
        );
        let home = BrowseScope::load(&connection, Destination::Albums, "");
        assert_eq!(browse_albums(&connection, &home).unwrap()[0].photo_count, 1);
        assert_eq!(albums(&connection).unwrap()[0].photo_count, 2);
        // The facet lists ignore their own field's selection, so both folders show.
        let facets = filters::facets(&connection, &scope, filters::Field::SourceFolder).unwrap();
        assert_eq!(
            facets.iter().map(|f| (f.value.as_str(), f.count)).collect::<Vec<_>>(),
            [("/a", 1), ("/b", 1)]
        );
        // Album names remain searchable in the Albums interface.
        assert_eq!(search_albums(&connection, &home, "favour", 8).unwrap()[0].id, album.id);
    }

    #[test]
    fn home_and_scrapbook_use_smart_album_membership() {
        let connection = smart_album_catalog();
        let album = create_smart_album(&connection, "Rated", &rated("stars")).unwrap();
        let data = library_home_data_for_album(&connection, Some(album.id)).unwrap();
        let (_, cover) = data.scrapbook_albums.iter().find(|(a, _)| a.id == album.id).unwrap();
        assert_eq!(cover.as_ref().map(|photo| photo.id), Some(1));
        assert_eq!(data.scrapbook_album_id, Some(album.id));
        assert_eq!(
            data.scrapbook_photos.iter().map(|photo| photo.id).collect::<Vec<_>>(),
            vec![1, 2]
        );
    }

    #[test]
    fn albums_containing_a_photo_include_manual_and_smart_albums() {
        let connection = smart_album_catalog();
        let trip = create_album(&connection, "Trip").unwrap();
        add_photos_to_album(&connection, trip.id, &[1]).unwrap();
        create_smart_album(&connection, "Five stars", &rated("5")).unwrap();
        let mut loved = filters::AlbumRules::default();
        loved.categories.insert(
            filters::Field::Favorite,
            filters::Selection { values: vec!["1".into()], ..Default::default() },
        );
        create_smart_album(&connection, "Loved", &loved).unwrap();
        let names = |photo_id| {
            let mut names = albums_containing_photo(&connection, photo_id)
                .unwrap()
                .into_iter()
                .map(|album| album.name)
                .collect::<Vec<_>>();
            names.sort();
            names
        };
        assert_eq!(names(1), ["Five stars", "Loved", "Trip"]);
        assert!(names(2).is_empty());
        assert_eq!(names(3), ["Loved"]);
        // A trashed photo is in no album, as every album view shows it.
        connection.execute("UPDATE photos SET trashed = 1 WHERE id = 1", []).unwrap();
        assert!(names(1).is_empty());
    }

    #[test]
    fn existing_albums_stay_manual_after_the_rules_migration() {
        let connection = Connection::open_in_memory().unwrap();
        connection
            .execute_batch(
                "CREATE TABLE photos (id INTEGER PRIMARY KEY, trashed INTEGER DEFAULT 0);
                 CREATE TABLE albums (id INTEGER PRIMARY KEY, name TEXT NOT NULL UNIQUE,
                   created_at INTEGER NOT NULL DEFAULT 1, cover_frame TEXT, cover_photo_id INTEGER);
                 CREATE TABLE album_photos (
                   album_id INTEGER NOT NULL REFERENCES albums(id) ON DELETE CASCADE,
                   photo_id INTEGER NOT NULL REFERENCES photos(id) ON DELETE CASCADE,
                   PRIMARY KEY(album_id, photo_id));
                 INSERT INTO photos(id) VALUES (1);
                 INSERT INTO albums(id, name) VALUES (1, 'Existing');
                 INSERT INTO album_photos VALUES (1, 1);",
            )
            .unwrap();
        migrate_album_schema(&connection).unwrap();
        migrate_album_schema(&connection).unwrap();
        let (rules, members): (Option<String>, i64) = connection
            .query_row(
                "SELECT rules, (SELECT COUNT(*) FROM album_photos) FROM albums WHERE id=1",
                [],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .unwrap();
        assert_eq!((rules, members), (None, 1));
    }
}
