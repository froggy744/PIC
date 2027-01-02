//! Report store: the one owner of operation report and failure SQL.
//!
//! Every statement that reads or writes `operation_reports`,
//! `operation_report_files` or `activity_failures` lives here: the writes the
//! Activity model records, retention, loading at library open, and the
//! Operation Report window's pages, copy text and CSV rows. The tables
//! themselves are declared with the rest of the catalog in `db.rs`, next to
//! their migrations.
//!
//! [`ActivityManager`](super::ActivityManager) records through the
//! [`ReportRecorder`] seam. [`SqliteRecorder`] is the app's adapter: one
//! background worker writes, so the GTK thread never waits on SQLite, and
//! each recorder receives its own saved summaries. `MemoryRecorder` is the
//! test adapter.

use super::{
    ActiveOperation, ActivityId, ActivityResult, FailureKind, FailureRecord, OperationKind,
    ReportFile, MAX_RESOLVED_HISTORY,
};
use crate::operation_outcome::FileOutcome;
use rusqlite::{Connection, OptionalExtension};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{mpsc, Mutex, OnceLock};

/// A durable change, recorded in one library's database.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum ReportWrite {
    Begin(ActiveOperation),
    Files(ActivityId, Vec<ReportFile>),
    /// Finish a report with its summary. The recorder answers with the
    /// summary as saved: the same text, or a "Report incomplete" warning.
    Finish(ActivityId, String),
    DismissReports,
    SaveFailures(Vec<FailureRecord>),
    Acknowledge,
    ClearNotifications,
    ClearHistory,
    Resolve(String),
    /// Resolve import and refresh failures of photos that indexed.
    ResolvePhotos(Vec<PathBuf>),
}

/// A finished report's summary as it was saved.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct SavedSummary {
    pub library: PathBuf,
    pub id: ActivityId,
    pub summary: String,
}

pub(super) trait ReportRecorder {
    fn record(&self, library: &Path, write: ReportWrite);
    /// Summaries saved since the last call, for every library.
    fn take_saved(&self) -> Vec<SavedSummary>;
}

const INCOMPLETE_FILES: &str = "Report incomplete · some results could not be saved";
const INCOMPLETE_REPORT: &str = "Report incomplete · could not save report";

/// The app's recorder: queues writes to the persistence worker.
pub(super) struct SqliteRecorder {
    sender: mpsc::Sender<SavedSummary>,
    saved: mpsc::Receiver<SavedSummary>,
}

impl SqliteRecorder {
    pub fn new() -> Self {
        let (sender, saved) = mpsc::channel();
        Self { sender, saved }
    }
}

impl ReportRecorder for SqliteRecorder {
    fn record(&self, library: &Path, write: ReportWrite) {
        let finished = match &write {
            ReportWrite::Finish(id, summary) => Some((*id, summary.clone())),
            _ => None,
        };
        // Without a library database there is nothing to save.
        if library.as_os_str().is_empty() {
            if let Some((id, summary)) = finished {
                let _ = self.sender.send(SavedSummary {
                    library: library.into(),
                    id,
                    summary,
                });
            }
            return;
        }
        let message = Message::Write {
            library: library.to_path_buf(),
            write,
            saved: self.sender.clone(),
        };
        if let Err(error) = worker().send(message) {
            eprintln!("Could not queue activity report write: {error}");
            if let Some((id, _)) = finished {
                let _ = self.sender.send(SavedSummary {
                    library: library.into(),
                    id,
                    summary: INCOMPLETE_REPORT.to_owned(),
                });
            }
        }
    }

    fn take_saved(&self) -> Vec<SavedSummary> {
        self.saved.try_iter().collect()
    }
}

/// The test recorder: keeps every write and saves every summary as given.
#[cfg(test)]
#[derive(Default)]
pub(super) struct MemoryRecorder {
    pub writes: std::cell::RefCell<Vec<(PathBuf, ReportWrite)>>,
    saved: std::cell::RefCell<Vec<SavedSummary>>,
}

#[cfg(test)]
impl ReportRecorder for MemoryRecorder {
    fn record(&self, library: &Path, write: ReportWrite) {
        if let ReportWrite::Finish(id, summary) = &write {
            self.saved.borrow_mut().push(SavedSummary {
                library: library.into(),
                id: *id,
                summary: summary.clone(),
            });
        }
        self.writes.borrow_mut().push((library.into(), write));
    }

    fn take_saved(&self) -> Vec<SavedSummary> {
        std::mem::take(&mut *self.saved.borrow_mut())
    }
}

enum Message {
    Write {
        library: PathBuf,
        write: ReportWrite,
        saved: mpsc::Sender<SavedSummary>,
    },
    #[cfg(test)]
    Flush(mpsc::Sender<()>),
    Shutdown,
}

static WORKER: OnceLock<mpsc::Sender<Message>> = OnceLock::new();
static WORKER_THREAD: OnceLock<Mutex<Option<std::thread::JoinHandle<()>>>> = OnceLock::new();

fn worker() -> &'static mpsc::Sender<Message> {
    WORKER.get_or_init(|| {
        let (sender, receiver) = mpsc::channel();
        let thread = std::thread::spawn(move || run_worker(receiver));
        let _ = WORKER_THREAD.set(Mutex::new(Some(thread)));
        sender
    })
}

fn run_worker(receiver: mpsc::Receiver<Message>) {
    let mut pending = None;
    // The first failed stage of each report still being written.
    let mut errors: HashMap<(PathBuf, ActivityId), &'static str> = HashMap::new();
    loop {
        let message = match pending.take().map(Ok).unwrap_or_else(|| receiver.recv()) {
            Ok(message) => message,
            Err(_) => break,
        };
        let (library, write, saved) = match message {
            Message::Write {
                library,
                write,
                saved,
            } => (library, write, saved),
            #[cfg(test)]
            Message::Flush(done) => {
                let _ = done.send(());
                continue;
            }
            Message::Shutdown => break,
        };
        let write = match write {
            // Batch adjacent file results of one report into one transaction.
            ReportWrite::Files(id, mut files) => {
                while files.len() < 128 {
                    match receiver.try_recv() {
                        Ok(Message::Write {
                            library: next,
                            write: ReportWrite::Files(next_id, more),
                            ..
                        }) if next == library && next_id == id => files.extend(more),
                        Ok(other) => {
                            pending = Some(other);
                            break;
                        }
                        Err(_) => break,
                    }
                }
                ReportWrite::Files(id, files)
            }
            other => other,
        };
        match write {
            ReportWrite::Finish(id, summary) => {
                let summary = if errors.remove(&(library.clone(), id)).is_some() {
                    INCOMPLETE_FILES.to_owned()
                } else {
                    summary
                };
                let summary = match open(&library).and_then(|db| finish_report(&db, id, &summary)) {
                    Ok(()) => summary,
                    Err(error) => {
                        eprintln!("Could not save activity report (finish): {error}");
                        INCOMPLETE_REPORT.to_owned()
                    }
                };
                let _ = saved.send(SavedSummary {
                    library,
                    id,
                    summary,
                });
            }
            write => {
                let stage = match &write {
                    ReportWrite::Begin(operation) => Some((operation.id, "start")),
                    ReportWrite::Files(id, _) => Some((*id, "file results")),
                    _ => None,
                };
                if let Err(error) = open(&library).and_then(|mut db| apply(&mut db, &write)) {
                    eprintln!(
                        "Could not save activity {}: {error}",
                        stage.map_or("state", |(_, stage)| stage)
                    );
                    if let Some((id, stage)) = stage {
                        errors.entry((library, id)).or_insert(stage);
                    }
                }
            }
        }
    }
}

/// Wait until every write queued so far is done.
#[cfg(test)]
pub(in crate::window) fn flush() {
    let (sender, receiver) = mpsc::channel();
    let _ = worker().send(Message::Flush(sender));
    let _ = receiver.recv();
}

/// Finish queued writes and stop the worker; called once at app exit.
pub(crate) fn shutdown() {
    if let Some(sender) = WORKER.get() {
        let _ = sender.send(Message::Shutdown);
    }
    if let Some(thread) = WORKER_THREAD.get() {
        if let Ok(mut thread) = thread.lock() {
            if let Some(thread) = thread.take() {
                let _ = thread.join();
            }
        }
    }
}

/// Open a library database for report reads or writes.
pub(in crate::window) fn open(library: &Path) -> anyhow::Result<Connection> {
    let db = crate::db::open_existing(library)?;
    db.busy_timeout(std::time::Duration::from_secs(5))?;
    Ok(db)
}

/// Apply one write other than `Finish`.
fn apply(db: &mut Connection, write: &ReportWrite) -> anyhow::Result<()> {
    match write {
        ReportWrite::Begin(operation) => {
            db.execute(
                "INSERT INTO operation_reports(id,kind,name,started_at) VALUES(?1,?2,?3,?4)",
                rusqlite::params![
                    operation.id.0 as i64,
                    operation.kind.key(),
                    operation.label,
                    operation.started_at
                ],
            )?;
        }
        ReportWrite::Files(id, files) => {
            let tx = db.transaction()?;
            for file in files {
                tx.execute(
                    "INSERT INTO operation_report_files(report_id,path,outcome,reason) VALUES(?1,?2,?3,?4)
                     ON CONFLICT(report_id,path) DO UPDATE SET outcome=excluded.outcome,reason=excluded.reason",
                    rusqlite::params![id.0 as i64, file.path.to_string_lossy(), file.outcome.key(), file.reason],
                )?;
            }
            tx.commit()?;
        }
        ReportWrite::Finish(..) => unreachable!("finish is answered by the worker"),
        ReportWrite::DismissReports => {
            db.execute(
                "UPDATE operation_reports SET dismissed=1 WHERE finished_at IS NOT NULL",
                [],
            )?;
        }
        ReportWrite::SaveFailures(records) => {
            let tx = db.transaction()?;
            for record in records {
                save_failure(&tx, record)?;
            }
            prune_resolved(&tx)?;
            tx.commit()?;
        }
        ReportWrite::Acknowledge => {
            db.execute("UPDATE activity_failures SET unread=0 WHERE resolved=0", [])?;
        }
        ReportWrite::ClearNotifications => {
            db.execute(
                "UPDATE activity_failures SET unread=0,dismissed=1 WHERE resolved=0",
                [],
            )?;
        }
        ReportWrite::ClearHistory => {
            let tx = db.transaction()?;
            tx.execute(
                "DELETE FROM operation_reports WHERE finished_at IS NOT NULL",
                [],
            )?;
            tx.execute("DELETE FROM activity_failures", [])?;
            tx.commit()?;
        }
        ReportWrite::Resolve(key) => {
            let tx = db.transaction()?;
            tx.execute(
                "UPDATE activity_failures SET unread=0,resolved=1 WHERE failure_key=?1",
                [key],
            )?;
            prune_resolved(&tx)?;
            tx.commit()?;
        }
        ReportWrite::ResolvePhotos(photos) => {
            let tx = db.transaction()?;
            for photo in photos {
                tx.execute(
                    "UPDATE activity_failures SET unread=0,resolved=1 WHERE path=?1 AND operation IN (?2,?3)",
                    rusqlite::params![
                        photo.to_string_lossy(),
                        OperationKind::Import.key(),
                        OperationKind::LibraryRefresh.key()
                    ],
                )?;
            }
            prune_resolved(&tx)?;
            tx.commit()?;
        }
    }
    Ok(())
}

fn finish_report(db: &Connection, id: ActivityId, summary: &str) -> anyhow::Result<()> {
    let query = format!(
        "UPDATE operation_reports SET finished_at=?1,summary=?2,
         completed=(SELECT COUNT(*) FROM operation_report_files WHERE report_id=?3 AND outcome IN ({})),
         failed=(SELECT COUNT(*) FROM operation_report_files WHERE report_id=?3 AND outcome=?4) WHERE id=?3",
        FileOutcome::COMPLETED_KEYS_SQL
    );
    anyhow::ensure!(
        db.execute(
            &query,
            rusqlite::params![
                super::now(),
                summary,
                id.0 as i64,
                FileOutcome::Failed.key()
            ]
        )? == 1,
        "report header was not saved"
    );
    if let Err(error) = prune_reports(db) {
        eprintln!("Could not prune old activity reports: {error}");
    }
    Ok(())
}

/// Keep the newest 200 finished reports, and any older one that still holds
/// the file row of an unresolved failure.
fn prune_reports(db: &Connection) -> rusqlite::Result<()> {
    db.execute(
        "DELETE FROM operation_reports WHERE finished_at IS NOT NULL AND id NOT IN
            (SELECT id FROM operation_reports WHERE finished_at IS NOT NULL ORDER BY finished_at DESC,id DESC LIMIT 200)
         AND NOT EXISTS (SELECT 1 FROM operation_report_files f JOIN activity_failures a
            ON a.path=f.path AND a.operation=operation_reports.kind AND a.resolved=0
            WHERE f.report_id=operation_reports.id AND f.outcome=?1)",
        [FileOutcome::Failed.key()],
    )?;
    Ok(())
}

fn save_failure(db: &Connection, record: &FailureRecord) -> rusqlite::Result<()> {
    db.execute(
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

fn prune_resolved(db: &Connection) -> rusqlite::Result<()> {
    db.execute(
        "DELETE FROM activity_failures WHERE resolved=1 AND failure_key NOT IN (
             SELECT failure_key FROM activity_failures
             WHERE resolved=1 ORDER BY timestamp DESC LIMIT ?1
         )",
        [MAX_RESOLVED_HISTORY as i64],
    )?;
    Ok(())
}

/// Finished reports of `library`, newest first.
pub(in crate::window) fn load_reports(
    db: &Connection,
    library: &Path,
) -> rusqlite::Result<Vec<ActivityResult>> {
    db.prepare(
        "SELECT id,summary,finished_at,dismissed FROM operation_reports
         WHERE finished_at IS NOT NULL ORDER BY finished_at DESC,id DESC",
    )?
    .query_map([], |row| {
        Ok(ActivityResult {
            id: ActivityId(row.get::<_, i64>(0)? as u64),
            library: library.to_path_buf(),
            label: row.get(1)?,
            finished_at: row.get(2)?,
            dismissed: row.get(3)?,
        })
    })?
    .collect()
}

/// Unresolved, undismissed failures and the newest resolved ones. Not those of
/// a file on a share whose details and thumbnail are both there by now.
pub(in crate::window) fn load_failures(
    db: &Connection,
    library: &Path,
) -> rusqlite::Result<Vec<FailureRecord>> {
    db.prepare(
        "SELECT failure_key,path,reason,operation,kind,timestamp,unread,resolved
         FROM activity_failures
         WHERE (resolved=0 AND dismissed=0 AND NOT (
             kind='processing' AND operation IN ('import','refresh','thumbnail')
             AND EXISTS (SELECT 1 FROM network_photo_work w WHERE w.path=activity_failures.path
                 AND w.metadata_state='ready' AND w.thumbnail_state='ready')
         )) OR failure_key IN (
             SELECT failure_key FROM activity_failures
             WHERE resolved=1 ORDER BY timestamp DESC LIMIT ?1
         )
         ORDER BY timestamp DESC",
    )?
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
    .collect()
}

/// Photos with an unresolved failure that says the file itself is damaged.
pub(in crate::window) fn corrupt_paths(
    db: &Connection,
) -> rusqlite::Result<std::collections::HashSet<String>> {
    db.prepare("SELECT path FROM activity_failures WHERE resolved=0 AND kind=?1")?
        .query_map([FailureKind::Corrupt.key()], |row| row.get(0))?
        .collect()
}

/// A saved report's header.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::window) struct ReportHeader {
    pub kind: OperationKind,
    pub name: String,
    pub started_at: i64,
    pub finished_at: Option<i64>,
    pub completed: i64,
    pub skipped: i64,
    pub failed: i64,
}

pub(in crate::window) fn report_header(
    db: &Connection,
    id: ActivityId,
) -> rusqlite::Result<Option<ReportHeader>> {
    db.query_row(
        "SELECT kind,name,started_at,finished_at,completed,failed,
            (SELECT COUNT(*) FROM operation_report_files WHERE report_id=?1 AND outcome=?2)
         FROM operation_reports WHERE id=?1",
        rusqlite::params![id.0 as i64, FileOutcome::Skipped.key()],
        |row| {
            Ok(ReportHeader {
                kind: OperationKind::from(row.get::<_, String>(0)?.as_str()),
                name: row.get(1)?,
                started_at: row.get(2)?,
                finished_at: row.get(3)?,
                completed: row.get(4)?,
                failed: row.get(5)?,
                skipped: row.get(6)?,
            })
        },
    )
    .optional()
}

/// Which file rows of a report to read.
#[derive(Clone, Debug, Default)]
pub(in crate::window) struct FileQuery {
    pub outcome: Option<FileOutcome>,
    /// Matches path or reason, ignoring case; empty matches every row.
    pub search: String,
    /// `(limit, offset)` for one page; `None` reads every row.
    pub page: Option<(i64, i64)>,
}

/// Visit the matching file rows of report `id`, ordered by path.
pub(in crate::window) fn for_each_file(
    db: &Connection,
    id: ActivityId,
    query: &FileQuery,
    mut visit: impl FnMut(ReportFile) -> anyhow::Result<()>,
) -> anyhow::Result<()> {
    let (limit, offset) = query.page.unwrap_or((-1, 0));
    let mut statement = db.prepare(
        "SELECT path,outcome,reason FROM operation_report_files
         WHERE report_id=?1 AND (?2='' OR outcome=?2)
           AND (?3='' OR instr(lower(path),lower(?3))>0 OR instr(lower(reason),lower(?3))>0)
         ORDER BY path LIMIT ?4 OFFSET ?5",
    )?;
    let rows = statement.query_map(
        rusqlite::params![
            id.0 as i64,
            query.outcome.as_ref().map_or("", FileOutcome::key),
            query.search,
            limit,
            offset
        ],
        |row| {
            Ok(ReportFile {
                path: PathBuf::from(row.get::<_, String>(0)?),
                outcome: FileOutcome::from_key(&row.get::<_, String>(1)?),
                reason: row.get(2)?,
            })
        },
    )?;
    for row in rows {
        visit(row?)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::super::now;
    use super::*;

    fn catalog() -> Connection {
        let db = Connection::open_in_memory().unwrap();
        db.execute_batch(crate::db::SCHEMA).unwrap();
        db
    }

    fn operation(id: u64) -> ActiveOperation {
        ActiveOperation {
            id: ActivityId(id),
            library: PathBuf::new(),
            kind: OperationKind::Import,
            label: "Import".into(),
            started_at: 100,
            completed: 0,
            total: None,
            failed: 0,
        }
    }

    fn file(path: &str, outcome: FileOutcome, reason: &str) -> ReportFile {
        ReportFile {
            path: path.into(),
            outcome,
            reason: reason.into(),
        }
    }

    fn failure(key: &str, path: &str) -> FailureRecord {
        FailureRecord {
            key: key.into(),
            library: PathBuf::from("/catalog/one.db"),
            path: path.into(),
            reason: "unsupported encoding".into(),
            operation: OperationKind::Import,
            kind: FailureKind::Corrupt,
            timestamp: now(),
            unread: true,
            resolved: false,
        }
    }

    #[test]
    fn a_finished_report_counts_its_outcomes_and_pages_its_files() {
        let mut db = catalog();
        apply(&mut db, &ReportWrite::Begin(operation(1))).unwrap();
        apply(
            &mut db,
            &ReportWrite::Files(
                ActivityId(1),
                vec![
                    file("/photos/a.jpg", FileOutcome::Imported, ""),
                    file("/photos/b.jpg", FileOutcome::Failed, "bad data"),
                    file("/photos/c.jpg", FileOutcome::Skipped, "duplicate"),
                ],
            ),
        )
        .unwrap();
        // A later outcome for the same file replaces the earlier one.
        apply(
            &mut db,
            &ReportWrite::Files(
                ActivityId(1),
                vec![
                    file("/photos/c.jpg", FileOutcome::Updated, ""),
                    file("/photos/d.jpg", FileOutcome::Skipped, "duplicate"),
                ],
            ),
        )
        .unwrap();
        finish_report(&db, ActivityId(1), "3 photos imported").unwrap();

        let header = report_header(&db, ActivityId(1)).unwrap().unwrap();
        assert_eq!(
            (header.kind, header.completed, header.skipped, header.failed),
            (OperationKind::Import, 2, 1, 1)
        );
        assert_eq!(
            load_reports(&db, Path::new("/catalog/one.db")).unwrap()[0].label,
            "3 photos imported"
        );
        assert!(report_header(&db, ActivityId(2)).unwrap().is_none());

        let mut paths = Vec::new();
        let page = FileQuery {
            page: Some((2, 1)),
            ..Default::default()
        };
        for_each_file(&db, ActivityId(1), &page, |row| Ok(paths.push(row.path))).unwrap();
        assert_eq!(
            paths,
            [
                PathBuf::from("/photos/b.jpg"),
                PathBuf::from("/photos/c.jpg")
            ]
        );
        let mut found = Vec::new();
        let search = FileQuery {
            search: "BAD".into(),
            ..Default::default()
        };
        for_each_file(&db, ActivityId(1), &search, |row| Ok(found.push(row))).unwrap();
        assert_eq!(
            found,
            [file("/photos/b.jpg", FileOutcome::Failed, "bad data")]
        );
        let mut skipped = 0;
        let filter = FileQuery {
            outcome: Some(FileOutcome::Skipped),
            ..Default::default()
        };
        for_each_file(&db, ActivityId(1), &filter, |_| Ok(skipped += 1)).unwrap();
        assert_eq!(skipped, 1);
    }

    #[test]
    fn retention_keeps_200_reports_and_any_holding_an_unresolved_failure() {
        let mut db = catalog();
        let tx = db.transaction().unwrap();
        for id in 1..=202i64 {
            tx.execute("INSERT INTO operation_reports(id,kind,name,started_at,finished_at) VALUES(?1,'import','Import',?1,?1)", [id]).unwrap();
        }
        tx.execute("INSERT INTO operation_report_files(report_id,path,outcome,reason) VALUES(1,'/failed.jpg','failed','unavailable')", []).unwrap();
        tx.commit().unwrap();
        apply(
            &mut db,
            &ReportWrite::SaveFailures(vec![FailureRecord {
                operation: OperationKind::Import,
                ..failure("kept", "/failed.jpg")
            }]),
        )
        .unwrap();
        prune_reports(&db).unwrap();
        let ids = db
            .prepare("SELECT id FROM operation_reports ORDER BY id")
            .unwrap()
            .query_map([], |row| row.get::<_, i64>(0))
            .unwrap()
            .collect::<rusqlite::Result<Vec<_>>>()
            .unwrap();
        assert_eq!(ids.len(), 201);
        assert_eq!(ids[..2], [1, 3]);
    }

    #[test]
    fn failures_round_trip_and_clear_resolve_and_history_change_what_loads() {
        let mut db = catalog();
        let library = Path::new("/catalog/one.db");
        let record = failure("one", "/photos/a.jpg");
        apply(
            &mut db,
            &ReportWrite::SaveFailures(vec![record.clone(), failure("two", "/photos/b.jpg")]),
        )
        .unwrap();
        let mut loaded = load_failures(&db, library).unwrap();
        loaded.sort_by(|left, right| left.key.cmp(&right.key));
        assert_eq!(loaded[0], record);

        apply(&mut db, &ReportWrite::Acknowledge).unwrap();
        assert!(load_failures(&db, library)
            .unwrap()
            .iter()
            .all(|record| !record.unread));
        apply(
            &mut db,
            &ReportWrite::ResolvePhotos(vec!["/photos/a.jpg".into()]),
        )
        .unwrap();
        apply(&mut db, &ReportWrite::ClearNotifications).unwrap();
        // The resolved failure stays in history; the dismissed one is gone.
        let loaded = load_failures(&db, library).unwrap();
        assert_eq!(loaded.len(), 1);
        assert!(loaded[0].key == "one" && loaded[0].resolved);

        apply(&mut db, &ReportWrite::Begin(operation(1))).unwrap();
        finish_report(&db, ActivityId(1), "done").unwrap();
        apply(&mut db, &ReportWrite::DismissReports).unwrap();
        assert!(load_reports(&db, library).unwrap()[0].dismissed);
        apply(&mut db, &ReportWrite::ClearHistory).unwrap();
        assert!(load_reports(&db, library).unwrap().is_empty());
        assert!(load_failures(&db, library).unwrap().is_empty());
    }

    #[test]
    fn a_failure_of_a_file_that_is_complete_by_now_is_not_shown_again() {
        let mut db = catalog();
        db.execute_batch(
            "INSERT INTO folders(path) VALUES('nfs://nas');
             INSERT INTO network_import_jobs(root,generation,status) VALUES('nfs://nas',1,'complete');
             INSERT INTO photos(path) VALUES('nfs://nas/good.avi'),('nfs://nas/bad.avi');
             INSERT INTO network_photo_work(path,root,generation,metadata_state,thumbnail_state)
             VALUES('nfs://nas/good.avi','nfs://nas',1,'ready','ready'),
                   ('nfs://nas/bad.avi','nfs://nas',1,'ready','failed');",
        )
        .unwrap();
        let failures = ["nfs://nas/good.avi", "nfs://nas/bad.avi", "/local.avi"].map(|path| {
            let mut record = failure(path, path);
            record.kind = FailureKind::Processing;
            record
        });
        apply(&mut db, &ReportWrite::SaveFailures(failures.to_vec())).unwrap();
        let mut shown: Vec<_> = load_failures(&db, Path::new("/catalog/one.db"))
            .unwrap()
            .into_iter()
            .map(|record| record.key)
            .collect();
        shown.sort();
        assert_eq!(shown, ["/local.avi", "nfs://nas/bad.avi"]);
    }

    fn temporary_library(name: &str) -> PathBuf {
        let unique = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let path =
            std::env::temp_dir().join(format!("pic-{name}-{}-{unique}.db", std::process::id()));
        crate::db::open(&path).unwrap();
        path
    }

    fn remove_library(path: &Path) {
        for suffix in ["", "-wal", "-shm"] {
            let _ = std::fs::remove_file(format!("{}{suffix}", path.display()));
        }
    }

    #[test]
    fn the_worker_saves_a_report_and_answers_with_its_summary() {
        let library = temporary_library("report-store");
        let recorder = SqliteRecorder::new();
        recorder.record(&library, ReportWrite::Begin(operation(7)));
        recorder.record(
            &library,
            ReportWrite::Files(
                ActivityId(7),
                vec![file("/photos/a.jpg", FileOutcome::Imported, "")],
            ),
        );
        recorder.record(
            &library,
            ReportWrite::Files(
                ActivityId(7),
                vec![file("/photos/b.jpg", FileOutcome::Failed, "bad")],
            ),
        );
        recorder.record(
            &library,
            ReportWrite::Finish(ActivityId(7), "1 photo imported".into()),
        );
        flush();
        assert_eq!(
            recorder.take_saved(),
            [SavedSummary {
                library: library.clone(),
                id: ActivityId(7),
                summary: "1 photo imported".into()
            }]
        );
        assert!(recorder.take_saved().is_empty());
        let db = open(&library).unwrap();
        let header = report_header(&db, ActivityId(7)).unwrap().unwrap();
        assert_eq!((header.completed, header.failed), (1, 1));
        drop(db);
        remove_library(&library);
    }

    #[test]
    fn a_report_whose_files_could_not_be_saved_is_marked_incomplete() {
        let library = temporary_library("report-write-failure");
        open(&library)
            .unwrap()
            .execute_batch(
                "CREATE TRIGGER reject_report_file BEFORE INSERT ON operation_report_files
             BEGIN SELECT RAISE(ABORT, 'simulated report write failure'); END;",
            )
            .unwrap();
        let recorder = SqliteRecorder::new();
        recorder.record(&library, ReportWrite::Begin(operation(8)));
        recorder.record(
            &library,
            ReportWrite::Files(
                ActivityId(8),
                vec![file("/photos/a.jpg", FileOutcome::Imported, "")],
            ),
        );
        recorder.record(
            &library,
            ReportWrite::Finish(ActivityId(8), "1 photo imported".into()),
        );
        flush();
        assert_eq!(recorder.take_saved()[0].summary, INCOMPLETE_FILES);
        let db = open(&library).unwrap();
        assert_eq!(
            load_reports(&db, &library).unwrap()[0].label,
            INCOMPLETE_FILES
        );
        drop(db);
        remove_library(&library);
    }

    #[test]
    fn a_report_that_cannot_be_opened_answers_incomplete_and_no_library_answers_as_given() {
        let recorder = SqliteRecorder::new();
        let missing = std::env::temp_dir().join(format!("pic-missing-{}.db", std::process::id()));
        recorder.record(&missing, ReportWrite::Finish(ActivityId(9), "done".into()));
        recorder.record(
            Path::new(""),
            ReportWrite::Finish(ActivityId(10), "done".into()),
        );
        flush();
        let mut saved = recorder.take_saved();
        saved.sort_by_key(|saved| saved.id);
        assert_eq!(saved[0].summary, INCOMPLETE_REPORT);
        assert_eq!(saved[1].summary, "done");
    }
}
