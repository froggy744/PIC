//! Typed, library-scoped state for background activity and its durable results.
//!
//! This model and recorder are the shared seam for scan, thumbnail and batch
//! operations. GTK stays in its adapter; database writes are queued here.

use crate::operation_outcome::FileOutcome;
use std::rc::Rc;

mod operation;
mod report_store;
mod view;
pub(crate) use operation::{ActivityChange, ActivityState, Operation};
#[cfg(test)]
pub(super) use report_store::flush as flush_report_writes;
pub(crate) use report_store::shutdown as shutdown_persistence;
pub(super) use report_store::{
    corrupt_paths, for_each_file, load_failures, load_reports, open as open_reports, report_header,
    FileQuery, ReportHeader,
};
use report_store::{ReportRecorder, ReportWrite};
pub(super) use view::{
    ActivityIndicator, ActivityMode, ActivityRow, ActivityView, ClearScope, FooterButton,
};

const MAX_RESOLVED_HISTORY: usize = 500;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ReportFile {
    pub path: PathBuf,
    pub outcome: FileOutcome,
    pub reason: String,
}

use std::collections::{BTreeMap, HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) struct ActivityId(pub u64);

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum OperationKind {
    LibraryRefresh,
    Import,
    ThumbnailGeneration,
    Export,
    /// Rendering photos for the print dialog.
    Print,
    MetadataIndex,
    /// Copying photos from a card or camera before they are scanned.
    CardImport,
    /// Pasting, resetting or applying edits to many photos.
    EditBatch,
    /// Setting ratings or favourites.
    PhotoMarks,
    Other(String),
}

/// The two steps of taking a file into the library, as a scan names them in
/// front of a failure's reason.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum FileStep {
    Details,
    Thumbnail,
}

impl OperationKind {
    /// Whether this work is about one library. An export only writes files
    /// to a folder, so it stays in view (with its Stop) whichever library is
    /// open; its result and report still go to the library it began in.
    pub fn belongs_to_library(&self) -> bool {
        !matches!(self, Self::Export)
    }

    pub fn key(&self) -> String {
        match self {
            Self::LibraryRefresh => "refresh".into(),
            Self::Import => "import".into(),
            Self::ThumbnailGeneration => "thumbnail".into(),
            Self::Export => "export".into(),
            Self::Print => "print".into(),
            Self::MetadataIndex => "metadata".into(),
            Self::CardImport => "card-import".into(),
            Self::EditBatch => "edit-batch".into(),
            Self::PhotoMarks => "photo-marks".into(),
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
            "print" => Self::Print,
            "metadata" => Self::MetadataIndex,
            "card-import" => Self::CardImport,
            "edit-batch" => Self::EditBatch,
            "photo-marks" => Self::PhotoMarks,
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
    } else if lower.contains("no such file")
        || lower.contains("not found")
        || lower.contains("missing")
    {
        FailureKind::Missing
    } else if lower.contains("corrupt")
        || lower.contains("decode")
        || lower.contains("invalid image")
        || lower.contains("bad data")
    {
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

/// One library's notifications: its failures, the results not yet cleared,
/// and its report history.
#[derive(Default)]
struct LibraryActivity {
    failures: BTreeMap<String, FailureRecord>,
    results: VecDeque<ActivityResult>,
    report_history: VecDeque<ActivityResult>,
}

impl LibraryActivity {
    fn push_result(&mut self, result: ActivityResult) {
        self.results.push_front(result.clone());
        self.report_history.push_front(result);
        self.results.truncate(12);
    }

    fn set_result_label(&mut self, id: ActivityId, label: &str) {
        for result in self
            .results
            .iter_mut()
            .chain(self.report_history.iter_mut())
        {
            if result.id == id {
                result.label = label.to_owned();
            }
        }
    }

    fn resolve(&mut self, key: &str) -> bool {
        let Some(record) = self.failures.get_mut(key) else {
            return false;
        };
        record.resolved = true;
        record.unread = false;
        self.trim_resolved_history();
        true
    }

    fn trim_resolved_history(&mut self) {
        let mut resolved = self
            .failures
            .values()
            .filter(|record| record.resolved)
            .map(|record| (record.timestamp, record.key.clone()))
            .collect::<Vec<_>>();
        resolved.sort_by(|left, right| right.cmp(left));
        for (_, key) in resolved.into_iter().skip(MAX_RESOLVED_HISTORY) {
            self.failures.remove(&key);
        }
    }
}

/// Running operations of every library, and each library's notifications.
/// An operation keeps the library it began in; its failures and result go
/// to that library's state.
pub(super) struct ActivityManager {
    recorder: Rc<dyn ReportRecorder>,
    /// Finished operations whose report the recorder has not answered yet.
    saving: std::collections::BTreeSet<ActivityId>,
    next_id: u64,
    active: BTreeMap<ActivityId, ActiveOperation>,
    libraries: HashMap<PathBuf, LibraryActivity>,
}

impl ActivityManager {
    fn new(recorder: Rc<dyn ReportRecorder>) -> Self {
        Self {
            recorder,
            saving: Default::default(),
            next_id: 0,
            active: BTreeMap::new(),
            libraries: HashMap::new(),
        }
    }

    fn library(&self, library: &Path) -> Option<&LibraryActivity> {
        self.libraries.get(library)
    }

    fn library_mut(&mut self, library: &Path) -> &mut LibraryActivity {
        self.libraries.entry(library.to_path_buf()).or_default()
    }

    fn restore(&mut self, record: FailureRecord) {
        let library = self.library_mut(&record.library.clone());
        library.failures.insert(record.key.clone(), record);
        library.trim_resolved_history();
    }

    fn restore_result(&mut self, result: ActivityResult) {
        let library = self.library_mut(&result.library.clone());
        if !library.report_history.iter().any(|old| old.id == result.id) {
            if !result.dismissed {
                library.results.push_back(result.clone());
            }
            library.report_history.push_back(result);
        }
    }

    fn begin(&mut self, library: PathBuf, kind: OperationKind, label: String) -> ActivityId {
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

    fn update(&mut self, id: ActivityId, completed: u64, total: Option<u64>, failed: u64) {
        if let Some(op) = self.active.get_mut(&id) {
            op.completed = op.completed.max(completed);
            op.total = total;
            op.failed = failed;
        }
    }

    fn set_label(&mut self, id: ActivityId, label: &str) {
        if let Some(operation) = self.active.get_mut(&id) {
            operation.label = label.to_owned();
        }
    }

    #[cfg(test)]
    fn finish(&mut self, id: ActivityId) -> Option<ActiveOperation> {
        self.finish_with_summary(id, "done")
    }

    fn finish_with_summary(&mut self, id: ActivityId, summary: &str) -> Option<ActiveOperation> {
        let operation = self.active.remove(&id)?;
        self.library_mut(&operation.library)
            .push_result(ActivityResult {
                id,
                library: operation.library.clone(),
                label: summary.to_owned(),
                finished_at: now(),
                dismissed: false,
            });
        Some(operation)
    }

    fn clear_messages(&mut self, library: &Path) {
        let library = self.library_mut(library);
        library.results.clear();
        for item in &mut library.report_history {
            item.dismissed = true;
        }
        library.failures.retain(|_, record| record.resolved);
    }

    fn clear_history(&mut self, library: &Path) {
        self.libraries.remove(library);
    }

    pub fn results(&self, library: &Path) -> Vec<&ActivityResult> {
        self.library(library)
            .map_or_else(Vec::new, |library| library.results.iter().collect())
    }

    pub fn report_history(&self, library: &Path) -> Vec<&ActivityResult> {
        self.library(library)
            .map_or_else(Vec::new, |library| library.report_history.iter().collect())
    }

    fn fail(
        &mut self,
        library: PathBuf,
        path: PathBuf,
        reason: String,
        operation: OperationKind,
        kind: FailureKind,
    ) -> &FailureRecord {
        let key = failure_key(&library, &path, &operation);
        let state = self.library_mut(&library);
        {
            let record = state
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
        state.trim_resolved_history();
        state.failures.get(&key).expect("inserted failure record")
    }

    /// Resolve one failure of `library`; false if it holds none with `key`.
    fn resolve(&mut self, library: &Path, key: &str) -> bool {
        self.libraries
            .get_mut(library)
            .is_some_and(|library| library.resolve(key))
    }

    fn acknowledge(&mut self, library: &Path) {
        if let Some(library) = self.libraries.get_mut(library) {
            for record in library
                .failures
                .values_mut()
                .filter(|record| !record.resolved)
            {
                record.unread = false;
            }
        }
    }

    pub fn unread_count(&self, library: &Path) -> usize {
        self.library(library).map_or(0, |library| {
            library
                .failures
                .values()
                .filter(|record| record.unread && !record.resolved)
                .count()
        })
    }

    #[cfg(test)]
    pub fn active(&self, library: &Path) -> Vec<&ActiveOperation> {
        self.active
            .values()
            .filter(|op| op.library == library)
            .collect()
    }

    /// What Activity shows as running while `library` is open: its own
    /// operations, and running work that belongs to no library.
    pub fn shown_active(&self, library: &Path) -> Vec<&ActiveOperation> {
        self.active
            .values()
            .filter(|op| op.library == library || !op.kind.belongs_to_library())
            .collect()
    }

    pub fn operation(&self, id: ActivityId) -> Option<&ActiveOperation> {
        self.active.get(&id)
    }

    pub fn failures(&self, library: &Path) -> Vec<&FailureRecord> {
        self.library(library)
            .map_or_else(Vec::new, |library| library.failures.values().collect())
    }
}

// Keep each state transition and its durable write on the same recording seam.
impl ActivityManager {
    fn begin_recorded(
        &mut self,
        library: PathBuf,
        kind: OperationKind,
        label: String,
    ) -> ActivityId {
        let id = self.begin(library.clone(), kind, label);
        if let Some(operation) = self.operation(id) {
            self.recorder
                .record(&library, ReportWrite::Begin(operation.clone()));
        }
        id
    }

    /// Finish with `summary`. The result says "Saving report…" until the
    /// recorder answers with the summary as saved (see
    /// [`Self::apply_saved_reports`]).
    fn finish_recorded(&mut self, id: ActivityId, summary: &str) -> Option<ActiveOperation> {
        let operation = self.finish_with_summary(id, "Saving report…")?;
        self.saving.insert(id);
        self.recorder.record(
            &operation.library,
            ReportWrite::Finish(id, summary.to_owned()),
        );
        Some(operation)
    }

    /// Show the summaries the recorder has saved. Returns whether any
    /// result changed.
    fn apply_saved_reports(&mut self) -> bool {
        let saved = self.recorder.take_saved();
        for report in &saved {
            self.saving.remove(&report.id);
            if let Some(library) = self.libraries.get_mut(&report.library) {
                library.set_result_label(report.id, &report.summary);
            }
        }
        !saved.is_empty()
    }

    /// A finished report is still being saved.
    pub fn saving_reports(&self) -> bool {
        !self.saving.is_empty()
    }

    fn record_files(&self, id: ActivityId, files: Vec<ReportFile>) {
        if let Some(operation) = self.operation(id) {
            if !files.is_empty() {
                self.recorder
                    .record(&operation.library, ReportWrite::Files(id, files));
            }
        }
    }

    fn record_file(&mut self, id: ActivityId, file: ReportFile) -> bool {
        let Some(operation) = self.operation(id).cloned() else {
            return false;
        };
        let failed = file.outcome.is_failed();
        if failed {
            let record = self
                .fail(
                    operation.library.clone(),
                    file.path.clone(),
                    file.reason.clone(),
                    operation.kind,
                    failure_kind_for_reason(&file.reason),
                )
                .clone();
            self.recorder
                .record(&operation.library, ReportWrite::SaveFailures(vec![record]));
        }
        self.recorder
            .record(&operation.library, ReportWrite::Files(id, vec![file]));
        failed
    }

    fn fail_recorded(
        &mut self,
        library: PathBuf,
        path: PathBuf,
        reason: String,
        operation: OperationKind,
        kind: FailureKind,
        report_id: Option<ActivityId>,
    ) {
        let record = self
            .fail(
                library.clone(),
                path.clone(),
                reason.clone(),
                operation,
                kind,
            )
            .clone();
        self.recorder
            .record(&library, ReportWrite::SaveFailures(vec![record]));
        if let Some(id) = report_id {
            self.record_files(
                id,
                vec![ReportFile {
                    path,
                    outcome: FileOutcome::Failed,
                    reason,
                }],
            );
        }
    }

    fn resolve_recorded(
        &mut self,
        library: &std::path::Path,
        path: &std::path::Path,
        operation: OperationKind,
    ) {
        let key = failure_key(library, path, &operation);
        self.resolve(library, &key);
        self.recorder.record(library, ReportWrite::Resolve(key));
    }

    fn resolve_photos_recorded(&mut self, library: &std::path::Path, paths: &[PathBuf]) {
        if paths.is_empty() {
            return;
        }
        for path in paths {
            for operation in [OperationKind::Import, OperationKind::LibraryRefresh] {
                self.resolve(library, &failure_key(library, path, &operation));
            }
        }
        self.recorder
            .record(library, ReportWrite::ResolvePhotos(paths.to_vec()));
    }

    fn step_worked_recorded(
        &mut self,
        library: &std::path::Path,
        path: &std::path::Path,
        step: FileStep,
    ) -> bool {
        let prefix = match step {
            FileStep::Details => "metadata: ",
            FileStep::Thumbnail => "thumbnail: ",
        };
        let mut any = false;
        for operation in [
            OperationKind::Import,
            OperationKind::LibraryRefresh,
            OperationKind::ThumbnailGeneration,
        ] {
            // A failed preview names no step: it is about the thumbnail.
            let whole =
                step == FileStep::Thumbnail && operation == OperationKind::ThumbnailGeneration;
            let key = failure_key(library, path, &operation);
            let open = self
                .library(library)
                .and_then(|library| library.failures.get(&key))
                .is_some_and(|record| {
                    !record.resolved && (whole || record.reason.starts_with(prefix))
                });
            // Most files have none: nothing is written for those.
            if open {
                self.resolve(library, &key);
                self.recorder.record(library, ReportWrite::Resolve(key));
                any = true;
            }
        }
        any
    }

    fn acknowledge_recorded(&mut self, library: &std::path::Path) {
        self.acknowledge(library);
        self.recorder.record(library, ReportWrite::Acknowledge);
    }

    fn clear_messages_recorded(&mut self, library: &std::path::Path) {
        self.clear_messages(library);
        self.recorder.record(library, ReportWrite::DismissReports);
        self.recorder
            .record(library, ReportWrite::ClearNotifications);
    }

    fn clear_history_recorded(&mut self, library: &std::path::Path) {
        self.clear_history(library);
        self.recorder.record(library, ReportWrite::ClearHistory);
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

#[cfg(test)]
mod tests {
    use super::report_store::MemoryRecorder;
    use super::*;

    fn manager() -> (ActivityManager, Rc<MemoryRecorder>) {
        let recorder = Rc::new(MemoryRecorder::default());
        (ActivityManager::new(recorder.clone()), recorder)
    }

    #[test]
    fn a_finished_report_says_saving_until_the_recorder_answers() {
        let (mut manager, recorder) = manager();
        let library = PathBuf::from("/catalog/one.db");
        let id = manager.begin_recorded(
            library.clone(),
            OperationKind::Import,
            "Import photos".into(),
        );
        assert!(manager.record_file(
            id,
            ReportFile {
                path: "/photos/b.jpg".into(),
                outcome: FileOutcome::Failed,
                reason: "bad data".into(),
            }
        ));
        manager.finish_recorded(id, "1 photo imported").unwrap();
        assert_eq!(manager.results(&library)[0].label, "Saving report…");
        assert!(manager.saving_reports());
        assert!(manager.apply_saved_reports());
        assert_eq!(manager.results(&library)[0].label, "1 photo imported");
        assert_eq!(
            manager.report_history(&library)[0].label,
            "1 photo imported"
        );
        assert!(!manager.saving_reports() && !manager.apply_saved_reports());
        let writes = recorder
            .writes
            .borrow()
            .iter()
            .map(|(path, write)| {
                assert_eq!(path, &library);
                std::mem::discriminant(write)
            })
            .collect::<Vec<_>>();
        assert_eq!(
            writes,
            [
                std::mem::discriminant(&ReportWrite::Begin(manager_operation(id))),
                std::mem::discriminant(&ReportWrite::SaveFailures(Vec::new())),
                std::mem::discriminant(&ReportWrite::Files(id, Vec::new())),
                std::mem::discriminant(&ReportWrite::Finish(id, String::new())),
            ]
        );
    }

    fn manager_operation(id: ActivityId) -> ActiveOperation {
        ActiveOperation {
            id,
            library: PathBuf::new(),
            kind: OperationKind::Import,
            label: String::new(),
            started_at: 0,
            completed: 0,
            total: None,
            failed: 0,
        }
    }

    #[test]
    fn clearing_messages_keeps_reports_in_history_and_records_both_dismissals() {
        let (mut manager, recorder) = manager();
        let library = PathBuf::from("/catalog/one.db");
        let id = manager.begin_recorded(library.clone(), OperationKind::Import, "Import".into());
        manager.finish_recorded(id, "done").unwrap();
        manager.apply_saved_reports();
        recorder.writes.borrow_mut().clear();
        manager.clear_messages_recorded(&library);
        assert!(manager.results(&library).is_empty());
        assert!(manager.report_history(&library)[0].dismissed);
        assert_eq!(
            recorder
                .writes
                .borrow()
                .iter()
                .map(|(_, write)| write.clone())
                .collect::<Vec<_>>(),
            [ReportWrite::DismissReports, ReportWrite::ClearNotifications]
        );

        // A dismissed report restored at library open stays in history only.
        let (mut reopened, _) = super::tests::manager();
        reopened.restore_result(manager.report_history(&library)[0].clone());
        assert!(reopened.results(&library).is_empty());
        assert_eq!(reopened.report_history(&library)[0].id, id);
    }

    #[test]
    fn failures_deduplicate_acknowledge_and_resolve_without_erasing_history() {
        let lib = PathBuf::from("/library/a.db");
        let path = PathBuf::from("/photos/broken.jpg");
        let (mut manager, _) = manager();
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
        assert!(manager.resolve(&lib, &first));
        assert!(!manager.resolve(std::path::Path::new("/library/b.db"), &first));
        assert!(manager.failures(&lib)[0].resolved);
    }

    #[test]
    fn a_step_that_works_resolves_only_its_own_failures() {
        let (mut manager, _) = manager();
        let lib = PathBuf::from("/catalog/one.db");
        for (file, operation, reason) in [
            (
                "/a.avi",
                OperationKind::LibraryRefresh,
                "thumbnail: no picture",
            ),
            ("/a.avi", OperationKind::ThumbnailGeneration, "no picture"),
            ("/b.avi", OperationKind::Import, "metadata: no length"),
        ] {
            manager.fail(
                lib.clone(),
                file.into(),
                reason.into(),
                operation,
                FailureKind::Processing,
            );
        }
        let open = |manager: &ActivityManager| {
            let mut open: Vec<_> = manager
                .failures(&lib)
                .iter()
                .filter(|record| !record.resolved)
                .map(|record| record.reason.clone())
                .collect();
            open.sort();
            open
        };
        for file in ["/a.avi", "/b.avi"] {
            manager.step_worked_recorded(&lib, file.as_ref(), FileStep::Thumbnail);
        }
        assert_eq!(open(&manager), ["metadata: no length"]);
        manager.step_worked_recorded(&lib, "/b.avi".as_ref(), FileStep::Details);
        assert!(open(&manager).is_empty());
    }

    #[test]
    fn each_library_keeps_its_own_recent_results_and_clearing_one_leaves_the_other() {
        let (mut manager, _) = manager();
        let (one, two) = (
            PathBuf::from("/catalog/one.db"),
            PathBuf::from("/catalog/two.db"),
        );
        let kept = manager.begin(one.clone(), OperationKind::Import, "Import".into());
        manager.finish(kept);
        manager.fail(
            one.clone(),
            "/photos/a.jpg".into(),
            "bad".into(),
            OperationKind::Import,
            FailureKind::Corrupt,
        );
        for _ in 0..20 {
            let id = manager.begin(two.clone(), OperationKind::Export, "Export".into());
            manager.finish(id);
        }
        assert_eq!(manager.results(&one)[0].id, kept);
        assert_eq!(manager.results(&two).len(), 12);
        assert_eq!(manager.report_history(&two).len(), 20);
        manager.clear_history(&two);
        assert!(manager.report_history(&two).is_empty());
        assert_eq!(
            (manager.results(&one).len(), manager.unread_count(&one)),
            (1, 1)
        );
    }

    #[test]
    fn concurrent_operations_and_libraries_are_isolated() {
        let (mut manager, _) = manager();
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
}
