//! The CPU budget of background photo work (candidate 84).
//!
//! Export, print, quick save and Scene2 thumbnail develops run their
//! parallel stages on one background Rayon pool instead of the global pool the
//! viewer, the editor and the GL driver share. Fanning six export workers out
//! over every core left the GTK main thread waiting as long for a core as it
//! ran (see `STATUS-completed.md` under 84).
//!
//! The pool has a thread per logical CPU and is built once. While a viewer
//! pane or the editor is open (`crate::full_resolution`), parker jobs occupy
//! part of it, so running and new background work alike share the smaller
//! interactive budget; a busy thread takes a parker as soon as it finishes
//! its current piece of work. Closing the last view releases the parkers.
//! Pool threads run at a lower priority as a second guard, and work already
//! on the pool never enters it again, so nested parallelism stays inside the
//! budget.

use std::sync::{Condvar, Mutex, OnceLock};

/// Niceness of the background threads.
const BACKGROUND_NICE: i32 = 10;

/// Thread counts `(idle, interactive)` for `logical` threads: every thread
/// while nothing is on screen, half while a viewer or the editor is open.
/// `PIC_BACKGROUND_THREADS=idle,interactive` overrides them for benchmarks.
fn budget(logical: usize, overridden: Option<&str>) -> (usize, usize) {
    if let Some((idle, interactive)) = overridden.and_then(|value| value.split_once(',')) {
        if let (Ok(idle), Ok(interactive)) = (
            idle.trim().parse::<usize>(),
            interactive.trim().parse::<usize>(),
        ) {
            let idle = idle.max(1);
            return (idle, interactive.clamp(1, idle));
        }
    }
    let logical = logical.max(1);
    (logical, (logical / 2).max(1))
}

struct Pool {
    pool: rayon::ThreadPool,
    /// Parkers needed while a view is open.
    parked: usize,
}

/// Generation of the current foreground state; parkers of an older
/// generation, or any parker once nothing is open, return.
struct Foreground {
    active: bool,
    generation: u64,
}

static FOREGROUND: Mutex<Foreground> = Mutex::new(Foreground {
    active: false,
    generation: 0,
});
static CHANGED: Condvar = Condvar::new();

fn pool() -> Option<&'static Pool> {
    static POOL: OnceLock<Option<Pool>> = OnceLock::new();
    POOL.get_or_init(|| {
        let logical = std::thread::available_parallelism().map_or(4, |n| n.get());
        let overridden = std::env::var("PIC_BACKGROUND_THREADS").ok();
        let (idle, interactive) = budget(logical, overridden.as_deref());
        if std::env::var_os("PICASA_TRACE").is_some() {
            eprintln!(
                "PIC_BACKGROUND pool threads={idle} interactive={interactive} logical={logical}"
            );
        }
        let pool = rayon::ThreadPoolBuilder::new()
            .num_threads(idle)
            .thread_name(|index| format!("pic-bg-{index}"))
            .start_handler(|_| lower_priority())
            .build()
            .ok()?;
        Some(Pool {
            pool,
            parked: idle - interactive,
        })
    })
    .as_ref()
}

/// A viewer pane or the editor opened (`true`) or the last one closed.
/// Called by `crate::full_resolution` on the GTK thread.
pub fn foreground_changed(active: bool) {
    let generation = {
        let mut state = FOREGROUND.lock().unwrap_or_else(|e| e.into_inner());
        if state.active == active {
            return;
        }
        state.active = active;
        state.generation += 1;
        state.generation
    };
    CHANGED.notify_all();
    if !active {
        return;
    }
    let Some(pool) = pool() else {
        return;
    };
    for _ in 0..pool.parked {
        pool.pool.spawn(move || {
            let mut state = FOREGROUND.lock().unwrap_or_else(|e| e.into_inner());
            while state.active && state.generation == generation {
                state = CHANGED.wait(state).unwrap_or_else(|e| e.into_inner());
            }
        });
    }
}

#[cfg(target_os = "linux")]
fn lower_priority() {
    // SAFETY: plain syscalls on the calling thread; failure keeps the default.
    unsafe {
        let tid = libc::gettid();
        libc::setpriority(libc::PRIO_PROCESS, tid as libc::id_t, BACKGROUND_NICE);
    }
}

#[cfg(not(target_os = "linux"))]
fn lower_priority() {}

/// True on a background pool thread.
pub fn inside() -> bool {
    pool().is_some_and(|p| p.pool.current_thread_index().is_some())
}

/// Run background work `f` within the background budget. Already on the
/// pool (nested work), or with no pool, `f` runs in place.
pub fn run<R: Send>(f: impl FnOnce() -> R + Send) -> R {
    match pool() {
        Some(p) if p.pool.current_thread_index().is_none() => p.pool.install(f),
        _ => f(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_budget_uses_every_thread_idle_and_half_while_a_view_is_open() {
        assert_eq!(budget(12, None), (12, 6));
        assert_eq!(budget(1, None), (1, 1));
        assert_eq!(budget(12, Some("11,3")), (11, 3));
        assert_eq!(budget(12, Some("4,9")), (4, 4));
        assert_eq!(budget(12, Some("nonsense")), (12, 6));
    }

    #[test]
    fn nested_background_work_stays_on_the_pool() {
        let (outer, inner) = run(|| {
            (
                rayon::current_num_threads(),
                run(rayon::current_num_threads),
            )
        });
        assert!(!inside(), "the caller is not a pool thread");
        assert_eq!(outer, inner, "nested work runs in place");
    }

    #[test]
    fn an_open_view_parks_part_of_the_pool_and_closing_it_frees_it() {
        let Some(p) = pool() else { return };
        let busy = || {
            let running = std::sync::atomic::AtomicUsize::new(0);
            let peak = std::sync::atomic::AtomicUsize::new(0);
            run(|| {
                use rayon::prelude::*;
                (0..p.pool.current_num_threads() * 4)
                    .into_par_iter()
                    .for_each(|_| {
                        let now = running.fetch_add(1, std::sync::atomic::Ordering::SeqCst) + 1;
                        peak.fetch_max(now, std::sync::atomic::Ordering::SeqCst);
                        std::thread::sleep(std::time::Duration::from_millis(20));
                        running.fetch_sub(1, std::sync::atomic::Ordering::SeqCst);
                    })
            });
            peak.load(std::sync::atomic::Ordering::SeqCst)
        };
        let threads = p.pool.current_num_threads();
        foreground_changed(true);
        std::thread::sleep(std::time::Duration::from_millis(50));
        assert!(
            busy() <= threads - p.parked,
            "parkers hold back part of the pool"
        );
        foreground_changed(false);
        std::thread::sleep(std::time::Duration::from_millis(50));
        if p.parked > 0 {
            assert!(
                busy() > threads - p.parked,
                "closing the view frees the pool"
            );
        }
    }
}
