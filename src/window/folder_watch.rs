//! Folder watch: which directories are monitored and when a change in a
//! watched folder becomes a refresh (candidate 87).
//!
//! The user marks library folders as watched. Each watched folder that can be
//! observed gets a monitor on itself and on all its catalogued subfolders
//! (GIO directory monitors are not recursive), and every change marks the
//! folder's imported root *pending*. A pending root is refreshed once no
//! change has arrived for [`SETTLE`] and no scan is running.
//!
//! [`FolderWatch`] holds those rules and never touches GIO:
//! [`FolderWatch::reconcile`] says which monitors to cancel and add and which
//! roots need a catch-up refresh, and [`FolderWatch::due`] picks the next
//! root to refresh. `window::folder_watch_gio` is its adapter: it owns the
//! `gio::FileMonitor`s, probes which folders are observable and prints the
//! `PIC_WATCH` trace lines.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::time::{Duration, Instant};

use crate::db;

/// How long a root must stay quiet after its last change before it is
/// refreshed.
pub(super) const SETTLE: Duration = Duration::from_millis(750);

/// What folder watching must observe for the current library.
#[derive(Debug, Default, PartialEq, Eq)]
pub(super) struct WatchTargets {
    /// Every directory that needs its own monitor, mapped to the imported
    /// root its changes refresh. GIO directory monitors are not recursive, so
    /// a watched folder contributes itself and all its catalogued subfolders.
    pub(super) monitored: HashMap<String, String>,
    /// The folders the user marked as watched that are being observed, mapped
    /// to their imported root. A folder that newly appears here has had no
    /// monitor until now, so it needs one catch-up refresh for changes made
    /// while it was not observed (app closed, drive unmounted, watch off).
    pub(super) watched: HashMap<String, String>,
}

/// Resolve a watched library folder to the imported root that owns its scan.
/// A discovered subfolder can be watched independently, but scanning still
/// uses the existing imported-root boundary so folder ownership cannot be
/// rewritten by an automatic refresh.
pub(super) fn watch_scan_root(folders: &[db::Folder], watched_id: i64) -> Option<String> {
    let by_id = folders
        .iter()
        .map(|folder| (folder.id, folder))
        .collect::<HashMap<_, _>>();
    let mut current = by_id.get(&watched_id).copied();
    let mut seen = HashSet::new();
    while let Some(folder) = current {
        if !seen.insert(folder.id) {
            return None;
        }
        if folder.imported_root {
            return Some(folder.path.clone());
        }
        current = folder.parent_id.and_then(|id| by_id.get(&id).copied());
    }
    None
}

/// The watch targets of `folders`; `observable` says whether a folder can be
/// monitored right now (mounted, not a direct network source).
pub(super) fn watch_targets(
    folders: &[db::Folder],
    observable: impl Fn(&db::Folder) -> bool,
) -> WatchTargets {
    let mut children: HashMap<i64, Vec<&db::Folder>> = HashMap::new();
    for folder in folders {
        if let Some(parent) = folder.parent_id {
            children.entry(parent).or_default().push(folder);
        }
    }
    let mut targets = WatchTargets::default();
    for folder in folders
        .iter()
        .filter(|folder| folder.watched && observable(folder))
    {
        let Some(scan_root) = watch_scan_root(folders, folder.id) else {
            continue;
        };
        targets
            .watched
            .insert(folder.path.clone(), scan_root.clone());
        let mut stack = vec![folder];
        let mut seen = HashSet::new();
        while let Some(current) = stack.pop() {
            if !seen.insert(current.id) || !observable(current) {
                continue;
            }
            targets
                .monitored
                .entry(current.path.clone())
                .or_insert_with(|| scan_root.clone());
            if let Some(kids) = children.get(&current.id) {
                stack.extend(kids.iter().copied());
            }
        }
    }
    targets
}

/// The monitor changes one [`FolderWatch::reconcile`] asks for.
#[derive(Debug, Default, PartialEq, Eq)]
pub(super) struct WatchPlan {
    /// Monitors to cancel, by directory.
    pub(super) cancel: Vec<String>,
    /// Monitors to start: directory and the imported root it refreshes.
    pub(super) add: Vec<(String, String)>,
    /// Roots newly queued for a catch-up refresh (already pending).
    pub(super) catch_up: Vec<String>,
}

/// Folder watching for the open library: the watched folders already
/// observed and the roots waiting for a refresh.
#[derive(Debug, Default)]
pub(super) struct FolderWatch {
    database: Option<PathBuf>,
    watched: HashSet<String>,
    pending: HashMap<String, Instant>,
    /// Folders to refresh once, watched or not, before the pending ones.
    asked: Vec<String>,
}

impl FolderWatch {
    /// Bring the monitors in line with `targets`. `monitors` are the
    /// directories that have a running monitor. Safe to call after every
    /// scan, mount change or watch toggle: wanted monitors keep running.
    pub(super) fn reconcile(
        &mut self,
        database: Option<PathBuf>,
        monitors: &HashSet<String>,
        targets: &WatchTargets,
        now: Instant,
    ) -> WatchPlan {
        let mut plan = WatchPlan::default();
        let other_library = self.database != database;
        if other_library {
            // Another library: nothing it watches has been observed yet.
            self.watched.clear();
            self.pending.clear();
            self.asked.clear();
            self.database = database;
        }
        plan.cancel = monitors
            .iter()
            .filter(|path| other_library || !targets.monitored.contains_key(*path))
            .cloned()
            .collect();
        plan.add = targets
            .monitored
            .iter()
            .filter(|(path, _)| other_library || !monitors.contains(*path))
            .map(|(path, root)| (path.clone(), root.clone()))
            .collect();

        // Changes made while a watched folder was not observed produce no
        // monitor event, so every newly observed watched folder gets one
        // catch-up refresh through the same debounced queue.
        self.pending
            .retain(|root, _| targets.watched.values().any(|wanted| wanted == root));
        for (path, root) in &targets.watched {
            if !self.watched.contains(path) && !plan.catch_up.contains(root) {
                self.pending.entry(root.clone()).or_insert(now);
                plan.catch_up.push(root.clone());
            }
        }
        self.watched = targets.watched.keys().cloned().collect();
        plan
    }

    /// A monitor saw a content change under `root`; the root's quiet period
    /// starts again.
    pub(super) fn changed(&mut self, root: &str, now: Instant) {
        self.pending.insert(root.to_string(), now);
    }

    /// Refresh these roots as soon as no scan runs.
    pub(super) fn ask(&mut self, roots: Vec<String>) {
        for root in roots {
            if !self.asked.contains(&root) {
                self.asked.push(root);
            }
        }
    }

    /// Stop: the folders asked for are not refreshed either.
    pub(super) fn forget_asked(&mut self) {
        self.asked.clear();
    }

    /// The next root to refresh, taken off the queue: one asked for, else one
    /// that has been quiet for [`SETTLE`]. None while a scan runs (`busy`): a watch event
    /// never interrupts a scan, the root just waits until it is idle.
    pub(super) fn due(&mut self, now: Instant, busy: bool) -> Option<String> {
        if busy {
            return None;
        }
        if !self.asked.is_empty() {
            let root = self.asked.remove(0);
            self.pending.remove(&root);
            return Some(root);
        }
        // The root quiet the longest goes first, so one busy root cannot
        // starve the others.
        let root = self
            .pending
            .iter()
            .filter(|(_, changed_at)| now.saturating_duration_since(**changed_at) >= SETTLE)
            .min_by(|a, b| a.1.cmp(b.1).then_with(|| a.0.cmp(b.0)))
            .map(|(root, _)| root.clone())?;
        self.pending.remove(&root);
        Some(root)
    }

    /// Forget every pending refresh (the scans were cancelled for library
    /// maintenance).
    pub(super) fn clear_pending(&mut self) {
        self.pending.clear();
        self.asked.clear();
    }

    /// The number of watched folders being observed.
    pub(super) fn watched_count(&self) -> usize {
        self.watched.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folder(
        id: i64,
        path: &str,
        parent_id: Option<i64>,
        root: bool,
        watched: bool,
    ) -> db::Folder {
        db::Folder {
            id,
            path: path.to_string(),
            name: path.rsplit('/').next().unwrap_or(path).to_string(),
            parent_id,
            imported_root: root,
            watched,
            photo_count: 0,
            subfolder_count: 0,
            available: true,
        }
    }

    fn targets(monitored: &[(&str, &str)], watched: &[(&str, &str)]) -> WatchTargets {
        let map = |pairs: &[(&str, &str)]| {
            pairs
                .iter()
                .map(|(path, root)| (path.to_string(), root.to_string()))
                .collect()
        };
        WatchTargets {
            monitored: map(monitored),
            watched: map(watched),
        }
    }

    fn set(paths: &[&str]) -> HashSet<String> {
        paths.iter().map(|path| path.to_string()).collect()
    }

    fn sorted<T: Ord>(mut items: Vec<T>) -> Vec<T> {
        items.sort();
        items
    }

    fn library(name: &str) -> Option<PathBuf> {
        Some(PathBuf::from(name))
    }

    #[test]
    fn folders_asked_for_are_refreshed_once_watched_or_not() {
        let mut watch = FolderWatch::default();
        let now = Instant::now();
        watch.ask(vec!["/a".into(), "/b".into()]);
        watch.ask(vec!["/a".into()]);
        watch.changed("/a", now);
        // A finished scan reconciles: nothing is watched here.
        watch.reconcile(None, &set(&[]), &targets(&[], &[]), now);
        assert_eq!(watch.due(now, true), None, "a scan is running");
        assert_eq!(watch.due(now, false).as_deref(), Some("/a"));
        assert_eq!(watch.due(now, false).as_deref(), Some("/b"));
        assert_eq!(watch.due(now + SETTLE, false), None);

        watch.ask(vec!["/a".into(), "/b".into()]);
        assert_eq!(watch.due(now, false).as_deref(), Some("/a"));
        watch.forget_asked();
        assert_eq!(watch.due(now, false), None, "Stop ends the whole round");
    }

    #[test]
    fn watched_subfolder_scans_through_its_imported_root() {
        let folders = vec![
            folder(1, "/photos", None, true, false),
            folder(2, "/photos/screenshots", Some(1), false, true),
        ];

        assert_eq!(watch_scan_root(&folders, 2).as_deref(), Some("/photos"));
    }

    #[test]
    fn watched_folder_monitors_its_whole_catalogued_subtree() {
        let folders = vec![
            folder(1, "/media", None, false, false),
            folder(2, "/media/work", Some(1), true, true),
            folder(3, "/media/work/jobs", Some(2), false, false),
            folder(4, "/media/work/jobs/june", Some(3), false, false),
            folder(5, "/media/other", Some(1), true, false),
        ];

        let targets = watch_targets(&folders, |_| true);

        let mut monitored = targets.monitored.keys().cloned().collect::<Vec<_>>();
        monitored.sort();
        assert_eq!(
            monitored,
            ["/media/work", "/media/work/jobs", "/media/work/jobs/june"]
        );
        assert!(targets.monitored.values().all(|root| root == "/media/work"));
        assert_eq!(targets.watched.len(), 1);
        assert_eq!(
            targets.watched.get("/media/work").map(String::as_str),
            Some("/media/work")
        );
    }

    #[test]
    fn unobservable_watched_folders_get_no_monitor_or_catch_up() {
        let folders = vec![
            folder(1, "/media/work", None, true, true),
            folder(2, "/media/work/offline", Some(1), false, false),
            folder(3, "/media/work/offline/deep", Some(2), false, false),
            folder(4, "/unplugged", None, true, true),
        ];

        let targets = watch_targets(&folders, |folder| {
            !folder.path.starts_with("/media/work/offline") && folder.path != "/unplugged"
        });

        assert_eq!(targets.monitored.len(), 1);
        assert!(targets.monitored.contains_key("/media/work"));
        assert_eq!(targets.watched.len(), 1);
        assert!(!targets.watched.contains_key("/unplugged"));
    }

    #[test]
    fn first_reconcile_monitors_every_target_and_catches_up_each_root_once() {
        let mut watch = FolderWatch::default();
        let wanted = targets(
            &[
                ("/work", "/work"),
                ("/work/jobs", "/work"),
                ("/work/shots", "/work"),
            ],
            &[("/work", "/work"), ("/work/shots", "/work")],
        );

        let plan = watch.reconcile(library("a.db"), &set(&[]), &wanted, Instant::now());

        assert_eq!(plan.cancel, Vec::<String>::new());
        assert_eq!(
            sorted(plan.add),
            [
                ("/work".to_string(), "/work".to_string()),
                ("/work/jobs".to_string(), "/work".to_string()),
                ("/work/shots".to_string(), "/work".to_string()),
            ]
        );
        assert_eq!(plan.catch_up, ["/work"]);
        assert_eq!(watch.watched_count(), 2);
    }

    #[test]
    fn a_changed_root_is_refreshed_once_quiet_and_idle() {
        let mut watch = FolderWatch::default();
        let start = Instant::now();
        watch.changed("/work", start);
        watch.changed("/work", start + Duration::from_millis(400));

        assert_eq!(watch.due(start + Duration::from_millis(1000), false), None);
        assert_eq!(watch.due(start + Duration::from_millis(1150), true), None);
        assert_eq!(
            watch
                .due(start + Duration::from_millis(1150), false)
                .as_deref(),
            Some("/work")
        );
        assert_eq!(watch.due(start + Duration::from_millis(5000), false), None);
    }

    #[test]
    fn an_unwatched_folder_loses_its_monitors_and_its_pending_refresh() {
        let mut watch = FolderWatch::default();
        let start = Instant::now();
        let both = targets(
            &[("/work", "/work"), ("/home", "/home")],
            &[("/work", "/work"), ("/home", "/home")],
        );
        watch.reconcile(library("a.db"), &set(&[]), &both, start);
        watch.changed("/home", start);

        let only_work = targets(&[("/work", "/work")], &[("/work", "/work")]);
        let plan = watch.reconcile(
            library("a.db"),
            &set(&["/work", "/home"]),
            &only_work,
            start,
        );

        assert_eq!(
            plan,
            WatchPlan {
                cancel: vec!["/home".to_string()],
                add: Vec::new(),
                catch_up: Vec::new(),
            }
        );
        let later = start + Duration::from_secs(5);
        assert_eq!(watch.due(later, false).as_deref(), Some("/work"));
        assert_eq!(watch.due(later, false), None);
    }

    #[test]
    fn a_catch_up_keeps_the_quiet_period_a_change_already_started() {
        let mut watch = FolderWatch::default();
        let start = Instant::now();
        let work = targets(&[("/work", "/work")], &[("/work", "/work")]);
        watch.reconcile(library("a.db"), &set(&[]), &work, start);
        let later = start + Duration::from_millis(500);

        let plan = watch.reconcile(library("a.db"), &set(&["/work"]), &work, later);

        assert_eq!(plan, WatchPlan::default());
        assert_eq!(watch.due(start + SETTLE, false).as_deref(), Some("/work"));
    }

    #[test]
    fn another_library_restarts_every_monitor_and_forgets_pending_refreshes() {
        let mut watch = FolderWatch::default();
        let start = Instant::now();
        let work = targets(&[("/work", "/work")], &[("/work", "/work")]);
        watch.reconcile(library("a.db"), &set(&[]), &work, start);
        watch.changed("/old", start);

        let later = start + Duration::from_secs(1);
        let plan = watch.reconcile(library("b.db"), &set(&["/work"]), &work, later);

        assert_eq!(plan.cancel, ["/work"]);
        assert_eq!(plan.add, [("/work".to_string(), "/work".to_string())]);
        assert_eq!(plan.catch_up, ["/work"]);
        assert_eq!(watch.due(later + SETTLE, false).as_deref(), Some("/work"));
        assert_eq!(watch.due(later + SETTLE, false), None);
    }

    #[test]
    fn a_monitor_that_failed_to_start_is_asked_for_again() {
        let mut watch = FolderWatch::default();
        let start = Instant::now();
        let work = targets(
            &[("/work", "/work"), ("/work/locked", "/work")],
            &[("/work", "/work")],
        );
        watch.reconcile(library("a.db"), &set(&[]), &work, start);

        let plan = watch.reconcile(library("a.db"), &set(&["/work"]), &work, start);

        assert_eq!(
            plan.add,
            [("/work/locked".to_string(), "/work".to_string())]
        );
        assert!(plan.cancel.is_empty() && plan.catch_up.is_empty());
    }

    #[test]
    fn watching_turned_off_cancels_everything_and_clears_the_queue() {
        let mut watch = FolderWatch::default();
        let start = Instant::now();
        let work = targets(&[("/work", "/work")], &[("/work", "/work")]);
        watch.reconcile(library("a.db"), &set(&[]), &work, start);

        let plan = watch.reconcile(
            library("a.db"),
            &set(&["/work"]),
            &WatchTargets::default(),
            start,
        );

        assert_eq!(plan.cancel, ["/work"]);
        assert_eq!(watch.watched_count(), 0);
        assert_eq!(watch.due(start + SETTLE, false), None);
    }
}
