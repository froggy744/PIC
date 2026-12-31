mod actual_size;
mod arrangement;
mod commands;
mod editor;
mod layout;
mod model;
mod persistence;
mod photo_clip;
mod previews;
mod render;
mod smart_mosaic;
mod tile_plan;

pub use editor::{build as build_editor, forget_previews, CollageEditor};
pub use model::{draft_from_json, CollageDraft};
#[cfg(test)]
pub use model::COLLAGE_DRAFT_VERSION as DRAFT_VERSION;
pub use previews::CollagePreview;

use std::cell::RefCell;
use std::rc::Rc;

use adw::prelude::*;
use gtk4 as gtk;
use libadwaita as adw;
use rusqlite::Connection;

use crate::db;
use crate::photo_object::PhotoObject;

/// Settings-table key holding the serialized in-progress collage.
pub const DRAFT_SETTING_KEY: &str = "collage-draft";

/// Shows photos in the collage editor, arranged as a saved draft if there is one.
pub type ShowEditor = Rc<dyn Fn(Vec<PhotoObject>, Option<CollageDraft>)>;

/// Open the collage stored as `key` for editing. False when there is none.
pub fn open_saved(
    parent: &gtk::Window,
    connection: &RefCell<Connection>,
    key: db::CollageKey,
    on_open: &dyn Fn(Vec<PhotoObject>, Option<CollageDraft>),
) -> bool {
    let stored = db::collage(&connection.borrow(), key);
    let problem = match stored {
        Ok(None) => return false,
        Ok(Some(json)) => match draft_from_json(&json) {
            Some(mut draft) => {
                draft.set_key(key);
                let photos = (draft.items.iter())
                    .filter_map(|item| db::photo(&connection.borrow(), item.id).ok().flatten())
                    .map(|photo| PhotoObject::from_photo(&photo))
                    .collect();
                on_open(photos, Some(draft));
                return true;
            }
            None => "The saved project has an unsupported or invalid format.".to_owned(),
        },
        Err(error) => error.to_string(),
    };
    let dialog = adw::AlertDialog::builder()
        .heading("Could not open collage")
        .body(problem)
        .close_response("close")
        .build();
    dialog.add_response("close", "Close");
    dialog.present(Some(parent));
    true
}

pub fn open(
    parent: &gtk::Window,
    connection: Rc<RefCell<Connection>>,
    ids: Vec<i64>,
    on_open: ShowEditor,
) {
    // A History activation names one saved project explicitly; it must not
    // fall through to the unrelated last-draft resume prompt.
    if let [id] = ids.as_slice() {
        if open_saved(parent, &connection, db::CollageKey::Exported(*id), &*on_open) {
            return;
        }
    }
    let had_selection = !ids.is_empty();
    let photos: Vec<PhotoObject> = ids
        .into_iter()
        .filter_map(|id| crate::db::photo(&connection.borrow(), id).ok().flatten())
        .map(|photo| PhotoObject::from_photo(&photo))
        .collect();
    // Resume is a property of the saved draft, not of the current grid
    // selection. Previously an explicit (or stale) selection silently skipped
    // this prompt, which made the same Collage button behave inconsistently.
    let saved_draft = db::setting(&connection.borrow(), DRAFT_SETTING_KEY)
        .ok()
        .flatten()
        .and_then(|json| draft_from_json(&json))
        .filter(|draft| !draft.items.is_empty());

    let Some(draft) = saved_draft else {
        if had_selection && photos.is_empty() {
            let dialog = adw::AlertDialog::builder()
                .heading("Create Collage")
                .body("The selected photos are no longer available in the library.")
                .close_response("close")
                .build();
            dialog.add_response("close", "Close");
            dialog.present(Some(parent));
            return;
        }
        on_open(photos, None);
        return;
    };

    let draft_count = draft.items.len();
    let dialog = adw::AlertDialog::builder()
        .heading("Resume Collage?")
        .body(format!(
            "Your last collage with {} photos is kept in Collages. Resume it or start a new one.",
            draft_count
        ))
        // Dismissing the dialog must leave the saved draft untouched. In
        // particular, the window-manager close button must not accidentally
        // start a new collage (or otherwise enter the editor).
        .close_response("cancel")
        .default_response("resume")
        .build();
    dialog.add_response("cancel", "Cancel");
    dialog.add_response("fresh", "Start New");
    dialog.add_response("resume", "Resume");
    dialog.set_response_appearance("resume", adw::ResponseAppearance::Suggested);
    {
        let connection = connection.clone();
        let on_open = on_open.clone();
        let draft = draft.clone();
        dialog.connect_response(Some("resume"), move |_, _| {
            // Re-fetch photos from the library so edits, rotations and
            // thumbnails are current; missing photos are dropped silently.
            let draft_photos: Vec<PhotoObject> = draft
                .items
                .iter()
                .filter_map(|entry| {
                    crate::db::photo(&connection.borrow(), entry.id)
                        .ok()
                        .flatten()
                })
                .map(|photo| PhotoObject::from_photo(&photo))
                .collect();
            on_open(draft_photos, Some(draft.clone()));
        });
    }
    {
        let on_open = on_open.clone();
        let fresh_photos = photos.clone();
        dialog.connect_response(Some("fresh"), move |_, _| {
            on_open(fresh_photos.clone(), None);
        });
    }
    dialog.present(Some(parent));
}
