//! Typed, library-scoped state for background activity and its durable results.
//!
//! This pure model is the shared seam for scan, thumbnail and batch-operation
//! adapters. GTK and database work stay in their owning adapters.

use rusqlite::Connection;
use std::sync::{mpsc, Mutex, OnceLock};

const MAX_RESOLVED_HISTORY: usize = 500;

enum PersistMessage {
    SaveMany(PathBuf, Vec<FailureRecord>),
    Acknowledge(PathBuf),
    Resolve(PathBuf, String),
    ResolvePhotos(PathBuf, Vec<PathBuf>),
    #[cfg(test)]
    Flush(mpsc::Sender<()>),
    Shutdown,
}

static PERSIST_SENDER: OnceLock<mpsc::Sender<PersistMessage>> = OnceLock::new();
static PERSIST_THREAD: OnceLock<Mutex<Option<std::thread::JoinHandle<()>>>> = OnceLock::new();

fn persist_sender() -> &'static mpsc::Sender<PersistMessage> {
    PERSIST_SENDER.get_or_init(|| {
        let (sender, receiver) = mpsc::channel();
        let thread = std::thread::spawn(move || {
            while let Ok(message) = receiver.recv() {
                match message {
                    PersistMessage::SaveMany(path, records) => {
                        if let Ok(db) = crate::db::open_existing(&path) {
                            if let Ok(tx) = db.unchecked_transaction() {
                                for record in records { let _ = save_failure(&tx, &record); }
                                prune_resolved(&tx);
                                let _ = tx.commit();
                            }
                        }
                    }
                    PersistMessage::Acknowledge(path) => {
                        if let Ok(db) = crate::db::open_existing(&path) { let _ = db.execute("UPDATE activity_failures SET unread=0 WHERE resolved=0", []); }
                    }
                    PersistMessage::Resolve(path, key) => {
                        if let Ok(mut db) = crate::db::open_existing(&path) {
                            if let Ok(tx) = db.transaction() {
                                let _ = tx.execute("UPDATE activity_failures SET unread=0,resolved=1 WHERE failure_key=?1", [&key]);
                                prune_resolved(&tx);
                                let _ = tx.commit();
                            }
                        }
                    }
                    PersistMessage::ResolvePhotos(path, photos) => {
                        if let Ok(db) = crate::db::open_existing(&path) {
                            if let Ok(tx) = db.unchecked_transaction() {
                                for photo in photos {
                                    let _ = tx.execute(
                                        "UPDATE activity_failures SET unread=0,resolved=1 WHERE path=?1 AND operation IN ('import','refresh')",
                                        [photo.to_string_lossy().as_ref()],
                                    );
                                }
                                prune_resolved(&tx);
                                let _ = tx.commit();
                            }
                        }
                    }
                    #[cfg(test)]
                    PersistMessage::Flush(done) => { let _ = done.send(()); }
                    PersistMessage::Shutdown => break,
                }
            }
        });
        let _ = PERSIST_THREAD.set(Mutex::new(Some(thread)));
        sender
    })
}

pub(super) fn persist_many_async(path: PathBuf, records: Vec<FailureRecord>) {
    if !records.is_empty() {
        let _ = persist_sender().send(PersistMessage::SaveMany(path, records));
    }
}

pub(super) fn acknowledge_async(path: PathBuf) {
    let _ = persist_sender().send(PersistMessage::Acknowledge(path));
}

pub(super) fn resolve_async(path: PathBuf, key: String) {
    let _ = persist_sender().send(PersistMessage::Resolve(path, key));
}

pub(super) fn resolve_photos_async(path: PathBuf, photos: Vec<PathBuf>) {
    if !photos.is_empty() {
        let _ = persist_sender().send(PersistMessage::ResolvePhotos(path, photos));
    }
}

#[cfg(test)]
fn flush_persistence() {
    let (sender, receiver) = mpsc::channel();
    let _ = persist_sender().send(PersistMessage::Flush(sender));
    let _ = receiver.recv();
}

pub(crate) fn shutdown_persistence() {
    if let Some(sender) = PERSIST_SENDER.get() {
        let _ = sender.send(PersistMessage::Shutdown);
    }
    if let Some(thread) = PERSIST_THREAD.get() {
        if let Ok(mut thread) = thread.lock() {
            if let Some(thread) = thread.take() {
                let _ = thread.join();
            }
        }
    }
}
use std::collections::{BTreeMap, VecDeque};
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) struct ActivityId(pub u64);

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum OperationKind {
    LibraryRefresh,
    Import,
    ThumbnailGeneration,
    Export,
    MetadataIndex,
    Other(String),
}

impl OperationKind {
    pub fn key(&self) -> String {
        match self {
            Self::LibraryRefresh => "refresh".into(),
            Self::Import => "import".into(),
            Self::ThumbnailGeneration => "thumbnail".into(),
            Self::Export => "export".into(),
            Self::MetadataIndex => "metadata".into(),
            Self::Other(value) => value.clone(),
        }
    }
}

impl From<&str> for OperationKind {
    fn from(value: &str) -> Self {
        match value {
            "import" => Self::Import,
            "refresh" => Self::LibraryRefresh,
            "thumbnail" => Self::ThumbnailGeneration,
            "export" => Self::Export,
            "metadata" => Self::MetadataIndex,
            other => Self::Other(other.to_owned()),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum FailureKind {
    Offline,
    Missing,
    Corrupt,
    Cancelled,
    Processing,
}

impl FailureKind {
    pub fn key(&self) -> &'static str {
        match self {
            Self::Offline => "offline",
            Self::Missing => "missing",
            Self::Corrupt => "corrupt",
            Self::Cancelled => "cancelled",
            Self::Processing => "processing",
        }
    }
}

impl From<&str> for FailureKind {
    fn from(value: &str) -> Self {
        match value {
            "offline" => Self::Offline,
            "missing" => Self::Missing,
            "corrupt" => Self::Corrupt,
            "cancelled" => Self::Cancelled,
            _ => Self::Processing,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct FailureRecord {
    pub key: String,
    pub library: PathBuf,
    pub path: PathBuf,
    pub reason: String,
    pub operation: OperationKind,
    pub kind: FailureKind,
    pub timestamp: i64,
    pub unread: bool,
    pub resolved: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct ActiveOperation {
    pub id: ActivityId,
    pub library: PathBuf,
    pub kind: OperationKind,
    pub label: String,
    pub started_at: i64,
    pub completed: u64,
    pub total: Option<u64>,
    pub failed: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct ActivityResult {
    pub library: PathBuf,
    pub label: String,
    pub finished_at: i64,
}

#[derive(Clone, Debug, Default)]
pub(super) struct ActivityManager {
    next_id: u64,
    active: BTreeMap<ActivityId, ActiveOperation>,
    failures: BTreeMap<String, FailureRecord>,
    results: VecDeque<ActivityResult>,
}

impl ActivityManager {
    pub fn restore(&mut self, record: FailureRecord) {
        let library = record.library.clone();
        self.failures.insert(record.key.clone(), record);
        self.trim_resolved_history(&library);
    }

    pub fn begin(&mut self, library: PathBuf, kind: OperationKind, label: String) -> ActivityId {
        self.next_id = self.next_id.wrapping_add(1).max(1);
        let id = ActivityId(self.next_id);
        self.active.insert(
            id,
            ActiveOperation {
                id,
                library,
                kind,
                label,
                started_at: now(),
                completed: 0,
                total: None,
                failed: 0,
            },
        );
        id
    }

    pub fn update(
        &mut self,
        id: ActivityId,
        completed: u64,
        total: Option<u64>,
        failed: u64,
    ) {
        if let Some(op) = self.active.get_mut(&id) {
            op.completed = op.completed.max(completed);
            op.total = total;
            op.failed = failed;
        }
    }

    pub fn set_label(&mut self, id: ActivityId, label: &str) {
        if let Some(operation) = self.active.get_mut(&id) {
            operation.label = label.to_owned();
        }
    }

    pub fn set_latest_result_label(&mut self, library: &std::path::Path, label: &str) {
        if let Some(result) = self.results.iter_mut().find(|result| result.library == library) {
            result.label = label.to_owned();
        }
    }

    pub fn finish(&mut self, id: ActivityId) -> Option<ActiveOperation> {
        self.finish_with_summary(id, None)
    }

    pub fn finish_with_summary(
        &mut self,
        id: ActivityId,
        summary: Option<&str>,
    ) -> Option<ActiveOperation> {
        let operation = self.active.remove(&id)?;
        self.results.push_front(ActivityResult {
            library: operation.library.clone(),
            label: summary
                .map(str::to_owned)
                .unwrap_or_else(|| format!("{} complete", operation.label)),
            finished_at: now(),
        });
        self.results.truncate(12);
        Some(operation)
    }

    pub fn clear_messages(&mut self, library: &std::path::Path) {
        self.results.retain(|item| item.library != library);
        self.acknowledge(library);
    }

    pub fn results(&self, library: &std::path::Path) -> Vec<&ActivityResult> {
        self.results
            .iter()
            .filter(|item| item.library == library)
            .collect()
    }

    pub fn fail(
        &mut self,
        library: PathBuf,
        path: PathBuf,
        reason: String,
        operation: OperationKind,
        kind: FailureKind,
    ) -> &FailureRecord {
        let key = failure_key(&library, &path, &operation);
        {
            let record = self
                .failures
                .entry(key.clone())
                .or_insert_with(|| FailureRecord {
                    key: key.clone(),
                    library: library.clone(),
                    path: path.clone(),
                    reason: reason.clone(),
                    operation: operation.clone(),
                    kind: kind.clone(),
                    timestamp: now(),
                    unread: true,
                    resolved: false,
                });
            record.reason = reason;
            record.kind = kind;
            record.timestamp = now();
            record.unread = true;
            record.resolved = false;
        }
        self.trim_resolved_history(&library);
        self.failures.get(&key).expect("inserted failure record")
    }

    pub fn resolve(&mut self, key: &str) {
        let mut library = None;
        if let Some(record) = self.failures.get_mut(key) {
            record.resolved = true;
            record.unread = false;
            library = Some(record.library.clone());
        }
        if let Some(library) = library {
            self.trim_resolved_history(&library);
        }
    }

    pub fn resolve_if_present(&mut self, key: &str) -> bool {
        let Some(library) = self.failures.get_mut(key).map(|record| {
            record.resolved = true;
            record.unread = false;
            record.library.clone()
        }) else {
            return false;
        };
        self.trim_resolved_history(&library);
        true
    }

    pub fn acknowledge(&mut self, library: &std::path::Path) {
        for record in self
            .failures
            .values_mut()
            .filter(|r| r.library == library && !r.resolved)
        {
            record.unread = false;
        }
    }

    pub fn unread_count(&self, library: &std::path::Path) -> usize {
        self.failures
            .values()
            .filter(|r| r.library == library && r.unread && !r.resolved)
            .count()
    }

    pub fn active(&self, library: &std::path::Path) -> Vec<&ActiveOperation> {
        self.active
            .values()
            .filter(|op| op.library == library)
            .collect()
    }

    pub fn failures(&self, library: &std::path::Path) -> Vec<&FailureRecord> {
        self.failures
            .values()
            .filter(|r| r.library == library)
            .collect()
    }

    fn trim_resolved_history(&mut self, library: &std::path::Path) {
        let mut resolved = self
            .failures
            .values()
            .filter(|record| record.library == library && record.resolved)
            .map(|record| (record.timestamp, record.key.clone()))
            .collect::<Vec<_>>();
        resolved.sort_by(|left, right| right.cmp(left));
        for (_, key) in resolved.into_iter().skip(MAX_RESOLVED_HISTORY) {
            self.failures.remove(&key);
        }
    }
}

fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs() as i64
}

pub(super) fn failure_key(
    library: &std::path::Path,
    path: &std::path::Path,
    operation: &OperationKind,
) -> String {
    format!("{}\0{}\0{:?}", library.display(), path.display(), operation)
}

pub(super) fn save_failure(
    connection: &Connection,
    record: &FailureRecord,
) -> rusqlite::Result<()> {
    connection.execute(
        "INSERT INTO activity_failures(failure_key,path,reason,operation,kind,timestamp,unread,resolved)
         VALUES(?1,?2,?3,?4,?5,?6,?7,?8)
         ON CONFLICT(failure_key) DO UPDATE SET reason=excluded.reason,kind=excluded.kind,
         timestamp=excluded.timestamp,unread=excluded.unread,resolved=excluded.resolved",
        rusqlite::params![record.key, record.path.to_string_lossy(), record.reason,
            record.operation.key(), record.kind.key(),
            record.timestamp, record.unread, record.resolved],
    )?;
    Ok(())
}

fn prune_resolved(connection: &Connection) {
    let _ = connection.execute(
        "DELETE FROM activity_failures WHERE resolved=1 AND failure_key NOT IN (
             SELECT failure_key FROM activity_failures
             WHERE resolved=1 ORDER BY timestamp DESC LIMIT ?1
         )",
        [MAX_RESOLVED_HISTORY as i64],
    );
}

pub(super) fn load_failures(
    connection: &Connection,
    library: &std::path::Path,
) -> rusqlite::Result<Vec<FailureRecord>> {
    let mut statement = connection.prepare(
        "SELECT failure_key,path,reason,operation,kind,timestamp,unread,resolved
         FROM activity_failures
         WHERE resolved=0 OR failure_key IN (
             SELECT failure_key FROM activity_failures
             WHERE resolved=1 ORDER BY timestamp DESC LIMIT ?1
         )
         ORDER BY timestamp DESC",
    )?;
    let rows = statement
        .query_map([MAX_RESOLVED_HISTORY as i64], |row| {
            let operation: String = row.get(3)?;
            let kind: String = row.get(4)?;
            Ok(FailureRecord {
                key: row.get(0)?,
                library: library.to_path_buf(),
                path: PathBuf::from(row.get::<_, String>(1)?),
                reason: row.get(2)?,
                operation: match operation.as_str() {
                    "import" => OperationKind::Import,
                    "thumbnail" => OperationKind::ThumbnailGeneration,
                    "refresh" => OperationKind::LibraryRefresh,
                    other => OperationKind::Other(other.to_owned()),
                },
                kind: match kind.as_str() {
                    "offline" => FailureKind::Offline,
                    "missing" => FailureKind::Missing,
                    "corrupt" => FailureKind::Corrupt,
                    "cancelled" => FailureKind::Cancelled,
                    _ => FailureKind::Processing,
                },
                timestamp: row.get(5)?,
                unread: row.get(6)?,
                resolved: row.get(7)?,
            })
        })?
        .collect();
    rows
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn failures_deduplicate_acknowledge_and_resolve_without_erasing_history() {
        let lib = PathBuf::from("/library/a.db");
        let path = PathBuf::from("/photos/broken.jpg");
        let mut manager = ActivityManager::default();
        let first = manager
            .fail(
                lib.clone(),
                path.clone(),
                "bad image".into(),
                OperationKind::Import,
                FailureKind::Corrupt,
            )
            .key
            .clone();
        manager.fail(
            lib.clone(),
            path,
            "still bad".into(),
            OperationKind::Import,
            FailureKind::Corrupt,
        );
        assert_eq!(manager.failures(&lib).len(), 1);
        assert_eq!(manager.unread_count(&lib), 1);
        manager.acknowledge(&lib);
        assert_eq!(manager.unread_count(&lib), 0);
        assert_eq!(manager.failures(&lib).len(), 1);
        manager.resolve(&first);
        assert!(manager.failures(&lib)[0].resolved);
    }

    #[test]
    fn concurrent_operations_and_libraries_are_isolated() {
        let mut manager = ActivityManager::default();
        let a = manager.begin("a".into(), OperationKind::Import, "Import".into());
        let b = manager.begin(
            "a".into(),
            OperationKind::ThumbnailGeneration,
            "Previews".into(),
        );
        let c = manager.begin("b".into(), OperationKind::LibraryRefresh, "Refresh".into());
        manager.update(a, 4, Some(10), 0);
        manager.update(b, 9, Some(20), 2);
        assert_eq!(manager.active(std::path::Path::new("a")).len(), 2);
        assert_eq!(manager.active(std::path::Path::new("a"))[0].total, Some(10));
        assert_eq!(manager.active(std::path::Path::new("a"))[1].failed, 2);
        assert_eq!(manager.active(std::path::Path::new("b"))[0].id, c);
        assert_eq!(manager.finish(a).unwrap().completed, 4);
        assert_eq!(manager.active(std::path::Path::new("a"))[0].id, b);
    }

    #[test]
    fn failure_details_round_trip_in_library_database() {
        let connection = rusqlite::Connection::open_in_memory().unwrap();
        connection.execute_batch(crate::db::SCHEMA).unwrap();
        let library = PathBuf::from("/catalog/one.db");
        let mut manager = ActivityManager::default();
        let record = manager
            .fail(
                library,
                PathBuf::from("/photos/a.jpg"),
                "unsupported encoding".into(),
                OperationKind::Import,
                FailureKind::Corrupt,
            )
            .clone();
        save_failure(&connection, &record).unwrap();
        let loaded = load_failures(&connection, std::path::Path::new("/catalog/one.db")).unwrap();
        assert_eq!(loaded, vec![record.clone()]);
        let row: (String, String, String, i64, bool, bool) = connection.query_row(
            "SELECT path,reason,operation,timestamp,unread,resolved FROM activity_failures WHERE failure_key=?1",
            [&record.key], |row| Ok((row.get(0)?,row.get(1)?,row.get(2)?,row.get(3)?,row.get(4)?,row.get(5)?)),
        ).unwrap();
        assert_eq!(row.0, "/photos/a.jpg");
        assert_eq!(row.1, "unsupported encoding");
        assert_eq!(row.2, "import");
        assert!(row.3 > 0 && row.4 && !row.5);
    }

    #[test]
    fn persistence_worker_drains_acknowledgement_and_resolution() {
        let path =
            std::env::temp_dir().join(format!("pic-activity-{}-{}.db", std::process::id(), now()));
        let connection = crate::db::open(&path).unwrap();
        let mut manager = ActivityManager::default();
        let record = manager
            .fail(
                path.clone(),
                "/photos/retry.jpg".into(),
                "temporary read error".into(),
                OperationKind::Import,
                FailureKind::Processing,
            )
            .clone();
        persist_many_async(path.clone(), vec![record.clone()]);
        flush_persistence();
        assert_eq!(
            load_failures(&connection, &path).unwrap(),
            vec![record.clone()]
        );
        acknowledge_async(path.clone());
        flush_persistence();
        let acknowledged = load_failures(&connection, &path).unwrap();
        assert_eq!(acknowledged.len(), 1);
        assert!(!acknowledged[0].unread);
        assert!(!acknowledged[0].resolved);
        resolve_async(path.clone(), record.key.clone());
        // Shutdown is FIFO with queued writes and joins the persistence worker.
        shutdown_persistence();
        let resolved = load_failures(&connection, &path).unwrap();
        assert!(resolved[0].resolved);
        assert!(!resolved[0].unread);
        drop(connection);
        let _ = std::fs::remove_file(&path);
        let _ = std::fs::remove_file(path.with_extension("db-wal"));
        let _ = std::fs::remove_file(path.with_extension("db-shm"));
    }
}
