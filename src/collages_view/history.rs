//! History's collages that were never exported. They are tiles among its
//! photos, showing the collage's preview; a double click opens the collage and
//! a right click the menu its card has.
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::rc::{Rc, Weak};

use gtk4 as gtk;
use gtk4::{gio, glib};
use rusqlite::Connection;

use super::menu::CollageMenu;
use super::CollageActions;
use crate::collage::CollagePreview;
use crate::db::{self, CollageKey, Photo};
use crate::grid::Gallery;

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
    gallery: Weak<Gallery>,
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
        gallery: Weak<Gallery>,
        drawn: Rc<dyn Fn()>,
    ) -> Rc<Self> {
        Rc::new(Self {
            menu: CollageMenu::new(connection.clone(), actions.clone()),
            connection,
            actions,
            gallery,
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
    /// uses every core), and show them.
    pub fn draw_previews(self: &Rc<Self>) {
        if self.drawing.replace(true) {
            self.again.set(true);
            return;
        }
        self.again.set(false);
        let this = self.clone();
        glib::spawn_future_local(async move {
            let new_draft = this.draw_drafts().await;
            this.stand_in_for_lost_pictures().await;
            this.drawing.set(false);
            if new_draft {
                (this.drawn)();
            }
            if this.again.get() {
                this.draw_previews();
            }
        });
    }

    /// Whether a collage that was never exported has a new preview.
    async fn draw_drafts(&self) -> bool {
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
        let mut new = false;
        for (shown, preview) in missing {
            // With a photo offline, the last preview comes back.
            new |= draw(preview).await.is_some_and(|file| shown != Some(file));
        }
        new
    }

    /// An exported collage whose picture is gone, and that has no thumbnail
    /// left, shows its preview instead of an empty tile. It stays marked as
    /// missing. Only its object changes: nothing goes into the thumbnail
    /// cache, so a picture that comes back shows itself again.
    async fn stand_in_for_lost_pictures(&self) {
        let Some(gallery) = self.gallery.upgrade() else {
            return;
        };
        while gallery.stream_building() {
            glib::timeout_future(std::time::Duration::from_millis(50)).await;
        }
        let exported: HashMap<i64, String> = db::collages(&self.connection.borrow())
            .unwrap_or_default()
            .into_iter()
            .filter_map(|collage| match collage.key {
                CollageKey::Exported(id) => Some((id, collage.draft)),
                CollageKey::Draft(_) => None,
            })
            .collect();
        for photo in gallery.photo_objects() {
            let Some(draft) = exported.get(&photo.id()) else {
                continue;
            };
            let path = photo.path();
            let (mtime, size) = (Some(photo.mtime()), Some(photo.size_bytes()));
            let Ok(own) = crate::thumbnail::cache_path(&path, mtime, size) else {
                continue;
            };
            // Off the GTK thread: the picture can be on a share.
            let own_file = own.clone();
            let has_own = gio::spawn_blocking(move || {
                own_file.is_file() || crate::source::file_available(&path)
            });
            let shown = if has_own.await.unwrap_or(true) {
                Some(own)
            } else {
                let preview = {
                    let connection = self.connection.borrow();
                    CollagePreview::new(&connection, CollageKey::Exported(photo.id()), draft)
                };
                match preview {
                    Some(preview) => draw(preview).await,
                    None => None,
                }
            };
            let Some(shown) = shown.map(|file| file.to_string_lossy().into_owned()) else {
                continue;
            };
            if photo.cached_thumbnail_path().as_ref() != Some(&shown) {
                photo.set_cached_thumbnail_path(shown);
                gallery.refresh_thumbnails_for_paths(&[photo.path().into()]);
            }
        }
    }
}

/// The preview's file, drawn on a worker when it is not in the cache.
async fn draw(preview: CollagePreview) -> Option<PathBuf> {
    match gio::spawn_blocking(move || preview.file()).await {
        Ok(Ok(file)) => return Some(file),
        Ok(Err(error)) => eprintln!("Could not draw a collage preview: {error:#}"),
        Err(_) => eprintln!("Drawing a collage preview stopped unexpectedly"),
    }
    None
}
