use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use rusqlite::{params, Connection, OptionalExtension};
use crate::thumbnail::ThumbnailQuality;

pub const SCHEMA: &str = r#"
CREATE TABLE IF NOT EXISTS photos (
  id INTEGER PRIMARY KEY,
  path TEXT UNIQUE NOT NULL,
  folder_id INTEGER,
  taken_at TEXT,
  camera TEXT,
  aperture REAL,
  lens TEXT,
  shutter_speed REAL,
  iso INTEGER,
  focal_length REAL,
  exposure_bias REAL,
  width INTEGER,
  height INTEGER,
  size_bytes INTEGER,
  mtime INTEGER,
  added_at INTEGER NOT NULL DEFAULT 0,
  rotation INTEGER DEFAULT 0,
  edit_recipe TEXT NOT NULL DEFAULT '',
  favorite BOOLEAN DEFAULT 0,
  rating INTEGER NOT NULL DEFAULT 0,
  trashed BOOLEAN DEFAULT 0,
  -- Why a photo with trashed = 1 is not shown; see db::Hidden.
  hidden_by TEXT,
  hidden_at INTEGER,
  -- Length of a video in milliseconds, 0 while unknown; NULL for a photo.
  clip_ms INTEGER
);
CREATE TABLE IF NOT EXISTS photo_metadata (
  photo_id INTEGER PRIMARY KEY REFERENCES photos(id) ON DELETE CASCADE,
  camera_make TEXT, camera_model TEXT, lens_make TEXT, lens_model TEXT,
  camera_key TEXT, lens_key TEXT, camera_make_key TEXT, lens_make_key TEXT,
  file_type TEXT, captured_at TEXT, flash INTEGER, white_balance TEXT, gps INTEGER,
  has_exif INTEGER, version INTEGER NOT NULL DEFAULT 0
);
CREATE INDEX IF NOT EXISTS idx_metadata_camera ON photo_metadata(camera_key);
CREATE INDEX IF NOT EXISTS idx_metadata_lens ON photo_metadata(lens_key);
CREATE INDEX IF NOT EXISTS idx_metadata_type ON photo_metadata(file_type);
CREATE INDEX IF NOT EXISTS idx_metadata_date ON photo_metadata(captured_at);
CREATE INDEX IF NOT EXISTS idx_metadata_version ON photo_metadata(version, photo_id);
CREATE TABLE IF NOT EXISTS folders (
  id INTEGER PRIMARY KEY,
  path TEXT UNIQUE NOT NULL,
  name TEXT,
  parent_id INTEGER REFERENCES folders(id),
  imported_root BOOLEAN NOT NULL DEFAULT 0,
  watched BOOLEAN NOT NULL DEFAULT 0,
  raw_jpeg_pair_count INTEGER NOT NULL DEFAULT 0
);
CREATE TABLE IF NOT EXISTS folder_scan_memory (
  folder_id INTEGER PRIMARY KEY REFERENCES folders(id) ON DELETE CASCADE,
  storage TEXT,
  newest_photo INTEGER
);
CREATE TABLE IF NOT EXISTS albums (
  id INTEGER PRIMARY KEY,
  name TEXT NOT NULL COLLATE NOCASE UNIQUE,
  created_at INTEGER NOT NULL DEFAULT 0,
  cover_frame TEXT,
  cover_photo_id INTEGER REFERENCES photos(id) ON DELETE SET NULL,
  rules TEXT,
  system TEXT,
  set_id INTEGER
);
CREATE TABLE IF NOT EXISTS album_sets (
  id INTEGER PRIMARY KEY,
  name TEXT NOT NULL,
  rules TEXT NOT NULL,
  names INTEGER NOT NULL DEFAULT 0,
  deleted TEXT NOT NULL DEFAULT '[]'
);
CREATE TABLE IF NOT EXISTS album_photos (
  album_id INTEGER NOT NULL REFERENCES albums(id) ON DELETE CASCADE,
  photo_id INTEGER NOT NULL REFERENCES photos(id) ON DELETE CASCADE,
  PRIMARY KEY(album_id, photo_id)
);
CREATE TABLE IF NOT EXISTS scrapbook_details (
  photo_id INTEGER PRIMARY KEY REFERENCES photos(id) ON DELETE CASCADE,
  note TEXT NOT NULL DEFAULT '',
  tags TEXT NOT NULL DEFAULT '[]'
);
CREATE TABLE IF NOT EXISTS settings (
  key TEXT PRIMARY KEY,
  value TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS edit_presets (
  id INTEGER PRIMARY KEY,
  name TEXT NOT NULL UNIQUE COLLATE NOCASE,
  recipe TEXT NOT NULL,
  with_light INTEGER NOT NULL DEFAULT 0,
  imported INTEGER NOT NULL DEFAULT 0
);
CREATE TABLE IF NOT EXISTS excluded_folders (
  path TEXT PRIMARY KEY NOT NULL
);
CREATE TABLE IF NOT EXISTS overlay_assets (
  hash TEXT PRIMARY KEY,
  width INTEGER NOT NULL,
  height INTEGER NOT NULL,
  format TEXT NOT NULL,
  original_name TEXT NOT NULL,
  added_at INTEGER NOT NULL DEFAULT 0
);
CREATE TABLE IF NOT EXISTS editing_events (
  id INTEGER PRIMARY KEY,
  action TEXT NOT NULL,
  edited_at INTEGER NOT NULL
);
CREATE TABLE IF NOT EXISTS editing_event_items (
  event_id INTEGER NOT NULL REFERENCES editing_events(id) ON DELETE CASCADE,
  photo_id INTEGER NOT NULL REFERENCES photos(id) ON DELETE CASCADE,
  PRIMARY KEY(event_id, photo_id)
);
CREATE TABLE IF NOT EXISTS recently_edited (
  photo_id INTEGER PRIMARY KEY REFERENCES photos(id) ON DELETE CASCADE,
  event_id INTEGER NOT NULL REFERENCES editing_events(id),
  edited_at INTEGER NOT NULL
);
CREATE TABLE IF NOT EXISTS activity_failures (
  failure_key TEXT PRIMARY KEY NOT NULL,
  path TEXT NOT NULL,
  reason TEXT NOT NULL,
  operation TEXT NOT NULL,
  kind TEXT NOT NULL,
  timestamp INTEGER NOT NULL,
  unread INTEGER NOT NULL DEFAULT 1,
  resolved INTEGER NOT NULL DEFAULT 0,
  dismissed INTEGER NOT NULL DEFAULT 0
);
CREATE TABLE IF NOT EXISTS operation_reports (
  id INTEGER PRIMARY KEY NOT NULL,
  kind TEXT NOT NULL,
  name TEXT NOT NULL,
  started_at INTEGER NOT NULL,
  finished_at INTEGER,
  summary TEXT NOT NULL DEFAULT '',
  completed INTEGER NOT NULL DEFAULT 0,
  failed INTEGER NOT NULL DEFAULT 0,
  dismissed INTEGER NOT NULL DEFAULT 0
);
CREATE TABLE IF NOT EXISTS operation_report_files (
  report_id INTEGER NOT NULL REFERENCES operation_reports(id) ON DELETE CASCADE,
  path TEXT NOT NULL,
  outcome TEXT NOT NULL,
  reason TEXT NOT NULL DEFAULT '',
  PRIMARY KEY(report_id, path)
);
CREATE INDEX IF NOT EXISTS idx_operation_report_files_status ON operation_report_files(report_id, outcome, path);
CREATE TABLE IF NOT EXISTS collage_projects (
  photo_id INTEGER PRIMARY KEY REFERENCES photos(id) ON DELETE CASCADE,
  draft TEXT NOT NULL,
  updated_at INTEGER NOT NULL DEFAULT 0
);
-- Collages that were never exported (db/collages.rs).
CREATE TABLE IF NOT EXISTS collage_drafts (
  id INTEGER PRIMARY KEY,
  draft TEXT NOT NULL,
  updated_at INTEGER NOT NULL,
  -- When History lists it; NULL once History was cleared.
  history_at INTEGER
);
CREATE INDEX IF NOT EXISTS idx_recently_edited_time ON recently_edited(edited_at DESC, event_id DESC);
CREATE INDEX IF NOT EXISTS idx_editing_event_items_photo ON editing_event_items(photo_id);
CREATE INDEX IF NOT EXISTS idx_photos_taken_at ON photos(taken_at DESC);
CREATE INDEX IF NOT EXISTS idx_photos_folder ON photos(folder_id);
-- RAW+JPEG twin lookups during a scan (image_format::has_raw_jpeg_twin).
CREATE INDEX IF NOT EXISTS idx_photos_path_nocase ON photos(path COLLATE NOCASE);
CREATE INDEX IF NOT EXISTS idx_album_photos_photo ON album_photos(photo_id);
CREATE TABLE IF NOT EXISTS network_import_jobs (
  root TEXT PRIMARY KEY REFERENCES folders(path) ON DELETE CASCADE,
  generation INTEGER NOT NULL DEFAULT 0,
  status TEXT NOT NULL DEFAULT 'queued',
  recovered INTEGER NOT NULL DEFAULT 0,
  added INTEGER NOT NULL DEFAULT 0
);
CREATE TABLE IF NOT EXISTS network_import_dirs (
  root TEXT NOT NULL REFERENCES network_import_jobs(root) ON DELETE CASCADE,
  path TEXT NOT NULL,
  parent TEXT,
  state TEXT NOT NULL DEFAULT 'pending',
  PRIMARY KEY(root, path)
);
CREATE INDEX IF NOT EXISTS idx_network_dirs_pending ON network_import_dirs(root, state);
CREATE TABLE IF NOT EXISTS network_import_seen (
  root TEXT NOT NULL REFERENCES network_import_jobs(root) ON DELETE CASCADE,
  path TEXT NOT NULL,
  kind TEXT NOT NULL,
  PRIMARY KEY(root, path)
);
CREATE TABLE IF NOT EXISTS network_photo_work (
  path TEXT PRIMARY KEY REFERENCES photos(path) ON DELETE CASCADE ON UPDATE CASCADE,
  root TEXT NOT NULL REFERENCES network_import_jobs(root) ON DELETE CASCADE,
  generation INTEGER NOT NULL,
  mtime INTEGER,
  size INTEGER,
  metadata_state TEXT NOT NULL DEFAULT 'pending',
  thumbnail_state TEXT NOT NULL DEFAULT 'pending'
);
CREATE INDEX IF NOT EXISTS idx_network_work_pending ON network_photo_work(root, generation, metadata_state, thumbnail_state);
CREATE INDEX IF NOT EXISTS idx_network_work_queue ON network_photo_work(root, generation)
  WHERE metadata_state='pending' OR thumbnail_state='pending';
CREATE TABLE IF NOT EXISTS network_import_pairs (
  root TEXT NOT NULL REFERENCES network_import_jobs(root) ON DELETE CASCADE,
  folder TEXT NOT NULL,
  stem TEXT NOT NULL,
  raw INTEGER NOT NULL DEFAULT 0,
  jpeg INTEGER NOT NULL DEFAULT 0,
  PRIMARY KEY(root, folder, stem)
);
"#;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FolderSearchResult {
    pub id: i64,
    pub path: String,
    pub name: String,
}

#[derive(Debug, Clone)]
pub struct Folder {
    pub id: i64,
    pub path: String,
    pub name: String,
    pub parent_id: Option<i64>,
    pub imported_root: bool,
    pub watched: bool,
    pub photo_count: i64,
    pub subfolder_count: i64,
    pub available: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Album {
    pub id: i64,
    pub name: String,
    pub created_at: i64,
    /// [`NOT_COUNTED`] for a Smart Album nobody counted yet.
    pub photo_count: i64,
    pub cover_frame: Option<String>,
    /// Photo the album shows on its card, chosen from the thumbnail menu.
    pub cover_photo_id: Option<i64>,
    /// Smart Album rules (`filters::AlbumRules` JSON). `None` is a manual
    /// album with explicit `album_photos` membership.
    pub rules: Option<String>,
    /// A system album PIC owns (`LIBRARY_HERO_ALBUM`): photos come and go
    /// normally, but it can never be renamed or deleted.
    pub system: Option<String>,
}

/// `Album::photo_count` before a Smart Album's photos are counted: shown as no
/// number, never as 0.
pub const NOT_COUNTED: i64 = -1;

impl Album {
    /// The photo count once it is known.
    pub fn counted(&self) -> Option<i64> {
        (self.photo_count != NOT_COUNTED).then_some(self.photo_count)
    }

    /// "1 photo", "12 photos", or nothing while not counted.
    pub fn count_text(&self) -> String {
        match self.counted() {
            None => String::new(),
            Some(1) => "1 photo".into(),
            Some(count) => format!("{count} photos"),
        }
    }

    pub fn is_system(&self) -> bool {
        self.system.is_some()
    }

    /// A Smart Album is a read-only photo source: its rules choose its
    /// photos, which can never be added by hand.
    pub fn is_smart(&self) -> bool {
        self.rules.is_some()
    }
}

#[derive(Debug, Clone, Default)]
pub struct Photo {
    pub id: i64,
    pub path: String,
    pub folder_id: Option<i64>,
    pub folder_path: Option<String>,
    pub taken_at: Option<String>,
    pub camera: Option<String>,
    pub aperture: Option<f64>,
    pub lens: Option<String>,
    pub shutter_speed: Option<f64>,
    pub iso: Option<i64>,
    pub focal_length: Option<f64>,
    pub exposure_bias: Option<f64>,
    pub width: Option<i64>,
    pub height: Option<i64>,
    pub size_bytes: Option<i64>,
    pub mtime: Option<i64>,
    pub added_at: i64,
    pub rotation: i32,
    pub edit_recipe: String,
    pub favorite: bool,
    pub rating: i32,
    pub trashed: bool,
    /// The second line under a Grid thumbnail: the History query's edit line,
    /// or a similar photo's details. `None` in every other view.
    pub history_caption: Option<String>,
    /// The section heading this photo is shown under in Find Similar Photos.
    pub section: Option<&'static str>,
    /// Last edit time (epoch millis) from `recently_edited`. 0 for ordinary
    /// library rows that have never been edited.
    pub edited_at: i64,
    /// A video's length in milliseconds, 0 while unknown; `None` for a photo.
    pub clip_ms: Option<i64>,
}

impl Photo {
    /// Long edge of the original in pixels, 0 while unknown.
    pub fn long_edge(&self) -> u32 {
        self.width.max(self.height).unwrap_or(0).max(0) as u32
    }

    /// Whether the History query marked this row as a collage.
    pub fn is_history_collage(&self) -> bool {
        self.history_caption
            .as_deref()
            .is_some_and(|caption| caption.starts_with("Collage"))
    }
}

#[derive(Debug, Clone, Default)]
pub struct PhotoMetadata {
    pub searchable: metadata::SearchMetadata,
    pub taken_at: Option<String>,
    pub camera: Option<String>,
    pub aperture: Option<f64>,
    pub lens: Option<String>,
    pub shutter_speed: Option<f64>,
    pub iso: Option<i64>,
    pub focal_length: Option<f64>,
    pub exposure_bias: Option<f64>,
    pub width: Option<i64>,
    pub height: Option<i64>,
    pub size_bytes: Option<i64>,
    pub mtime: Option<i64>,
    /// See [`Photo::clip_ms`].
    pub clip_ms: Option<i64>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct LibraryCounts {
    pub photos: i64,
    pub albums: i64,
    pub folders: i64,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SidebarCounts {
    pub photos: i64,
    pub favorites: i64,
    pub recently_added: i64,
    pub history: i64,
    pub collages: i64,
    pub videos: i64,
    pub ratings: [i64; 5],
}

/// Normalise only trailing directory separators. Do not lowercase paths:
/// Linux paths are case-sensitive, and URI encoding must be preserved.
pub fn exclusion_path(path: &str) -> String {
    let path = path.trim();
    if path == "/" {
        "/".into()
    } else {
        path.trim_end_matches('/').to_string()
    }
}

/// True for the excluded directory itself or one of its descendants, never
/// for similar prefixes such as /Pictures/Private2.
pub fn path_is_excluded(path: &str, excluded: &[String]) -> bool {
    let normalized = exclusion_path(path);
    excluded.iter().any(|entry| {
        normalized == *entry || path_is_inside(&normalized, entry)
    })
}

pub fn excluded_folders(connection: &Connection) -> Result<Vec<String>> {
    let mut stmt = connection.prepare("SELECT path FROM excluded_folders ORDER BY path")?;
    let rows = stmt.query_map([], |row| row.get::<_, String>(0))?;
    Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
}

pub fn exclude_folder(connection: &Connection, path: &str) -> Result<()> {
    connection.execute(
        "INSERT OR IGNORE INTO excluded_folders(path) VALUES (?1)",
        [exclusion_path(path)],
    )?;
    Ok(())
}

pub fn restore_excluded_folder(connection: &Connection, path: &str) -> Result<()> {
    connection.execute(
        "DELETE FROM excluded_folders WHERE path=?1",
        [exclusion_path(path)],
    )?;
    Ok(())
}

#[cfg(test)]
mod exclusion_tests {
    use super::*;
    #[test]
    fn exclusion_is_directory_bounded() {
        let paths = vec!["/Pictures/Private".to_string()];
        assert!(path_is_excluded("/Pictures/Private/photo.jpg", &paths));
        assert!(path_is_excluded("/Pictures/Private", &paths));
        assert!(!path_is_excluded("/Pictures/Private2/photo.jpg", &paths));
        assert!(!path_is_excluded("/Pictures", &paths));
    }
    #[test]
    fn exclusion_persists_in_catalog() {
        let connection = Connection::open_in_memory().unwrap();
        connection.execute_batch(SCHEMA).unwrap();
        exclude_folder(&connection, "/Pictures/Private/").unwrap();
        assert_eq!(
            excluded_folders(&connection).unwrap(),
            vec!["/Pictures/Private"]
        );
        restore_excluded_folder(&connection, "/Pictures/Private").unwrap();
        assert!(excluded_folders(&connection).unwrap().is_empty());
    }
}

include!("db/folder_scope.rs");
include!("db/core.rs");
include!("db/libraries.rs");
include!("db/albums.rs");
include!("db/album_sets.rs");
include!("db/photos.rs");
include!("db/history.rs");
include!("db/library_home.rs");
include!("db/scrapbook.rs");
include!("db/settings.rs");
include!("db/overlay_assets.rs");
include!("db/presets.rs");
include!("db/tests.rs");

include!("db/path_migration.rs");
include!("db/network_import.rs");

pub mod browse_scope;
pub use browse_scope::{BrowseScope, BrowseSnapshot, Destination, HistoryKind, RatingFilter};
mod database_snapshot;
mod collages;
pub use collages::{
    collage, collage_count, collages, delete_collage, draft_of_photo, draft_photo_id, history_draft_count, history_drafts, draft_name, photo_name, save_collage, CollageKey, SavedCollage,
};
pub mod files_choice;
pub use files_choice::FilesChoice;
pub mod filters;
pub mod library_arrival;
pub use library_arrival::LibraryArrival;
pub mod library_stats;
pub mod metadata;
pub mod metadata_csv;
pub mod scan_memory;
