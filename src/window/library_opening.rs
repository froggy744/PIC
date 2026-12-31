//! Library opening: what the window needs to show a library, read in one
//! order for startup and for a library switch.
//!
//! Opening has two steps. [`LibraryCatalogue::read`] does everything that
//! can fail and changes nothing outside the library itself, so a switch that
//! fails there leaves the open library as it was. Then
//! [`LibraryCatalogue::open`] makes the library's folders the ones whose
//! availability is watched and reads the rest; it cannot fail. The window
//! applies the resulting [`OpenedLibrary`]; nothing here touches GTK.

use std::time::Instant;

use rusqlite::Connection;

use super::library_settings::LibrarySettings;
use super::{
    open_library_roots, photo_list, saved_sort, AlbumList, PhotoList, PhotoListRequest, PhotoSort,
    RatingFilter, SavedViewport, SessionEntry, SessionState,
};
use crate::db;
use crate::sidebar::SidebarFilter;

/// The part of a library that must be readable for it to open.
pub(super) struct LibraryCatalogue {
    settings: LibrarySettings,
    folders: Vec<db::Folder>,
}

impl LibraryCatalogue {
    /// Clear the library's session-only filters and read its catalogue.
    pub(super) fn read(connection: &Connection) -> Result<Self, String> {
        Ok(Self {
            settings: LibrarySettings::open(connection)?,
            folders: db::folder_rows(connection).map_err(|error| format!("{error:#}"))?,
        })
    }

    /// As [`Self::read`], for startup: there is no other library to stay in,
    /// so what cannot be read is logged and left at its default.
    pub(super) fn read_or_default(connection: &Connection) -> Self {
        Self {
            settings: LibrarySettings::open(connection).unwrap_or_else(|error| {
                eprintln!("Could not clear the metadata filters at startup: {error}");
                LibrarySettings::read(connection)
            }),
            folders: db::folder_rows(connection).unwrap_or_else(|error| {
                eprintln!("Could not read the library's folders at startup: {error:#}");
                Vec::new()
            }),
        }
    }

    /// Open the library this catalogue was read from. From here on its roots
    /// replace the previous library's.
    pub(super) fn open(self, connection: &Connection, entry: SessionEntry) -> OpenedLibrary {
        let catalogue_started = Instant::now();
        let Self {
            settings,
            mut folders,
        } = self;
        open_library_roots(connection);
        db::refresh_folder_availability(&mut folders);
        crate::source::replace_folder_availability(db::folder_reachability(&folders));
        let roots_version = crate::source::roots().version();
        let albums = AlbumList::sidebar_albums(connection);
        let counts = db::sidebar_counts(connection).unwrap_or_default();
        let session = SessionState::load(connection);
        // An empty library opens on Home, which offers the import.
        let filter = if counts.photos == 0 {
            SidebarFilter::Library
        } else {
            session.view(entry, &folders, &albums)
        };
        let (catalogue_mark, photos_mark) = match entry {
            SessionEntry::Startup => ("startup_catalog_metadata", "startup_photo_query"),
            SessionEntry::LibrarySwitch => ("switch_catalog_metadata", "switch_photo_query"),
        };
        crate::startup_trace::mark(catalogue_mark, Some(catalogue_started));

        let photos_started = Instant::now();
        // History keeps its own sort; every other view shares the Library one.
        let sort = saved_sort(connection, filter);
        let mut request = PhotoListRequest::for_view(connection, filter, "", sort);
        // The rating filter lasts one session, so a library never opens under
        // a saved one, even when it could not be cleared.
        request.scope.rating = RatingFilter::All;
        // Albums and Library list nothing.
        let list = photo_list(connection, &request).unwrap_or_default();
        crate::startup_trace::mark(photos_mark, Some(photos_started));

        let unfinished_imports =
            db::resumable_network_imports(connection).unwrap_or_else(|error| {
                eprintln!("Could not recover unfinished network imports: {error}");
                Vec::new()
            });
        OpenedLibrary {
            settings,
            session,
            folders,
            roots_version,
            albums,
            counts,
            filter,
            sort,
            list,
            unfinished_imports,
        }
    }
}

/// A library as it opens.
pub(super) struct OpenedLibrary {
    pub(super) settings: LibrarySettings,
    pub(super) session: SessionState,
    pub(super) folders: Vec<db::Folder>,
    /// The root availability `folders` was read under.
    pub(super) roots_version: u64,
    /// The sidebar's albums: whole ones, never narrowed by a filter.
    pub(super) albums: Vec<db::Album>,
    pub(super) counts: db::SidebarCounts,
    /// The destination it opens on, with that destination's sort and photos.
    pub(super) filter: SidebarFilter,
    pub(super) sort: PhotoSort,
    pub(super) list: PhotoList,
    /// Network folders whose import was still running when it was left.
    pub(super) unfinished_imports: Vec<String>,
}

impl OpenedLibrary {
    /// The main stack page that shows `filter`.
    pub(super) fn page(&self) -> &'static str {
        match self.filter {
            SidebarFilter::Library => "library",
            SidebarFilter::Albums => "albums",
            SidebarFilter::Collages => "collages",
            _ => "photos",
        }
    }

    /// Where the library was left, to restore once its gallery is built.
    pub(super) fn viewport(&self) -> SavedViewport {
        SavedViewport {
            filter: self.filter,
            activated_photo: self.session.activated_photo,
            anchor_photo: self.session.view_anchor,
            gallery_scroll: self.session.gallery_scroll,
            albums_scroll: self.session.albums_scroll,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::window::{record_session, SessionChange};

    /// Two photos in one folder, one of them rated.
    fn library(view: Option<SidebarFilter>) -> Connection {
        let connection = Connection::open_in_memory().unwrap();
        connection.execute_batch(db::SCHEMA).unwrap();
        connection
            .execute_batch(
                "INSERT INTO folders(id,path,name) VALUES (1,'/opening','Opening');
                 INSERT INTO photos(id,path,folder_id,rating) VALUES
                     (1,'/opening/1.jpg',1,0), (2,'/opening/2.jpg',1,4);",
            )
            .unwrap();
        db::set_start_on_home(&connection, false).unwrap();
        if let Some(view) = view {
            record_session(&connection, SessionChange::View(view)).unwrap();
        }
        connection
    }

    fn opened(connection: &Connection, entry: SessionEntry) -> OpenedLibrary {
        LibraryCatalogue::read(connection)
            .unwrap()
            .open(connection, entry)
    }

    #[test]
    fn a_library_opens_where_it_was_left() {
        for entry in [SessionEntry::Startup, SessionEntry::LibrarySwitch] {
            let connection = library(None);
            let album = db::create_album(&connection, "Trip").unwrap().id;
            db::add_photos_to_album(&connection, album, &[2]).unwrap();
            record_session(
                &connection,
                SessionChange::View(SidebarFilter::Album(album)),
            )
            .unwrap();
            let library = opened(&connection, entry);
            assert_eq!(library.filter, SidebarFilter::Album(album), "{entry:?}");
            assert_eq!(library.page(), "photos");
            let ids: Vec<_> = library.list.photos.iter().map(|photo| photo.id).collect();
            assert_eq!(ids, [2], "{entry:?}");

            // Deleted since: it never reopens as an empty page.
            db::delete_album(&connection, album).unwrap();
            assert_eq!(
                opened(&connection, entry).filter,
                SidebarFilter::RecentlyAdded
            );
        }
    }

    #[test]
    fn an_empty_library_opens_on_home() {
        let connection = library(Some(SidebarFilter::All));
        connection.execute("DELETE FROM photos", []).unwrap();
        let library = opened(&connection, SessionEntry::Startup);
        assert_eq!(library.page(), "library");
        assert!(library.list.photos.is_empty());
    }

    #[test]
    fn a_saved_rating_filter_hides_nothing() {
        let connection = library(Some(SidebarFilter::All));
        db::set_setting(
            &connection,
            super::super::RATING_FILTER_SETTING_KEY,
            RatingFilter::Unrated.key(),
        )
        .unwrap();
        let library = opened(&connection, SessionEntry::LibrarySwitch);
        assert_eq!(library.list.photos.len(), 2);
    }

    #[test]
    fn an_unreadable_catalogue_fails_a_switch_but_not_startup() {
        let connection = library(Some(SidebarFilter::All));
        connection
            .execute("UPDATE folders SET name = x'ff'", [])
            .unwrap();
        assert!(LibraryCatalogue::read(&connection).is_err());
        let library =
            LibraryCatalogue::read_or_default(&connection).open(&connection, SessionEntry::Startup);
        assert!(library.folders.is_empty());
        assert_eq!(library.list.photos.len(), 2);
    }
}
