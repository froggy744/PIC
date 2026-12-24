use std::collections::{HashMap, HashSet};
use std::fs;
use std::io::{BufReader, Cursor};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex, OnceLock};

use anyhow::{Context, Result};
use chrono::{Local, TimeZone};
use exif::{In, Reader as ExifReader, Tag, Value};
use gio::prelude::*;
use rusqlite::Connection;

use crate::db::{self, PhotoMetadata};
use crate::thumbnail;

mod missing_photos;
mod network_raw;
#[cfg(target_os = "linux")]
mod progressive;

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
        total: usize,
    },
    ThumbnailCreated {
        path: PathBuf,
    },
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

fn scan_with_control(
    root: &str,
    database: &Path,
    events: Option<&Sender<ScanEvent>>,
    control: &ScanControl,
) -> Result<usize> {
    #[cfg(target_os = "linux")]
    if crate::network_shares::private(root) {
        return progressive::scan(root, database, events, control, false);
    }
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
    let connection = db::open_existing(database)?;
    let excluded = db::excluded_folders(&connection)?;
    if db::path_is_excluded(root, &excluded) {
        send(
            events,
            ScanEvent::Finished {
                imported: 0,
                failed: 0,
            },
        );
        return Ok(0);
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
    discovered_folders.retain(|(path, _)| !db::path_is_excluded(path, &excluded));
    let raw_jpeg_pair_counts = raw_jpeg_pair_counts(&files, &discovered_folders);
    if control.is_cancelled() {
        send(events, ScanEvent::Cancelled { imported: 0 });
        return Ok(0);
    }

    // Only reconcile deletions after the complete tree was enumerated and the
    // root is still available. If a removable drive went offline, discovery
    // fails or this second check fails, so existing library records survive.
    if !root_is_available(root) {
        anyhow::bail!("scan root became unavailable: {root}");
    }
    verify_scan_devices(&connection, folder_id)?;
    let mut imported = 0;
    let mut failed = 0;
    let mut thumbnails = Vec::new();
    let mut indexed_photos = Vec::new();
    let mut folder_ids = HashMap::from([(root.to_string(), folder_id)]);
    // Folder reconciliation is SQL-only and committed in bounded batches.
    // In particular, no network enumeration or metadata read occurs while a
    // write transaction is active.
    for chunk in discovered_folders.chunks(128) {
        let transaction = connection.unchecked_transaction()?;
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
    let mut indexed = db::photo_fingerprints(&connection)?;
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
        let fingerprint_matches =
            existing.is_some_and(|(mtime, size, _, _, _, _)| (*mtime, *size) == fingerprint);
        // An unchanged source can still have incomplete catalog geometry from
        // an older scanner. Once repaired, positive axes take the fast path.
        let missing_dimensions = existing.is_some_and(|(_, _, width, height, _, _)| {
            width.unwrap_or_default() <= 0 || height.unwrap_or_default() <= 0
        });
        // NULL means the row predates aperture indexing. A zero is the stored
        // "metadata examined but absent" sentinel and must not re-trigger a
        // source read on every refresh.
        let missing_aperture_metadata =
            existing.is_some_and(|(_, _, _, _, aperture, _)| aperture.is_none());
        // NULL ISO marks rows that predate the expanded EXIF index. Zero means
        // the source was examined and did not contain an ISO value.
        let missing_exif_metadata = existing.is_some_and(|(_, _, _, _, _, iso)| iso.is_none());
        let missing_heif_thumbnail = is_heif(&path)
            && existing.is_some()
            && thumbnail::existing_cache_path(&path, fingerprint.0, fingerprint.1)
                .ok()
                .flatten()
                .is_none();
        let missing_raw_thumbnail = is_raw(&path)
            && !remote_raw_thumbnail_unsupported(&path)
            && existing.is_some()
            && thumbnail::existing_cache_path(&path, fingerprint.0, fingerprint.1)
                .ok()
                .flatten()
                .is_none();
        if fingerprint_matches
            && !missing_dimensions
            && !missing_aperture_metadata
            && !missing_exif_metadata
            && !missing_heif_thumbnail
            && !missing_raw_thumbnail
        {
            skipped_paths.push(PathBuf::from(&path));
            prepared.push(PreparedPhoto::Existing { path, folder_id });
        } else {
            let newly_discovered = existing.is_none();
            let create_thumbnail =
                (!fingerprint_matches || missing_heif_thumbnail || missing_raw_thumbnail)
                    && !remote_raw_thumbnail_unsupported(&path);
            // This may read a remote original and decode EXIF/RAW metadata.
            // It must remain outside the transaction below.
            match read_metadata(&path, &info) {
                Ok(metadata) => prepared.push(PreparedPhoto::Upsert {
                    path,
                    folder_id,
                    metadata,
                    newly_discovered,
                    create_thumbnail,
                }),
                Err(error) => {
                    failed += 1;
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
        if prepared.len() == 32 {
            if !skipped_paths.is_empty() {
                send(
                    events,
                    ScanEvent::FilesSkipped {
                        paths: std::mem::take(&mut skipped_paths),
                    },
                );
            }
            let counts = commit_prepared(
                &connection,
                &mut prepared,
                &mut imported,
                &mut thumbnails,
                &mut indexed_photos,
            )?;
            if !indexed_photos.is_empty() {
                send(
                    events,
                    ScanEvent::PhotosIndexed {
                        photos: std::mem::take(&mut indexed_photos),
                        counts: counts.expect("indexed batch has a count snapshot"),
                    },
                );
            }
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
    let counts = commit_prepared(
        &connection,
        &mut prepared,
        &mut imported,
        &mut thumbnails,
        &mut indexed_photos,
    )?;
    if !indexed_photos.is_empty() {
        send(
            events,
            ScanEvent::PhotosIndexed {
                photos: std::mem::take(&mut indexed_photos),
                counts: counts.expect("indexed batch has a count snapshot"),
            },
        );
    }
    if control.is_cancelled() {
        send(events, ScanEvent::Cancelled { imported });
        return Ok(imported);
    }
    remember_scan_devices(&connection, folder_id, &discovered_folders, &unread)?;
    if unread.is_empty() {
        missing_photos::remember_finished(&connection, folder_id)?;
    }
    send_library_counts(events, &connection);
    send(events, ScanEvent::IndexingFinished { imported });
    send(
        events,
        ScanEvent::ThumbnailsStarted {
            total: thumbnails.len(),
        },
    );
    // Do not hold the import worker open for thumbnail generation. This worker
    // continues independently while indexing and browsing remain available.
    if let Some(sender) = events.cloned() {
        let control = control.clone();
        std::thread::spawn(move || {
            let progress_sender = sender.clone();
            let thumbnail_results = thumbnail::create_many_cancellable(
                &thumbnails,
                || control.is_cancelled(),
                |path| {
                    let _ = progress_sender.send(ScanEvent::ThumbnailCreated {
                        path: PathBuf::from(path),
                    });
                },
            );
            let mut thumbnail_failed = 0;
            for ((path, _mtime, _size_bytes), result) in
                thumbnails.into_iter().zip(thumbnail_results)
            {
                if let Some(Err(error)) = result {
                    thumbnail_failed += 1;
                    let _ = sender.send(ScanEvent::Failed {
                        path: PathBuf::from(path),
                        error: format!("thumbnail: {error}"),
                    });
                }
            }
            if control.is_cancelled() {
                let _ = sender.send(ScanEvent::Cancelled { imported });
            } else {
                let _ = sender.send(ScanEvent::Finished {
                    imported,
                    failed: failed + thumbnail_failed,
                });
            }
        });
    } else {
        send(events, ScanEvent::Finished { imported, failed });
    }
    Ok(imported)
}

enum PreparedPhoto {
    Existing {
        path: String,
        folder_id: i64,
    },
    Upsert {
        path: String,
        folder_id: i64,
        metadata: PhotoMetadata,
        newly_discovered: bool,
        create_thumbnail: bool,
    },
}

/// Commit already-prepared rows. This function intentionally performs no
/// filesystem access or image decoding while the write lock is held.
fn commit_prepared(
    connection: &Connection,
    prepared: &mut Vec<PreparedPhoto>,
    imported: &mut usize,
    thumbnails: &mut Vec<(String, Option<i64>, Option<i64>)>,
    indexed_photos: &mut Vec<IndexedPhoto>,
) -> Result<Option<db::SidebarCounts>> {
    if prepared.is_empty() {
        return Ok(None);
    }
    let transaction = connection.unchecked_transaction()?;
    for item in prepared.drain(..) {
        match item {
            PreparedPhoto::Existing { path, folder_id } => {
                db::set_photo_folder(&transaction, &path, folder_id)?;
            }
            PreparedPhoto::Upsert {
                path,
                folder_id,
                metadata,
                newly_discovered,
                create_thumbnail,
            } => {
                let id =
                    db::upsert_photo(&transaction, Path::new(&path), Some(folder_id), &metadata)?;
                let photo = db::photo(&transaction, id)?.context("indexed photo disappeared")?;
                *imported += 1;
                if create_thumbnail {
                    if std::env::var_os("PICASA_TRACE").is_some() {
                        eprintln!(
                            "PIC_THUMBNAIL schedule source=scan raw={} uri={path}",
                            is_raw(&path)
                        );
                    }
                    thumbnails.push((path.clone(), metadata.mtime, metadata.size_bytes));
                }
                indexed_photos.push(IndexedPhoto {
                    photo,
                    newly_discovered,
                });
            }
        }
    }
    let counts = (!indexed_photos.is_empty())
        .then(|| db::sidebar_counts(&transaction))
        .transpose()?;
    transaction.commit()?;
    Ok(counts)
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
        let Ok(Some(saved)) = db::setting(connection, &format!("scan-devices:{folder_id}")) else {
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
        let key = format!("scan-devices:{folder_id}");
        if let Some(saved) = db::setting(connection, &key)? {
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
            db::set_setting(connection, &key, &serde_json::to_string(&devices)?)?;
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
    let Ok(mut statement) = connection.prepare(
        "SELECT p.path FROM photos p JOIN folders f ON f.id = p.folder_id
         WHERE f.path = ?1 OR substr(f.path, 1, length(?1) + 1) = ?1 || '/'
         ORDER BY p.id LIMIT ?2",
    ) else {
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
        let mut devices = db::setting(connection, &format!("scan-devices:{folder_id}"))?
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
        db::set_setting(
            connection,
            &format!("scan-devices:{folder_id}"),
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
    let mut connection = db::open_existing(database)?;
    let tx = connection.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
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

pub fn spawn_scan_mode(
    root: String,
    database: PathBuf,
    events: Sender<ScanEvent>,
    resume: bool,
) -> ScanControl {
    let control = ScanControl::default();
    let worker_control = control.clone();
    std::thread::spawn(move || {
        let lock = SCAN_LOCK.get_or_init(|| Mutex::new(()));
        let _guard = acquire_scan_lock(lock);
        if worker_control.is_cancelled() {
            send(Some(&events), ScanEvent::Cancelled { imported: 0 });
            return;
        }
        send(
            Some(&events),
            ScanEvent::Started {
                root: PathBuf::from(&root),
            },
        );
        let result = {
            #[cfg(target_os = "linux")]
            if crate::network_shares::private(&root) {
                progressive::scan(&root, &database, Some(&events), &worker_control, resume)
            } else {
                scan_with_control(&root, &database, Some(&events), &worker_control)
            }
            #[cfg(not(target_os = "linux"))]
            {
                let _ = resume;
                scan_with_control(&root, &database, Some(&events), &worker_control)
            }
        };
        if let Err(error) = result {
            send(
                Some(&events),
                ScanEvent::Failed {
                    path: PathBuf::from(root),
                    error: error.to_string(),
                },
            );
        }
    });
    control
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

        #[cfg(target_os = "linux")]
        if crate::network_shares::private(&folder_path) {
            folders.push((folder_path.clone(), parent_path));
            for item in crate::network_shares::list(&folder_path)
                .with_context(|| format!("could not list {folder_path}"))?
            {
                if db::path_is_excluded(&item.uri, excluded) {
                    continue;
                }
                if control.is_cancelled() {
                    break;
                }
                if item.is_dir {
                    let name = item.name.to_ascii_lowercase();
                    if !name.ends_with(".lrdata") && name != "previews" && name != "cache" {
                        let child = crate::source::file(&item.uri);
                        pending.push((
                            child,
                            item.uri,
                            Some(folder_path.clone()),
                            ancestors.clone(),
                        ));
                    }
                } else if supported(Path::new(&item.name)) {
                    let child = crate::source::file(&item.uri);
                    // Metadata is requested explicitly in the scanner; no originals
                    // are ever written to cache/source by a network scan.
                    let info = crate::network_shares::info(&item.uri)
                        .with_context(|| format!("could not stat {}", item.uri))?;
                    files.push((child, info, folder_path.clone()));
                    report_discovery_progress(
                        events,
                        files.len(),
                        &mut last_reported,
                        &mut last_report,
                    );
                }
            }
            continue;
        }
        // Follow directory links unless they lead back to an ancestor.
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
            if ancestors.contains(&resolved) {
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
            match info.file_type() {
                gio::FileType::Directory => {
                    // Lightroom stores thousands of Smart Preview DNGs in
                    // *.lrdata folders. They are cache artifacts, not user
                    // photos; indexing them makes scrolling trigger a slow
                    // raw decode (several seconds per item).
                    let name = info.name().to_string_lossy().to_ascii_lowercase();
                    if !name.ends_with(".lrdata") && name != "previews" && name != "cache" {
                        pending.push((
                            child.clone(),
                            crate::source::reference(&child),
                            Some(folder_path.clone()),
                            ancestors.clone(),
                        ));
                    }
                }
                gio::FileType::Regular if supported(Path::new(&info.name())) => {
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
                gio::FileType::Unknown if unread.last() != Some(&folder_path) => {
                    skip_unread(
                        events,
                        &mut unread,
                        folder_path.clone(),
                        &"no access to its files",
                    );
                }
                _ => {}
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
        let name = info.name();
        let path = Path::new(&name);
        let Some(format) = crate::image_format::for_path(path) else {
            continue;
        };
        if format.decoder != crate::image_format::DecoderKind::Raw && format.id != "jpeg" {
            continue;
        }
        let stem = path
            .file_stem()
            .and_then(|value| value.to_str())
            .unwrap_or_default()
            .to_ascii_lowercase();
        if stem.is_empty() {
            continue;
        }
        let state = pairs.entry((folder_path.clone(), stem)).or_default();
        if format.decoder == crate::image_format::DecoderKind::Raw {
            state.raw = true;
        } else if format.id == "jpeg" {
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

pub(crate) fn read_metadata(path: &str, attributes: &gio::FileInfo) -> Result<PhotoMetadata> {
    let mtime = attributes
        .modification_date_time()
        .map(|time| time.to_unix());
    let mut network_orientation = None;
    let network = network_exif(path)?;
    let (width, height, exif) = if let Some((width, height, exif, orientation)) = network {
        network_orientation = orientation;
        (width, height, exif)
    } else if is_raw(path) {
        // Prefer the cheap EXIF dimensions, then ask the RAW decoder for its
        // metadata-only image geometry. PixelX/YDimension are missing from
        // many DNG and NEF containers.
        let local = crate::source::materialize(path)?;
        let exif = fs::File::open(local)
            .ok()
            .and_then(|file| read_exif(&mut BufReader::new(file)));
        let exif_width = exif
            .as_ref()
            .and_then(|data| exif_u32(data, Tag::PixelXDimension));
        let exif_height = exif
            .as_ref()
            .and_then(|data| exif_u32(data, Tag::PixelYDimension));
        let raw_dimensions = if exif_width.is_none() || exif_height.is_none() {
            match crate::thumbnail::dimensions(path, &[]) {
                Ok(dimensions) => Some(dimensions),
                Err(error) if error.is::<crate::thumbnail::RawlerPanic>() => return Err(error),
                Err(_) => None,
            }
        } else {
            None
        };
        let width = exif_width.or_else(|| raw_dimensions.map(|(width, _)| width));
        let height = exif_height.or_else(|| raw_dimensions.map(|(_, height)| height));
        (width, height, exif)
    } else {
        let bytes = crate::source::read(path)?;
        // image-rs does not decode every HEIF variant. Keep the record when
        // dimensions are unavailable; thumbnail generation will report a
        // per-file failure without aborting the rest of the scan.
        let dimensions = crate::thumbnail::dimensions(path, &bytes).ok();
        let exif = exif_from_bytes(&bytes);
        (
            dimensions.map(|(width, _)| width),
            dimensions.map(|(_, height)| height),
            exif,
        )
    };
    let taken_at = exif.as_ref().and_then(exif_date).or_else(|| {
        mtime.and_then(|seconds| {
            Local
                .timestamp_opt(seconds, 0)
                .single()
                .map(|date| date.to_rfc3339())
        })
    });
    let camera = exif.as_ref().and_then(|data| {
        let make = data.get_field(Tag::Make, In::PRIMARY).and_then(field_text);
        let model = data.get_field(Tag::Model, In::PRIMARY).and_then(field_text);
        match (make, model) {
            (Some(make), Some(model)) if model.starts_with(&make) => Some(model),
            (Some(make), Some(model)) => Some(format!("{make} {model}")),
            (Some(make), None) => Some(make),
            (None, Some(model)) => Some(model),
            _ => None,
        }
    });
    let aperture = exif.as_ref().and_then(exif_aperture);
    let lens = exif
        .as_ref()
        .and_then(|data| exif_text(data, Tag::LensModel));
    let shutter_speed = exif
        .as_ref()
        .and_then(|data| exif_rational(data, Tag::ExposureTime))
        .filter(|value| *value > 0.0);
    let iso = exif.as_ref().and_then(exif_iso);
    let focal_length = exif
        .as_ref()
        .and_then(|data| exif_rational(data, Tag::FocalLength))
        .filter(|value| *value > 0.0);
    let exposure_bias = exif
        .as_ref()
        .and_then(|data| exif_rational(data, Tag::ExposureBiasValue));
    // image-rs/rawler report stored sensor axes, while the viewer applies the
    // EXIF orientation to decoded pixels. Persist display-oriented dimensions
    // so the shared-element destination has the same aspect ratio before and
    // after a RAW/JPEG decode completes.
    let (width, height) = display_oriented_dimensions(
        width,
        height,
        exif.as_ref()
            .and_then(exif_orientation_value)
            .or(network_orientation),
    );
    let searchable = searchable_exif(exif.as_ref());
    Ok(PhotoMetadata {
        searchable,
        taken_at,
        camera,
        aperture,
        lens,
        shutter_speed,
        iso,
        focal_length,
        exposure_bias,
        width: width.map(i64::from),
        height: height.map(i64::from),
        size_bytes: Some(attributes.size()),
        mtime,
    })
}

/// A bounded header fetch keeps direct SMB/NFS scans from copying originals.
/// EXIF in JPEG and many RAW containers lives near the start of the file.
fn network_exif(
    path: &str,
) -> Result<Option<(Option<u32>, Option<u32>, Option<exif::Exif>, Option<u16>)>> {
    #[cfg(target_os = "linux")]
    {
        if !crate::network_shares::private(path) {
            return Ok(None);
        }
        if crate::image_format::uses(path, crate::image_format::DecoderKind::Svg) {
            return Ok(None);
        }
        let bytes = crate::network_shares::read_range(path, 0, 512 * 1024)?;
        Ok(Some(network_metadata(path, &bytes, |offset, length| {
            crate::network_shares::read_range(path, offset, length)
        })?))
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = path;
        Ok(None)
    }
}

fn network_metadata(
    path: &str,
    bytes: &[u8],
    read_range: impl FnMut(u64, usize) -> Result<Vec<u8>>,
) -> Result<(Option<u32>, Option<u32>, Option<exif::Exif>, Option<u16>)> {
    let (mut width, mut height, exif) = network_header_metadata(bytes);
    let mut orientation = None;
    if is_raw(path) && (width.unwrap_or_default() == 0 || height.unwrap_or_default() == 0) {
        // Returning Some from network_exif bypasses the local RAW decoder.
        // Resolve RAW geometry here without materializing the original.
        if let Some(geometry) = network_raw::dimensions(bytes, read_range) {
            width = width.filter(|v| *v > 0).or(Some(geometry.width));
            height = height.filter(|v| *v > 0).or(Some(geometry.height));
            orientation = geometry.orientation;
        }
    }
    Ok((width, height, exif, orientation))
}

// Shared by the bounded network fetch and header-only regression fixtures.
fn network_header_metadata(bytes: &[u8]) -> (Option<u32>, Option<u32>, Option<exif::Exif>) {
    let exif = exif_from_bytes(bytes);
    let width = exif
        .as_ref()
        .and_then(|data| exif_u32(data, Tag::PixelXDimension));
    let height = exif
        .as_ref()
        .and_then(|data| exif_u32(data, Tag::PixelYDimension));
    let dimensions = if width.unwrap_or_default() == 0 || height.unwrap_or_default() == 0 {
        jpeg_sof_dimensions(bytes)
    } else {
        None
    };
    // SOF axes describe stored pixels. read_metadata applies EXIF orientation
    // once, just as it does for locally obtained dimensions.
    let (width, height) = if let Some((sof_width, sof_height)) = dimensions {
        (
            width.filter(|value| *value > 0).or(Some(sof_width)),
            height.filter(|value| *value > 0).or(Some(sof_height)),
        )
    } else {
        (width, height)
    };
    (width, height, exif)
}

/// Read geometry without decoding pixels or reading beyond the supplied header.
/// Non-JPEG containers and a SOF outside the bounded fetch remain unsupported.
fn jpeg_sof_dimensions(bytes: &[u8]) -> Option<(u32, u32)> {
    if !bytes.starts_with(&[0xff, 0xd8]) {
        return None;
    }
    let mut offset = 2;
    loop {
        if *bytes.get(offset)? != 0xff {
            return None;
        }
        while *bytes.get(offset)? == 0xff {
            offset += 1;
        }
        let marker = *bytes.get(offset)?;
        offset += 1;
        match marker {
            // Never search entropy-coded scan data for a marker.
            0x00 | 0xd8 | 0xd9 | 0xda => return None,
            0x01 | 0xd0..=0xd7 => continue,
            _ => {}
        }
        let length = u16::from_be_bytes([*bytes.get(offset)?, *bytes.get(offset + 1)?]) as usize;
        if length < 2 {
            return None;
        }
        let segment = bytes.get(offset + 2..offset.checked_add(length)?)?;
        // All JPEG SOF markers, excluding DHT (C4), JPG (C8), and DAC (CC).
        if matches!(marker, 0xc0..=0xc3 | 0xc5..=0xc7 | 0xc9..=0xcb | 0xcd..=0xcf) {
            let height = u16::from_be_bytes([*segment.get(1)?, *segment.get(2)?]);
            let width = u16::from_be_bytes([*segment.get(3)?, *segment.get(4)?]);
            let components = *segment.get(5)? as usize;
            if components == 0 || segment.len() != 6 + 3 * components || width == 0 || height == 0 {
                return None;
            }
            return Some((u32::from(width), u32::from(height)));
        }
        offset += length;
    }
}

fn exif_from_bytes(bytes: &[u8]) -> Option<exif::Exif> {
    read_exif(&mut Cursor::new(bytes))
}

/// Keep every field the reader could parse. Lightroom Classic exports, for
/// one, carry a stray next-IFD pointer that the strict reader rejects
/// together with the date, camera and orientation.
pub(crate) fn read_exif<R: std::io::BufRead + std::io::Seek>(reader: &mut R) -> Option<exif::Exif> {
    match ExifReader::new()
        .continue_on_error(true)
        .read_from_container(reader)
    {
        Ok(exif) => Some(exif),
        // A partial result with no fields (e.g. a root IFD beyond a bounded
        // network header) is no EXIF at all.
        Err(exif::Error::PartialResult(partial)) => {
            let exif = partial.into_inner().0;
            let has_fields = exif.fields().len() > 0;
            has_fields.then_some(exif)
        }
        Err(_) => None,
    }
}

/// A JPEG whose Exif IFD carries a stray next-IFD pointer, as Lightroom
/// Classic exports can; the strict EXIF reader drops every field of it.
#[cfg(test)]
pub(crate) fn stray_next_ifd_jpeg() -> Vec<u8> {
    let mut tiff = vec![
        b'I', b'I', 0x2a, 0, 8, 0, 0, 0, // little-endian TIFF header
        1, 0, // IFD0: one entry
        0x69, 0x87, 4, 0, 1, 0, 0, 0, 26, 0, 0, 0, // Exif IFD at 26
        0, 0, 0, 0, // no next IFD
        1, 0, // Exif IFD: one entry
        0x03, 0x90, 2, 0, 20, 0, 0, 0, 44, 0, 0, 0, // DateTimeOriginal at 44
        8, 0, 0, 0, // stray next IFD pointer
    ];
    tiff.extend_from_slice(b"2026:12:12 06:24:17\0");
    let mut payload = b"Exif\0\0".to_vec();
    payload.extend_from_slice(&tiff);
    let mut jpeg = vec![0xff, 0xd8, 0xff, 0xe1];
    jpeg.extend_from_slice(&((payload.len() + 2) as u16).to_be_bytes());
    jpeg.extend_from_slice(&payload);
    jpeg.extend_from_slice(&[0xff, 0xd9]);
    jpeg
}

fn exif_aperture(exif: &exif::Exif) -> Option<f64> {
    // RAW cameras often store FNumber outside the primary IFD. Search all
    // parsed fields, then fall back to the equivalent APEX aperture value.
    let rational = |tag| {
        exif.fields()
            .find(|field| field.tag == tag)
            .and_then(|field| match &field.value {
                Value::Rational(values) => values.first().and_then(|value| {
                    (value.denom != 0).then_some(value.num as f64 / value.denom as f64)
                }),
                _ => None,
            })
    };
    rational(Tag::FNumber)
        .or_else(|| rational(Tag::ApertureValue).map(|value| 2_f64.powf(value / 2.0)))
        .filter(|value| value.is_finite() && *value > 0.0)
}

fn exif_rational(exif: &exif::Exif, tag: Tag) -> Option<f64> {
    exif.fields()
        .find(|field| field.tag == tag)
        .and_then(|field| rational_value(&field.value))
}

fn rational_value(value: &Value) -> Option<f64> {
    match value {
        Value::Rational(values) => values
            .first()
            .and_then(|value| (value.denom != 0).then_some(value.num as f64 / value.denom as f64)),
        Value::SRational(values) => values
            .first()
            .and_then(|value| (value.denom != 0).then_some(value.num as f64 / value.denom as f64)),
        _ => None,
    }
    .filter(|value| value.is_finite())
}

fn exif_text(exif: &exif::Exif, tag: Tag) -> Option<String> {
    exif.fields()
        .find(|field| field.tag == tag)
        .and_then(field_text)
}

fn exif_iso(exif: &exif::Exif) -> Option<i64> {
    // PhotographicSensitivity is the EXIF tag historically named ISOSpeedRatings.
    // Prefer the 32-bit ISO speed: older 16-bit sensitivity values may be
    // saturated, while either tag may be malformed in some camera files.
    [Tag::ISOSpeed, Tag::PhotographicSensitivity]
        .into_iter()
        .find_map(|tag| {
            exif.fields()
                .find(|field| field.tag == tag)
                .and_then(|field| iso_value(&field.value))
        })
}

fn iso_value(value: &Value) -> Option<i64> {
    match value {
        Value::Short(values) => values.first().map(|value| i64::from(*value)),
        Value::Long(values) => values.first().map(|value| i64::from(*value)),
        _ => None,
    }
    .filter(|value| *value > 0)
}

fn exif_orientation_value(exif: &exif::Exif) -> Option<u16> {
    exif.fields()
        .find(|field| field.tag == Tag::Orientation)
        .and_then(|field| match &field.value {
            Value::Short(values) => values.first().copied(),
            Value::Long(values) => values.first().copied().map(|value| value as u16),
            _ => None,
        })
        .filter(|orientation| (1..=8).contains(orientation))
}

fn exif_date(exif: &exif::Exif) -> Option<String> {
    exif.get_field(Tag::DateTimeOriginal, In::PRIMARY)
        .and_then(field_text)
        .or_else(|| {
            exif.get_field(Tag::DateTime, In::PRIMARY)
                .and_then(field_text)
        })
        .map(|date| date.replace(':', "-").replacen('-', "-", 2))
}

fn field_text(field: &exif::Field) -> Option<String> {
    match &field.value {
        Value::Ascii(values) => values
            .first()
            .map(|value| {
                String::from_utf8_lossy(value)
                    .trim_matches(|character: char| character == '\0' || character.is_whitespace())
                    .to_string()
            })
            .filter(|value| !value.is_empty()),
        _ => Some(field.display_value().to_string()),
    }
}

fn exif_u32(exif: &exif::Exif, tag: Tag) -> Option<u32> {
    exif.get_field(tag, In::PRIMARY)
        .and_then(|field| match &field.value {
            Value::Long(values) => values.first().copied(),
            Value::Short(values) => values.first().copied().map(u32::from),
            _ => None,
        })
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
            &PhotoMetadata::default(),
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
            .execute("DELETE FROM settings WHERE key LIKE 'scan-devices:%'", [])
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
            &PhotoMetadata::default(),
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
            &PhotoMetadata::default(),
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
            &PhotoMetadata::default(),
        )
        .unwrap();
        // Model the device difference caused by unmounting: the mount point
        // exists, but belongs to the host filesystem instead of the saved drive.
        let devices = HashMap::from([(
            root_path.to_string(),
            fs::metadata(&root).unwrap().dev().wrapping_add(1),
        )]);
        db::set_setting(
            &connection,
            &format!("scan-devices:{root_id}"),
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
        db::set_setting(
            &connection,
            &format!("scan-devices:{folder_id}"),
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
        db::set_setting(
            &connection,
            &format!("scan-devices:{folder_id}"),
            &serde_json::to_string(&wrong_mount).unwrap(),
        )
        .unwrap();
        assert!(verify_scan_devices(&connection, folder_id).is_err());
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
        let key = format!("scan-devices:{folder_id}");
        let record_elsewhere = || {
            let devices = HashMap::from([
                (root.clone(), elsewhere.clone()),
                (sub.clone(), elsewhere.clone()),
            ]);
            db::set_setting(&connection, &key, &serde_json::to_string(&devices).unwrap()).unwrap();
        };

        // An empty mount point: none of the library's photos are there.
        record_elsewhere();
        let error = verify_scan_devices(&connection, folder_id).unwrap_err();
        assert!(
            error.to_string().contains("is the drive mounted"),
            "{error:#}"
        );
        let saved = db::setting(&connection, &key).unwrap().unwrap();
        let unchanged: HashMap<String, ScanStorageIdentity> = serde_json::from_str(&saved).unwrap();
        assert!(unchanged.values().all(|identity| identity == &elsewhere));

        // The library's photo is present: the new storage is recorded for
        // every path on the old one, and later checks pass without photos.
        fs::write(&photo, b"jpeg").unwrap();
        verify_scan_devices(&connection, folder_id).unwrap();
        let saved = db::setting(&connection, &key).unwrap().unwrap();
        let recorded: HashMap<String, ScanStorageIdentity> = serde_json::from_str(&saved).unwrap();
        assert_eq!(recorded.len(), 2);
        assert!(recorded.values().all(|identity| identity != &elsewhere));
        fs::remove_file(&photo).unwrap();
        verify_scan_devices(&connection, folder_id).unwrap();

        drop(connection);
        fs::remove_dir_all(workspace).unwrap();
    }

    #[test]
    fn exif_parses_from_a_bounded_jpeg_header() {
        let tiff = [
            b'I', b'I', 0x2a, 0, 8, 0, 0, 0, // little-endian TIFF header
            1, 0, // one IFD entry
            0x0f, 0x01, 2, 0, 6, 0, 0, 0, 26, 0, 0, 0, // Make = ASCII at offset 26
            0, 0, 0, 0, // no next IFD
            b'C', b'a', b'n', b'o', b'n', 0,
        ];
        let mut payload = b"Exif\0\0".to_vec();
        payload.extend_from_slice(&tiff);
        let mut jpeg = vec![0xff, 0xd8, 0xff, 0xe1];
        jpeg.extend_from_slice(&((payload.len() + 2) as u16).to_be_bytes());
        jpeg.extend_from_slice(&payload);
        jpeg.extend_from_slice(&[0xff, 0xd9]);

        let parsed = exif_from_bytes(&jpeg).expect("EXIF should be readable without image pixels");
        assert_eq!(exif_text(&parsed, Tag::Make).as_deref(), Some("Canon"));
    }

    #[test]
    fn exif_date_survives_a_stray_next_ifd_pointer() {
        let jpeg = stray_next_ifd_jpeg();
        let parsed = exif_from_bytes(&jpeg).expect("partial EXIF should still be read");
        assert_eq!(exif_date(&parsed).as_deref(), Some("2026-12-12 06-24-17"));
    }

    #[test]
    fn exif_numeric_values_handle_unsigned_signed_and_missing() {
        assert_eq!(
            rational_value(&Value::Rational(vec![exif::Rational {
                num: 1,
                denom: 1000
            }])),
            Some(0.001)
        );
        assert_eq!(
            rational_value(&Value::SRational(vec![exif::SRational {
                num: -2,
                denom: 3
            }])),
            Some(-2.0 / 3.0)
        );
        assert_eq!(
            rational_value(&Value::Rational(vec![exif::Rational { num: 1, denom: 0 }])),
            None
        );
        assert_eq!(iso_value(&Value::Short(vec![3200])), Some(3200));
        assert_eq!(iso_value(&Value::Long(vec![12800])), Some(12800));
        assert_eq!(iso_value(&Value::Short(vec![0])), None);
    }
    use std::io::BufReader;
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

        let (files, folders, _) =
            collect_files(&gio::File::for_path(&root), None, &ScanControl::default()).unwrap();
        assert_eq!(files.len(), 2);
        assert!(folders.iter().any(|(path, _)| path.ends_with("alias")));
        assert!(!folders.iter().any(|(path, _)| path.ends_with("loop")));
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

    #[test]
    fn configured_raw_fixture_exposes_aperture_and_orientation() {
        let Ok(path) = std::env::var("PICASA_TEST_RAW_METADATA") else {
            return;
        };
        let file = fs::File::open(path).unwrap();
        let exif = ExifReader::new()
            .read_from_container(&mut BufReader::new(file))
            .unwrap();
        assert!(exif_aperture(&exif).is_some_and(|value| value > 0.0));
        assert!(exif_orientation_value(&exif).is_some());
    }
}

#[cfg(test)]
mod photo_wall_orientation_tests {
    #[test]
    #[ignore = "requires a rotated RAW fixture in PICASA_TEST_RAW_METADATA"]
    fn configured_rotated_raw_fixture_has_display_oriented_wall_ratio() {
        use gio::prelude::*;
        let path = std::env::var("PICASA_TEST_RAW_METADATA")
            .expect("set PICASA_TEST_RAW_METADATA to an EXIF-rotated RAW photo");
        let exif = exif::Reader::new()
            .read_from_container(&mut std::io::BufReader::new(
                std::fs::File::open(&path).unwrap(),
            ))
            .unwrap();
        let orientation = super::exif_orientation_value(&exif).unwrap();
        assert!(
            (5..=8).contains(&orientation),
            "fixture must swap display axes"
        );
        let sensor = crate::thumbnail::dimensions(&path, &[]).unwrap();
        let attributes = gio::File::for_path(&path)
            .query_info(
                "time::modified,standard::size",
                gio::FileQueryInfoFlags::NONE,
                gio::Cancellable::NONE,
            )
            .unwrap();
        let metadata = super::read_metadata(&path, &attributes).unwrap();
        let display = (metadata.width.unwrap(), metadata.height.unwrap());
        assert_eq!(display, (i64::from(sensor.1), i64::from(sensor.0)));
        let photo = glib::Object::builder::<crate::photo_object::PhotoObject>()
            .property("width", display.0)
            .property("height", display.1)
            .build();
        let expected = display.0 as f64 / display.1 as f64;
        assert!((photo.photo_wall_aspect_ratio() - expected).abs() < 1e-9);
        photo.set_rotation(90);
        assert!((photo.photo_wall_aspect_ratio() - 1.0 / expected).abs() < 1e-9);
        eprintln!("RAW Wall fixture: orientation={orientation} sensor={sensor:?} display={display:?} ratio={expected:.6}");
    }

    #[test]
    fn catalog_dimensions_apply_exif_axes_before_pic_rotation() {
        for orientation in 1..=8 {
            let expected = if orientation >= 5 {
                (Some(4000), Some(6000))
            } else {
                (Some(6000), Some(4000))
            };
            assert_eq!(
                super::display_oriented_dimensions(Some(6000), Some(4000), Some(orientation)),
                expected
            );
        }
        assert_eq!(
            super::display_oriented_dimensions(None, None, None),
            (None, None)
        );
    }
}

fn display_oriented_dimensions(
    width: Option<u32>,
    height: Option<u32>,
    orientation: Option<u16>,
) -> (Option<u32>, Option<u32>) {
    if orientation.is_some_and(|value| matches!(value, 5..=8)) {
        (height, width)
    } else {
        (width, height)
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
mod network_dimensions_regression_tests;

/// Shared by local, RAW and bounded remote-header extraction.
fn searchable_exif(exif: Option<&exif::Exif>) -> db::metadata::SearchMetadata {
    let Some(data) = exif else {
        return db::metadata::SearchMetadata {
            has_exif: Some(false),
            gps: Some(false),
            ..Default::default()
        };
    };
    db::metadata::SearchMetadata {
        camera_make: exif_text(data, Tag::Make),
        camera_model: exif_text(data, Tag::Model),
        lens_make: exif_text(data, Tag::LensMake),
        lens_model: exif_text(data, Tag::LensModel),
        captured_at: exif_date(data),
        flash: exif_u32(data, Tag::Flash).map(|value| value & 1 != 0),
        white_balance: exif_u32(data, Tag::WhiteBalance).map(|value| match value {
            0 => "Auto".into(),
            1 => "Manual".into(),
            other => format!("EXIF {other}"),
        }),
        gps: Some(
            data.get_field(Tag::GPSLatitude, In::PRIMARY).is_some()
                && data.get_field(Tag::GPSLongitude, In::PRIMARY).is_some(),
        ),
        has_exif: Some(true),
    }
}

#[cfg(test)]
mod metadata_filter_extraction_tests {
    use super::*;
    #[test]
    fn metadata_filter_raw_and_jpeg_share_exif_extraction() {
        let fields = vec![
            exif::Field {
                tag: Tag::Make,
                ifd_num: In::PRIMARY,
                value: Value::Ascii(vec![b"NIKON CORPORATION".to_vec()]),
            },
            exif::Field {
                tag: Tag::Model,
                ifd_num: In::PRIMARY,
                value: Value::Ascii(vec![b"NIKON Z 5".to_vec()]),
            },
            exif::Field {
                tag: Tag::LensMake,
                ifd_num: In::PRIMARY,
                value: Value::Ascii(vec![b"Nikon".to_vec()]),
            },
            exif::Field {
                tag: Tag::LensModel,
                ifd_num: In::PRIMARY,
                value: Value::Ascii(vec![b"NIKKOR Z 24-70mm f/4 S".to_vec()]),
            },
            exif::Field {
                tag: Tag::PhotographicSensitivity,
                ifd_num: In::PRIMARY,
                value: Value::Short(vec![800]),
            },
            exif::Field {
                tag: Tag::PixelXDimension,
                ifd_num: In::PRIMARY,
                value: Value::Long(vec![6000]),
            },
            exif::Field {
                tag: Tag::PixelYDimension,
                ifd_num: In::PRIMARY,
                value: Value::Long(vec![4000]),
            },
            exif::Field {
                tag: Tag::Flash,
                ifd_num: In::PRIMARY,
                value: Value::Short(vec![1]),
            },
            exif::Field {
                tag: Tag::WhiteBalance,
                ifd_num: In::PRIMARY,
                value: Value::Short(vec![1]),
            },
            exif::Field {
                tag: Tag::DateTimeOriginal,
                ifd_num: In::PRIMARY,
                value: Value::Ascii(vec![b"2025:06:12 13:14:15".to_vec()]),
            },
        ];
        let root = std::env::temp_dir().join(format!("pic-filter-exif-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        for little in [false, true] {
            let mut writer = exif::experimental::Writer::new();
            for field in &fields {
                writer.push_field(field);
            }
            let mut bytes = std::io::Cursor::new(Vec::new());
            writer.write(&mut bytes, little).unwrap();
            let tiff = bytes.into_inner();
            let mut jpeg = vec![0xff, 0xd8, 0xff, 0xe1];
            jpeg.extend(((tiff.len() + 8) as u16).to_be_bytes());
            jpeg.extend(b"Exif\0\0");
            jpeg.extend(&tiff);
            jpeg.extend([0xff, 0xd9]);
            for (name, bytes) in [("sample.NEF", tiff), ("sample.jpg", jpeg)] {
                let path = root.join(name);
                std::fs::write(&path, bytes).unwrap();
                let info = gio::File::for_path(&path)
                    .query_info(
                        "time::modified,standard::size",
                        gio::FileQueryInfoFlags::NONE,
                        gio::Cancellable::NONE,
                    )
                    .unwrap();
                let metadata = read_metadata(path.to_str().unwrap(), &info).unwrap();
                assert_eq!(metadata.iso, Some(800));
                assert_eq!(
                    metadata.searchable.camera_model.as_deref(),
                    Some("NIKON Z 5")
                );
                assert_eq!(metadata.searchable.lens_make.as_deref(), Some("Nikon"));
                assert_eq!(metadata.searchable.flash, Some(true));
                assert_eq!(metadata.searchable.white_balance.as_deref(), Some("Manual"));
                assert_eq!(metadata.searchable.gps, Some(false));
                assert_eq!(metadata.searchable.has_exif, Some(true));
                assert!(metadata
                    .searchable
                    .captured_at
                    .unwrap()
                    .starts_with("2025-06-12"));
            }
        }
        let empty = searchable_exif(None);
        assert_eq!(empty.has_exif, Some(false));
        assert!(empty.camera_model.is_none());
        std::fs::remove_dir_all(root).unwrap();
    }
}
