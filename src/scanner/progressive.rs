//! Network discovery never waits for metadata or the complete directory tree.
//! The catalog writer owns commits and acknowledges durable directory ends.
use super::intake::{intake, Intake};
use super::scan_catalogue::{self, NetworkCatalogue};
use super::{send, ScanControl, ScanEvent, Scanned};
use crate::{db, thumbnail};
use anyhow::Result;
use rusqlite::Connection;
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, SyncSender, TrySendError};
use std::sync::Arc;
use std::time::{Duration, Instant};

const BATCH_SIZE: usize = 128;
const FLUSH_INTERVAL: Duration = Duration::from_millis(200);
const QUEUE_SIZE: usize = 1024;
const NETWORK_THUMBNAIL_WORKERS: usize = 4;
// SMB calls remain serialized by libsmbclient's shared-context lock. Two
// workers overlap JPEG decoding with the next read without using the library
// concurrently; four workers measured no throughput gain and higher latency.
const SMB_THUMBNAIL_WORKERS: usize = 2;
const NETWORK_THUMBNAIL_BATCH: usize = 4;

#[derive(Clone)]
pub(super) struct Record {
    pub(super) path: String,
    pub(super) name: String,
    pub(super) is_dir: bool,
    pub(super) mtime: Option<i64>,
    pub(super) size: Option<i64>,
}

trait Source: Send + Sync {
    fn available(&self, root: &str) -> bool;
    fn visit(
        &self,
        directory: &str,
        control: &ScanControl,
        emit: &mut dyn FnMut(Record) -> bool,
    ) -> Result<()>;
    fn metadata(&self, work: &db::NetworkWork) -> Result<db::PhotoMetadata>;
    /// True means a preview exists, false means the remote format is unsupported.
    fn thumbnail(&self, work: &db::NetworkWork, control: &ScanControl) -> Result<bool>;
}

struct NetworkSource;
impl Source for NetworkSource {
    fn available(&self, root: &str) -> bool {
        crate::network_shares::stat(root).is_ok_and(|meta| meta.is_dir)
    }
    fn visit(
        &self,
        directory: &str,
        control: &ScanControl,
        emit: &mut dyn FnMut(Record) -> bool,
    ) -> Result<()> {
        let mut error = None;
        crate::network_shares::visit_scan(directory, &mut |record| {
            if control.is_cancelled() {
                return false;
            }
            if intake(Path::new(&record.entry.name), record.entry.is_dir) == Intake::Skip {
                return true;
            }
            let metadata = if record.entry.is_dir {
                record.metadata
            } else {
                match record
                    .metadata
                    .map(Ok)
                    .unwrap_or_else(|| crate::network_shares::stat(&record.entry.uri))
                {
                    Ok(metadata) => Some(metadata),
                    Err(failure) => {
                        error = Some(failure);
                        return false;
                    }
                }
            };
            emit(Record {
                path: record.entry.uri,
                name: record.entry.name,
                is_dir: record.entry.is_dir,
                mtime: metadata.as_ref().and_then(|meta| meta.mtime),
                size: metadata.and_then(|meta| i64::try_from(meta.size).ok()),
            })
        })?;
        if let Some(error) = error {
            return Err(error);
        }
        Ok(())
    }
    fn metadata(&self, work: &db::NetworkWork) -> Result<db::PhotoMetadata> {
        let info = gio::FileInfo::new();
        info.set_size(work.size.unwrap_or_default());
        if let Some(mtime) = work.mtime.filter(|value| *value >= 0) {
            info.set_attribute_uint64("time::modified", mtime as u64);
        }
        crate::photo_metadata::read_metadata(&work.path, &info)
    }
    fn thumbnail(&self, work: &db::NetworkWork, control: &ScanControl) -> Result<bool> {
        if super::remote_raw_thumbnail_unsupported(&work.path) {
            return Ok(false);
        }
        anyhow::ensure!(work.size != Some(0), "source file is empty (0 bytes)");
        let preview = thumbnail::create(&work.path, work.mtime, work.size)?;
        // Another worker can own this cache entry. Wait for its result rather
        // than recording the not-yet-created file as a scan failure.
        while !preview.is_file() && thumbnail::cache_entry_in_flight(&preview) {
            if control.is_cancelled() {
                anyhow::bail!("scan cancelled");
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        if !preview.is_file() && thumbnail::known_decode_failure(&work.path, &preview) {
            anyhow::bail!("source previously failed to decode");
        }
        anyhow::ensure!(
            preview.is_file(),
            "preview is unavailable or still being generated"
        );
        Ok(true)
    }
}

// Native discovery sessions are thread-owned, and must be released on every
// exit path, including a canceled callback or a panic in the worker.
struct DiscoverySession;
impl Drop for DiscoverySession {
    fn drop(&mut self) {
        crate::private_nfs::close_scan_session();
        crate::private_smb::close_scan_session();
    }
}
struct Shutdown(ScanControl);
impl Drop for Shutdown {
    fn drop(&mut self) {
        self.0.cancel();
    }
}

enum Discovery {
    Begin {
        path: String,
        parent: Option<String>,
    },
    Entry {
        folder: String,
        record: Record,
    },
    End {
        path: String,
        error: Option<String>,
    },
    Done,
    Fatal(String),
}
pub(super) struct Enriched {
    pub(super) work: db::NetworkWork,
    pub(super) metadata: Option<db::PhotoMetadata>,
    pub(super) metadata_state: String,
    pub(super) thumbnail_state: String,
    errors: Vec<String>,
}
enum Enrichment {
    Offline,
    PhotoBatch(Vec<Enriched>),
    Done,
    Fatal(String),
}

fn send_bounded<T>(sender: &SyncSender<T>, mut value: T, control: &ScanControl) -> bool {
    loop {
        if control.is_cancelled() {
            return false;
        }
        match sender.try_send(value) {
            Ok(()) => return true,
            Err(TrySendError::Disconnected(_)) => return false,
            Err(TrySendError::Full(returned)) => {
                value = returned;
                std::thread::sleep(Duration::from_millis(5));
            }
        }
    }
}
fn acknowledged(receiver: &Receiver<()>, control: &ScanControl) -> bool {
    loop {
        if control.is_cancelled() {
            return false;
        }
        match receiver.recv_timeout(Duration::from_millis(20)) {
            Ok(()) => return true,
            Err(mpsc::RecvTimeoutError::Disconnected) => return false,
            Err(mpsc::RecvTimeoutError::Timeout) => {}
        }
    }
}

fn discover(
    root: &str,
    database: &Path,
    source: &dyn Source,
    control: &ScanControl,
    sender: &SyncSender<Discovery>,
    ack: &Receiver<()>,
) -> Result<()> {
    let _session = DiscoverySession;
    let connection = scan_catalogue::open(database)?;
    let excluded = db::excluded_folders(&connection)?;
    let wanted = crate::clip::Wanted::read(&connection);
    while let Some((path, parent)) = db::next_network_directory(&connection, root)? {
        if db::path_is_excluded(&path, &excluded) {
            db::skip_network_directory(&connection, root, &path)?;
            continue;
        }
        if !send_bounded(
            sender,
            Discovery::Begin {
                path: path.clone(),
                parent,
            },
            control,
        ) {
            return Ok(());
        }
        let result = source.visit(&path, control, &mut |record| {
            if db::path_is_excluded(&record.path, &excluded) {
                return true;
            }
            let known = || db::photo_is_known(&connection, &record.path).unwrap_or(true);
            if !record.is_dir && wanted.ignores(&record.path, record.size, known) {
                return true;
            }
            send_bounded(
                sender,
                Discovery::Entry {
                    folder: path.clone(),
                    record,
                },
                control,
            )
        });
        if !send_bounded(
            sender,
            Discovery::End {
                path,
                error: result.err().map(|error| error.to_string()),
            },
            control,
        ) {
            return Ok(());
        }
        // All preceding records must commit before this checkpoint becomes
        // eligible for recovery or before selecting the next child directory.
        if !acknowledged(ack, control) {
            return Ok(());
        }
    }
    send_bounded(sender, Discovery::Done, control);
    Ok(())
}

fn enrich(
    root: &str,
    generation: i64,
    database: &Path,
    source: &dyn Source,
    control: &ScanControl,
    discovery_done: &AtomicBool,
    sender: &SyncSender<Enrichment>,
    ack: &Receiver<()>,
) -> Result<()> {
    let _read_cancellation = crate::private_nfs::cancel_scan_reads(control);
    let connection = scan_catalogue::open(database)?;
    let thumbnail_workers = if root.starts_with("nfs://") {
        NETWORK_THUMBNAIL_WORKERS
    } else if root.starts_with("smb://") {
        SMB_THUMBNAIL_WORKERS
    } else {
        1
    };
    let thumbnail_pool = rayon::ThreadPoolBuilder::new()
        .num_threads(thumbnail_workers)
        .build()
        .expect("network thumbnail worker pool should be constructible");
    while !control.is_cancelled() {
        // Observe completion before querying SQLite: observing it afterwards
        // could race the writer's final commit and strand the final work item.
        let completed = discovery_done.load(Ordering::Acquire);
        let works = db::network_work_batch(&connection, root, generation, NETWORK_THUMBNAIL_BATCH)?;
        if works.is_empty() {
            if completed {
                send_bounded(sender, Enrichment::Done, control);
                return Ok(());
            }
            std::thread::sleep(Duration::from_millis(20));
            continue;
        }
        while thumbnail::priority_pending_count() > 0 && !control.is_cancelled() {
            std::thread::sleep(Duration::from_millis(10));
        }
        if control.is_cancelled() {
            break;
        }
        let mut results = works
            .into_iter()
            .map(|work| Enriched {
                metadata_state: work.metadata_state.clone(),
                thumbnail_state: work.thumbnail_state.clone(),
                work,
                metadata: None,
                errors: Vec::new(),
            })
            .collect::<Vec<_>>();
        for result in &mut results {
            if result.work.metadata_pending {
                match source.metadata(&result.work) {
                    Ok(metadata) => {
                        result.metadata = Some(metadata);
                        result.metadata_state = "ready".into();
                    }
                    Err(error) => {
                        if control.is_cancelled() {
                            break;
                        }
                        if !source.available(root) {
                            send_bounded(sender, Enrichment::Offline, control);
                            return Ok(());
                        }
                        result.metadata_state = "failed".into();
                        result.errors.push(format!("metadata: {error}"));
                    }
                }
            }
        }
        if control.is_cancelled() {
            break;
        }
        // Give foreground tile requests priority between bounded batches, then
        // fetch/decode several NFS originals together. Each Rayon worker installs
        // the thread-local NFS cancellation hook so Stop remains responsive.
        while thumbnail::priority_pending_count() > 0 && !control.is_cancelled() {
            std::thread::sleep(Duration::from_millis(10));
        }
        if control.is_cancelled() {
            break;
        }
        thumbnail_pool.install(|| {
            use rayon::prelude::*;
            results.par_iter_mut().for_each(|result| {
                if !result.work.thumbnail_pending || control.is_cancelled() {
                    return;
                }
                let _read_cancellation = crate::private_nfs::cancel_scan_reads(control);
                match source.thumbnail(&result.work, control) {
                    Ok(true) => result.thumbnail_state = "ready".into(),
                    Ok(false) => result.thumbnail_state = "unsupported".into(),
                    Err(error) => {
                        if control.is_cancelled() {
                            return;
                        }
                        if !source.available(root) {
                            result.errors.push("network share disconnected".into());
                            return;
                        }
                        result.thumbnail_state = "failed".into();
                        result.errors.push(format!("thumbnail: {error}"));
                    }
                }
            });
        });
        if results.iter().any(|result| {
            result
                .errors
                .iter()
                .any(|error| error == "network share disconnected")
        }) {
            send_bounded(sender, Enrichment::Offline, control);
            return Ok(());
        }
        if !send_bounded(sender, Enrichment::PhotoBatch(results), control)
            || !acknowledged(ack, control)
        {
            break;
        }
    }
    Ok(())
}

pub(super) fn scan(
    root: &str,
    database: &Path,
    events: Option<&mpsc::Sender<ScanEvent>>,
    control: &ScanControl,
    resume: bool,
    scanned: &mut Scanned,
) -> Result<()> {
    run_with_source(
        root,
        database,
        events,
        control,
        resume,
        Arc::new(NetworkSource),
        scanned,
    )
}

fn run_with_source(
    root: &str,
    database: &Path,
    events: Option<&mpsc::Sender<ScanEvent>>,
    control: &ScanControl,
    resume: bool,
    source: Arc<dyn Source>,
    scanned: &mut Scanned,
) -> Result<()> {
    if control.is_cancelled() {
        scanned.stopped = true;
        return Ok(());
    }
    let connection = scan_catalogue::open(database)?;
    if db::path_is_excluded(root, &db::excluded_folders(&connection)?) {
        return Ok(());
    }
    let folder_id = db::insert_folder(&connection, root)?;
    let newest_before = super::missing_photos::newest_photo(&connection)?;
    let started = chrono::Utc::now().timestamp_millis();
    let job = db::start_network_job(&connection, root, resume)?;
    let available = source.available(root);
    if control.is_cancelled() {
        if !control.should_resume() {
            db::pause_network_import(&connection, root)?;
        } else {
            db::suspend_network_import(&connection, root)?;
        }
        scanned.stopped = true;
        return Ok(());
    }
    if !available {
        db::suspend_network_import(&connection, root)?;
        send(events,ScanEvent::Failed {path:PathBuf::from(root),error:"Network share is unavailable; the import will continue when PIC reopens or you add the folder again".into()});
        scanned.failed = 1;
        return Ok(());
    }
    if let Some(folder) = db::folders(&connection)?
        .into_iter()
        .find(|folder| folder.id == folder_id)
    {
        send(events, ScanEvent::FolderStarted { folder });
    }
    let (discovery_sender, discovery_receiver) = mpsc::sync_channel(QUEUE_SIZE);
    let (discovery_ack, discovery_ack_receiver) = mpsc::sync_channel(1);
    let (enrichment_sender, enrichment_receiver) = mpsc::sync_channel(1);
    let (enrichment_ack, enrichment_ack_receiver) = mpsc::sync_channel(1);
    let worker_control = control.child();
    let discovery_done = AtomicBool::new(false);
    let mut catalogue = NetworkCatalogue::new(&connection, root, job.generation, started, events)?;
    let mut suspended = false;
    let result = std::thread::scope(|scope| -> Result<()> {
        let _shutdown = Shutdown(worker_control.clone());
        let discovery_source = source.clone();
        let discovery_control = &worker_control;
        scope.spawn(move || {
            if let Err(error) = discover(
                root,
                database,
                discovery_source.as_ref(),
                discovery_control,
                &discovery_sender,
                &discovery_ack_receiver,
            ) {
                send_bounded(
                    &discovery_sender,
                    Discovery::Fatal(error.to_string()),
                    discovery_control,
                );
            }
        });
        let enrichment_source = source.clone();
        let enrichment_control = &worker_control;
        let done = &discovery_done;
        scope.spawn(move || {
            if let Err(error) = enrich(
                root,
                job.generation,
                database,
                enrichment_source.as_ref(),
                enrichment_control,
                done,
                &enrichment_sender,
                &enrichment_ack_receiver,
            ) {
                send_bounded(
                    &enrichment_sender,
                    Enrichment::Fatal(error.to_string()),
                    enrichment_control,
                );
            }
        });
        let mut batch_started = Instant::now();
        let mut last_progress = Instant::now() - Duration::from_secs(1);
        let mut catalog_complete = false;
        let mut enrichment_complete = false;
        loop {
            if control.is_cancelled() {
                break;
            }
            if let Ok(message) = enrichment_receiver.try_recv() {
                match message {
                    Enrichment::PhotoBatch(results) => {
                        for result in results {
                            if let Some(photo) = catalogue.enriched(&result)? {
                                if result.metadata.is_some() {
                                    send(
                                        events,
                                        ScanEvent::PhotosUpdated {
                                            photos: vec![photo],
                                        },
                                    );
                                }
                                if result.work.thumbnail_pending
                                    && result.thumbnail_state == "ready"
                                {
                                    send(
                                        events,
                                        ScanEvent::ThumbnailCreated {
                                            path: PathBuf::from(&result.work.path),
                                        },
                                    );
                                }
                                for error in result.errors {
                                    scanned.failed += 1;
                                    send(
                                        events,
                                        ScanEvent::Failed {
                                            path: PathBuf::from(&result.work.path),
                                            error,
                                        },
                                    );
                                }
                            }
                        }
                        let _ = enrichment_ack.try_send(());
                    }
                    Enrichment::Offline => {
                        scanned.failed += 1;
                        send(events, ScanEvent::Failed { path: PathBuf::from(root), error: "Network share disconnected; committed photos are kept and the import will continue when PIC reopens or you add the folder again".into() });
                        suspended = true;
                        break;
                    }
                    Enrichment::Done => enrichment_complete = true,
                    Enrichment::Fatal(error) => anyhow::bail!("network enrichment: {error}"),
                }
            }
            match discovery_receiver.recv_timeout(Duration::from_millis(10)) {
                Ok(Discovery::Begin { path, parent }) => {
                    catalogue.folder_begun(&path, parent.as_deref())?;
                }
                Ok(Discovery::Entry { folder, record }) => catalogue.batch.push((folder, record)),
                Ok(Discovery::End { path, error }) => {
                    catalogue.folder_ended(&path, error.is_some())?;
                    if let Some(error) = error {
                        scanned.failed += 1;
                        send(
                            events,
                            ScanEvent::Failed {
                                path: PathBuf::from(path),
                                error,
                            },
                        );
                    }
                    let _ = discovery_ack.try_send(());
                }
                Ok(Discovery::Done) => {
                    catalogue.flush()?;
                    catalog_complete = true;
                    discovery_done.store(true, Ordering::Release);
                    send(
                        events,
                        ScanEvent::IndexingFinished {
                            imported: catalogue.imported,
                        },
                    );
                }
                Ok(Discovery::Fatal(error)) => anyhow::bail!("network discovery: {error}"),
                Err(mpsc::RecvTimeoutError::Disconnected)
                    if !catalog_complete && !control.is_cancelled() =>
                {
                    anyhow::bail!("network discovery worker stopped unexpectedly")
                }
                Err(_) => {
                    if catalog_complete {
                        std::thread::sleep(Duration::from_millis(5));
                    }
                }
            }
            if catalogue.batch.len() >= BATCH_SIZE
                || (!catalogue.batch.is_empty() && batch_started.elapsed() >= FLUSH_INTERVAL)
            {
                catalogue.flush()?;
                batch_started = Instant::now();
            }
            if last_progress.elapsed() >= Duration::from_millis(500)
                || (catalog_complete && enrichment_complete)
            {
                send(events, catalogue.progress(catalog_complete));
                last_progress = Instant::now();
            }
            if catalog_complete && enrichment_complete {
                break;
            }
        }
        // Stop workers before the final durable flush, rather than allowing
        // discovery or enrichment to start another read while it commits.
        worker_control.cancel();
        // Even Stop preserves records already emitted by discovery. The
        // current directory stays pending, so recovery can safely enumerate it.
        catalogue.flush()?;
        Ok(())
    });
    scanned.imported = catalogue.imported;
    if let Err(error) = result {
        db::suspend_network_import(&connection, root)?;
        return Err(error);
    }
    if control.is_cancelled() {
        if control.should_resume() {
            db::suspend_network_import(&connection, root)?;
        } else {
            db::pause_network_import(&connection, root)?;
        }
        scanned.stopped = true;
        return Ok(());
    }
    let incomplete = !db::network_directories_done(&connection, root)?;
    let available = source.available(root);
    if control.is_cancelled() {
        if !control.should_resume() {
            db::pause_network_import(&connection, root)?;
        }
        scanned.stopped = true;
        return Ok(());
    }
    if !incomplete && available && !suspended {
        // A continued scan listed its folders at different times, maybe days
        // apart. What it did not see is looked for once more in one go.
        let again = if job.recovered {
            list_again(&connection, root, source.as_ref(), control)
        } else {
            Ok(HashSet::new())
        };
        match again {
            Ok(again) if !control.is_cancelled() => {
                let settled = reconcile(
                    &connection,
                    root,
                    folder_id,
                    newest_before,
                    &again,
                    events,
                    control,
                )?;
                scanned.failed += usize::from(!settled);
            }
            Ok(_) => {}
            Err(error) => {
                eprintln!("SCAN: missing photos of {root} were not looked for: {error:#}");
            }
        }
    }
    if control.is_cancelled() && !control.should_resume() {
        db::pause_network_import(&connection, root)?;
    } else if incomplete || !available || suspended || control.should_resume() {
        db::suspend_network_import(&connection, root)?;
    } else {
        db::complete_network_import(&connection, root)?;
    }
    if control.is_cancelled() {
        if !control.should_resume() {
            db::pause_network_import(&connection, root)?;
        }
        scanned.stopped = true;
        return Ok(());
    }
    send(
        events,
        ScanEvent::LibraryCountsChanged {
            counts: db::sidebar_counts(&connection)?,
        },
    );
    Ok(())
}

/// Every folder and photo on the share now. A folder that cannot be read is an
/// error, so nothing is concluded from half a listing; a cancelled one is
/// incomplete and must not be used.
fn list_again(
    connection: &Connection,
    root: &str,
    source: &dyn Source,
    control: &ScanControl,
) -> Result<HashSet<String>> {
    let _session = DiscoverySession;
    let excluded = db::excluded_folders(connection)?;
    let mut listed = HashSet::new();
    let mut folders = vec![root.to_owned()];
    while let Some(folder) = folders.pop() {
        if control.is_cancelled() {
            break;
        }
        source.visit(&folder, control, &mut |record| {
            if !db::path_is_excluded(&record.path, &excluded) {
                if record.is_dir {
                    folders.push(record.path.clone());
                }
                listed.insert(record.path);
            }
            true
        })?;
    }
    Ok(listed)
}

/// Settle what a complete listing did not find; `again` holds what a second
/// listing found, if there was one. Returns false when the share
/// listed none of its photos, which is reported and changes nothing.
fn reconcile(
    connection: &Connection,
    root: &str,
    folder_id: i64,
    newest_before: i64,
    again: &HashSet<String>,
    events: Option<&mpsc::Sender<ScanEvent>>,
    control: &ScanControl,
) -> Result<bool> {
    // Seen paths live in SQLite rather than retaining the full tree in Rust.
    let listed = |path: &str, kind: db::NetworkListed| -> Result<bool> {
        Ok(again.contains(path) || db::network_listed(connection, root, path)? == Some(kind))
    };
    let outcome = super::missing_photos::reconcile(
        connection,
        &super::missing_photos::Listing {
            root_id: folder_id,
            newest_before,
            photo_listed: &|path| listed(path, db::NetworkListed::Photo),
            folder_listed: &|path| listed(path, db::NetworkListed::Folder),
            // The catalogue has a row for every listed photo by now.
            new_files: Vec::new(),
            unread: &[],
            storage_proven: false,
        },
        control,
    )?;
    if outcome.listed_nothing {
        send(
            events,
            ScanEvent::Failed {
                path: PathBuf::from(root),
                error: "The network share answered but listed no photos, so PIC kept the ones it knows. If the share really is empty, remove the folder from the library".into(),
            },
        );
        return Ok(false);
    }
    super::send_missing_photos(events, connection, outcome);
    if !control.is_cancelled() {
        super::missing_photos::remember_finished(connection, folder_id)?;
    }
    Ok(true)
}

#[cfg(test)]
mod tests;
