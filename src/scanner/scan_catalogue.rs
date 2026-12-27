//! The scan catalogue: everything a scan writes to the database, for local
//! folders and network shares, with the counts it reports.
//!
//! A scan runs next to the window's own writes, and waits its turn for each
//! save (`db::write`).

use std::path::Path;
use std::sync::mpsc::Sender;
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use rusqlite::Connection;

use super::{is_raw, send, IndexedPhoto, ScanEvent};
use crate::db::{self, PhotoMetadata};

/// Only the scan's own thread waits this long, never the window.
const WAIT: Duration = Duration::from_secs(30);

/// A connection for a scan's worker threads.
pub(super) fn open(database: &Path) -> Result<Connection> {
    let connection = db::open_existing(database)?;
    connection.busy_timeout(WAIT)?;
    Ok(connection)
}

/// The Library counts while a scan adds photos. New photos are added up;
/// counting the whole library again, which also sees marks set meanwhile, is
/// kept to a small share of the scan's time however large the library is.
pub(super) struct RunningCounts {
    counts: db::SidebarCounts,
    recently_added_limit: i64,
    recount_at: Instant,
}

impl RunningCounts {
    /// A recount may take one part in this many of the time.
    const SHARE: u32 = 20;
    const SHORTEST: Duration = Duration::from_millis(250);

    pub(super) fn new(connection: &Connection) -> Result<Self> {
        let mut counts = Self {
            counts: db::SidebarCounts::default(),
            recently_added_limit: db::recently_added_limit(connection) as i64,
            recount_at: Instant::now(),
        };
        counts.recount(connection)?;
        Ok(counts)
    }

    fn recount(&mut self, connection: &Connection) -> Result<()> {
        let began = Instant::now();
        self.counts = db::sidebar_counts(connection)?;
        let took = began.elapsed();
        self.recount_at = Instant::now() + (took * Self::SHARE).max(Self::SHORTEST);
        Ok(())
    }

    fn added(&mut self, photos: &[IndexedPhoto]) {
        let new = photos
            .iter()
            .filter(|indexed| indexed.newly_discovered && !indexed.photo.trashed)
            .count();
        self.counts.photos += new as i64;
        self.counts.recently_added = self.counts.photos.min(self.recently_added_limit);
    }

    fn now(&mut self, connection: &Connection) -> Result<db::SidebarCounts> {
        if Instant::now() >= self.recount_at {
            self.recount(connection)?;
        }
        Ok(self.counts)
    }
}

/// A local file that is ready to be written.
pub(super) enum PreparedPhoto {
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

/// Make this photo's thumbnail once the scan has listed everything.
pub(super) fn schedule_thumbnail(
    thumbnails: &mut Vec<(String, Option<i64>, Option<i64>)>,
    photo: (String, Option<i64>, Option<i64>),
) {
    if std::env::var_os("PICASA_TRACE").is_some() {
        eprintln!(
            "PIC_THUMBNAIL schedule source=scan raw={} uri={}",
            is_raw(&photo.0),
            photo.0
        );
    }
    thumbnails.push(photo);
}

/// Commit already-prepared rows. This function intentionally performs no
/// filesystem access or image decoding while the write lock is held.
pub(super) fn commit_prepared(
    connection: &Connection,
    prepared: &mut Vec<PreparedPhoto>,
    counts: &mut RunningCounts,
    imported: &mut usize,
    thumbnails: &mut Vec<(String, Option<i64>, Option<i64>)>,
    events: Option<&Sender<ScanEvent>>,
) -> Result<()> {
    if prepared.is_empty() {
        return Ok(());
    }
    let mut indexed_photos = Vec::new();
    let transaction = db::write(connection)?;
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
                    schedule_thumbnail(
                        thumbnails,
                        (path.clone(), metadata.mtime, metadata.size_bytes),
                    );
                }
                indexed_photos.push(IndexedPhoto {
                    photo,
                    newly_discovered,
                });
            }
        }
    }
    transaction.commit()?;
    if !indexed_photos.is_empty() {
        counts.added(&indexed_photos);
        send(
            events,
            ScanEvent::PhotosIndexed {
                photos: indexed_photos,
                counts: counts.now(connection)?,
            },
        );
    }
    Ok(())
}

#[cfg(target_os = "linux")]
pub(super) use network::NetworkCatalogue;

#[cfg(target_os = "linux")]
mod network {
    use std::path::PathBuf;

    use super::super::intake::pair_half;
    use super::super::missing_photos;
    use super::super::progressive::{Enriched, Record};
    use super::*;

    /// What a network scan writes: listed folders and photos in batches, then
    /// each photo's metadata, resumable at every finished folder.
    pub(in crate::scanner) struct NetworkCatalogue<'a> {
        connection: &'a Connection,
        root: &'a str,
        generation: i64,
        started: i64,
        events: Option<&'a Sender<ScanEvent>>,
        /// Listed but not yet written, with the folder each is in.
        pub batch: Vec<(String, Record)>,
        counts: RunningCounts,
        pub imported: usize,
        pub found: usize,
        metadata_ready: i64,
        previews_ready: i64,
    }

    impl<'a> NetworkCatalogue<'a> {
        /// Continue where the job in the database is.
        pub fn new(
            connection: &'a Connection,
            root: &'a str,
            generation: i64,
            started: i64,
            events: Option<&'a Sender<ScanEvent>>,
        ) -> Result<Self> {
            let progress = db::network_import_progress(connection, root, generation)?;
            Ok(Self {
                connection,
                root,
                generation,
                started,
                events,
                batch: Vec::new(),
                counts: RunningCounts::new(connection)?,
                imported: progress.added,
                found: progress.found,
                metadata_ready: progress.metadata_ready,
                previews_ready: progress.previews_ready,
            })
        }

        pub fn progress(&self, catalog_complete: bool) -> ScanEvent {
            ScanEvent::NetworkProgress {
                found: self.found,
                added: self.imported,
                metadata_ready: self.metadata_ready.max(0) as usize,
                previews_ready: self.previews_ready.max(0) as usize,
                catalog_complete,
            }
        }

        pub fn folder_begun(&mut self, path: &str, parent: Option<&str>) -> Result<()> {
            self.flush()?;
            let transaction = db::write(self.connection)?;
            // Asked at commit time: a user may exclude this folder while
            // discovery is in progress.
            if !db::path_is_excluded(path, &db::excluded_folders(&transaction)?) {
                db::catalog_network_directory(&transaction, self.root, path, parent)?;
            }
            transaction.commit()?;
            Ok(())
        }

        /// The folder is a checkpoint once this returns.
        pub fn folder_ended(&mut self, path: &str, failed: bool) -> Result<()> {
            self.flush()?;
            let transaction = db::write(self.connection)?;
            db::finish_network_directory(&transaction, self.root, path, failed)?;
            transaction.commit()?;
            Ok(())
        }

        /// Write what was read of a photo; `None` when it is out of date.
        pub fn enriched(&mut self, result: &Enriched) -> Result<Option<db::Photo>> {
            let transaction = db::write(self.connection)?;
            let photo = db::finish_network_work(
                &transaction,
                &result.work,
                result.metadata.as_ref(),
                &result.metadata_state,
                &result.thumbnail_state,
            )?;
            transaction.commit()?;
            if photo.is_some() {
                self.metadata_ready += i64::from(
                    result.work.metadata_state != "ready" && result.metadata_state == "ready",
                );
                self.previews_ready += i64::from(
                    result.work.thumbnail_state != "ready" && result.thumbnail_state == "ready",
                );
            }
            Ok(photo)
        }

        /// Write the listed batch and report its new folders and photos.
        pub fn flush(&mut self) -> Result<()> {
            if self.batch.is_empty() {
                return Ok(());
            }
            let transaction = db::write(self.connection)?;
            let excluded = db::excluded_folders(&transaction)?;
            let mut photos = Vec::new();
            let mut folder_ids = Vec::new();
            let mut skipped = Vec::new();
            for (folder, record) in self.batch.drain(..) {
                if db::path_is_excluded(&record.path, &excluded)
                    || db::path_is_excluded(&folder, &excluded)
                {
                    continue;
                }
                if record.is_dir {
                    let existing: bool = transaction.query_row(
                        "SELECT EXISTS(SELECT 1 FROM folders WHERE path=?1)",
                        [&record.path],
                        |row| row.get(0),
                    )?;
                    let id = db::catalog_network_directory(
                        &transaction,
                        self.root,
                        &record.path,
                        Some(&folder),
                    )?;
                    if !existing {
                        folder_ids.push(id);
                    }
                    continue;
                }
                let seen = db::network_listed(&transaction, self.root, &record.path)?.is_some();
                let folder_id = transaction.query_row(
                    "SELECT id FROM folders WHERE path=?1",
                    [&folder],
                    |row| row.get(0),
                )?;
                let from_trash = missing_photos::file_found(
                    &transaction,
                    &record.path,
                    record.mtime,
                    record.size,
                    self.started,
                )?
                .is_some();
                let row = db::catalog_network_photo(
                    &transaction,
                    self.root,
                    self.generation,
                    &record.path,
                    folder_id,
                    record.mtime,
                    record.size,
                )?;
                self.metadata_ready += row.metadata_delta;
                self.previews_ready += row.preview_delta;
                if !seen {
                    self.found += 1;
                }
                if row.up_to_date && !from_trash && !seen {
                    skipped.push(PathBuf::from(&record.path));
                }
                if row.newly_discovered || from_trash {
                    self.imported += usize::from(row.newly_discovered);
                    photos.push(IndexedPhoto {
                        photo: row.photo,
                        newly_discovered: true,
                    });
                }
                if let Some(half) = pair_half(Path::new(&record.name)) {
                    db::catalog_network_pair_half(
                        &transaction,
                        self.root,
                        &folder,
                        &half.stem,
                        half.raw,
                    )?;
                }
            }
            transaction.commit()?;
            if !folder_ids.is_empty() {
                for id in folder_ids {
                    let folder=self.connection.query_row("SELECT id,path,COALESCE(name,path),parent_id,imported_root,watched FROM folders WHERE id=?1",[id],|row|Ok(db::Folder {
                id:row.get(0)?,path:row.get(1)?,name:row.get(2)?,parent_id:row.get(3)?,imported_root:row.get(4)?,watched:row.get(5)?,photo_count:0,subfolder_count:0,available:true,
            }))?;
                    send(self.events, ScanEvent::FolderStarted { folder });
                }
            }
            if !skipped.is_empty() {
                send(self.events, ScanEvent::FilesSkipped { paths: skipped });
            }
            if !photos.is_empty() {
                self.counts.added(&photos);
                let counts = self.counts.now(self.connection)?;
                send(self.events, ScanEvent::PhotosIndexed { photos, counts });
            }
            Ok(())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn running_counts_equal_a_full_count_and_see_marks_set_meanwhile() {
        let connection = Connection::open_in_memory().unwrap();
        connection.execute_batch(db::SCHEMA).unwrap();
        let mut counts = RunningCounts::new(&connection).unwrap();
        for name in ["/a.jpg", "/b.jpg"] {
            let id = db::upsert_photo(
                &connection,
                Path::new(name),
                None,
                &PhotoMetadata::default(),
            )
            .unwrap();
            counts.added(&[IndexedPhoto {
                photo: db::photo(&connection, id).unwrap().unwrap(),
                newly_discovered: true,
            }]);
        }
        counts.recount_at = Instant::now() + Duration::from_secs(60);
        let running = counts.now(&connection).unwrap();
        assert_eq!((running.photos, running.recently_added), (2, 2));

        connection
            .execute("UPDATE photos SET favorite = 1 WHERE id = 1", [])
            .unwrap();
        assert_eq!(counts.now(&connection).unwrap().favorites, 0, "not due");
        counts.recount_at = Instant::now();
        assert_eq!(counts.now(&connection).unwrap().favorites, 1);
    }
}
