/// A saved editing style (My Presets in Edit > Filters).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EditPreset {
    pub id: i64,
    pub name: String,
    /// The style as recipe text, made and applied by `edit::presets`.
    pub recipe: String,
    /// Whether it also sets Exposure, Warmth and Tint.
    pub with_light: bool,
    /// It came from a Lightroom preset (Imported in Edit > Filters).
    pub imported: bool,
}

/// Every preset, oldest first.
pub fn edit_presets(connection: &Connection) -> Result<Vec<EditPreset>> {
    let mut statement = connection
        .prepare("SELECT id, name, recipe, with_light, imported FROM edit_presets ORDER BY id")?;
    let presets = statement
        .query_map([], |row| {
            Ok(EditPreset {
                id: row.get(0)?,
                name: row.get(1)?,
                recipe: row.get(2)?,
                with_light: row.get(3)?,
                imported: row.get(4)?,
            })
        })?
        .collect::<rusqlite::Result<_>>()?;
    Ok(presets)
}

/// Save a new preset. A name in use is an error.
pub fn add_edit_preset(
    connection: &Connection,
    name: &str,
    recipe: &str,
    with_light: bool,
) -> Result<i64> {
    connection.execute(
        "INSERT INTO edit_presets(name, recipe, with_light) VALUES (?1, ?2, ?3)",
        params![name, recipe, with_light],
    )?;
    Ok(connection.last_insert_rowid())
}

/// Mark a preset as one that came from a Lightroom preset.
pub fn set_edit_preset_imported(connection: &Connection, id: i64) -> Result<()> {
    connection.execute("UPDATE edit_presets SET imported = 1 WHERE id = ?1", [id])?;
    Ok(())
}

/// Store the name and style of a preset that exists.
pub fn update_edit_preset(connection: &Connection, preset: &EditPreset) -> Result<()> {
    connection.execute(
        "UPDATE edit_presets SET name = ?2, recipe = ?3, with_light = ?4 WHERE id = ?1",
        params![preset.id, preset.name, preset.recipe, preset.with_light],
    )?;
    Ok(())
}

/// Forget a preset. Photos it was applied to keep their edits.
pub fn delete_edit_preset(connection: &Connection, id: i64) -> Result<()> {
    connection.execute("DELETE FROM edit_presets WHERE id = ?1", [id])?;
    Ok(())
}
