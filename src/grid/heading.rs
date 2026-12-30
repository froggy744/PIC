//! **Group heading**: what stands above a group of photos, a folder or a date.
//!
//! Pure. To try other details on the second line, change `FOLDER_DETAILS` or
//! `DATE_DETAILS`: their order is the order on screen. A new detail is one
//! `Detail` and its text in `Detail::of`. `heading_widgets` shows the words,
//! `css/components/group_headings.css` has the look.

use std::path::Path;

use chrono::{Datelike, NaiveDate};

use super::{format_count, GroupMode};
use crate::photo_object::PhotoObject;

/// The second line of a folder's heading. The last one is shortened first in
/// a narrow window.
const FOLDER_DETAILS: &[Detail] = &[Detail::Count, Detail::Taken, Detail::Parent];
/// The second line of a date's heading, and of History's and Similar's.
const DATE_DETAILS: &[Detail] = &[Detail::Count];
const BETWEEN: &str = "  ·  ";

/// Both lines and the bar beside them, in px.
pub(super) const TEXT_HEIGHT: f64 = 40.0;
/// From the row above to the heading, and from the heading to its photos.
const ABOVE: f64 = 28.0;
const ABOVE_FIRST: f64 = 14.0;
const BELOW: f64 = 16.0;

#[derive(Clone, Copy)]
enum Detail {
    /// "3 photos"
    Count,
    /// "12 – 14 Dec 2026", from the first photo taken to the last.
    Taken,
    /// "Pictures / showcase", where the folder is.
    Parent,
}

impl Detail {
    /// `None` leaves the detail out.
    fn of(self, photos: &[PhotoObject]) -> Option<String> {
        match self {
            Self::Count => {
                let noun = if photos.len() == 1 { "photo" } else { "photos" };
                Some(format!("{} {noun}", format_count(photos.len())))
            }
            Self::Taken => taken(photos).map(|(first, last)| span(first, last)),
            Self::Parent => {
                let folder = folder_of(photos.first()?);
                if folder.is_empty() {
                    return Some("Outside your folders".into());
                }
                parent(&folder, dirs::home_dir().as_deref())
            }
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct Heading {
    pub title: String,
    pub details: String,
    /// The folder's full path, shown on hover.
    pub path: Option<String>,
}

/// The heading of the group `photos`, which is called `title`.
pub(super) fn heading(title: &str, mode: GroupMode, photos: &[PhotoObject]) -> Heading {
    let folder = mode == GroupMode::Folder;
    let details = if folder { FOLDER_DETAILS } else { DATE_DETAILS };
    Heading {
        title: title.to_owned(),
        details: details
            .iter()
            .filter_map(|detail| detail.of(photos))
            .collect::<Vec<_>>()
            .join(BETWEEN),
        path: photos
            .first()
            .filter(|_| folder)
            .map(|photo| readable(&folder_of(photo)))
            .filter(|path| !path.is_empty()),
    }
}

/// The heading's place in its layout.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Space {
    pub above: f64,
    pub below: f64,
}

impl Space {
    /// Around the heading of `section`. The layout's own rows already leave
    /// `after_row` free below them and `before_row` above.
    pub fn of(section: usize, after_row: f64, before_row: f64) -> Self {
        let above = if section == 0 {
            ABOVE_FIRST
        } else {
            ABOVE - after_row
        };
        Self {
            above,
            below: BELOW - before_row,
        }
    }

    pub fn height(self) -> f64 {
        self.above + TEXT_HEIGHT + self.below
    }
}

/// The folder `photo` is in; empty when it has no usable path. A photo the
/// library keeps without a folder, such as a saved collage, still has a path.
pub(super) fn folder_of(photo: &PhotoObject) -> String {
    photo
        .folder_path()
        .filter(|folder| !folder.is_empty())
        .unwrap_or_else(|| {
            photo.with_path(|path| {
                path.rsplit_once('/')
                    .map(|(folder, _)| folder.to_owned())
                    .unwrap_or_default()
            })
        })
}

/// The first and last day the photos were taken. Photos without a date taken
/// are left out; the file's own date is no substitute.
fn taken(photos: &[PhotoObject]) -> Option<(NaiveDate, NaiveDate)> {
    // The date leads every stored form ("2026-12-14T..."), and sorts as text.
    let mut first: Option<String> = None;
    let mut last: Option<String> = None;
    let day = |text: &str| NaiveDate::parse_from_str(text, "%Y-%m-%d").ok();
    for photo in photos {
        photo.with_taken_at(|value| {
            let Some(text) = value.and_then(|value| value.get(..10)) else {
                return;
            };
            let earlier = first.as_deref().is_none_or(|first| text < first);
            let later = last.as_deref().is_none_or(|last| text > last);
            if (earlier || later) && day(text).is_some_and(|day| day.year() > 1) {
                if earlier {
                    first = Some(text.to_owned());
                }
                if later {
                    last = Some(text.to_owned());
                }
            }
        });
    }
    Some((day(&first?)?, day(&last?)?))
}

/// As short as the two days allow.
fn span(first: NaiveDate, last: NaiveDate) -> String {
    let end = last.format("%-d %b %Y");
    if first == last {
        end.to_string()
    } else if first.year() != last.year() {
        format!("{} – {}", first.year(), last.year())
    } else if first.month() != last.month() {
        format!("{} – {}", first.format("%b"), last.format("%b %Y"))
    } else {
        format!("{} – {end}", first.day())
    }
}

/// The folders above `folder`, without the part every path starts with: the
/// home folder, or where Linux mounts a drive.
fn parent(folder: &str, home: Option<&Path>) -> Option<String> {
    let folder = readable(folder);
    let folder = folder.trim_end_matches('/');
    let home = home.and_then(Path::to_str).unwrap_or_default();
    let above = folder.rsplit_once('/')?.0;
    let inside = |root: &str| {
        above
            .strip_prefix(root)
            .filter(|rest| !root.is_empty() && (rest.is_empty() || rest.starts_with('/')))
    };
    let mounted = |root: &str| {
        // "/run/media/<user>/<drive>/..."
        inside(root).map(|rest| {
            rest.trim_start_matches('/')
                .split_once('/')
                .map_or("", |p| p.1)
        })
    };
    let shown = inside(home)
        .or_else(|| mounted("/run/media"))
        .or_else(|| mounted("/media"))
        .or_else(|| inside("/mnt"))
        .or_else(|| above.split_once("://").map(|(_, rest)| rest))
        .unwrap_or(above);
    let names: Vec<_> = shown.split('/').filter(|name| !name.is_empty()).collect();
    (!names.is_empty()).then(|| names.join(" / "))
}

/// A network folder's path with its "%20" as spaces.
fn readable(folder: &str) -> String {
    if !crate::db::is_remote_path(folder) {
        return folder.to_owned();
    }
    glib::uri_unescape_string(folder, None::<&str>)
        .map_or_else(|| folder.to_owned(), |text| text.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn photo(path: &str, folder: Option<&str>, taken: Option<&str>) -> PhotoObject {
        glib::Object::builder::<PhotoObject>()
            .property("path", path)
            .property("folder-path", folder)
            .property("taken-at", taken)
            .build()
    }

    #[test]
    fn a_folder_says_how_many_when_and_where() {
        let folder = "/srv/photos/PNG";
        let photos = [
            photo(
                "/srv/photos/PNG/a.png",
                Some(folder),
                Some("2026-12-14T09:00:00+02:00"),
            ),
            photo(
                "/srv/photos/PNG/b.png",
                Some(folder),
                Some("2026-12-12 10:00:00"),
            ),
            photo("/srv/photos/PNG/c.png", Some(folder), None),
            photo(
                "/srv/photos/PNG/d.png",
                Some(folder),
                Some("0000-00-00 00:00:00"),
            ),
        ];
        let shown = heading("PNG", GroupMode::Folder, &photos);
        assert_eq!(shown.title, "PNG");
        assert_eq!(
            shown.details,
            "4 photos  ·  12 – 14 Dec 2026  ·  srv / photos"
        );
        assert_eq!(shown.path.as_deref(), Some(folder));

        let undated = heading("PNG", GroupMode::Folder, &photos[2..3]);
        assert_eq!(undated.details, "1 photo  ·  srv / photos");
        let date = heading("Dec 2026", GroupMode::Month, &photos);
        assert_eq!((date.details.as_str(), date.path), ("4 photos", None));
    }

    /// A saved collage is in the library without a folder.
    #[test]
    fn a_photo_without_a_folder_is_named_by_its_path() {
        assert_eq!(
            folder_of(&photo("/srv/Pictures/collage.jpg", None, None)),
            "/srv/Pictures"
        );
        let lost = heading(
            "Other locations",
            GroupMode::Folder,
            &[photo("", None, None)],
        );
        assert_eq!(lost.details, "1 photo  ·  Outside your folders");
        assert_eq!(lost.path, None);
    }

    #[test]
    fn days_are_written_as_short_as_they_can_be() {
        let day = |y, m, d| NaiveDate::from_ymd_opt(y, m, d).unwrap();
        for (first, last, text) in [
            (day(2026, 12, 4), day(2026, 12, 4), "4 Dec 2026"),
            (day(2026, 12, 4), day(2026, 12, 14), "4 – 14 Dec 2026"),
            (day(2026, 10, 30), day(2026, 12, 14), "Oct – Dec 2026"),
            (day(2024, 12, 31), day(2026, 1, 1), "2024 – 2026"),
        ] {
            assert_eq!(span(first, last), text);
        }
    }

    #[test]
    fn a_path_starts_where_people_start_reading_it() {
        let home = Some(Path::new("/home/me"));
        for (folder, text) in [
            (
                "/home/me/Pictures/showcase/PNG",
                Some("Pictures / showcase"),
            ),
            ("/home/me/Pictures", None),
            ("/home/melanie/Pictures", Some("home / melanie")),
            ("/run/media/me/CARD/DCIM/100", Some("CARD / DCIM")),
            ("/mnt/disk/2026", Some("disk")),
            ("smb://nas/My%20photos/2026", Some("nas / My photos")),
        ] {
            assert_eq!(parent(folder, home).as_deref(), text, "{folder}");
        }
    }

    #[test]
    fn the_space_around_a_heading_counts_what_the_rows_leave() {
        let next = Space::of(1, 12.0, 6.0);
        assert_eq!((next.above + 12.0, next.below + 6.0), (28.0, 16.0));
        assert_eq!(Space::of(1, 0.0, 0.0).height(), 28.0 + TEXT_HEIGHT + 16.0);
        // Nothing stands above the first heading.
        assert_eq!(Space::of(0, 12.0, 6.0).above, 14.0);
    }
}
