use std::cell::{Cell, RefCell};
use std::cmp::Ordering;
use std::collections::VecDeque;
use std::rc::{Rc, Weak};
use std::time::{Duration, Instant};

use adw::prelude::*;
use gio::prelude::*;
use gtk4 as gtk;
use libadwaita as adw;
use rusqlite::Connection;

use crate::albums_view;
use crate::{db, grid, infobar::InfoBar, lightbox::Lightbox, scanner, sidebar};

mod brand_heading;
mod key_dispatch;
mod metadata_panel;
mod metadata_panel_presentation;
mod navigation_filter;
use navigation_filter::NavigationFilter;
// Compare Mode (candidate 38): the pure session and its GTK adapter.
mod compare_session;
mod compare_widgets;
use compare_widgets::{CompareHooks, CompareWidgets};
mod workspace_session;
mod workspace_session_widgets;
use workspace_session::ReturnRoute;
use workspace_session_widgets::{Workspace, WorkspaceParts};
mod date_browser;
mod local_import;
mod photo_layout;
use photo_layout::{clear_saved_layouts, restore_section_layout, save_section_layout};

mod layout_settle;
use layout_settle::{
    should_defer_inspector_folder_grid_reflow, should_observe_width, WidthSettleGate,
};

mod collection_navigation;
mod collection_navigation_widgets;
use collection_navigation_widgets::{CollectionNavigation, CollectionNavigationParts};
mod activity;
pub(crate) use activity::OperationKind;
mod failure_actions;
mod operation_report;
mod photo_change;
mod photo_change_widgets;
mod photo_list;
mod photo_mark_commands;
mod photo_marks;
pub(crate) fn shutdown_activity_persistence() {
    activity::shutdown_persistence();
}
mod album_list;
mod album_list_widgets;
mod scan_view;
mod scan_view_widgets;
use album_list::AlbumChange;
use album_list_widgets::AlbumList;
use photo_change_widgets::{photo_changed, PhotoChange};
use photo_list::{photo_list, photo_list_has_photos, PhotoList, PhotoListRequest};
mod front_mirrors;
mod front_surface;
mod library_settings;
mod session_state;
mod zoom_slider;
mod zoom_slider_widgets;
pub(crate) use session_state::{choose_compact_sidebar_titles, compact_sidebar_shows_titles};
mod scroll_motion;
use front_surface::{DateBrowser as DateBrowserLevel, Front, FrontSurface};
use photo_marks::{MarkChange, MarkIntent};
use session_state::{
    record as record_session, Entry as SessionEntry, LeaveSnapshot, SessionChange, SessionState,
    Viewport, WindowSize,
};
#[cfg(test)]
use session_state::{
    LAST_VIEW_SETTING_KEY, SIDEBAR_WIDTH_FRACTION_SETTING_KEY, WINDOW_HEIGHT_SETTING_KEY,
    WINDOW_WIDTH_SETTING_KEY,
};
use zoom_slider_widgets::{ZoomSliderWidgets, ZoomSources};
pub(crate) mod open_files;
mod properties_presentation;
mod properties_widgets;
use properties_presentation::PropertiesSurface;
use properties_widgets::PropertiesWidgets;
mod sidebar_presentation;
mod sidebar_widgets;
use sidebar_presentation::{
    clamp_compact_rail_width, compact_rail_shows_labels, SidebarEvent, SidebarMode,
    SIDEBAR_MODE_SETTING_KEY,
};
use sidebar_widgets::{ImmersiveHost, SidebarCells, SidebarWidgetParts, SidebarWidgets};

pub(crate) mod theme;

const THEME_SETTING_KEY: &str = "appearance-theme";

/// Structural edit-mode styling shared by every visual theme.
#[cfg(test)]
pub(crate) const EDIT_PANEL_CSS: &str = crate::css::BASE;
const SORT_FIELD_SETTING_KEY: &str = "photo-sort-field";
const SORT_DIRECTION_SETTING_KEY: &str = "photo-sort-direction";
const RATING_FILTER_SETTING_KEY: &str = crate::db::browse_scope::RATING_SETTING;
const GROUP_MODE_SETTING_KEY: &str = "photo-group-mode";
const GRID_THUMBNAIL_SIZE_SETTING_KEY: &str = "grid-thumbnail-size";
const SIDEBAR_MIN_WIDTH: f64 = 200.0;
const SIDEBAR_MAX_WIDTH: f64 = 600.0;
// Overlay (collapsed) reveal width. libadwaita sizes the collapsed sidebar
// from max-sidebar-width and ignores sidebar-width-fraction entirely, so the
// compact window gets its own cap: half the expanded maximum.
const SIDEBAR_COLLAPSED_DEFAULT_WIDTH: f64 = 300.0;
// Fallback before the first real layout when no thumbnail size is stored.
// A ladder level, so +/- from it stays on the canonical sizes.
const DEFAULT_GRID_THUMBNAIL_SIZE: i32 = 160;
// The historical fixed default. A stored value equal to this means the user
// never picked a size themselves, so they get the new 4-per-row default.
const LEGACY_GRID_THUMBNAIL_SIZE: i32 = 136;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SortField {
    DateTaken,
    DateAdded,
    Rating,
    Name,
    FileSize,
    Dimensions,
}

impl SortField {
    fn key(self) -> &'static str {
        match self {
            Self::DateTaken => "date-taken",
            Self::DateAdded => "date-added",
            Self::Rating => "rating",
            Self::Name => "name",
            Self::FileSize => "file-size",
            Self::Dimensions => "dimensions",
        }
    }

    fn from_key(key: &str) -> Self {
        match key {
            "date-added" => Self::DateAdded,
            "rating" => Self::Rating,
            "name" => Self::Name,
            "file-size" => Self::FileSize,
            "dimensions" => Self::Dimensions,
            _ => Self::DateTaken,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SortDirection {
    Ascending,
    Descending,
}

impl SortDirection {
    fn key(self) -> &'static str {
        match self {
            Self::Ascending => "ascending",
            Self::Descending => "descending",
        }
    }

    fn from_key(key: &str) -> Self {
        if key == "ascending" {
            Self::Ascending
        } else {
            Self::Descending
        }
    }
}

#[derive(Clone, Copy, Debug)]
struct PhotoSort {
    field: SortField,
    direction: SortDirection,
}

/// The toolbar rating choice; it belongs to the browse scope (`db::browse_scope`).
use crate::db::RatingFilter;

fn group_mode_key(mode: grid::GroupMode) -> &'static str {
    match mode {
        grid::GroupMode::None => "none",
        grid::GroupMode::Day => "day",
        grid::GroupMode::Month => "month",
        grid::GroupMode::Year => "year",
        // Folder and History are internal presentation modes and are never
        // persisted as the user's Library grouping preference.
        grid::GroupMode::Folder | grid::GroupMode::History => "none",
    }
}

fn group_mode_from_key(key: &str) -> grid::GroupMode {
    match key {
        "day" => grid::GroupMode::Day,
        "month" => grid::GroupMode::Month,
        "year" => grid::GroupMode::Year,
        _ => grid::GroupMode::None,
    }
}

fn group_date_for_sort(sort: PhotoSort) -> Option<grid::GroupDate> {
    match sort.field {
        SortField::DateTaken => Some(grid::GroupDate::Taken),
        SortField::DateAdded => Some(grid::GroupDate::Added),
        _ => None,
    }
}

fn is_library_filter(filter: sidebar::SidebarFilter) -> bool {
    matches!(
        filter,
        sidebar::SidebarFilter::All
            | sidebar::SidebarFilter::Favorites
            | sidebar::SidebarFilter::Ratings
            | sidebar::SidebarFilter::Rating(_)
            | sidebar::SidebarFilter::RecentlyAdded
    )
}

fn apply_gallery_grouping(
    gallery: &grid::Gallery,
    filter: sidebar::SidebarFilter,
    sort: PhotoSort,
    mode: grid::GroupMode,
    search_is_empty: bool,
) {
    if !search_is_empty {
        gallery.set_favorite_indicators_visible(true);
        gallery.set_grouping(grid::GroupMode::None, grid::GroupDate::Taken);
        return;
    }
    gallery.set_favorite_indicators_visible(filter != sidebar::SidebarFilter::Favorites);

    // Folder browsing is one continuous photo stream. Folder headers are real
    // rows inside that stream, so they scroll away naturally with the photos.
    if matches!(filter, sidebar::SidebarFilter::Folder(_)) {
        gallery.set_grouping(grid::GroupMode::Folder, grid::GroupDate::Taken);
        return;
    }

    // History always buckets by last edit time outside global search.
    if filter == sidebar::SidebarFilter::History {
        gallery.set_grouping(grid::GroupMode::History, grid::GroupDate::Taken);
        return;
    }

    // User-selectable date grouping remains a Library-only feature.
    if is_library_filter(filter) && mode != grid::GroupMode::None {
        let date = group_date_for_sort(sort).unwrap_or(grid::GroupDate::Taken);
        gallery.set_grouping(mode, date);
        return;
    }
    gallery.set_grouping(grid::GroupMode::None, grid::GroupDate::Taken);
}

fn grid_thumbnail_size_from_setting(connection: &Connection) -> Option<i32> {
    db::setting(connection, GRID_THUMBNAIL_SIZE_SETTING_KEY)
        .ok()
        .flatten()
        .and_then(|value| value.parse::<i32>().ok())
        .map(|size| {
            size.clamp(
                grid::ZOOM_LEVELS[0],
                grid::ZOOM_LEVELS[grid::ZOOM_LEVELS.len() - 1],
            )
        })
        // The untouched legacy default is not a real preference.
        .filter(|size| *size != LEGACY_GRID_THUMBNAIL_SIZE)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ScanJobKind {
    Import,
    Refresh,
    FolderRefresh,
    Maintenance,
}

/// Only direct user actions may authorize filesystem discovery/photo scanning.
/// Passive UI and filesystem signals are represented here so they cannot be
/// accidentally mapped onto a scan job later.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PhotoScanRequestReason {
    UserFolderRefresh,
    ManualLibraryRefresh,
    ImportFolder,
    #[cfg(test)]
    FilesystemNotification,
    DebouncedWatchRefresh,
    AvailabilityUpdate,
    #[cfg(test)]
    ProgrammaticSidebarSelection,
}

impl PhotoScanRequestReason {
    fn scan_kind(self) -> Option<ScanJobKind> {
        match self {
            Self::UserFolderRefresh => Some(ScanJobKind::FolderRefresh),
            Self::ManualLibraryRefresh => Some(ScanJobKind::Refresh),
            Self::ImportFolder => Some(ScanJobKind::Import),
            // Raw filesystem signals never cross the scan boundary directly.
            // Only the coalesced/debounced watch request may start a targeted scan.
            Self::DebouncedWatchRefresh => Some(ScanJobKind::FolderRefresh),
            #[cfg(test)]
            Self::FilesystemNotification => None,
            Self::AvailabilityUpdate => None,
            #[cfg(test)]
            Self::ProgrammaticSidebarSelection => None,
        }
    }
}

/// Resolve a watched library folder to the imported root that owns its scan.
/// A discovered subfolder can be watched independently, but scanning still
/// uses the existing imported-root boundary so folder ownership cannot be
/// rewritten by an automatic refresh.
fn watch_scan_root(folders: &[db::Folder], watched_id: i64) -> Option<String> {
    let by_id = folders
        .iter()
        .map(|folder| (folder.id, folder))
        .collect::<std::collections::HashMap<_, _>>();
    let mut current = by_id.get(&watched_id).copied();
    let mut seen = std::collections::HashSet::new();
    while let Some(folder) = current {
        if !seen.insert(folder.id) {
            return None;
        }
        if folder.imported_root {
            return Some(folder.path.clone());
        }
        current = folder.parent_id.and_then(|id| by_id.get(&id).copied());
    }
    None
}

/// What folder watching must observe for the current library.
#[derive(Debug, Default, PartialEq, Eq)]
struct WatchTargets {
    /// Every directory that needs its own monitor, mapped to the imported
    /// root its changes refresh. GIO directory monitors are not recursive, so
    /// a watched folder contributes itself and all its catalogued subfolders.
    monitored: std::collections::HashMap<String, String>,
    /// The folders the user marked as watched that are being observed, mapped
    /// to their imported root. A folder that newly appears here has had no
    /// monitor until now, so it needs one catch-up refresh for changes made
    /// while it was not observed (app closed, drive unmounted, watch off).
    watched: std::collections::HashMap<String, String>,
}

fn watch_targets(folders: &[db::Folder], observable: impl Fn(&db::Folder) -> bool) -> WatchTargets {
    let mut children: std::collections::HashMap<i64, Vec<&db::Folder>> =
        std::collections::HashMap::new();
    for folder in folders {
        if let Some(parent) = folder.parent_id {
            children.entry(parent).or_default().push(folder);
        }
    }
    let mut targets = WatchTargets::default();
    for folder in folders
        .iter()
        .filter(|folder| folder.watched && observable(folder))
    {
        let Some(scan_root) = watch_scan_root(folders, folder.id) else {
            continue;
        };
        targets
            .watched
            .insert(folder.path.clone(), scan_root.clone());
        let mut stack = vec![folder];
        let mut seen = std::collections::HashSet::new();
        while let Some(current) = stack.pop() {
            if !seen.insert(current.id) || !observable(current) {
                continue;
            }
            targets
                .monitored
                .entry(current.path.clone())
                .or_insert_with(|| scan_root.clone());
            if let Some(kids) = children.get(&current.id) {
                stack.extend(kids.iter().copied());
            }
        }
    }
    targets
}

#[derive(Debug)]
struct ScanUiEvent {
    generation: u64,
    event: scanner::ScanEvent,
    queued_at: Instant,
}

#[derive(Debug)]
enum RefreshPrepareEvent {
    LibraryReady {
        generation: u64,
        roots: Result<Vec<String>, String>,
    },
    FolderReady {
        generation: u64,
        path: String,
        imported_root: Result<bool, String>,
    },
}

#[derive(Default)]
struct ScanJobState {
    generation: u64,
    kind: Option<ScanJobKind>,
    pending: VecDeque<String>,
    resume_roots: std::collections::HashSet<String>,
    active: Option<scanner::ScanControl>,
    active_root: Option<String>,
    imported_total: usize,
    failed_total: usize,
    stop_requested: bool,
}

impl ScanJobState {
    /// Leaving a library stops its scan job as Stop does: the running and
    /// queued network imports are paused in that library, so they do not
    /// start again by themselves when the library is opened later.
    fn stop_for_library_switch(&mut self, connection: &Connection) {
        if let Some(active) = self.active.take() {
            active.cancel();
        }
        for root in self.active_root.iter().chain(self.pending.iter()) {
            if let Err(error) = crate::db::pause_network_import(connection, root) {
                eprintln!("Could not save stopped import {root}: {error}");
            }
        }
        self.generation = self.generation.wrapping_add(1);
        self.kind = None;
        self.active_root = None;
        self.pending.clear();
        self.resume_roots.clear();
        self.stop_requested = true;
    }

    fn enqueue_network_import(&mut self, root: String, resume: bool) -> bool {
        if self.active_root.as_ref() == Some(&root) || self.pending.contains(&root) {
            return false;
        }
        self.preempt_maintenance();
        if self.kind.is_none() {
            self.authorize_photo_scan(PhotoScanRequestReason::ImportFolder);
        }
        if resume {
            self.resume_roots.insert(root.clone());
        }
        self.pending.push_back(root);
        true
    }
    fn preempt_maintenance(&mut self) -> bool {
        if self.kind != Some(ScanJobKind::Maintenance) {
            return false;
        }
        if let Some(active) = self.active.take() {
            active.cancel();
        }
        self.active_root = None;
        self.generation = self.generation.wrapping_add(1);
        self.kind = None;
        self.pending.clear();
        self.resume_roots.clear();
        self.stop_requested = false;
        true
    }

    /// Crosses the authorization boundary for photo discovery/scanning.
    /// Passive reasons leave every job field untouched.
    fn authorize_photo_scan(&mut self, reason: PhotoScanRequestReason) -> Option<u64> {
        let kind = reason.scan_kind()?;
        crate::thumbnail::resume_priority_generation();
        if let Some(previous) = self.active.take() {
            previous.cancel();
        }
        self.active_root = None;
        self.generation = self.generation.wrapping_add(1);
        self.kind = Some(kind);
        self.pending.clear();
        self.resume_roots.clear();
        self.imported_total = 0;
        self.failed_total = 0;
        self.stop_requested = false;
        Some(self.generation)
    }
}

fn spawn_tagged_scan(
    root: String,
    database: std::path::PathBuf,
    generation: u64,
    ui_sender: std::sync::mpsc::Sender<ScanUiEvent>,
    resume: bool,
) -> scanner::ScanControl {
    let (scan_sender, scan_receiver) = std::sync::mpsc::channel();
    let control = scanner::spawn_scan_mode(root, database, scan_sender, resume);
    std::thread::spawn(move || {
        let mut terminal_seen = false;
        let mut indexed = 0usize;
        let mut failures = 0usize;
        while let Ok(event) = scan_receiver.recv() {
            match &event {
                scanner::ScanEvent::PhotosIndexed { photos, .. } => indexed += photos.len(),
                scanner::ScanEvent::Failed { .. } => failures += 1,
                scanner::ScanEvent::Finished { .. } | scanner::ScanEvent::Cancelled { .. } => {
                    terminal_seen = true;
                }
                _ => {}
            }
            if ui_sender
                .send(ScanUiEvent {
                    generation,
                    event,
                    queued_at: Instant::now(),
                })
                .is_err()
            {
                return;
            }
        }

        // spawn_scan reports a fatal folder-level error as Failed and then
        // closes its event channel without a Finished event. Synthesize a
        // terminal event so a multi-folder Refresh cannot stall forever.
        if !terminal_seen {
            let _ = ui_sender.send(ScanUiEvent {
                generation,
                event: scanner::ScanEvent::Finished {
                    imported: indexed,
                    failed: failures.max(1),
                },
                queued_at: Instant::now(),
            });
        }
    });
    control
}

#[derive(Clone)]
struct PhotoActionContext {
    connection: Rc<RefCell<Connection>>,
    gallery: Rc<RefCell<Weak<grid::Gallery>>>,
    filter: Rc<NavigationFilter>,
    search: Rc<RefCell<String>>,
    sort: Rc<Cell<PhotoSort>>,
    /// The toolbar rating filter, for photo mark commands.
    rating_filter: Rc<Cell<RatingFilter>>,
    /// Owns the current photo (`InfoBar::current_photo`).
    info: Rc<InfoBar>,
    lightbox: Weak<Lightbox>,
    /// Compare Mode's adapter, for photo changes.
    compare: Weak<CompareWidgets>,
    /// Which surface is in front (`FrontSurface::current`).
    front: Weak<FrontSurface>,
    sidebar: Rc<RefCell<Option<gtk::ScrolledWindow>>>,
    create_album: Rc<dyn Fn()>,
    import_folder: Rc<dyn Fn()>,
    delete_album: Rc<dyn Fn(i64)>,
    on_unavailable: Rc<dyn Fn()>,
    /// The one owner of the album surfaces (sidebar rows, Albums home).
    albums: Rc<AlbumList>,
    navigate_to_folder: Rc<dyn Fn(i64, i64)>,
    open_collage: Rc<dyn Fn(Vec<i64>)>,
    open_edit: Rc<dyn Fn(i64)>,
    edit_clipboard: Rc<RefCell<Option<String>>>,
    /// Same pipeline as the info-bar Export button (size + file type + Stop bar).
    /// Export the selection anchored on the given photo.
    export: Rc<dyn Fn(&crate::photo_object::PhotoObject)>,
    window: glib::WeakRef<gtk::Window>,
    context_menu_host: Rc<RefCell<Option<glib::WeakRef<gtk::Overlay>>>>,
    operation_progress: Rc<OperationProgressUi>,
    /// The window's Properties inspector, for the photo menu's Properties item.
    properties: Weak<PropertiesWidgets>,
}

#[cfg(test)]
impl PhotoActionContext {
    /// A window-free context for tests: All Photos, no search, newest taken
    /// first, toolbar rating All, no gallery, viewer, sidebar, window or
    /// menu host attached, an album list of its own, and no-op callbacks.
    /// A test overrides only what it checks:
    /// `PhotoActionContext { info, ..PhotoActionContext::for_tests(&connection) }`.
    fn for_tests(connection: &Rc<RefCell<Connection>>) -> Self {
        Self {
            connection: connection.clone(),
            gallery: Rc::new(RefCell::new(Weak::new())),
            filter: NavigationFilter::new(sidebar::SidebarFilter::All),
            search: Rc::new(RefCell::new(String::new())),
            sort: Rc::new(Cell::new(PhotoSort {
                field: SortField::DateTaken,
                direction: SortDirection::Descending,
            })),
            rating_filter: Rc::new(Cell::new(RatingFilter::All)),
            info: Rc::new(InfoBar::new()),
            lightbox: Weak::new(),
            compare: Weak::new(),
            front: Weak::new(),
            sidebar: Rc::new(RefCell::new(None)),
            create_album: Rc::new(|| {}),
            import_folder: Rc::new(|| {}),
            delete_album: Rc::new(|_| {}),
            on_unavailable: Rc::new(|| {}),
            albums: AlbumList::new(
                connection.clone(),
                NavigationFilter::new(sidebar::SidebarFilter::All),
            ),
            navigate_to_folder: Rc::new(|_, _| {}),
            open_collage: Rc::new(|_| {}),
            open_edit: Rc::new(|_| {}),
            edit_clipboard: Rc::new(RefCell::new(None)),
            export: Rc::new(|_| {}),
            window: glib::WeakRef::new(),
            context_menu_host: Rc::new(RefCell::new(None)),
            operation_progress: OperationProgressUi::new(),
            properties: Weak::new(),
        }
    }
}

include!("window/operation_progress.rs");
include!("window/build.rs");
include!("window/startup.rs");

#[cfg(test)]
mod photo_scan_authorization_tests {
    use super::{
        watch_scan_root, watch_targets, PhotoScanRequestReason, ScanJobKind, ScanJobState,
    };
    use crate::db;

    fn authorized_kind(reason: PhotoScanRequestReason) -> Option<ScanJobKind> {
        let mut job = ScanJobState::default();
        let generation = job.authorize_photo_scan(reason);
        assert_eq!(generation.is_some(), job.kind.is_some());
        assert_eq!(generation.unwrap_or_default(), job.generation);
        job.kind
    }

    fn assert_denied_without_job_mutation(reason: PhotoScanRequestReason) {
        let mut job = ScanJobState {
            generation: 41,
            pending: std::collections::VecDeque::from(["keep".to_string()]),
            imported_total: 7,
            failed_total: 3,
            stop_requested: true,
            ..Default::default()
        };

        assert_eq!(job.authorize_photo_scan(reason), None);
        assert_eq!(job.generation, 41);
        assert_eq!(job.kind, None);
        assert_eq!(
            job.pending,
            std::collections::VecDeque::from(["keep".to_string()])
        );
        assert_eq!(job.imported_total, 7);
        assert_eq!(job.failed_total, 3);
        assert!(job.stop_requested);
    }

    #[test]
    fn filesystem_notifications_cannot_authorize_a_refresh() {
        assert_denied_without_job_mutation(PhotoScanRequestReason::FilesystemNotification);
    }

    #[test]
    fn watched_subfolder_scans_through_its_imported_root() {
        let folders = vec![
            db::Folder {
                id: 1,
                path: "/photos".to_string(),
                name: "photos".to_string(),
                parent_id: None,
                imported_root: true,
                watched: false,
                photo_count: 0,
                subfolder_count: 1,
                available: true,
            },
            db::Folder {
                id: 2,
                path: "/photos/screenshots".to_string(),
                name: "screenshots".to_string(),
                parent_id: Some(1),
                imported_root: false,
                watched: true,
                photo_count: 0,
                subfolder_count: 0,
                available: true,
            },
        ];

        assert_eq!(watch_scan_root(&folders, 2).as_deref(), Some("/photos"));
    }

    fn folder(
        id: i64,
        path: &str,
        parent_id: Option<i64>,
        root: bool,
        watched: bool,
    ) -> db::Folder {
        db::Folder {
            id,
            path: path.to_string(),
            name: path.rsplit('/').next().unwrap_or(path).to_string(),
            parent_id,
            imported_root: root,
            watched,
            photo_count: 0,
            subfolder_count: 0,
            available: true,
        }
    }

    #[test]
    fn watched_folder_monitors_its_whole_catalogued_subtree() {
        let folders = vec![
            folder(1, "/media", None, false, false),
            folder(2, "/media/work", Some(1), true, true),
            folder(3, "/media/work/jobs", Some(2), false, false),
            folder(4, "/media/work/jobs/june", Some(3), false, false),
            folder(5, "/media/other", Some(1), true, false),
        ];

        let targets = watch_targets(&folders, |_| true);

        let mut monitored = targets.monitored.keys().cloned().collect::<Vec<_>>();
        monitored.sort();
        assert_eq!(
            monitored,
            ["/media/work", "/media/work/jobs", "/media/work/jobs/june"]
        );
        assert!(targets.monitored.values().all(|root| root == "/media/work"));
        assert_eq!(targets.watched.len(), 1);
        assert_eq!(
            targets.watched.get("/media/work").map(String::as_str),
            Some("/media/work")
        );
    }

    #[test]
    fn unobservable_watched_folders_get_no_monitor_or_catch_up() {
        let folders = vec![
            folder(1, "/media/work", None, true, true),
            folder(2, "/media/work/offline", Some(1), false, false),
            folder(3, "/media/work/offline/deep", Some(2), false, false),
            folder(4, "/unplugged", None, true, true),
        ];

        let targets = watch_targets(&folders, |folder| {
            !folder.path.starts_with("/media/work/offline") && folder.path != "/unplugged"
        });

        assert_eq!(targets.monitored.len(), 1);
        assert!(targets.monitored.contains_key("/media/work"));
        assert_eq!(targets.watched.len(), 1);
        assert!(!targets.watched.contains_key("/unplugged"));
    }

    #[test]
    fn debounced_watch_refresh_authorizes_targeted_scanning() {
        assert_eq!(
            authorized_kind(PhotoScanRequestReason::DebouncedWatchRefresh),
            Some(ScanJobKind::FolderRefresh)
        );
    }

    #[test]
    fn availability_updates_cannot_authorize_a_refresh() {
        assert_denied_without_job_mutation(PhotoScanRequestReason::AvailabilityUpdate);
    }

    #[test]
    fn programmatic_sidebar_selection_cannot_authorize_a_refresh() {
        assert_denied_without_job_mutation(PhotoScanRequestReason::ProgrammaticSidebarSelection);
    }

    #[test]
    fn manual_library_refresh_authorizes_scanning() {
        assert_eq!(
            authorized_kind(PhotoScanRequestReason::ManualLibraryRefresh),
            Some(ScanJobKind::Refresh)
        );
    }

    #[test]
    fn manual_refresh_can_preempt_startup_thumbnail_recovery() {
        let control = crate::scanner::ScanControl::default();
        let mut job = ScanJobState {
            generation: 7,
            kind: Some(ScanJobKind::Maintenance),
            active: Some(control.clone()),
            ..Default::default()
        };

        assert!(job.preempt_maintenance());
        assert_eq!(job.kind, None);
        assert!(job.active.is_none());
        assert_eq!(job.generation, 8);
        assert!(control.is_cancelled());
    }

    #[test]
    fn explicit_folder_refresh_authorizes_scanning() {
        assert_eq!(
            authorized_kind(PhotoScanRequestReason::UserFolderRefresh),
            Some(ScanJobKind::FolderRefresh)
        );
    }

    #[test]
    fn import_authorization_remains_unchanged() {
        assert_eq!(
            authorized_kind(PhotoScanRequestReason::ImportFolder),
            Some(ScanJobKind::Import)
        );
    }

    #[test]
    fn adding_another_network_folder_preserves_the_active_import() {
        let control = crate::scanner::ScanControl::default();
        let mut job = ScanJobState {
            generation: 9,
            kind: Some(ScanJobKind::Import),
            active: Some(control.clone()),
            active_root: Some("nfs://nas/first".into()),
            ..Default::default()
        };
        assert!(job.enqueue_network_import("nfs://nas/second".into(), true));
        assert!(!control.is_cancelled());
        assert_eq!(job.generation, 9);
        assert_eq!(
            job.pending,
            std::collections::VecDeque::from(["nfs://nas/second".to_string()])
        );
        assert!(job.resume_roots.contains("nfs://nas/second"));
        assert!(!job.enqueue_network_import("nfs://nas/second".into(), true));
        assert!(!job.enqueue_network_import("nfs://nas/first".into(), true));
    }

    #[test]
    fn switching_library_pauses_its_network_imports_instead_of_resuming_them() {
        let connection = rusqlite::Connection::open_in_memory().unwrap();
        connection.execute_batch(crate::db::SCHEMA).unwrap();
        for root in ["smb://nas/first", "nfs://nas/second"] {
            crate::db::mark_import_root(&connection, root).unwrap();
            crate::db::register_network_import(&connection, root).unwrap();
        }
        let control = crate::scanner::ScanControl::default();
        let mut job = ScanJobState {
            generation: 3,
            kind: Some(ScanJobKind::Import),
            active: Some(control.clone()),
            active_root: Some("smb://nas/first".into()),
            pending: ["nfs://nas/second".to_string()].into(),
            ..Default::default()
        };
        job.stop_for_library_switch(&connection);
        assert!(control.is_cancelled() && !control.should_resume());
        assert!(job.active.is_none() && job.active_root.is_none() && job.pending.is_empty());
        assert_eq!(job.generation, 4);
        assert!(crate::db::resumable_network_imports(&connection)
            .unwrap()
            .is_empty());
    }
}
include!("window/search.rs");
include!("window/availability.rs");
include!("window/albums.rs");
include!("window/photo_actions.rs");
include!("window/library.rs");
include!("window/print.rs");

#[cfg(test)]
#[path = "window/responsive_tests.rs"]
mod responsive_window_tests;

#[cfg(test)]
#[path = "window/immersive_tests.rs"]
mod immersive_window_tests;

#[cfg(test)]
#[path = "window/theme_baseline_tests.rs"]
mod theme_baseline_tests;
