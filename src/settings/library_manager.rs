//! Library Manager decisions (issue #284), with no GTK.
//!
//! The Library Manager page in Settings shows every registered library as a
//! table. This module decides what the table shows: each row's status
//! (the **open** library, available, offline, missing), its counts, which
//! rows a search and a view (all, favourites, archived) keep, their order for
//! a sort column, and which commands the selection allows. The GTK adapter in
//! `library_manager_widgets.rs` only draws these values and forwards clicks.
//!
//! Two different libraries matter at once: the **open** library (the one PIC
//! is browsing, `LibraryRow::open`) and the **selected** row (what the
//! toolbar and the inspector act on). Commands that would close the open
//! library's catalogue under it (Remove Library) are refused for the open row.

use std::cmp::Ordering;

use crate::db::library_stats::LibraryStats;
use crate::db::{LibraryAvailability, LibraryEntry};

/// What is known about one library's catalogue so far.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StatsState {
    /// Not probed yet, or a probe is queued.
    Loading,
    /// Read now, or from the cache at an unchanged file signature.
    Ready(LibraryStats),
    /// The database is there but could not be read.
    Failed(String),
    /// The database is not present (offline or missing).
    Unavailable,
}

/// One row of the library table.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LibraryRow {
    pub entry: LibraryEntry,
    /// The library PIC is browsing now.
    pub open: bool,
    /// `None` until the first probe answers.
    pub availability: Option<LibraryAvailability>,
    pub stats: StatsState,
}

/// The single status a row shows, in its Status column and inspector.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum LibraryStatus {
    Open,
    Available,
    Checking,
    Unreadable,
    Offline,
    Missing,
}

impl LibraryStatus {
    pub fn label(self) -> &'static str {
        match self {
            Self::Open => "Open",
            Self::Available => "Available",
            Self::Checking => "Checking…",
            Self::Unreadable => "Unreadable",
            Self::Offline => "Offline",
            Self::Missing => "Missing",
        }
    }

    /// One sentence for the inspector and the row tooltip.
    pub fn explanation(self) -> &'static str {
        match self {
            Self::Open => "Current library",
            Self::Available => "Ready to open.",
            Self::Checking => "Checking the database…",
            Self::Unreadable => "Database unreadable",
            Self::Offline => {
                "Drive or network folder offline"
            }
            Self::Missing => "Database file missing",
        }
    }

    /// CSS class for the status pill; the colours come from the theme.
    pub fn css_class(self) -> &'static str {
        match self {
            Self::Open => "library-status-open",
            Self::Available => "library-status-available",
            Self::Checking => "library-status-checking",
            Self::Unreadable | Self::Missing => "library-status-error",
            Self::Offline => "library-status-offline",
        }
    }
}

impl LibraryRow {
    pub fn new(entry: LibraryEntry, open: bool) -> Self {
        Self {
            entry,
            open,
            availability: None,
            stats: StatsState::Loading,
        }
    }

    pub fn status(&self) -> LibraryStatus {
        match self.availability {
            Some(LibraryAvailability::Offline) => LibraryStatus::Offline,
            Some(LibraryAvailability::Missing) => LibraryStatus::Missing,
            _ if matches!(self.stats, StatsState::Failed(_)) => LibraryStatus::Unreadable,
            _ if self.open => LibraryStatus::Open,
            Some(LibraryAvailability::Present) => LibraryStatus::Available,
            None => LibraryStatus::Checking,
        }
    }

    pub fn stats(&self) -> Option<&LibraryStats> {
        match &self.stats {
            StatsState::Ready(stats) => Some(stats),
            _ => None,
        }
    }

    pub fn photos(&self) -> Option<u64> {
        self.stats().map(|stats| stats.photos)
    }

    pub fn folders(&self) -> Option<u64> {
        self.stats().map(|stats| stats.folders)
    }
}

/// Which libraries the table lists.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum LibraryScope {
    /// Every library that is not archived, plus the open one.
    #[default]
    Libraries,
    Favorites,
    Archived,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SortColumn {
    #[default]
    Name,
    Description,
    Photos,
    Folders,
    Status,
}

impl SortColumn {
    const KEYS: [(SortColumn, &'static str); 5] = [
        (SortColumn::Name, "name"),
        (SortColumn::Description, "description"),
        (SortColumn::Photos, "photos"),
        (SortColumn::Folders, "folders"),
        (SortColumn::Status, "status"),
    ];

    fn key(self) -> &'static str {
        Self::KEYS
            .iter()
            .find(|(column, _)| *column == self)
            .map(|(_, key)| *key)
            .unwrap_or("name")
    }

    fn from_key(key: &str) -> Option<Self> {
        Self::KEYS
            .iter()
            .find(|(_, candidate)| *candidate == key)
            .map(|(column, _)| *column)
    }
}

/// Library Manager view preferences, saved in the open library's settings
/// table like the main window's own view state. Each records only what the
/// user chose; responsive hiding is applied on top and never saved.
pub const DESCRIPTION_COLUMN_SETTING_KEY: &str = "library-manager-description-column";
pub const SORT_SETTING_KEY: &str = "library-manager-sort";

/// The stored form of a table sort, e.g. "photos descending".
pub fn sort_setting(view: &TableView) -> String {
    format!(
        "{} {}",
        view.sort.key(),
        if view.descending {
            "descending"
        } else {
            "ascending"
        }
    )
}

/// The sort column and direction a stored value names; `None` for anything
/// else, so a damaged value falls back to the default order.
pub fn parse_sort_setting(value: &str) -> Option<(SortColumn, bool)> {
    let (column, direction) = value.trim().split_once(' ')?;
    let descending = match direction {
        "ascending" => false,
        "descending" => true,
        _ => return None,
    };
    Some((SortColumn::from_key(column)?, descending))
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct TableView {
    pub search: String,
    pub scope: LibraryScope,
    pub sort: SortColumn,
    pub descending: bool,
}

impl TableView {
    /// A click on a column header: the same column flips the direction, a
    /// new column sorts ascending (counts sort largest first).
    pub fn sort_by(&mut self, column: SortColumn) {
        if self.sort == column {
            self.descending = !self.descending;
        } else {
            self.sort = column;
            self.descending = matches!(column, SortColumn::Photos | SortColumn::Folders);
        }
    }
}

fn in_scope(row: &LibraryRow, scope: LibraryScope) -> bool {
    match scope {
        LibraryScope::Libraries => !row.entry.archived || row.open,
        LibraryScope::Favorites => row.entry.favorite,
        LibraryScope::Archived => row.entry.archived,
    }
}

fn matches_search(row: &LibraryRow, search: &str) -> bool {
    let words: Vec<String> = search.split_whitespace().map(str::to_lowercase).collect();
    if words.is_empty() {
        return true;
    }
    let haystack = format!(
        "{}\n{}\n{}",
        row.entry.name,
        row.entry.description,
        row.entry.path.display()
    )
    .to_lowercase();
    words.iter().all(|word| haystack.contains(word.as_str()))
}

fn compare(a: &LibraryRow, b: &LibraryRow, column: SortColumn) -> Ordering {
    let name = |row: &LibraryRow| row.entry.name.to_lowercase();
    match column {
        SortColumn::Name => Ordering::Equal,
        SortColumn::Description => a
            .entry
            .description
            .to_lowercase()
            .cmp(&b.entry.description.to_lowercase()),
        SortColumn::Photos => a.photos().cmp(&b.photos()),
        SortColumn::Folders => a.folders().cmp(&b.folders()),
        SortColumn::Status => a.status().cmp(&b.status()),
    }
    .then_with(|| name(a).cmp(&name(b)))
    .then_with(|| a.entry.path.cmp(&b.entry.path))
}

/// The indexes of `rows` the table shows, in display order.
pub fn visible_rows(rows: &[LibraryRow], view: &TableView) -> Vec<usize> {
    let mut shown: Vec<usize> = (0..rows.len())
        .filter(|&index| in_scope(&rows[index], view.scope))
        .filter(|&index| matches_search(&rows[index], &view.search))
        .collect();
    shown.sort_by(|&a, &b| {
        let order = compare(&rows[a], &rows[b], view.sort);
        if view.descending {
            order.reverse()
        } else {
            order
        }
    });
    shown
}

/// The page heading's aggregate figures and the filter tabs' counts.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Totals {
    /// Every registered library.
    pub libraries: usize,
    /// Photos and folders across the libraries whose stats are known.
    pub photos: u64,
    pub folders: u64,
    /// Offline, missing or unreadable libraries.
    pub attention: usize,
    /// Some library's stats are still being read.
    pub loading: bool,
    /// What each filter tab lists.
    pub listed: usize,
    pub favourites: usize,
    pub archived: usize,
}

pub fn totals(rows: &[LibraryRow]) -> Totals {
    let count = |scope| rows.iter().filter(|row| in_scope(row, scope)).count();
    Totals {
        libraries: rows.len(),
        photos: rows.iter().filter_map(LibraryRow::photos).sum(),
        folders: rows.iter().filter_map(LibraryRow::folders).sum(),
        attention: rows
            .iter()
            .filter(|row| {
                matches!(
                    row.status(),
                    LibraryStatus::Offline | LibraryStatus::Missing | LibraryStatus::Unreadable
                )
            })
            .count(),
        loading: rows.iter().any(|row| row.stats == StatsState::Loading),
        listed: count(LibraryScope::Libraries),
        favourites: count(LibraryScope::Favorites),
        archived: count(LibraryScope::Archived),
    }
}

/// "May 2019 – Feb 2021" from stored capture dates (`YYYY-MM-DD…`); one
/// month when both ends fall in it; `None` without readable dates.
pub fn date_range_text(first: Option<&str>, last: Option<&str>) -> Option<String> {
    const MONTHS: [&str; 12] = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    let month = |date: &str| -> Option<String> {
        let year: u32 = date.get(0..4)?.parse().ok()?;
        let month: usize = date.get(5..7)?.parse().ok()?;
        let name = MONTHS.get(month.checked_sub(1)?)?;
        Some(format!("{name} {year}"))
    };
    match (first.and_then(month), last.and_then(month)) {
        (Some(first), Some(last)) if first == last => Some(first),
        (Some(first), Some(last)) => Some(format!("{first} – {last}")),
        (Some(one), None) | (None, Some(one)) => Some(one),
        (None, None) => None,
    }
}

/// The file-type breakdown the inspector draws: the `limit - 1` largest
/// types, then "Other" for the rest, each with its share of all photos.
pub fn file_type_shares(types: &[(String, u64)], limit: usize) -> Vec<(String, u64, f64)> {
    let total: u64 = types.iter().map(|(_, count)| count).sum();
    if total == 0 || limit == 0 {
        return Vec::new();
    }
    let share = |count: u64| count as f64 / total as f64;
    if types.len() <= limit {
        return types
            .iter()
            .map(|(name, count)| (name.clone(), *count, share(*count)))
            .collect();
    }
    let mut shown: Vec<(String, u64, f64)> = types[..limit - 1]
        .iter()
        .map(|(name, count)| (name.clone(), *count, share(*count)))
        .collect();
    let other: u64 = types[limit - 1..].iter().map(|(_, count)| count).sum();
    shown.push(("Other".to_owned(), other, share(other)));
    shown
}

/// How many of `columns` equal-width columns each file type spans in the
/// inspector's segmented distribution bar: proportional to its share, at
/// least one for every type with photos, and `columns` in total.
pub fn segment_spans(shares: &[(String, u64, f64)], columns: u32) -> Vec<u32> {
    if shares.is_empty() || (columns as usize) < shares.len() {
        return Vec::new();
    }
    let mut spans: Vec<i64> = shares
        .iter()
        .map(|(_, _, share)| ((share * columns as f64).round() as i64).max(1))
        .collect();
    let difference = columns as i64 - spans.iter().sum::<i64>();
    // The largest segment absorbs the rounding, so small types keep their
    // visible sliver.
    if let Some(largest) = (0..spans.len()).max_by_key(|&index| spans[index]) {
        spans[largest] = (spans[largest] + difference).max(1);
    }
    spans.into_iter().map(|span| span as u32).collect()
}

/// A share as the legend prints it: "66%", or "<1%" for a type that has
/// photos but rounds to nothing.
pub fn share_text(share: f64) -> String {
    if share > 0.0 && share < 0.005 {
        "<1%".to_owned()
    } else {
        format!("{:.0}%", share * 100.0)
    }
}

/// Which toolbar, menu and keyboard commands the selection allows.
/// The Library Manager's commands: action name (in the `libraries` action
/// group) and the label menus and buttons show. Settings search finds the
/// Libraries page by these labels, so a rename here reaches both.
pub const COMMAND_LABELS: &[(&str, &str)] = &[
    ("new", "New library…"),
    ("add-existing", "Add existing library…"),
    ("restore", "Restore from backup…"),
    ("open", "Open library"),
    ("properties", "Properties"),
    ("rename", "Rename…"),
    ("favorite", "Favourite"),
    ("archive", "Archived"),
    ("backup", "Back up…"),
    ("export-metadata", "Export metadata…"),
    ("show-in-files", "Show in Files"),
    ("copy-path", "Copy database path"),
    ("show-db-files", "Show database files…"),
    ("remove", "Remove library…"),
    ("remove-others", "Remove other libraries…"),
    ("show-description", "Description column"),
    ("maintenance", "Library maintenance…"),
];

/// The label for a command in [`COMMAND_LABELS`].
pub fn command_label(action: &str) -> &'static str {
    COMMAND_LABELS
        .iter()
        .find(|(name, _)| *name == action)
        .map(|(_, label)| *label)
        .unwrap_or_else(|| panic!("no label for library command {action}"))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct RowCommands {
    pub open: bool,
    pub rename: bool,
    pub remove: bool,
    pub backup: bool,
    pub export_metadata: bool,
    pub show_in_files: bool,
    pub favorite: bool,
    pub archive: bool,
}

pub fn commands(row: Option<&LibraryRow>) -> RowCommands {
    let Some(row) = row else {
        return RowCommands::default();
    };
    let status = row.status();
    let present = row.availability == Some(LibraryAvailability::Present);
    RowCommands {
        open: !row.open && present && status != LibraryStatus::Unreadable,
        rename: true,
        remove: !row.open,
        backup: present && status != LibraryStatus::Unreadable,
        export_metadata: present && status != LibraryStatus::Unreadable,
        show_in_files: row.availability != Some(LibraryAvailability::Offline),
        favorite: true,
        archive: !row.open,
    }
}

/// The libraries the InfoBar's quick switcher lists: the open library first,
/// then favourites, then the rest, each group by name A to Z (case ignored);
/// archived libraries are left out unless open.
pub fn switcher_entries(libraries: Vec<LibraryEntry>, open_id: Option<&str>) -> Vec<LibraryEntry> {
    let mut listed: Vec<LibraryEntry> = libraries
        .into_iter()
        .filter(|library| !library.archived || open_id == Some(library.id.as_str()))
        .collect();
    listed.sort_by_cached_key(|library| {
        (
            open_id != Some(library.id.as_str()),
            !library.favorite,
            library.name.to_lowercase(),
        )
    });
    listed
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn entry(name: &str, description: &str) -> LibraryEntry {
        LibraryEntry {
            id: name.to_lowercase(),
            name: name.to_owned(),
            description: description.to_owned(),
            path: PathBuf::from(format!("/libraries/{}.db", name.to_lowercase())),
            last_automatic_backup: None,
            last_backup_signature: None,
            favorite: false,
            archived: false,
        }
    }

    fn ready(entry: LibraryEntry, photos: u64, folders: u64) -> LibraryRow {
        LibraryRow {
            entry,
            open: false,
            availability: Some(LibraryAvailability::Present),
            stats: StatsState::Ready(LibraryStats {
                photos,
                folders,
                ..LibraryStats::default()
            }),
        }
    }

    fn names(rows: &[LibraryRow], view: &TableView) -> Vec<String> {
        visible_rows(rows, view)
            .into_iter()
            .map(|index| rows[index].entry.name.clone())
            .collect()
    }

    #[test]
    fn date_ranges_read_as_months() {
        assert_eq!(
            date_range_text(Some("2019-05-01 10:00:00"), Some("2021-02-03")),
            Some("May 2019 – Feb 2021".to_owned())
        );
        assert_eq!(
            date_range_text(Some("2020-07-01"), Some("2020-07-30")),
            Some("Jul 2020".to_owned())
        );
        assert_eq!(date_range_text(Some("garbage"), None), None);
        assert_eq!(
            date_range_text(None, Some("2001-12-31")),
            Some("Dec 2001".to_owned())
        );
    }

    #[test]
    fn file_types_fold_the_tail_into_other() {
        let types = vec![
            ("JPEG".to_owned(), 60),
            ("RAW".to_owned(), 30),
            ("PNG".to_owned(), 6),
            ("GIF".to_owned(), 4),
        ];
        let shares = file_type_shares(&types, 3);
        let names: Vec<&str> = shares.iter().map(|(name, _, _)| name.as_str()).collect();
        assert_eq!(names, ["JPEG", "RAW", "Other"]);
        assert_eq!(shares[2].1, 10);
        assert!((shares[0].2 - 0.6).abs() < 1e-9);
        assert_eq!(file_type_shares(&types, 4).len(), 4);
        assert!(file_type_shares(&[], 4).is_empty());
    }

    #[test]
    fn sort_settings_round_trip_and_reject_damaged_values() {
        for (sort, descending) in [
            (SortColumn::Name, false),
            (SortColumn::Description, true),
            (SortColumn::Photos, true),
            (SortColumn::Folders, false),
            (SortColumn::Status, true),
        ] {
            let view = TableView {
                sort,
                descending,
                ..TableView::default()
            };
            assert_eq!(
                parse_sort_setting(&sort_setting(&view)),
                Some((sort, descending))
            );
        }
        assert_eq!(parse_sort_setting(""), None);
        assert_eq!(parse_sort_setting("photos sideways"), None);
        assert_eq!(parse_sort_setting("colour ascending"), None);
    }

    #[test]
    fn totals_add_up_known_counts_and_flag_libraries_needing_attention() {
        let mut favourite = entry("Fav", "");
        favourite.favorite = true;
        let mut archived = entry("Old", "");
        archived.archived = true;
        let mut offline = LibraryRow::new(entry("Drive", ""), false);
        offline.availability = Some(LibraryAvailability::Offline);
        offline.stats = StatsState::Unavailable;
        let checking = LibraryRow::new(entry("New", ""), false);
        let rows = vec![
            ready(favourite, 10, 2),
            ready(archived, 5, 1),
            offline,
            checking,
        ];
        let totals = totals(&rows);
        assert_eq!(totals.libraries, 4);
        assert_eq!((totals.photos, totals.folders), (15, 3));
        assert_eq!(totals.attention, 1);
        assert!(totals.loading);
        assert_eq!(
            (totals.listed, totals.favourites, totals.archived),
            (3, 1, 1)
        );
    }

    #[test]
    fn segments_fill_the_bar_and_keep_tiny_types_visible() {
        let types = vec![
            ("JPEG".to_owned(), 9_959),
            ("RAW".to_owned(), 5_152),
            ("PNG".to_owned(), 39),
            ("TIFF".to_owned(), 12),
            ("GIF".to_owned(), 3),
        ];
        let shares = file_type_shares(&types, 5);
        let spans = segment_spans(&shares, 100);
        assert_eq!(spans.iter().sum::<u32>(), 100);
        assert!(spans.iter().all(|&span| span >= 1));
        assert!(spans[0] > spans[1] && spans[1] > spans[2]);
        assert!(segment_spans(&[], 100).is_empty());
        assert_eq!(share_text(0.66), "66%");
        assert_eq!(share_text(0.002), "<1%");
        assert_eq!(share_text(0.0), "0%");
    }

    #[test]
    fn status_distinguishes_open_available_offline_missing_and_unreadable() {
        let mut row = LibraryRow::new(entry("Family", ""), false);
        assert_eq!(row.status(), LibraryStatus::Checking);
        row.availability = Some(LibraryAvailability::Present);
        assert_eq!(row.status(), LibraryStatus::Available);
        row.open = true;
        assert_eq!(row.status(), LibraryStatus::Open);
        row.open = false;
        row.stats = StatsState::Failed("not a database".into());
        assert_eq!(row.status(), LibraryStatus::Unreadable);
        row.availability = Some(LibraryAvailability::Offline);
        assert_eq!(row.status(), LibraryStatus::Offline);
        row.availability = Some(LibraryAvailability::Missing);
        assert_eq!(row.status(), LibraryStatus::Missing);
    }

    #[test]
    fn search_matches_every_word_in_name_description_or_path() {
        let rows = vec![
            ready(entry("Family", "Holidays and birthdays"), 10, 1),
            ready(entry("Work", "Client shoots"), 20, 2),
            ready(entry("Archive2010", "Scans"), 5, 1),
        ];
        let mut view = TableView {
            search: "HOLI birth".into(),
            ..TableView::default()
        };
        assert_eq!(names(&rows, &view), ["Family"]);
        view.search = "archive2010.db".into();
        assert_eq!(names(&rows, &view), ["Archive2010"]);
        view.search = "  ".into();
        assert_eq!(names(&rows, &view).len(), 3);
    }

    #[test]
    fn sorting_by_a_column_and_flipping_it() {
        let rows = vec![
            ready(entry("beta", "b"), 30, 1),
            ready(entry("Alpha", "c"), 10, 3),
            ready(entry("Gamma", "a"), 20, 2),
        ];
        let mut view = TableView::default();
        assert_eq!(names(&rows, &view), ["Alpha", "beta", "Gamma"]);
        view.sort_by(SortColumn::Name);
        assert_eq!(names(&rows, &view), ["Gamma", "beta", "Alpha"]);
        view.sort_by(SortColumn::Photos);
        assert!(view.descending, "counts sort largest first");
        assert_eq!(names(&rows, &view), ["beta", "Gamma", "Alpha"]);
        view.sort_by(SortColumn::Folders);
        assert_eq!(names(&rows, &view), ["Alpha", "Gamma", "beta"]);
        view.sort_by(SortColumn::Description);
        assert_eq!(names(&rows, &view), ["Gamma", "beta", "Alpha"]);
    }

    #[test]
    fn libraries_without_counts_sort_after_counted_ones_when_largest_first() {
        let mut checking = LibraryRow::new(entry("Unknown", ""), false);
        checking.availability = Some(LibraryAvailability::Offline);
        checking.stats = StatsState::Unavailable;
        let rows = vec![checking, ready(entry("Counted", ""), 1, 1)];
        let mut view = TableView::default();
        view.sort_by(SortColumn::Photos);
        assert_eq!(names(&rows, &view), ["Counted", "Unknown"]);
    }

    #[test]
    fn archived_libraries_leave_the_default_view_except_the_open_one() {
        let mut archived = entry("Old", "");
        archived.archived = true;
        let mut open_archived = entry("Current", "");
        open_archived.archived = true;
        let mut favourite = entry("Best", "");
        favourite.favorite = true;
        let mut open_row = ready(open_archived, 1, 1);
        open_row.open = true;
        let rows = vec![
            ready(archived, 1, 1),
            open_row,
            ready(favourite, 1, 1),
            ready(entry("Plain", ""), 1, 1),
        ];
        let mut view = TableView::default();
        assert_eq!(names(&rows, &view), ["Best", "Current", "Plain"]);
        view.scope = LibraryScope::Archived;
        assert_eq!(names(&rows, &view), ["Current", "Old"]);
        view.scope = LibraryScope::Favorites;
        assert_eq!(names(&rows, &view), ["Best"]);
    }

    #[test]
    fn the_open_library_cannot_be_removed_archived_or_reopened() {
        let mut open_row = ready(entry("Open", ""), 1, 1);
        open_row.open = true;
        let open = commands(Some(&open_row));
        assert!(!open.open && !open.remove && !open.archive);
        assert!(open.rename && open.backup && open.favorite);

        let other = commands(Some(&ready(entry("Other", ""), 1, 1)));
        assert!(other.open && other.remove && other.archive && other.backup);
        assert!(open.export_metadata && other.export_metadata);

        let mut offline = LibraryRow::new(entry("Drive", ""), false);
        offline.availability = Some(LibraryAvailability::Offline);
        offline.stats = StatsState::Unavailable;
        let offline = commands(Some(&offline));
        assert!(!offline.open && !offline.backup && !offline.show_in_files);
        assert!(!offline.export_metadata);
        assert!(
            offline.remove && offline.rename,
            "an offline library can still be tidied"
        );

        assert_eq!(commands(None), RowCommands::default());
    }

    #[test]
    fn the_switcher_lists_favourites_first_and_hides_archived_ones() {
        let mut favourite = entry("Fav", "");
        favourite.favorite = true;
        let mut archived = entry("Old", "");
        archived.archived = true;
        let mut open_archived = entry("Now", "");
        open_archived.archived = true;
        let listed = switcher_entries(
            vec![entry("Plain", ""), archived, favourite, open_archived],
            Some("now"),
        );
        let names: Vec<&str> = listed.iter().map(|library| library.name.as_str()).collect();
        assert_eq!(names, ["Now", "Fav", "Plain"]);
    }

    #[test]
    fn the_switcher_lists_the_open_library_first_then_names_a_to_z() {
        let mut star_b = entry("beta", "");
        star_b.favorite = true;
        let mut star_a = entry("Alpha", "");
        star_a.favorite = true;
        let listed = switcher_entries(
            vec![
                entry("Zulu", ""),
                star_b,
                entry("mike", ""),
                entry("Open", ""),
                star_a,
                entry("Charlie", ""),
            ],
            Some("open"),
        );
        let names: Vec<&str> = listed.iter().map(|library| library.name.as_str()).collect();
        assert_eq!(names, ["Open", "Alpha", "beta", "Charlie", "mike", "Zulu"]);
    }
}
