//! Dragging the scrollbar: the gallery shows whole pages, each with a real row
//! of photos at the top, a limited number of times a second. Shown in every
//! frame, each page stopped at another height and the gallery flickered.
//!
//! Only the rate is limited, not the distance: a page is always the one the
//! scrollbar is at. One rule for the whole drag, at any speed. Pure; the
//! drawing is in `calm_drag_widgets.rs`.

use std::time::{Duration, Instant};

/// The most pages a scrollbar drag shows in a second. Holding Page Down shows
/// about 30.
const PAGES_PER_SECOND: f64 = 30.0;
/// Masonry has no rows to line up, so it shakes more: fewer pages.
const MASONRY_PAGES_PER_SECOND: f64 = 20.0;

/// A page is asked for as its tiles are rebuilt, before the frame that shows it.
const ASK_AHEAD: Duration = Duration::from_millis(12);
/// Frames do not come exactly on time: this much early is not too early.
const EARLY: Duration = Duration::from_millis(2);
/// GTK corrects a list's position by a pixel now and then: still the same row.
const SAME_ROW: f64 = 1.5;

/// What one frame shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Page {
    /// No drag: the gallery as it is.
    Live,
    /// Turn to the page the gallery is at now.
    Next,
    /// The gallery is still at the page turned to last.
    Same,
    /// The gallery has moved on, but it is too soon: the page turned to last.
    Keep,
}

#[derive(Debug, Default)]
pub(super) struct CalmDrag {
    /// The position of the page on screen; `None` when not dragged.
    shown: Option<f64>,
    /// When the next page may be shown.
    due: Option<Instant>,
}

impl CalmDrag {
    /// A frame is about to be drawn with the gallery at `y`, a row put there
    /// by [`row_near`]. `dragged`: the user has hold of the scrollbar.
    pub(super) fn frame(&mut self, y: f64, dragged: bool, masonry: bool, now: Instant) -> Page {
        if !dragged {
            *self = Self::default();
            return Page::Live;
        }
        if self
            .shown
            .is_some_and(|shown| (shown - y).abs() <= SAME_ROW)
        {
            return Page::Same;
        }
        let due = self.due.unwrap_or(now);
        if now < due {
            return Page::Keep;
        }
        let rate = if masonry {
            MASONRY_PAGES_PER_SECOND
        } else {
            PAGES_PER_SECOND
        };
        let every = Duration::from_secs_f64(1.0 / rate);
        // Never two pages in quick succession after a late frame.
        self.due = Some((due + every).max(now + every - EARLY));
        self.shown = Some(y);
        Page::Next
    }

    /// The position of the page on screen during a drag.
    pub(super) fn page(&self) -> Option<f64> {
        self.shown
    }

    /// Whether the frame after `now` may show the gallery where it is then,
    /// so that its photos are needed.
    pub(super) fn shows_next_frame(&self, now: Instant) -> bool {
        self.due.is_none_or(|due| now + ASK_AHEAD >= due)
    }
}

/// Where the gallery goes when the scrollbar is dragged to `y`: the nearest of
/// `rows`, or the very start or end of the gallery when that is nearer.
pub(super) fn row_near(y: f64, rows: &[f64], start: f64, end: f64) -> f64 {
    rows.iter()
        .copied()
        .filter(|row| (start..=end).contains(row))
        .chain([start, end])
        .min_by(|a, b| (a - y).abs().total_cmp(&(b - y).abs()))
        .unwrap_or(y)
}

#[cfg(test)]
mod tests {
    use super::*;

    const ROW: f64 = 270.0;

    /// Folders of 7 rows, each under a heading of 64 px, and where it ends.
    fn rows() -> (Vec<f64>, f64) {
        let folder = 64.0 + 7.0 * ROW;
        let rows = (0..120).flat_map(|at| {
            (0..7).map(move |row| f64::from(at) * folder + 64.0 + f64::from(row) * ROW)
        });
        (rows.collect(), 120.0 * folder - 1300.0)
    }

    /// Drags for one second on a 120 Hz display, `rows_per_frame` a frame.
    /// Returns the pages shown, and the one after letting go.
    fn drag(rows_per_frame: f64, masonry: bool) -> (Vec<f64>, f64) {
        let (rows, end) = rows();
        let start = Instant::now();
        let mut drag = CalmDrag::default();
        let mut shown = Vec::new();
        let mut y = 0.0;
        for frame in 0..120_u32 {
            let bar = 900.0 + f64::from(frame) * rows_per_frame * ROW;
            y = row_near(bar, &rows, 0.0, end);
            // Every fifth frame comes 6 ms late.
            let late = if frame % 5 == 4 { 0.006 } else { 0.0 };
            let now = start + Duration::from_secs_f64(f64::from(frame) / 120.0 + late);
            match drag.frame(y, true, masonry, now) {
                Page::Next => shown.push(y),
                Page::Same => assert_eq!(shown.last(), Some(&y)),
                Page::Keep => assert_ne!(shown.last(), Some(&y)),
                Page::Live => panic!("frame {frame} shows the gallery between two pages"),
            }
        }
        let after = start + Duration::from_secs(1);
        assert_eq!(drag.frame(y, false, masonry, after), Page::Live);
        (shown, y)
    }

    #[test]
    fn a_medium_drag_shows_only_whole_rows_at_a_limited_rate() {
        let (rows, _) = rows();
        // Medium drags, 0.4 rows a frame, flickered longest.
        for (rows_per_frame, masonry, most) in [
            (0.4, false, 30),
            (0.4, true, 20),
            (0.02, false, 30),
            (6.0, false, 30),
        ] {
            let (shown, last) = drag(rows_per_frame, masonry);
            assert!(
                shown.len() <= most,
                "{rows_per_frame}: {} pages",
                shown.len()
            );
            assert!(
                shown.iter().chain([&last]).all(|y| rows.contains(y)),
                "{shown:?}"
            );
            assert!(
                shown.windows(2).all(|pair| pair[0] < pair[1]),
                "a page twice"
            );
            // The rate is limited, not the distance.
            let bar = 900.0 + 119.0 * rows_per_frame * ROW;
            assert!(
                (last - bar).abs() <= (ROW + 64.0) / 2.0,
                "{last}, dragged to {bar}"
            );
        }
        assert!(drag(0.4, false).0.len() >= 24, "much slower than it may be");
    }

    #[test]
    fn the_start_and_the_end_are_shown_as_they_are() {
        let (rows, end) = rows();
        assert_eq!(row_near(0.0, &rows, 0.0, end), 0.0);
        assert_eq!(row_near(20.0, &rows, 0.0, end), 0.0);
        assert_eq!(row_near(60.0, &rows, 0.0, end), 64.0);
        assert_eq!(row_near(end, &rows, 0.0, end), end);
        assert!(!rows.contains(&end));
    }
}
