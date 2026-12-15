//! Root availability: whether each imported root of the open library (a local
//! folder on a drive, or a network share) can be reached.
//!
//! One owner for the probing, the remembered answers, refresh scheduling and
//! the per-folder state photos read, so nothing else touches the filesystem or
//! the network to answer "is this source there?":
//!
//! - A root is `Unknown` until a probe answers. Unknown is never reported as
//!   reachable, so an unverified share is not assumed online.
//! - Probes run on worker threads, never on the caller's thread. Each root
//!   has at most one probe in flight; asking again while it runs re-probes
//!   once when it returns. At most `max_in_flight` probes run at once (the
//!   rest wait), so stuck probes cannot pile up without bound.
//! - A probe that takes longer than `stall` marks its root offline; its
//!   worker stays set aside until the probe returns, and that late answer
//!   still counts.
//! - A refresh keeps each root's last answer until the new probe answers.
//! - Opening a library starts a new generation: answers to probes started for
//!   an earlier library are dropped.
//! - Every change bumps a version and calls the listener (from any thread),
//!   so the UI updates on change instead of polling.
//!
//! `PICASA_TRACE` prints each probe (`root_probe`).
use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, OnceLock};
use std::time::{Duration, Instant};

/// What is known about one imported root.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RootState {
    /// No probe has answered yet (just opened, just imported).
    Unknown,
    Online,
    Offline,
}

/// The blocking check behind a probe. Production uses [`FileSystemProber`];
/// tests use a scripted one.
pub trait RootProber: Send + Sync {
    fn reachable(&self, root: &str) -> bool;
}

/// Local roots: a directory check. Direct SMB/NFS shares: PIC's own network
/// stat (bounded by its 5 s timeouts). Other GIO locations: GIO.
pub struct FileSystemProber;

impl RootProber for FileSystemProber {
    fn reachable(&self, root: &str) -> bool {
        super::query_exists(root, true)
    }
}

/// Called with the new version after every change, from any thread.
pub type Listener = Arc<dyn Fn(u64) + Send + Sync>;

/// See the module comment.
pub struct RootAvailability {
    prober: Arc<dyn RootProber>,
    stall: Duration,
    max_in_flight: usize,
    shared: Arc<Shared>,
}

struct Shared {
    state: Mutex<State>,
    answered: Condvar,
    listener: Mutex<Option<Listener>>,
    /// Running probes' stall deadlines, watched by one thread per instance
    /// (started with the first probe) instead of a sleeping timer per probe.
    deadlines: Mutex<Vec<Deadline>>,
    deadline_added: Condvar,
    watchdog: std::sync::Once,
}

struct Deadline {
    at: Instant,
    library: u64,
    path: String,
    probe: u64,
}

#[derive(Default)]
struct State {
    library: u64,
    version: u64,
    roots: HashMap<String, Root>,
    /// Probes running now, including stalled ones and ones started for an
    /// earlier library: every blocked worker counts against the bound.
    in_flight: usize,
    queue: VecDeque<(u64, String)>,
    /// Folder id → reachable, published from the folder list of this library.
    folders: HashMap<i64, bool>,
    probes_started: u64,
}

struct Root {
    state: RootState,
    /// The running probe's id, if one is running.
    probe: Option<u64>,
    /// Asked again while a probe ran: probe once more when it returns.
    again: bool,
}

static NEXT_PROBE: AtomicU64 = AtomicU64::new(1);

impl RootAvailability {
    pub fn new(prober: Arc<dyn RootProber>, stall: Duration, max_in_flight: usize) -> Self {
        Self {
            prober,
            stall,
            max_in_flight: max_in_flight.max(1),
            shared: Arc::new(Shared {
                state: Mutex::default(),
                answered: Condvar::new(),
                listener: Mutex::default(),
                deadlines: Mutex::default(),
                deadline_added: Condvar::new(),
                watchdog: std::sync::Once::new(),
            }),
        }
    }

    /// The app's instance: real filesystem and shares, a 4 s stall (past the
    /// network stat's own 5 s timeouts only for a truly hung source), at
    /// most 8 probes at once.
    pub fn shared() -> &'static Self {
        static SHARED: OnceLock<RootAvailability> = OnceLock::new();
        SHARED.get_or_init(|| Self::new(Arc::new(FileSystemProber), Duration::from_secs(4), 8))
    }

    /// Replace everything with a newly opened library's roots and probe them
    /// all. Waits up to `wait` for the local roots (a directory check each)
    /// so the first view shows their real state; network roots are never
    /// waited for and stay Unknown until their probe answers. Answers for
    /// the previous library are dropped from here on.
    pub fn open_library(&self, roots: impl IntoIterator<Item = String>, wait: Duration) {
        let library = {
            let mut state = self.shared.state.lock().unwrap();
            state.library += 1;
            state.version += 1;
            state.queue.clear();
            state.folders.clear();
            state.roots = roots
                .into_iter()
                .map(|root| (root, Root { state: RootState::Unknown, probe: None, again: false }))
                .collect();
            let library = state.library;
            let pending = state.roots.keys().cloned().collect::<Vec<_>>();
            state.queue.extend(pending.into_iter().map(|root| (library, root)));
            library
        };
        self.dispatch();
        self.notify();
        self.wait_for_local(library, wait);
    }

    /// Bring the root list in line with the catalogue (an import added one,
    /// a removal dropped one) without forgetting what is known about the
    /// others. New roots are probed; returns whether anything changed.
    pub fn set_roots(&self, roots: &[String]) -> bool {
        let changed = {
            let mut state = self.shared.state.lock().unwrap();
            let before = state.roots.len();
            state.roots.retain(|root, _| roots.contains(root));
            let mut changed = state.roots.len() != before;
            let library = state.library;
            for root in roots {
                if !state.roots.contains_key(root) {
                    state.roots.insert(root.clone(), Root { state: RootState::Unknown, probe: None, again: false });
                    state.queue.push_back((library, root.clone()));
                    changed = true;
                }
            }
            if changed {
                state.version += 1;
            }
            changed
        };
        if changed {
            self.dispatch();
            self.notify();
        }
        changed
    }

    /// Register one root (just imported) and probe it, without waiting.
    pub fn add_root(&self, root: &str) {
        let added = {
            let mut state = self.shared.state.lock().unwrap();
            if state.roots.contains_key(root) {
                false
            } else {
                let library = state.library;
                state.roots.insert(root.to_owned(), Root { state: RootState::Unknown, probe: None, again: false });
                state.queue.push_back((library, root.to_owned()));
                state.version += 1;
                true
            }
        };
        if added {
            self.dispatch();
            self.notify();
        }
    }

    /// Probe every root again (a drive was mounted or unmounted, the user
    /// asked to retry). Each root keeps its last answer until the new one
    /// arrives; a root whose probe is still running is probed once more
    /// after it returns instead of twice at once.
    pub fn refresh(&self) {
        {
            let mut state = self.shared.state.lock().unwrap();
            let library = state.library;
            let mut queued = Vec::new();
            for (path, root) in &mut state.roots {
                if root.probe.is_some() {
                    root.again = true;
                } else {
                    queued.push(path.clone());
                }
            }
            for path in queued {
                if !state.queue.iter().any(|(l, queued)| *l == library && *queued == path) {
                    state.queue.push_back((library, path));
                }
            }
        }
        self.dispatch();
    }

    /// What is known about `root`. A root this library does not have is
    /// Unknown. Never probes.
    pub fn state(&self, root: &str) -> RootState {
        self.shared
            .state
            .lock()
            .unwrap()
            .roots
            .get(root)
            .map_or(RootState::Unknown, |root| root.state)
    }

    /// Whether `root` is known to be reachable (Online). Never probes.
    pub fn reachable(&self, root: &str) -> bool {
        self.state(root) == RootState::Online
    }

    /// Increases on every change; the UI compares it with what it showed.
    pub fn version(&self) -> u64 {
        self.shared.state.lock().unwrap().version
    }

    /// Publish each folder's reachability for the open library, as derived
    /// from the folder list (descendants follow their root).
    pub fn publish_folders(&self, folders: HashMap<i64, bool>) {
        self.shared.state.lock().unwrap().folders = folders;
    }

    /// Whether a photo's folder is reachable. A photo without a known folder
    /// keeps the historical online default.
    pub fn folder_reachable(&self, folder_id: Option<i64>) -> bool {
        folder_id
            .and_then(|id| self.shared.state.lock().unwrap().folders.get(&id).copied())
            .unwrap_or(true)
    }

    /// Called after every change, from whichever thread made it.
    pub fn set_listener(&self, listener: Listener) {
        *self.shared.listener.lock().unwrap() = Some(listener);
    }

    /// Probes started so far (tests and traces).
    #[cfg(test)]
    pub fn probes_started(&self) -> u64 {
        self.shared.state.lock().unwrap().probes_started
    }

    /// Probes running now, stalled ones included.
    #[cfg(test)]
    pub fn in_flight(&self) -> usize {
        self.shared.state.lock().unwrap().in_flight
    }

    /// Wait up to `wait` for the open library's local roots that have no
    /// answer yet (call from a worker, or with a short budget).
    pub fn wait_for_local_roots(&self, wait: Duration) {
        let library = self.shared.state.lock().unwrap().library;
        self.wait_for_local(library, wait);
    }

    fn wait_for_local(&self, library: u64, wait: Duration) {
        let deadline = Instant::now() + wait;
        let mut state = self.shared.state.lock().unwrap();
        loop {
            let pending = state.library == library
                && state
                    .roots
                    .iter()
                    .any(|(path, root)| !path.contains("://") && root.state == RootState::Unknown);
            let now = Instant::now();
            if !pending || now >= deadline {
                return;
            }
            state = self.shared.answered.wait_timeout(state, deadline - now).unwrap().0;
        }
    }

    /// Start queued probes while the bound allows.
    fn dispatch(&self) {
        loop {
            let (library, path, probe) = {
                let mut state = self.shared.state.lock().unwrap();
                if state.in_flight >= self.max_in_flight {
                    return;
                }
                let Some((library, path)) = state.queue.pop_front() else {
                    return;
                };
                if library != state.library {
                    continue;
                }
                let Some(root) = state.roots.get_mut(&path) else {
                    continue;
                };
                if root.probe.is_some() {
                    root.again = true;
                    continue;
                }
                let probe = NEXT_PROBE.fetch_add(1, Ordering::Relaxed);
                root.probe = Some(probe);
                state.in_flight += 1;
                state.probes_started += 1;
                (library, path, probe)
            };
            self.spawn_probe(library, path, probe);
        }
    }

    fn spawn_probe(&self, library: u64, path: String, probe: u64) {
        let this = self.handle();
        let prober = self.prober.clone();
        let started = Instant::now();
        self.shared.deadlines.lock().unwrap().push(Deadline {
            at: started + self.stall,
            library,
            path: path.clone(),
            probe,
        });
        self.shared.deadline_added.notify_all();
        self.shared.watchdog.call_once(|| {
            let this = self.handle();
            std::thread::Builder::new()
                .name("pic-root-watchdog".into())
                .spawn(move || this.watch_deadlines())
                .expect("root availability watchdog");
        });
        std::thread::Builder::new()
            .name("pic-root-probe".into())
            .spawn(move || {
                let reachable = prober.reachable(&path);
                if std::env::var_os("PICASA_TRACE").is_some() {
                    eprintln!(
                        "PICASA_TRACE root_probe library={library} reachable={reachable} elapsed_ms={} root={path}",
                        started.elapsed().as_millis()
                    );
                }
                this.answered(library, &path, probe, reachable);
            })
            .expect("root availability probe");
    }

    /// A cheap clone sharing the state, for worker threads.
    fn handle(&self) -> RootAvailability {
        RootAvailability {
            prober: self.prober.clone(),
            stall: self.stall,
            max_in_flight: self.max_in_flight,
            shared: self.shared.clone(),
        }
    }

    /// The watchdog: mark each probe that outlives its deadline as stalled.
    fn watch_deadlines(&self) {
        let mut deadlines = self.shared.deadlines.lock().unwrap();
        loop {
            let now = Instant::now();
            let due = deadlines.iter().position(|deadline| deadline.at <= now);
            if let Some(index) = due {
                let deadline = deadlines.swap_remove(index);
                drop(deadlines);
                self.stalled(deadline.library, &deadline.path, deadline.probe);
                deadlines = self.shared.deadlines.lock().unwrap();
                continue;
            }
            deadlines = match deadlines.iter().map(|deadline| deadline.at).min() {
                Some(next) => self.shared.deadline_added.wait_timeout(deadlines, next - now).unwrap().0,
                None => self.shared.deadline_added.wait(deadlines).unwrap(),
            };
        }
    }

    fn answered(&self, library: u64, path: &str, probe: u64, reachable: bool) {
        self.shared
            .deadlines
            .lock()
            .unwrap()
            .retain(|deadline| deadline.probe != probe);
        let changed = {
            let mut state = self.shared.state.lock().unwrap();
            state.in_flight -= 1;
            let current = state.library;
            let mut changed = false;
            if library == current {
                if let Some(root) = state.roots.get_mut(path).filter(|root| root.probe == Some(probe)) {
                    root.probe = None;
                    let next = if reachable { RootState::Online } else { RootState::Offline };
                    changed = root.state != next;
                    root.state = next;
                    if std::mem::take(&mut root.again) {
                        state.queue.push_back((library, path.to_owned()));
                    }
                }
            }
            if changed {
                state.version += 1;
            }
            changed
        };
        self.shared.answered.notify_all();
        self.dispatch();
        if changed {
            self.notify();
        }
    }

    fn stalled(&self, library: u64, path: &str, probe: u64) {
        let changed = {
            let mut state = self.shared.state.lock().unwrap();
            let current = state.library;
            let mut changed = false;
            if library == current {
                if let Some(root) = state.roots.get_mut(path).filter(|root| root.probe == Some(probe)) {
                    changed = root.state != RootState::Offline;
                    root.state = RootState::Offline;
                }
            }
            if changed {
                state.version += 1;
            }
            changed
        };
        if changed {
            if std::env::var_os("PICASA_TRACE").is_some() {
                eprintln!("PICASA_TRACE root_probe library={library} stalled=true root={path}");
            }
            self.shared.answered.notify_all();
            self.notify();
        }
    }

    fn notify(&self) {
        let version = self.version();
        let listener = self.shared.listener.lock().unwrap().clone();
        if let Some(listener) = listener {
            listener(version);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;

    /// A scripted prober: each root answers its scripted value, or blocks
    /// until the test releases it when it is gated.
    #[derive(Default)]
    struct Script {
        answers: Mutex<HashMap<String, bool>>,
        /// Answers for the next calls, in order, fixed when each call starts.
        sequence: Mutex<HashMap<String, VecDeque<bool>>>,
        gates: Mutex<HashMap<String, Arc<(Mutex<bool>, Condvar)>>>,
        calls: Mutex<HashMap<String, usize>>,
    }

    impl Script {
        fn answer(&self, root: &str, reachable: bool) {
            self.answers.lock().unwrap().insert(root.into(), reachable);
        }
        fn then_answer(&self, root: &str, answers: &[bool]) {
            self.sequence.lock().unwrap().insert(root.into(), answers.iter().copied().collect());
        }
        fn gate(&self, root: &str) {
            self.gates.lock().unwrap().insert(root.into(), Arc::default());
        }
        fn release(&self, root: &str) {
            if let Some(gate) = self.gates.lock().unwrap().remove(root) {
                *gate.0.lock().unwrap() = true;
                gate.1.notify_all();
            }
        }
        fn calls(&self, root: &str) -> usize {
            self.calls.lock().unwrap().get(root).copied().unwrap_or(0)
        }
    }

    impl RootProber for Script {
        fn reachable(&self, root: &str) -> bool {
            *self.calls.lock().unwrap().entry(root.into()).or_default() += 1;
            let fixed = self.sequence.lock().unwrap().get_mut(root).and_then(VecDeque::pop_front);
            let gate = self.gates.lock().unwrap().get(root).cloned();
            if let Some(gate) = gate {
                let mut open = gate.0.lock().unwrap();
                while !*open {
                    open = gate.1.wait(open).unwrap();
                }
            }
            fixed.unwrap_or_else(|| self.answers.lock().unwrap().get(root).copied().unwrap_or(false))
        }
    }

    fn roots(script: &Arc<Script>, stall_ms: u64, max: usize) -> RootAvailability {
        RootAvailability::new(script.clone(), Duration::from_millis(stall_ms), max)
    }

    fn eventually(what: &str, check: impl Fn() -> bool) {
        let deadline = Instant::now() + Duration::from_secs(3);
        while !check() {
            assert!(Instant::now() < deadline, "timed out waiting for: {what}");
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    const LOCAL: &str = "/media/drive/Photos";
    const SHARE: &str = "nfs://nas/photos";

    #[test]
    fn opening_waits_for_local_roots_but_never_assumes_a_share_online() {
        let script = Arc::new(Script::default());
        script.answer(LOCAL, true);
        script.answer(SHARE, true);
        script.gate(SHARE);
        let roots = roots(&script, 5_000, 8);
        let started = Instant::now();
        roots.open_library([LOCAL.to_owned(), SHARE.to_owned()], Duration::from_secs(2));
        assert!(started.elapsed() < Duration::from_secs(1), "must not wait for the share");
        assert_eq!(roots.state(LOCAL), RootState::Online);
        assert_eq!(roots.state(SHARE), RootState::Unknown);
        assert!(!roots.reachable(SHARE), "an unverified share is not online");
        script.release(SHARE);
        eventually("share answered", || roots.state(SHARE) == RootState::Online);
    }

    #[test]
    fn opening_waits_no_longer_than_its_budget_for_a_hung_local_root() {
        let script = Arc::new(Script::default());
        script.gate(LOCAL);
        let roots = roots(&script, 5_000, 8);
        let started = Instant::now();
        roots.open_library([LOCAL.to_owned()], Duration::from_millis(100));
        let waited = started.elapsed();
        assert!(waited >= Duration::from_millis(100) && waited < Duration::from_millis(600), "{waited:?}");
        assert_eq!(roots.state(LOCAL), RootState::Unknown);
        script.release(LOCAL);
    }

    #[test]
    fn repeated_refreshes_share_one_probe_and_probe_once_more_after_it() {
        let script = Arc::new(Script::default());
        script.answer(LOCAL, true);
        let roots = roots(&script, 5_000, 8);
        roots.open_library([LOCAL.to_owned()], Duration::from_secs(1));
        assert_eq!(script.calls(LOCAL), 1);
        script.gate(LOCAL);
        roots.refresh();
        eventually("probe running", || roots.in_flight() == 1);
        for _ in 0..10 {
            roots.refresh();
        }
        assert_eq!(roots.in_flight(), 1, "one probe per root at a time");
        script.answer(LOCAL, false);
        script.release(LOCAL);
        eventually("the one follow-up probe answered", || {
            script.calls(LOCAL) == 3 && roots.in_flight() == 0
        });
        std::thread::sleep(Duration::from_millis(20));
        assert_eq!(script.calls(LOCAL), 3, "ten refreshes during a probe cost one more probe");
        assert_eq!(roots.state(LOCAL), RootState::Offline);
    }

    #[test]
    fn a_refresh_keeps_the_last_answer_until_the_new_one() {
        let script = Arc::new(Script::default());
        script.answer(SHARE, true);
        let roots = roots(&script, 5_000, 8);
        roots.open_library([SHARE.to_owned()], Duration::ZERO);
        eventually("online", || roots.reachable(SHARE));
        script.gate(SHARE);
        roots.refresh();
        eventually("probe running", || roots.in_flight() == 1);
        assert_eq!(roots.state(SHARE), RootState::Online, "last known state kept");
        script.answer(SHARE, false);
        script.release(SHARE);
        eventually("offline", || roots.state(SHARE) == RootState::Offline);
    }

    #[test]
    fn a_stalled_probe_marks_its_root_offline_and_its_late_answer_still_counts() {
        let script = Arc::new(Script::default());
        script.answer(SHARE, true);
        script.gate(SHARE);
        let roots = roots(&script, 50, 8);
        let (changes, changed) = mpsc::channel();
        let changes = Mutex::new(changes);
        roots.set_listener(Arc::new(move |version| {
            let _ = changes.lock().unwrap().send(version);
        }));
        roots.open_library([SHARE.to_owned()], Duration::ZERO);
        eventually("stalled → offline", || roots.state(SHARE) == RootState::Offline);
        assert!(changed.try_iter().count() >= 2, "open and stall both notify");
        assert_eq!(roots.in_flight(), 1, "the stalled worker is still counted");
        script.release(SHARE);
        eventually("late answer", || roots.state(SHARE) == RootState::Online);
        assert_eq!(roots.in_flight(), 0);
    }

    #[test]
    fn stuck_probes_are_bounded_and_the_rest_wait_their_turn() {
        let script = Arc::new(Script::default());
        let stuck = ["nfs://a/x", "nfs://b/x", "nfs://c/x"];
        for root in stuck {
            script.gate(root);
        }
        script.answer(LOCAL, true);
        let roots = roots(&script, 20, 2);
        roots.open_library(stuck.iter().map(|root| root.to_string()), Duration::ZERO);
        eventually("bound reached", || roots.in_flight() == 2);
        roots.add_root(LOCAL);
        std::thread::sleep(Duration::from_millis(80));
        assert_eq!(roots.in_flight(), 2, "never more than the bound, stalled ones included");
        assert_eq!(roots.probes_started(), 2);
        assert_eq!(roots.state(LOCAL), RootState::Unknown, "waits its turn behind the stuck probes");
        for root in stuck {
            script.release(root);
        }
        eventually("everything answered", || roots.in_flight() == 0 && roots.state(LOCAL) == RootState::Online);
        assert_eq!(roots.probes_started(), 4);
    }

    #[test]
    fn answers_for_a_previous_library_never_reach_the_open_one() {
        let script = Arc::new(Script::default());
        // The first library's probe will say "reachable"; by the time the
        // next library (with the same share) probes, the share is down.
        script.then_answer(SHARE, &[true, false]);
        script.gate(SHARE);
        let roots = roots(&script, 5_000, 8);
        roots.open_library([SHARE.to_owned()], Duration::ZERO);
        eventually("first probe running", || script.calls(SHARE) == 1);
        roots.open_library([SHARE.to_owned(), LOCAL.to_owned()], Duration::ZERO);
        eventually("second probe running", || script.calls(SHARE) == 2);
        script.release(SHARE);
        eventually("both probes returned", || roots.in_flight() == 0);
        assert_eq!(roots.state(SHARE), RootState::Offline, "the old library's answer was dropped");
        // And a library without the share never learns about it.
        script.then_answer(SHARE, &[true]);
        script.gate(SHARE);
        roots.open_library([SHARE.to_owned()], Duration::ZERO);
        eventually("third probe running", || script.calls(SHARE) == 3);
        roots.open_library([LOCAL.to_owned()], Duration::ZERO);
        script.release(SHARE);
        eventually("returned", || roots.in_flight() == 0);
        assert_eq!(roots.state(SHARE), RootState::Unknown);
    }

    #[test]
    fn rapid_mount_and_unmount_settle_on_the_last_answer() {
        let script = Arc::new(Script::default());
        script.answer(LOCAL, false);
        let roots = roots(&script, 5_000, 8);
        roots.open_library([LOCAL.to_owned()], Duration::from_secs(1));
        for round in 0..50 {
            script.answer(LOCAL, round % 2 == 0);
            roots.refresh();
        }
        script.answer(LOCAL, true);
        roots.refresh();
        eventually("settled online", || roots.in_flight() == 0 && roots.state(LOCAL) == RootState::Online);
        assert!(script.calls(LOCAL) <= 52, "{} probes", script.calls(LOCAL));
    }

    #[test]
    fn roots_change_without_forgetting_the_others() {
        let script = Arc::new(Script::default());
        script.answer(LOCAL, true);
        script.answer("/media/other", true);
        let roots = roots(&script, 5_000, 8);
        roots.open_library([LOCAL.to_owned()], Duration::from_secs(1));
        let calls = script.calls(LOCAL);
        assert!(roots.set_roots(&[LOCAL.to_owned(), "/media/other".to_owned()]));
        eventually("new root probed", || roots.reachable("/media/other"));
        assert_eq!(script.calls(LOCAL), calls, "the known root is not probed again");
        assert!(!roots.set_roots(&[LOCAL.to_owned(), "/media/other".to_owned()]));
        assert!(roots.set_roots(&[LOCAL.to_owned()]));
        assert_eq!(roots.state("/media/other"), RootState::Unknown);
    }

    #[test]
    fn folder_reachability_reads_only_what_was_published() {
        let script = Arc::new(Script::default());
        let roots = roots(&script, 5_000, 8);
        roots.publish_folders(HashMap::from([(1, true), (2, false)]));
        assert!(roots.folder_reachable(Some(1)));
        assert!(!roots.folder_reachable(Some(2)));
        assert!(roots.folder_reachable(Some(3)), "unknown folder keeps the online default");
        assert!(roots.folder_reachable(None));
        roots.open_library(Vec::<String>::new(), Duration::ZERO);
        assert!(roots.folder_reachable(Some(2)), "a new library starts without the old map");
    }

    #[test]
    fn reading_state_never_probes() {
        let script = Arc::new(Script::default());
        let roots = roots(&script, 5_000, 8);
        for _ in 0..100 {
            assert_eq!(roots.state("/never/registered"), RootState::Unknown);
        }
        assert_eq!(roots.probes_started(), 0);
        assert_eq!(script.calls("/never/registered"), 0);
    }

    #[test]
    fn real_filesystem_root_follows_its_directory() {
        let directory = std::env::temp_dir().join(format!("pic-root-availability-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&directory);
        let path = directory.to_string_lossy().into_owned();
        let roots = RootAvailability::new(Arc::new(FileSystemProber), Duration::from_secs(4), 8);
        roots.open_library([path.clone()], Duration::from_secs(2));
        assert_eq!(roots.state(&path), RootState::Offline);
        std::fs::create_dir_all(&directory).unwrap();
        roots.refresh();
        eventually("mounted", || roots.reachable(&path));
        std::fs::remove_dir_all(&directory).unwrap();
        roots.refresh();
        eventually("unmounted", || roots.state(&path) == RootState::Offline);
    }
}
