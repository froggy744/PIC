//! Edit presets: the style of one edit, saved to use on other photos (My
//! Presets in Edit > Filters, Apply Preset in the photo menu).
//!
//! A style is every Tools slider, the curves, the mixer, the filter and the
//! Quick Fixes. Everything that belongs to one photo stays with that photo:
//! crop, straightening, text, overlays, drawings, its RAW process and the
//! area tone RAW Auto chose for it. Exposure, Warmth and Tint suit one
//! photo's light, so a preset has them only when asked for (`with_light`).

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

#[cfg(test)]
mod tests {
    use super::*;

    fn preset(edit: &EditRecipe, with_light: bool) -> EditPreset {
        EditPreset {
            id: 1,
            name: "Studio".into(),
            recipe: style_of(edit, with_light),
            with_light,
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
}
