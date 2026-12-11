//! GTK adapter of the scan view (candidate 19): the window's 50 ms scan
//! timer. It drains the refresh-prepare events (job startup) and the
//! scanner's events, runs each through [`ScanView`], and applies the
//! [`ScanEffect`]s and the per-tick [`TickWork`] to the status bar, sidebar,
//! and gallery. Diagnostic lines are printed here with their
//! exact text.

use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::mpsc::Receiver;
use std::time::{Duration, Instant};

use gtk4 as gtk;

use super::activity::{FailureKind, Operation, OperationKind, ReportFile};
use super::scan_view::{ScanEffect, ScanTrace, ScanView, ScanViewFacts};
use super::{
    browse_scope, photo_changed, refresh_grid, refresh_grid_preserving_folder_viewport,
    refresh_smart_album_counts, restore_section_layout, run_ui_guarded, PhotoActionContext,
    PhotoChange, PhotoScanRequestReason, RefreshPrepareEvent, ScanJobKind, ScanJobState,
    ScanUiEvent,
};
use crate::operation_outcome::FileOutcome;
use crate::{db, grid, sidebar};

/// Drained per tick at most, so input, redraws, scrolling and Stop stay
/// responsive.
const MAX_EVENTS_PER_TICK: usize = 64;
const MAX_EVENT_TIME_PER_TICK: Duration = Duration::from_millis(8);

/// Everything the scan timer touches. `build()` fills it and calls
/// [`install`].
pub(super) struct ScanTimerParts {
    /// Connection, filter, search, sort, InfoBar, operation progress, and
    /// the photo-change and album-count fan-out.
    pub context: PhotoActionContext,
    pub gallery: Rc<grid::Gallery>,
    pub sidebar: gtk::ScrolledWindow,
    pub scan_job: Rc<RefCell<ScanJobState>>,
    pub scan_receiver: Receiver<ScanUiEvent>,
    pub refresh_prepare_receiver: Receiver<RefreshPrepareEvent>,
    pub start_next_scan: Rc<dyn Fn()>,
    /// Stop the scan job: Stop on its operation's row.
    pub cancel_scan_job: Rc<dyn Fn()>,
    pub start_thumbnail_recovery: Rc<dyn Fn()>,
    pub availability_refresh: Rc<dyn Fn()>,
    pub rebuild_folder_watches: Rc<dyn Fn()>,
    pub thumbnail_recovery_deferred: Rc<Cell<bool>>,
    /// `PIC_WATCH_TRACE`.
    pub watch_trace: bool,
}

/// Start the window's scan timer.
pub(super) fn install(parts: ScanTimerParts) {
    let retry_job = parts.scan_job.clone();
    let retry_start = parts.start_next_scan.clone();
    let retry_connection = parts.context.connection.clone();
    parts
        .context
        .operation_progress
        .set_retry_handler(Rc::new(move |path| {
            let Some(root) = retry_scan_root(&retry_connection.borrow(), &path) else {
                return;
            };
            let Some(root) = root.to_str().map(str::to_owned) else {
                return;
            };
            {
                let mut job = retry_job.borrow_mut();
                if job.kind.is_none() {
                    job.authorize_photo_scan(PhotoScanRequestReason::UserFolderRefresh);
                }
                if job.kind == Some(ScanJobKind::Maintenance) {
                    return;
                }
                if !job.pending.contains(&root) && job.active_root.as_ref() != Some(&root) {
                    job.pending.push_back(root);
                }
            }
            retry_start();
        }));
    let mut timer = ScanTimer {
        view: ScanView::new(Instant::now()),
        parts,
        thumbnail_pending_since: None,
        scan_operation: RefCell::new(None),
        thumbnail_operation: None,
        thumbnails_stopped: Rc::new(Cell::new(false)),
    };
    glib::timeout_add_local(Duration::from_millis(50), move || {
        timer.tick();
        glib::ControlFlow::Continue
    });
}

/// Retry a failed catalogued folder as-is; file failures retry their containing
/// folder. This avoids broadening a failed folder such as `temp` to its drive.
fn retry_scan_root(connection: &rusqlite::Connection, path: &std::path::Path) -> Option<PathBuf> {
    let is_catalogued_folder = connection
        .query_row(
            "SELECT 1 FROM folders WHERE path=?1 LIMIT 1",
            [path.to_string_lossy().as_ref()],
            |_| Ok(()),
        )
        .is_ok();
    if is_catalogued_folder {
        Some(path.to_path_buf())
    } else {
        path.parent().map(std::path::Path::to_path_buf)
    }
}

#[cfg(test)]
mod retry_tests {
    use super::retry_scan_root;
    use std::path::{Path, PathBuf};

    #[test]
    fn retry_keeps_catalogued_folder_scope_and_uses_parent_for_files() {
        let connection = rusqlite::Connection::open_in_memory().unwrap();
        connection
            .execute("CREATE TABLE folders(path TEXT PRIMARY KEY)", [])
            .unwrap();
        connection
            .execute("INSERT INTO folders(path) VALUES('/media/drive/temp')", [])
            .unwrap();

        assert_eq!(
            retry_scan_root(&connection, Path::new("/media/drive/temp")),
            Some(PathBuf::from("/media/drive/temp"))
        );
        assert_eq!(
            retry_scan_root(&connection, Path::new("/media/drive/temp/photo.jpg")),
            Some(PathBuf::from("/media/drive/temp"))
        );
    }
}

struct ScanTimer {
    view: ScanView,
    parts: ScanTimerParts,
    thumbnail_pending_since: Option<Instant>,
    /// The scan job's current folder (import, refresh or preview recovery).
    scan_operation: RefCell<Option<Operation>>,
    /// Priority previews, shown once they have been pending a moment.
    thumbnail_operation: Option<Operation>,
    thumbnails_stopped: Rc<Cell<bool>>,
}

/// The window as the reducer sees it, read when asked.
struct WindowFacts<'a>(&'a ScanTimerParts);

impl ScanViewFacts for WindowFacts<'_> {
    fn filter(&self) -> sidebar::SidebarFilter {
        self.0.context.filter.get()
    }
    fn search_active(&self) -> bool {
        !self.0.context.search.borrow().is_empty()
    }
    fn scope(&self) -> db::BrowseScope {
        let context = &self.0.context;
        browse_scope(
            &context.connection.borrow(),
            context.filter.get(),
            &context.search.borrow(),
        )
    }
    fn format_enabled(&self, path: &str) -> bool {
        crate::image_format::path_is_enabled(&self.0.context.connection.borrow(), path)
    }
    fn folder_exists(&self, id: i64) -> bool {
        db::folder_exists(&self.0.context.connection.borrow(), id).unwrap_or(true)
    }
    fn recovery_deferred(&self) -> bool {
        self.0.thumbnail_recovery_deferred.get()
    }
    fn pair_mode(&self) -> crate::image_format::RawJpegPairMode {
        crate::image_format::raw_jpeg_pair_mode(&self.0.context.connection.borrow())
    }
    fn has_pair_twin(&self, photo: &db::Photo) -> bool {
        crate::image_format::has_raw_jpeg_twin(&self.0.context.connection.borrow(), photo)
    }
}

impl ScanTimer {
    /// Operations whose scan can no longer report its end finish here: a
    /// library switch interrupted the job, or another scan replaced it (a
    /// refresh preempting preview recovery). Their events are discarded, so
    /// no finish event will come.
    fn finish_operations_of_closed_library(&mut self) {
        let library = self.parts.context.operation_progress.activity().library();
        let job_operation = match self.parts.scan_job.borrow().kind {
            Some(ScanJobKind::Import) => Some(OperationKind::Import),
            Some(ScanJobKind::Maintenance) => Some(OperationKind::ThumbnailGeneration),
            Some(_) => Some(OperationKind::LibraryRefresh),
            None => None,
        };
        let stale = self.scan_operation.borrow().as_ref().map(|operation| {
            if operation.library() != library {
                "Stopped on library switch"
            } else if job_operation.as_ref() != Some(operation.kind()) {
                "Stopped · another scan started"
            } else {
                ""
            }
        });
        if let Some(summary) = stale.filter(|summary| !summary.is_empty()) {
            if let Some(operation) = self.scan_operation.borrow_mut().take() {
                operation.finish(summary);
            }
        }
        if self
            .thumbnail_operation
            .as_ref()
            .is_some_and(|operation| operation.library() != library)
        {
            if let Some(operation) = self.thumbnail_operation.take() {
                self.thumbnails_stopped.set(false);
                operation.finish("Stopped on library switch");
            }
        }
    }

    fn begin_thumbnail_operation(&self) -> Operation {
        let stopping = crate::thumbnail::priority_generation_stopped();
        self.thumbnails_stopped.set(stopping);
        let operation = self.parts.context.operation_progress.activity().begin(
            OperationKind::ThumbnailGeneration,
            if stopping {
                "Stopping previews"
            } else {
                "Creating previews"
            },
            None,
        );
        if !stopping {
            let scan_job = self.parts.scan_job.clone();
            let stopped = self.thumbnails_stopped.clone();
            operation.set_stop(
                Some("Stopping previews…"),
                Some(Rc::new(move || {
                    stopped.set(true);
                    scan_job.borrow_mut().stop_requested = true;
                    crate::thumbnail::cancel_priority_generation();
                })),
            );
        }
        operation
    }

    /// The operation that reports preview outcomes: the priority previews,
    /// or a preview-recovery scan. `false` when neither is running.
    fn with_thumbnail_report(&self, record: impl FnOnce(&Operation)) -> bool {
        if let Some(operation) = &self.thumbnail_operation {
            record(operation);
            return true;
        }
        let scan = self.scan_operation.borrow();
        match scan.as_ref() {
            Some(operation) if *operation.kind() == OperationKind::ThumbnailGeneration => {
                record(operation);
                true
            }
            _ => false,
        }
    }

    /// File outcomes of the scan job, or of previews when `thumbnail`.
    fn record_files(&self, files: Vec<ReportFile>, thumbnail: bool) {
        if files.is_empty() {
            return;
        }
        if thumbnail {
            self.with_thumbnail_report(|operation| operation.files(files));
        } else if let Some(operation) = self.scan_operation.borrow().as_ref() {
            operation.files(files);
        }
    }

    fn tick(&mut self) {
        self.finish_operations_of_closed_library();
        let parts = &self.parts;
        let ui_tick_started = Instant::now();
        let activity = parts.context.operation_progress.activity().clone();
        // Drain event-triggered recovery requests once the current scan ends.
        // With no request, this checks only a flag and performs no disk probes.
        (parts.start_thumbnail_recovery)();
        let mut priority_thumbnail_paths = Vec::new();
        for path in crate::thumbnail::take_priority_completions() {
            activity.resolve(&path, OperationKind::ThumbnailGeneration);
            crate::thumbnail_trace::event(
                &path.to_string_lossy(),
                "generation_ui_handoff",
                "delivered_to_event_loop",
            );
            priority_thumbnail_paths.push(path);
        }
        if !priority_thumbnail_paths.is_empty() {
            self.record_files(
                priority_thumbnail_paths
                    .iter()
                    .map(|path| ReportFile {
                        path: path.clone(),
                        outcome: FileOutcome::Created,
                        reason: String::new(),
                    })
                    .collect(),
                true,
            );
        }
        for (path, reason, kind) in crate::thumbnail::take_priority_failures() {
            let kind = FailureKind::from(kind);
            let recorded = self.with_thumbnail_report(|operation| {
                operation.fail(path.clone(), reason.clone(), kind.clone())
            });
            if !recorded {
                activity.record_failure(path, reason, OperationKind::ThumbnailGeneration, kind);
            }
        }
        let priority_pending = crate::thumbnail::priority_pending_count();
        let now = Instant::now();
        let visible_pending = if priority_pending > 0 {
            let since = self.thumbnail_pending_since.get_or_insert(now);
            let settled = since.elapsed() >= Duration::from_millis(350);
            if settled && self.thumbnail_operation.is_none() {
                self.thumbnail_operation = Some(self.begin_thumbnail_operation());
            }
            if settled {
                priority_pending
            } else {
                0
            }
        } else {
            self.thumbnail_pending_since = None;
            if let Some(operation) = self.thumbnail_operation.take() {
                operation.finish(if self.thumbnails_stopped.replace(false) {
                    "Previews stopped"
                } else {
                    "Previews created"
                });
            }
            0
        };

        self.drain_prepare_events();

        let begin = self.view.begin_tick(
            &self.parts.scan_job.borrow(),
            visible_pending,
            priority_thumbnail_paths.len(),
        );
        self.apply(begin, Instant::now());

        let mut handled_events = 0;
        let mut max_event_queue_wait = Duration::ZERO;
        while handled_events < MAX_EVENTS_PER_TICK
            && ui_tick_started.elapsed() < MAX_EVENT_TIME_PER_TICK
        {
            let Ok(ui_event) = self.parts.scan_receiver.try_recv() else {
                break;
            };
            handled_events += 1;
            max_event_queue_wait = max_event_queue_wait.max(ui_event.queued_at.elapsed());
            let admission = self.view.admit(
                &self.parts.scan_job.borrow(),
                ui_event.generation,
                &ui_event.event,
            );
            self.apply(admission.effects, ui_event.queued_at);
            if !admission.admitted {
                continue;
            }
            let effects = {
                let mut job = self.parts.scan_job.borrow_mut();
                self.view.on_event(
                    &mut job,
                    &ui_event.event,
                    &WindowFacts(&self.parts),
                    Instant::now(),
                )
            };
            self.apply(effects, ui_event.queued_at);
            let report_files: Vec<ReportFile> = match &ui_event.event {
                crate::scanner::ScanEvent::PhotosIndexed { photos, .. } => photos
                    .iter()
                    .map(|item| super::activity::ReportFile {
                        path: PathBuf::from(&item.photo.path),
                        outcome: if item.newly_discovered {
                            crate::operation_outcome::FileOutcome::Imported
                        } else {
                            crate::operation_outcome::FileOutcome::Updated
                        },
                        reason: String::new(),
                    })
                    .collect(),
                crate::scanner::ScanEvent::PhotosUpdated { photos } => photos
                    .iter()
                    .map(|photo| super::activity::ReportFile {
                        path: PathBuf::from(&photo.path),
                        outcome: crate::operation_outcome::FileOutcome::Updated,
                        reason: String::new(),
                    })
                    .collect(),
                crate::scanner::ScanEvent::FilesSkipped { paths } => paths
                    .iter()
                    .map(|path| super::activity::ReportFile {
                        path: path.clone(),
                        outcome: crate::operation_outcome::FileOutcome::Skipped,
                        reason: String::new(),
                    })
                    .collect(),
                crate::scanner::ScanEvent::ThumbnailCreated { path } => {
                    vec![super::activity::ReportFile {
                        path: path.clone(),
                        outcome: crate::operation_outcome::FileOutcome::Created,
                        reason: String::new(),
                    }]
                }
                _ => Vec::new(),
            };
            self.record_files(
                report_files,
                matches!(
                    ui_event.event,
                    crate::scanner::ScanEvent::ThumbnailCreated { .. }
                ),
            );
        }

        let job_generation = self.parts.scan_job.borrow().generation;
        let search_active = !self.parts.context.search.borrow().is_empty();
        let work = self.view.end_tick(
            job_generation,
            priority_thumbnail_paths,
            search_active,
            Instant::now(),
        );
        self.apply_tick_work(work);

        if std::env::var_os("PICASA_TRACE").is_some()
            && (ui_tick_started.elapsed() >= Duration::from_millis(100)
                || max_event_queue_wait >= Duration::from_millis(500))
        {
            eprintln!(
                "PIC_SCAN_UI tick elapsed_ms={} events={} max_queue_ms={} pending_photos={} thumbnail_progress={}/{} priority_pending={} filter={:?}",
                ui_tick_started.elapsed().as_millis(),
                handled_events,
                max_event_queue_wait.as_millis(),
                self.view.pending_photo_count(),
                self.view.scan_count(),
                self.view.thumbnail_total(),
                priority_pending,
                self.parts.context.filter.get()
            );
        }
    }

    fn apply_tick_work(&self, work: super::scan_view::TickWork) {
        let parts = &self.parts;
        if let Some(counts) = work.sidebar_counts {
            sidebar::update_library_counts(&parts.sidebar, counts);
        }
        if !work.append.is_empty() {
            let append_started = Instant::now();
            let appended = work.append.len();
            run_ui_guarded("photo batch append", || {
                parts.gallery.append_photos(&work.append)
            });
            if parts.watch_trace {
                eprintln!(
                    "PIC_WATCH grid append count={appended} remaining={} filter={:?}",
                    self.view.pending_photo_count(),
                    parts.context.filter.get()
                );
            }
            if std::env::var_os("PICASA_TRACE").is_some()
                && append_started.elapsed() >= Duration::from_millis(20)
            {
                eprintln!(
                    "PIC_SCAN_UI photo_batch_append count={appended} elapsed_ms={}",
                    append_started.elapsed().as_millis()
                );
            }
        }
        if !work.thumbnails.is_empty() {
            let paths: Vec<PathBuf> = work.thumbnails;
            run_ui_guarded("targeted thumbnail refresh", || {
                if std::env::var_os("PICASA_TRACE").is_some() {
                    eprintln!("PIC_THUMBNAIL tile_refresh count={}", paths.len());
                }
                parts.gallery.refresh_thumbnails_for_paths(&paths)
            });
        }
    }

    /// Apply one event's effects in order. `queued_at` is when the event was
    /// sent (for trace lines).
    fn apply(&self, effects: Vec<ScanEffect>, queued_at: Instant) {
        let parts = &self.parts;
        let context = &parts.context;
        let activity = context.operation_progress.activity();
        for effect in effects {
            match effect {
                // The Activity indicator is permanent: there is nothing to
                // show, hide or reveal.
                ScanEffect::ShowProgress => {}
                ScanEffect::StatusVisible(visible) => {
                    let _ = visible;
                }
                ScanEffect::HideProgressAfter(delay) => {
                    let _ = delay;
                }
                ScanEffect::Status(text) => match self.scan_operation.borrow().as_ref() {
                    Some(operation) => operation.set_label(&text),
                    None => activity.set_preparing_status(&text),
                },
                ScanEffect::Failure {
                    path,
                    reason,
                    operation,
                    kind,
                } => match self.scan_operation.borrow().as_ref() {
                    Some(scan) if *scan.kind() == operation => scan.fail(path, reason, kind),
                    _ => {
                        let recorded = operation == OperationKind::ThumbnailGeneration
                            && self.with_thumbnail_report(|previews| {
                                previews.fail(path.clone(), reason.clone(), kind.clone())
                            });
                        if !recorded {
                            activity.record_failure(path, reason, operation, kind);
                        }
                    }
                },
                ScanEffect::ActivityBegin { name, operation } => {
                    if self.scan_operation.borrow().is_none() {
                        let stopping = if operation == OperationKind::ThumbnailGeneration {
                            "Stopping previews…"
                        } else if operation == OperationKind::LibraryRefresh {
                            "Stopping refresh…"
                        } else {
                            "Stopping scan…"
                        };
                        let scan = activity.begin(operation, name, None);
                        scan.set_stop(Some(stopping), Some(parts.cancel_scan_job.clone()));
                        self.scan_operation.replace(Some(scan));
                    }
                }
                ScanEffect::ActivityFinish(summary) => {
                    if let Some(scan) = self.scan_operation.borrow_mut().take() {
                        scan.finish(&summary);
                    }
                }
                ScanEffect::FailuresResolved { paths } => activity.resolve_photos(&paths),
                ScanEffect::Spinning(spinning) => activity.set_preparing(spinning),
                ScanEffect::StopButton(visible) => {
                    if let Some(scan) = self.scan_operation.borrow().as_ref() {
                        scan.set_stoppable(visible);
                    }
                    activity.set_preparing_stoppable(visible);
                }
                ScanEffect::AppendSidebarFolder(folder) => {
                    run_ui_guarded("sidebar folder append", || {
                        sidebar::append_folder(
                            &parts.sidebar,
                            &folder,
                            parts.availability_refresh.clone(),
                        )
                    });
                }
                ScanEffect::PhotosChanged(photos) => {
                    photo_changed(context, PhotoChange::Indexed(&photos));
                }
                ScanEffect::PhotosRemoved(ids) => {
                    photo_changed(context, PhotoChange::Removed(&ids))
                }
                ScanEffect::RecountSmartAlbums => refresh_smart_album_counts(context),
                ScanEffect::RefreshAvailability => (parts.availability_refresh)(),
                ScanEffect::ShowAllPhotos => {
                    context.filter.set(sidebar::SidebarFilter::All);
                    restore_section_layout(
                        &context.connection.borrow(),
                        &parts.gallery,
                        &context.info,
                        sidebar::SidebarFilter::All,
                    );
                }
                ScanEffect::RefreshGrid => refresh_grid(
                    &context.connection,
                    context.filter.get(),
                    &context.search.borrow(),
                    context.sort.get(),
                    &parts.gallery,
                ),
                ScanEffect::RebuildFolderStream => refresh_grid_preserving_folder_viewport(
                    &context.connection,
                    context.filter.get(),
                    &context.search.borrow(),
                    context.sort.get(),
                    &parts.gallery,
                ),
                ScanEffect::RecoveryDeferred(deferred) => {
                    parts.thumbnail_recovery_deferred.set(deferred)
                }
                ScanEffect::StartNextScan => (parts.start_next_scan)(),
                ScanEffect::RefreshAvailabilityStats => {
                    crate::settings::refresh_library_availability_stats(context.connection.clone())
                }
                ScanEffect::RedrawFolderRows => {
                    if let Ok(folders) = db::folders(&context.connection.borrow()) {
                        sidebar::refresh_folder_rows(
                            &parts.sidebar,
                            &folders,
                            &parts.availability_refresh,
                        );
                    }
                }
                ScanEffect::RebuildFolderWatches => (parts.rebuild_folder_watches)(),
                ScanEffect::Trace(trace) => self.trace(trace, queued_at),
            }
        }
    }

    fn trace(&self, trace: ScanTrace, queued_at: Instant) {
        let watch_trace = self.parts.watch_trace;
        let picasa_trace = || std::env::var_os("PICASA_TRACE").is_some();
        match trace {
            ScanTrace::WatchIndexed {
                kind,
                filter,
                photos,
                new,
                queued_for_append,
                search_active,
                filters_active,
            } => {
                if watch_trace {
                    eprintln!(
                        "PIC_WATCH grid indexed kind={kind:?} filter={filter:?} photos={photos} new={new} queued_for_append={queued_for_append} search_active={search_active} filters_active={filters_active}",
                    );
                }
            }
            ScanTrace::IndexingFinished { imported, filter } => {
                if picasa_trace() {
                    eprintln!(
                        "PIC_SCAN_UI indexing_finished queued_ms={} imported={} filter={:?}",
                        queued_at.elapsed().as_millis(),
                        imported,
                        filter
                    );
                }
            }
            ScanTrace::ThumbnailsStarted { total } => {
                if picasa_trace() {
                    eprintln!(
                        "PIC_SCAN_UI thumbnails_started queued_ms={} total={total}",
                        queued_at.elapsed().as_millis()
                    );
                }
            }
            ScanTrace::ThumbnailReceived(path) => crate::thumbnail_trace::event(
                &path.to_string_lossy(),
                "generation_ui_handoff",
                "thumbnail_created_event_received",
            ),
            ScanTrace::Failed { path, error } => {
                eprintln!("SCAN FAILED: {}: {}", path.display(), error);
            }
            ScanTrace::Complete { imported, failed } => eprintln!(
                "===== SCAN COMPLETE: imported={} failed={} | progressive gallery updates complete =====",
                imported, failed
            ),
            ScanTrace::WatchFinished {
                kind,
                imported,
                filter,
                refresh_grid,
                folder_stream_rebuild,
                folder_rows_redraw,
            } => {
                if watch_trace {
                    eprintln!(
                        "PIC_WATCH grid finished kind={kind:?} imported={imported} filter={filter:?} refresh_grid={refresh_grid} folder_stream_rebuild={folder_stream_rebuild} folder_rows_redraw={folder_rows_redraw}",
                    );
                }
            }
        }
    }

    /// Job startup: a refresh's folder list or a folder refresh's check
    /// arrives from a worker; start the job or report why not. Unchanged
    /// from `build()`; not part of the reducer.
    fn drain_prepare_events(&self) {
        let parts = &self.parts;
        let scan_job = &parts.scan_job;
        let activity = parts.context.operation_progress.activity();
        while let Ok(prepare_event) = parts.refresh_prepare_receiver.try_recv() {
            match prepare_event {
                RefreshPrepareEvent::LibraryReady { generation, roots } => {
                    if generation != scan_job.borrow().generation {
                        continue;
                    }
                    let roots = match roots {
                        Ok(roots) => roots.into_iter().collect::<VecDeque<_>>(),
                        Err(error) => {
                            eprintln!("Could not refresh library folders: {error}");
                            let mut job = scan_job.borrow_mut();
                            job.kind = None;
                            job.active = None;
                            job.active_root = None;
                            job.pending.clear();
                            activity.set_preparing_stoppable(false);
                            activity.finish_preparing(
                                OperationKind::LibraryRefresh,
                                "Library refresh",
                                "Library refresh failed · could not read library folders",
                            );
                            continue;
                        }
                    };
                    if roots.is_empty() {
                        let mut job = scan_job.borrow_mut();
                        job.kind = None;
                        job.active = None;
                        job.active_root = None;
                        job.pending.clear();
                        activity.set_preparing_stoppable(false);
                        activity.finish_preparing(
                            OperationKind::LibraryRefresh,
                            "Library refresh",
                            "No library folders to refresh",
                        );
                        continue;
                    }
                    let should_start = {
                        let mut job = scan_job.borrow_mut();
                        if job.stop_requested {
                            job.kind = None;
                            job.active = None;
                            job.active_root = None;
                            job.pending.clear();
                            false
                        } else {
                            job.pending = roots;
                            true
                        }
                    };
                    if should_start {
                        (parts.start_next_scan)();
                    } else {
                        activity.set_preparing_stoppable(false);
                        activity.finish_preparing(
                            OperationKind::LibraryRefresh,
                            "Library refresh",
                            "Library refresh stopped",
                        );
                    }
                }
                RefreshPrepareEvent::FolderReady {
                    generation,
                    path,
                    imported_root,
                } => {
                    if generation != scan_job.borrow().generation {
                        continue;
                    }
                    let ok = match imported_root {
                        Ok(ok) => ok,
                        Err(error) => {
                            eprintln!("Could not validate refresh folder: {error}");
                            false
                        }
                    };
                    let should_start = {
                        let mut job = scan_job.borrow_mut();
                        if !ok || job.stop_requested {
                            job.kind = None;
                            job.active = None;
                            job.active_root = None;
                            job.pending.clear();
                            false
                        } else {
                            job.pending.clear();
                            job.pending.push_back(path);
                            true
                        }
                    };
                    if should_start {
                        (parts.start_next_scan)();
                    } else {
                        activity.set_preparing_stoppable(false);
                        activity.finish_preparing(
                            OperationKind::LibraryRefresh,
                            "Folder refresh",
                            "Folder refresh stopped",
                        );
                    }
                }
            }
        }
    }
}
