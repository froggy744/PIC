/// Columns `album_from_row` reads, for a query over `albums a` whose fourth
/// column is the manual membership count.
const ALBUM_COLUMNS: &str = "a.id,a.name,a.created_at,COUNT(p.id),a.cover_frame,a.cover_photo_id,a.rules,a.system";

fn album_from_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<Album> {
    Ok(Album {
        id: row.get(0)?,
        name: row.get(1)?,
        created_at: row.get(2)?,
        photo_count: row.get(3)?,
        cover_frame: row.get(4)?,
        cover_photo_id: row.get(5)?,
        rules: row.get(6)?,
        system: row.get(7)?,
    })
}

/// SQL condition (over `p`) for the photos an album holds: its manual
/// members, or the photos its Smart Album rules match. Parameters are
/// numbered from `first`. A missing album or unreadable rules match nothing,
/// never the whole library.
pub fn album_membership(
    connection: &Connection,
    album_id: i64,
    first: usize,
) -> Result<(String, Vec<rusqlite::types::Value>)> {
    let rules = connection
        .query_row("SELECT rules FROM albums WHERE id = ?1", [album_id], |row| {
            row.get::<_, Option<String>>(0)
        })
        .optional()?;
    Ok(match rules {
        None => ("0".into(), Vec::new()),
        Some(None) => (
            format!("p.id IN (SELECT photo_id FROM album_photos WHERE album_id = ?{first})"),
            vec![album_id.into()],
        ),
        Some(Some(json)) => smart_membership(album_id, &json, first),
    })
}

fn smart_membership(
    album_id: i64,
    json: &str,
    first: usize,
) -> (String, Vec<rusqlite::types::Value>) {
    match filters::AlbumRules::parse(json) {
        Ok(rules) => rules.predicate(first),
        Err(error) => {
            eprintln!("Smart Album {album_id} has unusable rules and shows no photos: {error}");
            ("0".into(), Vec::new())
        }
    }
}

/// Smart Albums hold no `album_photos` rows; count what their rules match,
/// narrowed by `browse` (`None`: whole-album counts).
fn fill_smart_album_counts(
    connection: &Connection,
    albums: &mut [Album],
    browse: Option<&BrowseScope>,
) -> Result<()> {
    let mut browse_args = Vec::new();
    let browse_sql = browse.map_or_else(|| "1".to_owned(), |scope| scope.narrowing(&mut browse_args));
    for album in albums.iter_mut() {
        let Some(json) = album.rules.as_deref() else {
            continue;
        };
        let (sql, args) = smart_membership(album.id, json, browse_args.len() + 1);
        let mut values = browse_args.clone();
        values.extend(args);
        album.photo_count = connection.query_row(
            &format!(
                "SELECT COUNT(*) FROM photos p WHERE p.trashed = 0 AND ({browse_sql}) AND ({sql})"
            ),
            rusqlite::params_from_iter(values),
            |row| row.get(0),
        )?;
    }
    Ok(())
}

/// The albums without counting Smart Albums' photos, which reads the whole
/// library once for each: their `photo_count` is 0. For callers that need
/// names, kinds or covers. `scope` narrows the manual albums' counts.
pub fn album_list(connection: &Connection, scope: Option<&BrowseScope>) -> Result<Vec<Album>> {
    let mut args = Vec::new();
    let predicate = scope.map_or_else(|| "1".to_owned(), |scope| scope.narrowing(&mut args));
    let mut statement = connection.prepare(&format!(
        "SELECT {ALBUM_COLUMNS}
         FROM albums a LEFT JOIN album_photos ap ON ap.album_id=a.id
         LEFT JOIN photos p ON p.id=ap.photo_id AND p.trashed=0 AND ({predicate})
         GROUP BY a.id ORDER BY a.name COLLATE NOCASE,a.id"
    ))?;
    let albums = statement
        .query_map(rusqlite::params_from_iter(args), album_from_row)?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(albums)
}

/// The albums with their photo counts. Slow with many Smart Albums in a large
/// library: call it off the GTK thread, or use [`album_list`].
pub fn albums(connection: &Connection) -> Result<Vec<Album>> {
    let mut albums = album_list(connection, None)?;
    fill_smart_album_counts(connection, &mut albums, None)?;
    Ok(albums)
}

/// The albums, manual and Smart, that hold `photo_id`, ordered like `albums`.
/// Membership is `album_membership`'s, so this agrees with every album view.
/// Their counts are not read (`album_list`): this runs for each photo shown.
pub fn albums_containing_photo(connection: &Connection, photo_id: i64) -> Result<Vec<Album>> {
    let mut containing = Vec::new();
    for album in album_list(connection, None)? {
        let (membership, args) = match album.rules.as_deref().map(filters::AlbumRules::parse) {
            Some(Ok(rules)) => rules.photo_predicate(2),
            _ => album_membership(connection, album.id, 2)?,
        };
        let mut values: Vec<rusqlite::types::Value> = vec![photo_id.into()];
        values.extend(args);
        let holds: bool = connection.query_row(
            &format!(
                "SELECT EXISTS(SELECT 1 FROM photos p
                 WHERE p.id = ?1 AND p.trashed = 0 AND ({membership}))"
            ),
            rusqlite::params_from_iter(values),
            |row| row.get(0),
        )?;
        if holds {
            containing.push(album);
        }
    }
    Ok(containing)
}

/// Whether any Smart Album exists, so photo changes can skip recounting
/// album rows in libraries that have none.
pub fn has_smart_albums(connection: &Connection) -> Result<bool> {
    Ok(connection.query_row(
        "SELECT EXISTS(SELECT 1 FROM albums WHERE rules IS NOT NULL)",
        [],
        |row| row.get(0),
    )?)
}

/// Albums photos can be added to by hand: Smart Albums are read-only photo
/// sources and never destinations.
pub fn manual_albums(connection: &Connection) -> Result<Vec<Album>> {
    let mut statement = connection.prepare(&format!(
        "SELECT {ALBUM_COLUMNS}
         FROM albums a
         LEFT JOIN album_photos ap ON ap.album_id = a.id
         LEFT JOIN photos p ON p.id = ap.photo_id AND p.trashed = 0
         WHERE a.rules IS NULL
         GROUP BY a.id
         ORDER BY a.name COLLATE NOCASE, a.id"
    ))?;
    let albums = statement
        .query_map([], album_from_row)?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(albums)
}

/// Album counts narrowed by `scope`'s metadata filters and rating
/// (`BrowseScope::narrowing`); administrative album APIs stay unfiltered.
pub fn browse_albums(connection: &Connection, scope: &BrowseScope) -> Result<Vec<Album>> {
    let mut albums = album_list(connection, Some(scope))?;
    fill_smart_album_counts(connection, &mut albums, Some(scope))?;
    Ok(albums)
}

/// Albums whose name contains `query` (case-insensitive), for the search
/// suggestions. Counts are narrowed by `scope` like `browse_albums`.
/// Exact names rank first, then prefix matches, then the rest by name.
pub fn search_albums(
    connection: &Connection,
    scope: &BrowseScope,
    query: &str,
    limit: usize,
) -> Result<Vec<Album>> {
    let query = query.trim();
    if query.chars().count() < 2 || limit == 0 {
        return Ok(Vec::new());
    }
    let mut values: Vec<rusqlite::types::Value> = vec![query.to_owned().into(), (limit as i64).into()];
    let predicate = scope.narrowing(&mut values);
    let mut statement = connection.prepare(&format!(
        "SELECT {ALBUM_COLUMNS}
         FROM albums a LEFT JOIN album_photos ap ON ap.album_id=a.id
         LEFT JOIN photos p ON p.id=ap.photo_id AND p.trashed=0 AND ({predicate})
         WHERE instr(lower(a.name), lower(?1)) > 0
         GROUP BY a.id
         ORDER BY
           CASE
             WHEN lower(a.name) = lower(?1) THEN 0
             WHEN instr(lower(a.name), lower(?1)) = 1 THEN 1
             ELSE 2
           END,
           a.name COLLATE NOCASE, a.id
         LIMIT ?2"
    ))?;
    let mut albums = statement
        .query_map(rusqlite::params_from_iter(values), album_from_row)?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    fill_smart_album_counts(connection, &mut albums, Some(scope))?;
    Ok(albums)
}

pub fn create_album(connection: &Connection, name: &str) -> Result<Album> {
    insert_album(connection, name, None)
}

/// Create a Smart Album whose photos are chosen by `rules`. Zero matching
/// photos is fine; an album without a valid rule is not.
pub fn create_smart_album(
    connection: &Connection,
    name: &str,
    rules: &filters::AlbumRules,
) -> Result<Album> {
    rules.validate()?;
    anyhow::ensure!(
        !rules.categories.keys().any(|field| field.makes_albums()),
        "These conditions make several albums"
    );
    let mut album = insert_album(connection, name, Some(rules.to_json()?))?;
    fill_smart_album_counts(
        connection,
        std::slice::from_mut(&mut album),
        None,
    )?;
    Ok(album)
}

/// Most albums one set of new rules may make, so conditions that are
/// too broad (every block over years) are refused instead of flooding the
/// sidebar.
pub const MAX_PLANNED_ALBUMS: usize = 200;

/// One of the albums a condition makes ([`plan_albums`]). A Time blocks
/// condition's has the other rules plus that block's date and inclusive
/// "HH:MM" capture time range; an Album per year condition's, plus that year.
#[derive(Clone, Debug, PartialEq)]
pub struct PlannedAlbum {
    pub name: String,
    pub rules: filters::AlbumRules,
    pub photos: i64,
    /// An album with this name exists (an earlier run); it is left alone.
    pub exists: bool,
}

/// How the albums of a Time blocks condition are named.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TimeBlockNames {
    /// `09:00–09:30`
    Time,
    /// `131226 - 09:00–09:30`
    DateTime,
    /// `Race 09:00–09:30`
    NameTime,
    /// `Race 2026-12-13 09:00–09:30`
    NameDateTime,
}

impl TimeBlockNames {
    /// In the order the dialog offers them; the first is the default.
    pub const ALL: [Self; 4] = [
        Self::Time,
        Self::DateTime,
        Self::NameTime,
        Self::NameDateTime,
    ];

    /// The choice as the dialog lists it: an example album name, with
    /// `name` (the album's name, "Name" when not known yet).
    pub fn example(self, name: &str) -> String {
        let name = if name.trim().is_empty() {
            "Name"
        } else {
            name.trim()
        };
        self.name(name, "2026-12-13", "09:00–09:30")
    }

    /// `day` is "YYYY-MM-DD"; `time` is "09:00–09:30".
    fn name(self, name: &str, day: &str, time: &str) -> String {
        let ddmmyy = match (day.get(8..10), day.get(5..7), day.get(2..4)) {
            (Some(dd), Some(mm), Some(yy)) => format!("{dd}{mm}{yy}"),
            _ => day.to_string(),
        };
        let named = |rest: String| {
            if name.is_empty() {
                rest
            } else {
                format!("{name} {rest}")
            }
        };
        match self {
            Self::Time => time.to_string(),
            Self::DateTime => format!("{ddmmyy} - {time}"),
            Self::NameTime => named(time.to_string()),
            Self::NameDateTime => named(format!("{day} {time}")),
        }
    }
}

/// The albums a Time blocks condition makes: one per chosen block and day
/// that has photos matching all of `rules`, in time order. Photos without a
/// capture time are in no block. Each album is an ordinary Smart Album
/// (Capture date = that day, Capture time = that block), so photos imported
/// later join the block they were taken in.
pub fn plan_time_block_albums(
    connection: &Connection,
    name: &str,
    rules: &filters::AlbumRules,
    names: TimeBlockNames,
) -> Result<Vec<PlannedAlbum>> {
    use filters::{Field, Selection};
    let chosen = rules
        .categories
        .get(&Field::TimeBlocks)
        .ok_or_else(|| anyhow::anyhow!("Add a Time blocks condition"))?;
    anyhow::ensure!(
        !rules.categories.contains_key(&Field::CaptureTime),
        "Use Time blocks or Capture time, not both"
    );
    let mut blocks = Vec::new();
    for value in &chosen.values {
        blocks.push(filters::parse_time_block(value)?);
    }
    anyhow::ensure!(!blocks.is_empty(), "Choose at least one time block");
    let (membership, params) = rules.predicate(1);
    let taken = filters::CAPTURED;
    let mut statement = connection.prepare(&format!(
        "SELECT substr({taken},1,10), replace(substr({taken},12,5),'-',':'), COUNT(*)
         FROM photos p JOIN photos mp ON mp.id=p.id LEFT JOIN photo_metadata m ON m.photo_id=p.id
         WHERE p.trashed=0 AND ({membership})
           AND {taken} GLOB '[0-9][0-9][0-9][0-9]-[0-9][0-9]-[0-9][0-9]?[0-2][0-9][-:][0-5][0-9]*'
         GROUP BY 1,2"
    ))?;
    let rows = statement.query_map(rusqlite::params_from_iter(params), |row| {
        Ok((
            row.get::<_, String>(0)?,
            row.get::<_, String>(1)?,
            row.get::<_, i64>(2)?,
        ))
    })?;
    let mut found = std::collections::BTreeMap::<(String, String, String), i64>::new();
    for row in rows {
        let (day, minute, count) = row?;
        if let Some((start, end)) = blocks
            .iter()
            .find(|(start, end)| *start <= minute && minute <= *end)
        {
            *found.entry((day, start.clone(), end.clone())).or_default() += count;
        }
    }
    anyhow::ensure!(
        found.len() <= MAX_PLANNED_ALBUMS,
        "That would make {} albums. Narrow the conditions, for example with a Capture date, to at most {MAX_PLANNED_ALBUMS}.",
        found.len()
    );
    let mut base = rules.clone();
    base.categories.remove(&Field::TimeBlocks);
    let name = name.trim();
    let albums: Vec<PlannedAlbum> = found
        .into_iter()
        .map(|((day, start, end), photos)| {
            // The block's end shown as the next block's start (09:00–09:30).
            let shown_end = chrono::NaiveTime::parse_from_str(&end, "%H:%M")
                .map(|time| {
                    (time + chrono::Duration::minutes(1))
                        .format("%H:%M")
                        .to_string()
                })
                .unwrap_or_else(|_| end.clone());
            let album_name = names.name(name, &day, &format!("{start}–{shown_end}"));
            let mut rules = base.clone();
            rules.categories.insert(
                Field::CaptureDate,
                Selection {
                    values: vec![day],
                    ..Default::default()
                },
            );
            rules.categories.insert(
                Field::CaptureTime,
                Selection {
                    min: Some(start),
                    max: Some(end),
                    ..Default::default()
                },
            );
            PlannedAlbum {
                exists: check_new_album_name(connection, &album_name).is_err(),
                name: album_name,
                rules,
                photos,
            }
        })
        .collect();
    // Album names are unique: blocks on several days need the date.
    let mut seen = std::collections::HashSet::new();
    anyhow::ensure!(
        albums.iter().all(|album| seen.insert(album.name.to_lowercase())),
        "These photos were taken on more than one day. Choose album names with the date, or add a Capture date condition."
    );
    Ok(albums)
}

/// The albums that new rules make instead of one album: one per time block
/// and day, or one per year, month or month of each year. `None` when they
/// make one ordinary album.
pub fn plan_albums(
    connection: &Connection,
    name: &str,
    rules: &filters::AlbumRules,
    names: TimeBlockNames,
) -> Result<Option<Vec<PlannedAlbum>>> {
    use filters::Field;
    let has = |field| rules.categories.contains_key(&field);
    let calendar = has(Field::YearAlbums) || has(Field::MonthAlbums);
    if has(Field::TimeBlocks) {
        anyhow::ensure!(
            !calendar,
            "Time blocks cannot be used with Album per year or Album per month"
        );
        plan_time_block_albums(connection, name, rules, names).map(Some)
    } else if calendar {
        plan_calendar_albums(connection, name, rules).map(Some)
    } else {
        Ok(None)
    }
}

/// One album per chosen year, month, or month of each year that has photos
/// matching all of `rules`, in date order: "Dec 2019", "Photos December",
/// "Photos 2019-12 December". Without a name the date alone names them, with
/// the one month or year the other conditions choose ("2019-12 December").
fn plan_calendar_albums(
    connection: &Connection,
    name: &str,
    rules: &filters::AlbumRules,
) -> Result<Vec<PlannedAlbum>> {
    use filters::{Field, Selection};
    // What makes the albums, and the condition each album is saved with.
    let parts: Vec<(Field, Field)> = [
        (Field::YearAlbums, Field::CaptureYear),
        (Field::MonthAlbums, Field::CaptureMonth),
    ]
    .into_iter()
    .filter(|(each, _)| rules.categories.contains_key(each))
    .collect();
    let mut base = rules.clone();
    for (each, saved) in &parts {
        anyhow::ensure!(
            !rules.categories.contains_key(saved),
            "Use {} or {}, not both",
            each.label(),
            saved.label()
        );
        base.categories.remove(each);
    }
    let fixed = |field| match rules.categories.get(&field) {
        Some(chosen) if name.trim().is_empty() => match chosen.values.as_slice() {
            [only] if only != filters::MISSING => Some(only.clone()),
            _ => None,
        },
        _ => None,
    };
    let (fixed_year, fixed_month) = (fixed(Field::CaptureYear), fixed(Field::CaptureMonth));
    let (membership, params) = rules.predicate(1);
    let columns: Vec<_> = parts.iter().map(|(_, saved)| saved.expression()).collect();
    let mut statement = connection.prepare(&format!(
        "SELECT COUNT(*), {} FROM photos p JOIN photos mp ON mp.id=p.id
         LEFT JOIN photo_metadata m ON m.photo_id=p.id
         WHERE p.trashed=0 AND ({membership}) GROUP BY {} ORDER BY {}",
        columns.join(","),
        if parts.len() == 2 { "2,3" } else { "2" },
        if parts.len() == 2 { "2,3" } else { "2" },
    ))?;
    let found = statement
        .query_map(rusqlite::params_from_iter(params), |row| {
            let values = (0..parts.len())
                .map(|part| row.get::<_, String>(part + 1))
                .collect::<rusqlite::Result<Vec<_>>>()?;
            Ok((values, row.get::<_, i64>(0)?))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    anyhow::ensure!(
        found.len() <= MAX_PLANNED_ALBUMS,
        "That would make {} albums. Choose fewer years or months, to make at most {MAX_PLANNED_ALBUMS}.",
        found.len()
    );
    Ok(found
        .into_iter()
        .map(|(values, photos)| {
            let value = |field, fixed: &Option<String>| {
                let part = parts.iter().position(|(_, saved)| *saved == field);
                part.map(|part| values[part].clone()).or(fixed.clone())
            };
            let year = value(Field::CaptureYear, &fixed_year);
            let month = value(Field::CaptureMonth, &fixed_month);
            let date = match (year, month) {
                (Some(year), Some(month)) => {
                    format!("{year}-{month} {}", Field::CaptureMonth.display(&month))
                }
                (year, month) => year
                    .or(month.map(|month| Field::CaptureMonth.display(&month)))
                    .unwrap_or_default(),
            };
            let album_name = format!("{} {date}", name.trim()).trim().to_owned();
            let mut rules = base.clone();
            for ((_, saved), value) in parts.iter().zip(values) {
                let chosen = Selection {
                    values: vec![value],
                    ..Default::default()
                };
                rules.categories.insert(*saved, chosen);
            }
            PlannedAlbum {
                exists: check_new_album_name(connection, &album_name).is_err(),
                name: album_name,
                rules,
                photos,
            }
        })
        .collect())
}

/// Create the planned albums in one transaction. An album
/// whose name is already taken (an earlier run) is left alone, so running
/// the same condition again adds only new ones. Returns how many were made.
pub fn create_planned_albums(
    connection: &Connection,
    albums: &[PlannedAlbum],
) -> Result<usize> {
    let transaction = write(connection)?;
    let mut created = 0;
    for album in albums {
        if check_new_album_name(&transaction, &album.name).is_err() {
            continue;
        }
        create_smart_album(&transaction, &album.name, &album.rules)?;
        created += 1;
    }
    transaction.commit()?;
    Ok(created)
}

/// The checks a new album name must pass, so a two-step creation can report
/// a bad name before its second step.
pub fn check_new_album_name(connection: &Connection, name: &str) -> Result<()> {
    let name = name.trim();
    if name.is_empty() {
        anyhow::bail!("album name cannot be blank");
    }
    let duplicate = connection
        .query_row(
            "SELECT id FROM albums WHERE name = ?1 COLLATE NOCASE",
            [name],
            |row| row.get::<_, i64>(0),
        )
        .optional()?;
    if duplicate.is_some() {
        anyhow::bail!("an album named ‘{name}’ already exists");
    }
    Ok(())
}

fn insert_album(connection: &Connection, name: &str, rules: Option<String>) -> Result<Album> {
    check_new_album_name(connection, name)?;
    let name = name.trim();
    connection.execute(
        "INSERT INTO albums(name, created_at, rules)
         VALUES (?1, CAST(strftime('%s', 'now') AS INTEGER), ?2)",
        params![name, rules],
    )?;
    let id = connection.last_insert_rowid();
    Ok(Album {
        id,
        name: name.to_string(),
        created_at: connection.query_row(
            "SELECT created_at FROM albums WHERE id = ?1",
            [id],
            |row| row.get(0),
        )?,
        photo_count: 0,
        cover_frame: None,
        cover_photo_id: None,
        rules,
        system: None,
    })
}

/// A Smart Album's saved rules; `None` for a manual album.
pub fn album_rules(connection: &Connection, album_id: i64) -> Result<Option<filters::AlbumRules>> {
    let json = connection
        .query_row("SELECT rules FROM albums WHERE id = ?1", [album_id], |row| {
            row.get::<_, Option<String>>(0)
        })
        .optional()?
        .ok_or_else(|| anyhow::anyhow!("album no longer exists"))?;
    json.map(|json| filters::AlbumRules::parse(&json)).transpose()
}

/// Replace a Smart Album's rules. The album keeps its id, name, cover and
/// presentation settings; a manual album cannot gain rules.
pub fn set_album_rules(
    connection: &Connection,
    album_id: i64,
    rules: &filters::AlbumRules,
) -> Result<()> {
    rules.validate()?;
    let updated = connection.execute(
        "UPDATE albums SET rules = ?1 WHERE id = ?2 AND rules IS NOT NULL",
        params![rules.to_json()?, album_id],
    )?;
    if updated == 0 {
        anyhow::bail!("Smart Album no longer exists");
    }
    Ok(())
}

fn ensure_manual_album(connection: &Connection, album_id: i64) -> Result<()> {
    let smart = connection
        .query_row(
            "SELECT rules IS NOT NULL FROM albums WHERE id = ?1",
            [album_id],
            |row| row.get::<_, bool>(0),
        )
        .optional()?;
    match smart {
        None => anyhow::bail!("album no longer exists"),
        Some(true) => anyhow::bail!("a Smart Album chooses its photos from its rules"),
        Some(false) => Ok(()),
    }
}

/// Photos in an album, newest first, at most `limit` (`-1` for all). Uses the
/// album's membership, so Smart Albums work for every album consumer.
pub fn album_photos_page(connection: &Connection, album_id: i64, limit: i64) -> Result<Vec<Photo>> {
    let (membership, args) = album_membership(connection, album_id, 2)?;
    let mut statement = connection.prepare(&format!(
        "SELECT p.id,p.path,p.folder_id,p.taken_at,p.camera,CAST(p.aperture AS REAL),p.width,p.height,p.size_bytes,p.mtime,p.added_at,p.rotation,p.edit_recipe,p.favorite,p.rating,p.trashed,f.path,p.lens,p.shutter_speed,p.iso,p.focal_length,p.exposure_bias
         FROM photos p LEFT JOIN folders f ON f.id = p.folder_id
         WHERE p.trashed = 0 AND ({membership})
         ORDER BY p.taken_at IS NULL, p.taken_at DESC, p.path COLLATE NOCASE
         LIMIT ?1"
    ))?;
    let mut values: Vec<rusqlite::types::Value> = vec![limit.into()];
    values.extend(args);
    let rows = statement.query_map(rusqlite::params_from_iter(values), photo_from_row)?;
    Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
}

/// Rename an album while retaining the same validation as album creation.
pub fn rename_album(connection: &Connection, album_id: i64, name: &str) -> Result<()> {
    let name = name.trim();
    if name.is_empty() {
        anyhow::bail!("album name cannot be blank");
    }
    ensure_user_album(connection, album_id)?;
    let updated = connection.execute(
        "UPDATE albums SET name = ?1 WHERE id = ?2",
        params![name, album_id],
    )?;
    if updated == 0 {
        anyhow::bail!("album no longer exists");
    }
    Ok(())
}

pub fn set_album_cover_frame(
    connection: &Connection,
    album_id: i64,
    cover_frame: &str,
) -> Result<()> {
    connection.execute(
        "UPDATE albums SET cover_frame = ?1 WHERE id = ?2",
        params![cover_frame, album_id],
    )?;
    Ok(())
}

/// Drop an album's own frame so it follows the page's automatic assignment
/// again.
pub fn clear_album_cover_frame(connection: &Connection, album_id: i64) -> Result<()> {
    connection.execute(
        "UPDATE albums SET cover_frame = NULL WHERE id = ?1",
        [album_id],
    )?;
    Ok(())
}

/// Drop every album's own frame, returning the number that had one.
pub fn clear_all_album_cover_frames(connection: &Connection) -> Result<usize> {
    Ok(connection.execute(
        "UPDATE albums SET cover_frame = NULL WHERE cover_frame IS NOT NULL",
        [],
    )?)
}

/// Choose the photo the album shows on its card.
pub fn set_album_cover_photo(connection: &Connection, album_id: i64, photo_id: i64) -> Result<()> {
    connection.execute(
        "UPDATE albums SET cover_photo_id = ?1 WHERE id = ?2",
        params![photo_id, album_id],
    )?;
    Ok(())
}

/// Drop one album's chosen cover photo so it goes back to the automatic pick.
pub fn clear_album_cover_photo(connection: &Connection, album_id: i64) -> Result<()> {
    connection.execute(
        "UPDATE albums SET cover_photo_id = NULL WHERE id = ?1",
        [album_id],
    )?;
    Ok(())
}

/// Drop every album's chosen cover photo, returning the number that had one.
pub fn clear_all_album_cover_photos(connection: &Connection) -> Result<usize> {
    Ok(connection.execute(
        "UPDATE albums SET cover_photo_id = NULL WHERE cover_photo_id IS NOT NULL",
        [],
    )?)
}

/// System albums (Library Hero) belong to PIC: never renamed or deleted.
fn ensure_user_album(connection: &Connection, album_id: i64) -> Result<()> {
    let system = connection
        .query_row("SELECT system FROM albums WHERE id = ?1", [album_id], |row| {
            row.get::<_, Option<String>>(0)
        })
        .optional()?
        .flatten();
    if system.is_some() {
        anyhow::bail!("this album belongs to PIC and cannot be renamed or deleted");
    }
    Ok(())
}

pub fn delete_album(connection: &Connection, album_id: i64) -> Result<()> {
    ensure_user_album(connection, album_id)?;
    connection.execute("DELETE FROM albums WHERE id = ?1", [album_id])?;
    Ok(())
}

/// Delete several albums in one transaction: all or none. PIC's own albums
/// refuse, as with [`delete_album`]. Photos are never touched.
pub fn delete_albums(connection: &Connection, album_ids: &[i64]) -> Result<usize> {
    let transaction = write(connection)?;
    let mut deleted = 0;
    for album_id in album_ids {
        ensure_user_album(&transaction, *album_id)?;
        deleted += transaction.execute("DELETE FROM albums WHERE id = ?1", [album_id])?;
    }
    transaction.commit()?;
    Ok(deleted)
}

pub fn add_photos_to_album(
    connection: &Connection,
    album_id: i64,
    photo_ids: &[i64],
) -> Result<usize> {
    ensure_manual_album(connection, album_id)?;
    let transaction = write(connection)?;
    let mut added = 0;
    for photo_id in photo_ids {
        added += transaction.execute(
            "INSERT OR IGNORE INTO album_photos(album_id, photo_id) VALUES (?1, ?2)",
            params![album_id, photo_id],
        )?;
    }
    transaction.commit()?;
    Ok(added)
}

pub fn remove_photos_from_album(
    connection: &Connection,
    album_id: i64,
    photo_ids: &[i64],
) -> Result<usize> {
    ensure_manual_album(connection, album_id)?;
    let transaction = write(connection)?;
    let mut removed = 0;
    for photo_id in photo_ids {
        removed += transaction.execute(
            "DELETE FROM album_photos WHERE album_id = ?1 AND photo_id = ?2",
            params![album_id, photo_id],
        )?;
    }
    transaction.commit()?;
    Ok(removed)
}
