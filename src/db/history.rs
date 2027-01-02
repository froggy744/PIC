/// Record a committed operation inside the caller's transaction. A batch reuses
/// its event ID across chunks, including when an intervening chunk fails.
fn record_edit(
    connection: &Connection,
    photo_id: i64,
    action: &str,
    event_id: Option<i64>,
) -> Result<i64> {
    let now = chrono::Utc::now().timestamp_millis();
    let event_id = match event_id {
        Some(id) => {
            let stored: String = connection.query_row(
                "SELECT action FROM editing_events WHERE id = ?1",
                [id],
                |row| row.get(0),
            )?;
            anyhow::ensure!(stored == action, "History operation does not match batch");
            id
        }
        None => {
            connection.execute(
                "INSERT INTO editing_events(action,edited_at) VALUES (?1,?2)",
                params![action, now],
            )?;
            connection.last_insert_rowid()
        }
    };
    connection.execute(
        "INSERT OR IGNORE INTO editing_event_items(event_id,photo_id) VALUES (?1,?2)",
        params![event_id, photo_id],
    )?;
    connection.execute(
        "INSERT INTO recently_edited(photo_id,event_id,edited_at) VALUES (?1,?2,?3)
         ON CONFLICT(photo_id) DO UPDATE SET event_id=excluded.event_id,edited_at=excluded.edited_at",
        params![photo_id,event_id,now],
    )?;
    Ok(event_id)
}

pub fn commit_edit_recipes(
    connection: &Connection,
    updates: &[(i64, String)],
    action: &str,
    event_id: Option<i64>,
) -> Result<Option<i64>> {
    let transaction = write(connection)?;
    let mut event = event_id;
    for (id, recipe) in updates {
        let changed = transaction.execute(
            "UPDATE photos SET edit_recipe=?1 WHERE id=?2 AND edit_recipe != ?1 AND trashed=0",
            params![recipe, id],
        )?;
        if changed == 0 {
            continue;
        }
        // A photo back to no edits has nothing left to show in History. A
        // collage keeps its entry: the collage itself is the edit.
        if recipe.is_empty() && collage_project(&transaction, *id)?.is_none() {
            forget_edit_history(&transaction, *id, event)?;
        } else {
            event = Some(record_edit(&transaction, *id, action, event)?);
        }
    }
    transaction.commit()?;
    Ok(event)
}

/// Drop one photo from the edit timeline, and any event left with no photos.
/// `keep_event` is the caller's running batch event, which must survive.
fn forget_edit_history(
    connection: &Connection,
    photo_id: i64,
    keep_event: Option<i64>,
) -> Result<()> {
    let events = connection
        .prepare(
            "SELECT event_id FROM editing_event_items WHERE photo_id=?1
             UNION SELECT event_id FROM recently_edited WHERE photo_id=?1",
        )?
        .query_map([photo_id], |row| row.get::<_, i64>(0))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    connection.execute("DELETE FROM recently_edited WHERE photo_id=?1", [photo_id])?;
    connection.execute(
        "DELETE FROM editing_event_items WHERE photo_id=?1",
        [photo_id],
    )?;
    for event_id in events {
        if Some(event_id) == keep_event {
            continue;
        }
        connection.execute(
            "DELETE FROM editing_events WHERE id=?1
             AND NOT EXISTS (SELECT 1 FROM editing_event_items WHERE event_id=?1)
             AND NOT EXISTS (SELECT 1 FROM recently_edited WHERE event_id=?1)",
            [event_id],
        )?;
    }
    Ok(())
}

#[cfg(test)]
pub fn history_photos(connection: &Connection) -> Result<Vec<Photo>> {
    history_photos_limited(connection, -1)
}

pub fn history_photos_limited(connection: &Connection, limit: i64) -> Result<Vec<Photo>> {
    history_photos_in_scope(
        connection,
        limit,
        &BrowseScope {
            destination: Destination::History,
            ..BrowseScope::default()
        },
    )
}

/// Remove the edit timeline while preserving photos, edit recipes, and collage projects.
pub fn clear_edit_history(connection: &Connection) -> Result<()> {
    let transaction = write(connection)?;
    transaction.execute("DELETE FROM recently_edited", [])?;
    transaction.execute("DELETE FROM editing_events", [])?;
    transaction.execute("UPDATE collage_drafts SET history_at=NULL", [])?;
    transaction.commit()?;
    Ok(())
}

/// The History destination of `browse_photos_limited`: edit history order,
/// with captions, narrowed by `scope` (its search, rating and filters).
pub(crate) fn history_photos_in_scope(
    connection: &Connection,
    limit: i64,
    scope: &BrowseScope,
) -> Result<Vec<Photo>> {
    let mut values = vec![rusqlite::types::Value::Integer(limit)];
    let predicate = scope.predicate(connection, &mut values)?;
    let mut statement = connection.prepare(&format!(
        "SELECT p.id,p.path,p.folder_id,p.taken_at,p.camera,CAST(p.aperture AS REAL),p.width,p.height,p.size_bytes,p.mtime,p.added_at,p.rotation,p.edit_recipe,p.favorite,p.rating,p.trashed,f.path,p.lens,p.shutter_speed,p.iso,p.focal_length,p.exposure_bias,p.clip_ms,
                h.edited_at, c.photo_id IS NOT NULL
         FROM recently_edited h JOIN photos p ON p.id=h.photo_id
         LEFT JOIN folders f ON f.id=p.folder_id
         LEFT JOIN collage_projects c ON c.photo_id=p.id
         WHERE p.trashed=0 AND ({predicate}) ORDER BY h.edited_at DESC,h.event_id DESC,p.id DESC LIMIT ?1",
    ))?;
    let rows = statement.query_map(rusqlite::params_from_iter(values), |row| {
        let mut photo = photo_from_row(row)?;
        let timestamp: i64 = row.get(23)?;
        photo.edited_at = timestamp;
        let kind = if row.get::<_, bool>(24)? {
            "Collage"
        } else {
            "Photo"
        };
        let date = chrono::DateTime::from_timestamp_millis(timestamp)
            .map(|date| {
                date.with_timezone(&chrono::Local)
                    .format("%Y-%m-%d %H:%M:%S")
                    .to_string()
            })
            .unwrap_or_default();
        photo.history_caption = Some(format!("{kind} · {date}"));
        Ok(photo)
    })?;
    Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
}

pub fn collage_project(connection: &Connection, photo_id: i64) -> Result<Option<String>> {
    Ok(connection
        .query_row(
            "SELECT draft FROM collage_projects WHERE photo_id=?1",
            [photo_id],
            |row| row.get(0),
        )
        .optional()?)
}

/// An export is a library item, but its editable project is stored separately
/// from the rendered image. Re-saving keeps the same identity and History tile.
pub fn save_collage_project(
    connection: &Connection,
    photo_id: Option<i64>,
    path: &Path,
    metadata: &PhotoMetadata,
    draft: &str,
) -> Result<i64> {
    save_collage_project_inner(connection, photo_id, path, metadata, draft, false)
}

/// Replace a library photo with a collage after the user confirmed that
/// destination in the system Save picker.
pub fn replace_photo_with_collage(
    connection: &Connection,
    photo_id: i64,
    path: &Path,
    metadata: &PhotoMetadata,
    draft: &str,
) -> Result<i64> {
    save_collage_project_inner(connection, Some(photo_id), path, metadata, draft, true)
}

fn save_collage_project_inner(
    connection: &Connection,
    photo_id: Option<i64>,
    path: &Path,
    metadata: &PhotoMetadata,
    draft: &str,
    replace_photo: bool,
) -> Result<i64> {
    let mut saved_draft: serde_json::Value = serde_json::from_str(draft)?;
    anyhow::ensure!(saved_draft.is_object(), "Invalid collage project JSON");
    let transaction = write(connection)?;
    let previous = photo_id
        .map(|id| collage_project(&transaction, id))
        .transpose()?
        .flatten();
    anyhow::ensure!(
        photo_id.is_none() || previous.is_some() || replace_photo,
        "Saved collage no longer exists in the library"
    );
    let id = if let Some(id) = photo_id {
        transaction.execute(
            "UPDATE photos SET path=?1,width=?2,height=?3,mtime=?4,size_bytes=?5,
                taken_at=NULL,camera=NULL,aperture=NULL,lens=NULL,shutter_speed=NULL,
                iso=NULL,focal_length=NULL,exposure_bias=NULL,rotation=0,edit_recipe=''
             WHERE id=?6",
            params![
                path.to_string_lossy(),
                metadata.width,
                metadata.height,
                metadata.mtime,
                metadata.size_bytes,
                id
            ],
        )?;
        id
    } else {
        transaction.execute(
            "INSERT INTO photos(path,width,height,mtime,size_bytes,added_at) VALUES (?1,?2,?3,?4,?5,?6)",
            params![path.to_string_lossy(),metadata.width,metadata.height,metadata.mtime,metadata.size_bytes,chrono::Utc::now().timestamp()],
        )?;
        transaction.last_insert_rowid()
    };
    transaction.execute("INSERT INTO collage_projects(photo_id,draft,updated_at) VALUES (?1,?2,?3) ON CONFLICT(photo_id) DO UPDATE SET draft=excluded.draft,updated_at=excluded.updated_at", params![id,draft,chrono::Utc::now().timestamp_millis()])?;
    if previous.as_deref() != Some(draft) {
        record_edit(
            &transaction,
            id,
            if previous.is_some() {
                "collage_saved"
            } else {
                "collage_created"
            },
            None,
        )?;
    }
    // Persist identity together with the project, even if the UI closes before
    // the worker's completion callback can update its in-memory draft.
    saved_draft["saved_photo_id"] = id.into();
    set_setting(
        &transaction,
        crate::collage::DRAFT_SETTING_KEY,
        &serde_json::to_string(&saved_draft)?,
    )?;
    transaction.commit()?;
    Ok(id)
}

/// An Auto result can arrive after an edit, rescan, rename or move to Trash.
/// Claim the unchanged row and record its History event atomically.
pub(crate) fn commit_raw_auto(
    connection: &Connection,
    source: &Photo,
    recipe: &str,
    event: Option<i64>,
) -> Result<Option<i64>> {
    anyhow::ensure!(!recipe.is_empty(), "empty Auto result");
    let tx = write(connection)?;
    if tx.execute(
        "UPDATE photos SET edit_recipe=?1 WHERE id=?2 AND path=?3 AND mtime IS ?4
         AND size_bytes IS ?5 AND added_at=?6 AND trashed=0 AND edit_recipe=''",
        params![
            recipe,
            source.id,
            source.path,
            source.mtime,
            source.size_bytes,
            source.added_at
        ],
    )? == 0
    {
        return Ok(None);
    }
    // Clear History or resetting the last item can remove the event between
    // photos. SQLite can then reuse its rowid for an unrelated edit.
    let event = if let Some(id) = event {
        anyhow::ensure!(id > 0, "invalid RAW Auto event");
        tx.query_row(
            "SELECT id FROM editing_events WHERE id=?1 AND action='raw_auto'",
            [id],
            |row| row.get(0),
        )
        .optional()?
    } else {
        None
    };
    let id = record_edit(&tx, source.id, "raw_auto", event)?;
    tx.commit()?;
    Ok(Some(id))
}

/// Only the most recent edit from this exact batch can be undone.
pub(crate) fn undo_raw_auto(
    connection: &Connection,
    id: i64,
    recipe: &str,
    event: i64,
) -> Result<bool> {
    let tx = write(connection)?;
    if tx.execute(
        "UPDATE photos SET edit_recipe='' WHERE id=?1 AND trashed=0 AND edit_recipe=?2
         AND EXISTS (SELECT 1 FROM recently_edited r JOIN editing_events e ON e.id=r.event_id
                     WHERE r.photo_id=?1 AND r.event_id=?3 AND e.action='raw_auto')",
        params![id, recipe, event],
    )? == 0
    {
        return Ok(false);
    }
    forget_edit_history(&tx, id, None)?;
    tx.commit()?;
    Ok(true)
}
