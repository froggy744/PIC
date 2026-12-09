//! Typed, library-scoped state for background activity and its durable results.
//!
//! This model and recorder are the shared seam for scan, thumbnail and batch
//! operations. GTK stays in its adapter; database writes are queued here.

use rusqlite::Connection;
use std::collections::HashMap;
use std::sync::{mpsc, Mutex, OnceLock};
use crate::operation_outcome::FileOutcome;

const MAX_RESOLVED_HISTORY: usize = 500;

enum PersistMessage {
    BeginReport(PathBuf, ActiveOperation),
    ReportFiles(PathBuf, ActivityId, Vec<ReportFile>),
    FinishReport(PathBuf, ActivityId, String, u64, u64),
    DismissReports(PathBuf),
    UpdateSummary(PathBuf, ActivityId, String),
    SaveMany(PathBuf, Vec<FailureRecord>),
    Acknowledge(PathBuf),
    ClearNotifications(PathBuf),
    ClearHistory(PathBuf),
    Resolve(PathBuf, String),
    ResolvePhotos(PathBuf, Vec<PathBuf>),
    #[cfg(test)]
    Flush(mpsc::Sender<()>),
    Shutdown,
}

static PERSIST_SENDER: OnceLock<mpsc::Sender<PersistMessage>> = OnceLock::new();
static PERSIST_THREAD: OnceLock<Mutex<Option<std::thread::JoinHandle<()>>>> = OnceLock::new();
static REPORT_RESULTS: OnceLock<Mutex<Vec<(PathBuf, ActivityId, String)>>> = OnceLock::new();

fn report_connection(path: &std::path::Path) -> anyhow::Result<Connection> {
    let db = crate::db::open_existing(path)?;
    db.busy_timeout(std::time::Duration::from_secs(5))?;
    Ok(db)
}

fn report_files_write(path: &std::path::Path, id: ActivityId, files: Vec<ReportFile>) -> anyhow::Result<()> {
    let mut db = report_connection(path)?;
    let tx = db.transaction()?;
    for file in files {
        tx.execute("INSERT INTO operation_report_files(report_id,path,outcome,reason) VALUES(?1,?2,?3,?4)
            ON CONFLICT(report_id,path) DO UPDATE SET outcome=excluded.outcome,reason=excluded.reason",
            rusqlite::params![id.0 as i64, file.path.to_string_lossy(), file.outcome.key(), file.reason])?;
    }
    tx.commit()?;
    Ok(())
}

fn finish_report_write(path: &std::path::Path, id: ActivityId, summary: &str) -> anyhow::Result<()> {
    let db = report_connection(path)?;
    let query = format!("UPDATE operation_reports SET finished_at=?1,summary=?2,
        completed=(SELECT COUNT(*) FROM operation_report_files WHERE report_id=?3 AND outcome IN ({})),
        failed=(SELECT COUNT(*) FROM operation_report_files WHERE report_id=?3 AND outcome='{}') WHERE id=?3",
        FileOutcome::COMPLETED_KEYS_SQL, FileOutcome::Failed.key());
    anyhow::ensure!(db.execute(&query, rusqlite::params![now(), summary, id.0 as i64])? == 1,
        "report header was not saved");
    Ok(())
}

fn prune_old_reports(path: &std::path::Path) -> anyhow::Result<()> {
    let db = report_connection(path)?;
    db.execute("DELETE FROM operation_reports WHERE finished_at IS NOT NULL AND id NOT IN
        (SELECT id FROM operation_reports WHERE finished_at IS NOT NULL ORDER BY finished_at DESC,id DESC LIMIT 200)
        AND NOT EXISTS (SELECT 1 FROM operation_report_files f JOIN activity_failures a
            ON a.path=f.path AND a.operation=operation_reports.kind AND a.resolved=0
            WHERE f.report_id=operation_reports.id AND f.outcome='failed')", [])?;
    Ok(())
}

fn report_write_failed(errors: &mut HashMap<(PathBuf, ActivityId), String>, path: PathBuf,
    id: ActivityId, stage: &str, error: &dyn std::fmt::Display) {
    eprintln!("Could not save activity report ({stage}): {error}");
    errors.entry((path, id)).or_insert_with(|| stage.to_owned());
}

fn publish_report_result(path: PathBuf, id: ActivityId, summary: String) {
    REPORT_RESULTS.get_or_init(|| Mutex::new(Vec::new())).lock().unwrap().push((path, id, summary));
}

pub(super) fn take_report_results(library: &std::path::Path) -> Vec<(ActivityId, String)> {
    let Some(results) = REPORT_RESULTS.get() else { return Vec::new(); };
    let Ok(mut results) = results.lock() else { return Vec::new(); };
    let mut selected = Vec::new();
    results.retain(|(path, id, summary)| {
        if path == library {
            selected.push((*id, summary.clone()));
            false
        } else { true }
    });
    selected
}

fn persist_sender() -> &'static mpsc::Sender<PersistMessage> {
    PERSIST_SENDER.get_or_init(|| {
        let (sender, receiver) = mpsc::channel();
        let thread = std::thread::spawn(move || {
            let mut pending = None;
            let mut report_errors = HashMap::new();
            loop {
                let message = match pending.take().map(Ok).unwrap_or_else(|| receiver.recv()) {
                    Ok(message) => message,
                    Err(_) => break,
                };
                match message {
                    PersistMessage::BeginReport(path, op) => {
                        let result = report_connection(&path).and_then(|db| {
                            db.execute("INSERT INTO operation_reports(id,kind,name,started_at) VALUES(?1,?2,?3,?4)",
                                rusqlite::params![op.id.0 as i64, op.kind.key(), op.label, op.started_at])?;
                            Ok(())
                        });
                        if let Err(error) = result {
                            report_write_failed(&mut report_errors, path, op.id, "start", &error);
                        }
                    }
                    PersistMessage::ReportFiles(path, id, mut files) => {
                        while files.len() < 128 {
                            match receiver.try_recv() {
                                Ok(PersistMessage::ReportFiles(next_path, next_id, next_files))
                                    if next_path == path && next_id == id => files.extend(next_files),
                                Ok(other) => { pending = Some(other); break; }
                                Err(_) => break,
                            }
                        }
                        if let Err(error) = report_files_write(&path, id, files) {
                            report_write_failed(&mut report_errors, path, id, "file results", &error);
                        }
                    }
                    PersistMessage::FinishReport(path, id, summary, _completed, _failed) => {
                        let prior_error = report_errors.remove(&(path.clone(), id));
                        let saved_summary = if prior_error.is_some() {
                            "Report incomplete · some results could not be saved".to_owned()
                        } else { summary.clone() };
                        let result = finish_report_write(&path, id, &saved_summary);
                        if let Err(error) = &result {
                            eprintln!("Could not save activity report (finish): {error}");
                        } else if let Err(error) = prune_old_reports(&path) {
                            eprintln!("Could not prune old activity reports: {error}");
                        }
                        publish_report_result(path, id, if result.is_err() {
                            "Report incomplete · could not save report".to_owned()
                        } else { saved_summary });
                    }
                    PersistMessage::DismissReports(path) => {
                        let result = report_connection(&path).and_then(|db| {
                            db.execute("UPDATE operation_reports SET dismissed=1 WHERE finished_at IS NOT NULL", [])?;
                            Ok(())
                        });
                        if let Err(error) = result {
                            eprintln!("Could not dismiss activity reports: {error}");
                        }
                    }
                    PersistMessage::UpdateSummary(path, id, summary) => {
                        let result = report_connection(&path).and_then(|db| {
                            Ok(db.execute("UPDATE operation_reports SET summary=?1 WHERE id=?2 AND summary NOT LIKE 'Report incomplete%'",
                                rusqlite::params![summary, id.0 as i64])?)
                        });
                        match result {
                            Ok(1) => publish_report_result(path, id, summary),
                            Ok(_) => {},
                            Err(error) => {
                                eprintln!("Could not update activity report summary: {error}");
                                publish_report_result(path, id,
                                    "Report incomplete · could not update report".to_owned());
                            }
                        }
                    }
                    PersistMessage::SaveMany(path, records) => {
                        let result = (|| -> anyhow::Result<()> {
                            let mut db = report_connection(&path)?;
                            let tx = db.transaction()?;
                            for record in records { save_failure(&tx, &record)?; }
                            prune_resolved(&tx)?;
                            tx.commit()?;
                            Ok(())
                        })();
                        if let Err(error) = result {
                            eprintln!("Could not save activity failures: {error}");
                        }
                    }
                    PersistMessage::Acknowledge(path) => {
                        let result = report_connection(&path).and_then(|db| {
                            db.execute("UPDATE activity_failures SET unread=0 WHERE resolved=0", [])?; Ok(())
                        });
                        if let Err(error) = result { eprintln!("Could not mark activity failures read: {error}"); }
                    }
                    PersistMessage::ClearNotifications(path) => {
                        let result = report_connection(&path).and_then(|db| {
                            db.execute("UPDATE activity_failures SET unread=0,dismissed=1 WHERE resolved=0", [])?; Ok(())
                        });
                        if let Err(error) = result { eprintln!("Could not clear activity messages: {error}"); }
                    }
                    PersistMessage::ClearHistory(path) => {
                        let result = (|| -> anyhow::Result<()> {
                            let mut db = report_connection(&path)?;
                            let tx = db.transaction()?;
                            tx.execute("DELETE FROM operation_reports WHERE finished_at IS NOT NULL", [])?;
                            tx.execute("DELETE FROM activity_failures", [])?;
                            tx.commit()?;
                            Ok(())
                        })();
                        if let Err(error) = result { eprintln!("Could not clear activity history: {error}"); }
                    }
                    PersistMessage::Resolve(path, key) => {
                        let result = (|| -> anyhow::Result<()> {
                            let mut db = report_connection(&path)?;
                            let tx = db.transaction()?;
                            tx.execute("UPDATE activity_failures SET unread=0,resolved=1 WHERE failure_key=?1", [&key])?;
                            prune_resolved(&tx)?;
                            tx.commit()?;
                            Ok(())
                        })();
                        if let Err(error) = result { eprintln!("Could not resolve activity failure: {error}"); }
                    }
                    PersistMessage::ResolvePhotos(path, photos) => {
                        let result = (|| -> anyhow::Result<()> {
                            let mut db = report_connection(&path)?;
                            let tx = db.transaction()?;
                            for photo in photos {
                                tx.execute("UPDATE activity_failures SET unread=0,resolved=1 WHERE path=?1 AND operation IN ('import','refresh')",
                                    [photo.to_string_lossy().as_ref()])?;
                            }
                            prune_resolved(&tx)?;
                            tx.commit()?;
                            Ok(())
                        })();
                        if let Err(error) = result { eprintln!("Could not resolve activity failures: {error}"); }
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

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ReportFile {
    pub path: PathBuf,
    pub outcome: FileOutcome,
    pub reason: String,
}

pub(super) fn begin_report_async(op: ActiveOperation) {
    if !op.library.as_os_str().is_empty() {
        let _ = persist_sender().send(PersistMessage::BeginReport(op.library.clone(), op));
    }
}

pub(super) fn report_files_async(library: PathBuf, id: ActivityId, files: Vec<ReportFile>) {
    if !files.is_empty() && !library.as_os_str().is_empty() {
        let _ = persist_sender().send(PersistMessage::ReportFiles(library, id, files));
    }
}

pub(super) fn finish_report_async(op: &ActiveOperation, summary: &str) {
    if !op.library.as_os_str().is_empty() {
        if let Err(error) = persist_sender().send(PersistMessage::FinishReport(
            op.library.clone(),
            op.id,
            summary.to_owned(),
            op.completed,
            op.failed,
        )) {
            eprintln!("Could not queue activity report completion: {error}");
            publish_report_result(op.library.clone(), op.id,
                "Report incomplete · could not save report".to_owned());
        }
    }
}

pub(super) fn dismiss_reports_async(library: PathBuf) {
    if !library.as_os_str().is_empty() {
        let _ = persist_sender().send(PersistMessage::DismissReports(library));
    }
}

pub(super) fn update_summary_async(library: PathBuf, id: ActivityId, summary: String) {
    if !library.as_os_str().is_empty() {
        let _ = persist_sender().send(PersistMessage::UpdateSummary(library, id, summary));
    }
}

pub(super) fn load_reports(connection: &Connection, library: &std::path::Path) -> rusqlite::Result<Vec<ActivityResult>> {
    connection.prepare("SELECT id,summary,finished_at,dismissed FROM operation_reports
        WHERE finished_at IS NOT NULL ORDER BY finished_at DESC,id DESC")?
        .query_map([], |row| Ok(ActivityResult {
            id: ActivityId(row.get::<_, i64>(0)? as u64), library: library.to_path_buf(),
            label: row.get(1)?, finished_at: row.get(2)?, dismissed: row.get(3)?,
        }))?.collect()
}

pub(super) fn acknowledge_async(path: PathBuf) {
    let _ = persist_sender().send(PersistMessage::Acknowledge(path));
}

pub(super) fn clear_notifications_async(path: PathBuf) {
    let _ = persist_sender().send(PersistMessage::ClearNotifications(path));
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
pub(super) fn flush_persistence() {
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

pub(super) fn failure_kind_for_reason(reason: &str) -> FailureKind {
    let lower = reason.to_lowercase();
    if lower.contains("offline") || lower.contains("not mounted") {
        FailureKind::Offline
    } else if lower.contains("no such file") || lower.contains("not found") || lower.contains("missing") {
        FailureKind::Missing
    } else if lower.contains("corrupt") || lower.contains("decode") || lower.contains("invalid image") || lower.contains("bad data") {
        FailureKind::Corrupt
    } else if lower.contains("cancel") {
        FailureKind::Cancelled
    } else {
        FailureKind::Processing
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
    pub id: ActivityId,
    pub library: PathBuf,
    pub label: String,
    pub finished_at: i64,
    pub dismissed: bool,
}

#[derive(Clone, Debug, Default)]
pub(super) struct ActivityManager {
    next_id: u64,
    active: BTreeMap<ActivityId, ActiveOperation>,
    failures: BTreeMap<String, FailureRecord>,
    results: VecDeque<ActivityResult>,
    report_history: VecDeque<ActivityResult>,
}

impl ActivityManager {
    pub fn restore(&mut self, record: FailureRecord) {
        let library = record.library.clone();
        self.failures.insert(record.key.clone(), record);
        self.trim_resolved_history(&library);
    }

    pub fn restore_result(&mut self, result: ActivityResult) {
        if !self.report_history.iter().any(|old| old.id == result.id) {
            if !result.dismissed { self.results.push_back(result.clone()); }
            self.report_history.push_back(result);
        }
    }

    pub fn begin(&mut self, library: PathBuf, kind: OperationKind, label: String) -> ActivityId {
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        self.next_id = (SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_micros() as u64)
            .max(NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1);
        NEXT.fetch_max(self.next_id, std::sync::atomic::Ordering::Relaxed);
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

    pub fn update(&mut self, id: ActivityId, completed: u64, total: Option<u64>, failed: u64) {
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

    pub fn set_result_label(&mut self, id: ActivityId, label: &str) -> bool {
        let mut updated = false;
        if let Some(result) = self.results.iter_mut().find(|result| result.id == id) {
            result.label = label.to_owned();
            updated = true;
        }
        if let Some(history) = self.report_history.iter_mut().find(|history| history.id == id) {
            history.label = label.to_owned();
            updated = true;
        }
        updated
    }

    #[cfg(test)]
    pub fn finish(&mut self, id: ActivityId) -> Option<ActiveOperation> {
        self.finish_with_summary(id, None)
    }

    pub fn finish_with_summary(
        &mut self,
        id: ActivityId,
        summary: Option<&str>,
    ) -> Option<ActiveOperation> {
        let operation = self.active.remove(&id)?;
        let result = ActivityResult {
            id,
            library: operation.library.clone(),
            label: summary
                .map(str::to_owned)
                .unwrap_or_else(|| format!("{} complete", operation.label)),
            finished_at: now(),
            dismissed: false,
        };
        self.results.push_front(result.clone());
        self.report_history.push_front(result);
        self.results.truncate(12);
        Some(operation)
    }

    pub fn clear_messages(&mut self, library: &std::path::Path) {
        self.results.retain(|item| item.library != library);
        for item in self.report_history.iter_mut().filter(|item| item.library == library) {
            item.dismissed = true;
        }
        self.failures.retain(|_, record| record.library != library || record.resolved);
        self.acknowledge(library);
    }

    fn clear_history(&mut self, library: &std::path::Path) {
        self.results.retain(|item| item.library != library);
        self.report_history.retain(|item| item.library != library);
        self.failures.retain(|_, record| record.library != library);
    }

    pub fn results(&self, library: &std::path::Path) -> Vec<&ActivityResult> {
        self.results
            .iter()
            .filter(|item| item.library == library)
            .collect()
    }

    pub fn report_history(&self, library: &std::path::Path) -> Vec<&ActivityResult> {
        self.report_history.iter().filter(|item| item.library == library).collect()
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

    pub fn operation(&self, id: ActivityId) -> Option<&ActiveOperation> {
        self.active.get(&id)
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

// Keep each state transition and its durable write on the same recording seam.
impl ActivityManager {
    pub fn begin_recorded(&mut self, library: PathBuf, kind: OperationKind, label: String) -> ActivityId {
        let id = self.begin(library, kind, label);
        if let Some(operation) = self.operation(id) {
            begin_report_async(operation.clone());
        }
        id
    }

    pub fn finish_recorded(&mut self, id: ActivityId, summary: Option<&str>) -> Option<ActiveOperation> {
        let active = self.operation(id)?.clone();
        let label = summary.map(str::to_owned).unwrap_or_else(|| format!("{} complete", active.label));
        let visible = if active.library.as_os_str().is_empty() { &label } else { "Saving report…" };
        let operation = self.finish_with_summary(id, Some(visible))?;
        finish_report_async(&operation, &label);
        Some(operation)
    }

    pub fn set_result_label_recorded(&mut self, library: &std::path::Path, id: ActivityId, label: &str) {
        if self.report_history.iter().any(|result| result.id == id && result.label.starts_with("Report incomplete")) {
            return;
        }
        if self.set_result_label(id, label) {
            update_summary_async(library.to_path_buf(), id, label.to_owned());
        }
    }

    pub fn record_files(&self, id: ActivityId, files: Vec<ReportFile>) {
        if let Some(operation) = self.operation(id) {
            report_files_async(operation.library.clone(), id, files);
        }
    }

    pub fn record_file(&mut self, id: ActivityId, file: ReportFile) -> bool {
        let Some(operation) = self.operation(id).cloned() else { return false; };
        let failed = file.outcome.is_failed();
        if failed {
            let record = self.fail(operation.library.clone(), file.path.clone(), file.reason.clone(),
                operation.kind, failure_kind_for_reason(&file.reason)).clone();
            persist_many_async(operation.library.clone(), vec![record]);
        }
        report_files_async(operation.library, id, vec![file]);
        failed
    }

    pub fn fail_recorded(&mut self, library: PathBuf, path: PathBuf, reason: String,
        operation: OperationKind, kind: FailureKind, report_id: Option<ActivityId>) {
        let record = self.fail(library.clone(), path.clone(), reason.clone(), operation, kind).clone();
        persist_many_async(library, vec![record]);
        if let Some(id) = report_id {
            self.record_files(id, vec![ReportFile { path, outcome: FileOutcome::Failed, reason }]);
        }
    }

    pub fn fail_many_recorded(&mut self, library: PathBuf,
        failures: &[(PathBuf, String, String)], operation: OperationKind, report_id: Option<ActivityId>) {
        if failures.is_empty() { return; }
        let records = failures.iter().map(|(path, reason, kind)| {
            self.fail(library.clone(), path.clone(), reason.clone(), operation.clone(), kind.as_str().into()).clone()
        }).collect();
        persist_many_async(library, records);
        if let Some(id) = report_id {
            self.record_files(id, failures.iter().map(|(path, reason, _)| ReportFile {
                path: path.clone(), outcome: FileOutcome::Failed, reason: reason.clone(),
            }).collect());
        }
    }

    pub fn resolve_recorded(&mut self, library: &std::path::Path, path: &std::path::Path,
        operation: OperationKind) {
        let key = failure_key(library, path, &operation);
        self.resolve(&key);
        resolve_async(library.to_path_buf(), key);
    }

    pub fn resolve_photos_recorded(&mut self, library: &std::path::Path, paths: &[PathBuf]) {
        for path in paths {
            for operation in [OperationKind::Import, OperationKind::LibraryRefresh] {
                self.resolve_if_present(&failure_key(library, path, &operation));
            }
        }
        resolve_photos_async(library.to_path_buf(), paths.to_vec());
    }

    pub fn acknowledge_recorded(&mut self, library: &std::path::Path) {
        self.acknowledge(library);
        acknowledge_async(library.to_path_buf());
    }

    pub fn clear_messages_recorded(&mut self, library: &std::path::Path) {
        self.clear_messages(library);
        dismiss_reports_async(library.to_path_buf());
        clear_notifications_async(library.to_path_buf());
    }

    pub fn clear_history_recorded(&mut self, library: &std::path::Path) {
        self.clear_history(library);
        let _ = persist_sender().send(PersistMessage::ClearHistory(library.to_path_buf()));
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
        "INSERT INTO activity_failures(failure_key,path,reason,operation,kind,timestamp,unread,resolved,dismissed)
         VALUES(?1,?2,?3,?4,?5,?6,?7,?8,0)
         ON CONFLICT(failure_key) DO UPDATE SET reason=excluded.reason,kind=excluded.kind,
         timestamp=excluded.timestamp,unread=excluded.unread,resolved=excluded.resolved,dismissed=0",
        rusqlite::params![record.key, record.path.to_string_lossy(), record.reason,
            record.operation.key(), record.kind.key(),
            record.timestamp, record.unread, record.resolved],
    )?;
    Ok(())
}

fn prune_resolved(connection: &Connection) -> rusqlite::Result<()> {
    connection.execute(
        "DELETE FROM activity_failures WHERE resolved=1 AND failure_key NOT IN (
             SELECT failure_key FROM activity_failures
             WHERE resolved=1 ORDER BY timestamp DESC LIMIT ?1
         )",
        [MAX_RESOLVED_HISTORY as i64],
    )?;
    Ok(())
}

pub(super) fn load_failures(
    connection: &Connection,
    library: &std::path::Path,
) -> rusqlite::Result<Vec<FailureRecord>> {
    let mut statement = connection.prepare(
        "SELECT failure_key,path,reason,operation,kind,timestamp,unread,resolved
         FROM activity_failures
        WHERE (resolved=0 AND dismissed=0) OR failure_key IN (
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
                operation: OperationKind::from(operation.as_str()),
                kind: FailureKind::from(kind.as_str()),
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
    fn failed_file_write_marks_report_incomplete_in_storage_and_ui() {
        let unique = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
        let path = std::env::temp_dir().join(format!("pic-report-write-failure-{}-{unique}.db", std::process::id()));
        let db = crate::db::open(&path).unwrap();
        db.execute_batch("CREATE TRIGGER reject_report_file BEFORE INSERT ON operation_report_files
            BEGIN SELECT RAISE(ABORT, 'simulated report write failure'); END;").unwrap();
        let mut manager = ActivityManager::default();
        let id = manager.begin_recorded(path.clone(), OperationKind::Import, "Import".into());
        manager.record_file(id, ReportFile {
            path: "/photos/a.jpg".into(), outcome: FileOutcome::Imported, reason: String::new(),
        });
        manager.finish_recorded(id, Some("1 photo imported")).unwrap();
        assert_eq!(manager.results(&path)[0].label, "Saving report…");
        flush_persistence();
        let result = take_report_results(&path);
        assert_eq!(result.len(), 1);
        assert_eq!(result[0].0, id);
        assert!(result[0].1.starts_with("Report incomplete"));
        manager.set_result_label(id, &result[0].1);
        assert!(manager.report_history(&path)[0].label.starts_with("Report incomplete"));
        assert!(load_reports(&db, &path).unwrap()[0].label.starts_with("Report incomplete"));
        let count: i64 = db.query_row("SELECT COUNT(*) FROM operation_report_files", [], |row| row.get(0)).unwrap();
        assert_eq!(count, 0);
        drop(db);
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn operation_report_persists_outcomes_and_clear_keeps_details() {
        let path = std::env::temp_dir().join(format!("pic-operation-report-{}-{}.db", std::process::id(), now()));
        let db = crate::db::open(&path).unwrap();
        let mut manager = ActivityManager::default();
        let id = manager.begin_recorded(path.clone(), OperationKind::Import, "Import photos".into());
        manager.record_file(id, ReportFile {
            path: "/photos/a.jpg".into(), outcome: FileOutcome::Imported, reason: String::new(),
        });
        manager.record_file(id, ReportFile {
            path: "/photos/b.jpg".into(), outcome: FileOutcome::Failed, reason: "bad data".into(),
        });
        manager.finish_recorded(id, Some("1 photo imported")).unwrap();
        flush_persistence();
        let result = take_report_results(&path);
        assert_eq!(result, vec![(id, "1 photo imported".to_owned())]);
        manager.set_result_label(id, &result[0].1);
        let reports = load_reports(&db, &path).unwrap();
        assert_eq!(reports.len(), 1);
        assert_eq!(reports[0].id, id);
        let counts: (i64, i64) = db.query_row("SELECT completed,failed FROM operation_reports WHERE id=?1", [id.0 as i64], |row| Ok((row.get(0)?, row.get(1)?))).unwrap();
        assert_eq!(counts, (1, 1));
        manager.clear_messages_recorded(&path);
        flush_persistence();
        assert!(manager.results(&path).is_empty());
        assert_eq!(manager.report_history(&path).len(), 1);
        assert!(manager.report_history(&path)[0].dismissed);
        let saved = load_reports(&db, &path).unwrap();
        assert_eq!(saved.len(), 1);
        assert!(saved[0].dismissed);
        let mut reopened = ActivityManager::default();
        reopened.restore_result(saved[0].clone());
        assert!(reopened.results(&path).is_empty());
        assert_eq!(reopened.report_history(&path)[0].id, id);
        let stored: i64 = db.query_row("SELECT COUNT(*) FROM operation_report_files WHERE report_id=?1", [id.0 as i64], |row| row.get(0)).unwrap();
        assert_eq!(stored, 2);
        let reason: String = db.query_row("SELECT reason FROM operation_report_files WHERE report_id=?1 AND outcome='failed'", [id.0 as i64], |row| row.get(0)).unwrap();
        assert_eq!(reason, "bad data");
        drop(db);
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn report_retention_preserves_unresolved_failures() {
        let path = std::env::temp_dir().join(format!("pic-report-retention-{}-{}.db", std::process::id(), now()));
        let mut db = crate::db::open(&path).unwrap();
        let tx = db.transaction().unwrap();
        for id in 1..=201i64 {
            tx.execute("INSERT INTO operation_reports(id,kind,name,started_at,finished_at) VALUES(?1,'import','Import',?1,?1)", [id]).unwrap();
        }
        tx.execute("INSERT INTO operation_report_files(report_id,path,outcome,reason) VALUES(1,'/failed.jpg','failed','unavailable')", []).unwrap();
        tx.execute("INSERT INTO activity_failures(failure_key,path,reason,operation,kind,timestamp,unread,resolved)
            VALUES('failure','/failed.jpg','unavailable','import','processing',1,1,0)", []).unwrap();
        tx.commit().unwrap();
        let mut manager = ActivityManager::default();
        let id = manager.begin(path.clone(), OperationKind::Import, "Import".into());
        let operation = manager.operation(id).unwrap().clone();
        begin_report_async(operation);
        let finished = manager.finish(id).unwrap();
        finish_report_async(&finished, "done");
        flush_persistence();
        let count: i64 = db.query_row("SELECT COUNT(*) FROM operation_reports", [], |row| row.get(0)).unwrap();
        assert_eq!(count, 201);
        let preserved: i64 = db.query_row("SELECT COUNT(*) FROM operation_reports WHERE id=1", [], |row| row.get(0)).unwrap();
        assert_eq!(preserved, 1);
        drop(db);
        let _ = std::fs::remove_file(path);
    }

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
