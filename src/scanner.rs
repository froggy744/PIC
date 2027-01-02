use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex, OnceLock};

use anyhow::{Context, Result};
use gio::prelude::*;
use rusqlite::Connection;

use crate::db;
use crate::photo_metadata::read_metadata;
use crate::thumbnail;
use file_work::{file_work, FileWork, Listed};
use intake::{intake, pair_half, Intake};
use preview_maker::{Preview, PreviewMaker};
use scan_catalogue::{commit_prepared, schedule_thumbnail, PreparedPhoto, RunningCounts};

mod file_work;
mod intake;
pub mod leftover_records;
mod missing_photos;
mod preview_maker;
#[cfg(target_os = "linux")]
mod progressive;
#[cfg(test)]
mod refresh_benchmark;
mod scan_catalogue;

#[derive(Debug, Clone)]
pub enum ScanEvent {
    Started {
        root: PathBuf,
    },
    FolderStarted {
        folder: db::Folder,
    },
    DiscoveryProgress {
        found: usize,
    },
    PhotosIndexed {
        photos: Vec<IndexedPhoto>,
        counts: db::SidebarCounts,
    },
    PhotosUpdated {
        photos: Vec<db::Photo>,
    },
    FilesSkipped {
        paths: Vec<PathBuf>,
    },
    NetworkProgress {
        found: usize,
        added: usize,
        metadata_ready: usize,
        previews_ready: usize,
        catalog_complete: bool,
    },
    PhotosRemoved {
        ids: Vec<i64>,
    },
    FoldersRemoved,
    LibraryCountsChanged {
        counts: db::SidebarCounts,
    },
    IndexingFinished {
        imported: usize,
    },
    ThumbnailsStarted {
        total: usize,
    },
    ThumbnailsDeferred {
        /// Photos whose drive is offline.
        offline: usize,
        /// Photos whose file is gone from a drive that is there.
        gone: usize,
    },
    ThumbnailCreated {
        path: PathBuf,
    },
    /// "Make all thumbnails" reached its end, not stopped on the way.
    AllThumbnailsMade,
    Failed {
        path: PathBuf,
        error: String,
    },
    Finished {
        imported: usize,
        failed: usize,
    },
    Cancelled {
        imported: usize,
    },
}

#[derive(Debug, Clone)]
pub struct IndexedPhoto {
    pub photo: db::Photo,
    pub newly_discovered: bool,
}

/// Cooperative cancellation handle for an import and its thumbnail pass.
#[derive(Clone, Default)]
pub struct ScanControl(Arc<AtomicU8>, Option<Arc<AtomicU8>>);

impl ScanControl {
    /// Worker cleanup owns its own flag, while user cancellation propagates
    /// immediately without waiting for the catalog writer to leave its scope.
    pub fn child(&self) -> Self {
        Self(
            Arc::new(AtomicU8::new(0)),
            Some(self.1.as_ref().unwrap_or(&self.0).clone()),
        )
    }

    pub fn cancel(&self) {
        self.0.store(1, Ordering::Release);
    }

    /// Closing the app or library maintenance suspends authorized work
    /// without turning it into an explicit, persistent user Stop.
    pub fn interrupt(&self) {
        let _ = self
            .0
            .compare_exchange(0, 2, Ordering::AcqRel, Ordering::Acquire);
    }

    pub fn should_resume(&self) -> bool {
        self.0.load(Ordering::Acquire) == 2
    }

    pub fn is_cancelled(&self) -> bool {
        self.0.load(Ordering::Acquire) != 0
            || self
                .1
                .as_ref()
                .is_some_and(|parent| parent.load(Ordering::Acquire) != 0)
    }
}

// Refresh may enqueue several stored folders at once.  Scans share the same
// SQLite database and must therefore run one at a time; otherwise concurrent
// transactions can make all but one scan fail before thumbnails are created.
static SCAN_LOCK: OnceLock<Mutex<()>> = OnceLock::new();

pub fn supported(path: &Path) -> bool {
    crate::image_format::supported(path)
}

/// What a scan has done so far, also when it then fails.
#[derive(Debug, Default)]
struct Scanned {
    imported: usize,
    failed: usize,
    /// It left work undone because it was stopped.
    stopped: bool,
    /// Previews to create that no preview maker has yet.
    thumbnails: Vec<Preview>,
}

impl Scanned {
    /// The photos these belong to are saved: their previews can be made.
    fn hand_over_previews(&mut self, previews: &mut Option<&mut PreviewMaker>) {
        if let Some(previews) = previews {
            previews.add(std::mem::take(&mut self.thumbnails));
        }
    }
}

/// Scan one folder or network share. The caller reports the end. A local
/// scan gives its previews to `previews` as it goes, or leaves them in
/// `scanned`.
fn scan_root(
    root: &str,
    database: &Path,
    events: Option<&Sender<ScanEvent>>,
    control: &ScanControl,
    resume: bool,
    scanned: &mut Scanned,
    mut previews: Option<&mut PreviewMaker>,
) -> Result<()> {
    #[cfg(target_os = "linux")]
    if crate::network_shares::private(root) {
        return progressive::scan(root, database, events, control, resume, scanned);
    }
    #[cfg(not(target_os = "linux"))]
    let _ = resume;
    if !root_is_available(root) {
        let connection = db::open_existing(database)?;
        let known = db::folders(&connection)?
            .into_iter()
            .find(|folder| folder.path == root);
        if known.is_some_and(|folder| root_was_deleted(&connection, folder.id, root)) {
            anyhow::bail!(
                "This folder was renamed, moved or deleted. PIC keeps its photos and edits: add the folder from its new place, or remove it from the library"
            );
        }
        anyhow::bail!("scan root is unavailable: {root}");
    }
    let connection = scan_catalogue::open(database)?;
    let excluded = db::excluded_folders(&connection)?;
    if db::path_is_excluded(root, &excluded) {
        return Ok(());
    }
    let folder_id = db::insert_folder(&connection, root)?;
    let folder = db::folders(&connection)?
        .into_iter()
        .find(|folder| folder.id == folder_id);
    if let Some(folder) = folder {
        send(events, ScanEvent::FolderStarted { folder });
    }
    verify_scan_devices(&connection, folder_id)?;
    let newest_before = missing_photos::newest_photo(&connection)?;
    let started = chrono::Utc::now().timestamp_millis();
    let root_file = crate::source::file(root);
    let (mut files, mut discovered_folders, unread) =
        collect_files_filtered(&root_file, events, control, &excluded)?;
    // Reload rules after enumeration: exclusions may have changed mid-scan.
    let excluded = db::excluded_folders(&connection)?;
    // Excluded paths must never re-enter the catalog on a parent refresh.
    // Filter both photos and discovered folders before reconciliation.
    files.retain(|(file, _, folder)| {
        !db::path_is_excluded(folder, &excluded)
            && !db::path_is_excluded(&crate::source::reference(file), &excluded)
    });
    let mut indexed = db::photo_fingerprints(&connection)?;
    let wanted = crate::clip::Wanted::read(&connection);
    files.retain(|(file, info, _)| {
        let path = crate::source::reference(file);
        !wanted.ignores(&path, Some(info.size()), || indexed.contains_key(&path))
    });
    discovered_folders.retain(|(path, _)| !db::path_is_excluded(path, &excluded));
    let raw_jpeg_pair_counts = raw_jpeg_pair_counts(&files, &discovered_folders);
    if control.is_cancelled() {
        scanned.stopped = true;
        return Ok(());
    }

    // Only reconcile deletions after the complete tree was enumerated and the
    // root is still available. If a removable drive went offline, discovery
    // fails or this second check fails, so existing library records survive.
    if !root_is_available(root) {
        anyhow::bail!("scan root became unavailable: {root}");
    }
    verify_scan_devices(&connection, folder_id)?;
    let mut folder_ids = HashMap::from([(root.to_string(), folder_id)]);
    // Folder reconciliation is SQL-only and committed in bounded batches.
    // In particular, no network enumeration or metadata read occurs while a
    // write transaction is active.
    for chunk in discovered_folders.chunks(128) {
        let transaction = db::write(&connection)?;
        for (path, parent_path) in chunk {
            if path == root {
                continue;
            }
            let parent_id = parent_path
                .as_ref()
                .and_then(|parent| folder_ids.get(parent))
                .copied()
                .unwrap_or(folder_id);
            let id = db::insert_discovered_folder(&transaction, path, parent_id)?;
            folder_ids.insert(path.clone(), id);
        }
        transaction.commit()?;
    }
    let photos = files
        .iter()
        .map(|(file, info, _)| (crate::source::reference(file), file_fingerprint(info)))
        .collect::<HashMap<_, _>>();
    let from_trash = missing_photos::files_found(&connection, &photos, started)?;
    let mut outcome = {
        let folders = discovered_folders
            .iter()
            .map(|(path, _)| path.as_str())
            .collect::<HashSet<_>>();
        let new_files = files
            .iter()
            .filter_map(|(file, info, folder)| {
                let path = crate::source::reference(file);
                let (mtime, size) = file_fingerprint(info);
                (!indexed.contains_key(&path)).then(|| missing_photos::NewFile {
                    path,
                    folder_id: folder_ids.get(folder).copied().unwrap_or(folder_id),
                    mtime,
                    size,
                })
            })
            .collect();
        missing_photos::reconcile(
            &connection,
            &missing_photos::Listing {
                root_id: folder_id,
                newest_before,
                photo_listed: &|path| Ok(photos.contains_key(path)),
                folder_listed: &|path| Ok(folders.contains(path)),
                new_files,
                unread: &unread,
                // verify_scan_devices, before and after the listing.
                storage_proven: true,
            },
            control,
        )?
    };
    if !outcome.moved.is_empty() || !outcome.returned.is_empty() {
        // Followed photos have their file's path now: nothing to read again.
        indexed = db::photo_fingerprints(&connection)?;
    }
    for id in from_trash {
        outcome.returned.extend(db::photo(&connection, id)?);
    }
    send_missing_photos(events, &connection, outcome);
    let mut counts = RunningCounts::new(&connection)?;
    // Pair detection reuses the discovery result that is already in memory.
    // Header visibility therefore never triggers a filesystem/network rescan.
    db::set_raw_jpeg_pair_counts(&connection, &raw_jpeg_pair_counts)?;

    let mut prepared = Vec::with_capacity(32);
    let mut skipped_paths = Vec::with_capacity(32);
    for (file, info, folder_path) in files {
        if control.is_cancelled() {
            break;
        }
        let path = crate::source::reference(&file);
        let folder_id = if let Some(folder_id) = folder_ids.get(&folder_path) {
            *folder_id
        } else {
            let parent_path = crate::source::file(&folder_path)
                .parent()
                .map(|parent| crate::source::reference(&parent));
            let parent_id = parent_path
                .as_ref()
                .and_then(|parent| folder_ids.get(parent))
                .copied()
                .unwrap_or(folder_id);
            // Defensive fallback for a source enumerator that omitted a
            // folder record. This is one short statement, never source I/O.
            let folder_id = db::insert_discovered_folder(&connection, &folder_path, parent_id)?;
            folder_ids.insert(folder_path.clone(), folder_id);
            folder_id
        };
        let fingerprint = file_fingerprint(&info);
        let existing = indexed.get(&path);
        // An unchanged source can still have incomplete catalog geometry from
        // an older scanner. Once repaired, positive axes take the fast path.
        // NULL aperture or ISO marks a row older than the EXIF index. A zero
        // is the stored "examined but absent" sentinel and must not cause a
        // source read on every refresh.
        let metadata_complete = existing.is_some_and(|(_, _, width, height, aperture, iso)| {
            width.unwrap_or_default() > 0
                && height.unwrap_or_default() > 0
                && aperture.is_some()
                && iso.is_some()
        });
        let thumbnail_possible = !remote_raw_thumbnail_unsupported(&path);
        let thumbnail_missing = existing.is_some()
            && thumbnail_possible
            && (is_heif(&path) || is_raw(&path))
            && thumbnail::existing_cache_path(&path, fingerprint.0, fingerprint.1)
                .ok()
                .flatten()
                .is_none();
        let newly_discovered = existing.is_none();
        let work = file_work(Listed {
            unchanged: existing
                .is_some_and(|(mtime, size, _, _, _, _)| (*mtime, *size) == fingerprint),
            metadata_complete,
            thumbnail_missing,
            thumbnail_possible,
        });
        match work {
            FileWork::Nothing | FileWork::Thumbnail => {
                if work == FileWork::Thumbnail {
                    schedule_thumbnail(
                        &mut scanned.thumbnails,
                        (path.clone(), fingerprint.0, fingerprint.1),
                    );
                }
                skipped_paths.push(PathBuf::from(&path));
                prepared.push(PreparedPhoto::Existing { path, folder_id });
            }
            // This may read a remote original and decode EXIF/RAW metadata.
            // It must remain outside the transaction below.
            FileWork::Metadata | FileWork::MetadataAndThumbnail => {
                match read_metadata(&path, &info) {
                    Ok(metadata) => prepared.push(PreparedPhoto::Upsert {
                        path,
                        folder_id,
                        metadata,
                        newly_discovered,
                        create_thumbnail: work == FileWork::MetadataAndThumbnail,
                    }),
                    Err(error) => {
                        scanned.failed += 1;
                        send(
                            events,
                            ScanEvent::Failed {
                                path: PathBuf::from(path),
                                error: error.to_string(),
                            },
                        );
                    }
                }
            }
        }
        if prepared.len() == 32 {
            if !skipped_paths.is_empty() {
                send(
                    events,
                    ScanEvent::FilesSkipped {
                        paths: std::mem::take(&mut skipped_paths),
                    },
                );
            }
            commit_prepared(
                &connection,
                &mut prepared,
                &mut counts,
                &mut scanned.imported,
                &mut scanned.thumbnails,
                events,
            )?;
            scanned.hand_over_previews(&mut previews);
        }
    }
    if !skipped_paths.is_empty() {
        send(
            events,
            ScanEvent::FilesSkipped {
                paths: skipped_paths,
            },
        );
    }
    commit_prepared(
        &connection,
        &mut prepared,
        &mut counts,
        &mut scanned.imported,
        &mut scanned.thumbnails,
        events,
    )?;
    scanned.hand_over_previews(&mut previews);
    if control.is_cancelled() {
        scanned.stopped = true;
        return Ok(());
    }
    remember_scan_devices(&connection, folder_id, &discovered_folders, &unread)?;
    if unread.is_empty() {
        missing_photos::remember_finished(&connection, folder_id)?;
    }
    send_library_counts(events, &connection);
    send(
        events,
        ScanEvent::IndexingFinished {
            imported: scanned.imported,
        },
    );
    send(
        events,
        ScanEvent::ThumbnailsStarted {
            total: scanned.thumbnails.len() + previews.map_or(0, |previews| previews.added()),
        },
    );
    scanned.stopped = control.is_cancelled();
    Ok(())
}

/// Scan for a test, without its previews and its end.
#[cfg(test)]
fn scan_with_control(
    root: &str,
    database: &Path,
    events: Option<&Sender<ScanEvent>>,
    control: &ScanControl,
) -> Result<Scanned> {
    let mut scanned = Scanned::default();
    scan_root(root, database, events, control, false, &mut scanned, None)?;
    follow_video_switches(root, database, events, scanned.stopped)?;
    Ok(scanned)
}

fn file_fingerprint(info: &gio::FileInfo) -> (Option<i64>, Option<i64>) {
    (
        info.modification_date_time().map(|time| time.to_unix()),
        Some(info.size()),
    )
}

/// Report what became of the photos a scan did not find in place.
fn send_missing_photos(
    events: Option<&Sender<ScanEvent>>,
    connection: &Connection,
    outcome: missing_photos::Outcome,
) {
    let changed = outcome.folders_removed
        || !outcome.removed.is_empty()
        || !outcome.moved.is_empty()
        || !outcome.returned.is_empty();
    if !outcome.removed.is_empty() {
        send(
            events,
            ScanEvent::PhotosRemoved {
                ids: outcome.removed,
            },
        );
    }
    if !outcome.moved.is_empty() {
        send(
            events,
            ScanEvent::PhotosUpdated {
                photos: outcome.moved,
            },
        );
    }
    if !outcome.returned.is_empty() {
        if let Ok(counts) = db::sidebar_counts(connection) {
            let photos = outcome
                .returned
                .into_iter()
                .map(|photo| IndexedPhoto {
                    photo,
                    newly_discovered: true,
                })
                .collect();
            send(events, ScanEvent::PhotosIndexed { photos, counts });
        }
    }
    if outcome.folders_removed {
        send(events, ScanEvent::FoldersRemoved);
    }
    if changed {
        send_library_counts(events, connection);
    }
}

/// Whether an imported folder is gone while the storage it was on is still
/// connected: it was renamed, moved or deleted. Unknown or offline storage
/// says no.
fn root_was_deleted(connection: &Connection, folder_id: i64, root: &str) -> bool {
    #[cfg(unix)]
    {
        if root.contains("://")
            || !matches!(fs::metadata(root), Err(error) if error.kind() == std::io::ErrorKind::NotFound)
        {
            return false;
        }
        let Ok(Some(saved)) = db::scan_memory::storage(connection, folder_id) else {
            return false;
        };
        let recorded = serde_json::from_str::<HashMap<String, ScanStorageIdentity>>(&saved)
            .is_ok_and(|devices| devices.contains_key(root));
        recorded && verify_scan_devices(connection, folder_id).is_ok()
    }
    #[cfg(not(unix))]
    {
        let _ = (connection, folder_id, root);
        false
    }
}

// Remember directory devices so an unmounted drive's empty mount point (or
// a vanished nested mount) cannot be mistaken for deleted catalogue content.
//
// A library carried to another machine or disk layout records storage that
// no longer exists, which looks exactly like an unmounted drive. The two
// differ in one way: an empty mount point holds none of the library's
// photos. So storage that changed is accepted, and recorded afresh, when a
// photo the library already has under it is still on disk.
fn verify_scan_devices(connection: &Connection, folder_id: i64) -> Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if let Some(saved) = db::scan_memory::storage(connection, folder_id)? {
            let mut devices: HashMap<String, ScanStorageIdentity> = serde_json::from_str(&saved)?;
            #[cfg(target_os = "linux")]
            let mounts = read_mounts()?;
            let mut changed: Vec<String> = Vec::new();
            for (path, identity) in &devices {
                let mut ancestor = Path::new(path);
                let metadata = loop {
                    match fs::metadata(ancestor) {
                        Ok(metadata) => break metadata,
                        // Below a folder without access, the nearest folder
                        // that can be asked speaks for the storage.
                        Err(error)
                            if matches!(
                                error.kind(),
                                std::io::ErrorKind::NotFound | std::io::ErrorKind::PermissionDenied
                            ) =>
                        {
                            ancestor = ancestor.parent().context("scan storage is unavailable")?;
                        }
                        Err(error) => return Err(error.into()),
                    }
                };
                #[cfg(target_os = "linux")]
                let matches = match identity {
                    ScanStorageIdentity::Mount { mount, .. } => {
                        mount_identity(ancestor, &mounts).is_some_and(|current| &current == mount)
                    }
                    ScanStorageIdentity::Device(device) => metadata.dev() == *device,
                };
                #[cfg(not(target_os = "linux"))]
                let matches = match identity {
                    ScanStorageIdentity::Mount { device, .. }
                    | ScanStorageIdentity::Device(device) => metadata.dev() == *device,
                };
                if !matches {
                    changed.push(path.clone());
                }
            }
            if changed.is_empty() {
                return Ok(());
            }
            // Judge each recorded storage as a whole: every path that was on
            // it moves together, or none does.
            let mut accepted: Vec<String> = Vec::new();
            for path in &changed {
                if accepted.contains(path) {
                    continue;
                }
                let group: Vec<String> = devices
                    .iter()
                    .filter(|(_, identity)| *identity == &devices[path])
                    .map(|(other, _)| other.clone())
                    .collect();
                if !group
                    .iter()
                    .any(|root| known_photo_present(connection, root))
                {
                    anyhow::bail!(
                        "scan storage changed or was unmounted: {path} (none of the library's photos there are present; is the drive mounted?)"
                    );
                }
                accepted.extend(group);
            }
            #[cfg(target_os = "linux")]
            let current = |path: &str| -> Result<ScanStorageIdentity> {
                Ok(ScanStorageIdentity::Mount {
                    device: fs::metadata(path)?.dev(),
                    mount: mount_identity(Path::new(path), &mounts)
                        .context("scan storage mount is unavailable")?,
                })
            };
            #[cfg(not(target_os = "linux"))]
            let current = |path: &str| -> Result<ScanStorageIdentity> {
                Ok(ScanStorageIdentity::Device(fs::metadata(path)?.dev()))
            };
            for path in &accepted {
                match current(path) {
                    Ok(identity) => {
                        devices.insert(path.clone(), identity);
                    }
                    // A subfolder that is gone now is reconciled by the scan.
                    Err(_) => {
                        devices.remove(path);
                    }
                }
            }
            eprintln!(
                "SCAN: storage for {} folder(s) changed and still holds the library's photos; recorded the new storage",
                accepted.len()
            );
            db::scan_memory::remember_storage(
                connection,
                folder_id,
                &serde_json::to_string(&devices)?,
            )?;
        }
    }
    let _ = (connection, folder_id);
    Ok(())
}

/// Whether a photo the library already has in `root` (or below it) is on
/// disk. Proves `root` is real storage rather than an empty mount point.
#[cfg(unix)]
fn known_photo_present(connection: &Connection, root: &str) -> bool {
    const SAMPLE: i64 = 64;
    let Ok(mut statement) = connection.prepare(&format!(
        "SELECT p.path FROM photos p JOIN folders f ON f.id = p.folder_id
         WHERE f.path = ?1 OR {} ORDER BY p.id LIMIT ?2",
        db::inside_sql("f.path", "?1")
    )) else {
        return false;
    };
    let Ok(rows) = statement.query_map(rusqlite::params![root, SAMPLE], |row| {
        row.get::<_, String>(0)
    }) else {
        return false;
    };
    let present = rows
        .flatten()
        .any(|path| !path.contains("://") && Path::new(&path).is_file());
    present
}

fn remember_scan_devices(
    connection: &Connection,
    folder_id: i64,
    folders: &[(String, Option<String>)],
    unread: &[String],
) -> Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        // What is known of folders this scan could not read stays known.
        let mut devices = db::scan_memory::storage(connection, folder_id)?
            .and_then(|saved| {
                serde_json::from_str::<HashMap<String, ScanStorageIdentity>>(&saved).ok()
            })
            .unwrap_or_default();
        devices.retain(|path, _| db::path_is_excluded(path, unread));
        #[cfg(target_os = "linux")]
        let mounts = read_mounts()?;
        for (path, _) in folders {
            if !path.contains("://") {
                let device = fs::metadata(path)?.dev();
                #[cfg(target_os = "linux")]
                let identity = ScanStorageIdentity::Mount {
                    device,
                    mount: mount_identity(Path::new(path), &mounts)
                        .context("scan storage mount is unavailable")?,
                };
                #[cfg(not(target_os = "linux"))]
                let identity = ScanStorageIdentity::Device(device);
                devices.insert(path.clone(), identity);
            }
        }
        db::scan_memory::remember_storage(
            connection,
            folder_id,
            &serde_json::to_string(&devices)?,
        )?;
    }
    let _ = (connection, folder_id, folders, unread);
    Ok(())
}

#[cfg(unix)]
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize, PartialEq)]
#[serde(untagged)]
enum ScanStorageIdentity {
    Device(u64),
    Mount { device: u64, mount: String },
}

#[cfg(target_os = "linux")]
fn read_mounts() -> Result<Vec<(PathBuf, String)>> {
    let data = fs::read_to_string("/proc/self/mountinfo")?;
    let disk_ids = fs::read_dir("/dev/disk/by-uuid")
        .ok()
        .into_iter()
        .flatten()
        .filter_map(|entry| {
            let entry = entry.ok()?;
            Some((
                fs::canonicalize(entry.path()).ok()?,
                entry.file_name().to_string_lossy().into_owned(),
            ))
        })
        .collect::<HashMap<_, _>>();
    let mut mounts = Vec::new();
    for line in data.lines() {
        let Some((fields, filesystem)) = line.split_once(" - ") else {
            continue;
        };
        let fields: Vec<_> = fields.split_whitespace().collect();
        let filesystem: Vec<_> = filesystem.split_whitespace().collect();
        if fields.len() < 5 || filesystem.len() < 2 {
            continue;
        }
        let mount_path = PathBuf::from(unescape_mount_field(fields[4]));
        let source = fs::canonicalize(filesystem[1])
            .ok()
            .and_then(|path| disk_ids.get(&path).map(|uuid| format!("uuid:{uuid}")))
            .unwrap_or_else(|| filesystem[1].to_string());
        let identity = format!("{}|{}|{}|{}", filesystem[0], source, fields[3], fields[4]);
        mounts.push((mount_path, identity));
    }
    Ok(mounts)
}

#[cfg(target_os = "linux")]
fn unescape_mount_field(field: &str) -> String {
    let mut result = Vec::with_capacity(field.len());
    let bytes = field.as_bytes();
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'\\'
            && index + 3 < bytes.len()
            && bytes[index + 1..index + 4].iter().all(u8::is_ascii_digit)
        {
            if let Ok(value) = u8::from_str_radix(&field[index + 1..index + 4], 8) {
                result.push(value);
                index += 4;
                continue;
            }
        }
        result.push(bytes[index]);
        index += 1;
    }
    String::from_utf8_lossy(&result).into_owned()
}

#[cfg(target_os = "linux")]
fn mount_identity(path: &Path, mounts: &[(PathBuf, String)]) -> Option<String> {
    mounts
        .iter()
        .filter(|(mount_path, _)| path.starts_with(mount_path))
        .max_by_key(|(mount_path, _)| mount_path.as_os_str().len())
        .map(|(_, identity)| identity.clone())
}

fn root_is_available(root: &str) -> bool {
    #[cfg(target_os = "linux")]
    if crate::network_shares::private(root) {
        return crate::network_shares::stat(root)
            .map(|m| m.is_dir)
            .unwrap_or(false);
    }
    if root.contains("://") {
        crate::source::file(root).query_exists(gio::Cancellable::NONE)
    } else {
        Path::new(root).is_dir()
    }
}

/// Index one newly saved image without scanning its siblings. Share the scan
/// lock so a scan with an older directory listing cannot prune the new row.
#[cfg(target_os = "linux")]
pub(crate) fn index_saved_photo(database: &Path, path: &Path) -> Result<i64> {
    let folder = path
        .parent()
        .and_then(Path::to_str)
        .context("Invalid folder")?;
    let name = path.to_str().context("Invalid photo path")?;
    let info = crate::source::file(name).query_info(
        "time::modified,standard::size",
        gio::FileQueryInfoFlags::NONE,
        gio::Cancellable::NONE,
    )?;
    let metadata = read_metadata(name, &info)?;
    let _guard = acquire_scan_lock(SCAN_LOCK.get_or_init(|| Mutex::new(())));
    let connection = db::open_existing(database)?;
    let tx = db::write(&connection)?;
    anyhow::ensure!(
        !db::path_is_excluded(name, &db::excluded_folders(&tx)?),
        "The destination is excluded from this library"
    );
    // The new file must not appear as a photo that was here and is hidden.
    missing_photos::file_found(
        &tx,
        name,
        metadata.mtime,
        metadata.size_bytes,
        chrono::Utc::now().timestamp_millis(),
    )?;
    let folder_id = db::insert_folder(&tx, folder)?;
    let id = db::upsert_photo(&tx, path, Some(folder_id), &metadata)?;
    tx.commit()?;
    Ok(id)
}

/// Scan `root` on its own thread and report to `events`. Whatever happens,
/// the last event is the scan's one end: `Finished` or `Cancelled`.
pub fn spawn_scan_mode(
    root: String,
    database: PathBuf,
    events: Sender<ScanEvent>,
    resume: bool,
) -> ScanControl {
    let control = ScanControl::default();
    let worker_control = control.clone();
    std::thread::spawn(move || {
        let mut scanned = Scanned::default();
        let work = std::panic::AssertUnwindSafe(|| {
            // An error or a crash drops it, which stops it before the end is
            // reported.
            let mut previews = PreviewMaker::new(&events, &worker_control);
            scan_in_turn(
                &root,
                &database,
                &events,
                &worker_control,
                resume,
                &mut scanned,
                &mut previews,
            )?;
            // The next scan may start now: previews need no turn.
            if previews.added() > 0 {
                scanned.failed += previews.finish();
                scanned.stopped = worker_control.is_cancelled();
            }
            Ok(())
        });
        let result = std::panic::catch_unwind(work)
            .unwrap_or_else(|_| Err(anyhow::anyhow!("The scan stopped unexpectedly")));
        if let Err(error) = result {
            scanned.failed += 1;
            scanned.stopped = false;
            send(
                Some(&events),
                ScanEvent::Failed {
                    path: PathBuf::from(root),
                    error: error.to_string(),
                },
            );
        }
        let imported = scanned.imported;
        send(
            Some(&events),
            if scanned.stopped {
                ScanEvent::Cancelled { imported }
            } else {
                ScanEvent::Finished {
                    imported,
                    failed: scanned.failed,
                }
            },
        );
    });
    control
}

/// Wait for the scan's turn, then scan.
fn scan_in_turn(
    root: &str,
    database: &Path,
    events: &Sender<ScanEvent>,
    control: &ScanControl,
    resume: bool,
    scanned: &mut Scanned,
    previews: &mut PreviewMaker,
) -> Result<()> {
    let _guard = acquire_scan_lock(SCAN_LOCK.get_or_init(|| Mutex::new(())));
    if control.is_cancelled() {
        scanned.stopped = true;
        return Ok(());
    }
    send(
        Some(events),
        ScanEvent::Started {
            root: PathBuf::from(root),
        },
    );
    scan_root(
        root,
        database,
        Some(events),
        control,
        resume,
        scanned,
        Some(previews),
    )?;
    follow_video_switches(root, database, Some(events), scanned.stopped)
}

/// The switches may have changed while the scan ran.
fn follow_video_switches(
    root: &str,
    database: &Path,
    events: Option<&Sender<ScanEvent>>,
    stopped: bool,
) -> Result<()> {
    let connection = db::open_existing(database)?;
    if crate::clip::follow_switches(&connection)? {
        send_library_counts(events, &connection);
    }
    if !stopped {
        crate::clip::searched(&connection, root)?;
    }
    Ok(())
}

fn send(events: Option<&Sender<ScanEvent>>, event: ScanEvent) {
    if let Some(events) = events {
        let _ = events.send(event);
    }
}

fn send_library_counts(events: Option<&Sender<ScanEvent>>, connection: &Connection) {
    if let Ok(counts) = db::sidebar_counts(connection) {
        send(events, ScanEvent::LibraryCountsChanged { counts });
    }
}

#[cfg(test)]
fn collect_files(
    root: &gio::File,
    events: Option<&Sender<ScanEvent>>,
    control: &ScanControl,
) -> Result<(
    Vec<(gio::File, gio::FileInfo, String)>,
    Vec<(String, Option<String>)>,
    Vec<String>,
)> {
    collect_files_filtered(root, events, control, &[])
}

fn collect_files_filtered(
    root: &gio::File,
    events: Option<&Sender<ScanEvent>>,
    control: &ScanControl,
    excluded: &[String],
) -> Result<(
    Vec<(gio::File, gio::FileInfo, String)>,
    Vec<(String, Option<String>)>,
    Vec<String>,
)> {
    let root_path = crate::source::reference(root);
    let mut pending = vec![(root.clone(), root_path.clone(), None, Vec::<PathBuf>::new())];
    let mut files = Vec::new();
    let mut folders = Vec::new();
    let mut unread = Vec::new();
    let mut last_reported = 0usize;
    let mut last_report = std::time::Instant::now();
    while let Some((directory, folder_path, parent_path, mut ancestors)) = pending.pop() {
        if db::path_is_excluded(&folder_path, excluded) {
            continue;
        }
        if control.is_cancelled() {
            break;
        }

        // Follow directory links unless they lead to a folder this one is in,
        // also above the root: Wine's `z:` is a link to `/`, the whole disk.
        if let Some(path) = directory.path() {
            let resolved = match std::fs::canonicalize(&path) {
                Ok(resolved) => resolved,
                Err(error) if parent_path.is_some() => {
                    skip_unread(events, &mut unread, folder_path, &error);
                    continue;
                }
                Err(error) => {
                    return Err(error)
                        .with_context(|| format!("could not resolve {}", path.display()))
                }
            };
            if ancestors.iter().any(|inside| inside.starts_with(&resolved)) {
                continue;
            }
            ancestors.push(resolved);
        }
        let enumerator = match directory.enumerate_children(
            "standard::name,standard::type,time::modified,standard::size",
            gio::FileQueryInfoFlags::NONE,
            gio::Cancellable::NONE,
        ) {
            Ok(enumerator) => enumerator,
            // One unreadable subfolder (e.g. a root-owned build sandbox)
            // must not abort the whole import; only the root is fatal.
            Err(error) if parent_path.is_some() => {
                skip_unread(events, &mut unread, folder_path, &error);
                continue;
            }
            Err(error) => {
                return Err(error).with_context(|| format!("could not list {}", directory.uri()))
            }
        };
        folders.push((folder_path.clone(), parent_path));
        while let Some(info) = enumerator.next_file(gio::Cancellable::NONE)? {
            if control.is_cancelled() {
                break;
            }
            let child = enumerator.child(&info);
            if db::path_is_excluded(&crate::source::reference(&child), excluded) {
                continue;
            }
            let file_type = info.file_type();
            let taken = match file_type {
                gio::FileType::Directory => intake(&info.name(), true),
                gio::FileType::Regular => intake(&info.name(), false),
                _ => Intake::Skip,
            };
            match taken {
                Intake::Folder => pending.push((
                    child.clone(),
                    crate::source::reference(&child),
                    Some(folder_path.clone()),
                    ancestors.clone(),
                )),
                Intake::Photo => {
                    files.push((child, info, folder_path.clone()));
                    report_discovery_progress(
                        events,
                        files.len(),
                        &mut last_reported,
                        &mut last_report,
                    );
                }
                // A folder that lists names but gives no access to what they
                // are: nothing in it is known to be there, or gone.
                Intake::Skip
                    if file_type == gio::FileType::Unknown
                        && unread.last() != Some(&folder_path) =>
                {
                    skip_unread(
                        events,
                        &mut unread,
                        folder_path.clone(),
                        &"no access to its files",
                    );
                }
                Intake::Skip => {}
            }
        }
    }
    if files.len() != last_reported {
        send(events, ScanEvent::DiscoveryProgress { found: files.len() });
    }
    Ok((files, folders, unread))
}

/// Report a folder the scan could not read, and remember that nothing is
/// known of what is in it.
fn skip_unread(
    events: Option<&Sender<ScanEvent>>,
    unread: &mut Vec<String>,
    folder: String,
    error: &dyn std::fmt::Display,
) {
    eprintln!("WARNING: skipping unreadable folder {folder}: {error}");
    send(
        events,
        ScanEvent::Failed {
            path: PathBuf::from(&folder),
            error: format!("Folder could not be read and was skipped: {error}"),
        },
    );
    unread.push(folder);
}

fn raw_jpeg_pair_counts(
    files: &[(gio::File, gio::FileInfo, String)],
    discovered_folders: &[(String, Option<String>)],
) -> HashMap<String, i64> {
    #[derive(Default)]
    struct PairState {
        raw: bool,
        jpeg: bool,
    }

    let mut counts = discovered_folders
        .iter()
        .map(|(path, _)| (path.clone(), 0_i64))
        .collect::<HashMap<_, _>>();
    let mut pairs = HashMap::<(String, String), PairState>::new();

    for (_, info, folder_path) in files {
        let Some(half) = pair_half(&info.name()) else {
            continue;
        };
        let state = pairs.entry((folder_path.clone(), half.stem)).or_default();
        if half.raw {
            state.raw = true;
        } else {
            state.jpeg = true;
        }
    }

    for ((folder_path, _), state) in pairs {
        if state.raw && state.jpeg {
            *counts.entry(folder_path).or_insert(0) += 1;
        }
    }
    counts
}

fn report_discovery_progress(
    events: Option<&Sender<ScanEvent>>,
    found: usize,
    last_reported: &mut usize,
    last_report: &mut std::time::Instant,
) {
    if found.saturating_sub(*last_reported) >= 50
        || last_report.elapsed() >= std::time::Duration::from_millis(250)
    {
        send(events, ScanEvent::DiscoveryProgress { found });
        *last_reported = found;
        *last_report = std::time::Instant::now();
    }
}

fn remote_raw_thumbnail_unsupported(path: &str) -> bool {
    #[cfg(target_os = "linux")]
    {
        return is_raw(path)
            && crate::network_shares::private(path)
            && !crate::image_format::for_path(path).is_some_and(|format| format.id == "nikon_raw");
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = path;
        false
    }
}

fn is_raw(path: &str) -> bool {
    crate::image_format::uses(path, crate::image_format::DecoderKind::Raw)
}

fn is_heif(path: &str) -> bool {
    crate::image_format::uses(path, crate::image_format::DecoderKind::Heif)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn excluded_subfolder_does_not_reappear_on_parent_refresh() {
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let workspace =
            std::env::temp_dir().join(format!("pic-exclude-{}-{unique}", std::process::id()));
        let root = workspace.join("photos");
        let ignored = root.join("ignored");
        let kept = root.join("kept");
        fs::create_dir_all(&ignored).unwrap();
        fs::create_dir_all(&kept).unwrap();
        let database = workspace.join("catalog.db");
        let connection = Connection::open(&database).unwrap();
        connection.execute_batch(db::SCHEMA).unwrap();
        let root_path = root.to_str().unwrap();

        scan_with_control(root_path, &database, None, &ScanControl::default()).unwrap();
        let ignored_path = ignored.to_str().unwrap();
        let ignored_id = db::folders(&connection)
            .unwrap()
            .into_iter()
            .find(|folder| folder.path == ignored_path)
            .unwrap()
            .id;
        db::exclude_folder(&connection, ignored_path).unwrap();
        db::remove_folder(&connection, ignored_id).unwrap();

        scan_with_control(root_path, &database, None, &ScanControl::default()).unwrap();
        let paths = db::folders(&connection)
            .unwrap()
            .into_iter()
            .map(|folder| folder.path)
            .collect::<HashSet<_>>();
        assert!(!paths.contains(ignored_path));
        assert!(paths.contains(kept.to_str().unwrap()));

        db::restore_excluded_folder(&connection, ignored_path).unwrap();
        scan_with_control(root_path, &database, None, &ScanControl::default()).unwrap();
        assert!(db::folders(&connection)
            .unwrap()
            .iter()
            .any(|folder| folder.path == ignored_path));
        drop(connection);
        fs::remove_dir_all(workspace).unwrap();
    }

    #[test]
    fn a_refresh_catalogues_photos_in_new_subfolders() {
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let workspace = std::env::temp_dir().join(format!(
            "pic-refresh-new-subfolders-{}-{unique}",
            std::process::id()
        ));
        let root = workspace.join("photos");
        fs::create_dir_all(root.join("shoot")).unwrap();
        let database = workspace.join("catalog.db");
        let connection = Connection::open(&database).unwrap();
        connection.execute_batch(db::SCHEMA).unwrap();
        let write_jpeg = |path: &Path| {
            image::RgbImage::new(16, 12)
                .save_with_format(path, image::ImageFormat::Jpeg)
                .unwrap();
        };
        write_jpeg(&root.join("shoot/a.jpg"));
        let root_path = root.to_str().unwrap();
        scan_with_control(root_path, &database, None, &ScanControl::default()).unwrap();

        // After the import: a new subfolder of the root, and a new folder
        // nested in a known one.
        fs::create_dir_all(root.join("solo")).unwrap();
        fs::create_dir_all(root.join("shoot/new/deeper")).unwrap();
        write_jpeg(&root.join("solo/b.jpg"));
        write_jpeg(&root.join("shoot/new/deeper/c.jpg"));
        scan_with_control(root_path, &database, None, &ScanControl::default()).unwrap();

        let paths = db::photos(&connection, None, false, None)
            .unwrap()
            .into_iter()
            .map(|photo| photo.path)
            .collect::<HashSet<_>>();
        for name in ["shoot/a.jpg", "solo/b.jpg", "shoot/new/deeper/c.jpg"] {
            assert!(
                paths.contains(root.join(name).to_str().unwrap()),
                "{name}: {paths:?}"
            );
        }
        let folders = db::folders(&connection)
            .unwrap()
            .into_iter()
            .map(|folder| folder.path)
            .collect::<HashSet<_>>();
        for name in ["solo", "shoot/new", "shoot/new/deeper"] {
            assert!(
                folders.contains(root.join(name).to_str().unwrap()),
                "{name}: {folders:?}"
            );
        }
        drop(connection);
        fs::remove_dir_all(workspace).unwrap();
    }

    /// The switch decides what a scan finds; a video it knows keeps its marks
    /// while videos are off, and only a deleted file loses its row.
    #[test]
    fn a_scan_takes_videos_only_while_they_are_on_and_keeps_known_ones() {
        let workspace =
            std::env::temp_dir().join(format!("pic-scan-videos-{}", std::process::id()));
        let root = workspace.join("photos");
        fs::create_dir_all(&root).unwrap();
        let clip = crate::clip::details::tests::small_mp4();
        fs::write(root.join("first.mp4"), &clip).unwrap();
        let database = workspace.join("catalog.db");
        let c = Connection::open(&database).unwrap();
        c.execute_batch(db::SCHEMA).unwrap();
        let scan = || {
            let control = ScanControl::default();
            scan_with_control(root.to_str().unwrap(), &database, None, &control).unwrap();
        };
        let rows = || {
            c.prepare("SELECT clip_ms, height, rating, trashed FROM photos ORDER BY path")
                .unwrap()
                .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))
                .unwrap()
                .collect::<rusqlite::Result<Vec<(i64, i64, i64, i64)>>>()
                .unwrap()
        };
        scan();
        assert!(rows().is_empty(), "videos are off at first");
        crate::clip::set_enabled(&c, true).unwrap();
        scan();
        assert_eq!(rows(), [(9771, 1920, 0, 0)]);

        // Switched off while a scan runs: its end hides what is in the library.
        c.execute("UPDATE photos SET rating = 4", []).unwrap();
        db::set_setting(&c, "videos-enabled", "false").unwrap();
        let root_path = root.to_str().unwrap().to_owned();
        crate::clip::set_unsearched(&c, &[root_path, "/offline".into()]).unwrap();
        fs::write(root.join("second.mp4"), &clip).unwrap();
        scan();
        assert_eq!(rows(), [(9771, 1920, 4, 1)], "hidden, kept, no new one");
        assert_eq!(crate::clip::unsearched(&c), ["/offline"]);
        crate::clip::set_enabled(&c, true).unwrap();
        scan();
        assert_eq!(rows(), [(9771, 1920, 4, 0), (9771, 1920, 0, 0)]);
        fs::remove_file(root.join("second.mp4")).unwrap();
        scan();
        assert_eq!(rows(), [(9771, 1920, 4, 0)]);
        drop(c);
        fs::remove_dir_all(workspace).unwrap();
    }

    #[test]
    fn a_photo_that_only_lost_its_thumbnail_is_not_read_again() {
        let workspace = std::env::temp_dir().join(format!(
            "pic-scan-thumbnail-only-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let root = workspace.join("photos");
        fs::create_dir_all(&root).unwrap();
        let photo = root.join("a.nef");
        fs::write(&photo, b"not read").unwrap();
        let database = workspace.join("catalog.db");
        let connection = db::open(&database).unwrap();
        let info = gio::File::for_path(&photo)
            .query_info(
                "time::modified,standard::size",
                gio::FileQueryInfoFlags::NONE,
                gio::Cancellable::NONE,
            )
            .unwrap();
        let (mtime, size_bytes) = file_fingerprint(&info);
        let known = db::PhotoMetadata {
            camera: Some("kept".into()),
            aperture: Some(2.8),
            iso: Some(100),
            width: Some(60),
            height: Some(40),
            mtime,
            size_bytes,
            ..Default::default()
        };
        db::upsert_photo(&connection, &photo, None, &known).unwrap();
        let scanned = scan_with_control(
            root.to_str().unwrap(),
            &database,
            None,
            &ScanControl::default(),
        )
        .unwrap();
        let path = photo.to_str().unwrap().to_owned();
        assert_eq!(scanned.imported, 0);
        assert_eq!(scanned.thumbnails, [(path, mtime, size_bytes)]);
        let photos = db::photos(&connection, None, false, None).unwrap();
        assert_eq!(photos[0].camera.as_deref(), Some("kept"));
        drop(connection);
        fs::remove_dir_all(workspace).ok();
    }

    #[test]
    fn unchanged_photo_emits_skipped_path_on_refresh() {
        let workspace = std::env::temp_dir().join(format!(
            "pic-scan-report-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let root = workspace.join("photos");
        fs::create_dir_all(&root).unwrap();
        let photo = root.join("unchanged.jpg");
        image::RgbImage::new(16, 12)
            .save_with_format(&photo, image::ImageFormat::Jpeg)
            .unwrap();
        let database = workspace.join("catalog.db");
        let connection = Connection::open(&database).unwrap();
        connection.execute_batch(db::SCHEMA).unwrap();
        scan_with_control(
            root.to_str().unwrap(),
            &database,
            None,
            &ScanControl::default(),
        )
        .unwrap();
        let (sender, receiver) = std::sync::mpsc::channel();
        scan_with_control(
            root.to_str().unwrap(),
            &database,
            Some(&sender),
            &ScanControl::default(),
        )
        .unwrap();
        assert!(receiver.try_iter().any(
            |event| matches!(event, ScanEvent::FilesSkipped { paths } if paths.contains(&photo))
        ));
        drop(connection);
        fs::remove_dir_all(workspace).ok();
    }

    #[test]
    fn authorized_refresh_detects_added_modified_moved_and_removed_photos() {
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let workspace = std::env::temp_dir().join(format!(
            "pic-refresh-fingerprints-{}-{unique}",
            std::process::id()
        ));
        let root = workspace.join("photos");
        fs::create_dir_all(&root).unwrap();
        let database = workspace.join("catalog.db");
        let connection = Connection::open(&database).unwrap();
        connection.execute_batch(db::SCHEMA).unwrap();

        let write_jpeg = |path: &Path, width, height| {
            image::RgbImage::new(width, height)
                .save_with_format(path, image::ImageFormat::Jpeg)
                .unwrap();
        };
        let original = root.join("original.jpg");
        let moved = root.join("moved.jpg");
        let removed = root.join("removed.jpg");
        write_jpeg(&original, 32, 24);
        write_jpeg(&moved, 24, 16);
        write_jpeg(&removed, 16, 12);
        scan_with_control(
            root.to_str().unwrap(),
            &database,
            None,
            &ScanControl::default(),
        )
        .unwrap();

        let moved_path = root.join("renamed.jpg");
        fs::rename(&moved, &moved_path).unwrap();
        write_jpeg(&original, 64, 48);
        let added = root.join("added.jpg");
        write_jpeg(&added, 20, 30);
        fs::remove_file(&removed).unwrap();
        scan_with_control(
            root.to_str().unwrap(),
            &database,
            None,
            &ScanControl::default(),
        )
        .unwrap();

        let photos = db::photos(&connection, None, false, None).unwrap();
        let by_path = photos
            .into_iter()
            .map(|photo| (photo.path.clone(), photo))
            .collect::<HashMap<_, _>>();
        assert_eq!(by_path.len(), 3);
        assert_eq!(by_path[original.to_str().unwrap()].width, Some(64));
        assert!(by_path.contains_key(moved_path.to_str().unwrap()));
        assert!(!by_path.contains_key(moved.to_str().unwrap()));
        assert!(!by_path.contains_key(removed.to_str().unwrap()));
        assert_eq!(by_path[added.to_str().unwrap()].height, Some(30));

        drop(connection);
        fs::remove_dir_all(workspace).unwrap();
    }

    #[test]
    fn refresh_removes_deleted_subfolders_but_keeps_existing_empty_folders() {
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let workspace =
            std::env::temp_dir().join(format!("pic-refresh-{}-{unique}", std::process::id()));
        let root = workspace.join("photos");
        let deleted = root.join("deleted/nested");
        let empty = root.join("empty");
        fs::create_dir_all(&deleted).unwrap();
        fs::create_dir_all(&empty).unwrap();
        let database = workspace.join("catalog.db");
        let connection = Connection::open(&database).unwrap();
        connection.execute_batch(db::SCHEMA).unwrap();
        let root_path = root.to_str().unwrap();
        scan_with_control(root_path, &database, None, &ScanControl::default()).unwrap();
        let deleted_id = db::folders(&connection)
            .unwrap()
            .into_iter()
            .find(|folder| folder.path == deleted.to_str().unwrap())
            .unwrap()
            .id;
        let photo_path = deleted.join("old.jpg");
        db::upsert_photo(
            &connection,
            &photo_path,
            Some(deleted_id),
            &db::PhotoMetadata::default(),
        )
        .unwrap();
        fs::remove_dir_all(root.join("deleted")).unwrap();

        scan_with_control(root_path, &database, None, &ScanControl::default()).unwrap();
        let paths = db::folders(&connection)
            .unwrap()
            .into_iter()
            .map(|folder| folder.path)
            .collect::<HashSet<_>>();
        assert!(!paths.contains(deleted.to_str().unwrap()));
        assert!(!paths.contains(root.join("deleted").to_str().unwrap()));
        assert!(paths.contains(empty.to_str().unwrap()));
        assert!(paths.contains(root_path));
        assert_eq!(
            connection
                .query_row("SELECT COUNT(*) FROM photos", [], |row| row
                    .get::<_, i64>(0))
                .unwrap(),
            0
        );

        // Without a saved storage identity, an unavailable root is ambiguous.
        connection
            .execute("DELETE FROM folder_scan_memory", [])
            .unwrap();
        fs::remove_dir_all(&root).unwrap();
        assert!(scan_with_control(root_path, &database, None, &ScanControl::default()).is_err());
        assert_eq!(db::folders(&connection).unwrap().len(), paths.len());
        drop(connection);
        fs::remove_dir_all(workspace).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn refresh_keeps_an_imported_folder_that_is_gone_from_connected_storage() {
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let workspace =
            std::env::temp_dir().join(format!("pic-root-deletion-{}-{unique}", std::process::id()));
        let root = workspace.join("photos");
        fs::create_dir_all(&root).unwrap();
        let database = workspace.join("catalog.db");
        let connection = Connection::open(&database).unwrap();
        connection.execute_batch(db::SCHEMA).unwrap();
        scan_with_control(
            root.to_str().unwrap(),
            &database,
            None,
            &ScanControl::default(),
        )
        .unwrap();
        let folder_id = db::folders(&connection)
            .unwrap()
            .into_iter()
            .find(|folder| folder.path == root.to_str().unwrap())
            .unwrap()
            .id;
        let photo_id = db::upsert_photo(
            &connection,
            &root.join("deleted.png"),
            Some(folder_id),
            &db::PhotoMetadata::default(),
        )
        .unwrap();
        fs::remove_dir_all(&root).unwrap();
        let error = scan_with_control(
            root.to_str().unwrap(),
            &database,
            None,
            &ScanControl::default(),
        )
        .unwrap_err();
        assert!(error.to_string().contains("renamed, moved or deleted"));
        assert!(db::folder_exists(&connection, folder_id).unwrap());
        assert!(!db::photo(&connection, photo_id).unwrap().unwrap().trashed);
        drop(connection);
        fs::remove_dir_all(workspace).unwrap();
    }

    #[test]
    fn refresh_reports_deleted_photo_ids_when_its_folder_still_exists() {
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let workspace = std::env::temp_dir().join(format!(
            "pic-photo-deletion-{}-{unique}",
            std::process::id()
        ));
        let root = workspace.join("photos");
        fs::create_dir_all(&root).unwrap();
        let database = workspace.join("catalog.db");
        let connection = Connection::open(&database).unwrap();
        connection.execute_batch(db::SCHEMA).unwrap();
        let folder_id = db::insert_folder(&connection, root.to_str().unwrap()).unwrap();
        let photo_id = db::upsert_photo(
            &connection,
            &root.join("deleted.png"),
            Some(folder_id),
            &db::PhotoMetadata::default(),
        )
        .unwrap();
        let (sender, receiver) = std::sync::mpsc::channel();
        scan_with_control(
            root.to_str().unwrap(),
            &database,
            Some(&sender),
            &ScanControl::default(),
        )
        .unwrap();
        let removed = receiver
            .try_iter()
            .filter_map(|event| match event {
                ScanEvent::PhotosRemoved { ids } => Some(ids),
                _ => None,
            })
            .flatten()
            .collect::<Vec<_>>();
        assert_eq!(removed, vec![photo_id]);
        assert!(db::photo(&connection, photo_id).unwrap().is_none());
        assert!(db::folder_exists(&connection, folder_id).unwrap());
        drop(connection);
        fs::remove_dir_all(workspace).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn refresh_preserves_catalogue_when_mount_point_changes_device() {
        use std::os::unix::fs::MetadataExt;
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let workspace =
            std::env::temp_dir().join(format!("pic-unmount-{}-{unique}", std::process::id()));
        let root = workspace.join("mount");
        fs::create_dir_all(&root).unwrap();
        let database = workspace.join("catalog.db");
        let connection = Connection::open(&database).unwrap();
        connection.execute_batch(db::SCHEMA).unwrap();
        let root_path = root.to_str().unwrap();
        let root_id = db::insert_folder(&connection, root_path).unwrap();
        let child_id =
            db::insert_folder(&connection, root.join("missing").to_str().unwrap()).unwrap();
        db::upsert_photo(
            &connection,
            &root.join("missing/photo.jpg"),
            Some(child_id),
            &db::PhotoMetadata::default(),
        )
        .unwrap();
        // Model the device difference caused by unmounting: the mount point
        // exists, but belongs to the host filesystem instead of the saved drive.
        let devices = HashMap::from([(
            root_path.to_string(),
            fs::metadata(&root).unwrap().dev().wrapping_add(1),
        )]);
        db::scan_memory::remember_storage(
            &connection,
            root_id,
            &serde_json::to_string(&devices).unwrap(),
        )
        .unwrap();
        assert!(scan_with_control(root_path, &database, None, &ScanControl::default()).is_err());
        assert!(db::folder_exists(&connection, child_id).unwrap());
        assert_eq!(
            connection
                .query_row("SELECT COUNT(*) FROM photos", [], |row| row
                    .get::<_, i64>(0))
                .unwrap(),
            1
        );
        // Some unmounts remove the mount directory altogether.
        fs::remove_dir_all(&root).unwrap();
        assert!(scan_with_control(root_path, &database, None, &ScanControl::default()).is_err());
        assert!(db::folder_exists(&connection, child_id).unwrap());
        assert_eq!(
            connection
                .query_row("SELECT COUNT(*) FROM photos", [], |row| row
                    .get::<_, i64>(0))
                .unwrap(),
            1
        );
        drop(connection);
        fs::remove_dir_all(workspace).unwrap();
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn mount_identity_survives_device_number_change_and_rejects_other_storage() {
        use std::os::unix::fs::MetadataExt;
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let workspace = std::env::temp_dir().join(format!(
            "pic-mount-identity-{}-{unique}",
            std::process::id()
        ));
        fs::create_dir_all(&workspace).unwrap();
        let database = workspace.join("catalog.db");
        let connection = Connection::open(&database).unwrap();
        connection.execute_batch(db::SCHEMA).unwrap();
        let path = workspace.to_str().unwrap().to_string();
        let folder_id = db::insert_folder(&connection, &path).unwrap();
        let mount = mount_identity(&workspace, &read_mounts().unwrap()).unwrap();
        let wrong_device = fs::metadata(&workspace).unwrap().dev().wrapping_add(1);
        let identity = HashMap::from([(
            path.clone(),
            ScanStorageIdentity::Mount {
                device: wrong_device,
                mount: mount.clone(),
            },
        )]);
        db::scan_memory::remember_storage(
            &connection,
            folder_id,
            &serde_json::to_string(&identity).unwrap(),
        )
        .unwrap();
        verify_scan_devices(&connection, folder_id).unwrap();
        let wrong_mount = HashMap::from([(
            path,
            ScanStorageIdentity::Mount {
                device: wrong_device,
                mount: format!("{mount}-other"),
            },
        )]);
        db::scan_memory::remember_storage(
            &connection,
            folder_id,
            &serde_json::to_string(&wrong_mount).unwrap(),
        )
        .unwrap();
        assert!(verify_scan_devices(&connection, folder_id).is_err());
        drop(connection);
        fs::remove_dir_all(workspace).unwrap();
    }

    /// Folder ids start again after Clear all: a new folder must not inherit
    /// what a scan remembered about an old folder's drive.
    #[cfg(target_os = "linux")]
    #[test]
    fn clear_all_forgets_what_scans_remembered_about_folders() {
        let workspace =
            std::env::temp_dir().join(format!("pic-scan-memory-{}", std::process::id()));
        let _ = fs::remove_dir_all(&workspace);
        let folder = workspace.join("photos");
        fs::create_dir_all(&folder).unwrap();
        let database = workspace.join("library.db");
        let connection = db::open(&database).unwrap();
        // A folder on a drive that is not connected now.
        let drive = workspace.join("drive").to_str().unwrap().to_string();
        let old = db::insert_folder(&connection, &drive).unwrap();
        let devices = HashMap::from([(
            drive,
            ScanStorageIdentity::Mount {
                device: 56,
                mount: "ext4|uuid:elsewhere|/|/media/drive".to_owned(),
            },
        )]);
        db::scan_memory::remember_storage(
            &connection,
            old,
            &serde_json::to_string(&devices).unwrap(),
        )
        .unwrap();

        db::clear_all(&connection).unwrap();
        let root = folder.to_str().unwrap();
        assert!(db::insert_folder(&connection, root).unwrap() <= old);
        scan_with_control(root, &database, None, &ScanControl::default()).unwrap();

        drop(connection);
        fs::remove_dir_all(workspace).unwrap();
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn changed_storage_is_accepted_only_while_the_library_photos_are_there() {
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let workspace =
            std::env::temp_dir().join(format!("pic-moved-library-{}-{unique}", std::process::id()));
        let subfolder = workspace.join("sub");
        fs::create_dir_all(&subfolder).unwrap();
        let connection = Connection::open_in_memory().unwrap();
        connection.execute_batch(db::SCHEMA).unwrap();
        let root = workspace.to_str().unwrap().to_string();
        let sub = subfolder.to_str().unwrap().to_string();
        let folder_id = db::insert_folder(&connection, &root).unwrap();
        let sub_id = db::insert_folder(&connection, &sub).unwrap();
        let photo = subfolder.join("known.jpg");
        connection
            .execute(
                "INSERT INTO photos (path, folder_id) VALUES (?1, ?2)",
                rusqlite::params![photo.to_str().unwrap(), sub_id],
            )
            .unwrap();
        // Recorded on another machine: a /home partition that is not here.
        let elsewhere = ScanStorageIdentity::Mount {
            device: 56,
            mount: "btrfs|uuid:elsewhere|/home01|/home".to_owned(),
        };
        let record_elsewhere = || {
            let devices = HashMap::from([
                (root.clone(), elsewhere.clone()),
                (sub.clone(), elsewhere.clone()),
            ]);
            db::scan_memory::remember_storage(
                &connection,
                folder_id,
                &serde_json::to_string(&devices).unwrap(),
            )
            .unwrap();
        };

        // An empty mount point: none of the library's photos are there.
        record_elsewhere();
        let error = verify_scan_devices(&connection, folder_id).unwrap_err();
        assert!(
            error.to_string().contains("is the drive mounted"),
            "{error:#}"
        );
        let saved = db::scan_memory::storage(&connection, folder_id)
            .unwrap()
            .unwrap();
        let unchanged: HashMap<String, ScanStorageIdentity> = serde_json::from_str(&saved).unwrap();
        assert!(unchanged.values().all(|identity| identity == &elsewhere));

        // The library's photo is present: the new storage is recorded for
        // every path on the old one, and later checks pass without photos.
        fs::write(&photo, b"jpeg").unwrap();
        verify_scan_devices(&connection, folder_id).unwrap();
        let saved = db::scan_memory::storage(&connection, folder_id)
            .unwrap()
            .unwrap();
        let recorded: HashMap<String, ScanStorageIdentity> = serde_json::from_str(&saved).unwrap();
        assert_eq!(recorded.len(), 2);
        assert!(recorded.values().all(|identity| identity != &elsewhere));
        fs::remove_file(&photo).unwrap();
        verify_scan_devices(&connection, folder_id).unwrap();

        drop(connection);
        fs::remove_dir_all(workspace).unwrap();
    }

    use std::time::{SystemTime, UNIX_EPOCH};

    #[cfg(unix)]
    #[test]
    fn recursive_collection_skips_ancestor_symlink_but_follows_other_links() {
        use std::os::unix::fs::symlink;
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root =
            std::env::temp_dir().join(format!("pic-scan-cycle-{}-{unique}", std::process::id()));
        let nested = root.join("nested");
        fs::create_dir_all(&nested).unwrap();
        fs::write(nested.join("photo.jpg"), []).unwrap();
        symlink(&root, nested.join("loop")).unwrap();
        symlink(&nested, root.join("alias")).unwrap();
        // As Wine's `z:`: a link to what the root itself is in.
        symlink(root.parent().unwrap(), nested.join("above")).unwrap();

        let (files, folders, _) =
            collect_files(&gio::File::for_path(&root), None, &ScanControl::default()).unwrap();
        assert_eq!(files.len(), 2);
        assert!(folders.iter().any(|(path, _)| path.ends_with("alias")));
        assert!(!folders.iter().any(|(path, _)| path.ends_with("loop")));
        assert!(!folders.iter().any(|(path, _)| path.contains("above")));
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn recursive_collection_reaches_nested_photo_below_imported_root() {
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!(
            "pic-rs-scanner-recursion-{}-{unique}",
            std::process::id()
        ));
        let nested = root.join("Marianne Lotter").join("FB-Marianne");
        fs::create_dir_all(&nested).unwrap();
        let photo = nested.join("photo.jpg");
        fs::write(&photo, []).unwrap();

        let (files, folders, _) =
            collect_files(&gio::File::for_path(&root), None, &ScanControl::default()).unwrap();
        assert!(files
            .iter()
            .any(|(_, _, folder)| folder.ends_with("FB-Marianne")));
        assert!(folders
            .iter()
            .any(|(folder, _)| folder.ends_with("FB-Marianne")));

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn unreadable_subfolder_is_skipped_without_aborting_the_import() {
        use std::os::unix::fs::PermissionsExt;
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!(
            "pic-rs-scanner-unreadable-{}-{unique}",
            std::process::id()
        ));
        let locked = root.join("locked");
        fs::create_dir_all(&locked).unwrap();
        fs::write(root.join("photo.jpg"), []).unwrap();
        fs::set_permissions(&locked, fs::Permissions::from_mode(0o311)).unwrap();

        let (sender, receiver) = std::sync::mpsc::channel();
        let result = collect_files(
            &gio::File::for_path(&root),
            Some(&sender),
            &ScanControl::default(),
        );
        fs::set_permissions(&locked, fs::Permissions::from_mode(0o755)).unwrap();
        let _ = fs::remove_dir_all(&root);
        drop(sender);

        let (files, folders, unread) = result.unwrap();
        assert_eq!(unread, [locked.to_str().unwrap()]);
        assert_eq!(files.len(), 1);
        assert!(!folders.iter().any(|(path, _)| path.ends_with("locked")));
        // The skipped folder appears in the import log.
        assert!(receiver.into_iter().any(|event| matches!(
            event,
            ScanEvent::Failed { path, error } if path == locked && error.contains("skipped")
        )));
    }

    #[test]
    fn collection_reports_discovery_progress_in_bounded_batches() {
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!(
            "pic-rs-scanner-progress-{}-{unique}",
            std::process::id()
        ));
        fs::create_dir_all(&root).unwrap();
        for index in 0..51 {
            fs::write(root.join(format!("photo-{index}.jpg")), []).unwrap();
        }
        let (sender, receiver) = std::sync::mpsc::channel();

        let (files, _, _) = collect_files(
            &gio::File::for_path(&root),
            Some(&sender),
            &ScanControl::default(),
        )
        .unwrap();
        drop(sender);
        let progress = receiver
            .into_iter()
            .filter_map(|event| match event {
                ScanEvent::DiscoveryProgress { found } => Some(found),
                _ => None,
            })
            .collect::<Vec<_>>();

        assert_eq!(files.len(), 51);
        assert!(progress.contains(&50));
        assert_eq!(progress.last(), Some(&51));
        let _ = fs::remove_dir_all(&root);
    }
}

/// Whether a scan holds its turn now.
pub fn scan_running() -> bool {
    matches!(
        SCAN_LOCK.get_or_init(|| Mutex::new(())).try_lock(),
        Err(std::sync::TryLockError::WouldBlock)
    )
}

/// A turn of its own between scans: while it is held, no scan runs.
pub struct NoScan {
    _guard: std::sync::MutexGuard<'static, ()>,
}

impl NoScan {
    /// Waits for a running scan to finish, so never on the GTK thread.
    pub fn wait() -> Self {
        Self {
            _guard: acquire_scan_lock(SCAN_LOCK.get_or_init(|| Mutex::new(()))),
        }
    }
}

fn acquire_scan_lock(lock: &Mutex<()>) -> std::sync::MutexGuard<'_, ()> {
    match lock.lock() {
        Ok(guard) => guard,
        Err(poisoned) => {
            eprintln!("WARNING: scan lock was poisoned; recovering");
            poisoned.into_inner()
        }
    }
}

#[cfg(test)]
mod scan_end_tests {
    use super::*;
    use std::time::Duration;

    /// Run a scan as the window does, and return everything it reported.
    fn scan(root: &str, database: &Path, before: impl FnOnce(&ScanControl)) -> Vec<ScanEvent> {
        let (sender, receiver) = std::sync::mpsc::channel();
        let held = acquire_scan_lock(SCAN_LOCK.get_or_init(|| Mutex::new(())));
        let control = spawn_scan_mode(root.to_owned(), database.to_owned(), sender, false);
        before(&control);
        drop(held);
        let mut events = Vec::new();
        loop {
            match receiver.recv_timeout(Duration::from_secs(20)) {
                Ok(event) => events.push(event),
                Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => return events,
                Err(error) => panic!("the scan did not end: {error}"),
            }
        }
    }

    #[test]
    fn every_new_photo_gets_one_preview_whenever_it_is_made() {
        let workspace =
            std::env::temp_dir().join(format!("pic-scan-previews-{}", std::process::id()));
        let photos = workspace.join("photos");
        fs::create_dir_all(&photos).unwrap();
        // More than three groups of 32.
        let mut expected: Vec<_> = (0..100)
            .map(|index| photos.join(format!("{index:03}.png")))
            .collect();
        for path in &expected {
            image::RgbImage::new(8, 6).save(path).unwrap();
        }
        let database = workspace.join("catalog.db");
        drop(db::open(&database).unwrap());
        let events = scan(photos.to_str().unwrap(), &database, |_| {});
        let mut made: Vec<_> = events
            .iter()
            .filter_map(|event| match event {
                ScanEvent::ThumbnailCreated { path } => Some(path.clone()),
                _ => None,
            })
            .collect();
        made.sort();
        expected.sort();
        assert_eq!(made, expected);
        assert!(events
            .iter()
            .any(|event| matches!(event, ScanEvent::ThumbnailsStarted { total: 100 })));
        assert!(matches!(
            events.last(),
            Some(ScanEvent::Finished {
                imported: 100,
                failed: 0
            })
        ));
        // Each preview follows its photo, so the window knows the photo.
        for (at, event) in events.iter().enumerate() {
            if let ScanEvent::ThumbnailCreated { path } = event {
                assert!(events[..at].iter().any(|event| matches!(event,
                    ScanEvent::PhotosIndexed { photos, .. }
                        if photos.iter().any(|indexed| Path::new(&indexed.photo.path) == path))));
            }
        }
        for path in &expected {
            let info = gio::File::for_path(path)
                .query_info(
                    "time::modified,standard::size",
                    gio::FileQueryInfoFlags::NONE,
                    gio::Cancellable::NONE,
                )
                .unwrap();
            let (mtime, size) = file_fingerprint(&info);
            let thumbnail = thumbnail::cache_path(path.to_str().unwrap(), mtime, size).unwrap();
            fs::remove_file(thumbnail).unwrap();
        }
        fs::remove_dir_all(workspace).unwrap();
    }

    #[test]
    fn every_scan_reports_exactly_one_end_and_reports_it_last() {
        let workspace = std::env::temp_dir().join(format!("pic-scan-end-{}", std::process::id()));
        let photos = workspace.join("photos");
        fs::create_dir_all(&photos).unwrap();
        fs::write(photos.join("broken.jpg"), b"no photo").unwrap();
        let database = workspace.join("catalog.db");
        let connection = db::open(&database).unwrap();
        db::exclude_folder(&connection, "nfs://nas/excluded").unwrap();
        let photos = photos.to_str().unwrap();
        let missing = workspace.join("missing");
        let nothing = |_: &ScanControl| {};

        for (what, events, stopped, failed) in [
            ("a folder", scan(photos, &database, nothing), false, 1),
            (
                "a folder that is gone",
                scan(missing.to_str().unwrap(), &database, nothing),
                false,
                1,
            ),
            (
                "an excluded share",
                scan("nfs://nas/excluded", &database, nothing),
                false,
                0,
            ),
            (
                "a scan stopped before its turn",
                scan(photos, &database, ScanControl::cancel),
                true,
                0,
            ),
        ] {
            let ends = events
                .iter()
                .filter(|event| {
                    matches!(
                        event,
                        ScanEvent::Finished { .. } | ScanEvent::Cancelled { .. }
                    )
                })
                .count();
            assert_eq!(ends, 1, "{what}: {events:?}");
            match events.last().unwrap() {
                ScanEvent::Cancelled { .. } => assert!(stopped, "{what}"),
                ScanEvent::Finished { failed: found, .. } => {
                    assert!(!stopped, "{what}");
                    assert_eq!(*found, failed, "{what}: {events:?}");
                }
                other => panic!("{what} went on after its end: {other:?}"),
            }
        }
        drop(connection);
        fs::remove_dir_all(workspace).unwrap();
    }
}

#[cfg(test)]
mod scan_lock_tests {
    use super::*;

    #[test]
    fn poisoned_scan_lock_remains_usable() {
        let lock = Mutex::new(());
        let _ = std::panic::catch_unwind(|| {
            let _guard = lock.lock().unwrap();
            panic!("simulated worker panic");
        });
        assert!(lock.is_poisoned());
        drop(acquire_scan_lock(&lock));
        drop(acquire_scan_lock(&lock));
    }

    #[test]
    fn parent_stop_reaches_workers_without_canceling_parent_on_worker_cleanup() {
        let parent = ScanControl::default();
        let worker = parent.child();
        let sibling = parent.child();
        worker.cancel();
        assert!(worker.is_cancelled());
        assert!(!parent.is_cancelled());
        assert!(!sibling.is_cancelled());
        parent.cancel();
        assert!(sibling.is_cancelled());
    }

    #[test]
    fn closing_can_resume_but_an_explicit_stop_takes_precedence() {
        let control = ScanControl::default();
        control.interrupt();
        assert!(control.is_cancelled() && control.should_resume());
        control.cancel();
        control.interrupt();
        assert!(control.is_cancelled());
        assert!(!control.should_resume());
    }
}

#[cfg(test)]
mod dimension_repair_tests {
    use super::*;
    use crate::photo_metadata::network_dimensions_regression_tests::jpeg_header;

    #[test]
    fn matching_fingerprint_repairs_missing_dimensions_then_skips_healthy_record() {
        let unique = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!(
            "pic-dimension-repair-{}-{unique}",
            std::process::id()
        ));
        let photos = root.join("photos");
        fs::create_dir_all(&photos).unwrap();
        let database = root.join("library.db");
        let connection = db::open(&database).unwrap();
        for (index, dimensions) in [
            (None, None),
            (Some(0), Some(40)),
            (Some(60), Some(-1)),
            (Some(60), Some(40)),
        ]
        .into_iter()
        .enumerate()
        {
            let path = photos.join(format!("{index}.jpg"));
            image::RgbImage::new(60, 40).save(&path).unwrap();
            if index == 0 {
                let original = fs::read(&path).unwrap();
                let mut oriented = original[..2].to_vec();
                oriented.extend_from_slice(&jpeg_header(60, 40, 6, 0xc0)[2..38]);
                oriented.extend_from_slice(&original[2..]);
                fs::write(&path, oriented).unwrap();
            }
            let file = gio::File::for_path(&path);
            let attributes = file
                .query_info(
                    "time::modified,standard::size",
                    gio::FileQueryInfoFlags::NONE,
                    gio::Cancellable::NONE,
                )
                .unwrap();
            let mut metadata = read_metadata(path.to_str().unwrap(), &attributes).unwrap();
            metadata.width = dimensions.0;
            metadata.height = dimensions.1;
            // A healthy row must retain this sentinel: scanning it would replace it.
            metadata.camera = Some("skip sentinel".into());
            db::upsert_photo(&connection, &path, None, &metadata).unwrap();
        }
        assert_eq!(
            scan_with_control(
                photos.to_str().unwrap(),
                &database,
                None,
                &ScanControl::default()
            )
            .unwrap()
            .imported,
            3
        );
        let records = db::photos(&connection, None, false, None).unwrap();
        assert_eq!(records.len(), 4);
        for record in records {
            let (display, ratio) = if record.path.ends_with("0.jpg") {
                ((Some(40), Some(60)), 2.0 / 3.0)
            } else {
                ((Some(60), Some(40)), 1.5)
            };
            assert_eq!((record.width, record.height), display);
            if record.path.ends_with("3.jpg") {
                assert_eq!(record.camera.as_deref(), Some("skip sentinel"));
            } else {
                assert_ne!(record.camera.as_deref(), Some("skip sentinel"));
            }
            let photo = crate::photo_object::PhotoObject::from_photo(&record);
            assert!((photo.photo_wall_aspect_ratio() - ratio).abs() < 1e-9);
        }
        assert_eq!(
            scan_with_control(
                photos.to_str().unwrap(),
                &database,
                None,
                &ScanControl::default()
            )
            .unwrap()
            .imported,
            0
        );
        drop(connection);
        fs::remove_dir_all(root).unwrap();
    }
}
