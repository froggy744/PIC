//! **Original view**: the photo without its look, for comparing (Edit's and
//! Compare's Original button). View only: nothing here changes, saves or
//! undoes an edit.
//!
//! "Original" keeps the crop and the straightening, so it lines up with the
//! edit (the library rotation is not part of a recipe). Light, colour,
//! filter, effects, text, overlays and drawings go. A RAW is PIC's plain
//! Scene2 develop, whatever process its edit was made with.
//!
//! [`OriginalView`] is Edit mode's button: hold to look, click to stay. It
//! remembers the edit it was turned on for, so any change to the edit (a
//! slider, Undo, a layer) ends it without each control having to say so.
//!
//! [`viewer_recipes`] is Compare's side: the recipe texts of view-only photo
//! copies. The viewer shows the camera JPEG of an unedited RAW; a text with
//! the view marker always develops ([`always_develops`]). `EditRecipe` never
//! reads or writes the marker, so it cannot reach a saved edit.

use super::model::EditRecipe;
use super::recipe_parts::Part;

/// A press at least this long (ms) is a hold: its release goes back to the
/// edit.
const HOLD: u32 = 250;

const DEVELOP_MARKER: &str = "|view=develop";

/// The recipe of `edit`'s original: its geometry and nothing else.
pub fn original_of(edit: &EditRecipe) -> EditRecipe {
    let mut original = EditRecipe::default();
    original.take(&[Part::Geometry], edit);
    original
}

/// The recipe texts (original, edited) with which the viewer shows a photo
/// saved with the `stored` recipe.
pub fn viewer_recipes(stored: &str, is_raw: bool) -> (String, String) {
    let original = original_of(&EditRecipe::decode_for_photo(stored, is_raw)).encode();
    if is_raw {
        (developed(&original), developed(stored))
    } else {
        (original, stored.to_string())
    }
}

fn developed(recipe: &str) -> String {
    // An empty text means the current process; any other names its own.
    let recipe = if recipe.trim().is_empty() {
        let current = crate::develop::RawProcess::FOR_NEW_EDITS;
        format!("v=1|rawproc={}", current.key().unwrap_or("1"))
    } else {
        recipe.to_string()
    };
    format!("{recipe}{DEVELOP_MARKER}")
}

/// Whether the viewer must develop this RAW even without edits.
pub fn always_develops(recipe: &str) -> bool {
    recipe.ends_with(DEVELOP_MARKER)
}

/// Whether Edit mode's canvas shows the original, and until when.
#[derive(Debug, Default)]
pub struct OriginalView {
    /// The edit the original is shown instead of; `None` shows the edit.
    edit: Option<EditRecipe>,
    /// The event time (ms) of the press that turned the original on.
    pressed: Option<u32>,
}

impl OriginalView {
    pub fn is_on(&self) -> bool {
        self.edit.is_some()
    }

    /// Turn the original on for `edit`, or off.
    pub fn set(&mut self, on: bool, edit: &EditRecipe) {
        self.pressed = None;
        self.edit = on.then(|| edit.clone());
    }

    /// The button went down: the original shows at once; pressed while it
    /// stays on, the edit comes back. `time` is the event's own time, not the
    /// time it is handled: drawing the original may delay the release.
    pub fn press(&mut self, edit: &EditRecipe, time: u32) {
        let on = !self.is_on();
        self.set(on, edit);
        self.pressed = on.then_some(time);
    }

    /// The button came up: a hold goes back to the edit, a click stays.
    pub fn release(&mut self, time: u32) {
        if let Some(pressed) = self.pressed.take() {
            if time.wrapping_sub(pressed) >= HOLD {
                self.edit = None;
            }
        }
    }

    /// The recipe to draw for `edit`. An edit that changed since the
    /// original was turned on ends it.
    pub fn shown(&mut self, edit: &EditRecipe) -> EditRecipe {
        if self.edit.as_ref().is_some_and(|before| before != edit) {
            self.edit = None;
            self.pressed = None;
        }
        if self.is_on() {
            original_of(edit)
        } else {
            edit.clone()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::develop::RawProcess;
    use crate::edit::model::{CropRect, EditSession, OverlaySpec, TextLayerSpec};

    fn edited() -> EditRecipe {
        EditRecipe {
            crop: CropRect {
                left: 0.1,
                top: 0.2,
                right: 0.9,
                bottom: 0.8,
            },
            straighten: 2.5,
            exposure: 0.7,
            saturation: -0.4,
            filter: crate::edit::filters::FilterPreset::Clarendon,
            vignette: 0.3,
            auto_enhance: true,
            overlays: vec![OverlaySpec::new_centered("logo.png")],
            text_layers: vec![TextLayerSpec::new_default()],
            raw_process: RawProcess::Legacy1,
            ..EditRecipe::default()
        }
    }

    #[test]
    fn the_original_keeps_only_the_geometry_and_develops_with_scene2() {
        let edit = edited();
        let geometry_only = EditRecipe {
            crop: edit.crop,
            straighten: edit.straighten,
            raw_process: RawProcess::Scene2,
            ..EditRecipe::default()
        };
        assert_eq!(original_of(&edit), geometry_only);
    }

    #[test]
    fn a_hold_ends_on_release_and_a_click_stays_until_the_next() {
        let edit = edited();
        let start = u32::MAX - 100; // event times wrap
        let mut view = OriginalView::default();
        assert_eq!(view.shown(&edit), edit);

        view.press(&edit, start);
        assert_eq!(view.shown(&edit), original_of(&edit), "shown at once");
        view.release(start.wrapping_add(HOLD));
        assert_eq!(view.shown(&edit), edit, "a hold goes back");

        view.press(&edit, start);
        view.release(start.wrapping_add(80));
        assert!(view.is_on(), "a click stays");
        view.press(&edit, start);
        assert!(!view.is_on(), "the next click goes back at once");
        view.release(start.wrapping_add(HOLD * 4));
        assert!(!view.is_on());
    }

    #[test]
    fn viewing_leaves_the_edit_alone_and_a_changed_edit_ends_it() {
        let edit = edited();
        let mut session = EditSession::new(edit.clone());
        let mut view = OriginalView::default();
        view.press(&session.recipe, 0);
        view.shown(&session.recipe);
        assert_eq!(session.recipe, edit);
        assert!(!session.can_undo(), "no undo step");

        session.mutate(|recipe| recipe.contrast = 0.2);
        assert_eq!(view.shown(&session.recipe), session.recipe);
        assert!(!view.is_on());
    }

    #[test]
    fn viewer_texts_develop_a_raw_and_the_marker_is_never_saved() {
        for stored in [String::new(), edited().encode()] {
            let edit = EditRecipe::decode_for_photo(&stored, true);
            let (original, shown) = viewer_recipes(&stored, true);
            assert!(always_develops(&original) && always_develops(&shown));
            assert_eq!(EditRecipe::decode(&original), original_of(&edit));
            assert_eq!(EditRecipe::decode(&shown), edit);
            assert!(!always_develops(&EditRecipe::decode(&shown).encode()));

            let (original, shown) = viewer_recipes(&stored, false);
            assert!(!always_develops(&original));
            assert_eq!(shown, stored);
        }
    }
}
