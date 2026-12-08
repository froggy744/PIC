//! Original probe: a bounded "is the original file still there?" check that
//! any thread can call, shared by the gallery's Missing badge and the Files →
//! Missing filter.
//!
//! The deep part is the hang protection, so a dead network share cannot hold
//! up whoever asks: each calling thread hands its checks to its own helper
//! thread and waits at most `stall`. A check that takes longer gives no
//! answer, its folder is skipped for `stalled_for`, and the helper is set
//! aside. At most `max_stuck` set-aside helpers may still be blocked; at the
//! cap nothing new is tried until one returns.
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

/// `PIC_MISSING_TRACE`: the Missing badge's checks (queue, answers, stalls,
/// rechecks) and checks this probe could not answer.
pub fn trace(message: impl FnOnce() -> String) {
    static ENABLED: OnceLock<bool> = OnceLock::new();
    if *ENABLED.get_or_init(|| std::env::var_os("PIC_MISSING_TRACE").is_some()) {
        eprintln!("PIC_MISSING {}", message());
    }
}

/// One check handed to a helper: the path and where to send the answer.
type Job = (String, mpsc::Sender<bool>);

/// A calling thread's helper: its job channel and whether the caller set it
/// aside (gave up waiting on it).
struct Helper {
    jobs: mpsc::Sender<Job>,
    set_aside: Arc<AtomicBool>,
}

/// See the module comment.
pub struct OriginalProbe {
    id: usize,
    exists: Arc<dyn Fn(&str) -> bool + Send + Sync>,
    stall: Duration,
    stalled_for: Duration,
    max_stuck: usize,
    stalled_folders: Mutex<HashMap<i64, Instant>>,
    /// Set-aside helpers still blocked in a check.
    stuck: Arc<AtomicUsize>,
}

thread_local! {
    /// This thread's helper per probe. Dropped with the thread, which ends
    /// the helpers (their job channel closes).
    static HELPERS: std::cell::RefCell<HashMap<usize, Helper>> =
        std::cell::RefCell::default();
}

impl OriginalProbe {
    /// A probe answering with `exists`. Production code uses [`Self::shared`].
    pub fn new(
        exists: impl Fn(&str) -> bool + Send + Sync + 'static,
        stall: Duration,
        stalled_for: Duration,
        max_stuck: usize,
    ) -> Self {
        static NEXT_ID: AtomicUsize = AtomicUsize::new(0);
        Self {
            id: NEXT_ID.fetch_add(1, Ordering::Relaxed),
            exists: Arc::new(exists),
            stall,
            stalled_for,
            max_stuck,
            stalled_folders: Mutex::default(),
            stuck: Arc::default(),
        }
    }

    /// The app's probe over the real file system: a 2 s stall, stalled
    /// folders skipped for a minute, at most four stuck checks.
    pub fn shared() -> &'static Self {
        static SHARED: OnceLock<OriginalProbe> = OnceLock::new();
        SHARED.get_or_init(|| {
            Self::new(
                super::file_available,
                Duration::from_secs(2),
                Duration::from_secs(60),
                4,
            )
        })
    }

    /// Whether the original at `path` (in `folder_id`) exists: `None` when
    /// there is no answer (its folder stalled recently, the stuck cap is
    /// reached, or the check took longer than the stall limit). Blocks the
    /// caller for at most the stall limit, so never call it on the GTK thread.
    pub fn check(&self, path: &str, folder_id: i64) -> Option<bool> {
        if self.folder_stalled(folder_id) || self.stuck.load(Ordering::SeqCst) >= self.max_stuck {
            trace(|| format!("probe no_answer reason=skipped folder={folder_id} path={path}"));
            return None;
        }
        let (answer, answered) = mpsc::channel();
        let sent = HELPERS.with(|helpers| {
            let mut helpers = helpers.borrow_mut();
            let helper = helpers
                .entry(self.id)
                .or_insert_with(|| self.spawn_helper());
            helper.jobs.send((path.to_owned(), answer)).is_ok()
        });
        if !sent {
            return None;
        }
        match answered.recv_timeout(self.stall) {
            Ok(exists) => Some(exists),
            Err(_) => {
                // Set the helper aside. The flag and the count go up before
                // the helper can end, and it frees its slot once it ends.
                self.stuck.fetch_add(1, Ordering::SeqCst);
                if let Some(helper) = HELPERS.with(|helpers| helpers.borrow_mut().remove(&self.id))
                {
                    helper.set_aside.store(true, Ordering::SeqCst);
                }
                self.mark_stalled(folder_id);
                trace(|| format!("probe no_answer reason=stall folder={folder_id} path={path}"));
                None
            }
        }
    }

    /// Whether checks in `folder_id` hung within the last `stalled_for`.
    pub fn folder_stalled(&self, folder_id: i64) -> bool {
        self.stalled_folders
            .lock()
            .unwrap()
            .get(&folder_id)
            .is_some_and(|since| since.elapsed() < self.stalled_for)
    }

    /// Skip `folder_id` for `stalled_for` (also used by the badge probe's own
    /// watchdog, so both skip a share that hung for either).
    pub fn mark_stalled(&self, folder_id: i64) {
        self.stalled_folders
            .lock()
            .unwrap()
            .insert(folder_id, Instant::now());
    }

    fn spawn_helper(&self) -> Helper {
        let (jobs, received) = mpsc::channel::<Job>();
        let set_aside = Arc::new(AtomicBool::new(false));
        let exists = self.exists.clone();
        let stuck = self.stuck.clone();
        let flag = set_aside.clone();
        std::thread::spawn(move || {
            for (path, answer) in received {
                let found = exists(&path);
                if answer.send(found).is_err() {
                    break;
                }
            }
            // Ends when its caller set it aside (its job channel closed or
            // its answer was no longer wanted) or when the calling thread
            // ended. Only a set-aside helper held a stuck slot.
            if flag.load(Ordering::SeqCst) {
                stuck.fetch_sub(1, Ordering::SeqCst);
            }
        });
        Helper { jobs, set_aside }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

    /// A fake file check: "hang/..." paths block until released, "gone/..."
    /// paths are absent, everything else exists. Counts every call.
    fn fake(
        release: Arc<AtomicBool>,
        calls: Arc<AtomicUsize>,
    ) -> impl Fn(&str) -> bool + Send + Sync {
        move |path: &str| {
            calls.fetch_add(1, Ordering::SeqCst);
            while path.starts_with("hang/") && !release.load(Ordering::SeqCst) {
                std::thread::sleep(Duration::from_millis(5));
            }
            !path.starts_with("gone/")
        }
    }

    fn probe(max_stuck: usize) -> (OriginalProbe, Arc<AtomicBool>, Arc<AtomicUsize>) {
        let release = Arc::new(AtomicBool::new(false));
        let calls = Arc::new(AtomicUsize::new(0));
        let probe = OriginalProbe::new(
            fake(release.clone(), calls.clone()),
            Duration::from_millis(100),
            Duration::from_secs(60),
            max_stuck,
        );
        (probe, release, calls)
    }

    #[test]
    fn answers_whether_the_original_exists() {
        let (probe, _, _) = probe(4);
        assert_eq!(probe.check("here/a.jpg", 1), Some(true));
        assert_eq!(probe.check("gone/b.jpg", 1), Some(false));
    }

    #[test]
    fn a_hung_check_gives_no_answer_and_skips_its_folder() {
        let (probe, release, calls) = probe(4);
        assert_eq!(probe.check("hang/a.jpg", 7), None);
        assert!(probe.folder_stalled(7));
        // The stalled folder is not checked again; other folders are.
        let before = calls.load(Ordering::SeqCst);
        assert_eq!(probe.check("gone/b.jpg", 7), None);
        assert_eq!(calls.load(Ordering::SeqCst), before);
        assert_eq!(probe.check("gone/c.jpg", 8), Some(false));
        release.store(true, Ordering::SeqCst);
    }

    #[test]
    fn stuck_checks_are_capped_until_they_return() {
        let (probe, release, _) = probe(1);
        assert_eq!(probe.check("hang/a.jpg", 1), None);
        // At the cap nothing else is tried, so a dead share cannot use up threads.
        assert_eq!(probe.check("here/b.jpg", 2), None);
        release.store(true, Ordering::SeqCst);
        let deadline = Instant::now() + Duration::from_secs(5);
        while probe.check("here/b.jpg", 2).is_none() {
            assert!(
                Instant::now() < deadline,
                "the stuck check never released its slot"
            );
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    #[test]
    fn a_folder_marked_stalled_elsewhere_is_skipped() {
        let (probe, _, _) = probe(4);
        probe.mark_stalled(3);
        assert_eq!(probe.check("here/a.jpg", 3), None);
        assert_eq!(probe.check("here/a.jpg", 4), Some(true));
    }
}
