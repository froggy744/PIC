//! Scan job: the one scan PIC runs at a time, with the folders waiting
//! behind it (candidate 79).
//!
//! Callers say what happened (an import was asked for, a refresh is ready,
//! Stop, the database is being cleared, the library closes) and [`ScanJob`]
//! decides what becomes of the running scan, the queue and the Activity row.
//! Its fields are private, so no caller can reset a part and forget the rest.
//!
//! A new job gets a new **generation**; events of an older one are dropped
//! by the scan view. Imports share one job: a local import goes before a
//! network import, which pauses at its checkpoint and continues after it.

use std::cell::RefCell;
use std::collections::VecDeque;

use super::activity::ActivityState;
use crate::scanner::ScanControl;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum ScanJobKind {
    Import,
    Refresh,
    FolderRefresh,
    Maintenance,
}

/// Why a refresh is asked for. Only direct user actions and the debounced
/// folder watch may start one; passive UI and filesystem signals are listed
/// so they cannot be mapped onto a scan by accident.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum PhotoScanRequestReason {
    UserFolderRefresh,
    ManualLibraryRefresh,
    #[cfg(test)]
    FilesystemNotification,
    DebouncedWatchRefresh,
    AvailabilityUpdate,
    #[cfg(test)]
    ProgrammaticSidebarSelection,
}

impl PhotoScanRequestReason {
    pub(super) fn scan_kind(self) -> Option<ScanJobKind> {
        match self {
            Self::UserFolderRefresh => Some(ScanJobKind::FolderRefresh),
            Self::ManualLibraryRefresh => Some(ScanJobKind::Refresh),
            // Raw filesystem signals never cross the scan boundary directly.
            // Only the coalesced/debounced watch request may start a targeted scan.
            Self::DebouncedWatchRefresh => Some(ScanJobKind::FolderRefresh),
            #[cfg(test)]
            Self::FilesystemNotification => None,
            Self::AvailabilityUpdate => None,
            #[cfg(test)]
            Self::ProgrammaticSidebarSelection => None,
        }
    }
}

/// A folder waiting for its scan. `resume`: a network import, which
/// continues from its saved checkpoint.
#[derive(Clone, Debug, PartialEq, Eq)]
struct QueuedScan {
    root: String,
    resume: bool,
}

struct ActiveScan {
    /// `None` for preview recovery, which has no folder.
    scan: Option<QueuedScan>,
    control: ScanControl,
    /// Paused for a local import; it waits in the queue to continue.
    yielded: bool,
}

/// What a refresh's prepared folder list led to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum RefreshStart {
    /// Start the next scan.
    Start,
    /// There is nothing to refresh; the job ended.
    Empty,
    /// Stop was pressed while preparing; the job ended.
    Stopped,
    /// The list belongs to an older job, or Stop is still ending this one.
    Ignored,
}

/// How one folder's scan ended, and whether another one follows it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct ScanEnd {
    pub kind: Option<ScanJobKind>,
    /// Photos of this import, or of the whole refresh so far.
    pub imported: usize,
    pub failed: usize,
    pub more: bool,
}

#[derive(Default)]
pub(super) struct ScanJob {
    generation: u64,
    kind: Option<ScanJobKind>,
    queue: VecDeque<QueuedScan>,
    active: Option<ActiveScan>,
    imported_total: usize,
    failed_total: usize,
    stop_requested: bool,
    superseded: &'static str,
}

fn is_network(root: &str) -> bool {
    root.starts_with("nfs://") || root.starts_with("smb://")
}

impl ScanJob {
    pub(super) fn generation(&self) -> u64 {
        self.generation
    }

    pub(super) fn kind(&self) -> Option<ScanJobKind> {
        self.kind
    }

    /// No scan runs, waits or is being prepared.
    pub(super) fn is_idle(&self) -> bool {
        self.kind.is_none()
    }

    pub(super) fn stop_requested(&self) -> bool {
        self.stop_requested
    }

    /// Why the previous generation ended without an event of its own: the
    /// summary of its Activity row.
    pub(super) fn superseded(&self) -> &'static str {
        self.superseded
    }

    /// Whether `root` is being imported or waits for it.
    pub(super) fn has(&self, root: &str) -> bool {
        !self.stopping() && (self.active_root() == Some(root) || self.is_queued(root))
    }

    fn active_root(&self) -> Option<&str> {
        let scan = self.active.as_ref()?.scan.as_ref()?;
        Some(&scan.root)
    }

    /// More folders follow the running one.
    pub(super) fn has_waiting(&self) -> bool {
        !self.queue.is_empty()
    }

    fn is_queued(&self, root: &str) -> bool {
        self.queue.iter().any(|scan| scan.root == root)
    }

    /// Stop was pressed and the job has not ended yet.
    fn stopping(&self) -> bool {
        self.stop_requested
            && self
                .active
                .as_ref()
                .is_none_or(|active| active.control.is_cancelled() && !active.yielded)
    }

    /// Replace whatever runs with a new job. Network imports it held, running
    /// or queued, move into the new job.
    fn begin(&mut self, kind: ScanJobKind) -> u64 {
        crate::thumbnail::resume_priority_generation();
        let mut imports = VecDeque::new();
        if let Some(active) = self.active.take() {
            match active.scan {
                Some(scan) if scan.resume && !active.control.is_cancelled() => {
                    active.control.interrupt();
                    imports.push_back(scan);
                }
                _ => active.control.cancel(),
            }
        }
        imports.extend(self.queue.drain(..).filter(|scan| scan.resume));
        self.queue = imports;
        self.generation = self.generation.wrapping_add(1);
        self.kind = Some(kind);
        self.imported_total = 0;
        self.failed_total = 0;
        self.stop_requested = false;
        self.superseded = if kind == ScanJobKind::Import {
            "Stopped · an import started"
        } else {
            "Stopped · another scan started"
        };
        self.generation
    }

    /// End the job where it stands; it keeps its generation.
    fn end(&mut self) {
        self.active = None;
        self.kind = None;
        self.queue.clear();
    }

    /// End the job so that no event of it is shown any more.
    fn abandon(&mut self, superseded: &'static str) {
        self.end();
        self.generation = self.generation.wrapping_add(1);
        self.stop_requested = true;
        self.superseded = superseded;
    }

    /// Queue the import of `root`. A local folder goes before every network
    /// import: a running one pauses at its checkpoint and continues after the
    /// local folders. An import replaces a refresh, except that a network
    /// import waits for it. Returns false when `root` already waits or, for
    /// a network folder, runs; a local folder that is being scanned is
    /// scanned again, because new photos may have been copied into it.
    pub(super) fn queue_import(&mut self, root: String) -> bool {
        let network = is_network(&root);
        let scan = QueuedScan {
            root,
            resume: network,
        };
        let stopping = self.stopping();
        match self.kind {
            Some(ScanJobKind::Import) if !stopping => {}
            Some(ScanJobKind::Refresh | ScanJobKind::FolderRefresh) if network && !stopping => {}
            _ => {
                self.begin(ScanJobKind::Import);
            }
        }
        if self.is_queued(&scan.root) || (network && self.active_root() == Some(&scan.root)) {
            return false;
        }
        self.stop_requested = false;
        if network {
            self.queue.push_back(scan);
            return true;
        }
        let place = self
            .queue
            .iter()
            .position(|waiting| waiting.resume)
            .unwrap_or(self.queue.len());
        self.queue.insert(place, scan);
        if let Some(active) = self.active.as_mut().filter(|active| !active.yielded) {
            if let Some(paused) = active.scan.clone().filter(|running| running.resume) {
                active.control.interrupt();
                active.yielded = true;
                self.queue.insert(place + 1, paused);
            }
        }
        true
    }

    /// Start a refresh job and return its generation; its folders arrive
    /// with [`Self::refresh_ready`]. `None` when the reason may not scan or
    /// a job runs. A library refresh replaces preview recovery.
    pub(super) fn begin_refresh(&mut self, reason: PhotoScanRequestReason) -> Option<u64> {
        let kind = reason.scan_kind()?;
        let replaces = kind == ScanJobKind::Refresh && self.kind == Some(ScanJobKind::Maintenance);
        (self.is_idle() || replaces).then(|| self.begin(kind))
    }

    /// The refresh's folders, read on a worker.
    pub(super) fn refresh_ready(&mut self, generation: u64, roots: Vec<String>) -> RefreshStart {
        if generation != self.generation || (self.stop_requested && self.active.is_some()) {
            return RefreshStart::Ignored;
        }
        // A network import may have joined the job meanwhile.
        if roots.is_empty() && self.queue.is_empty() && self.active.is_none() {
            self.end();
            return RefreshStart::Empty;
        }
        if self.stop_requested {
            self.end();
            return RefreshStart::Stopped;
        }
        for root in roots.into_iter().rev() {
            if self.active_root() != Some(&root) && !self.is_queued(&root) {
                self.queue.push_front(QueuedScan {
                    root,
                    resume: false,
                });
            }
        }
        RefreshStart::Start
    }

    /// The refresh's folders could not be read. True when that ended the job.
    pub(super) fn refresh_failed(&mut self, generation: u64) -> bool {
        self.refresh_ready(generation, Vec::new()) == RefreshStart::Empty
    }

    /// Scan `root` again after a failure, in the running job or a new one.
    /// False during preview recovery.
    pub(super) fn retry(&mut self, root: String) -> bool {
        if self.kind == Some(ScanJobKind::Maintenance) {
            return false;
        }
        if self.is_idle() {
            self.begin(ScanJobKind::FolderRefresh);
        }
        if !self.is_queued(&root) && self.active_root() != Some(&root) {
            self.queue.push_back(QueuedScan {
                root,
                resume: false,
            });
        }
        true
    }

    /// Start preview recovery, if nothing else runs.
    pub(super) fn begin_maintenance(&mut self) -> Option<(u64, ScanControl)> {
        if !self.is_idle() {
            return None;
        }
        self.generation = self.generation.wrapping_add(1);
        self.kind = Some(ScanJobKind::Maintenance);
        self.queue.clear();
        self.imported_total = 0;
        self.failed_total = 0;
        self.stop_requested = false;
        let control = ScanControl::default();
        self.active = Some(ActiveScan {
            scan: None,
            control: control.clone(),
            yielded: false,
        });
        Some((self.generation, control))
    }

    /// Start the next waiting folder unless one is being scanned. `spawn`
    /// gets the folder, the generation and whether to resume; when it cannot
    /// start the scan the job ends.
    pub(super) fn start_next(
        &mut self,
        spawn: impl FnOnce(&str, u64, bool) -> Option<ScanControl>,
    ) {
        if self.active.is_some() {
            return;
        }
        let Some(scan) = self.queue.pop_front() else {
            return;
        };
        match spawn(&scan.root, self.generation, scan.resume) {
            Some(control) => {
                self.active = Some(ActiveScan {
                    scan: Some(scan),
                    control,
                    yielded: false,
                })
            }
            None => self.end(),
        }
    }

    /// The running folder is done.
    pub(super) fn finished(&mut self, imported: usize, failed: usize) -> ScanEnd {
        // A network import that finished before its pause took hold.
        if let Some(scan) = self
            .active
            .take()
            .filter(|active| active.yielded)
            .and_then(|active| active.scan)
        {
            self.queue.retain(|waiting| *waiting != scan);
        }
        self.folder_ended(imported, failed, !self.stop_requested)
    }

    /// The running folder stopped early: the job ends, or the import it
    /// paused for starts.
    pub(super) fn cancelled(&mut self, imported: usize) -> ScanEnd {
        let yielded = self.active.take().is_some_and(|active| active.yielded);
        self.folder_ended(imported, 0, yielded && !self.stop_requested)
    }

    fn folder_ended(&mut self, imported: usize, failed: usize, go_on: bool) -> ScanEnd {
        self.imported_total += imported;
        self.failed_total += failed;
        let end = ScanEnd {
            kind: self.kind,
            imported: self.imported_total,
            failed: self.failed_total,
            more: go_on && !self.queue.is_empty(),
        };
        if !end.more {
            self.end();
        } else if self.kind == Some(ScanJobKind::Import) {
            // Each import reports its own photos; a refresh is one job.
            self.imported_total = 0;
            self.failed_total = 0;
        }
        end
    }

    /// Stop the whole job: the queue is dropped at once, the running scan
    /// ends with its own event. Returns the folders whose network import is
    /// to be saved as paused.
    #[must_use = "save these network imports as paused"]
    pub(super) fn stop(&mut self) -> Vec<String> {
        self.stop_requested = true;
        if let Some(active) = self.active.as_mut() {
            active.control.cancel();
            active.yielded = false;
        }
        self.take_roots()
    }

    /// Stop on the previews' own row: the scan goes on without progress.
    pub(super) fn previews_stopped(&mut self) {
        self.stop_requested = true;
    }

    /// The library closes: stop as Stop does, and show nothing more.
    #[must_use = "save these network imports as paused"]
    pub(super) fn leave_library(&mut self) -> Vec<String> {
        let roots = self.stop();
        self.abandon("Stopped on library switch");
        roots
    }

    /// PIC closes: the running scan stops and may continue next time.
    pub(super) fn interrupt(&self) {
        if let Some(active) = &self.active {
            active.control.interrupt();
        }
    }

    fn take_roots(&mut self) -> Vec<String> {
        let mut roots: Vec<String> = self.active_root().map(str::to_owned).into_iter().collect();
        roots.extend(self.queue.drain(..).map(|scan| scan.root));
        roots
    }
}

/// The database is about to be cleared: end the scan job and the preparation
/// shown for it. The scan timer ends its Activity row.
pub(super) fn stop_for_cleared_database(job: &RefCell<ScanJob>, activity: &ActivityState) {
    {
        let mut job = job.borrow_mut();
        job.interrupt();
        job.abandon("Stopped · database cleared");
    }
    activity.set_preparing(false);
    activity.set_preparing_stoppable(false);
}

/// Ways for the scan view's tests to set up a job.
#[cfg(test)]
impl ScanJob {
    /// A running job of generation 7 with these folders waiting.
    pub(super) fn running(kind: ScanJobKind, waiting: &[&str]) -> Self {
        Self {
            generation: 7,
            kind: Some(kind),
            queue: waiting
                .iter()
                .map(|root| QueuedScan {
                    root: (*root).to_owned(),
                    resume: is_network(root),
                })
                .collect(),
            ..Self::default()
        }
    }

    pub(super) fn set_generation(&mut self, generation: u64) {
        self.generation = generation;
    }

    pub(super) fn set_totals(&mut self, imported: usize, failed: usize) {
        (self.imported_total, self.failed_total) = (imported, failed);
    }

    pub(super) fn totals(&self) -> (usize, usize) {
        (self.imported_total, self.failed_total)
    }

    pub(super) fn waiting(&self) -> Vec<&str> {
        self.queue.iter().map(|scan| scan.root.as_str()).collect()
    }

    pub(super) fn clear_queue(&mut self) {
        self.queue.clear();
    }

    /// Start the next folder as the window does; returns its root, whether
    /// it resumes, and its control.
    pub(super) fn start(&mut self) -> Option<(String, bool, ScanControl)> {
        let mut started = None;
        self.start_next(|root, _, resume| {
            let control = ScanControl::default();
            started = Some((root.to_owned(), resume, control.clone()));
            Some(control)
        });
        started
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const NAS: &str = "smb://nas/first";
    const NAS2: &str = "nfs://nas/second";

    fn importing(root: &str) -> (ScanJob, ScanControl) {
        let mut job = ScanJob::default();
        assert!(job.queue_import(root.into()));
        let (started, _, control) = job.start().unwrap();
        assert_eq!(started, root);
        (job, control)
    }

    fn next(job: &mut ScanJob) -> Option<(String, bool)> {
        job.start().map(|(root, resume, _)| (root, resume))
    }

    #[test]
    fn a_local_import_goes_first_and_the_network_imports_continue_after_it() {
        let (mut job, nas) = importing(NAS);
        assert!(job.queue_import(NAS2.into()));
        assert!(job.queue_import("/card".into()));
        assert!(job.queue_import("/photos".into()));
        assert!(nas.is_cancelled() && nas.should_resume());
        assert!(next(&mut job).is_none(), "the network scan ends first");

        assert!(job.cancelled(12).more);
        assert_eq!(next(&mut job), Some(("/card".into(), false)));
        let card = job.finished(5, 0);
        assert_eq!((card.imported, card.more), (5, true), "its own photos only");
        assert_eq!(next(&mut job), Some(("/photos".into(), false)));
        assert!(job.finished(1, 0).more);
        assert_eq!(next(&mut job), Some((NAS.into(), true)));
        assert!(job.finished(20, 0).more);
        assert_eq!(next(&mut job), Some((NAS2.into(), true)));
        assert!(!job.finished(3, 0).more);
        assert!(job.is_idle());
    }

    #[test]
    fn a_second_local_import_waits_for_the_first() {
        let (mut job, first) = importing("/a");
        assert!(job.queue_import("/b".into()));
        assert!(!first.is_cancelled());
        assert!(!job.queue_import("/b".into()), "already waiting");
        assert!(job.queue_import("/a".into()), "new files may be in it");
        assert_eq!(job.waiting(), ["/b", "/a"]);
    }

    #[test]
    fn a_network_import_that_finishes_before_its_pause_does_not_run_again() {
        let (mut job, _nas) = importing(NAS);
        assert!(job.queue_import("/photos".into()));
        assert!(job.finished(9, 0).more);
        assert_eq!(next(&mut job), Some(("/photos".into(), false)));
        assert!(!job.finished(1, 0).more);
    }

    #[test]
    fn stop_ends_a_paused_import_too() {
        let (mut job, nas) = importing(NAS);
        assert!(job.queue_import("/photos".into()));
        assert_eq!(job.stop(), [NAS, "/photos", NAS]);
        assert!(nas.is_cancelled() && !nas.should_resume());
        assert!(!job.cancelled(4).more);
        assert!(job.is_idle());
    }

    #[test]
    fn an_import_after_stop_starts_a_new_job() {
        let (mut job, _nas) = importing(NAS);
        let _ = job.stop();
        let generation = job.generation();
        assert!(!job.has(NAS));
        assert!(job.queue_import(NAS.into()));
        assert_ne!(job.generation(), generation);
        assert!(!job.stop_requested());
        assert_eq!(next(&mut job), Some((NAS.into(), true)));
    }

    #[test]
    fn stopping_previews_does_not_stop_the_import_behind_them() {
        let (mut job, nas) = importing(NAS);
        job.previews_stopped();
        assert!(job.queue_import("/photos".into()));
        assert!(nas.should_resume());
        assert!(job.cancelled(0).more);
    }

    #[test]
    fn a_local_import_replaces_a_refresh_but_keeps_network_imports_queued_in_it() {
        let mut job = ScanJob::default();
        let generation = job
            .begin_refresh(PhotoScanRequestReason::ManualLibraryRefresh)
            .unwrap();
        assert!(job.queue_import(NAS.into()), "joins the refresh");
        assert_eq!(
            job.refresh_ready(generation, vec!["/a".into(), "/b".into()]),
            RefreshStart::Start
        );
        assert_eq!(job.waiting(), ["/a", "/b", NAS]);
        let (_, _, refresh) = job.start().unwrap();

        assert!(job.queue_import("/photos".into()));
        assert!(refresh.is_cancelled());
        assert_ne!(job.generation(), generation);
        assert_eq!(job.superseded(), "Stopped · an import started");
        assert_eq!(job.kind(), Some(ScanJobKind::Import));
        assert_eq!(job.waiting(), ["/photos", NAS]);
    }

    #[test]
    fn adding_another_network_folder_preserves_the_active_import() {
        let (mut job, nas) = importing(NAS);
        let generation = job.generation();
        assert!(job.queue_import(NAS2.into()));
        assert!(!nas.is_cancelled());
        assert_eq!(job.generation(), generation);
        assert!(!job.queue_import(NAS2.into()));
        assert!(!job.queue_import(NAS.into()));
        assert_eq!(job.waiting(), [NAS2]);
    }

    #[test]
    fn only_a_library_refresh_replaces_preview_recovery() {
        let mut job = ScanJob::default();
        let (generation, recovery) = job.begin_maintenance().unwrap();
        assert!(job.begin_maintenance().is_none());
        assert!(job
            .begin_refresh(PhotoScanRequestReason::UserFolderRefresh)
            .is_none());
        assert!(!job.retry("/a".into()));
        assert!(!recovery.is_cancelled());
        let refresh = job.begin_refresh(PhotoScanRequestReason::ManualLibraryRefresh);
        assert!(refresh.is_some_and(|new| new != generation));
        assert!(recovery.is_cancelled());
    }

    #[test]
    fn only_user_and_watch_requests_start_a_refresh() {
        for (reason, kind) in [
            (PhotoScanRequestReason::FilesystemNotification, None),
            (PhotoScanRequestReason::AvailabilityUpdate, None),
            (PhotoScanRequestReason::ProgrammaticSidebarSelection, None),
            (
                PhotoScanRequestReason::DebouncedWatchRefresh,
                Some(ScanJobKind::FolderRefresh),
            ),
            (
                PhotoScanRequestReason::UserFolderRefresh,
                Some(ScanJobKind::FolderRefresh),
            ),
            (
                PhotoScanRequestReason::ManualLibraryRefresh,
                Some(ScanJobKind::Refresh),
            ),
        ] {
            let mut job = ScanJob::default();
            assert_eq!(job.begin_refresh(reason).is_some(), kind.is_some());
            assert_eq!(job.kind(), kind, "{reason:?}");
            assert_eq!(job.generation(), u64::from(kind.is_some()));
        }
    }

    #[test]
    fn a_prepared_refresh_starts_ends_or_is_ignored() {
        let prepared = |stop: bool, roots: &[&str]| {
            let mut job = ScanJob::default();
            let generation = job
                .begin_refresh(PhotoScanRequestReason::ManualLibraryRefresh)
                .unwrap();
            if stop {
                let _ = job.stop();
            }
            let roots: Vec<String> = roots.iter().map(|root| (*root).to_owned()).collect();
            assert_eq!(
                job.refresh_ready(generation + 1, roots.clone()),
                RefreshStart::Ignored
            );
            (job.refresh_ready(generation, roots), job.is_idle())
        };
        assert_eq!(prepared(false, &["/a"]), (RefreshStart::Start, false));
        assert_eq!(prepared(false, &[]), (RefreshStart::Empty, true));
        assert_eq!(prepared(true, &["/a"]), (RefreshStart::Stopped, true));
    }

    #[test]
    fn leaving_the_library_stops_its_imports_for_good() {
        let (mut job, nas) = importing(NAS);
        assert!(job.queue_import(NAS2.into()));
        let generation = job.generation();
        assert_eq!(job.leave_library(), [NAS, NAS2]);
        assert!(nas.is_cancelled() && !nas.should_resume());
        assert!(job.is_idle() && job.waiting().is_empty());
        assert_ne!(job.generation(), generation);
    }

    #[test]
    fn a_scan_that_cannot_start_ends_the_job() {
        let mut job = ScanJob::default();
        assert!(job.queue_import("/a".into()));
        assert!(job.queue_import("/b".into()));
        job.start_next(|_, _, _| None);
        assert!(job.is_idle() && job.waiting().is_empty());
    }

    #[test]
    fn clearing_the_database_ends_the_scan_and_its_preparation() {
        let activity = ActivityState::in_memory();
        let (job, nas) = importing(NAS);
        let generation = job.generation();
        let job = RefCell::new(job);
        activity.set_preparing(true);
        stop_for_cleared_database(&job, &activity);
        assert!(nas.is_cancelled());
        assert!(!activity.preparing().active);
        let job = job.borrow();
        assert!(job.is_idle());
        assert_ne!(job.generation(), generation);
        assert_eq!(job.superseded(), "Stopped · database cleared");
    }
}
