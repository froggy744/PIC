//! The producer-facing seam of Operation recording.
//!
//! Every producer (scan, previews, card import, export, bulk edits, metadata
//! indexing, photo marks) starts work with [`ActivityState::begin`] and gets
//! an [`Operation`]: a handle bound to one id, one kind and the library that
//! was open when it began. Progress, file outcomes, failures and the final
//! summary go through the handle. `finish` consumes it, so an operation ends
//! exactly once; a handle dropped without finishing records an interrupted
//! summary, never a successful one. Each operation has its own stop state, so
//! stopping one never cancels or un-cancels another.
//!
//! This module holds no GTK objects. The Activity adapter subscribes with
//! [`ActivityState::set_listener`] and reads the state to draw it.

use super::{ActivityId, ActivityManager, FailureKind, FileStep, OperationKind, ReportFile};
use crate::operation_outcome::FileOutcome;
use std::cell::{Cell, Ref, RefCell};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

/// How urgently the adapter should redraw after a change.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ActivityChange {
    /// Counts or labels moved; a throttled redraw is enough.
    Progress,
    /// Rows appeared, disappeared or changed meaning; redraw now.
    Structure,
}

/// One operation's stop state, kept apart from every other operation's.
struct StopControl {
    token: Arc<AtomicBool>,
    stoppable: bool,
    stopping_label: Option<String>,
    action: Option<Rc<dyn Fn()>>,
}

/// The scan job's preparation, before (or between) its operations: shown as
/// one row with an optional status and Stop.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Preparing {
    pub active: bool,
    pub status: Option<String>,
    pub stoppable: bool,
}

/// Activity for the open library: operations, failures, results, and the
/// live stop controls of running operations.
pub(crate) struct ActivityState {
    manager: RefCell<ActivityManager>,
    library: RefCell<PathBuf>,
    controls: RefCell<HashMap<ActivityId, StopControl>>,
    preparing: RefCell<Preparing>,
    preparing_stop: RefCell<Option<Rc<dyn Fn()>>>,
    /// "Make all thumbnails" began in the open library and has not reached
    /// its end: running now, or to be continued.
    thumbnails_unfinished: Cell<bool>,
    listener: RefCell<Option<Rc<dyn Fn(ActivityChange)>>>,
}

impl ActivityState {
    /// Activity that saves reports and failures in each library's database.
    pub fn new() -> Rc<Self> {
        Self::with_recorder(Rc::new(super::report_store::SqliteRecorder::new()))
    }

    /// Activity that keeps its writes in memory.
    #[cfg(test)]
    pub fn in_memory() -> Rc<Self> {
        Self::with_recorder(Rc::new(super::report_store::MemoryRecorder::default()))
    }

    fn with_recorder(recorder: Rc<dyn super::report_store::ReportRecorder>) -> Rc<Self> {
        Rc::new(Self {
            manager: RefCell::new(ActivityManager::new(recorder)),
            library: RefCell::new(PathBuf::new()),
            controls: RefCell::new(HashMap::new()),
            preparing: RefCell::new(Preparing::default()),
            preparing_stop: RefCell::new(None),
            thumbnails_unfinished: Cell::new(false),
            listener: RefCell::new(None),
        })
    }

    /// The adapter's redraw hook. Called after every change, with no borrow
    /// of this state held.
    pub fn set_listener(&self, listener: Rc<dyn Fn(ActivityChange)>) {
        self.listener.replace(Some(listener));
    }

    fn changed(&self, change: ActivityChange) {
        let listener = self.listener.borrow().clone();
        if let Some(listener) = listener {
            listener(change);
        }
    }

    pub(in crate::window) fn manager(&self) -> Ref<'_, ActivityManager> {
        self.manager.borrow()
    }

    /// The library whose activity is shown. Operations keep the library they
    /// began in.
    pub fn library(&self) -> PathBuf {
        self.library.borrow().clone()
    }

    /// Show `library`'s activity. Running operations of the previous library
    /// keep running and keep recording into that library; preparation ends.
    pub fn switch_library(&self, library: PathBuf) {
        let switched = *self.library.borrow() != library;
        self.library.replace(library);
        if switched {
            self.preparing.replace(Preparing::default());
            self.thumbnails_unfinished.set(false);
        }
        self.changed(ActivityChange::Structure);
    }

    /// Add a saved report or failure of the open library, read at open time.
    pub(in crate::window) fn restore(
        &self,
        reports: Vec<super::ActivityResult>,
        failures: Vec<super::FailureRecord>,
    ) {
        {
            let mut manager = self.manager.borrow_mut();
            for report in reports {
                manager.restore_result(report);
            }
            for failure in failures {
                manager.restore(failure);
            }
        }
        self.changed(ActivityChange::Structure);
    }

    /// Start an operation in the open library. `total` is the number of
    /// items, when known.
    pub fn begin(
        self: &Rc<Self>,
        kind: OperationKind,
        label: impl Into<String>,
        total: Option<u64>,
    ) -> Operation {
        let library = self.library();
        let id = {
            let mut manager = self.manager.borrow_mut();
            let id = manager.begin_recorded(library.clone(), kind.clone(), label.into());
            if total.is_some() {
                manager.update(id, 0, total.map(|total| total.max(1)), 0);
            }
            id
        };
        self.controls.borrow_mut().insert(
            id,
            StopControl {
                token: Arc::new(AtomicBool::new(false)),
                stoppable: false,
                stopping_label: None,
                action: None,
            },
        );
        self.preparing.borrow_mut().active = false;
        self.changed(ActivityChange::Structure);
        Operation {
            state: self.clone(),
            id,
            library,
            kind,
            finished: false,
        }
    }

    /// Stop one operation: set its token, run its stop action and show its
    /// stopping label. Other operations are untouched.
    pub fn stop(&self, id: ActivityId) {
        let (action, label) = {
            let mut controls = self.controls.borrow_mut();
            let Some(control) = controls.get_mut(&id) else {
                return;
            };
            if !control.stoppable || control.token.swap(true, Ordering::SeqCst) {
                return;
            }
            (control.action.clone(), control.stopping_label.clone())
        };
        if let Some(label) = label {
            self.manager.borrow_mut().set_label(id, &label);
        }
        if let Some(action) = action {
            action();
        }
        self.changed(ActivityChange::Progress);
    }

    /// Whether `id`'s row offers Stop, and if so whether it can still be
    /// pressed (`false` once stopping).
    pub fn stop_offer(&self, id: ActivityId) -> Option<bool> {
        self.controls
            .borrow()
            .get(&id)
            .filter(|control| control.stoppable)
            .map(|control| !control.token.load(Ordering::SeqCst))
    }

    /// Record a failure that belongs to no running operation (for example a
    /// preview failure before its operation is shown).
    pub fn record_failure(
        &self,
        path: PathBuf,
        reason: String,
        operation: OperationKind,
        kind: FailureKind,
    ) {
        let library = self.library();
        self.manager
            .borrow_mut()
            .fail_recorded(library, path, reason, operation, kind, None);
        self.changed(ActivityChange::Structure);
    }

    /// A failure of `operation` for `path` no longer applies.
    pub fn resolve(&self, path: &Path, operation: OperationKind) {
        let library = self.library();
        self.manager
            .borrow_mut()
            .resolve_recorded(&library, path, operation);
        self.changed(ActivityChange::Progress);
    }

    /// Import and refresh failures for `paths` no longer apply.
    pub fn resolve_photos(&self, paths: &[PathBuf]) {
        let library = self.library();
        self.manager
            .borrow_mut()
            .resolve_photos_recorded(&library, paths);
        self.changed(ActivityChange::Progress);
    }

    /// `step` worked for `path` now: its earlier failures no longer apply.
    pub fn step_worked(&self, path: &Path, step: FileStep) {
        let library = self.library();
        let resolved = self
            .manager
            .borrow_mut()
            .step_worked_recorded(&library, path, step);
        if resolved {
            self.changed(ActivityChange::Progress);
        }
    }

    /// Mark the open library's failures as read.
    pub fn acknowledge(&self) {
        let library = self.library();
        self.manager.borrow_mut().acknowledge_recorded(&library);
        self.changed(ActivityChange::Structure);
    }

    /// Dismiss completed notifications and unresolved failure messages.
    pub fn clear_messages(&self) {
        let library = self.library();
        self.manager.borrow_mut().clear_messages_recorded(&library);
        self.changed(ActivityChange::Structure);
    }

    /// Delete `library`'s saved reports and failure history, if it is still
    /// the open library.
    pub fn clear_history(&self, library: &Path) {
        if *self.library.borrow() != library {
            return;
        }
        self.manager.borrow_mut().clear_history_recorded(library);
        self.changed(ActivityChange::Structure);
    }

    /// Show report summaries the recorder has saved, in every library.
    /// Returns whether a finished report is still being saved, so the
    /// adapter knows to call again.
    pub fn apply_report_results(&self) -> bool {
        let (changed, saving) = {
            let mut manager = self.manager.borrow_mut();
            (manager.apply_saved_reports(), manager.saving_reports())
        };
        if changed {
            self.changed(ActivityChange::Structure);
        }
        saving
    }

    pub fn set_thumbnails_unfinished(&self, unfinished: bool) {
        self.thumbnails_unfinished.set(unfinished);
        self.changed(ActivityChange::Structure);
    }

    /// Whether to offer to continue "Make all thumbnails": not while
    /// thumbnails are being made or a scan prepares.
    pub fn offers_continue(&self) -> bool {
        self.thumbnails_unfinished.get()
            && !self.preparing.borrow().active
            && !self
                .manager
                .borrow()
                .shown_active(&self.library.borrow())
                .iter()
                .any(|operation| operation.kind == OperationKind::ThumbnailGeneration)
    }

    pub fn preparing(&self) -> Preparing {
        self.preparing.borrow().clone()
    }

    /// Show or end the scan job's preparation row. Ending it clears its
    /// status.
    pub fn set_preparing(&self, active: bool) {
        {
            let mut preparing = self.preparing.borrow_mut();
            preparing.active = active;
            if !active {
                preparing.status = None;
            }
        }
        self.changed(ActivityChange::Progress);
    }

    /// The preparation row's text, shown while preparing. Never changes a
    /// finished operation's summary.
    pub fn set_preparing_status(&self, status: &str) {
        self.preparing.borrow_mut().status = Some(status.to_owned());
        self.changed(ActivityChange::Progress);
    }

    pub fn set_preparing_stoppable(&self, stoppable: bool) {
        self.preparing.borrow_mut().stoppable = stoppable;
        self.changed(ActivityChange::Progress);
    }

    /// What Stop on the preparation row does.
    pub fn set_preparing_stop(&self, action: Rc<dyn Fn()>) {
        self.preparing_stop.replace(Some(action));
    }

    pub fn stop_preparing(&self) {
        let action = self.preparing_stop.borrow().clone();
        self.preparing.borrow_mut().stoppable = false;
        if let Some(action) = action {
            action();
        }
        self.changed(ActivityChange::Progress);
    }

    /// End a preparation that started no operation, recording why as a
    /// completed result of `kind` so the outcome is visible and never
    /// overwrites an earlier report.
    pub fn finish_preparing(self: &Rc<Self>, kind: OperationKind, label: &str, summary: &str) {
        self.set_preparing(false);
        self.begin(kind, label, None).finish(summary);
    }

    fn finish_operation(&self, id: ActivityId, summary: &str) {
        self.controls.borrow_mut().remove(&id);
        {
            let mut manager = self.manager.borrow_mut();
            manager.finish_recorded(id, summary);
            // A recorder that saves at once (no library, or in memory)
            // has answered already.
            manager.apply_saved_reports();
        }
        self.changed(ActivityChange::Structure);
    }
}

/// A running operation. Finish it with [`Operation::finish`]; dropping it
/// unfinished records it as interrupted.
#[must_use = "an operation must be finished"]
pub(crate) struct Operation {
    state: Rc<ActivityState>,
    id: ActivityId,
    library: PathBuf,
    kind: OperationKind,
    finished: bool,
}

impl Operation {
    #[cfg(test)]
    pub fn id(&self) -> ActivityId {
        self.id
    }

    /// The library this operation records into.
    pub fn library(&self) -> &Path {
        &self.library
    }

    pub fn kind(&self) -> &OperationKind {
        &self.kind
    }

    /// Offer Stop. Stop sets this operation's token, shows `stopping_label`
    /// if given, then runs `action` if given.
    pub fn set_stop(&self, stopping_label: Option<&str>, action: Option<Rc<dyn Fn()>>) {
        if let Some(control) = self.state.controls.borrow_mut().get_mut(&self.id) {
            control.stoppable = true;
            control.stopping_label = stopping_label.map(str::to_owned);
            control.action = action;
        }
        self.state.changed(ActivityChange::Progress);
    }

    /// Show or hide Stop without changing what it does.
    pub fn set_stoppable(&self, stoppable: bool) {
        if let Some(control) = self.state.controls.borrow_mut().get_mut(&self.id) {
            control.stoppable = stoppable;
        }
        self.state.changed(ActivityChange::Progress);
    }

    /// This operation's own cancellation flag, for its worker thread. Stop
    /// on any other operation never sets it.
    pub fn cancel_token(&self) -> Arc<AtomicBool> {
        self.state
            .controls
            .borrow()
            .get(&self.id)
            .map(|control| control.token.clone())
            .expect("running operation has a stop control")
    }

    pub fn progress(&self, completed: u64, total: Option<u64>, failed: u64) {
        self.state.manager.borrow_mut().update(
            self.id,
            completed,
            total.map(|total| total.max(1)),
            failed,
        );
        self.state.changed(ActivityChange::Progress);
    }

    pub fn set_label(&self, label: &str) {
        self.state.manager.borrow_mut().set_label(self.id, label);
        self.state.changed(ActivityChange::Progress);
    }

    /// One file's outcome. A failed outcome also becomes a failure record,
    /// its kind judged from the reason.
    pub fn file(&self, path: PathBuf, outcome: FileOutcome, reason: String) {
        let failed = self.state.manager.borrow_mut().record_file(
            self.id,
            ReportFile {
                path,
                outcome,
                reason,
            },
        );
        self.state.changed(if failed {
            ActivityChange::Structure
        } else {
            ActivityChange::Progress
        });
    }

    /// Outcomes that are not failures, in one batch.
    pub fn files(&self, files: Vec<ReportFile>) {
        if files.is_empty() {
            return;
        }
        if files.iter().any(|file| file.outcome.is_failed()) {
            for file in files {
                self.file(file.path, file.outcome, file.reason);
            }
            return;
        }
        self.state.manager.borrow().record_files(self.id, files);
        self.state.changed(ActivityChange::Progress);
    }

    /// A failure whose kind the producer knows: a failure record of this
    /// operation's kind and a failed row in its report.
    pub fn fail(&self, path: PathBuf, reason: String, kind: FailureKind) {
        self.state.manager.borrow_mut().fail_recorded(
            self.library.clone(),
            path,
            reason,
            self.kind.clone(),
            kind,
            Some(self.id),
        );
        self.state.changed(ActivityChange::Structure);
    }

    /// End the operation with its summary.
    pub fn finish(mut self, summary: &str) {
        self.finished = true;
        self.state.finish_operation(self.id, summary);
    }

    /// End the operation and show preparation until the scan that continues
    /// its work begins (card import hands its copied photos to a scan).
    pub fn handoff(self, summary: &str) {
        let state = self.state.clone();
        self.finish(summary);
        state.set_preparing(true);
    }

    #[cfg(test)]
    pub(in crate::window) fn snapshot(&self) -> super::ActiveOperation {
        self.state
            .manager()
            .operation(self.id)
            .cloned()
            .expect("running operation")
    }
}

impl Drop for Operation {
    fn drop(&mut self) {
        if self.finished {
            return;
        }
        let label = self
            .state
            .manager
            .borrow()
            .operation(self.id)
            .map(|operation| operation.label.clone())
            .unwrap_or_default();
        self.state.finish_operation(
            self.id,
            &format!("{label} · interrupted before it finished"),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    fn state(library: &str) -> Rc<ActivityState> {
        let state = ActivityState::in_memory();
        state.switch_library(PathBuf::from(library));
        state
    }

    #[test]
    fn stopping_one_operation_leaves_every_other_running_and_uncancelled() {
        // Previously one shared flag: starting a second operation cleared the
        // first one's Stop.
        let state = state("");
        let first = state.begin(OperationKind::Export, "Exporting photos", Some(3));
        let first_token = first.cancel_token();
        first.set_stop(None, None);
        let stopped_scan = Rc::new(Cell::new(false));
        let scan = state.begin(OperationKind::LibraryRefresh, "Refreshing", None);
        let flag = stopped_scan.clone();
        scan.set_stop(
            Some("Stopping refresh…"),
            Some(Rc::new(move || flag.set(true))),
        );

        state.stop(first.id());
        let second = state.begin(OperationKind::Export, "Exporting photos", Some(1));
        second.set_stop(None, None);

        assert!(
            first_token.load(Ordering::SeqCst),
            "a new operation must not undo Stop"
        );
        assert!(!second.cancel_token().load(Ordering::SeqCst));
        assert!(!scan.cancel_token().load(Ordering::SeqCst) && !stopped_scan.get());
        assert_eq!(state.stop_offer(first.id()), Some(false));
        assert_eq!(state.stop_offer(scan.id()), Some(true));
        assert_eq!(state.stop_offer(second.id()), Some(true));

        state.stop(scan.id());
        assert!(stopped_scan.get());
        assert_eq!(scan.snapshot().label, "Stopping refresh…");
        assert!(!second.cancel_token().load(Ordering::SeqCst));
        first.finish("Export stopped");
        second.finish("Export complete — 1 exported");
        scan.finish("Library refresh stopped");
    }

    #[test]
    fn operations_finish_once_with_unique_ids_and_an_unfinished_one_is_never_successful() {
        let state = state("");
        let ids = (0..50)
            .map(|_| {
                let operation = state.begin(OperationKind::Export, "Exporting photos", None);
                let id = operation.id();
                operation.finish("done");
                id
            })
            .collect::<std::collections::HashSet<_>>();
        assert_eq!(ids.len(), 50);

        let dropped = state.begin(OperationKind::Import, "Importing photos", Some(4));
        let id = dropped.id();
        drop(dropped);
        let manager = state.manager();
        assert!(manager.operation(id).is_none());
        let result = manager
            .results(Path::new(""))
            .into_iter()
            .find(|result| result.id == id)
            .unwrap();
        assert_eq!(
            result.label,
            "Importing photos · interrupted before it finished"
        );
    }

    #[test]
    fn an_operation_keeps_its_library_after_a_switch() {
        let state = state("/libraries/one.db");
        let export = state.begin(OperationKind::Export, "Exporting photos", Some(2));
        state.switch_library(PathBuf::from("/libraries/two.db"));
        export.fail(
            "/photos/a.jpg".into(),
            "disk full".into(),
            FailureKind::Processing,
        );
        let id = export.id();
        export.finish("Export failed — 1 failed");

        let manager = state.manager();
        assert!(manager.active(Path::new("/libraries/two.db")).is_empty());
        assert!(manager.failures(Path::new("/libraries/two.db")).is_empty());
        assert_eq!(manager.failures(Path::new("/libraries/one.db")).len(), 1);
        assert_eq!(manager.results(Path::new("/libraries/one.db"))[0].id, id);
        assert_eq!(manager.unread_count(Path::new("/libraries/two.db")), 0);
    }

    #[test]
    fn preparation_that_starts_nothing_records_its_own_result() {
        let state = state("");
        let scan = state.begin(OperationKind::LibraryRefresh, "Refreshing Trips", None);
        let earlier = scan.id();
        scan.finish("Library refresh complete · 3 photos updated");
        state.set_preparing(true);
        state.set_preparing_status("Refreshing Trips…");
        assert_eq!(
            state.preparing().status.as_deref(),
            Some("Refreshing Trips…")
        );

        state.finish_preparing(
            OperationKind::LibraryRefresh,
            "Library refresh",
            "No library folders to refresh",
        );

        let manager = state.manager();
        let results = manager.results(Path::new(""));
        assert_eq!(results[0].label, "No library folders to refresh");
        let earlier = results.iter().find(|result| result.id == earlier).unwrap();
        assert_eq!(earlier.label, "Library refresh complete · 3 photos updated");
        assert!(!state.preparing().active);
    }
}
