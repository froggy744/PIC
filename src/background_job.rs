//! **Background job**: one piece of work off the GTK thread whose result is
//! shown when it ends (a backup, a CSV export, a cache clean).
//!
//! The caller gives the work and what to do with its result; a worker that
//! panics is a failure like any other, so no caller can wait for an answer
//! that never comes. Work that reports progress or can be stopped belongs to
//! Activity (`window::activity`) instead.

use gtk4::{gio, glib};

/// The failure of a job whose worker panicked.
const STOPPED: &str = "the background work stopped unexpectedly";

/// Run `work` on a worker thread, then `done` on this one, the GTK thread,
/// with the result or the reason it failed. `done` is always called once.
pub(crate) fn run<T: Send + 'static>(
    work: impl FnOnce() -> anyhow::Result<T> + Send + 'static,
    done: impl FnOnce(Result<T, String>) + 'static,
) {
    glib::spawn_future_local(async move {
        let result = match gio::spawn_blocking(work).await {
            Ok(result) => result.map_err(|error| format!("{error:#}")),
            Err(_panic) => Err(STOPPED.to_owned()),
        };
        done(result);
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;
    use std::rc::Rc;
    use std::time::{Duration, Instant};

    /// What `done` was given, or `None` when it was not called in time.
    fn outcome(
        work: impl FnOnce() -> anyhow::Result<u32> + Send + 'static,
    ) -> Option<Result<u32, String>> {
        let context = glib::MainContext::new();
        context
            .with_thread_default(|| {
                let seen = Rc::new(RefCell::new(None));
                let slot = seen.clone();
                let caller = std::thread::current().id();
                run(work, move |result| {
                    assert_eq!(std::thread::current().id(), caller);
                    slot.replace(Some(result));
                });
                let deadline = Instant::now() + Duration::from_secs(3);
                while seen.borrow().is_none() && Instant::now() < deadline {
                    context.iteration(false);
                    std::thread::sleep(Duration::from_millis(2));
                }
                seen.take()
            })
            .unwrap()
    }

    #[test]
    fn the_result_or_the_whole_reason_comes_back() {
        assert_eq!(outcome(|| Ok(7)), Some(Ok(7)));
        assert_eq!(
            outcome(|| Err(anyhow::anyhow!("disk full").context("could not save"))),
            Some(Err("could not save: disk full".into()))
        );
    }

    #[test]
    fn a_worker_that_panics_is_a_failure() {
        assert_eq!(
            outcome(|| panic!("worker test panic")),
            Some(Err(STOPPED.into()))
        );
    }
}
