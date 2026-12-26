//! GTK adapter of the library-wide change ([`super::library_change`]).

use super::library_change::{plan, LibraryChange};
use super::*;

/// Call after the change is in the database.
pub(super) fn library_changed(context: &PhotoActionContext, change: LibraryChange) {
    let follow = plan(change);
    if follow.close_viewer {
        if let Some(lightbox) = context.lightbox.upgrade() {
            lightbox.close();
        }
        if let Some(compare) = context.compare.upgrade() {
            compare.end();
        }
    }
    let shown_is_gone = context.info.current_photo().is_some_and(|photo| {
        matches!(
            db::photo(&context.connection.borrow(), photo.id()),
            Ok(None)
        )
    });
    if shown_is_gone {
        context.info.clear_photo();
        if let Some(properties) = context.properties.upgrade() {
            properties.show_photo(PropertiesSurface::Gallery, None);
            properties.show_photo(PropertiesSurface::Lightbox, None);
        }
    }
    leave_gone_destination(context);
    refresh_photo_actions_grid(context);

    let folders = db::folders(&context.connection.borrow()).unwrap_or_default();
    let counts = db::sidebar_counts(&context.connection.borrow()).unwrap_or_default();
    if let Some(sidebar) = context.sidebar.borrow().as_ref() {
        sidebar::refresh(sidebar, &folders, counts, context.on_unavailable.clone());
    }
    (context.on_unavailable)();
    if follow.albums {
        albums_edited(context);
    }
    if follow.watches {
        (context.rebuild_folder_watches)();
    }
}

/// Show All Photos when the open folder or album is no longer in the
/// library. The caller reads the gallery again.
pub(super) fn leave_gone_destination(context: &PhotoActionContext) -> bool {
    let gone = {
        let connection = context.connection.borrow();
        match context.filter.get() {
            sidebar::SidebarFilter::Folder(id) => {
                !db::folder_exists(&connection, id).unwrap_or(true)
            }
            sidebar::SidebarFilter::Album(id) => db::album_list(&connection, None)
                .is_ok_and(|albums| !albums.iter().any(|album| album.id == id)),
            _ => false,
        }
    };
    if gone {
        (context.show_all_photos)();
    }
    gone
}
