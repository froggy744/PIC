//! History's collages that were never exported. They are tiles among its
//! photos, showing the collage's preview; a double click opens the collage and
//! a right click the menu its card has.
use std::cell::{Cell, RefCell};
use std::path::Path;
use std::rc::Rc;

use gtk4 as gtk;
use gtk4::{gio, glib};
use rusqlite::Connection;

use super::menu::CollageMenu;
use super::CollageActions;
use crate::collage::CollagePreview;
use crate::db::{self, CollageKey, Photo};

/// These collages as photos of History's list. One whose preview is not drawn
/// yet has no path: its tile stays blank until [`HistoryCollages`] drew it.
pub fn history_photos(connection: &Connection) -> anyhow::Result<Vec<Photo>> {
    let photo = |collage: db::SavedCollage| {
        let CollageKey::Draft(draft) = collage.key else {
            return None;
        };
        let picture = CollagePreview::new(connection, collage.key, &collage.draft)
            .and_then(|preview| preview.stored().0);
        let mut photo = Photo {
            id: db::draft_photo_id(draft),
            edited_at: collage.updated_at,
            added_at: collage.updated_at / 1000,
            history_caption: Some("Collage · Not exported".to_owned()),
            ..Photo::default()
        };
        if let Some(picture) = picture {
            describe(&mut photo, &picture);
        }
        Some(photo)
    };
    Ok((db::history_drafts(connection)?.into_iter())
        .filter_map(photo)
        .collect())
}

fn describe(photo: &mut Photo, picture: &Path) {
    photo.path = picture.to_string_lossy().into_owned();
    if let Ok((width, height)) = image::image_dimensions(picture) {
        photo.width = Some(width.into());
        photo.height = Some(height.into());
    }
    if let Ok(metadata) = std::fs::metadata(picture) {
        photo.size_bytes = Some(metadata.len() as i64);
        photo.mtime = (metadata.modified().ok())
            .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|time| time.as_secs() as i64);
    }
}

pub struct HistoryCollages {
    connection: Rc<RefCell<Connection>>,
    actions: CollageActions,
    menu: CollageMenu,
    /// Lists History again, where it is on screen.
    drawn: Rc<dyn Fn()>,
    drawing: Cell<bool>,
    /// Asked for while drawing: a collage may have changed meanwhile.
    again: Cell<bool>,
}

impl HistoryCollages {
    pub fn new(
        connection: Rc<RefCell<Connection>>,
        actions: CollageActions,
        drawn: Rc<dyn Fn()>,
    ) -> Rc<Self> {
        Rc::new(Self {
            menu: CollageMenu::new(connection.clone(), actions.clone()),
            connection,
            actions,
            drawn,
            drawing: Cell::new(false),
            again: Cell::new(false),
        })
    }

    pub fn open(&self, draft: i64) {
        (self.actions.open)(CollageKey::Draft(draft));
    }

    pub fn show_menu(&self, draft: i64, tile: &gtk::Widget, x: f64, y: f64) {
        let key = CollageKey::Draft(draft);
        let drafts = db::history_drafts(&self.connection.borrow()).unwrap_or_default();
        if let Some(collage) = drafts.iter().find(|collage| collage.key == key) {
            self.menu.popup(tile, Some((x, y)), collage);
        }
    }

    /// Draw the previews History lacks, one at a time (drawing one already
    /// uses every core), and list it again when it has a new one to show.
    pub fn draw_previews(self: &Rc<Self>) {
        if self.drawing.get() {
            self.again.set(true);
            return;
        }
        self.again.set(false);
        let missing = {
            let connection = self.connection.borrow();
            let drafts = db::history_drafts(&connection).unwrap_or_default();
            (drafts.iter())
                .filter_map(|collage| CollagePreview::new(&connection, collage.key, &collage.draft))
                .map(|preview| (preview.stored(), preview))
                .filter(|((_, current), _)| !current)
                .map(|((shown, _), preview)| (shown, preview))
                .collect::<Vec<_>>()
        };
        if missing.is_empty() {
            return;
        }
        self.drawing.set(true);
        let this = self.clone();
        glib::spawn_future_local(async move {
            let mut changed = false;
            for (shown, preview) in missing {
                match gio::spawn_blocking(move || preview.file()).await {
                    // With a photo offline, the last preview comes back.
                    Ok(Ok(file)) => changed |= shown != Some(file),
                    Ok(Err(error)) => eprintln!("Could not draw a collage preview: {error:#}"),
                    Err(_) => eprintln!("Drawing a collage preview stopped unexpectedly"),
                }
            }
            this.drawing.set(false);
            if changed {
                (this.drawn)();
            }
            if this.again.get() {
                this.draw_previews();
            }
        });
    }
}
