//! GIO adapter of folder watching (candidate 87): owns the
//! `gio::FileMonitor`s, decides which folders can be observed, and applies
//! the plans of [`FolderWatch`]. `PIC_WATCH_TRACE` lines are printed here with
//! their exact text.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::time::Instant;

use gio::prelude::*;
use rusqlite::Connection;

use super::folder_watch::{watch_targets, FolderWatch, WatchTargets};
use crate::db;

/// The open library's folder monitors and their refresh queue.
pub(super) struct FolderWatcher {
    state: Rc<RefCell<FolderWatch>>,
    monitors: RefCell<HashMap<String, gio::FileMonitor>>,
    trace: bool,
}

impl FolderWatcher {
    pub(super) fn new() -> Rc<Self> {
        Rc::new(Self {
            state: Rc::new(RefCell::new(FolderWatch::default())),
            monitors: RefCell::new(HashMap::new()),
            trace: std::env::var_os("PIC_WATCH_TRACE").is_some(),
        })
    }

    /// Keep monitors alive for exactly the folders the user marked for
    /// watching and their catalogued subfolders. Raw monitor events only
    /// mark the owning imported root pending; they never start a scan.
    pub(super) fn rebuild(&self, connection: &RefCell<Connection>) {
        let database = db::active_database_path().ok();
        let enabled = db::folder_watching_enabled(&connection.borrow());
        let targets = if enabled {
            match db::folders(&connection.borrow()) {
                Ok(folders) => watch_targets(&folders, observable),
                Err(error) => {
                    eprintln!("WATCH ERROR could not read folders: {error}");
                    return;
                }
            }
        } else {
            WatchTargets::default()
        };

        let mut monitors = self.monitors.borrow_mut();
        let running = monitors.keys().cloned().collect::<HashSet<_>>();
        let plan = self
            .state
            .borrow_mut()
            .reconcile(database, &running, &targets, Instant::now());
        for path in &plan.cancel {
            if let Some(monitor) = monitors.remove(path) {
                monitor.cancel();
            }
        }
        let mut added = 0usize;
        for (watched_path, scan_root) in &plan.add {
            if let Some(monitor) = self.start_monitor(watched_path, scan_root) {
                monitors.insert(watched_path.clone(), monitor);
                added += 1;
            }
        }
        if self.trace {
            eprintln!(
                "PIC_WATCH rebuild enabled={enabled} watched={} monitors={} added={added} removed={} catch_up={:?}",
                self.state.borrow().watched_count(),
                monitors.len(),
                plan.cancel.len(),
                plan.catch_up
            );
        }
    }

    fn start_monitor(&self, watched_path: &str, scan_root: &str) -> Option<gio::FileMonitor> {
        let file = crate::source::file(watched_path);
        let monitor =
            match file.monitor_directory(gio::FileMonitorFlags::NONE, gio::Cancellable::NONE) {
                Ok(monitor) => monitor,
                Err(error) => {
                    eprintln!("WATCH ERROR monitor path={} error={}", watched_path, error);
                    return None;
                }
            };
        let state = self.state.clone();
        let scan_root = scan_root.to_string();
        let trace = self.trace;
        monitor.connect_changed(move |_, file, _, event| {
            // Ignore metadata-only monitor noise. Content changes are
            // coalesced by the queue before they can authorize any scan.
            if matches!(
                event,
                gio::FileMonitorEvent::AttributeChanged
                    | gio::FileMonitorEvent::PreUnmount
                    | gio::FileMonitorEvent::Unmounted
            ) {
                return;
            }
            if trace {
                eprintln!(
                    "PIC_WATCH event={event:?} file={} root={}",
                    crate::source::reference(file),
                    scan_root
                );
            }
            state.borrow_mut().changed(&scan_root, Instant::now());
        });
        Some(monitor)
    }

    /// The next root to refresh, if one has settled and no scan is running
    /// (`busy`).
    pub(super) fn take_due(&self, busy: bool) -> Option<String> {
        let root = self.state.borrow_mut().due(Instant::now(), busy)?;
        if self.trace {
            eprintln!("PIC_WATCH dispatch root={root}");
        }
        Some(root)
    }

    /// Refresh these imported roots as soon as no scan runs.
    pub(super) fn ask(&self, roots: Vec<String>) {
        self.state.borrow_mut().ask(roots);
    }

    /// Stop: refresh none of the roots asked for.
    pub(super) fn forget_asked(&self) {
        self.state.borrow_mut().forget_asked();
    }

    /// Drop every pending refresh (library maintenance cancelled the scans).
    pub(super) fn clear_pending(&self) {
        self.state.borrow_mut().clear_pending();
    }
}

/// Whether a folder can be monitored right now.
fn observable(folder: &db::Folder) -> bool {
    #[cfg(target_os = "linux")]
    if crate::network_shares::private(&folder.path) {
        // GIO directory monitors may mount a share in the desktop. Direct
        // network sources use explicit refresh, never GVfs.
        return false;
    }
    // Root availability answers off the GTK thread, and a change in it
    // rebuilds the watches, so its answer is current here; never probe the
    // filesystem on the GTK thread (a hung drive would freeze the window).
    folder.available
}
