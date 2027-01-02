pub const HOME_PREVIEW_LIMIT: i64 = 20;
/// The pinned Library Hero: one photo id (the original "Set as Library
/// Hero" format, still read as-is) or up to three comma-separated ids, the
/// first being the primary photo.
pub const LIBRARY_HERO_SETTING_KEY: &str = "library-hero-photo-id";
/// Shuffle Hero's seed; absent or 0 is the default automatic choice.
pub const LIBRARY_HERO_SHUFFLE_KEY: &str = "library-hero-shuffle";
/// `albums.system` of the Library Hero album.
pub const LIBRARY_HERO_ALBUM: &str = "library-hero";
pub const LIBRARY_HERO_ALBUM_NAME: &str = "Library Hero";
/// A hero shows at most three photos.
pub const LIBRARY_HERO_MAX_PHOTOS: usize = 3;
/// Hero album photos whose cached previews Home loads per refresh. The
/// album itself is unbounded; Shuffle Hero draws a different sample.
pub const HERO_ALBUM_SAMPLE: i64 = 16;
pub const SCRAPBOOK_ALBUM_LIMIT: i64 = 200;
pub const SCRAPBOOK_STRIP_LIMIT: i64 = 100;

pub struct LibraryHomeData {
    /// Pinned hero photos (Set as Hero), primary first; missing
    /// and trashed photos are already dropped.
    pub hero_pinned: Vec<Photo>,
    /// A bounded sample of the Library Hero album, in Shuffle Hero order.
    pub hero_album: Vec<Photo>,
    pub hero_shuffle: u64,
    pub photo_count: i64,
    pub favorite_count: i64,
    pub folder_count: i64,
    pub added: Vec<Photo>,
    pub edited: Vec<Photo>,
    pub favorites: Vec<Photo>,
    pub albums: Vec<(Album, Option<Photo>)>,
    /// Independent album shelf, not limited to classic dashboard preview.
    pub scrapbook_albums: Vec<(Album, Option<Photo>)>,
    pub scrapbook_album_id: Option<i64>,
    /// Bounded feature gallery for the paper/scrapbook Library dashboard.
    /// Empty libraries fall back to the same recent-photo preview data.
    pub scrapbook_photos: Vec<Photo>,
    pub scrapbook_title: String,
    pub scrapbook_total: i64,
}

/// Bounded, database-only queries. Retained as a test helper.
#[cfg(test)]
pub fn library_home_data(connection: &Connection) -> Result<LibraryHomeData> {
    library_home_data_for_album(connection, None)
}

/// The scrapbook row reloads independently of other navigation destinations.
pub fn library_home_data_for_album(
    connection: &Connection,
    selected_album_id: Option<i64>,
) -> Result<LibraryHomeData> {
    let added = {
        let mut query = connection.prepare(
            "SELECT p.id,p.path,p.folder_id,p.taken_at,p.camera,CAST(p.aperture AS REAL),p.width,p.height,p.size_bytes,p.mtime,p.added_at,p.rotation,p.edit_recipe,p.favorite,p.rating,p.trashed,f.path,p.lens,p.shutter_speed,p.iso,p.focal_length,p.exposure_bias,p.clip_ms
             FROM photos p LEFT JOIN folders f ON f.id=p.folder_id
             WHERE p.trashed=0 ORDER BY p.added_at DESC,p.id DESC LIMIT ?1",
        )?;
        let rows = query.query_map([HOME_PREVIEW_LIMIT], photo_from_row)?;
        rows.collect::<rusqlite::Result<Vec<_>>>()?
    };
    let mut query = connection.prepare(&format!(
        "WITH preview AS (SELECT * FROM albums ORDER BY name COLLATE NOCASE,id LIMIT ?1)
         SELECT {ALBUM_COLUMNS}
         FROM preview a LEFT JOIN album_photos ap ON ap.album_id=a.id
         LEFT JOIN photos p ON p.id=ap.photo_id AND p.trashed=0
         GROUP BY a.id ORDER BY a.name COLLATE NOCASE,a.id"
    ))?;
    let mut albums = query
        .query_map([HOME_PREVIEW_LIMIT], album_from_row)?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    fill_smart_album_counts(connection, &mut albums, None)?;
    let albums =
        albums
            .into_iter()
            .map(|album| -> Result<_> {
                let chosen = album
                    .cover_photo_id
                    .map(|id| photo(connection, id))
                    .transpose()?
                    .flatten()
                    .filter(|photo| !photo.trashed);
                let cover =
                    match chosen {
                        Some(photo) => Some(photo),
                        None => album_photos_page(connection, album.id, 1)?.into_iter().next(),
                    };
                Ok((album, cover))
            })
            .collect::<Result<Vec<_>>>()?;
    // Keep classic Library previews bounded while offering the Scrapbook
    // shelf its own horizontally scrollable collection of album covers.
    let mut scrapbook_albums = Vec::new();
    for album in crate::db::albums(connection)?
        .into_iter()
        .take(SCRAPBOOK_ALBUM_LIMIT as usize)
    {
        let cover = album.cover_photo_id
            .map(|id| photo(connection, id))
            .transpose()?
            .flatten()
            .filter(|photo| !photo.trashed);
        let cover = if cover.is_some() {
            cover
        } else {
            album_photos_page(connection, album.id, 1)?.into_iter().next()
        };
        scrapbook_albums.push((album, cover));
    }
    let featured = selected_album_id
        .and_then(|id| scrapbook_albums.iter().find(|(album, _)| album.id == id))
        .or_else(|| scrapbook_albums.iter()
            .filter(|(album, _)| album.photo_count > 0)
            .max_by_key(|(album, _)| album.photo_count))
        .map(|(album, _)| (album.id, album.name.clone(), album.photo_count));
    let scrapbook_album_id = featured.as_ref().map(|(id, _, _)| *id);
    let (scrapbook_photos, scrapbook_title, scrapbook_total) =
        if let Some((album_id, title, count)) = featured {
            (album_photos_page(connection, album_id, SCRAPBOOK_STRIP_LIMIT)?, title, count)
        } else {
            (added.clone(), "Recently Added".to_string(), added.len() as i64)
        };
    let mut hero_pinned = Vec::new();
    for id in library_hero_pin(connection)? {
        if let Some(photo) = photo(connection, id)?.filter(|photo| !photo.trashed) {
            hero_pinned.push(photo);
        }
    }
    let hero_shuffle = library_hero_shuffle(connection)?;
    let hero_album = match library_hero_album_id(connection)? {
        Some(album_id) => hero_album_sample(connection, album_id, hero_shuffle)?,
        None => Vec::new(),
    };
    Ok(LibraryHomeData {
        hero_pinned,
        hero_album,
        hero_shuffle,
        scrapbook_albums,
        scrapbook_album_id,
        photo_count: connection.query_row("SELECT COUNT(*) FROM photos WHERE trashed=0", [], |r| r.get(0))?,
        favorite_count: connection.query_row("SELECT COUNT(*) FROM photos WHERE trashed=0 AND favorite=1", [], |r| r.get(0))?,
        folder_count: connection.query_row("SELECT COUNT(*) FROM folders WHERE imported_root=1", [], |r| r.get(0))?,
        added,
        edited: history_photos_limited(connection, HOME_PREVIEW_LIMIT)?,
        favorites: photos_limited(connection, None, true, None, HOME_PREVIEW_LIMIT)?,
        albums,
        scrapbook_photos,
        scrapbook_title,
        scrapbook_total,
    })
}

/// The Library Hero album of this library, if it was ever created.
pub fn library_hero_album_id(connection: &Connection) -> Result<Option<i64>> {
    Ok(connection
        .query_row(
            "SELECT id FROM albums WHERE system = ?1 ORDER BY id LIMIT 1",
            [LIBRARY_HERO_ALBUM],
            |row| row.get(0),
        )
        .optional()?)
}

/// The Library Hero album, created the first time it is needed. A user
/// album that already has the name keeps it; the system album then takes
/// the first free numbered name instead.
pub fn ensure_library_hero_album(connection: &Connection) -> Result<i64> {
    if let Some(id) = library_hero_album_id(connection)? {
        return Ok(id);
    }
    let name = (1..)
        .map(|n| if n == 1 {
            LIBRARY_HERO_ALBUM_NAME.to_string()
        } else {
            format!("{LIBRARY_HERO_ALBUM_NAME} ({n})")
        })
        .find(|name| check_new_album_name(connection, name).is_ok())
        .expect("an unused album name exists");
    connection.execute(
        "INSERT INTO albums(name, created_at, system)
         VALUES (?1, CAST(strftime('%s', 'now') AS INTEGER), ?2)",
        params![name, LIBRARY_HERO_ALBUM],
    )?;
    Ok(connection.last_insert_rowid())
}

/// Add photos to the Library Hero album, creating it if needed. Returns the
/// album id and how many photos were new to it.
pub fn add_photos_to_library_hero(connection: &Connection, photo_ids: &[i64]) -> Result<(i64, usize)> {
    let album_id = ensure_library_hero_album(connection)?;
    let added = add_photos_to_album(connection, album_id, photo_ids)?;
    Ok((album_id, added))
}

/// The pinned hero photo ids, primary first, without duplicates. Reads the
/// original single-id value unchanged.
pub fn library_hero_pin(connection: &Connection) -> Result<Vec<i64>> {
    Ok(setting(connection, LIBRARY_HERO_SETTING_KEY)?
        .map(|value| parse_hero_pin(&value))
        .unwrap_or_default())
}

fn parse_hero_pin(value: &str) -> Vec<i64> {
    let mut ids = Vec::new();
    for id in value.split(',').filter_map(|part| part.trim().parse::<i64>().ok()) {
        if !ids.contains(&id) && ids.len() < LIBRARY_HERO_MAX_PHOTOS {
            ids.push(id);
        }
    }
    ids
}

/// Pin these photos as the hero, primary first (at most three are kept).
/// An empty list unpins.
pub fn set_library_hero_pin(connection: &Connection, photo_ids: &[i64]) -> Result<()> {
    let value = photo_ids
        .iter()
        .map(i64::to_string)
        .collect::<Vec<_>>()
        .join(",");
    let ids = parse_hero_pin(&value);
    if ids.is_empty() {
        return delete_setting(connection, LIBRARY_HERO_SETTING_KEY);
    }
    let value = ids.iter().map(i64::to_string).collect::<Vec<_>>().join(",");
    set_setting(connection, LIBRARY_HERO_SETTING_KEY, &value)
}

pub fn library_hero_shuffle(connection: &Connection) -> Result<u64> {
    Ok(setting(connection, LIBRARY_HERO_SHUFFLE_KEY)?
        .and_then(|value| value.parse().ok())
        .unwrap_or(0))
}

/// Shuffle Hero: the next seed, which draws a different album sample and a
/// different automatic choice.
pub fn shuffle_library_hero(connection: &Connection) -> Result<u64> {
    // Stays far below SQLite's integer range in the sample ordering.
    let next = library_hero_shuffle(connection)? % 1_000_000 + 1;
    set_setting(connection, LIBRARY_HERO_SHUFFLE_KEY, &next.to_string())?;
    Ok(next)
}

/// Reset to Automatic: no pin, no shuffle. The album keeps its photos.
pub fn reset_library_hero(connection: &Connection) -> Result<()> {
    delete_setting(connection, LIBRARY_HERO_SETTING_KEY)?;
    delete_setting(connection, LIBRARY_HERO_SHUFFLE_KEY)
}

/// Up to `HERO_ALBUM_SAMPLE` non-trashed album photos: the most recently
/// added first, or a seeded permutation after Shuffle Hero.
fn hero_album_sample(connection: &Connection, album_id: i64, seed: u64) -> Result<Vec<Photo>> {
    // SQLite has no XOR: (h | k) - (h & k). The hash mixes the id so each
    // seed is a different permutation, not a rotation of one order.
    let order = if seed == 0 {
        "ap.rowid DESC".to_string()
    } else {
        let key = (seed.wrapping_mul(2_654_435_761) % 4_294_967_291) as i64;
        format!(
            "(((p.id * 2246822519) % 4294967291) | {key}) - (((p.id * 2246822519) % 4294967291) & {key}), p.id"
        )
    };
    let mut query = connection.prepare(&format!(
        "SELECT p.id,p.path,p.folder_id,p.taken_at,p.camera,CAST(p.aperture AS REAL),p.width,p.height,p.size_bytes,p.mtime,p.added_at,p.rotation,p.edit_recipe,p.favorite,p.rating,p.trashed,f.path,p.lens,p.shutter_speed,p.iso,p.focal_length,p.exposure_bias,p.clip_ms
         FROM album_photos ap JOIN photos p ON p.id=ap.photo_id
         LEFT JOIN folders f ON f.id=p.folder_id
         WHERE ap.album_id=?1 AND p.trashed=0 AND p.clip_ms IS NULL ORDER BY {order} LIMIT ?2"
    ))?;
    let rows = query.query_map(params![album_id, HERO_ALBUM_SAMPLE], photo_from_row)?;
    Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
}

#[cfg(test)]
mod home_tests {
    use super::*;

    #[test]
    fn library_hero_setting_resolves_outside_recent_previews_and_ignores_trashed() {
        let c = Connection::open_in_memory().unwrap();
        c.execute_batch(SCHEMA).unwrap();
        for id in 1..=25_i64 {
            c.execute("INSERT INTO photos(id,path,added_at) VALUES (?1,?2,?1)",
                params![id, format!("/tmp/hero-{id}.jpg")]).unwrap();
        }
        let pinned = |c: &Connection| {
            library_home_data(c).unwrap().hero_pinned.iter().map(|p| p.id).collect::<Vec<_>>()
        };
        // The original single-id value is read unchanged.
        set_setting(&c, LIBRARY_HERO_SETTING_KEY, "1").unwrap();
        assert_eq!(pinned(&c), vec![1]);
        c.execute("UPDATE photos SET trashed=1 WHERE id=1", []).unwrap();
        assert!(pinned(&c).is_empty());
        delete_setting(&c, LIBRARY_HERO_SETTING_KEY).unwrap();
        assert!(pinned(&c).is_empty());
        // A pinned composition: primary first, duplicates and extras dropped,
        // missing photos skipped.
        set_library_hero_pin(&c, &[3, 2, 3, 999, 4, 5]).unwrap();
        assert_eq!(setting(&c, LIBRARY_HERO_SETTING_KEY).unwrap().as_deref(), Some("3,2,999"));
        assert_eq!(pinned(&c), vec![3, 2]);
        set_library_hero_pin(&c, &[]).unwrap();
        assert!(setting(&c, LIBRARY_HERO_SETTING_KEY).unwrap().is_none());
    }

    #[test]
    fn library_hero_album_is_created_once_protected_and_sampled() {
        let c = Connection::open_in_memory().unwrap();
        c.execute_batch(SCHEMA).unwrap();
        for id in 1..=30_i64 {
            c.execute("INSERT INTO photos(id,path,added_at) VALUES (?1,?2,?1)",
                params![id, format!("/tmp/hero-{id}.jpg")]).unwrap();
        }
        // A user album already holding the name keeps it.
        create_album(&c, "Library Hero").unwrap();
        assert!(library_hero_album_id(&c).unwrap().is_none());
        let (album_id, added) = add_photos_to_library_hero(&c, &(1..=20).collect::<Vec<_>>()).unwrap();
        assert_eq!(added, 20);
        let (again, added) = add_photos_to_library_hero(&c, &[1, 21]).unwrap();
        assert_eq!((again, added), (album_id, 1));
        let album = albums(&c).unwrap().into_iter().find(|a| a.id == album_id).unwrap();
        assert_eq!(album.name, "Library Hero (2)");
        assert!(album.is_system());
        assert_eq!(album.photo_count, 21);
        assert!(rename_album(&c, album_id, "Mine").is_err());
        assert!(delete_album(&c, album_id).is_err());
        assert!(library_hero_album_id(&c).unwrap() == Some(album_id));
        // Photos are removed normally; trashed ones never reach the hero.
        remove_photos_from_album(&c, album_id, &[2]).unwrap();
        c.execute("UPDATE photos SET trashed=1 WHERE id=3", []).unwrap();
        let data = library_home_data(&c).unwrap();
        assert_eq!(data.hero_album.len(), HERO_ALBUM_SAMPLE as usize);
        assert_eq!(data.hero_album[0].id, 21, "most recently added first");
        assert!(!data.hero_album.iter().any(|p| p.id == 2 || p.id == 3));
        // Shuffle draws another sample of the whole album; Reset restores it.
        let first: Vec<_> = data.hero_album.iter().map(|p| p.id).collect();
        shuffle_library_hero(&c).unwrap();
        let shuffled: Vec<_> = library_home_data(&c).unwrap().hero_album.iter().map(|p| p.id).collect();
        assert_eq!(shuffled.len(), first.len());
        assert_ne!(shuffled, first);
        reset_library_hero(&c).unwrap();
        let reset: Vec<_> = library_home_data(&c).unwrap().hero_album.iter().map(|p| p.id).collect();
        assert_eq!(reset, first);
    }

    #[test]
    fn home_previews_are_bounded_ordered_and_follow_favorite_changes() {
        let c = Connection::open_in_memory().unwrap();
        c.execute_batch(SCHEMA).unwrap();
        for id in 1..=100 {
            c.execute(
                "INSERT INTO photos(id,path,added_at,favorite,taken_at) VALUES (?1,?2,?1,1,?3)",
                params![
                    id,
                    format!("smb://offline/{id:03}.jpg"),
                    format!("2026-01-{:02}", id % 28 + 1)
                ],
            )
            .unwrap();
            set_edit_recipe(&c, id, "edited").unwrap();
        }
        c.execute("UPDATE photos SET trashed=1 WHERE id=100", [])
            .unwrap();
        let data = library_home_data(&c).unwrap();
        assert_eq!(data.photo_count, 99);
        assert_eq!(data.favorite_count, 99);
        assert_eq!(data.folder_count, 0);
        assert_eq!(
            data.added.iter().map(|p| p.id).collect::<Vec<_>>(),
            (80..=99).rev().collect::<Vec<_>>()
        );
        assert_eq!(
            data.edited.iter().map(|p| p.id).collect::<Vec<_>>(),
            (80..=99).rev().collect::<Vec<_>>()
        );
        let expected = photos(&c, None, true, None)
            .unwrap()
            .into_iter()
            .take(HOME_PREVIEW_LIMIT as usize)
            .map(|p| p.id)
            .collect::<Vec<_>>();
        assert_eq!(
            data.favorites.iter().map(|p| p.id).collect::<Vec<_>>(),
            expected
        );
        let removed = data.favorites[0].id;
        set_favorite(&c, removed, false).unwrap();
        let refreshed = library_home_data(&c).unwrap();
        assert_eq!(refreshed.favorites.len(), HOME_PREVIEW_LIMIT as usize);
        assert!(!refreshed.favorites.iter().any(|p| p.id == removed));
        assert_eq!(
            c.query_row("SELECT count(*) FROM editing_events", [], |r| r
                .get::<_, i64>(0))
                .unwrap(),
            100
        );
    }


    #[test]
    fn scrapbook_selected_album_changes_photo_strip_without_changing_album_list() {
        let c = Connection::open_in_memory().unwrap();
        c.execute_batch(SCHEMA).unwrap();
        for id in 1..=6_i64 {
            c.execute("INSERT INTO photos(id,path,added_at) VALUES (?1,?2,?1)",
                params![id, format!("/tmp/scrapbook-{id}.jpg")]).unwrap();
        }
        let first = create_album(&c, "First").unwrap();
        let second = create_album(&c, "Second").unwrap();
        add_photos_to_album(&c, first.id, &[1,2]).unwrap();
        add_photos_to_album(&c, second.id, &[3,4,5]).unwrap();
        let before = library_home_data_for_album(&c, Some(first.id)).unwrap();
        let after = library_home_data_for_album(&c, Some(second.id)).unwrap();
        assert_eq!(before.scrapbook_album_id, Some(first.id));
        assert_eq!(before.scrapbook_title, "First");
        assert_eq!(before.scrapbook_total, 2);
        assert_eq!(before.scrapbook_photos.iter().map(|p| p.id).collect::<Vec<_>>(), vec![1,2]);
        assert_eq!(after.scrapbook_album_id, Some(second.id));
        assert_eq!(after.scrapbook_title, "Second");
        assert_eq!(after.scrapbook_total, 3);
        assert_eq!(after.scrapbook_photos.iter().map(|p| p.id).collect::<Vec<_>>(), vec![3,4,5]);
        assert_eq!(before.scrapbook_albums.len(), 2);
        assert_eq!(after.scrapbook_albums.len(), 2);
        // The classic Library album preview remains unchanged by the request.
        assert_eq!(before.albums.len(), after.albums.len());
    }

    #[test]
    fn home_album_previews_keep_covers_counts_and_empty_albums() {
        let c = Connection::open_in_memory().unwrap();
        c.execute_batch(SCHEMA).unwrap();
        c.execute("INSERT INTO photos(id,path,trashed) VALUES (1,'/one.jpg',0),(2,'/two.jpg',0),(3,'/trash.jpg',1)",[]).unwrap();
        for index in 0..10 {
            create_album(&c, &format!("Album {index}")).unwrap();
        }
        add_photos_to_album(&c, 1, &[1, 2, 3]).unwrap();
        set_album_cover_photo(&c, 1, 2).unwrap();
        let data = library_home_data(&c).unwrap();
        assert_eq!(data.albums.len(), 10);
        assert_eq!(data.albums[0].0.photo_count, 2);
        assert_eq!(data.albums[0].1.as_ref().unwrap().id, 2);
        assert_eq!(data.albums[1].0.photo_count, 0);
        assert!(data.albums[1].1.is_none());
    }
}
