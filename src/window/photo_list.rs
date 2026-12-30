//! One photo-list pipeline: the photos a gallery destination shows, in the
//! order it shows them. The grid refresh, startup, the library switch and
//! collection navigation all build their lists here, so format visibility,
//! RAW+JPEG pairing, the browse scope (rating, metadata filters, Smart
//! Albums), the Recently Added limit, the Files check and the order cannot
//! drift apart between them.
//!
//! The pipeline takes and returns plain values and never touches GTK, so a
//! worker thread can run it; the window applies a [`PhotoList`] to the
//! gallery (pairing state, then the photos) only while its refresh is still
//! current.
use std::collections::{HashMap, HashSet};

use rusqlite::Connection;

use super::result_heading::ResultHeading;
use super::{browse_scope, retain_enabled_formats, sort_folder_stream, sort_photos};
use super::{PhotoSort, SortDirection, SortField};
use crate::db;
use crate::duplicate_files::Found;
use crate::image_format::RawJpegPairMode;
use crate::sidebar::{self, SidebarFilter};

/// What to list.
#[derive(Clone, Debug)]
pub(super) struct PhotoListRequest {
    /// The sidebar destination being shown. It decides the Recently Added
    /// limit, History's switch and the Folder stream.
    pub(super) filter: SidebarFilter,
    /// Which photos belong: destination, search, rating, metadata filters.
    pub(super) scope: db::BrowseScope,
    pub(super) sort: PhotoSort,
    /// Collection navigation's favourites within one folder page: the scope
    /// holds one destination, so the folder is the query's and favourites
    /// are kept right after it.
    pub(super) favorites_only: bool,
}

impl PhotoListRequest {
    /// The window's own view of `filter` and `search`, under the session's
    /// browse scope (the grid refresh, startup).
    pub(super) fn for_view(
        connection: &Connection,
        filter: SidebarFilter,
        search: &str,
        sort: PhotoSort,
    ) -> Self {
        Self {
            filter,
            scope: browse_scope(connection, filter, search),
            sort,
            favorites_only: false,
        }
    }

    fn search_is_empty(&self) -> bool {
        self.scope.search.is_empty()
    }

    /// The continuous Folder stream: Folder mode over the whole library.
    /// Collection navigation's single-folder pages are not one.
    fn folder_stream(&self) -> bool {
        self.search_is_empty()
            && matches!(self.filter, SidebarFilter::Folder(_))
            && self.scope.destination == db::Destination::AllPhotos
    }
}

/// A destination's photos in display order, with the RAW+JPEG pairing state
/// the gallery shows them under.
#[derive(Clone, Debug)]
pub(super) struct PhotoList {
    pub(super) photos: Vec<db::Photo>,
    pub(super) pair_mode: RawJpegPairMode,
    /// Folders whose headers offer the RAW+JPEG toggle (Folder stream only).
    pub(super) pair_folders: HashSet<i64>,
    /// History's All | Collages | Photos switch, without a search only.
    pub(super) history: Option<HistorySwitchState>,
    /// What the line above the grid says (Duplicates, similar photos).
    pub(super) heading: ResultHeading,
}

/// What History's switch shows: the chosen kind and each kind's count, taken
/// from the same pipeline as the grid so they always agree with it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct HistorySwitchState {
    pub(super) kind: db::HistoryKind,
    pub(super) all: usize,
    pub(super) collages: usize,
    pub(super) photos: usize,
    /// How many of `collages` were never exported: cards, not photos.
    pub(super) drafts: usize,
}

/// Where History shows its collage cards.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum HistoryCards {
    Off,
    /// One row above the photos.
    Row,
    /// The whole page: there are no photos to show.
    Page,
}

impl HistorySwitchState {
    pub(super) fn cards(&self) -> HistoryCards {
        let shown = match self.kind {
            db::HistoryKind::All => self.all,
            db::HistoryKind::Collages => self.collages,
            db::HistoryKind::Photos => return HistoryCards::Off,
        };
        match self.drafts {
            0 => HistoryCards::Off,
            drafts if drafts == shown => HistoryCards::Page,
            _ => HistoryCards::Row,
        }
    }
}

impl Default for PhotoList {
    fn default() -> Self {
        Self {
            photos: Vec::new(),
            pair_mode: RawJpegPairMode::Both,
            pair_folders: HashSet::new(),
            history: None,
            heading: ResultHeading::Off,
        }
    }
}

/// The photos `request` shows, in order. `None` for destinations without a
/// photo grid (Albums, Library). Steps, in this order: query, formats,
/// RAW+JPEG pairing, Recently Added limit (no search), Files check, order
/// (Folder stream, otherwise `sort`; History's own sort defaults to Date
/// edited).
pub(super) fn photo_list(connection: &Connection, request: &PhotoListRequest) -> Option<PhotoList> {
    let history_switch = request.filter == SidebarFilter::History && request.search_is_empty();
    let (mut photos, pair_mode, copies, history) = if history_switch {
        // Every kind, counted, then the chosen kind kept.
        let kind = request.scope.history_kind;
        let mut every_kind = request.clone();
        every_kind.scope.history_kind = db::HistoryKind::All;
        let (mut photos, pair_mode, copies) = members(connection, &every_kind)?;
        let collages = photos
            .iter()
            .filter(|photo| photo.is_history_collage())
            .count();
        // A filter asks about photos; a collage without a picture has no answer.
        let drafts = if request.scope.is_narrowed() {
            0
        } else {
            db::history_draft_count(connection).unwrap_or_default() as usize
        };
        let state = HistorySwitchState {
            kind,
            all: photos.len() + drafts,
            collages: collages + drafts,
            photos: photos.len() - collages,
            drafts,
        };
        match kind {
            db::HistoryKind::All => {}
            db::HistoryKind::Collages => photos.retain(db::Photo::is_history_collage),
            db::HistoryKind::Photos => photos.retain(|photo| !photo.is_history_collage()),
        }
        (photos, pair_mode, copies, Some(state))
    } else {
        let (photos, pair_mode, copies) = members(connection, request)?;
        (photos, pair_mode, copies, None)
    };
    let stream = request.folder_stream();
    let mut heading = ResultHeading::Off;
    if let Some(photo) = crate::similar::queried_photo(&request.scope.search) {
        let found = crate::similar::find(connection, photo).unwrap_or_default();
        heading = present_similar(connection, &mut photos, &found);
    } else if stream {
        let folders = db::folders(connection).unwrap_or_default();
        let display_mode = sidebar::FolderDisplayMode::from_setting(
            db::setting(connection, sidebar::FOLDER_DISPLAY_MODE_SETTING_KEY)
                .ok()
                .flatten()
                .as_deref(),
        );
        sort_folder_stream(&mut photos, &folders, request.sort, display_mode);
    } else {
        sort_photos(&mut photos, request.sort);
    }
    let pair_folders = if stream {
        db::raw_jpeg_pair_folder_ids(connection).unwrap_or_default()
    } else {
        HashSet::new()
    };
    if request.scope.files_check() == Some(db::FilesChoice::Duplicates) {
        heading = ResultHeading::Duplicates {
            copies: photos.len(),
            // Without a ranking nothing is offered as an extra copy.
            sets: crate::duplicate_files::rank(connection, &photos, &copies.sets)
                .unwrap_or_default(),
            unchecked: copies.unchecked,
        };
    }
    Some(PhotoList {
        photos,
        pair_mode,
        pair_folders,
        history,
        heading,
    })
}

/// Put `photos` in the order `found` them, whatever the gallery's own sort
/// is, each with its section and a line of what tells versions apart.
fn present_similar(
    connection: &Connection,
    photos: &mut [db::Photo],
    found: &crate::similar::Similar,
) -> ResultHeading {
    let rank = found.ids().zip(0..).collect::<HashMap<_, usize>>();
    photos.sort_by_key(|photo| rank.get(&photo.id).copied().unwrap_or(usize::MAX));
    let names_shown = crate::settings::saved_bool(connection, db::THUMBNAIL_FILE_NAMES_SETTING_KEY)
        .unwrap_or_default();
    let is_version = |photo: &db::Photo| found.versions.contains(&photo.id);
    let versions = photos.iter().filter(|photo| is_version(photo)).count();
    let asked = found.versions.first().copied();
    let (mut name, mut raws) = (String::new(), 0);
    for photo in photos.iter_mut() {
        let filename = crate::source::filename(&photo.path);
        let raw = crate::image_format::uses(&photo.path, crate::image_format::DecoderKind::Raw);
        photo.history_caption = Some(similar_caption(photo, &filename, names_shown));
        photo.section = Some(match (is_version(photo), versions) {
            (true, 1) => "This photo",
            (true, _) => "Versions of this photo",
            (false, _) => "Looks similar",
        });
        if Some(photo.id) == asked {
            name = filename;
        } else if raw && is_version(photo) {
            raws += 1;
        }
    }
    ResultHeading::Similar {
        name,
        raws,
        others: versions.saturating_sub(1 + raws),
        look_alikes: photos.len() - versions,
        no_thumbnail: found.no_thumbnail,
        uncompared: found.uncompared,
    }
}

/// What tells versions apart, a line each: file name (unless thumbnails show
/// it already), type with dimensions and size, when it was saved, location.
/// Every photo gets the same lines, so rows stay level.
fn similar_caption(photo: &db::Photo, filename: &str, names_shown: bool) -> String {
    let mut file = vec![crate::image_format::for_path(&photo.path)
        .map_or("Unknown type", |format| format.name)
        .to_owned()];
    if let (Some(width @ 1..), Some(height @ 1..)) = (photo.width, photo.height) {
        file.push(format!("{width} × {height}"));
    }
    if let Some(size @ 1..) = photo.size_bytes {
        file.push(crate::infobar::format_size(size));
    }
    let saved = photo
        .mtime
        .and_then(|time| chrono::DateTime::from_timestamp(time, 0))
        .map_or("Saved: unknown".to_owned(), |time| {
            let time = time.with_timezone(&chrono::Local);
            time.format("Saved %d %b %Y, %H:%M").to_string()
        });
    let mut lines = vec![
        file.join(" · "),
        saved,
        short_location(photo.folder_path.as_deref().unwrap_or_default()),
    ];
    if !names_shown {
        lines.insert(0, filename.to_owned());
    }
    lines.join("\n")
}

/// The end of a folder's path, where versions differ: `…/2026/Shoot/export`.
/// The whole path is in the thumbnail's tooltip.
fn short_location(folder: &str) -> String {
    const SHOWN: usize = 3;
    let (share, path) = match folder.split_once("://") {
        // A share's first part is its server, not a folder.
        Some((_, path)) => (true, path),
        None => (false, folder),
    };
    let names = path
        .split('/')
        .filter(|name| !name.is_empty())
        .collect::<Vec<_>>();
    if names.len() <= SHOWN && !share {
        return folder.to_owned();
    }
    format!("…/{}", names[names.len().saturating_sub(SHOWN)..].join("/"))
}

/// The photos Export Album writes: the whole album under the library's
/// format and RAW+JPEG pairing settings, like opening it, but without the
/// session's browsing filters (toolbar rating, metadata filters, search).
/// Sorted by name.
pub(super) fn album_export_photos(connection: &Connection, album_id: i64) -> Vec<db::Photo> {
    let request = PhotoListRequest {
        filter: SidebarFilter::Album(album_id),
        scope: db::BrowseScope {
            destination: db::Destination::Album(album_id),
            ..db::BrowseScope::default()
        },
        sort: PhotoSort {
            field: SortField::Name,
            direction: SortDirection::Ascending,
        },
        favorites_only: false,
    };
    photo_list(connection, &request)
        .map(|list| list.photos)
        .unwrap_or_default()
}

/// Whether `request` shows any photo: the same membership as [`photo_list`]
/// without ordering it (collection navigation's search for the next
/// non-empty page).
pub(super) fn photo_list_has_photos(connection: &Connection, request: &PhotoListRequest) -> bool {
    members(connection, request).is_some_and(|(photos, ..)| !photos.is_empty())
}

/// The photos, their pairing mode, and what the Files check found.
fn members(
    connection: &Connection,
    request: &PhotoListRequest,
) -> Option<(Vec<db::Photo>, RawJpegPairMode, Found)> {
    let mut photos = collection_photos(connection, request.filter, &request.scope)?;
    if request.favorites_only {
        photos.retain(|photo| photo.favorite);
    }
    retain_enabled_formats(connection, &mut photos);
    // The RAW and the JPEG of one shot are what a similar search is for.
    let pair_mode = if crate::similar::queried_photo(&request.scope.search).is_some() {
        RawJpegPairMode::Both
    } else {
        crate::image_format::raw_jpeg_pair_mode(connection)
    };
    crate::image_format::retain_raw_jpeg_pair_mode(&mut photos, pair_mode);
    if request.search_is_empty() {
        limit_recently_added(connection, request.filter, &mut photos);
    }
    let found = apply_files_check(&mut photos, &request.scope);
    Some((photos, pair_mode, found))
}

/// The photos the database returns for `scope` (taken for `filter`), in no
/// particular order, before
/// format, RAW+JPEG, Recently Added and Files filtering. `None` for
/// destinations that show no photo grid (Albums, Collages, Library).
fn collection_photos(
    connection: &Connection,
    filter: SidebarFilter,
    scope: &db::BrowseScope,
) -> Option<Vec<db::Photo>> {
    if scope.search.is_empty() && matches!(filter, SidebarFilter::Albums | SidebarFilter::Collages | SidebarFilter::Library) {
        return None;
    }
    // Every list is ordered below, after filtering.
    Some(db::browse_photos_unordered(connection, scope).unwrap_or_default())
}

fn limit_recently_added(
    connection: &Connection,
    filter: SidebarFilter,
    photos: &mut Vec<db::Photo>,
) {
    if filter != SidebarFilter::RecentlyAdded {
        return;
    }
    // Select the newest files first; the order step restores the chosen order.
    sort_photos(
        photos,
        PhotoSort {
            field: SortField::DateAdded,
            direction: SortDirection::Descending,
        },
    );
    photos.truncate(db::recently_added_limit(connection));
}

/// The Files choice SQL cannot express, checked on the loaded photos
/// ([`db::FilesChoice::retain`]). Stored ratings are already in the query.
/// Runs on the list's worker thread: Missing and Corrupt touch the disk.
fn apply_files_check(photos: &mut Vec<db::Photo>, scope: &db::BrowseScope) -> Found {
    scope
        .files_check()
        .map_or_else(Found::default, |choice| choice.retain(photos))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::window::RATING_FILTER_SETTING_KEY;

    const BY_NAME: PhotoSort = PhotoSort {
        field: SortField::Name,
        direction: SortDirection::Ascending,
    };

    /// Folders /lib and /lib/sub; a RAW+JPEG pair (a.NEF, a.jpg), PNGs, ratings,
    /// favourites, added times, an edit history and a Smart Album of 5 stars.
    fn library() -> Connection {
        let c = Connection::open_in_memory().unwrap();
        c.execute_batch(db::SCHEMA).unwrap();
        c.execute_batch(
            "INSERT INTO folders(id,path,name,parent_id) VALUES (1,'/lib','lib',NULL),(2,'/lib/sub','sub',1);
             INSERT INTO photos(id,path,folder_id,rating,favorite,added_at,taken_at) VALUES
               (1,'/lib/a.NEF',1,5,1,10,'2024-01-05'),
               (2,'/lib/a.jpg',1,5,0,11,'2024-01-05'),
               (3,'/lib/b.png',1,0,1,12,'2024-01-04'),
               (4,'/lib/sub/c.jpg',2,3,0,13,'2024-01-03'),
               (5,'/lib/sub/d.png',2,0,1,14,'2024-01-02');
             INSERT INTO editing_events(id,action,edited_at) VALUES (1,'Edit',1),(2,'Edit',2);
             INSERT INTO recently_edited(photo_id,event_id,edited_at) VALUES (4,1,1),(3,2,2);",
        )
        .unwrap();
        let columns: Vec<String> = c
            .prepare("PRAGMA table_info(albums)")
            .unwrap()
            .query_map([], |row| row.get(1))
            .unwrap()
            .collect::<rusqlite::Result<_>>()
            .unwrap();
        if !columns.iter().any(|name| name == "rules") {
            c.execute("ALTER TABLE albums ADD COLUMN rules TEXT", [])
                .unwrap();
        }
        c.execute(
            "INSERT INTO albums(id,name,rules) VALUES (7,'Best','{\"categories\":{},\"rating\":\"5\"}')",
            [],
        )
        .unwrap();
        c
    }

    #[test]
    fn similar_photos_are_the_whole_set_closest_first_whatever_filter_is_on() {
        let c = library();
        c.execute_batch(
            "UPDATE photos SET camera='NIKON Z 5', taken_at='2024-01-05 10-00-00' WHERE id IN (1,2,4);
             UPDATE photos SET path='/lib/DSC_0044.NEF' WHERE id=1;
             UPDATE photos SET path='/lib/DSC_0044.jpg' WHERE id=2;
             UPDATE photos SET path='/lib/sub/DSC_0044_edit.jpg' WHERE id=4;",
        )
        .unwrap();
        // Filters that keep none of them, and pairing that hides the RAW.
        db::set_setting(&c, RATING_FILTER_SETTING_KEY, "duplicates").unwrap();
        let mut filters = db::filters::Filters::default();
        filters.toggle(db::filters::Field::Camera, "Canon".into(), true);
        filters.save(&c).unwrap();
        crate::image_format::set_raw_jpeg_pair_mode(&c, RawJpegPairMode::PreferJpeg).unwrap();
        let search = crate::similar::query(4, "DSC_0044_edit.jpg");
        let request = PhotoListRequest::for_view(&c, SidebarFilter::Favorites, &search, BY_NAME);
        assert_eq!(ids(&c, &request), [4, 1, 2]);
        let list = photo_list(&c, &request).unwrap();
        assert!(list
            .photos
            .iter()
            .all(|photo| photo.section == Some("Versions of this photo")));
        // The other photos of the library have no thumbnails here.
        assert_eq!(
            list.heading,
            ResultHeading::Similar {
                name: "DSC_0044_edit.jpg".into(),
                raws: 1,
                others: 1,
                look_alikes: 0,
                no_thumbnail: true,
                uncompared: 2,
            }
        );
        let mut photo = list.photos[0].clone();
        photo.width = Some(4000);
        photo.height = Some(2500);
        photo.size_bytes = Some(1_300_000);
        photo.mtime = None;
        assert_eq!(
            similar_caption(&photo, "a.jpg", false),
            "a.jpg\nJPEG · 4000 × 2500 · 1.3 MB\nSaved: unknown\n/lib/sub"
        );
        assert!(similar_caption(&photo, "a.jpg", true).starts_with("JPEG"));
        assert_eq!(
            short_location("nfs://nas/mnt/2026/Shoot/export"),
            "…/2026/Shoot/export"
        );
    }

    fn ids(connection: &Connection, request: &PhotoListRequest) -> Vec<i64> {
        photo_list(connection, request)
            .unwrap()
            .photos
            .iter()
            .map(|photo| photo.id)
            .collect()
    }

    fn view(connection: &Connection, filter: SidebarFilter) -> PhotoListRequest {
        PhotoListRequest::for_view(connection, filter, "", BY_NAME)
    }

    #[test]
    fn every_destination_lists_its_members_in_display_order() {
        let c = library();
        for (filter, expected) in [
            // By name (case-insensitive): a.jpg, a.NEF, b.png, c.jpg, d.png.
            (SidebarFilter::All, vec![2, 1, 3, 4, 5]),
            (SidebarFilter::Favorites, vec![1, 3, 5]),
            (SidebarFilter::Ratings, vec![2, 1, 4]),
            (SidebarFilter::Rating(3), vec![4]),
            // The Smart Album's saved rule, not the toolbar.
            (SidebarFilter::Album(7), vec![2, 1]),
            // History keeps its most recent edit first, whatever the sort.
            (SidebarFilter::History, vec![3, 4]),
            // The Folder stream: sections in folder order (/lib, then /lib/sub).
            (SidebarFilter::Folder(2), vec![2, 1, 3, 4, 5]),
        ] {
            assert_eq!(ids(&c, &view(&c, filter)), expected, "{filter:?}");
        }
        assert!(photo_list(&c, &view(&c, SidebarFilter::Albums)).is_none());
        assert!(photo_list(&c, &view(&c, SidebarFilter::Library)).is_none());
        // A search is library-wide and sorted, History included.
        let search = PhotoListRequest::for_view(&c, SidebarFilter::History, "sub", BY_NAME);
        assert_eq!(ids(&c, &search), [4, 5]);
    }

    #[test]
    fn formats_pairing_and_the_toolbar_rating_apply_everywhere() {
        let c = library();
        crate::image_format::set_enabled(
            &c,
            crate::image_format::for_path("x.png").unwrap(),
            false,
        )
        .unwrap();
        crate::image_format::set_raw_jpeg_pair_mode(&c, RawJpegPairMode::PreferRaw).unwrap();
        db::set_setting(&c, RATING_FILTER_SETTING_KEY, "5").unwrap();
        let list = photo_list(&c, &view(&c, SidebarFilter::All)).unwrap();
        // PNGs hidden, the pair collapsed to its RAW, the toolbar keeps 5 stars.
        assert_eq!(
            list.photos.iter().map(|photo| photo.id).collect::<Vec<_>>(),
            [1]
        );
        assert_eq!(list.pair_mode, RawJpegPairMode::PreferRaw);
        assert!(
            list.pair_folders.is_empty(),
            "only the Folder stream offers the toggle"
        );
        crate::image_format::set_raw_jpeg_pair_mode(&c, RawJpegPairMode::PreferJpeg).unwrap();
        assert_eq!(ids(&c, &view(&c, SidebarFilter::Album(7))), [2]);
        // Ratings ignores the toolbar rating (round-three bug 1).
        db::set_setting(&c, RATING_FILTER_SETTING_KEY, "unrated").unwrap();
        assert_eq!(ids(&c, &view(&c, SidebarFilter::Ratings)), [2, 4]);
    }

    #[test]
    fn album_export_takes_the_whole_album_paired_but_not_browsing_filters() {
        let c = library();
        db::set_setting(&c, RATING_FILTER_SETTING_KEY, "unrated").unwrap();
        crate::image_format::set_raw_jpeg_pair_mode(&c, RawJpegPairMode::Both).unwrap();
        let ids = |c: &Connection| -> Vec<i64> {
            album_export_photos(c, 7)
                .iter()
                .map(|photo| photo.id)
                .collect()
        };
        // The toolbar rating would hide the album's 5-star photos; export
        // keeps them. Both halves of the pair while both are shown.
        assert_eq!(ids(&c), [2, 1]);
        crate::image_format::set_raw_jpeg_pair_mode(&c, RawJpegPairMode::PreferJpeg).unwrap();
        assert_eq!(ids(&c), [2]);
        assert!(album_export_photos(&c, 99).is_empty());
    }

    #[test]
    fn recently_added_keeps_the_newest_then_sorts_and_only_without_a_search() {
        let c = library();
        db::set_setting(&c, db::RECENTLY_ADDED_LIMIT_SETTING_KEY, "2").unwrap();
        // The two newest (5, then 4), shown by name.
        assert_eq!(ids(&c, &view(&c, SidebarFilter::RecentlyAdded)), [4, 5]);
        let search = PhotoListRequest::for_view(&c, SidebarFilter::RecentlyAdded, "lib", BY_NAME);
        assert_eq!(ids(&c, &search).len(), 5);
    }

    #[test]
    fn navigation_pages_are_one_folder_sorted_flat_with_favourites_kept() {
        let c = library();
        let page = |favorites_only| PhotoListRequest {
            filter: SidebarFilter::Folder(2),
            scope: db::BrowseScope {
                destination: db::Destination::Folder(2),
                ..db::BrowseScope::default()
            },
            sort: PhotoSort {
                field: SortField::Name,
                direction: SortDirection::Descending,
            },
            favorites_only,
        };
        // Not the stream: only /lib/sub, in the chosen order.
        assert_eq!(ids(&c, &page(false)), [5, 4]);
        assert_eq!(ids(&c, &page(true)), [5]);
        assert!(photo_list_has_photos(&c, &page(true)));
        let empty = PhotoListRequest {
            scope: db::BrowseScope {
                rating: db::RatingFilter::One,
                ..page(false).scope
            },
            ..page(false)
        };
        assert!(!photo_list_has_photos(&c, &empty));
    }

    #[test]
    fn folder_stream_offers_the_pair_toggle_for_paired_folders() {
        let c = library();
        c.execute("UPDATE folders SET raw_jpeg_pair_count=1 WHERE id=1", [])
            .unwrap();
        let stream = photo_list(&c, &view(&c, SidebarFilter::Folder(1))).unwrap();
        assert_eq!(stream.pair_folders, HashSet::from([1]));
    }

    #[test]
    fn missing_filter_keeps_absent_originals_of_reachable_sources_only() {
        let directory =
            std::env::temp_dir().join(format!("pic-missing-filter-{}", std::process::id()));
        std::fs::create_dir_all(&directory).unwrap();
        let present = directory.join("present.jpg");
        std::fs::write(&present, [0xff, 0xd8, 0xff, 0xe0]).unwrap();
        let gone = directory.join("gone.jpg");
        let offline = directory.join("offline/away.jpg");
        let c = Connection::open_in_memory().unwrap();
        c.execute_batch(db::SCHEMA).unwrap();
        c.execute_batch("INSERT INTO folders(id,path,name) VALUES (1,'/online','online'),(2,'/offline','offline');")
            .unwrap();
        for (id, folder, path) in [(1, 1, &present), (2, 1, &gone), (3, 2, &offline)] {
            c.execute(
                "INSERT INTO photos(id,folder_id,path) VALUES (?1,?2,?3)",
                rusqlite::params![id, folder, path.to_str().unwrap()],
            )
            .unwrap();
        }
        // Folder 2's imported source is unreachable: its photo is Offline, not Missing.
        crate::source::replace_folder_availability(std::collections::HashMap::from([
            (1, true),
            (2, false),
        ]));
        db::set_setting(&c, RATING_FILTER_SETTING_KEY, "missing").unwrap();
        let missing = ids(&c, &view(&c, SidebarFilter::All));
        db::set_setting(&c, RATING_FILTER_SETTING_KEY, "offline").unwrap();
        let offline_ids = ids(&c, &view(&c, SidebarFilter::All));
        db::set_setting(&c, RATING_FILTER_SETTING_KEY, "online").unwrap();
        let mut online = ids(&c, &view(&c, SidebarFilter::All));
        online.sort_unstable();
        crate::source::replace_folder_availability(std::collections::HashMap::new());
        std::fs::remove_dir_all(directory).unwrap();
        assert_eq!(missing, [2]);
        assert_eq!(offline_ids, [3]);
        assert_eq!(online, [1, 2]);
    }

    #[test]
    fn corrupt_filter_uses_the_same_status_as_the_badge() {
        let directory =
            std::env::temp_dir().join(format!("pic-corrupt-filter-{}", std::process::id()));
        std::fs::create_dir_all(&directory).unwrap();
        let good_path = directory.join("good.jpg");
        let bad_path = directory.join("bad.jpg");
        std::fs::write(&good_path, [0xff, 0xd8, 0xff, 0xe0]).unwrap();
        std::fs::write(&bad_path, b"not image data").unwrap();
        let c = Connection::open_in_memory().unwrap();
        c.execute_batch(db::SCHEMA).unwrap();
        for (id, path) in [(1, &good_path), (2, &bad_path)] {
            c.execute(
                "INSERT INTO photos(id,path) VALUES (?1,?2)",
                rusqlite::params![id, path.to_str().unwrap()],
            )
            .unwrap();
        }
        db::set_setting(&c, RATING_FILTER_SETTING_KEY, "corrupt").unwrap();
        assert_eq!(ids(&c, &view(&c, SidebarFilter::All)), [2]);
        std::fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn history_switch_keeps_the_chosen_kind_and_counts_every_kind() {
        let c = library();
        // Photo 3 is a collage; photo 4 an edited photo. Newest edit first.
        c.execute(
            "INSERT INTO collage_projects(photo_id,draft) VALUES (3,'{}')",
            [],
        )
        .unwrap();
        let counts = |kind: db::HistoryKind| {
            db::set_setting(&c, db::browse_scope::HISTORY_KIND_SETTING, kind.key()).unwrap();
            let list = photo_list(&c, &view(&c, SidebarFilter::History)).unwrap();
            let ids: Vec<i64> = list.photos.iter().map(|photo| photo.id).collect();
            (ids, list.history.unwrap())
        };
        let state = |kind| HistorySwitchState {
            kind,
            all: 2,
            collages: 1,
            photos: 1,
            drafts: 0,
        };
        assert_eq!(
            counts(db::HistoryKind::All),
            (vec![3, 4], state(db::HistoryKind::All))
        );
        assert_eq!(
            counts(db::HistoryKind::Collages),
            (vec![3], state(db::HistoryKind::Collages))
        );
        assert_eq!(
            counts(db::HistoryKind::Photos),
            (vec![4], state(db::HistoryKind::Photos))
        );
        // A collage that was never exported counts, but is no photo.
        db::save_collage(&c, None, "{}").unwrap();
        let with_draft = |kind| HistorySwitchState {
            all: 3,
            collages: 2,
            drafts: 1,
            ..state(kind)
        };
        for (kind, photos, cards) in [
            (db::HistoryKind::All, vec![3, 4], HistoryCards::Row),
            (db::HistoryKind::Collages, vec![3], HistoryCards::Row),
            (db::HistoryKind::Photos, vec![4], HistoryCards::Off),
        ] {
            assert_eq!(counts(kind), (photos, with_draft(kind)));
            assert_eq!(with_draft(kind).cards(), cards, "{kind:?}");
            assert_eq!(state(kind).cards(), HistoryCards::Off);
        }
        c.execute("DELETE FROM collage_projects", []).unwrap();
        let (photos, only_drafts) = counts(db::HistoryKind::Collages);
        assert_eq!((photos, only_drafts.cards()), (vec![], HistoryCards::Page));
        // A search, or another destination, has no switch.
        let search = PhotoListRequest::for_view(&c, SidebarFilter::History, "c", BY_NAME);
        assert!(photo_list(&c, &search).unwrap().history.is_none());
        assert!(photo_list(&c, &view(&c, SidebarFilter::All))
            .unwrap()
            .history
            .is_none());
    }

    #[test]
    fn history_sorts_like_the_library_and_by_date_edited() {
        let c = library();
        // b.png (3) edited now, c.jpg (4) an hour ago, d.png (5) 40 days ago.
        let now = chrono::Local::now().timestamp_millis();
        let hour = 60 * 60 * 1000;
        c.execute_batch(&format!(
            "UPDATE recently_edited SET edited_at={now} WHERE photo_id=3;
             UPDATE recently_edited SET edited_at={} WHERE photo_id=4;
             INSERT INTO recently_edited(photo_id,event_id,edited_at) VALUES (5,1,{});",
            now - hour,
            now - 40 * 24 * hour
        ))
        .unwrap();
        let history = |field, direction| {
            let sort = PhotoSort { field, direction };
            ids(
                &c,
                &PhotoListRequest::for_view(&c, SidebarFilter::History, "", sort),
            )
        };
        use SortDirection::{Ascending, Descending};
        assert_eq!(history(SortField::DateEdited, Descending), [3, 4, 5]);
        assert_eq!(history(SortField::DateEdited, Ascending), [5, 4, 3]);
        // Any other sort orders the whole list, as in the Library.
        assert_eq!(history(SortField::Name, Descending), [5, 4, 3]);
    }
}
