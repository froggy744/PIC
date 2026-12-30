//! Page Up and Page Down: when the gallery turns the page. The keys come in
//! faster than a page of photos loads, so turning at every key showed one
//! empty page after another. A page turns once its photos are loaded, or after
//! [`WAIT`]. Every press turns one page, if need be a moment later; a held key
//! asks for the next page only when the last one has turned. Pure.

use std::time::{Duration, Instant};

/// The longest a page waits for its photos: slow drives, missing thumbnails.
const WAIT: Duration = Duration::from_millis(150);
/// A key this soon after the last one, without a release, is the key
/// repeating. Longer than the pause before the first repeat; a release that
/// was missed (the window lost the focus) ends here too.
const REPEATS_WITHIN: Duration = Duration::from_secs(1);

#[derive(Debug, Default)]
pub(super) struct PageHold {
    last: Option<(i32, Instant)>,
    /// Pages still to turn, down positive, and since when the next one waits.
    wanted: i32,
    since: Option<Instant>,
}

impl PageHold {
    /// The key came in: -1 for Page Up, 1 for Page Down.
    pub(super) fn pressed(&mut self, direction: i32, now: Instant) {
        let repeats = self
            .last
            .replace((direction, now))
            .is_some_and(|(before, at)| {
                before == direction && now.duration_since(at) < REPEATS_WITHIN
            });
        if !repeats || self.wanted == 0 {
            self.wanted += direction;
        }
        self.since.get_or_insert(now);
    }

    pub(super) fn released(&mut self) {
        self.last = None;
    }

    /// The way the next page turns, if one is to turn.
    pub(super) fn next(&self) -> Option<i32> {
        (self.wanted != 0).then_some(self.wanted.signum())
    }

    /// Whether that page turns now, with `missing` of its photos not loaded.
    pub(super) fn turns(&mut self, missing: usize, now: Instant) -> bool {
        let waited = self.since.is_some_and(|at| now.duration_since(at) >= WAIT);
        let turns = self.wanted != 0 && (missing == 0 || waited);
        if turns {
            self.wanted -= self.wanted.signum();
            self.since = (self.wanted != 0).then_some(now);
        }
        turns
    }

    /// There is no page left that way.
    pub(super) fn drop_wanted(&mut self) {
        self.wanted = 0;
        self.since = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_page_turns_when_it_is_loaded_and_no_press_is_lost() {
        let start = Instant::now();
        let at = |ms| start + Duration::from_millis(ms);
        let mut hold = PageHold::default();
        assert_eq!(hold.next(), None);
        assert!(!hold.turns(0, at(0)));

        // Held: the repeats that come while a page loads ask for nothing more.
        hold.pressed(1, at(0));
        assert!(hold.turns(0, at(0)), "loaded already: at once");
        for ms in [500, 530, 560] {
            hold.pressed(1, at(ms));
            assert!(!hold.turns(3, at(ms)));
        }
        assert!(hold.turns(0, at(570)));
        assert_eq!(hold.next(), None);
        // Never loaded: after WAIT.
        hold.pressed(1, at(590));
        assert!(!hold.turns(40, at(739)));
        assert!(hold.turns(40, at(740)));
        hold.released();

        // Tapped three times while the first page loads: three pages, each
        // with its own wait.
        for ms in [800, 830, 860] {
            hold.pressed(1, at(ms));
            hold.released();
        }
        assert!(hold.turns(0, at(870)));
        assert!(!hold.turns(5, at(1019)));
        assert!(hold.turns(5, at(1020)));
        assert!(hold.turns(0, at(1030)));
        assert_eq!(hold.next(), None);

        // Down and at once up again is no move at all.
        hold.pressed(1, at(1100));
        hold.released();
        hold.pressed(-1, at(1110));
        assert_eq!(hold.next(), None);
        hold.released();
        hold.pressed(-1, at(1200));
        assert_eq!(hold.next(), Some(-1));
        hold.drop_wanted();
        assert_eq!(hold.next(), None);
    }
}
