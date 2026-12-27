//! Viewport restore: putting a photo, a heading or a scroll position back on
//! screen once GTK has laid out the content it lives in.
//!
//! GTK publishes a new scroll range one or more frames after the photos,
//! columns or width changed, so a place often cannot be reached at once and
//! has to be tried again. Every such retry follows the same rules, kept here:
//!
//! - the newest request wins ([`Requests`]);
//! - the user wins over any request: a scroll of theirs ends it;
//! - building the photo list does not use up the tries;
//! - it gives up after a set number of tries.
//!
//! [`Restore`] decides and is plain data; [`run`] is its GTK side. The caller
//! says how to try, for its own surface. [`retry`] is the same loop for a
//! caller outside the gallery, which says itself when its request is out of
//! date ([`Attempt::Drop`]); no user scroll ends it.
//!
//! Timed tries run after GTK's own layout and drawing. A normal timer outranks
//! them: a try slower than its interval (a photo deep in a large library) then
//! runs back to back, and waits forever for the layout it holds up.

use std::cell::Cell;
use std::rc::Rc;

use gtk::prelude::*;
use gtk4 as gtk;

/// A value change smaller than this is GTK rounding to device pixels.
const SCROLL_SLACK: f64 = 1.0;

/// The restore requests of one gallery. Taking a ticket ends every older one.
#[derive(Default)]
pub(super) struct Requests(Cell<u64>);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Ticket(u64);

impl Requests {
    pub(super) fn begin(&self) -> Ticket {
        self.0.set(self.0.get().wrapping_add(1));
        self.latest()
    }

    /// A ticket that ends no other request and gives way to any newer one:
    /// for a refresh the user did not ask for.
    pub(super) fn latest(&self) -> Ticket {
        Ticket(self.0.get())
    }

    pub(super) fn cancel(&self) {
        self.begin();
    }

    pub(super) fn is_latest(&self, ticket: Ticket) -> bool {
        self.latest() == ticket
    }
}

impl Ticket {
    /// The number trace lines show.
    pub(super) fn number(self) -> u64 {
        self.0
    }
}

/// What a surface's scroller says now.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Viewport {
    pub scroll: f64,
    pub upper: f64,
    pub page: f64,
    /// Counts the gallery's own scrolls, to tell them from the user's.
    pub own_moves: u64,
}

impl Viewport {
    pub(super) fn of(adjustment: &gtk::Adjustment, own_moves: u64) -> Self {
        Self {
            scroll: adjustment.value(),
            upper: adjustment.upper(),
            page: adjustment.page_size(),
            own_moves,
        }
    }
}

/// The result of one try.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Attempt {
    Placed,
    NotYet,
    /// The photo list is still being built; does not count as a try.
    Building,
    /// The request makes no sense any more, and why.
    Drop(&'static str),
}

/// Why a restore ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Stop {
    Placed,
    Superseded,
    UserScroll,
    Dropped(&'static str),
    OutOfTries,
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct Limits {
    pub tries: u32,
    /// How many tries in a row must succeed: GTK can move the content once
    /// more after the first.
    pub hold: u32,
    /// How often [`Attempt::Building`] is accepted.
    pub building: u32,
}

impl Limits {
    /// For a try every 25 ms: 6 s once the photo list is built, which is
    /// generous; 30 s for a build that never completes.
    pub(crate) const ONCE_BUILT: Self = Self {
        tries: 240,
        hold: 1,
        building: 1200,
    };

    pub(crate) const fn tries(tries: u32) -> Self {
        Self {
            tries,
            hold: 1,
            building: 0,
        }
    }
}

/// One restore under way.
struct Restore {
    limits: Limits,
    tries: u32,
    held: u32,
    building: u32,
    last: Option<Viewport>,
}

impl Restore {
    fn new(limits: Limits) -> Self {
        Self {
            limits,
            tries: 0,
            held: 0,
            building: 0,
            last: None,
        }
    }

    /// Ask before a try: `Some` ends the restore without it.
    fn before_try(&mut self, latest: bool, now: Viewport) -> Option<Stop> {
        if !latest {
            return Some(Stop::Superseded);
        }
        // A new extent moves the value too (GTK clamps it), and so does the
        // gallery itself. Anything else is the user.
        let scrolled = self.last.replace(now).is_some_and(|last| {
            last.own_moves == now.own_moves
                && last.upper == now.upper
                && last.page == now.page
                && (last.scroll - now.scroll).abs() > SCROLL_SLACK
        });
        scrolled.then_some(Stop::UserScroll)
    }

    /// Report a try and where it left the viewport: `Some` ends the restore.
    fn after_try(&mut self, attempt: Attempt, now: Viewport) -> Option<Stop> {
        if let Some(last) = &mut self.last {
            last.scroll = now.scroll;
        }
        self.count(attempt)
    }

    /// Count a try: `Some` ends the restore.
    fn count(&mut self, attempt: Attempt) -> Option<Stop> {
        match attempt {
            Attempt::Drop(reason) => return Some(Stop::Dropped(reason)),
            Attempt::Building => {
                self.building += 1;
                return (self.building >= self.limits.building).then_some(Stop::OutOfTries);
            }
            Attempt::Placed => self.held += 1,
            Attempt::NotYet => self.held = 0,
        }
        self.tries += 1;
        if self.held >= self.limits.hold {
            Some(Stop::Placed)
        } else {
            (self.tries >= self.limits.tries).then_some(Stop::OutOfTries)
        }
    }
}

/// When the next try is.
#[derive(Clone, Copy, Debug)]
pub(crate) enum Every {
    /// Each frame of the surface; waits while the surface is not mapped.
    Frame,
    Millis(u64),
}

/// Try until `ticket`'s restore ends. `viewport` returns `None` when the
/// gallery is gone; `attempt` gets the number of the try, from 1; `finished`
/// is told how it ended, whatever the reason.
pub(super) fn run(
    root: &gtk::Widget,
    every: Every,
    requests: &Rc<Requests>,
    ticket: Ticket,
    limits: Limits,
    viewport: impl Fn() -> Option<Viewport> + 'static,
    mut attempt: impl FnMut(u32) -> Attempt + 'static,
    finished: impl FnOnce(Stop) + 'static,
) {
    let requests = requests.clone();
    let mut restore = Restore::new(limits);
    let mut finished = Some(finished);
    let step = move || {
        let Some(before) = viewport() else {
            return glib::ControlFlow::Break;
        };
        let stop = restore
            .before_try(requests.is_latest(ticket), before)
            .or_else(|| {
                let result = attempt(restore.tries + 1);
                restore.after_try(result, viewport()?)
            });
        let Some(stop) = stop else {
            return glib::ControlFlow::Continue;
        };
        if let Some(finished) = finished.take() {
            finished(stop);
        }
        glib::ControlFlow::Break
    };
    match every {
        Every::Frame => {
            root.add_tick_callback({
                let step = std::cell::RefCell::new(step);
                move |_, _| (step.borrow_mut())()
            });
        }
        Every::Millis(millis) => every_millis(millis, step),
    }
}

/// Try every `millis` until `attempt` says it is placed or dropped, or
/// `limits` run out. `finished` is told how it ended.
pub(crate) fn retry(
    millis: u64,
    limits: Limits,
    mut attempt: impl FnMut() -> Attempt + 'static,
    finished: impl FnOnce(Stop) + 'static,
) {
    let mut restore = Restore::new(limits);
    let mut finished = Some(finished);
    every_millis(millis, move || {
        let Some(stop) = restore.count(attempt()) else {
            return glib::ControlFlow::Continue;
        };
        if let Some(finished) = finished.take() {
            finished(stop);
        }
        glib::ControlFlow::Break
    });
}

fn every_millis(millis: u64, step: impl FnMut() -> glib::ControlFlow + 'static) {
    glib::timeout_add_local_full(
        std::time::Duration::from_millis(millis),
        glib::Priority::DEFAULT_IDLE,
        step,
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(scroll: f64) -> Viewport {
        Viewport {
            scroll,
            upper: 10_000.0,
            page: 600.0,
            own_moves: 0,
        }
    }

    /// Drive a restore whose tries leave the viewport where it was.
    fn drive(limits: Limits, attempts: &[Attempt]) -> (usize, Option<Stop>) {
        let mut restore = Restore::new(limits);
        for (index, attempt) in attempts.iter().enumerate() {
            assert_eq!(restore.before_try(true, at(0.0)), None);
            if let Some(stop) = restore.after_try(*attempt, at(0.0)) {
                return (index + 1, Some(stop));
            }
        }
        (attempts.len(), None)
    }

    #[test]
    fn a_restore_ends_when_placed_dropped_or_out_of_tries() {
        use Attempt::{Building, Drop, NotYet, Placed};
        let three = Limits::tries(3);
        let held = Limits {
            hold: 2,
            ..Limits::tries(5)
        };
        let building = Limits {
            building: 4,
            ..Limits::tries(2)
        };
        for (limits, attempts, expected) in [
            (three, vec![NotYet, Placed], (2, Some(Stop::Placed))),
            (three, vec![NotYet; 5], (3, Some(Stop::OutOfTries))),
            (
                three,
                vec![NotYet, Drop("gone")],
                (2, Some(Stop::Dropped("gone"))),
            ),
            // A success that does not last starts the count again.
            (
                held,
                vec![Placed, NotYet, Placed, Placed],
                (4, Some(Stop::Placed)),
            ),
            // Building uses up no try, but has its own limit.
            (
                building,
                vec![Building, Building, NotYet, Placed],
                (4, Some(Stop::Placed)),
            ),
            (building, vec![Building; 9], (4, Some(Stop::OutOfTries))),
        ] {
            assert_eq!(drive(limits, &attempts), expected, "{attempts:?}");
        }
    }

    /// Searching, opening a photo and double-clicking back froze a library of
    /// 174,600 photos: each try took longer than the timer's interval.
    #[test]
    fn slow_tries_let_gtk_lay_out_in_between() {
        use std::time::{Duration, Instant};
        // glib's `*_add_local` functions attach to the default context.
        let context = glib::MainContext::default();
        let _owned = context.acquire().unwrap();
        let laid_out = Rc::new(Cell::new(false));
        let tries = Rc::new(Cell::new(0));
        let stopped = Rc::new(Cell::new(None));
        let (seen, count, stop) = (laid_out.clone(), tries.clone(), stopped.clone());
        retry(
            2,
            Limits::tries(20),
            move || {
                count.set(count.get() + 1);
                if count.get() == 1 {
                    // GTK's layout and drawing sit just below HIGH_IDLE.
                    let seen = seen.clone();
                    glib::idle_add_local_full(glib::Priority::HIGH_IDLE, move || {
                        seen.set(true);
                        glib::ControlFlow::Break
                    });
                }
                std::thread::sleep(Duration::from_millis(5));
                if seen.get() {
                    Attempt::Placed
                } else {
                    Attempt::NotYet
                }
            },
            move |how| stop.set(Some(how)),
        );
        let end = Instant::now() + Duration::from_secs(5);
        while stopped.get().is_none() && Instant::now() < end {
            context.iteration(false);
        }
        assert_eq!((stopped.get(), tries.get()), (Some(Stop::Placed), 2));
    }

    #[test]
    fn only_a_scroll_by_the_user_ends_a_restore() {
        let moved = at(300.0);
        for (now, expected) in [
            (at(0.4), None),
            (moved, Some(Stop::UserScroll)),
            (
                Viewport {
                    own_moves: 1,
                    ..moved
                },
                None,
            ),
            (
                Viewport {
                    upper: 4_000.0,
                    ..moved
                },
                None,
            ),
            (
                Viewport {
                    page: 500.0,
                    ..moved
                },
                None,
            ),
        ] {
            let mut restore = Restore::new(Limits::tries(9));
            assert_eq!(restore.before_try(true, at(0.0)), None);
            assert_eq!(restore.after_try(Attempt::NotYet, at(0.0)), None);
            assert_eq!(restore.before_try(true, now), expected, "{now:?}");
        }
        // Where the try itself put the view is not the user's doing.
        let mut restore = Restore::new(Limits::tries(9));
        restore.before_try(true, at(0.0));
        restore.after_try(Attempt::NotYet, moved);
        assert_eq!(restore.before_try(true, moved), None);
    }

    #[test]
    fn the_newest_request_wins_and_a_background_one_ends_nothing() {
        let requests = Requests::default();
        let first = requests.begin();
        let background = requests.latest();
        assert!(requests.is_latest(first) && requests.is_latest(background));
        let second = requests.begin();
        assert!(!requests.is_latest(first) && !requests.is_latest(background));
        assert!(requests.is_latest(second));
        requests.cancel();
        assert!(!requests.is_latest(second));
        let mut restore = Restore::new(Limits::tries(9));
        assert_eq!(restore.before_try(false, at(0.0)), Some(Stop::Superseded));
    }
}
