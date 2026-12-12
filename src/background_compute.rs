//! The CPU budget of background photo work (candidate 84).
//!
//! Export, print, quick save and Scene2 thumbnail develops run their
//! parallel stages on a background Rayon pool instead of the global pool the
//! viewer, the editor and the GL driver share. Fanning six export workers out
//! over every core left the GTK main thread waiting as long for a core as it
//! ran (slider p99 168 ms, main-loop p99 125 ms; see `STATUS-completed.md`
//! under 84).
//!
//! Two pools are built once and kept: a wide one while nothing is on screen
//! and a narrow one (half the threads) while a viewer pane or the editor is open
//! (`crate::full_resolution::active`), so the budget adapts per job without
//! rebuilding pools. Their threads run at a lower priority as a second guard.
//! A job already on a background pool never enters another one, so nested
//! parallelism stays inside one budget.

use std::sync::OnceLock;

/// Background threads while nothing is on screen: all logical threads but
/// one. While a viewer or the editor is open: half of them. Measured live on
/// 12 threads (export of 61 RAWs while sweeping a slider): 9 threads kept the
/// slider p99 at 116 ms, 6 gave 83 ms at 23% lower export throughput, 3 gave
/// 49 ms at 46% lower throughput.
const IDLE_RESERVE: usize = 1;
/// Niceness of the background threads.
const BACKGROUND_NICE: i32 = 10;

struct Pools {
    wide: rayon::ThreadPool,
    narrow: rayon::ThreadPool,
}

/// Thread counts `(wide, narrow)` for `logical` threads, or the benchmark
/// override `PIC_BACKGROUND_THREADS=wide,narrow`.
fn budget(logical: usize, overridden: Option<&str>) -> (usize, usize) {
    if let Some((wide, narrow)) = overridden.and_then(|value| value.split_once(',')) {
        if let (Ok(wide), Ok(narrow)) = (wide.trim().parse(), narrow.trim().parse()) {
            let (wide, narrow): (usize, usize) = (wide, narrow);
            return (wide.max(1), narrow.max(1));
        }
    }
    (
        logical.saturating_sub(IDLE_RESERVE).max(1),
        (logical / 2).max(1),
    )
}

fn pools() -> Option<&'static Pools> {
    static POOLS: OnceLock<Option<Pools>> = OnceLock::new();
    POOLS
        .get_or_init(|| {
            let logical = std::thread::available_parallelism().map_or(4, |n| n.get());
            let overridden = std::env::var("PIC_BACKGROUND_THREADS").ok();
            let (wide, narrow) = budget(logical, overridden.as_deref());
            if std::env::var_os("PICASA_TRACE").is_some() {
                eprintln!("PIC_BACKGROUND pools wide={wide} narrow={narrow} logical={logical}");
            }
            let build = |threads: usize, name: &'static str| {
                rayon::ThreadPoolBuilder::new()
                    .num_threads(threads)
                    .thread_name(move |index| format!("{name}-{index}"))
                    .start_handler(|_| lower_priority())
                    .build()
                    .ok()
            };
            Some(Pools {
                wide: build(wide, "pic-bg-wide")?,
                narrow: build(narrow, "pic-bg-narrow")?,
            })
        })
        .as_ref()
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
    pools().is_some_and(|p| {
        p.wide.current_thread_index().is_some() || p.narrow.current_thread_index().is_some()
    })
}

/// Run background work `f` within the background budget: on the narrow
/// pool while a viewer or the editor is open, else on the wide one. Already
/// on a background pool (nested work), or with no pools, `f` runs in place.
pub fn run<R: Send>(f: impl FnOnce() -> R + Send) -> R {
    let Some(pools) = pools() else {
        return f();
    };
    if inside() {
        return f();
    }
    if crate::full_resolution::active() {
        pools.narrow.install(f)
    } else {
        pools.wide.install(f)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_budget_leaves_one_thread_idle_and_half_while_editing() {
        assert_eq!(budget(12, None), (11, 6));
        assert_eq!(budget(2, None), (1, 1));
        assert_eq!(budget(12, Some("8,4")), (8, 4));
        assert_eq!(budget(12, Some("nonsense")), (11, 6));
    }

    #[test]
    fn nested_background_work_stays_on_one_pool() {
        let (outer, inner) = run(|| {
            let outer = rayon::current_num_threads();
            (outer, run(rayon::current_num_threads))
        });
        assert!(inside() == false, "the caller is not a pool thread");
        assert_eq!(outer, inner, "nested work runs in place");
        let logical = std::thread::available_parallelism().map_or(4, |n| n.get());
        assert!(
            outer < logical.max(2),
            "a background pool, not the global one"
        );
    }
}
