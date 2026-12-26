// Album sets: the Smart Albums one rule made together (Album per year, Album
// per month, Time blocks). `album_sets` keeps the rule as it was entered and
// `albums.set_id` says which albums it made, so the rule can be edited for
// all of them. Each album still has its own plain rules, which every other
// query and earlier PIC versions read.

/// A rule that makes several albums, as entered in the rules dialog.
#[derive(Clone, Debug, PartialEq)]
pub struct AlbumSet {
    pub name: String,
    pub rules: filters::AlbumRules,
    pub names: TimeBlockNames,
}

/// A saved set and the albums it has now.
pub struct SavedAlbumSet {
    /// `None`: made before sets were saved, recognised by [`recognised_set`].
    id: Option<i64>,
    pub set: AlbumSet,
    pub albums: Vec<Album>,
    /// Albums deleted since, as the conditions that told them apart.
    deleted: Vec<filters::AlbumRules>,
}

/// An album of a set as an edited rule leaves it. Its id and cover stay.
#[derive(Debug)]
pub struct KeptAlbum {
    id: i64,
    pub name: String,
    rules: filters::AlbumRules,
}

/// What an edited rule does to its set's albums.
#[derive(Debug)]
pub struct AlbumSetChange {
    pub keep: Vec<KeptAlbum>,
    pub add: Vec<PlannedAlbum>,
    /// Albums whose year, month or time block is no longer chosen.
    pub remove: Vec<(i64, String)>,
    /// Albums deleted by hand whose year, month or block is still chosen:
    /// they are not made again.
    deleted: Vec<filters::AlbumRules>,
}

/// Albums one creation made are stored within a moment of each other.
const MADE_TOGETHER_SECS: i64 = 5;

/// The conditions the albums of `rules` are told apart by.
fn telling_fields(rules: &filters::AlbumRules) -> Vec<filters::Field> {
    use filters::Field;
    let has = |field| rules.categories.contains_key(&field);
    let mut fields = Vec::new();
    if has(Field::YearAlbums) {
        fields.push(Field::CaptureYear);
    }
    if has(Field::MonthAlbums) {
        fields.push(Field::CaptureMonth);
    }
    if has(Field::TimeBlocks) {
        fields.extend([Field::CaptureDate, Field::CaptureTime]);
    }
    fields
}

/// The part of `album`'s rules that tells it apart from its set's others.
fn told_part(fields: &[filters::Field], album: &filters::AlbumRules) -> filters::AlbumRules {
    let mut part = filters::AlbumRules::default();
    for field in fields {
        if let Some(selection) = album.categories.get(field) {
            part.categories.insert(*field, selection.clone());
        }
    }
    part
}

/// Before an album is deleted: its set, if any, remembers it.
fn remember_deleted(connection: &Connection, album_id: i64) -> Result<()> {
    let found = connection
        .query_row(
            "SELECT s.id,s.rules,s.deleted,a.rules FROM albums a
             JOIN album_sets s ON s.id=a.set_id WHERE a.id=?1 AND a.rules IS NOT NULL",
            [album_id],
            |row| {
                Ok((
                    row.get::<_, i64>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, String>(3)?,
                ))
            },
        )
        .optional()?;
    let Some((set, rules, deleted, album)) = found else {
        return Ok(());
    };
    // Unreadable rules must not keep an album from being deleted.
    let (Ok(rules), Ok(album)) = (
        filters::AlbumRules::parse(&rules),
        filters::AlbumRules::parse(&album),
    ) else {
        return Ok(());
    };
    let mut deleted = deleted_albums(&deleted);
    deleted.push(told_part(&telling_fields(&rules), &album));
    connection.execute(
        "UPDATE album_sets SET deleted=?2 WHERE id=?1",
        params![set, serde_json::to_string(&deleted)?],
    )?;
    Ok(())
}

fn deleted_albums(json: &str) -> Vec<filters::AlbumRules> {
    serde_json::from_str(json).unwrap_or_default()
}

/// A rule goes with its last album.
fn drop_empty_album_sets(connection: &Connection) -> Result<()> {
    connection.execute(
        "DELETE FROM album_sets
         WHERE id NOT IN (SELECT set_id FROM albums WHERE set_id IS NOT NULL)",
        [],
    )?;
    Ok(())
}

/// The one value an album's rules choose for `field`.
fn only_value(rules: &filters::AlbumRules, field: filters::Field) -> Option<&str> {
    match rules.categories.get(&field)?.values.as_slice() {
        [value] if value != filters::MISSING => Some(value),
        _ => None,
    }
}

/// The inclusive "HH:MM" start and end of a time block's album.
fn block_times(rules: &filters::AlbumRules) -> Option<(&str, &str)> {
    let time = rules.categories.get(&filters::Field::CaptureTime)?;
    Some((time.min.as_deref()?, time.max.as_deref()?))
}

/// The name `set` gives the album saved with `album` rules: "Dec 2019",
/// "Photos December", "Photos 2019-12 December", or a time block's. Without
/// a name the date alone names it, with the one month or year the other
/// conditions choose ("2019-12 December").
fn planned_name(set: &AlbumSet, album: &filters::AlbumRules) -> String {
    use filters::Field;
    let name = set.name.trim();
    let has = |field| set.rules.categories.contains_key(&field);
    if has(Field::TimeBlocks) {
        let day = only_value(album, Field::CaptureDate).unwrap_or_default();
        let (start, end) = block_times(album).unwrap_or_default();
        // The block's end shown as the next block's start (09:00-09:30).
        let shown_end = chrono::NaiveTime::parse_from_str(end, "%H:%M")
            .map(|time| {
                (time + chrono::Duration::minutes(1))
                    .format("%H:%M")
                    .to_string()
            })
            .unwrap_or_else(|_| end.to_owned());
        return set
            .names
            .name(name, day, &format!("{start}\u{2013}{shown_end}"));
    }
    let calendar = has(Field::YearAlbums) || has(Field::MonthAlbums);
    let shown = |each, field| {
        (has(each) || (calendar && name.is_empty()))
            .then(|| only_value(album, field))
            .flatten()
    };
    let date = calendar_date(
        shown(Field::YearAlbums, Field::CaptureYear),
        shown(Field::MonthAlbums, Field::CaptureMonth),
    );
    format!("{name} {date}").trim().to_owned()
}

fn calendar_date(year: Option<&str>, month: Option<&str>) -> String {
    let month_name = |month| filters::Field::CaptureMonth.display(month);
    match (year, month) {
        (Some(year), Some(month)) => format!("{year}-{month} {}", month_name(month)),
        (Some(year), None) => year.to_owned(),
        (None, Some(month)) => month_name(month),
        (None, None) => String::new(),
    }
}

/// Whether `rules` still choose this album's year, month or time block.
fn still_chosen(rules: &filters::AlbumRules, album: &filters::AlbumRules) -> bool {
    use filters::Field;
    let among = |each, value: Option<String>| match rules.categories.get(&each) {
        Some(chosen) => value.is_some_and(|value| chosen.values.contains(&value)),
        None => true,
    };
    let one = |field| only_value(album, field).map(str::to_owned);
    let block = block_times(album).map(|(start, end)| format!("{start}-{end}"));
    among(Field::YearAlbums, one(Field::CaptureYear))
        && among(Field::MonthAlbums, one(Field::CaptureMonth))
        && among(Field::TimeBlocks, block)
}

/// `rules` without the conditions that make several albums.
fn shared_rules(rules: &filters::AlbumRules) -> filters::AlbumRules {
    let mut shared = rules.clone();
    shared.categories.retain(|field, _| !field.makes_albums());
    shared
}

/// The set an album belongs to; `None` for an album made on its own.
pub fn saved_album_set(connection: &Connection, album_id: i64) -> Result<Option<SavedAlbumSet>> {
    let set_id = connection
        .query_row("SELECT set_id FROM albums WHERE id=?1", [album_id], |row| {
            row.get::<_, Option<i64>>(0)
        })
        .optional()?
        .flatten();
    let Some(id) = set_id else {
        return recognised_set(connection, album_id);
    };
    let Some((name, rules, names, deleted)) = connection
        .query_row(
            "SELECT name,rules,names,deleted FROM album_sets WHERE id=?1",
            [id],
            |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, usize>(2)?,
                    row.get::<_, String>(3)?,
                ))
            },
        )
        .optional()?
    else {
        return Ok(None);
    };
    let ids = connection
        .prepare("SELECT id FROM albums WHERE set_id=?1")?
        .query_map([id], |row| row.get::<_, i64>(0))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let mut albums = album_list(connection, None)?;
    albums.retain(|album| ids.contains(&album.id));
    let mut rules = filters::AlbumRules::parse(&rules)?;
    // A year, month or block whose albums were all deleted since is no
    // longer chosen, so editing the rule does not bring them back.
    let members: Vec<_> = albums.iter().filter_map(album_own_rules).collect();
    for each in [
        filters::Field::YearAlbums,
        filters::Field::MonthAlbums,
        filters::Field::TimeBlocks,
    ] {
        if let Some(chosen) = rules.categories.get_mut(&each) {
            chosen.values.retain(|value| {
                let mut one = filters::AlbumRules::default();
                one.categories.insert(
                    each,
                    filters::Selection {
                        values: vec![value.clone()],
                        ..Default::default()
                    },
                );
                members.iter().any(|album| still_chosen(&one, album))
            });
        }
    }
    let names = TimeBlockNames::ALL
        .get(names)
        .copied()
        .unwrap_or(TimeBlockNames::Time);
    Ok(Some(SavedAlbumSet {
        id: Some(id),
        set: AlbumSet { name, rules, names },
        albums,
        deleted: deleted_albums(&deleted),
    }))
}

fn album_own_rules(album: &Album) -> Option<filters::AlbumRules> {
    filters::AlbumRules::parse(album.rules.as_deref()?).ok()
}

/// Yearly and monthly albums made before sets were saved: stored together,
/// named alike ("Dec 2019", "Dec 2020") and with the same other conditions.
fn recognised_set(connection: &Connection, album_id: i64) -> Result<Option<SavedAlbumSet>> {
    use filters::{Field, Selection};
    let loose = connection
        .prepare("SELECT id FROM albums WHERE set_id IS NULL AND rules IS NOT NULL")?
        .query_map([], |row| row.get::<_, i64>(0))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let albums: Vec<(Album, filters::AlbumRules)> = album_list(connection, None)?
        .into_iter()
        .filter(|album| loose.contains(&album.id))
        .filter_map(|album| album_own_rules(&album).map(|rules| (album, rules)))
        .collect();
    let Some((opened, rules)) = albums.iter().find(|(album, _)| album.id == album_id) else {
        return Ok(None);
    };
    let (year, month) = (Field::CaptureYear, Field::CaptureMonth);
    for fields in [
        vec![(Field::YearAlbums, year), (Field::MonthAlbums, month)],
        vec![(Field::YearAlbums, year)],
        vec![(Field::MonthAlbums, month)],
    ] {
        // The name before the date, and the other conditions.
        let parts = |album: &Album, rules: &filters::AlbumRules| {
            let value = |field| {
                let used = fields.iter().any(|(_, saved)| *saved == field);
                used.then(|| only_value(rules, field)).flatten()
            };
            let (year, month) = (value(year), value(month));
            if [year, month].iter().flatten().count() != fields.len() {
                return None;
            }
            let name = album.name.strip_suffix(&calendar_date(year, month))?;
            if !name.is_empty() && !name.ends_with(' ') {
                return None;
            }
            let mut others = rules.clone();
            for (_, saved) in &fields {
                others.categories.remove(saved);
            }
            Some((name.trim().to_owned(), others))
        };
        let Some(alike) = parts(opened, rules) else {
            continue;
        };
        let members: Vec<_> = albums
            .iter()
            .filter(|(album, rules)| {
                (album.created_at - opened.created_at).abs() <= MADE_TOGETHER_SECS
                    && parts(album, rules).as_ref() == Some(&alike)
            })
            .collect();
        if members.len() < 2 {
            continue;
        }
        let (name, mut rules) = alike;
        for (each, saved) in &fields {
            let values: std::collections::BTreeSet<_> = members
                .iter()
                .filter_map(|(_, rules)| only_value(rules, *saved).map(str::to_owned))
                .collect();
            let chosen = Selection {
                values: values.into_iter().collect(),
                ..Default::default()
            };
            rules.categories.insert(*each, chosen);
        }
        return Ok(Some(SavedAlbumSet {
            id: None,
            set: AlbumSet {
                name,
                rules,
                names: TimeBlockNames::Time,
            },
            albums: members
                .into_iter()
                .map(|(album, _)| album.clone())
                .collect(),
            deleted: Vec::new(),
        }));
    }
    Ok(None)
}

/// What changing `saved`'s rule to `new` does. An album stays while its year,
/// month or block is still chosen, even without matching photos. An album
/// renamed by hand keeps its name, and one deleted by hand is made again only
/// when it is newly chosen.
pub fn plan_album_set_change(
    connection: &Connection,
    saved: &SavedAlbumSet,
    new: &AlbumSet,
) -> Result<AlbumSetChange> {
    new.rules.validate()?;
    let mut planned = match plan_albums(connection, &new.name, &new.rules, new.names)? {
        Some(planned) => planned,
        // No longer one for each: a single album is left.
        None => vec![PlannedAlbum {
            name: new.name.trim().to_owned(),
            rules: new.rules.clone(),
            photos: 0,
            exists: false,
        }],
    };
    let fields = telling_fields(&new.rules);
    let told_by = |rules: &filters::AlbumRules| -> Vec<_> {
        let chosen = fields.iter().map(|field| rules.categories.get(field));
        chosen.map(|selection| selection.cloned()).collect()
    };
    let mut change = AlbumSetChange {
        keep: Vec::new(),
        add: Vec::new(),
        remove: Vec::new(),
        deleted: Vec::new(),
    };
    for album in &saved.albums {
        let own = album_own_rules(album);
        let mut kept = None;
        if let Some(own) = &own {
            let told = told_by(own);
            if let Some(index) = planned.iter().position(|plan| told_by(&plan.rules) == told) {
                let plan = planned.remove(index);
                kept = Some((plan.name, plan.rules));
            } else if !fields.is_empty() && still_chosen(&new.rules, own) {
                let mut rules = shared_rules(&new.rules);
                for (field, selection) in fields.iter().zip(told) {
                    rules
                        .categories
                        .extend(selection.map(|selection| (*field, selection)));
                }
                kept = Some((planned_name(new, &rules), rules));
            }
        }
        let Some((name, rules)) = kept else {
            change.remove.push((album.id, album.name.clone()));
            continue;
        };
        let by_hand = own.is_some_and(|own| planned_name(&saved.set, &own) != album.name);
        change.keep.push(KeptAlbum {
            id: album.id,
            name: if by_hand { album.name.clone() } else { name },
            rules,
        });
    }
    if fields == telling_fields(&saved.set.rules) {
        let chosen_before = |album: &_| still_chosen(&saved.set.rules, album);
        change.deleted = saved.deleted.clone();
        change
            .deleted
            .retain(|album| chosen_before(album) && still_chosen(&new.rules, album));
        planned.retain(|plan| {
            let part = told_part(&fields, &plan.rules);
            // A recognised set kept no list: what it chooses but does not
            // have was deleted.
            if saved.id.is_none() && chosen_before(&part) && !change.deleted.contains(&part) {
                change.deleted.push(part.clone());
            }
            !change.deleted.contains(&part)
        });
    }
    change.add = planned;
    anyhow::ensure!(
        !change.keep.is_empty() || !change.add.is_empty(),
        "No photos match, so no album would be left"
    );
    // Names must stay unique, among these albums and against all others.
    let mut names = std::collections::HashSet::new();
    let own: Vec<_> = saved
        .albums
        .iter()
        .map(|album| album.name.to_lowercase())
        .collect();
    for name in change
        .keep
        .iter()
        .map(|album| &album.name)
        .chain(change.add.iter().map(|album| &album.name))
    {
        let key = name.to_lowercase();
        if !own.contains(&key) {
            check_new_album_name(connection, name)?;
        }
        anyhow::ensure!(names.insert(key), "Two albums would be named ‘{name}’");
    }
    Ok(change)
}

/// Save an edited rule and change its albums, all or nothing.
pub fn change_album_set(
    connection: &Connection,
    saved: &SavedAlbumSet,
    new: &AlbumSet,
) -> Result<()> {
    let change = plan_album_set_change(connection, saved, new)?;
    let transaction = write(connection)?;
    // One album is left without a "one for each" condition: no set.
    let set_id = if telling_fields(&new.rules).is_empty() {
        None
    } else {
        Some(store_album_set(&transaction, saved.id, new, &change.deleted)?)
    };
    for (id, _) in &change.remove {
        transaction.execute("DELETE FROM albums WHERE id=?1", [id])?;
    }
    // Names may move from one album to another: free them all first.
    for album in &change.keep {
        transaction.execute("UPDATE albums SET name=char(1)||id WHERE id=?1", [album.id])?;
    }
    for album in &change.keep {
        transaction.execute(
            "UPDATE albums SET name=?2,rules=?3,set_id=?4 WHERE id=?1",
            params![album.id, album.name, album.rules.to_json()?, set_id],
        )?;
    }
    for album in &change.add {
        let made = create_smart_album(&transaction, &album.name, &album.rules)?;
        transaction.execute(
            "UPDATE albums SET set_id=?2 WHERE id=?1",
            params![made.id, set_id],
        )?;
    }
    drop_empty_album_sets(&transaction)?;
    transaction.commit()?;
    Ok(())
}

fn store_album_set(
    connection: &Connection,
    id: Option<i64>,
    set: &AlbumSet,
    deleted: &[filters::AlbumRules],
) -> Result<i64> {
    let names = TimeBlockNames::ALL
        .iter()
        .position(|names| *names == set.names);
    connection.execute(
        "INSERT INTO album_sets(id,name,rules,names,deleted) VALUES (?1,?2,?3,?4,?5)
         ON CONFLICT(id) DO UPDATE SET name=excluded.name,rules=excluded.rules,
            names=excluded.names,deleted=excluded.deleted",
        params![
            id,
            set.name.trim(),
            set.rules.to_json()?,
            names.unwrap_or(0) as i64,
            serde_json::to_string(deleted)?
        ],
    )?;
    Ok(id.unwrap_or_else(|| connection.last_insert_rowid()))
}

/// Create the albums `set` plans in one transaction. An album whose name is
/// already taken (an earlier run) is left alone, so running the same rule
/// again adds only new ones, to that run's set. Returns how many were made.
pub fn create_planned_albums(
    connection: &Connection,
    set: &AlbumSet,
    albums: &[PlannedAlbum],
) -> Result<usize> {
    let mut earlier = None;
    for album in albums.iter().filter(|album| album.exists) {
        let id = connection
            .query_row(
                "SELECT id FROM albums WHERE name=?1 COLLATE NOCASE",
                [&album.name],
                |row| row.get::<_, i64>(0),
            )
            .optional()?;
        let found = match id {
            Some(id) => saved_album_set(connection, id)?,
            None => None,
        };
        earlier = found.filter(|found| {
            shared_rules(&found.set.rules) == shared_rules(&set.rules)
                && telling_fields(&found.set.rules) == telling_fields(&set.rules)
        });
        if earlier.is_some() {
            break;
        }
    }
    let mut set = set.clone();
    if let Some(earlier) = &earlier {
        for (field, chosen) in &earlier.set.rules.categories {
            let Some(now) = set.rules.categories.get_mut(field) else {
                continue;
            };
            if field.makes_albums() {
                now.values.extend(chosen.values.iter().cloned());
                now.values.sort();
                now.values.dedup();
            }
        }
    }
    let transaction = write(connection)?;
    let mut made = Vec::new();
    let fields = telling_fields(&set.rules);
    let mut deleted = earlier.as_ref().map_or_else(Vec::new, |set| set.deleted.clone());
    for album in albums {
        if check_new_album_name(&transaction, &album.name).is_err() {
            continue;
        }
        made.push(create_smart_album(&transaction, &album.name, &album.rules)?.id);
        let part = told_part(&fields, &album.rules);
        deleted.retain(|gone| *gone != part);
    }
    if !made.is_empty() {
        let id = store_album_set(
            &transaction,
            earlier.as_ref().and_then(|set| set.id),
            &set,
            &deleted,
        )?;
        let members = earlier
            .iter()
            .flat_map(|set| &set.albums)
            .map(|album| album.id);
        for album_id in made.iter().copied().chain(members) {
            transaction.execute(
                "UPDATE albums SET set_id=?2 WHERE id=?1",
                params![album_id, id],
            )?;
        }
    }
    transaction.commit()?;
    Ok(made.len())
}
