//! The photo sort: which sort each destination shows, what grouping follows
//! from it, and how photos are ordered under it, for every list that orders
//! them (the photo list, the Folder stream, the viewer's search list and the
//! date browser's month).
//!
//! History keeps its own sort (default Date edited, newest first, which shows
//! its edit-date sections); every other destination shares the Library sort.
//! The toolbar's Sort menu is only an adapter: it shows [`saved_sort`] and
//! [`offers`], and turns clicks into [`choose_field`] / [`choose_group`].
//!
//! Each photo is read once into a [`SortKey`] for the chosen field; keys are
//! compared, never photos. Catalog rows (`db::Photo`) and gallery objects
//! (`PhotoObject`) produce the same key, so a sort means the same order on
//! every surface.

use std::cmp::Ordering;

use rusqlite::Connection;

use super::{
    PhotoSort, SortDirection, SortField, HISTORY_SORT_DIRECTION_SETTING_KEY,
    HISTORY_SORT_FIELD_SETTING_KEY, SORT_DIRECTION_SETTING_KEY, SORT_FIELD_SETTING_KEY,
};
use crate::db;
use crate::grid::{group_label, history_group_label, GroupDate, GroupMode};
use crate::photo_object::PhotoObject;
use crate::sidebar::SidebarFilter;

/// The settings `filter`'s sort is saved under: History's own, or the
/// Library's.
fn setting_keys(filter: SidebarFilter) -> (&'static str, &'static str) {
    if filter == SidebarFilter::History {
        (
            HISTORY_SORT_FIELD_SETTING_KEY,
            HISTORY_SORT_DIRECTION_SETTING_KEY,
        )
    } else {
        (SORT_FIELD_SETTING_KEY, SORT_DIRECTION_SETTING_KEY)
    }
}

/// The saved sort `filter` shows.
pub(super) fn saved_sort(connection: &Connection, filter: SidebarFilter) -> PhotoSort {
    let (field_key, direction_key) = setting_keys(filter);
    let text = |key| db::setting(connection, key).ok().flatten();
    let field = match text(field_key) {
        Some(field) => SortField::from_key(&field),
        None if filter == SidebarFilter::History => SortField::DateEdited,
        None => SortField::DateTaken,
    };
    PhotoSort {
        field,
        direction: SortDirection::from_key(&text(direction_key).unwrap_or_default()),
    }
}

/// Saves `sort` as `filter`'s sort.
pub(super) fn save_sort(connection: &Connection, filter: SidebarFilter, sort: PhotoSort) {
    let (field_key, direction_key) = setting_keys(filter);
    for (key, value) in [
        (field_key, sort.field.key()),
        (direction_key, sort.direction.key()),
    ] {
        if let Err(error) = db::set_setting(connection, key, value) {
            eprintln!("Could not save photo sort: {error}");
        }
    }
}

/// A photo change that can move a photo within a sorted list.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Reorder {
    Renamed,
    Rated,
    Edited,
}

/// Whether `change` can move a photo in a list sorted by `field`.
pub(super) fn reorders(field: SortField, change: Reorder) -> bool {
    matches!(
        (field, change),
        (SortField::Name, Reorder::Renamed)
            | (SortField::Rating, Reorder::Rated)
            | (SortField::DateEdited, Reorder::Edited)
    )
}

/// Whether the Sort menu offers `field` on `filter`: Date edited is
/// History's own.
pub(super) fn offers(filter: SidebarFilter, field: SortField) -> bool {
    field != SortField::DateEdited || filter == SidebarFilter::History
}

/// Whether Group by applies to `filter`: the Library views and History.
pub(super) fn group_by_applies(filter: SidebarFilter) -> bool {
    matches!(
        filter,
        SidebarFilter::All
            | SidebarFilter::Favorites
            | SidebarFilter::Ratings
            | SidebarFilter::Rating(_)
            | SidebarFilter::RecentlyAdded
            | SidebarFilter::History
    )
}

/// The date a chronological group reads under `sort`, if it has one.
pub(super) fn group_date_for_sort(sort: PhotoSort) -> Option<GroupDate> {
    match sort.field {
        SortField::DateTaken => Some(GroupDate::Taken),
        SortField::DateAdded => Some(GroupDate::Added),
        _ => None,
    }
}

/// Where `photo` is in a gallery sorted by `field`, in a word or two that stay
/// the same for a while: the month, the rating. `way`: how far down, 0 to 1.
pub(super) fn place_in(field: SortField, photo: &PhotoObject, way: f64) -> String {
    match field {
        SortField::DateTaken => group_label(photo, GroupMode::Month, GroupDate::Taken),
        // Sorted by when PIC added it (seconds), not by the file's own time,
        // which `GroupDate::Added` reads.
        SortField::DateAdded => history_group_label(photo.added_at() * 1000),
        SortField::DateEdited => history_group_label(photo.edited_at()),
        SortField::Rating => match photo.rating() {
            stars @ 1.. => "★".repeat(stars as usize),
            _ => "Unrated".into(),
        },
        SortField::Name => photo.filename(),
        SortField::FileSize | SortField::Dimensions => format!("{:.0} %", way * 100.0),
    }
}

/// The sort and Group by after the user picks `field`. Name, size, rating
/// and dimensions cannot form a chronological group sequence, so they return
/// Group by to None; Date edited keeps it (History has its own sections).
pub(super) fn choose_field(
    sort: PhotoSort,
    group: GroupMode,
    field: SortField,
) -> (PhotoSort, GroupMode) {
    let sort = PhotoSort { field, ..sort };
    let group = if field != SortField::DateEdited && group_date_for_sort(sort).is_none() {
        GroupMode::None
    } else {
        group
    };
    (sort, group)
}

/// The sort and Group by after the user picks `group`: a chronological group
/// under a non-date sort switches the sort to Date taken.
pub(super) fn choose_group(sort: PhotoSort, group: GroupMode) -> (PhotoSort, GroupMode) {
    if group != GroupMode::None && group_date_for_sort(sort).is_none() {
        (
            PhotoSort {
                field: SortField::DateTaken,
                ..sort
            },
            group,
        )
    } else {
        (sort, group)
    }
}

/// How `filter`'s gallery groups under `sort` and the chosen Group by.
pub(super) fn grouping(
    filter: SidebarFilter,
    sort: PhotoSort,
    group: GroupMode,
    search_is_empty: bool,
) -> (GroupMode, GroupDate) {
    if !search_is_empty {
        return (GroupMode::None, GroupDate::Taken);
    }
    // Folder browsing is one continuous stream with in-flow folder headers.
    if matches!(filter, SidebarFilter::Folder(_)) {
        return (GroupMode::Folder, GroupDate::Taken);
    }
    // History sorted by Date edited shows its edit-date sections.
    if filter == SidebarFilter::History && sort.field == SortField::DateEdited {
        return (GroupMode::History, GroupDate::Taken);
    }
    if group_by_applies(filter) && group != GroupMode::None {
        return (group, group_date_for_sort(sort).unwrap_or(GroupDate::Taken));
    }
    (GroupMode::None, GroupDate::Taken)
}

/// What one photo is ordered by under one field.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct SortKey {
    primary: Primary,
    /// Ties fall back to the path, case ignored, always ascending.
    path: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Primary {
    /// A missing value sorts last in either direction.
    Number(Option<(i128, i64)>),
    Text(Option<String>),
}

/// The fields a sort reads, borrowed from either photo representation.
struct Fields<'a> {
    id: i64,
    path: &'a str,
    taken_at: Option<&'a str>,
    added_at: i64,
    edited_at: i64,
    rating: i32,
    size_bytes: Option<i64>,
    width: Option<i64>,
    height: Option<i64>,
}

impl SortKey {
    pub(super) fn of_photo(photo: &db::Photo, field: SortField) -> Self {
        Self::of(
            field,
            Fields {
                id: photo.id,
                path: &photo.path,
                taken_at: photo.taken_at.as_deref(),
                added_at: photo.added_at,
                edited_at: photo.edited_at,
                rating: photo.rating,
                size_bytes: photo.size_bytes,
                width: photo.width,
                height: photo.height,
            },
        )
    }

    pub(super) fn of_object(photo: &PhotoObject, field: SortField) -> Self {
        let path = photo.path();
        let taken_at = photo.taken_at();
        // The object stores a missing number as 0.
        let known = |value: i64| (value > 0).then_some(value);
        Self::of(
            field,
            Fields {
                id: photo.id(),
                path: &path,
                taken_at: taken_at.as_deref(),
                added_at: photo.added_at(),
                edited_at: photo.edited_at(),
                rating: photo.rating(),
                size_bytes: known(photo.size_bytes()),
                width: known(photo.width()),
                height: known(photo.height()),
            },
        )
    }

    fn of(field: SortField, photo: Fields<'_>) -> Self {
        let number = |value: i64| Primary::Number(Some((i128::from(value), 0)));
        let primary = match field {
            SortField::DateEdited => number(photo.edited_at),
            SortField::DateTaken => Primary::Text(photo.taken_at.map(str::to_owned)),
            // Photos added together keep their import order.
            SortField::DateAdded => Primary::Number(Some((i128::from(photo.added_at), photo.id))),
            SortField::Rating => number(i64::from(photo.rating)),
            SortField::Name => {
                Primary::Text(Some(crate::source::filename(photo.path).to_lowercase()))
            }
            SortField::FileSize => {
                Primary::Number(photo.size_bytes.map(|size| (i128::from(size), 0)))
            }
            SortField::Dimensions => Primary::Number(match (photo.width, photo.height) {
                (Some(width), Some(height)) if width > 0 && height > 0 => {
                    Some((i128::from(width) * i128::from(height), 0))
                }
                _ => None,
            }),
        };
        Self {
            primary,
            path: photo.path.to_lowercase(),
        }
    }

    /// The order of two photos' keys under `direction`.
    pub(super) fn compare(&self, other: &Self, direction: SortDirection) -> Ordering {
        fn present_first<T: Ord>(
            left: &Option<T>,
            right: &Option<T>,
            direction: SortDirection,
        ) -> Ordering {
            match (left, right) {
                (Some(left), Some(right)) => match direction {
                    SortDirection::Ascending => left.cmp(right),
                    SortDirection::Descending => right.cmp(left),
                },
                (Some(_), None) => Ordering::Less,
                (None, Some(_)) => Ordering::Greater,
                (None, None) => Ordering::Equal,
            }
        }
        let primary = match (&self.primary, &other.primary) {
            (Primary::Number(left), Primary::Number(right)) => {
                present_first(left, right, direction)
            }
            (Primary::Text(left), Primary::Text(right)) => present_first(left, right, direction),
            _ => Ordering::Equal,
        };
        primary.then_with(|| self.path.cmp(&other.path))
    }
}

/// Orders `photos` by `sort`.
pub(super) fn sort_photos(photos: &mut [db::Photo], sort: PhotoSort) {
    sort_photos_within(photos, sort, |_| ());
}

/// Orders `photos` by `section` first (e.g. the Folder stream's folder
/// rank), then by `sort` inside each section.
pub(super) fn sort_photos_within<S: Ord>(
    photos: &mut [db::Photo],
    sort: PhotoSort,
    section: impl Fn(&db::Photo) -> S,
) {
    let mut keyed = photos
        .iter()
        .enumerate()
        .map(|(index, photo)| (section(photo), SortKey::of_photo(photo, sort.field), index))
        .collect::<Vec<_>>();
    keyed.sort_by(|left, right| {
        left.0
            .cmp(&right.0)
            .then_with(|| left.1.compare(&right.1, sort.direction))
    });
    // destination[i]: where the photo now at i belongs.
    let mut destination = vec![0; photos.len()];
    for (position, (_, _, source)) in keyed.into_iter().enumerate() {
        destination[source] = position;
    }
    for index in 0..photos.len() {
        while destination[index] != index {
            let target = destination[index];
            photos.swap(index, target);
            destination.swap(index, target);
        }
    }
}

/// Orders `indices` into `photos` by `sort` (the date browser's month).
pub(super) fn sort_object_indices(indices: &mut [usize], photos: &[PhotoObject], sort: PhotoSort) {
    let mut keyed = indices
        .iter()
        .map(|&index| (SortKey::of_object(&photos[index], sort.field), index))
        .collect::<Vec<_>>();
    keyed.sort_by(|left, right| left.0.compare(&right.0, sort.direction));
    for (slot, (_, index)) in indices.iter_mut().zip(keyed) {
        *slot = index;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn photo(id: i64, path: &str) -> db::Photo {
        db::Photo {
            id,
            path: path.to_owned(),
            ..db::Photo::default()
        }
    }

    fn settings() -> Connection {
        let connection = Connection::open_in_memory().unwrap();
        connection
            .execute_batch("CREATE TABLE settings(key TEXT PRIMARY KEY, value TEXT NOT NULL);")
            .unwrap();
        connection
    }

    #[test]
    fn the_scroll_label_says_what_the_gallery_is_sorted_by() {
        let photo: PhotoObject = gtk4::glib::Object::builder()
            .property("filename", "DSC_1.NEF")
            .property("taken-at", "2024-05-17 10:00:00")
            .property("rating", 4)
            .build();
        for (field, says) in [
            (SortField::DateTaken, "May 2024"),
            (SortField::Rating, "★★★★"),
            (SortField::Name, "DSC_1.NEF"),
            (SortField::FileSize, "62 %"),
        ] {
            assert_eq!(place_in(field, &photo, 0.62), says);
        }
        photo.set_rating(0);
        assert_eq!(place_in(SortField::Rating, &photo, 0.0), "Unrated");
    }

    #[test]
    fn history_keeps_its_own_sort_and_defaults_to_date_edited() {
        use SidebarFilter::{All, Favorites, History};
        let connection = settings();
        let by = |field, direction| PhotoSort { field, direction };
        assert_eq!(
            saved_sort(&connection, History),
            by(SortField::DateEdited, SortDirection::Descending)
        );
        assert_eq!(
            saved_sort(&connection, All),
            by(SortField::DateTaken, SortDirection::Descending)
        );
        save_sort(
            &connection,
            Favorites,
            by(SortField::Name, SortDirection::Ascending),
        );
        save_sort(
            &connection,
            History,
            by(SortField::Rating, SortDirection::Descending),
        );
        // Every Library view shares one sort; History's is its own.
        assert_eq!(
            saved_sort(&connection, All),
            by(SortField::Name, SortDirection::Ascending)
        );
        assert_eq!(
            saved_sort(&connection, History),
            by(SortField::Rating, SortDirection::Descending)
        );
        assert!(offers(History, SortField::DateEdited));
        assert!(!offers(All, SortField::DateEdited));
    }

    #[test]
    fn the_sort_decides_the_grouping_and_resets_group_by_where_it_cannot_apply() {
        use GroupMode::{Day, History as EditSections, Month};
        use SidebarFilter::{Albums, All, History};
        let by = |field| PhotoSort {
            field,
            direction: SortDirection::Descending,
        };
        // History by Date edited: its edit-date sections, whatever Group by says.
        assert_eq!(
            grouping(History, by(SortField::DateEdited), Day, true).0,
            EditSections
        );
        // History by any other date sort groups like the Library.
        assert_eq!(
            grouping(History, by(SortField::DateAdded), Month, true),
            (Month, GroupDate::Added)
        );
        assert_eq!(
            grouping(All, by(SortField::DateTaken), Day, true),
            (Day, GroupDate::Taken)
        );
        assert_eq!(
            grouping(All, by(SortField::DateTaken), Day, false).0,
            GroupMode::None
        );
        assert_eq!(
            grouping(Albums, by(SortField::DateTaken), Day, true).0,
            GroupMode::None
        );
        // A non-date sort returns Group by to None; Date edited keeps it.
        assert_eq!(
            choose_field(by(SortField::DateTaken), Day, SortField::Name).1,
            GroupMode::None
        );
        assert_eq!(
            choose_field(by(SortField::DateTaken), Day, SortField::DateEdited).1,
            Day
        );
        // A chronological group under a non-date sort switches to Date taken.
        assert_eq!(
            choose_group(by(SortField::Name), Day).0.field,
            SortField::DateTaken
        );
        assert_eq!(
            choose_group(by(SortField::Name), GroupMode::None).0.field,
            SortField::Name
        );
    }

    /// One order per field, the same for catalog rows and gallery objects.
    #[test]
    fn every_surface_orders_photos_the_same_way() {
        let mut photos = vec![
            photo(1, "/p/b.JPG"),
            photo(2, "/p/A.jpg"),
            photo(3, "/p/c.jpg"),
        ];
        photos[0].taken_at = Some("2024-01-01 10:00:00".into());
        photos[1].taken_at = Some("2022-01-01 10:00:00".into());
        photos[0].added_at = 5;
        photos[1].added_at = 5;
        photos[2].added_at = 1;
        photos[0].edited_at = 30;
        photos[1].edited_at = 10;
        photos[2].edited_at = 20;
        photos[0].size_bytes = Some(10);
        photos[2].size_bytes = Some(30);
        photos[0].width = Some(10);
        photos[0].height = Some(10);
        photos[1].width = Some(100);
        photos[1].height = Some(10);
        photos[0].rating = 2;
        photos[2].rating = 5;
        let objects = photos
            .iter()
            .map(PhotoObject::from_photo)
            .collect::<Vec<_>>();
        use SortDirection::{Ascending, Descending};
        for (field, direction, expected) in [
            (SortField::Name, Ascending, [2, 1, 3]),
            (SortField::DateTaken, Descending, [1, 2, 3]),
            (SortField::DateTaken, Ascending, [2, 1, 3]),
            (SortField::DateAdded, Ascending, [3, 1, 2]),
            (SortField::DateEdited, Descending, [1, 3, 2]),
            (SortField::Rating, Descending, [3, 1, 2]),
            (SortField::FileSize, Descending, [3, 1, 2]),
            (SortField::Dimensions, Descending, [2, 1, 3]),
        ] {
            let sort = PhotoSort { field, direction };
            let mut rows = photos.clone();
            sort_photos(&mut rows, sort);
            let row_ids = rows.iter().map(|photo| photo.id).collect::<Vec<_>>();
            let mut indices = vec![0, 1, 2];
            sort_object_indices(&mut indices, &objects, sort);
            let object_ids = indices.iter().map(|&i| objects[i].id()).collect::<Vec<_>>();
            assert_eq!(row_ids, expected, "{field:?} {direction:?}");
            assert_eq!(object_ids, expected, "{field:?} {direction:?} (objects)");
        }
    }
}
