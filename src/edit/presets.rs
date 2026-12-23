//! Edit presets: the style of one edit, saved to use on other photos (My
//! Presets in Edit > Filters, Apply Preset in the photo menu).
//!
//! A style is every Tools slider, the curves, the mixer, the filter and the
//! Quick Fixes. Everything that belongs to one photo stays with that photo:
//! crop, straightening, text, overlays, drawings, its RAW process and the
//! area tone RAW Auto chose for it. Exposure, Warmth and Tint suit one
//! photo's light, so a preset has them only when asked for (`with_light`).

use std::collections::BTreeMap;

use rusqlite::Connection;

use super::model::EditRecipe;
use crate::db::EditPreset;

/// The style of `edit` as recipe text; empty when it has none.
pub fn style_of(edit: &EditRecipe, with_light: bool) -> String {
    styled(&EditRecipe::default(), edit, with_light, true).encode()
}

/// `photo`'s edit with its style replaced by the preset's.
pub fn apply(photo: &EditRecipe, preset: &EditPreset, is_raw: bool) -> EditRecipe {
    let style = EditRecipe::decode(&preset.recipe);
    styled(photo, &style, preset.with_light, is_raw)
}

fn styled(photo: &EditRecipe, style: &EditRecipe, with_light: bool, is_raw: bool) -> EditRecipe {
    let light = if with_light { style } else { photo };
    EditRecipe {
        crop: photo.crop,
        straighten: photo.straighten,
        overlays: photo.overlays.clone(),
        text_layers: photo.text_layers.clone(),
        drawings: photo.drawings.clone(),
        raw_process: photo.raw_process,
        area_tone: photo.area_tone,
        exposure: light.exposure,
        temperature: light.temperature,
        tint: light.tint,
        // Only a RAW photo has the stage that uses it.
        raw_noise: if is_raw { style.raw_noise } else { 0.0 },
        ..style.clone()
    }
}

/// What importing Lightroom presets came to.
#[derive(Debug, Default, PartialEq)]
pub struct ImportReport {
    pub added: usize,
    /// Imported before, and the same since.
    pub known: usize,
    /// Files that are no Lightroom preset or could not be read.
    pub unreadable: Vec<String>,
    /// Presets with nothing PIC can use, such as masks alone.
    pub unusable: Vec<String>,
    /// What was left out of the added ones, and of how many.
    pub left_out: BTreeMap<&'static str, usize>,
}

impl ImportReport {
    /// Heading and text of the message after an import.
    pub fn message(&self) -> (String, String) {
        let presets = |count: usize| match count {
            1 => "1 preset".to_owned(),
            count => format!("{count} presets"),
        };
        let heading = match self.added {
            0 => "No presets imported".to_owned(),
            added => format!("{} imported", presets(added)),
        };
        let mut lines = Vec::new();
        if self.added > 0 {
            lines.push("Brightness and colours can differ from Lightroom.".to_owned());
        }
        if self.known > 0 {
            lines.push(format!("Already imported: {}.", presets(self.known)));
        }
        if !self.left_out.is_empty() {
            let parts: Vec<String> = self
                .left_out
                .iter()
                .map(|(what, count)| format!("{what} ({count})"))
                .collect();
            lines.push(format!("Not in PIC, so left out: {}.", parts.join(", ")));
        }
        for (what, names) in [
            ("Nothing PIC can use in", &self.unusable),
            ("Not a Lightroom preset", &self.unreadable),
        ] {
            if !names.is_empty() {
                let more = names.len().saturating_sub(5);
                let shown = names[..names.len() - more].join(", ");
                let more = match more {
                    0 => String::new(),
                    more => format!(" and {more} more"),
                };
                lines.push(format!("{what}: {shown}{more}."));
            }
        }
        (heading, lines.join("\n\n"))
    }
}

/// Save Lightroom presets, each a file name with its content (`None` when it
/// could not be read), as imported presets. All or none are saved.
pub fn import_lightroom(
    connection: &Connection,
    files: &[(String, Option<Vec<u8>>)],
) -> anyhow::Result<ImportReport> {
    let mut report = ImportReport::default();
    let transaction = connection.unchecked_transaction()?;
    let mut saved = crate::db::edit_presets(&transaction)?;
    for (file, content) in files {
        let style = content
            .as_deref()
            .and_then(|content| super::lightroom::read(&String::from_utf8_lossy(content)));
        let Some(style) = style else {
            report.unreadable.push(file.clone());
            continue;
        };
        let recipe = style_of(&style.recipe, style.with_light);
        if recipe.is_empty() {
            report.unusable.push(file.clone());
            continue;
        }
        let stem = file
            .rsplit_once('.')
            .map_or(file.as_str(), |(stem, _)| stem);
        let name = Some(style.name.trim()).filter(|name| !name.is_empty());
        let name: String = name.unwrap_or(stem).chars().take(60).collect();
        let mut free = name.clone();
        let mut count = 1;
        let known = loop {
            let holder = saved
                .iter()
                .find(|preset| preset.name.eq_ignore_ascii_case(&free));
            match holder {
                None => break false,
                Some(preset) if preset.imported && preset.recipe == recipe => break true,
                Some(_) => {
                    count += 1;
                    free = format!("{name} {count}");
                }
            }
        };
        if known {
            report.known += 1;
            continue;
        }
        let id = crate::db::add_edit_preset(&transaction, &free, &recipe, style.with_light)?;
        crate::db::set_edit_preset_imported(&transaction, id)?;
        saved.push(EditPreset {
            id,
            name: free,
            recipe,
            with_light: style.with_light,
            imported: true,
        });
        report.added += 1;
        for what in style.left_out {
            *report.left_out.entry(what).or_default() += 1;
        }
    }
    transaction.commit()?;
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn preset(edit: &EditRecipe, with_light: bool) -> EditPreset {
        EditPreset {
            id: 1,
            name: "Studio".into(),
            recipe: style_of(edit, with_light),
            with_light,
            imported: false,
        }
    }

    /// An edit with a style, its own light, a crop and a RAW Auto result.
    fn source() -> EditRecipe {
        let mut edit = EditRecipe::decode(
            "v=1|crop=0.1,0.1,0.9,0.9|exposure=1.2|temp=0.3|contrast=0.2|autoenhance=1\
             |filter=kodachrome|filteramount=0.6|rawnoise=0.4|enhanceproc=2|rawproc=2",
        );
        edit.area_tone = crate::develop::AreaTone::decode("1,0.8,0.25,1.1,0.9,0.03,0.12");
        assert!(edit.area_tone.is_some());
        edit
    }

    #[test]
    fn a_preset_replaces_the_style_and_keeps_what_belongs_to_the_photo() {
        let mut photo = EditRecipe::decode(
            "v=1|crop=0.2,0.2,0.8,0.8|straighten=2|exposure=-0.5|contrast=0.9|sharpen=0.5",
        );
        photo.text_layers = vec![crate::edit::model::TextLayerSpec::new_default()];
        let result = apply(&photo, &preset(&source(), false), true);
        assert_eq!((result.contrast, result.sharpen), (0.2, 0.0), "replaced");
        assert_eq!(
            (result.filter, result.filter_amount),
            (source().filter, 0.6)
        );
        assert!(result.auto_enhance && !result.legacy_auto_enhance);
        assert_eq!(result.raw_noise, 0.4);
        assert_eq!((result.crop, result.straighten), (photo.crop, 2.0));
        assert_eq!(result.text_layers, photo.text_layers);
        assert_eq!(result.raw_process, photo.raw_process, "an old RAW edit");
        assert_eq!(result.area_tone, None, "RAW Auto is for its own photo");
        assert_eq!((result.exposure, result.temperature), (-0.5, 0.0));
        // Applying it again changes nothing.
        assert_eq!(apply(&result, &preset(&source(), false), true), result);
    }

    #[test]
    fn exposure_and_white_balance_follow_only_when_asked() {
        let photo = EditRecipe::default();
        let with = apply(&photo, &preset(&source(), true), true);
        assert_eq!((with.exposure, with.temperature), (1.2, 0.3));
        let jpeg = apply(&photo, &preset(&source(), true), false);
        assert_eq!((jpeg.exposure, jpeg.raw_noise), (1.2, 0.0), "no RAW stage");
    }

    #[test]
    fn an_edit_without_a_style_has_nothing_to_save() {
        let cropped = EditRecipe::decode("v=1|crop=0.1,0.1,0.9,0.9|exposure=0.4|rawproc=2");
        assert_eq!(style_of(&cropped, false), "");
        assert_ne!(style_of(&cropped, true), "");
    }

    #[test]
    fn presets_are_kept_in_the_library() {
        let connection = rusqlite::Connection::open_in_memory().unwrap();
        connection.execute_batch(crate::db::SCHEMA).unwrap();
        let style = style_of(&source(), false);
        let id = crate::db::add_edit_preset(&connection, "Studio", &style, false).unwrap();
        assert!(
            crate::db::add_edit_preset(&connection, "studio", &style, true).is_err(),
            "one preset per name"
        );
        let mut saved = crate::db::edit_presets(&connection).unwrap().remove(0);
        assert_eq!((saved.id, saved.recipe.as_str()), (id, style.as_str()));
        saved.name = "Portrait".into();
        crate::db::update_edit_preset(&connection, &saved).unwrap();
        assert_eq!(crate::db::edit_presets(&connection).unwrap(), [saved]);
        crate::db::delete_edit_preset(&connection, id).unwrap();
        assert!(crate::db::edit_presets(&connection).unwrap().is_empty());
    }

    #[test]
    fn importing_saves_each_lightroom_preset_once_and_reports_the_rest() {
        let connection = Connection::open_in_memory().unwrap();
        connection.execute_batch(crate::db::SCHEMA).unwrap();
        crate::db::add_edit_preset(&connection, "Soft", "v=1|contrast=0.5", false).unwrap();
        let xmp = |settings: &str| {
            let text = format!("<rdf:RDF><rdf:Description {settings}/></rdf:RDF>");
            Some(text.into_bytes())
        };
        let files = [
            ("Soft.xmp".to_owned(), xmp(r#"crs:Contrast2012="-20""#)),
            (
                "Bright.xmp".to_owned(),
                xmp(r#"crs:Exposure2012="1" crs:AutoTone="True""#),
            ),
            ("Eyes.xmp".to_owned(), xmp(r#"crs:Contrast2012="0""#)),
            ("photo.xmp".to_owned(), Some(b"hello".to_vec())),
            ("gone.xmp".to_owned(), None),
        ];
        let report = import_lightroom(&connection, &files).unwrap();
        assert_eq!((report.added, report.known), (2, 0));
        assert_eq!(report.unusable, ["Eyes.xmp"]);
        assert_eq!(report.unreadable, ["photo.xmp", "gone.xmp"]);
        assert_eq!(report.left_out, BTreeMap::from([("automatic tone", 1)]));
        let saved = crate::db::edit_presets(&connection).unwrap();
        let listed: Vec<_> = saved
            .iter()
            .map(|preset| (preset.name.as_str(), preset.imported, preset.with_light))
            .collect();
        assert_eq!(
            listed,
            [
                ("Soft", false, false),
                ("Soft 2", true, false),
                ("Bright", true, true)
            ]
        );
        // A tile is marked by comparing recipe texts: no "-0".
        assert!(!saved[1].recipe.contains("-0.0000"), "{}", saved[1].recipe);
        let photo = apply(&EditRecipe::default(), &saved[1], false);
        assert_eq!(photo.contrast, -0.2);

        let again = import_lightroom(&connection, &files).unwrap();
        assert_eq!((again.added, again.known), (0, 2));
        assert_eq!(crate::db::edit_presets(&connection).unwrap().len(), 3);
    }

    #[test]
    fn a_library_from_before_imports_keeps_its_presets() {
        let path = std::env::temp_dir().join(format!("pic-presets-{}.db", std::process::id()));
        let _ = std::fs::remove_file(&path);
        let old = Connection::open(&path).unwrap();
        old.execute_batch(
            "CREATE TABLE edit_presets (id INTEGER PRIMARY KEY,
               name TEXT NOT NULL UNIQUE COLLATE NOCASE, recipe TEXT NOT NULL,
               with_light INTEGER NOT NULL DEFAULT 0);
             INSERT INTO edit_presets(name, recipe) VALUES ('Soft', 'v=1|contrast=-0.2');",
        )
        .unwrap();
        drop(old);
        let connection = crate::db::open(&path).unwrap();
        let saved = crate::db::edit_presets(&connection).unwrap();
        assert_eq!((saved[0].name.as_str(), saved[0].imported), ("Soft", false));
        drop(connection);
        std::fs::remove_file(&path).unwrap();
    }
}
